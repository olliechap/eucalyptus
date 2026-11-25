//! The CPU side of the runtime: live effects, the particle page heap, budgets, significance and
//! the fixed-step spawn schedule. The GPU feature reads a [`StepJob`] list per step.

use euc_math::{Quat, Rng, StreamId, WorldPos};
use euc_renderer::mesh::RangeAllocator;

use crate::attach::{Attachment, SpawnVfx, VfxAttach};
use crate::params::{loaded_params, LoadedParams, Row, VfxParams};
use crate::settings::VfxSettings;
use crate::VfxError;
use euc_vfx_graph::{
    compile_kernel, CompiledEmitter, CompiledSystem, FusedKernel, ModuleRegistry, VfxAssetError,
    VfxCategory, VfxCompileError, VfxGraph, VfxSystem, EMITTER_PARAMS_BYTES, MAX_USER_PARAMS,
};

/// Particles per heap page. Each emitter instance owns whole pages.
pub const PAGE_PARTICLES: u32 = 4096;
/// GPU bytes of one particle (position and age, velocity and lifetime, size and a random value).
pub const PARTICLE_BYTES: u64 = 48;
/// Heap bytes per particle: the particle plus its free-list entry.
pub const BYTES_PER_PARTICLE: u64 = PARTICLE_BYTES + 4;
/// Most emitter instances alive at once.
pub const MAX_RECORDS: u32 = 4096;
/// Fixed steps an effect outside every view keeps simulating before it sleeps (one second at
/// 60 Hz), so an effect the camera turns away from and back to does not visibly pause.
pub const OFFSCREEN_GRACE_STEPS: u32 = 60;
/// The most [`VfxWorld::set_spawn_scale`] multiplies an effect's spawn counts by.
pub const MAX_SPAWN_SCALE: f32 = 16.0;
/// Fixed steps an effect keeps its LOD before significance may raise it again (half a second
/// at 60 Hz), so an effect near the line does not flap. Lowering it over budget never waits.
const LOD_DWELL_STEPS: u64 = 30;
/// Significance raises effects back to LOD 0 only while their category stays under this share
/// of its budget.
const PROMOTE_HEADROOM: f64 = 0.8;
/// When its category is full, an effect at LOD 1 trades places with one at LOD 0 that it
/// outscores this many times over.
const SWAP_RATIO: f64 = 2.0;

/// How much an effect matters: its importance, how much of the screen its bounds cover, how
/// near it is, and twice that when a view saw it at the last step.
fn significance(importance: VfxImportance, bounds_m: f32, distance: f64, seen: bool) -> f64 {
    let r = f64::from(bounds_m).max(0.01);
    let d = distance.max(0.0);
    let coverage = (r / d.max(r)).powi(2);
    let proximity = 1.0 / (1.0 + d);
    importance.weight() * coverage * proximity * if seen { 2.0 } else { 1.0 }
}

/// A view's frustum as six planes `[a, b, c, d]` relative to `origin` (inside when
/// `a·x + b·y + c·z + d ≥ 0`), as `euc_renderer::Mat4Ext::frustum_planes` gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrustum {
    pub origin: WorldPos,
    pub planes: [[f32; 4]; 6],
}

impl ViewFrustum {
    /// Whether any part of the box from `min` to `max` can be inside. Conservative: a box near
    /// a frustum corner may pass without being seen.
    pub fn sees_box(&self, min: WorldPos, max: WorldPos) -> bool {
        let (lo, hi) = (min.relative_to(self.origin), max.relative_to(self.origin));
        self.planes.iter().all(|p| {
            // The box corner furthest along the plane's normal.
            let x = if p[0] >= 0.0 { hi.x } else { lo.x };
            let y = if p[1] >= 0.0 { hi.y } else { lo.y };
            let z = if p[2] >= 0.0 { hi.z } else { lo.z };
            p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
        })
    }
}

/// A loaded effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VfxSystemId(pub u32);

/// A spawned effect. Stale ids are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VfxInstanceId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

impl VfxInstanceId {
    /// The id as one number, for tools that name instances across calls.
    pub fn to_bits(self) -> u64 {
        (self.generation as u64) << 32 | self.index as u64
    }

    pub fn from_bits(bits: u64) -> Self {
        Self {
            index: bits as u32,
            generation: (bits >> 32) as u32,
        }
    }
}

/// The seed of one effect instance. Particles take every random value from it and their spawn
/// order, so the same seed gives the same particles on every client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VfxSeed(pub u64);

impl VfxSeed {
    /// Derives a seed from replicated identifiers so all clients agree without extra bandwidth.
    /// `entity_bits` is the entity's raw id.
    pub fn from_event(event_id: u64, tick: u64, entity_bits: u64) -> VfxSeed {
        let mixed = event_id ^ tick.rotate_left(21) ^ entity_bits.rotate_left(42);
        VfxSeed(Rng::stream(mixed, StreamId::from_name("vfx.event")).next_u64())
    }

    /// The two-word GPU key of one emitter of the instance.
    pub fn emitter_key(self, emitter: usize) -> [u32; 2] {
        let mut rng = Rng::stream(self.0, StreamId::from_name("vfx.emitter"));
        for _ in 0..emitter {
            rng.next_u64();
        }
        [rng.next_u32(), rng.next_u32()]
    }
}

/// How much an effect matters when budgets are tight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VfxImportance {
    #[default]
    Normal,
    LocalPlayer,
    /// Made cheaper over budget but never culled.
    Critical,
    /// Draws a gameplay sight-blocking volume under the competitive smoke rules (VFX-11): never
    /// culled, lowered, scaled by tier or put to sleep, and not charged to its category.
    Occluding,
}

impl VfxImportance {
    fn weight(self) -> f64 {
        match self {
            VfxImportance::Normal => 1.0,
            VfxImportance::LocalPlayer => 4.0,
            VfxImportance::Critical | VfxImportance::Occluding => 16.0,
        }
    }
}

/// How [`VfxWorld::stop`] ends an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopMode {
    /// Remove it and its particles now.
    Immediate,
    /// Spawn no more; it ends when its particles have died.
    StopSpawning,
}

/// Where an effect is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VfxState {
    Running,
    /// Refused or removed to keep a budget.
    Culled,
    Finished,
}

/// What [`VfxWorld::instance`] reports.
#[derive(Clone, Debug, PartialEq)]
pub struct VfxInstanceInfo {
    pub state: VfxState,
    /// 0 is full detail; 1 halves capacity and spawn counts.
    pub lod: u8,
    /// Particle capacity per emitter.
    pub capacity: Vec<u32>,
    /// Fixed steps simulated so far.
    pub age_steps: u32,
}

/// Counts for tools and tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VfxStats {
    pub running: u32,
    pub lod1: u32,
    /// Effects culled since start.
    pub culled: u64,
    pub pages_used: u32,
    pub pages_total: u32,
    /// Particle capacity in use per category, by [`VfxCategory::index`].
    pub category_particles: [u32; 7],
    /// Fixed steps simulated since start.
    pub steps: u64,
    /// Running effects outside every view at the last step, which are not drawn.
    pub offscreen: u32,
    /// Offscreen effects past [`OFFSCREEN_GRACE_STEPS`], which are not simulated either.
    pub asleep: u32,
    /// Running effects that follow an entity or have an owner ([`VfxWorld::sync_ecs`]).
    pub attached: u32,
    /// Effects stopped since start because their owner, target or `Emitter` went away.
    pub orphaned_stopped: u64,
    /// Effects stopped since start because their target lost its `WorldTransform`.
    pub missing_transform: u64,
    /// Running emitters whose `Sprite` material names no Particle-domain instance, at the last
    /// build. They draw the default sprite in their blend.
    pub material_missing: u32,
    /// Parameter-block rows instances hold of their own because they set a value (VFX-18).
    pub param_rows: u32,
    /// Spawn parameters refused since start where no caller could be told: drained events,
    /// and values an effect's lowering refused at the step boundary. Each was logged.
    pub param_errors: u64,
    /// Occluding spawns refused from events and `Emitter`s since start (VFX-11): an
    /// `Occluding` effect with no occluder, or an occluder on another importance. Each was
    /// logged and drew nothing. A changed `Emitter::occluder` that no longer matches its
    /// importance ends its effect and is counted here too, as is an occluding event at a world
    /// position with no owner, which nothing could stop. So are an invalid occluder and one
    /// past [`crate::MAX_OCCLUDERS`] (VFX-22). A refused `Emitter` is tried again every frame
    /// but logged and counted once, until it spawns or changes.
    pub occluder_errors: u64,
    /// `SpawnVfx` events dropped since start because their effect is not loaded. Each was
    /// logged; the other events of the run still spawned.
    pub spawn_errors: u64,
    /// Occluding effects running with no particles because the heap, or the
    /// `vfx.occluding_particles` cap (VFX-22), had no room for them: their volumes still block
    /// sight, drawn in their flat colour (VFX-11 rule 2).
    pub unpainted_occluders: u32,
}

/// Where one running emitter's particles can be: a box in world axes around its effect.
#[derive(Clone, Debug, PartialEq)]
pub struct EmitterBounds {
    pub instance: VfxInstanceId,
    pub system: String,
    pub emitter: String,
    /// The effect's position.
    pub origin: WorldPos,
    pub min: WorldPos,
    pub max: WorldPos,
    /// The effect's authored `bounds_m`, a radius around its origin.
    pub declared_m: f32,
}

