//! The determinism checker: run a simulation twice, with one worker and with several, compare
//! per-component hashes every tick, and name the first tick, the components and the entities
//! that diverged, with the systems that write those components.
//!
//! Both runs step in lockstep, so at the first mismatch both are at the divergent tick and
//! their states are diffed directly; nothing is restored. A run is anything that implements
//! [`SimRun`]: [`EcsRun`] wraps a `euc_ecs` world, and engine-mcp sessions are wrapped by the
//! scenario runner.
//!
//! An [`EcsSource`] world built in `ExecutorMode::Parallel` is given a job system by the checker
//! ([`EcsJobs`], VER-30): without one the parallel executor runs each wave inline, in wave order,
//! and the many-worker run would run no threads at all.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::finding::{FindingDraft, FindingKind, Severity};
use crate::{VerifyError, VerifySettings};

/// Entities listed per divergent component, at most.
const ENTITIES_PER_COMPONENT: usize = 16;

/// A simulation's state at one tick: which entities are alive and every reflected component's
/// value per entity, as text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimState {
    pub generations: Vec<u32>,
    pub alive: Vec<bool>,
    /// The world's free list, when its snapshot carries one: the order dead slots are reused in,
    /// and so every id the world hands out next (ECS-21). `None` is the ascending order a
    /// restore derives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<Vec<u32>>,
    /// Component name to one row per entity index: its value as text, or `None`.
    pub components: BTreeMap<String, Vec<Option<String>>>,
}

/// The shape of `euc_ecs::World::snapshot_ron`, read here so the checker needs no ECS types.
#[derive(Deserialize)]
struct WorldSnap {
    generations: Vec<u32>,
    alive: Vec<bool>,
    #[serde(default)]
    free: Option<Vec<u32>>,
    columns: Vec<ColumnSnap>,
}

#[derive(Deserialize)]
struct ColumnSnap {
    type_name: String,
    rows: Vec<Option<String>>,
}

/// The pseudo-component that stands for entity liveness and generations in hashes and diffs.
pub const ENTITIES: &str = "(entities)";

impl SimState {
    /// Reads a `World::snapshot_ron` text.
    pub fn from_snapshot_ron(text: &str) -> Result<Self, VerifyError> {
        let snap: WorldSnap = ron::from_str(text)
            .map_err(|err| VerifyError::Session(format!("world snapshot: {err}")))?;
        Ok(Self {
            generations: snap.generations,
            alive: snap.alive,
            // An ascending list is the one a restore derives, so it is the same state as none:
            // keep one form so equal states hash equally.
            free: snap
                .free
                .filter(|free| !free.windows(2).all(|pair| pair[0] < pair[1])),
            components: snap
                .columns
                .into_iter()
                .map(|column| (column.type_name, column.rows))
                .collect(),
        })
    }

    /// One hash per component, plus [`ENTITIES`] for liveness, leaving out `ignore`.
    pub fn component_hashes(&self, ignore: &[String]) -> BTreeMap<String, u64> {
        let mut out = BTreeMap::new();
        let mut entities = Fnv::new();
        for (generation, alive) in self.generations.iter().zip(&self.alive) {
            entities.write(&generation.to_le_bytes());
            entities.write(&[u8::from(*alive)]);
        }
        // Absent, the hash is as before ECS-21, so stored hashes stay valid.
        if let Some(free) = &self.free {
            entities.write(b"free");
            for index in free {
                entities.write(&index.to_le_bytes());
            }
        }
        out.insert(ENTITIES.to_string(), entities.finish());
        for (name, rows) in &self.components {
            if ignore.iter().any(|skip| skip == name) {
                continue;
            }
            let mut hash = Fnv::new();
            for (index, row) in rows.iter().enumerate() {
                if let Some(value) = row {
                    hash.write(&(index as u64).to_le_bytes());
                    hash.write(value.as_bytes());
                    hash.write(&[0xff]);
                }
            }
            out.insert(name.clone(), hash.finish());
        }
        out
    }