/// The limits in force.
#[derive(Clone, Debug, PartialEq)]
pub struct VfxBudgets {
    pub heap_pages: u32,
    pub category_particles: [Option<u32>; 7],
    pub tier_scale: f64,
    /// Occluding effects running, which no category budget counts (VFX-11).
    pub occluding_effects: u32,
    /// Their particle capacity.
    pub occluding_particles: u32,
}

/// One emitter instance's work for one fixed step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepJob {
    /// Index of the emitter instance's counters.
    pub record: u32,
    /// First particle slot in the heap.
    pub base: u32,
    pub capacity: u32,
    /// Index of the emitter's parameter block: its effect's, or the instance's own.
    pub params: u32,
    /// The first `vec4` of the instance's user block (VFX-18): its effect's, or its own.
    pub user: u32,
    /// The loaded effect, which picks its fused kernel.
    pub system: u32,
    /// The emitter's index in its effect, which the fused kernel switches on.
    pub emitter: u32,
    /// Particles to spawn this step.
    pub spawn: u32,
    /// The first step of this emitter instance: its slots need clearing.
    pub fresh: bool,
    pub position: WorldPos,
    pub rotation: Quat,
    pub key: [u32; 2],
    /// Particles spawned before this step, which numbers this step's particles.
    pub serial: u32,
    /// Whether the effect is inside a view, so its particles are drawn. Always for an occluding
    /// effect, which is never culled.
    pub drawn: bool,
    /// The effect is `Occluding` (VFX-11): its particles paint the smoke target, not the scene.
    pub occluding: bool,
}

/// One emitter run a view may draw ([`VfxWorld::draw_candidates`]): what a [`StepJob`] of it
/// will carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawCandidate {
    pub record: u32,
    pub params: u32,
    pub position: WorldPos,
    pub occluding: bool,
}

#[derive(Clone, Debug)]
struct Run {
    record: u32,
    page_first: u32,
    pages: u32,
    capacity: u32,
    key: [u32; 2],
    serial: u32,
    last_spawn: Option<u32>,
    fresh: bool,
    /// The instance's own parameter-block row, when it set a value.
    row: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Instance {
    spawn: SpawnVfx,
    pub(crate) position: WorldPos,
    pub(crate) rotation: Quat,
    /// What [`VfxWorld::sync_ecs`] keeps this effect tied to.
    pub(crate) attachment: Attachment,
    lod: u8,
    /// Particles the effect counts against its category budget: its capacities at its LOD.
    charge: u64,
    /// The step its LOD last changed.
    lod_since: u64,
    score: f64,
    start: Option<u64>,
    pub(crate) stopped: bool,
    runs: Vec<Run>,
    /// Steps in a row the effect has been outside every view.
    unseen: u32,
    /// Its user-parameter values (VFX-18), applied at the next step when `values_dirty`.
    pub(crate) values: VfxParams,
    pub(crate) values_dirty: bool,
    /// Its own user-block entry, when it set a value.
    pub(crate) user_entry: Option<u32>,
    /// Multiplies its spawn counts (VFX-12): weather turns an effect up and down with it.
    spawn_scale: f64,
}

impl Instance {
    pub(crate) fn system(&self) -> VfxSystemId {
        self.spawn.system
    }

    pub(crate) fn occluding(&self) -> bool {
        self.spawn.importance == VfxImportance::Occluding
    }

    pub(crate) fn occluder(&self) -> Option<crate::Occluder> {
        self.spawn.occluder
    }

    pub(crate) fn set_occluder(&mut self, occluder: crate::Occluder) {
        self.spawn.occluder = Some(occluder);
    }

    pub(crate) fn run_count(&self) -> usize {
        self.runs.len()
    }

    pub(crate) fn run_row(&self, k: usize) -> Option<u32> {
        self.runs.get(k).and_then(|r| r.row)
    }

    pub(crate) fn set_run_row(&mut self, k: usize, row: u32) {
        if let Some(run) = self.runs.get_mut(k) {
            run.row = Some(row);
        }
    }

    pub(crate) fn take_run_row(&mut self, k: usize) -> Option<u32> {
        self.runs.get_mut(k).and_then(|r| r.row.take())
    }
}

/// Emitter `k` of `system` as instance `run` sees it: its own row's, else its effect's.
fn emitter_of<'a>(
    rows: &'a [Row],
    system: &'a CompiledSystem,
    row: Option<u32>,
    k: usize,
) -> &'a CompiledEmitter {
    match row.and_then(|row| rows.get(row as usize)) {
        Some(Row::Instance(own)) => own,
        _ => &system.emitters[k],
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Slot {
    pub(crate) generation: u32,
    pub(crate) live: Option<Instance>,
    pub(crate) ended: Option<VfxState>,
    /// The run buffer of the slot's last effect, kept so a reused slot does not allocate.
    spare_runs: Vec<Run>,
}

/// Live effects and the particle heap.
pub struct VfxWorld {
    settings: VfxSettings,
    pub(crate) systems: Vec<CompiledSystem>,
    /// Each loaded effect's fused kernel, or why it did not compile.
    kernels: Vec<Result<FusedKernel, VfxCompileError>>,
    /// The first parameter-block row of each loaded effect.
    param_base: Vec<u32>,
    /// Each loaded effect's user parameters: `None` for one loaded without its graph.
    pub(crate) params: Vec<Option<LoadedParams>>,
    /// The parameter-block table: loaded effects' rows and instances' own (VFX-18).
    pub(crate) rows: Vec<Row>,
    pub(crate) free_rows: Vec<u32>,
    /// Rows rewritten since the GPU side last read them.
    pub(crate) dirty_rows: Vec<u32>,
    /// User-block entries, `MAX_USER_PARAMS` `vec4`s each. Entry 0 is zero, for effects whose
    /// kernel reads no parameter.
    pub(crate) user: Vec<[[f32; 4]; MAX_USER_PARAMS]>,
    pub(crate) free_user: Vec<u32>,
    pub(crate) dirty_user: Vec<u32>,
    /// Each loaded effect's user-block entry.
    pub(crate) user_entry: Vec<u32>,
    pub(crate) param_errors: u64,
    /// Occluding spawns refused where no caller could be told (VFX-11).
    pub(crate) occluder_errors: u64,
    /// `SpawnVfx` events dropped because `spawn_posed` refused them (an unknown effect).
    pub(crate) spawn_errors: u64,
    /// `(effect, parameter)` pairs already logged by `param_event_error`.
    pub(crate) param_logged: std::collections::BTreeSet<(u32, u32)>,
    pub(crate) slots: Vec<Slot>,
    /// The indices of the slots with a live effect, ascending: every per-step walk goes over
    /// these, not the whole table, so an idle frame costs the same whatever
    /// [`Self::reserve_instances`] reserved (VFX-21).
    pub(crate) live: Vec<u32>,
    free_slots: Vec<u32>,
    pages: RangeAllocator,
    free_records: Vec<u32>,
    category_use: [u64; 7],
    /// Particle capacity of the occluding effects, which no category counts.
    occluding_use: u64,
    /// Scratch for the significance pass: score and slot index.
    ranked: Vec<(f64, usize)>,
    ranked_low: Vec<(f64, usize)>,
    camera: WorldPos,
    views: Vec<ViewFrustum>,
    step: u64,
    culled: u64,
    last_jobs: Vec<StepJob>,
    heap_generation: u64,
    page_limit: u32,
    /// The instance of each `Emitter` entity, by `Entity::to_bits`.
    pub(crate) emitters: std::collections::BTreeMap<u64, crate::attach::EmitterLink>,
    /// Emitters whose occluding spawn was refused, with the change tick of the refusal: each is
    /// retried every frame, but logged and counted once until it spawns or its `Emitter`
    /// changes (VFX-22).
    pub(crate) refused_emitters: std::collections::BTreeMap<u64, u64>,
    /// `sync_ecs`'s query and scratch lists, kept between calls so a frame with no new
    /// `Emitter` allocates nothing (VFX invariant 6).
    pub(crate) sync_scratch: crate::attach::SyncScratch,
    pub(crate) orphaned_stopped: u64,
    pub(crate) missing_transform: u64,
}

impl Default for VfxWorld {
    fn default() -> Self {
        Self::new(VfxSettings::default())
    }
}

impl VfxWorld {
    pub fn new(settings: VfxSettings) -> Self {
        let pages = RangeAllocator::new(settings.heap_pages());
        Self {
            settings,
            systems: Vec::new(),
            kernels: Vec::new(),
            param_base: Vec::new(),
            params: Vec::new(),
            rows: Vec::new(),
            free_rows: Vec::new(),
            dirty_rows: Vec::new(),
            user: vec![[[0.0; 4]; MAX_USER_PARAMS]],
            free_user: Vec::new(),
            dirty_user: Vec::new(),
            user_entry: Vec::new(),
            param_errors: 0,
            occluder_errors: 0,
            spawn_errors: 0,
            param_logged: Default::default(),
            slots: Vec::new(),
            live: Vec::new(),
            free_slots: Vec::new(),
            pages,
            free_records: (0..MAX_RECORDS).rev().collect(),
            category_use: [0; 7],
            occluding_use: 0,
            ranked: Vec::new(),
            ranked_low: Vec::new(),
            camera: WorldPos::ORIGIN,
            views: Vec::new(),
            step: 0,
            culled: 0,
            last_jobs: Vec::new(),
            heap_generation: 0,
            page_limit: u32::MAX,
            emitters: std::collections::BTreeMap::new(),
            refused_emitters: std::collections::BTreeMap::new(),
            sync_scratch: Default::default(),
            orphaned_stopped: 0,
            missing_transform: 0,
        }
    }

    pub fn settings(&self) -> &VfxSettings {
        &self.settings
    }

    /// Replaces the settings. A new heap size rebuilds the heap and culls every live effect
    /// except occluding ones, which keep running and get their particles again if they fit.
    pub fn set_settings(&mut self, settings: VfxSettings) {
        self.settings = settings;
        self.rebuild_heap_if_resized();
    }

    /// Caps the heap below what the settings ask for, such as the GPU's largest buffer binding.
    pub fn set_page_limit(&mut self, pages: u32) {
        self.page_limit = pages.max(1);
        self.rebuild_heap_if_resized();
    }

    fn rebuild_heap_if_resized(&mut self) {
        let pages = self.settings.heap_pages().min(self.page_limit);
        if pages == self.pages.capacity() {
            return;
        }
        // Occluding effects stay and only their particles go (VFX-11 rule 2); every other
        // effect is culled.
        let mut occluding = Vec::new();
        for index in 0..self.slots.len() {
            if self.slots[index]
                .live
                .as_ref()
                .is_some_and(Instance::occluding)
            {
                self.drop_runs(index);
                occluding.push(index);
            } else {
                self.release(index, VfxState::Culled);
            }
        }
        self.pages = RangeAllocator::new(pages);
        self.heap_generation += 1;
        for index in occluding {
            let Some(mut instance) = self.slots[index].live.take() else {
                continue;
            };
            if !self.admit(&mut instance) {
                instance.runs.clear();
            }
            self.slots[index].live = Some(instance);
        }
    }

    /// Frees a running effect's pages, records and own parameter rows, keeping it running with
    /// no particles. Its parameter values apply again to whatever runs it gets next.
    fn drop_runs(&mut self, index: usize) {
        self.release_own_params(index);
        let Some(mut instance) = self.slots[index].live.take() else {
            return;
        };
        if instance.occluding() {
            self.occluding_use -= instance.charge;
        } else {
            let category = self.systems[instance.spawn.system.0 as usize]
                .category
                .index();
            self.category_use[category] -= instance.charge;
        }
        instance.charge = 0;
        for run in &instance.runs {
            self.pages.free(run.page_first, run.pages);
            self.free_records.push(run.record);
        }
        let runs = &instance.runs;
        self.last_jobs
            .retain(|j| !runs.iter().any(|r| r.record == j.record));
        instance.runs.clear();
        instance.values_dirty = !instance.values.is_empty();
        self.slots[index].live = Some(instance);
    }

    /// Bumped each time the heap is rebuilt, so the GPU side reallocates.
    pub fn heap_generation(&self) -> u64 {
        self.heap_generation
    }

    pub fn heap_pages(&self) -> u32 {
        self.pages.capacity()
    }

    /// Checks and loads an effect. It has no user parameters: load its graph with
    /// [`VfxWorld::load_graph`] to keep them.
    pub fn load(&mut self, system: &VfxSystem) -> Result<VfxSystemId, VfxAssetError> {
        let compiled = system.compile()?;
        let kernel = compile_kernel(&VfxGraph::from_v1(system), &ModuleRegistry::builtin());
        Ok(self.push_system(compiled, kernel, None, 0))
    }

    /// Loads an effect graph and keeps its user parameters (VFX-18). The graph is checked with
    /// the built-in modules, lowered at its defaults for the shared kernel and the draw, and its
    /// fused kernel compiled from the graph itself. Refuses two parameter names with one
    /// [`euc_vfx_graph::ParamId`], and more than [`MAX_USER_PARAMS`] parameters the fused
    /// kernel reads at run time.
    pub fn load_graph(&mut self, graph: &VfxGraph) -> Result<VfxSystemId, VfxError> {
        let registry = ModuleRegistry::builtin();
        let compiled = graph
            .compile(&registry)
            .map_err(|e| VfxError::Graph(Box::new(e)))?;
        let kernel = compile_kernel(graph, &registry);
        let (slots, folded) = match &kernel {
            Ok(k) => (k.user_params.clone(), k.folded.clone()),
            Err(_) => (Vec::new(), Vec::new()),
        };
        let loaded = loaded_params(graph, &slots, &folded)?;
        let entry = if loaded.slots.is_empty() {
            0
        } else {
            let entry = self.user.len() as u32;
            let defaults = VfxParams::default();
            self.user.push(std::array::from_fn(|slot| {
                if slot < loaded.slots.len() {
                    loaded.slot_value(slot, &defaults)
                } else {
                    [0.0; 4]
                }
            }));
            entry
        };
        Ok(self.push_system(compiled, kernel, Some(loaded), entry))
    }

    fn push_system(
        &mut self,
        compiled: CompiledSystem,
        kernel: Result<FusedKernel, VfxCompileError>,
        params: Option<LoadedParams>,
        user_entry: u32,
    ) -> VfxSystemId {
        let id = self.systems.len() as u32;
        self.kernels.push(kernel);
        self.param_base.push(self.rows.len() as u32);
        self.rows
            .extend((0..compiled.emitters.len() as u32).map(|k| Row::System(id, k)));
        self.params.push(params);
        self.user_entry.push(user_entry);
        self.systems.push(compiled);
        VfxSystemId(id)
    }

    pub(crate) fn loaded_params(&self, system: VfxSystemId) -> Option<&LoadedParams> {
        self.params.get(system.0 as usize).and_then(Option::as_ref)
    }

    /// One parameter-block row by index, as [`VfxWorld::emitter_params`] lists it.
    pub fn param_row(&self, row: u32) -> [f32; EMITTER_PARAMS_BYTES / 4] {
        match self.rows.get(row as usize) {
            Some(Row::System(system, k)) => {
                self.systems[*system as usize].emitters[*k as usize].params
            }
            Some(Row::Instance(own)) => own.params,
            Some(Row::Free) | None => [0.0; EMITTER_PARAMS_BYTES / 4],
        }
    }

    /// Rows in the parameter-block table.
    pub fn param_row_count(&self) -> usize {
        self.rows.len()
    }

    /// Every user-block entry, `MAX_USER_PARAMS` `vec4`s each.
    pub fn user_block(&self) -> &[[[f32; 4]; MAX_USER_PARAMS]] {
        &self.user
    }

    /// Hands the rows and user-block entries rewritten since the last call to `row` and
    /// `entry`, each once, so the GPU side rewrites only those.
    pub(crate) fn take_param_updates(
        &mut self,
        mut row: impl FnMut(u32),
        mut entry: impl FnMut(u32),
    ) {
        self.dirty_rows.sort_unstable();
        self.dirty_rows.dedup();
        for &r in &self.dirty_rows {
            row(r);
        }
        self.dirty_rows.clear();
        self.dirty_user.sort_unstable();
        self.dirty_user.dedup();
        for &e in &self.dirty_user {
            entry(e);
        }
        self.dirty_user.clear();
    }

    /// The renderers the loaded effects' emitters draw with.
    pub fn loaded_renderers(&self) -> std::collections::BTreeSet<euc_vfx_graph::VfxRenderer> {
        self.systems
            .iter()
            .flat_map(|s| s.emitters.iter().map(|e| e.renderer))
            .collect()
    }

    /// How many effects are loaded; their ids run from 0.
    pub fn system_count(&self) -> u32 {
        self.systems.len() as u32
    }

    /// A loaded effect's fused kernel (VFX-04), or why it did not compile.
    pub fn kernel(&self, id: VfxSystemId) -> Option<&Result<FusedKernel, VfxCompileError>> {
        self.kernels.get(id.0 as usize)
    }

    /// Every parameter-block row, in parameter-index order: loaded emitters' and instances'
    /// own (VFX-18). A pooled row is zero.
    pub fn emitter_params(&self) -> Vec<[f32; EMITTER_PARAMS_BYTES / 4]> {
        (0..self.rows.len() as u32)
            .map(|row| self.param_row(row))
            .collect()
    }

    /// The parameter-block index and compiled emitter of every emitter of a running or queued
    /// effect, by index, each once: its effect's rows, and its own rows when it set a value.
    pub fn live_emitters(&self) -> Vec<(u32, &CompiledEmitter)> {
        let mut out: std::collections::BTreeMap<u32, &CompiledEmitter> = Default::default();
        for instance in self.live_instances() {
            let system = instance.spawn.system.0 as usize;
            for (k, emitter) in self.systems[system].emitters.iter().enumerate() {
                out.insert(self.param_base[system] + k as u32, emitter);
            }
            for run in &instance.runs {
                if let Some(row) = run.row
                    && let Some(Row::Instance(own)) = self.rows.get(row as usize)
                {
                    out.insert(row, own);
                }
            }
        }
        out.into_iter().collect()
    }

    /// Each emitter run the next step may draw: every live effect's runs except a sleeping
    /// effect's, which the step leaves out (VFX-26: the translucency queue's items are made at
    /// build, before the frame's steps). In slot order, then emitter order.
    pub fn draw_candidates(&self) -> Vec<DrawCandidate> {
        let mut out = Vec::new();
        for instance in self.live_instances() {
            let occluding = instance.occluding();
            if !occluding && instance.unseen > OFFSCREEN_GRACE_STEPS {
                continue;
            }
            let params = self.param_base[instance.spawn.system.0 as usize];
            for (k, run) in instance.runs.iter().enumerate() {
                out.push(DrawCandidate {
                    record: run.record,
                    params: run.row.unwrap_or(params + k as u32),
                    position: instance.position,
                    occluding,
                });
            }
        }
        out
    }

    /// Every emitter run whose particles may be in a view this frame (as
    /// [`Self::draw_candidates`]: sleeping effects are left out): its first heap slot, its
    /// capacity and its parameter row. The fog's smoke reads these (ENV-18).
    pub fn particle_runs(&self) -> Vec<(u32, u32, u32)> {
        let mut out = Vec::new();
        for instance in self.live_instances() {
            if !instance.occluding() && instance.unseen > OFFSCREEN_GRACE_STEPS {
                continue;
            }
            let params = self.param_base[instance.spawn.system.0 as usize];
            for (k, run) in instance.runs.iter().enumerate() {
                out.push((
                    run.page_first * PAGE_PARTICLES,
                    run.capacity,
                    run.row.unwrap_or(params + k as u32),
                ));
            }
        }
        out
    }

    /// The views effects are drawn in. An effect outside all of them is not drawn, and after
    /// [`OFFSCREEN_GRACE_STEPS`] not simulated; with no views every effect counts as seen.
    pub fn set_views(&mut self, views: Vec<ViewFrustum>) {
        self.views = views;
    }

    /// Where significance is measured from: the main camera.
    pub fn set_camera(&mut self, position: WorldPos) {
        self.camera = position;
    }

    /// Where significance is measured from, as last set.
    pub fn camera(&self) -> WorldPos {
        self.camera
    }

    /// Spawns an effect. Over budget it may start at LOD 1, cull cheaper effects, or be culled
    /// itself; [`VfxWorld::instance`] reports which. An [`VfxAttach::Entity`] effect starts at
    /// its offset from the origin until [`VfxWorld::sync_ecs`] moves it; the ECS drain resolves
    /// the entity's pose first.
    pub fn spawn(&mut self, spawn: SpawnVfx) -> Result<VfxInstanceId, VfxError> {
        let (position, rotation) = match spawn.at {
            VfxAttach::World { position, rotation } => (position, rotation),
            VfxAttach::Entity { offset, .. } => {
                (WorldPos::ORIGIN.offset(offset.translation), offset.rotation)
            }
        };
        self.spawn_posed(spawn, position, rotation, None)
    }

    /// Spawns an effect at a pose the caller resolved, with the attachment `sync_ecs` keeps.
    pub(crate) fn spawn_posed(
        &mut self,
        spawn: SpawnVfx,
        position: WorldPos,
        rotation: Quat,
        on_end: Option<StopMode>,
    ) -> Result<VfxInstanceId, VfxError> {
        if self.systems.get(spawn.system.0 as usize).is_none() {
            return Err(VfxError::UnknownSystem(spawn.system));
        }
        self.check_params(spawn.system, &spawn.params)?;
        if (spawn.importance == VfxImportance::Occluding) != spawn.occluder.is_some() {
            return Err(VfxError::OccluderMismatch);
        }
        if let Some(occluder) = &spawn.occluder {
            if !occluder.is_valid() {
                return Err(VfxError::InvalidOccluder);
            }
            let running = self
                .slots
                .iter()
                .filter(|slot| slot.live.as_ref().is_some_and(Instance::occluding))
                .count();
            if running >= crate::MAX_OCCLUDERS {
                return Err(VfxError::TooManyOccluders {
                    max: crate::MAX_OCCLUDERS,
                });
            }
        }
        let index = match self.free_slots.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.generation = slot.generation.wrapping_add(1);
                index
            }
            None => {
                self.slots.push(Slot::default());
                self.slots.len() as u32 - 1
            }
        };
        let distance = position.distance(self.camera);
        let bounds_m = self.systems[spawn.system.0 as usize].bounds_m;
        let score = significance(spawn.importance, bounds_m, distance, false);
        let attachment = Attachment::of(&spawn, on_end);
        let values = spawn.params;
        let slot = &mut self.slots[index as usize];
        let mut instance = Instance {
            values,
            values_dirty: !values.is_empty(),
            user_entry: None,
            spawn_scale: 1.0,
            spawn,
            position,
            rotation,
            attachment,
            lod: 0,
            charge: 0,
            lod_since: self.step,
            score,
            start: None,
            stopped: false,
            runs: std::mem::take(&mut slot.spare_runs),
            unseen: 0,
        };
        slot.ended = None;
        let id = VfxInstanceId {
            index,
            generation: slot.generation,
        };
        if self.admit(&mut instance) {
            self.slots[index as usize].live = Some(instance);
            self.mark_live(index);
        } else if instance.occluding() {
            // Opacity never depends on the heap (VFX-11 rule 2): with no pages the effect runs
            // with no particles, and its volume draws in its flat colour.
            instance.runs.clear();
            self.slots[index as usize].live = Some(instance);
            self.mark_live(index);
        } else {
            self.culled += 1;
            let slot = &mut self.slots[index as usize];
            slot.ended = Some(VfxState::Culled);
            instance.runs.clear();
            slot.spare_runs = instance.runs;
            self.free_slots.push(index);
        }
        Ok(id)
    }

    /// Pre-sizes the slot table, its free list and each slot's run buffer for `n` live effects,
    /// so spawning up to `n` never allocates a slot. The client calls it with its spawn limit.
    pub fn reserve_instances(&mut self, n: u32) {
        let emitters = self
            .systems
            .iter()
            .map(|s| s.emitters.len())
            .max()
            .unwrap_or(1);
        let have = self.slots.len() as u32;
        if n > have {
            self.slots.reserve((n - have) as usize);
            self.free_slots.reserve((n - have) as usize);
            for _ in have..n {
                self.slots.push(Slot::default());
            }
            // Popped from the end, so the lowest new index is used first.
            self.free_slots.extend((have..n).rev());
        }
        self.free_slots.reserve(self.slots.len());
        // The live list holds at most every slot, so spawning into the reservation never grows
        // it (VFX invariant 6).
        self.live
            .reserve(self.slots.len().saturating_sub(self.live.len()));
        for slot in &mut self.slots {
            if slot.live.is_none() {
                slot.spare_runs.reserve(emitters);
            }
        }
    }

    /// Slots in the table: live, ended and spare. Grows only when every slot is in use.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Ends an effect. An occluding effect ends at once whatever `mode` says: its volume stops
    /// blocking sight in the same frame gameplay removes it, and leftover paint would draw nothing
    /// (VFX-11).
    pub fn stop(&mut self, id: VfxInstanceId, mode: StopMode) {
        if let Some(index) = self.live_index(id) {
            self.stop_index(index, mode);
        }
    }

    pub(crate) fn stop_index(&mut self, index: usize, mode: StopMode) {
        let Some(instance) = self.slots[index].live.as_mut() else {
            return;
        };
        match mode {
            StopMode::StopSpawning if !instance.occluding() => instance.stopped = true,
            _ => self.release(index, VfxState::Finished),
        }
    }

    /// Moves an effect. Particles already spawned stay in world space.
    /// Multiplies a running effect's spawn counts from the next step: 0 spawns nothing, 1 is
    /// the effect as authored. Kept between 0 and [`MAX_SPAWN_SCALE`]; a value that is not a
    /// number is refused.
    pub fn set_spawn_scale(&mut self, id: VfxInstanceId, scale: f32) -> Result<(), VfxError> {
        if scale.is_nan() {
            return Err(VfxError::BadSpawnScale);
        }
        let index = self.live_index(id).ok_or(VfxError::UnknownInstance(id))?;
        if let Some(instance) = self.slots[index].live.as_mut() {
            instance.spawn_scale = f64::from(scale.clamp(0.0, MAX_SPAWN_SCALE));
        }
        Ok(())
    }

    /// Whether `id` is an effect that has not ended.
    pub fn is_running(&self, id: VfxInstanceId) -> bool {
        self.live_index(id).is_some()
    }

    /// A running effect's spawn scale.
    pub fn spawn_scale(&self, id: VfxInstanceId) -> Option<f32> {
        let index = self.live_index(id)?;
        self.slots[index]
            .live
            .as_ref()
            .map(|i| i.spawn_scale as f32)
    }

    pub fn set_transform(&mut self, id: VfxInstanceId, position: WorldPos, rotation: Quat) {
        if let Some(index) = self.live_index(id)
            && let Some(instance) = self.slots[index].live.as_mut()
        {
            instance.position = position;
            instance.rotation = rotation;
        }
    }

    pub fn instance(&self, id: VfxInstanceId) -> Option<VfxInstanceInfo> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        if let Some(state) = slot.ended {
            return Some(VfxInstanceInfo {
                state,
                lod: 0,
                capacity: Vec::new(),
                age_steps: 0,
            });
        }
        let instance = slot.live.as_ref()?;
        Some(VfxInstanceInfo {
            state: VfxState::Running,
            lod: instance.lod,
            capacity: instance.runs.iter().map(|r| r.capacity).collect(),
            age_steps: instance.start.map_or(0, |s| (self.step - s) as u32),
        })
    }

    /// `(record, first slot, capacity)` per emitter of a running effect.
    pub fn records(&self, id: VfxInstanceId) -> Option<Vec<(u32, u32, u32)>> {
        let index = self.live_index(id)?;
        let instance = self.slots[index].live.as_ref()?;
        Some(
            instance
                .runs
                .iter()
                .map(|r| (r.record, r.page_first * PAGE_PARTICLES, r.capacity))
                .collect(),
        )
    }

    pub fn stats(&self) -> VfxStats {
        let live = self.live_instances();
        let (mut running, mut lod1, mut offscreen, mut asleep, mut attached) = (0, 0, 0, 0, 0);
        for instance in live {
            running += 1;
            attached += instance.attachment.is_attached() as u32;
            lod1 += (instance.lod == 1) as u32;
            offscreen += (instance.unseen > 0) as u32;
            asleep += (!instance.occluding() && instance.unseen > OFFSCREEN_GRACE_STEPS) as u32;
        }
        VfxStats {
            running,
            lod1,
            culled: self.culled,
            pages_used: self.pages.capacity() - self.pages.free_units(),
            pages_total: self.pages.capacity(),
            category_particles: self.category_use.map(|v| v.min(u32::MAX as u64) as u32),
            steps: self.step,
            offscreen,
            asleep,
            attached,
            orphaned_stopped: self.orphaned_stopped,
            missing_transform: self.missing_transform,
            material_missing: 0,
            param_rows: self.param_rows(),
            param_errors: self.param_errors,
            occluder_errors: self.occluder_errors,
            spawn_errors: self.spawn_errors,
            unpainted_occluders: self
                .live_instances()
                .filter(|i| i.occluding() && i.runs.is_empty())
                .count() as u32,
        }
    }

    /// The bounds of every running emitter, for the emitter-bounds debug view and tools.
    pub fn emitter_bounds(&self) -> Vec<EmitterBounds> {
        let mut out = Vec::new();
        for (index, slot) in self.slots.iter().enumerate() {
            let Some(instance) = slot.live.as_ref() else {
                continue;
            };
            let system = &self.systems[instance.spawn.system.0 as usize];
            let at = instance.position;
            for k in 0..system.emitters.len() {
                let row = instance.runs.get(k).and_then(|r| r.row);
                let emitter = emitter_of(&self.rows, system, row, k);
                let (min, max) = emitter.local_bounds();
                let offset = |v: [f32; 3]| at.offset(euc_math::Vec3::new(v[0], v[1], v[2]));
                out.push(EmitterBounds {
                    instance: VfxInstanceId {
                        index: index as u32,
                        generation: slot.generation,
                    },
                    system: system.name.clone(),
                    emitter: emitter.name.clone(),
                    origin: at,
                    min: offset(min),
                    max: offset(max),
                    declared_m: system.bounds_m,
                });
            }
        }
        out
    }

    pub fn budgets(&self) -> VfxBudgets {
        VfxBudgets {
            heap_pages: self.pages.capacity(),
            category_particles: self.settings.budgets,
            tier_scale: self.settings.tier.scale(),
            occluding_effects: self
                .slots
                .iter()
                .filter_map(|s| s.live.as_ref())
                .filter(|i| i.occluding())
                .count() as u32,
            occluding_particles: self.occluding_use.min(u32::MAX as u64) as u32,
        }
    }

    /// Fixed steps simulated since start.
    pub fn step_count(&self) -> u64 {
        self.step
    }

    /// Jumps the step counter forward without simulating, when a frame falls too far behind.
    pub fn skip_to(&mut self, step: u64) {
        self.step = self.step.max(step);
    }

    /// The jobs of the last planned step, which is what the renderer draws.
    pub fn last_jobs(&self) -> &[StepJob] {
        &self.last_jobs
    }

    /// Plans one fixed step: what each live emitter spawns, and which effects have ended.
    pub fn plan_step(&mut self) -> Vec<StepJob> {
        self.apply_params();
        self.rank();
        let scale_tier = self.settings.tier.scale();
        let mut jobs = Vec::new();
        let mut ended = Vec::new();
        for &live in &self.live {
            let index = live as usize;
            let Some(instance) = self.slots[index].live.as_mut() else {
                continue;
            };
            let system = &self.systems[instance.spawn.system.0 as usize];
            let rows = &self.rows;
            let runs = &instance.runs;
            let seen = self.views.is_empty()
                || (0..system.emitters.len()).any(|k| {
                    let row = runs.get(k).and_then(|r| r.row);
                    let (min, max) = emitter_of(rows, system, row, k).local_bounds();
                    let at = instance.position;
                    let offset = |v: [f32; 3]| at.offset(euc_math::Vec3::new(v[0], v[1], v[2]));
                    let (min, max) = (offset(min), offset(max));
                    self.views.iter().any(|view| view.sees_box(min, max))
                });
            instance.unseen = if seen {
                0
            } else {
                instance.unseen.saturating_add(1)
            };
            // Occluding smoke never sleeps and ignores tier and LOD (VFX-11 rule 4).
            let occluding = instance.occluding();
            let asleep = !occluding && instance.unseen > OFFSCREEN_GRACE_STEPS;
            let params = self.param_base[instance.spawn.system.0 as usize];
            let user = instance
                .user_entry
                .unwrap_or(self.user_entry[instance.spawn.system.0 as usize])
                * MAX_USER_PARAMS as u32;
            let start = *instance.start.get_or_insert(self.step);
            let step = (self.step - start).min(u32::MAX as u64) as u32;
            let detail = if occluding {
                1.0
            } else {
                scale_tier * if instance.lod == 1 { 0.5 } else { 1.0 }
            };
            let scale = detail * instance.spawn_scale;
            let mut done = true;
            for (k, run) in instance.runs.iter_mut().enumerate() {
                let emitter = emitter_of(rows, system, run.row, k);
                let spawn = if instance.stopped {
                    0
                } else {
                    emitter.spawn_count(step, scale)
                };
                if spawn > 0 && !asleep {
                    run.last_spawn = Some(step);
                }
                let spawning =
                    !instance.stopped && emitter.last_spawn_step().is_none_or(|last| step < last);
                let alive = run
                    .last_spawn
                    .is_some_and(|last| step <= last + emitter.max_life_steps + 1);
                done &= !spawning && !alive;
                // A sleeping effect keeps its particles as they are and spawns nothing; its
                // schedule runs on, so a burst that ends offscreen ends on time.
                if asleep {
                    continue;
                }
                jobs.push(StepJob {
                    record: run.record,
                    base: run.page_first * PAGE_PARTICLES,
                    capacity: run.capacity,
                    params: run.row.unwrap_or(params + k as u32),
                    user,
                    system: instance.spawn.system.0,
                    emitter: k as u32,
                    spawn,
                    fresh: run.fresh,
                    position: instance.position,
                    rotation: instance.rotation,
                    key: run.key,
                    serial: run.serial,
                    drawn: seen || occluding,
                    occluding,
                });
                run.fresh = false;
                run.serial = run.serial.wrapping_add(spawn);
            }
            // An occluding effect lasts from spawn to stop, whatever its particles do.
            if done && !occluding {
                ended.push(index);
            }
        }
        self.step += 1;
        self.last_jobs = jobs.clone();
        for index in ended {
            self.release(index, VfxState::Finished);
        }
        jobs
    }

    /// The live effects, in slot order.
    pub(crate) fn live_instances(&self) -> impl Iterator<Item = &Instance> + '_ {
        self.live
            .iter()
            .filter_map(|&i| self.slots[i as usize].live.as_ref())
    }

    fn mark_live(&mut self, index: u32) {
        if let Err(at) = self.live.binary_search(&index) {
            self.live.insert(at, index);
        }
    }

    /// The first live slot after `after` (or the first of all), for walks that may end effects
    /// as they go.
    pub(crate) fn next_live(&self, after: Option<usize>) -> Option<usize> {
        let from = after.map_or(0, |a| self.live.partition_point(|&i| i as usize <= a));
        self.live.get(from).map(|&i| i as usize)
    }

    pub(crate) fn live_index(&self, id: VfxInstanceId) -> Option<usize> {
        let slot = self.slots.get(id.index as usize)?;
        (slot.generation == id.generation && slot.live.is_some()).then_some(id.index as usize)
    }

    /// Frees an effect's pages and records and ends it. The slot keeps its run buffer.
    pub(crate) fn release(&mut self, index: usize, state: VfxState) {
        let Some(slot) = self.slots.get_mut(index) else {
            return;
        };
        if slot.live.is_none() {
            return;
        }
        self.release_own_params(index);
        let slot = &mut self.slots[index];
        let Some(mut instance) = slot.live.take() else {
            return;
        };
        if let Ok(at) = self.live.binary_search(&(index as u32)) {
            self.live.remove(at);
        }
        let slot = &mut self.slots[index];
        // The id still reads the end state until the slot is reused.
        slot.ended = Some(state);
        self.free_slots.push(index as u32);
        let category = self.systems[instance.spawn.system.0 as usize]
            .category
            .index();
        if instance.occluding() {
            self.occluding_use -= instance.charge;
        } else {
            self.category_use[category] -= instance.charge;
        }
        for run in &instance.runs {
            self.pages.free(run.page_first, run.pages);
            self.free_records.push(run.record);
        }
        let runs = &instance.runs;
        self.last_jobs
            .retain(|j| !runs.iter().any(|r| r.record == j.record));
        instance.runs.clear();
        self.slots[index].spare_runs = instance.runs;
        if state == VfxState::Culled {
            self.culled += 1;
        }
    }

    fn capacities(&self, system: &CompiledSystem, lod: u8) -> Vec<u32> {
        self.capacities_at(
            system,
            self.settings.tier.scale() * if lod == 1 { 0.5 } else { 1.0 },
        )
    }

    fn capacities_at(&self, system: &CompiledSystem, scale: f64) -> Vec<u32> {
        system
            .emitters
            .iter()
            .map(|e| ((e.max_particles as f64 * scale).floor() as u32).max(1))
            .collect()
    }

    fn over_budget(&self, category: VfxCategory, extra: u64) -> bool {
        self.settings.budgets[category.index()]
            .is_some_and(|cap| self.category_use[category.index()] + extra > cap as u64)
    }

    /// Allocates pages and records for every emitter, or nothing.
    fn try_allocate(&mut self, capacities: &[u32]) -> Option<Vec<(u32, u32, u32)>> {
        let mut got: Vec<(u32, u32, u32)> = Vec::new();
        for &capacity in capacities {
            let pages = capacity.div_ceil(PAGE_PARTICLES);
            let page = self.pages.alloc(pages);
            let record = self.free_records.pop();
            match (page, record) {
                (Some(page), Some(record)) => got.push((page, pages, record)),
                (page, record) => {
                    if let Some(page) = page {
                        self.pages.free(page, pages);
                    }
                    if let Some(record) = record {
                        self.free_records.push(record);
                    }
                    for (page, pages, record) in got {
                        self.pages.free(page, pages);
                        self.free_records.push(record);
                    }
                    return None;
                }
            }
        }
        Some(got)
    }

    /// Moves running effect `index` to `lod`, keeping its pages, capacity and live particles:
    /// only its spawn rate and its charge against the budget change.
    fn set_lod(&mut self, index: usize, lod: u8) {
        let Some(instance) = self.slots[index].live.as_ref() else {
            return;
        };
        let system = &self.systems[instance.spawn.system.0 as usize];
        let category = system.category.index();
        let charge: u64 = self.capacities(system, lod).iter().map(|c| *c as u64).sum();
        let step = self.step;
        let instance = self.slots[index].live.as_mut().expect("checked above");
        self.category_use[category] = self.category_use[category] - instance.charge + charge;
        instance.charge = charge;
        instance.lod = lod;
        instance.lod_since = step;
    }

    /// The significance pass, once a step: rescores every running effect, then per budgeted
    /// category lowers the lowest-scoring effects to LOD 1 and culls the lowest-scoring ones
    /// that are not `Critical` until it is in budget, or raises the highest-scoring lowered
    /// effects back to LOD 0 while it stays under [`PROMOTE_HEADROOM`] of its budget.
    fn rank(&mut self) {
        let camera = self.camera;
        for &index in &self.live {
            if let Some(instance) = self.slots[index as usize].live.as_mut() {
                let bounds_m = self.systems[instance.spawn.system.0 as usize].bounds_m;
                instance.score = significance(
                    instance.spawn.importance,
                    bounds_m,
                    instance.position.distance(camera),
                    instance.unseen == 0,
                );
            }
        }
        let mut ranked = std::mem::take(&mut self.ranked);
        let mut lowest = std::mem::take(&mut self.ranked_low);
        for category in VfxCategory::ALL {
            let c = category.index();
            let Some(cap) = self.settings.budgets[c].map(u64::from) else {
                continue;
            };
            let of = |slots: &[Slot],
                      live: &[u32],
                      systems: &[CompiledSystem],
                      keep: &dyn Fn(&Instance) -> bool,
                      out: &mut Vec<(f64, usize)>| {
                out.clear();
                out.extend(live.iter().filter_map(|&index| {
                    let index = index as usize;
                    let instance = slots[index].live.as_ref()?;
                    (systems[instance.spawn.system.0 as usize].category == category
                        && !instance.occluding()
                        && keep(instance))
                    .then_some((instance.score, index))
                }));
                out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            };
            if self.category_use[c] > cap {
                of(
                    &self.slots,
                    &self.live,
                    &self.systems,
                    &|i| i.lod == 0,
                    &mut ranked,
                );
                for &(_, index) in ranked.iter() {
                    if self.category_use[c] <= cap {
                        break;
                    }
                    self.set_lod(index, 1);
                }
                of(
                    &self.slots,
                    &self.live,
                    &self.systems,
                    &|i| i.spawn.importance != VfxImportance::Critical,
                    &mut ranked,
                );
                for &(_, index) in ranked.iter() {
                    if self.category_use[c] <= cap {
                        break;
                    }
                    self.release(index, VfxState::Culled);
                }
            } else {
                let step = self.step;
                of(
                    &self.slots,
                    &self.live,
                    &self.systems,
                    &|i| i.lod == 1 && !i.stopped && step - i.lod_since >= LOD_DWELL_STEPS,
                    &mut ranked,
                );
                let room = (cap as f64 * PROMOTE_HEADROOM) as u64;
                // Effects at LOD 0 that may be lowered for a much more significant one, lowest
                // score first.
                of(
                    &self.slots,
                    &self.live,
                    &self.systems,
                    &|i| i.lod == 0 && step - i.lod_since >= LOD_DWELL_STEPS,
                    &mut lowest,
                );
                let mut next_low = 0;
                for &(score, index) in ranked.iter().rev() {
                    let Some(rise) = self.raise_cost(index) else {
                        continue;
                    };
                    if self.category_use[c] + rise <= room {
                        self.set_lod(index, 0);
                        continue;
                    }
                    // Full: trade places with the least significant effect at LOD 0 when this
                    // one matters [`SWAP_RATIO`] times more and the trade stays in budget.
                    let Some(&(low_score, low)) = lowest.get(next_low) else {
                        break;
                    };
                    if low_score * SWAP_RATIO >= score {
                        break;
                    }
                    let Some(low_instance) = self.slots[low].live.as_ref() else {
                        next_low += 1;
                        continue;
                    };
                    let low_system = &self.systems[low_instance.spawn.system.0 as usize];
                    let lowered: u64 = self
                        .capacities(low_system, 1)
                        .iter()
                        .map(|c| *c as u64)
                        .sum();
                    let freed = low_instance.charge.saturating_sub(lowered);
                    if self.category_use[c] - freed + rise > cap {
                        break;
                    }
                    next_low += 1;
                    self.set_lod(low, 1);
                    self.set_lod(index, 0);
                }
            }
        }
        self.ranked = ranked;
        self.ranked_low = lowest;
    }

    /// What raising running effect `index` to LOD 0 adds to its category's use, or `None` when
    /// it cannot rise: only an effect that was given LOD 0's capacity can spawn at its rate.
    fn raise_cost(&self, index: usize) -> Option<u64> {
        let instance = self.slots[index].live.as_ref()?;
        let full = self.capacities(&self.systems[instance.spawn.system.0 as usize], 0);
        if instance
            .runs
            .iter()
            .zip(&full)
            .any(|(run, c)| run.capacity < *c)
        {
            return None;
        }
        let charge: u64 = full.iter().map(|c| *c as u64).sum();
        Some(charge.saturating_sub(instance.charge))
    }

    fn admit(&mut self, instance: &mut Instance) -> bool {
        let system_index = instance.spawn.system.0 as usize;
        let category = self.systems[system_index].category;
        // Occluding smoke starts at full detail whatever the tier, is charged to no category,
        // and may only be refused by a full heap (VFX-11 rule 4).
        let occluding = instance.occluding();
        let critical = occluding || instance.spawn.importance == VfxImportance::Critical;
        let lods: &[u8] = if occluding { &[0] } else { &[0, 1] };
        // Occluding paint has its own fixed cap (VFX-22): over it the effect gets no particles
        // and its volume draws in its flat colour, so the opacity is unchanged.
        if occluding {
            let full: u64 = self
                .capacities_at(&self.systems[system_index], 1.0)
                .iter()
                .map(|c| *c as u64)
                .sum();
            if self.occluding_use + full > u64::from(self.settings.occluding_particles) {
                return false;
            }
        }
        loop {
            for &lod in lods {
                let capacities = if occluding {
                    self.capacities_at(&self.systems[system_index], 1.0)
                } else {
                    self.capacities(&self.systems[system_index], lod)
                };
                let total: u64 = capacities.iter().map(|c| *c as u64).sum();
                // Critical effects ignore the category budget at LOD 1 but never at LOD 0.
                let exempt = occluding || (critical && lod == 1);
                if !exempt && self.over_budget(category, total) {
                    continue;
                }
                if let Some(got) = self.try_allocate(&capacities) {
                    if occluding {
                        self.occluding_use += total;
                    } else {
                        self.category_use[category.index()] += total;
                    }
                    instance.lod = lod;
                    instance.charge = total;
                    instance.lod_since = self.step;
                    let seed = instance.spawn.seed;
                    instance.runs.clear();
                    instance
                        .runs
                        .extend(got.into_iter().zip(capacities).enumerate().map(
                            |(k, ((page_first, pages, record), capacity))| Run {
                                record,
                                page_first,
                                pages,
                                capacity,
                                key: seed.emitter_key(k),
                                serial: 0,
                                last_spawn: None,
                                fresh: true,
                                row: None,
                            },
                        ));
                    return true;
                }
            }
            let capacities = if occluding {
                self.capacities_at(&self.systems[system_index], 1.0)
            } else {
                self.capacities(&self.systems[system_index], 1)
            };
            let total: u64 = capacities.iter().map(|c| *c as u64).sum();
            // Make room in the budget: first lower the lowest-scoring running effect of the
            // category that is still at LOD 0.
            if !occluding && self.over_budget(category, total) {
                let lower = self
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(index, slot)| Some((index, slot.live.as_ref()?)))
                    .filter(|(_, other)| other.lod == 0 && !other.occluding())
                    .filter(|(_, other)| critical || other.score < instance.score)
                    .filter(|(_, other)| {
                        self.systems[other.spawn.system.0 as usize].category == category
                    })
                    .min_by(|a, b| a.1.score.total_cmp(&b.1.score).then(a.0.cmp(&b.0)))
                    .map(|(index, _)| index);
                if let Some(index) = lower {
                    self.set_lod(index, 1);
                    continue;
                }
            }
            // Then cull the lowest-scoring effect that may be culled. A budget problem only
            // culls the same category; a full heap culls any category.
            let same_category = !critical && self.over_budget(category, total);
            let victims: Vec<(usize, f64, u64, u32)> = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(index, slot)| Some((index, slot.live.as_ref()?)))
                .filter(|(_, other)| {
                    !matches!(
                        other.spawn.importance,
                        VfxImportance::Critical | VfxImportance::Occluding
                    )
                })
                .filter(|(_, other)| critical || other.score < instance.score)
                .filter(|(_, other)| {
                    !same_category
                        || self.systems[other.spawn.system.0 as usize].category == category
                })
                .map(|(index, other)| {
                    let particles = other.charge;
                    let pages = other.runs.iter().map(|r| r.pages).sum();
                    (index, other.score, particles, pages)
                })
                .collect();
            // Cull nothing unless culling every candidate would make room.
            let pages_needed: u32 = capacities.iter().map(|c| c.div_ceil(PAGE_PARTICLES)).sum();
            let freeable_pages: u32 = victims.iter().map(|v| v.3).sum();
            let freeable_particles: u64 = victims.iter().map(|v| v.2).sum();
            let used = self.category_use[category.index()] + total;
            let budget_ok = !same_category
                || self.settings.budgets[category.index()]
                    .is_none_or(|cap| used.saturating_sub(freeable_particles) <= cap as u64);
            let heap_ok = self.pages.free_units() + freeable_pages >= pages_needed
                && self.free_records.len() + victims.len() >= capacities.len();
            let lowest = victims
                .iter()
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
                .map(|v| v.0);
            match lowest {
                Some(index) if budget_ok && heap_ok => self.release(index, VfxState::Culled),
                _ => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;
    use euc_vfx_graph::EXAMPLE_EFFECT;

    fn world_with(settings: VfxSettings, text: &str) -> (VfxWorld, VfxSystemId) {
        let mut world = VfxWorld::new(settings);
        let id = world.load(&VfxSystem::from_ron(text).unwrap()).unwrap();
        (world, id)
    }

    fn at(x: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, 0.0))
    }

    #[test]
    fn offscreen_effects_skip_drawing_then_sleep_after_the_grace_time() {
        let text = "(version: 1, name: \"loop\", category: Ambient, bounds_m: 1.0, emitters: [\
            (name: \"e\", max_particles: 64, modules: [SpawnRate(per_second: 60.0), \
            Lifetime(min_s: 0.5, max_s: 0.5), ShapeSphere(radius_m: 0.1)])])";
        let (mut world, system) = world_with(VfxSettings::default(), text);
        world
            .spawn(SpawnVfx::new(system, at(-10.0), VfxSeed(1)))
            .unwrap();
        // A view that sees only x >= 0.
        let accept = [0.0, 0.0, 0.0, 1.0];
        let right = ViewFrustum {
            origin: WorldPos::ORIGIN,
            planes: [[1.0, 0.0, 0.0, 0.0], accept, accept, accept, accept, accept],
        };
        // With no views every effect counts as seen.
        assert!(world.plan_step()[0].drawn);
        world.set_views(vec![right]);
        // Outside the view: still simulated through the grace time, but not drawn.
        for _ in 0..OFFSCREEN_GRACE_STEPS {
            let jobs = world.plan_step();
            assert_eq!(jobs.len(), 1);
            assert!(!jobs[0].drawn);
        }
        assert_eq!((world.stats().offscreen, world.stats().asleep), (1, 0));
        let serial = world.last_jobs()[0].serial;
        // Past it, the effect sleeps: no jobs, so nothing spawns or moves.
        assert!(world.plan_step().is_empty());
        assert!(world.plan_step().is_empty());
        assert_eq!((world.stats().offscreen, world.stats().asleep), (1, 1));
        // Moved into view, it wakes and its spawn numbering carries on from where it slept.
        let id = VfxInstanceId {
            index: 0,
            generation: 0,
        };
        world.set_transform(id, at(5.0), Quat::IDENTITY);
        let jobs = world.plan_step();
        assert!(jobs[0].drawn);
        assert_eq!(jobs[0].serial, serial + 1);
        assert_eq!(world.stats().offscreen, 0);
        // A box straddling the plane is seen.
        assert!(right.sees_box(at(-1.0), at(1.0)));
        assert!(!right.sees_box(at(-2.0), at(-1.0)));
    }

    #[test]
    fn a_reservation_holds_the_live_list_too() {
        let text = "(version: 1, name: \"loop\", category: Ambient, bounds_m: 1.0, emitters: [\
            (name: \"e\", max_particles: 4, modules: [SpawnRate(per_second: 60.0), \
            Lifetime(min_s: 0.5, max_s: 0.5)])])";
        let (mut world, system) = world_with(VfxSettings::default(), text);
        world.reserve_instances(500);
        let capacity = world.live.capacity();
        assert!(capacity >= 500, "the live list holds {capacity}");
        for k in 0..500u32 {
            world
                .spawn(SpawnVfx::new(system, at(f64::from(k)), VfxSeed(k.into())))
                .unwrap();
        }
        assert_eq!(world.live.len(), 500);
        assert_eq!(
            world.live.capacity(),
            capacity,
            "spawning grew the live list"
        );
    }

    #[test]
    fn seeds_are_stable_and_differ_by_event() {
        let a = VfxSeed::from_event(7, 100, 3);
        assert_eq!(a, VfxSeed::from_event(7, 100, 3));
        assert_ne!(a, VfxSeed::from_event(8, 100, 3));
        assert_ne!(a, VfxSeed::from_event(7, 101, 3));
        assert_ne!(a.emitter_key(0), a.emitter_key(1));
        assert_eq!(a.emitter_key(1), a.emitter_key(1));
    }

    #[test]
    fn an_effect_runs_its_schedule_then_ends() {
        let (mut world, system) = world_with(VfxSettings::default(), EXAMPLE_EFFECT);
        let id = world
            .spawn(SpawnVfx::new(system, at(0.0), VfxSeed(1)))
            .unwrap();
        let mut spawned = 0;
        let mut steps = 0;
        while world.instance(id).unwrap().state == VfxState::Running {
            let jobs = world.plan_step();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].fresh, steps == 0);
            assert_eq!(jobs[0].serial, spawned);
            spawned += jobs[0].spawn;
            steps += 1;
            assert!(steps < 1000);
        }
        assert_eq!(spawned, 64 + 120);
        // The rate stops after step 59; the last particles die by 72 steps later.
        assert_eq!(steps, 59 + 72 + 2 + 1);
        assert_eq!(world.instance(id).unwrap().state, VfxState::Finished);
        assert_eq!(world.stats().pages_used, 0);
    }

    #[test]
    fn no_pages_leak_over_many_spawns_and_stops() {
        let (mut world, system) = world_with(VfxSettings::default(), EXAMPLE_EFFECT);
        for i in 0..100_000u64 {
            let id = world
                .spawn(SpawnVfx::new(system, at(0.0), VfxSeed(i)))
                .unwrap();
            if i % 3 == 0 {
                world.plan_step();
            }
            world.stop(id, StopMode::Immediate);
        }
        let stats = world.stats();
        assert_eq!(stats.pages_used, 0);
        assert_eq!(stats.running, 0);
        assert_eq!(stats.category_particles, [0; 7]);
        assert_eq!(world.free_records.len(), MAX_RECORDS as usize);
    }

    #[test]
    fn budgets_drop_to_lod1_then_cull_but_never_critical() {
        let mut settings = VfxSettings::default();
        // Room for one full example (2048) plus one at LOD 1 (1024).
        settings.budgets[VfxCategory::Ambient.index()] = Some(3072);
        let (mut world, system) = world_with(settings, EXAMPLE_EFFECT);
        world.set_camera(at(0.0));
        let near = world
            .spawn(SpawnVfx::new(system, at(1.0), VfxSeed(1)))
            .unwrap();
        assert_eq!(world.instance(near).unwrap().lod, 0);
        let far = world
            .spawn(SpawnVfx::new(system, at(50.0), VfxSeed(2)))
            .unwrap();
        assert_eq!(world.instance(far).unwrap().lod, 1);
        assert_eq!(world.instance(far).unwrap().capacity, vec![1024]);
        // A farther effect scores lower than both and is culled itself.
        let farther = world
            .spawn(SpawnVfx::new(system, at(90.0), VfxSeed(3)))
            .unwrap();
        assert_eq!(world.instance(farther).unwrap().state, VfxState::Culled);
        // A nearer one first lowers the lower-scoring effect still at LOD 0, which keeps its
        // capacity, and then fits at LOD 1 without culling anything.
        let nearer = world
            .spawn(SpawnVfx::new(system, at(0.5), VfxSeed(4)))
            .unwrap();
        assert_eq!(world.instance(nearer).unwrap().state, VfxState::Running);
        assert_eq!(world.instance(nearer).unwrap().lod, 1);
        assert_eq!(world.instance(near).unwrap().lod, 1);
        assert_eq!(world.instance(near).unwrap().capacity, vec![2048]);
        assert_eq!(world.instance(far).unwrap().state, VfxState::Running);
        assert!(world.stats().category_particles[VfxCategory::Ambient.index()] <= 3072);
        // Critical effects are never culled, even far away and over budget.
        let mut critical = Vec::new();
        for i in 0..3 {
            let mut spawn = SpawnVfx::new(system, at(500.0), VfxSeed(10 + i));
            spawn.importance = VfxImportance::Critical;
            critical.push(world.spawn(spawn).unwrap());
        }
        let normal = world
            .spawn(SpawnVfx::new(system, at(0.1), VfxSeed(20)))
            .unwrap();
        for id in &critical {
            assert_eq!(world.instance(*id).unwrap().state, VfxState::Running);
        }
        // The criticals hold the whole budget, so culling cannot make room: nothing else goes.
        assert_eq!(world.instance(normal).unwrap().state, VfxState::Culled);
        assert_eq!(world.instance(near).unwrap().state, VfxState::Running);
        assert_eq!(world.instance(nearer).unwrap().state, VfxState::Running);
        assert_eq!(world.stats().culled, 2);
    }

    /// A looping effect of `category` that spawns ten particles a step, each living a second.
    fn looping(category: &str, max_particles: u32) -> String {
        format!(
            "(version: 1, name: \"{category}\", category: {category}, bounds_m: 2.0, emitters: [\
            (name: \"e\", max_particles: {max_particles}, modules: [SpawnRate(per_second: 600.0), \
            Lifetime(min_s: 1.0, max_s: 1.0), ShapeSphere(radius_m: 0.5)])])"
        )
    }

    #[test]
    fn lod_change_keeps_live_particles() {
        let mut settings = VfxSettings::default();
        settings.budgets[VfxCategory::Ambient.index()] = Some(4096);
        let (mut world, system) = world_with(settings, &looping("Ambient", 1024));
        world.set_camera(at(0.0));
        let id = world
            .spawn(SpawnVfx::new(system, at(1.0), VfxSeed(1)))
            .unwrap();
        let first = world.plan_step()[0];
        assert!(first.fresh);
        assert_eq!(first.spawn, 10);
        let mut last = first;
        for _ in 0..9 {
            last = world.plan_step()[0];
        }
        let charged = |w: &VfxWorld| w.stats().category_particles[VfxCategory::Ambient.index()];
        assert_eq!(charged(&world), 1024);

        // Lowered while running: the same slots and counters, half the spawn rate and charge.
        world.set_lod(id.index as usize, 1);
        assert_eq!(charged(&world), 512);
        let mut lowered = Vec::new();
        for _ in 0..LOD_DWELL_STEPS {
            let job = world.plan_step()[0];
            assert_eq!(world.instance(id).unwrap().lod, 1, "it waits out its dwell");
            assert_eq!(
                (job.record, job.base, job.capacity),
                (first.record, first.base, first.capacity)
            );
            assert!(!job.fresh, "its live particles are not cleared");
            assert_eq!(job.serial, last.serial + last.spawn, "numbering runs on");
            lowered.push(job.spawn);
            last = job;
        }
        assert_eq!(lowered.iter().sum::<u32>(), 5 * LOD_DWELL_STEPS as u32);
        assert_eq!(world.instance(id).unwrap().capacity, vec![1024]);

        // Well under budget after its dwell, significance raises it back, again in place.
        let job = world.plan_step()[0];
        assert_eq!(world.instance(id).unwrap().lod, 0);
        assert_eq!(charged(&world), 1024);
        assert_eq!((job.record, job.base), (first.record, first.base));
        assert!(!job.fresh);
        assert_eq!(job.serial, last.serial + last.spawn);
        assert_eq!(job.spawn, 10);
    }

    #[test]
    fn spawn_storm_stays_in_budget() {
        let mut settings = VfxSettings::default();
        let capped = [
            VfxCategory::Ambient,
            VfxCategory::Impacts,
            VfxCategory::Weather,
        ];
        for category in capped {
            settings.budgets[category.index()] = Some(65_536);
        }
        let mut world = VfxWorld::new(settings);
        let systems: Vec<VfxSystemId> = [("Ambient", 256), ("Impacts", 128), ("Weather", 512)]
            .iter()
            .map(|(category, max)| {
                world
                    .load(&VfxSystem::from_ron(&looping(category, *max)).unwrap())
                    .unwrap()
            })
            .collect();
        world.reserve_instances(4096);
        world.set_camera(at(0.0));
        // 4,000 requests in one frame at mixed distances; every 500th is gameplay smoke.
        let mut ids = Vec::new();
        let mut smoke = Vec::new();
        for i in 0..4000u64 {
            let mut spawn = SpawnVfx::new(
                systems[i as usize % 3],
                at(((i * 7) % 300) as f64),
                VfxSeed(i),
            );
            if i % 500 == 2 {
                spawn.importance = VfxImportance::Critical;
                smoke.push(world.spawn(spawn).unwrap());
            } else {
                ids.push(world.spawn(spawn).unwrap());
            }
        }
        let in_budget = |w: &VfxWorld| {
            let used = w.stats().category_particles;
            capped
                .iter()
                .all(|c| used[c.index()] <= w.settings().budgets[c.index()].unwrap())
        };
        assert!(in_budget(&world));
        // The LOD of each effect while it runs.
        let lods = |w: &VfxWorld| -> Vec<Option<u8>> {
            ids.iter()
                .map(|id| {
                    w.instance(*id)
                        .filter(|i| i.state == VfxState::Running)
                        .map(|i| i.lod)
                })
                .collect()
        };
        let start = lods(&world);
        // The camera walks across the field: effects behind it lose significance, those ahead
        // gain it, and running effects change LOD instead of being spawned again.
        for step in 0..120 {
            world.set_camera(at(f64::from(step) * 2.5));
            world.plan_step();
            assert!(in_budget(&world), "step {step}: {:?}", world.stats());
            for id in &smoke {
                assert_eq!(world.instance(*id).unwrap().state, VfxState::Running);
            }
        }
        let stats = world.stats();
        assert!(stats.running > 0 && stats.running <= 4000);
        assert!(stats.lod1 > 0);
        assert!(stats.pages_used <= stats.pages_total);
        let changed = start
            .iter()
            .zip(lods(&world))
            .filter(|(a, b)| matches!((a, b), (Some(a), Some(b)) if *a != *b))
            .count();
        assert!(changed > 0, "running effects changed LOD");
        // Nothing leaks: stopping everything frees every page.
        for id in ids.iter().chain(&smoke) {
            world.stop(*id, StopMode::Immediate);
        }
        assert_eq!(world.stats().pages_used, 0);
        assert_eq!(world.stats().category_particles, [0; 7]);
    }

    #[test]
    fn a_full_heap_culls_lower_scores_across_categories() {
        let settings = VfxSettings {
            heap_mb: 1, // four pages
            ..VfxSettings::default()
        };
        let big = EXAMPLE_EFFECT.replace("max_particles: 2048", "max_particles: 8192");
        let (mut world, system) = world_with(settings, &big);
        assert_eq!(world.heap_pages(), 4);
        let a = world
            .spawn(SpawnVfx::new(system, at(1.0), VfxSeed(1)))
            .unwrap();
        let b = world
            .spawn(SpawnVfx::new(system, at(2.0), VfxSeed(2)))
            .unwrap();
        assert_eq!(world.stats().pages_used, 4);
        let c = world
            .spawn(SpawnVfx::new(system, at(1.5), VfxSeed(3)))
            .unwrap();
        assert_eq!(world.instance(b).unwrap().state, VfxState::Culled);
        assert_eq!(world.instance(a).unwrap().state, VfxState::Running);
        // Culling one effect freed two pages, so the newcomer runs at full detail.
        assert_eq!(world.instance(c).unwrap().lod, 0);
    }

    #[test]
    fn tiers_scale_capacity_and_spawns() {
        let settings = VfxSettings {
            tier: crate::VfxTier::Low,
            ..VfxSettings::default()
        };
        let (mut world, system) = world_with(settings, EXAMPLE_EFFECT);
        let id = world
            .spawn(SpawnVfx::new(system, at(0.0), VfxSeed(1)))
            .unwrap();
        assert_eq!(world.instance(id).unwrap().capacity, vec![512]);
        assert_eq!(world.plan_step()[0].spawn, 16);
    }
}