    /// The first place the two free lists differ, as the entity slot at that position: two runs
    /// with the same live entities can still differ in which ids they hand out next.
    fn free_diff(&self, other: &SimState) -> Option<EntityDiff> {
        if self.free == other.free {
            return None;
        }
        let (left, right) = (self.free_order(), other.free_order());
        let at = (0..left.len().max(right.len())).find(|&i| left.get(i) != right.get(i))?;
        let show = |slot: Option<&u32>| Some(format!("free list position {at}: slot {slot:?}"));
        Some(EntityDiff {
            entity: *left.get(at).or(right.get(at))?,
            workers_1: show(left.get(at)),
            workers_n: show(right.get(at)),
        })
    }

    /// The free list, derived ascending when the snapshot carries none.
    fn free_order(&self) -> Vec<u32> {
        self.free.clone().unwrap_or_else(|| {
            (0..self.alive.len() as u32)
                .filter(|&i| !self.alive[i as usize])
                .collect()
        })
    }

    /// The entities whose `component` differs between `self` and `other`, as
    /// `(index, self's value, other's value)`.
    fn entity_diff(&self, other: &SimState, component: &str) -> Vec<EntityDiff> {
        if component == ENTITIES {
            let len = self.alive.len().max(other.alive.len());
            return (0..len)
                .filter_map(|i| {
                    let left = (self.alive.get(i), self.generations.get(i));
                    let right = (other.alive.get(i), other.generations.get(i));
                    (left != right).then(|| EntityDiff {
                        entity: i as u32,
                        workers_1: Some(format!("alive {:?} generation {:?}", left.0, left.1)),
                        workers_n: Some(format!("alive {:?} generation {:?}", right.0, right.1)),
                    })
                })
                .chain(self.free_diff(other))
                .collect();
        }
        let empty = Vec::new();
        let left = self.components.get(component).unwrap_or(&empty);
        let right = other.components.get(component).unwrap_or(&empty);
        (0..left.len().max(right.len()))
            .filter_map(|i| {
                let a = left.get(i).cloned().flatten();
                let b = right.get(i).cloned().flatten();
                (a != b).then_some(EntityDiff {
                    entity: i as u32,
                    workers_1: a,
                    workers_n: b,
                })
            })
            .collect()
    }
}

/// FNV-1a, 64-bit: the same hash engine-mcp sessions report.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// One run of a simulation the checker steps.
pub trait SimRun {
    /// Advances one tick.
    fn step(&mut self) -> Result<(), VerifyError>;
    /// The state now.
    fn state(&self) -> Result<SimState, VerifyError>;
    /// The systems and the components each writes, to name suspects. Empty when unknown.
    fn writers(&self) -> Vec<(String, Vec<String>)> {
        Vec::new()
    }
}

/// Something that starts identical runs with a given worker count: a seeded scenario.
pub trait SimSource {
    /// Names the scenario in findings.
    fn name(&self) -> String;
    /// A fresh run from the scenario's seed, with `workers` worker threads.
    fn start(&self, workers: usize) -> Result<Box<dyn SimRun>, VerifyError>;
}

/// A `euc_ecs` world stepped by its tick schedule.
pub struct EcsRun {
    pub world: euc_ecs::World,
    /// The job system the checker gave the world, if any: the one its Parallel waves run on.
    pub jobs: Option<Arc<euc_kernel::JobSystem>>,
}

impl SimRun for EcsRun {
    fn step(&mut self) -> Result<(), VerifyError> {
        self.world.run_schedule();
        Ok(())
    }

    fn state(&self) -> Result<SimState, VerifyError> {
        // The world's state view: its snapshot without cosmetic components (ECS-24), the one
        // view every state hash reads.
        let text = self
            .world
            .state_view_ron()
            .map_err(|err| VerifyError::Session(err.to_string()))?;
        SimState::from_snapshot_ron(&text)
    }

    fn writers(&self) -> Vec<(String, Vec<String>)> {
        #[derive(Deserialize)]
        struct Graph {
            systems: Vec<System>,
        }
        #[derive(Deserialize)]
        struct System {
            name: String,
            writes: Vec<String>,
        }
        serde_json::from_str::<Graph>(&self.world.system_graph_json())
            .map(|graph| {
                graph
                    .systems
                    .into_iter()
                    .map(|system| (system.name, system.writes))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The job system an [`EcsSource`] gives a world its build left in `ExecutorMode::Parallel`.
/// A world in `ExecutorMode::Deterministic` is given none, so the serial run stays serial.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EcsJobs {
    /// A pool with the run's worker count (`euc_kernel::JobSystem::new(workers)`): each wave's
    /// function systems run at once on real threads, in whatever order they finish.
    #[default]
    Threads,
    /// A pool that starts a wave's jobs in an order drawn from `seed` (`JobMode::Shuffle`): a
    /// legal order that is the same on every machine. Probe for a seed that starts a wave's
    /// later system first, and a wave-order dependence fails on every run instead of by race.
    Shuffle { seed: u64 },
    /// The build sets its own job system, or none; the checker leaves the world as built.
    FromBuild,
}

/// A [`SimSource`] that builds a `euc_ecs` world for a worker count.
pub struct EcsSource<F> {
    pub name: String,
    pub build: F,
    /// The job system a Parallel world gets (VER-30). It replaces one the build set, unless
    /// it is [`EcsJobs::FromBuild`].
    pub jobs: EcsJobs,
}

impl<F: Fn(usize) -> euc_ecs::World> EcsSource<F> {
    /// A source whose Parallel worlds run on a pool of the run's worker count.
    pub fn new(name: impl Into<String>, build: F) -> Self {
        Self {
            name: name.into(),
            build,
            jobs: EcsJobs::default(),
        }
    }

    /// The same source with another job system for its Parallel worlds.
    pub fn with_jobs(mut self, jobs: EcsJobs) -> Self {
        self.jobs = jobs;
        self
    }

    /// A run with `workers` workers, as [`SimSource::start`] gives it, with its pool in view.
    pub fn start_ecs(&self, workers: usize) -> EcsRun {
        let mut world = (self.build)(workers);
        let jobs = match (world.executor(), self.jobs) {
            (euc_ecs::ExecutorMode::Deterministic, _) | (_, EcsJobs::FromBuild) => None,
            (euc_ecs::ExecutorMode::Parallel, EcsJobs::Threads) => {
                Some(euc_kernel::JobSystem::new(workers.max(1)))
            }
            (euc_ecs::ExecutorMode::Parallel, EcsJobs::Shuffle { seed }) => Some(
                euc_kernel::JobSystem::with_mode(0, euc_kernel::JobMode::Shuffle { seed }),
            ),
        }
        .map(Arc::new);
        if let Some(jobs) = &jobs {
            world.set_job_system(Arc::clone(jobs));
        }
        EcsRun { world, jobs }
    }
}

impl<F: Fn(usize) -> euc_ecs::World> SimSource for EcsSource<F> {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn start(&self, workers: usize) -> Result<Box<dyn SimRun>, VerifyError> {
        Ok(Box::new(self.start_ecs(workers)))
    }
}

/// How to check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeterminismCheck {
    /// Ticks to step after the start (`verify.determinism_smoke_ticks`).
    pub ticks: u64,
    /// The two worker counts compared: 1 and N.
    pub workers: [usize; 2],
    /// Cosmetic components left out of the hashes.
    pub ignore: Vec<String>,
}

impl DeterminismCheck {
    /// The pre-merge smoke: the project's tick count, one worker against every core (at least
    /// two).
    pub fn smoke(settings: &VerifySettings) -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get().max(2));
        Self {
            ticks: settings.determinism_smoke_ticks,
            workers: [1, cores],
            ignore: Vec::new(),
        }
    }
}

/// One entity whose component differs between the runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityDiff {
    pub entity: u32,
    pub workers_1: Option<String>,
    pub workers_n: Option<String>,
}

/// One component that differs between the runs at the divergent tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentDiff {
    pub component: String,
    /// Entities that differ, the first `ENTITIES_PER_COMPONENT`.
    pub entities: Vec<EntityDiff>,
    /// How many entities differ in all.
    pub differing: usize,
}

/// Where two runs first differ.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Divergence {
    /// Ticks stepped when the states first differed; 0 is the start.
    pub tick: u64,
    pub components: Vec<ComponentDiff>,
    /// Systems that write a divergent component.
    pub systems: Vec<String>,
    /// Both states at that tick, as JSON, for the repro bundle.
    pub states: [String; 2],
}

/// The checker's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeterminismReport {
    pub scenario: String,
    pub workers: [usize; 2],
    /// Ticks stepped by both runs (up to and including a divergence).
    pub ticks_run: u64,
    pub divergence: Option<Divergence>,
    pub duration_ms: u64,
}

impl DeterminismReport {
    pub fn passed(&self) -> bool {
        self.divergence.is_none()
    }

    /// One line: what diverged where, or that it held.
    pub fn summary(&self) -> String {
        match &self.divergence {
            None => format!(
                "{}: deterministic over {} ticks with {} and {} workers",
                self.scenario, self.ticks_run, self.workers[0], self.workers[1]
            ),
            Some(divergence) => {
                let components: Vec<String> = divergence
                    .components
                    .iter()
                    .map(|c| {
                        let entities: Vec<String> =
                            c.entities.iter().map(|e| e.entity.to_string()).collect();
                        format!("{} (entities {})", c.component, entities.join(", "))
                    })
                    .collect();
                format!(
                    "{}: diverged at tick {} between {} and {} workers in {}{}",
                    self.scenario,
                    divergence.tick,
                    self.workers[0],
                    self.workers[1],
                    components.join("; "),
                    if divergence.systems.is_empty() {
                        String::new()
                    } else {
                        format!(", written by {}", divergence.systems.join(", "))
                    }
                )
            }
        }
    }

    /// A `Nondeterminism` finding when the runs diverged. Its identity is the scenario and the
    /// components, so the same divergence found again counts as a repeat.
    pub fn finding(&self) -> Option<FindingDraft> {
        let divergence = self.divergence.as_ref()?;
        let mut identity = vec![self.scenario.clone()];
        identity.extend(divergence.components.iter().map(|c| c.component.clone()));
        let mut draft = FindingDraft::new(FindingKind::Nondeterminism, self.summary(), identity);
        draft.severity = Some(Severity::Blocker);
        draft.log = divergence
            .components
            .iter()
            .flat_map(|c| {
                c.entities.iter().map(move |e| {
                    format!(
                        "tick {} {} entity {}: workers {} {:?}, workers {} {:?}",
                        divergence.tick,
                        c.component,
                        e.entity,
                        self.workers[0],
                        e.workers_1,
                        self.workers[1],
                        e.workers_n
                    )
                })
            })
            .collect();
        Some(draft)
    }
}

/// Runs `source` with both worker counts in lockstep for `check.ticks` ticks.
pub fn check_determinism(
    source: &dyn SimSource,
    check: &DeterminismCheck,
) -> Result<DeterminismReport, VerifyError> {
    let started = Instant::now();
    let mut runs = [
        source.start(check.workers[0])?,
        source.start(check.workers[1])?,
    ];
    let mut tick = 0;
    loop {
        let states = [runs[0].state()?, runs[1].state()?];
        let hashes = [
            states[0].component_hashes(&check.ignore),
            states[1].component_hashes(&check.ignore),
        ];
        if hashes[0] != hashes[1] {
            let names: BTreeSet<&String> = hashes[0].keys().chain(hashes[1].keys()).collect();
            let components: Vec<ComponentDiff> = names
                .into_iter()
                .filter(|name| hashes[0].get(*name) != hashes[1].get(*name))
                .map(|name| {
                    let all = states[0].entity_diff(&states[1], name);
                    ComponentDiff {
                        component: name.clone(),
                        differing: all.len(),
                        entities: all.into_iter().take(ENTITIES_PER_COMPONENT).collect(),
                    }
                })
                .collect();
            let systems = runs[0]
                .writers()
                .into_iter()
                .filter(|(_, writes)| {
                    writes
                        .iter()
                        .any(|w| components.iter().any(|c| &c.component == w))
                })
                .map(|(name, _)| name)
                .collect();
            let json = |state: &SimState| serde_json::to_string(state).unwrap_or_default();
            return Ok(DeterminismReport {
                scenario: source.name(),
                workers: check.workers,
                ticks_run: tick,
                divergence: Some(Divergence {
                    tick,
                    components,
                    systems,
                    states: [json(&states[0]), json(&states[1])],
                }),
                duration_ms: started.elapsed().as_millis() as u64,
            });
        }
        if tick >= check.ticks {
            break;
        }
        runs[0].step()?;
        runs[1].step()?;
        tick += 1;
    }
    Ok(DeterminismReport {
        scenario: source.name(),
        workers: check.workers,
        ticks_run: tick,
        divergence: None,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ECS-24: the checker reads a world's state view, so a cosmetic component is not a
    /// component the run compares, and a sim component still is.
    #[test]
    fn an_ecs_run_leaves_cosmetic_components_out() {
        #[derive(Clone, Serialize, Deserialize)]
        struct Lag(f32);
        impl euc_ecs::Component for Lag {}
        #[derive(Clone, Serialize, Deserialize)]
        struct Heat(i32);
        impl euc_ecs::Component for Heat {}
        let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
        world.register_reflected::<Heat>("Heat");
        world.register_reflected_cosmetic::<Lag>("Lag");
        let e = world.spawn();
        world.insert(e, Heat(3)).unwrap();
        world.insert(e, Lag(0.5)).unwrap();
        let run = EcsRun { world, jobs: None };
        let state = run.state().unwrap();
        assert!(state.components.contains_key("Heat"));
        assert!(!state.components.contains_key("Lag"));
    }

    #[test]
    fn snapshots_read_and_hash_per_component() {
        let text = r#"(generations:[0,1],alive:[true,true],columns:[(type_name:"Heat",rows:[Some("(1.0)"),None]),(type_name:"Sparkle",rows:[None,Some("(2)")])])"#;
        let state = SimState::from_snapshot_ron(text).unwrap();
        assert_eq!(state.components["Heat"][0].as_deref(), Some("(1.0)"));
        let hashes = state.component_hashes(&["Sparkle".to_string()]);
        assert_eq!(
            hashes.keys().collect::<Vec<_>>(),
            [&ENTITIES.to_string(), &"Heat".to_string()]
        );
        let mut other = state.clone();
        other.components.get_mut("Heat").unwrap()[0] = Some("(1.5)".into());
        assert_ne!(other.component_hashes(&[])["Heat"], hashes["Heat"]);
        assert_eq!(other.component_hashes(&[])[ENTITIES], hashes[ENTITIES]);
        let diff = state.entity_diff(&other, "Heat");
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].entity, 0);
        assert!(SimState::from_snapshot_ron("not ron").is_err());
    }

    #[test]
    fn free_list_order_changes_the_entities_hash() {
        let text = |free: &str| {
            format!(r#"(generations:[1,1,1],alive:[false,true,false],{free}columns:[])"#)
        };
        let plain = SimState::from_snapshot_ron(&text("")).unwrap();
        assert_eq!(plain.free, None);
        // The hash of a snapshot without `free`, as before ECS-21.
        let mut before = Fnv::new();
        for (generation, alive) in [(1u32, false), (1, true), (1, false)] {
            before.write(&generation.to_le_bytes());
            before.write(&[u8::from(alive)]);
        }
        assert_eq!(plain.component_hashes(&[])[ENTITIES], before.finish());

        let ascending = SimState::from_snapshot_ron(&text("free:Some([0,2]),")).unwrap();
        assert_eq!(
            ascending, plain,
            "an ascending list is the same state as none"
        );
        let reordered = SimState::from_snapshot_ron(&text("free:Some([2,0]),")).unwrap();
        assert_eq!(reordered.free, Some(vec![2, 0]));
        assert_ne!(
            reordered.component_hashes(&[])[ENTITIES],
            plain.component_hashes(&[])[ENTITIES]
        );
        let diff = plain.entity_diff(&reordered, ENTITIES);
        assert_eq!(diff.len(), 1, "{diff:?}");
        assert_eq!(diff[0].entity, 0);
        assert!(diff[0].workers_1.as_deref().unwrap().contains("position 0"));
        assert!(plain.entity_diff(&plain.clone(), ENTITIES).is_empty());
    }
}
