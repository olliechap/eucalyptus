//! Scenario assets (`.scenario.ron`): a scripted run of one pawn on the standard traversal
//! course, with assertions about how it moved.
//!
//! A scenario names a lane of [`standard_course`](crate::harness::standard_course), optional
//! movement params, a list of held intents and the facts that must hold afterwards.
//! [`run_scenario`] runs it headless on the fixed tick with jobs inline, so the same scenario and
//! params give the same trace bit for bit; the report carries the trace's hash to show it.
//! Engine-mcp serves it as `gameplay_run_scenario`.

use euc_math::{Vec2, WorldPos};
use serde::{Deserialize, Serialize};

use crate::harness::{Course, Trace, TraversalHarness, FACE_PLUS_X};
use crate::{GameplayError, MoveIntent, MovementMode, MovementParams};

/// The scenario format this crate reads.
pub const SCENARIO_VERSION: u32 = 1;
/// File suffix of scenario assets.
pub const SCENARIO_EXTENSION: &str = ".scenario.ron";
/// File suffix of movement params assets.
pub const MOVE_PARAMS_EXTENSION: &str = ".move.ron";
/// Most ticks one scenario may run: ten minutes at 60 Hz.
pub const MAX_SCENARIO_TICKS: u32 = 36_000;

/// A lane of the standard course, where the pawn starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lane {
    /// A vault box 0.9 m high at x 9.7 to 10.3.
    Vault,
    /// A climbable wall 20 m tall from x = 10.
    TallWall,
    /// A ladder at x 10.5 to 11 up to a 3 m platform.
    Ladder,
    /// A floor gap from x 10 to 12 with a checkpoint at x 5.
    Gap,
    /// A climbable wall 3 m tall and 1 m deep from x = 10.
    ShortWall,
}

impl Lane {
    pub fn start(self, course: &Course) -> WorldPos {
        match self {
            Lane::Vault => course.vault,
            Lane::TallWall => course.tall_wall,
            Lane::Ladder => course.ladder,
            Lane::Gap => course.gap,
            Lane::ShortWall => course.short_wall,
        }
    }
}

/// Intents held for some ticks. Every lane runs toward +X, which is where `yaw_deg` 0 looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScenarioStep {
    /// Ticks to hold, or the most ticks to wait when `until_x` or `until_mode` is set.
    pub ticks: u32,
    /// Stick forward, -1 to 1.
    pub forward: f32,
    /// Stick right, -1 to 1.
    pub right: f32,
    /// Turn from +X in degrees, positive to the left.
    pub yaw_deg: f32,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    /// Stop holding once the pawn's feet reach this x.
    pub until_x: Option<f64>,
    /// Stop holding once the pawn is in this mode.
    pub until_mode: Option<MovementMode>,
}

impl Default for ScenarioStep {
    fn default() -> Self {
        Self {
            ticks: 1,
            forward: 0.0,
            right: 0.0,
            yaw_deg: 0.0,
            jump: false,
            crouch: false,
            sprint: false,
            until_x: None,
            until_mode: None,
        }
    }
}

impl ScenarioStep {
    pub fn intent(&self) -> MoveIntent {
        MoveIntent {
            move_axis: Vec2::new(self.right, self.forward),
            look_yaw: FACE_PLUS_X + self.yaw_deg.to_radians(),
            look_pitch: 0.0,
            jump: self.jump,
            crouch: self.crouch,
            sprint: self.sprint,
            ..MoveIntent::default()
        }
        .sanitized()
    }

    fn done(&self, harness: &TraversalHarness) -> bool {
        let x = self.until_x.is_some_and(|x| harness.position().0.x >= x);
        let mode = self
            .until_mode
            .is_some_and(|m| harness.movement().is_some_and(|mv| mv.mode == m));
        x || mode
    }
}

/// A fact checked after the run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expect {
    /// The pawn was in this mode on some tick.
    ReachesMode(MovementMode),
    /// The pawn was never in this mode.
    NeverMode(MovementMode),
    /// The pawn is in this mode on the last tick.
    EndsInMode(MovementMode),
    /// The pawn stands on the ground on the last tick.
    EndsGrounded,
    /// The pawn's feet end at this x or beyond.
    EndsPastX(f64),
    /// The pawn's feet reach this height on some tick.
    ReachesHeight(f64),
    /// The pawn's feet stay below this height on every tick.
    StaysBelow(f64),
    /// The pawn's feet end within `radius` metres of a point.
    EndsNear { x: f64, y: f64, z: f64, radius: f64 },
}

/// A scenario asset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub version: u32,
    pub name: String,
    pub lane: Lane,
    /// Idle ticks before the steps, so the pawn lands on the floor first.
    #[serde(default = "default_settle")]
    pub settle_ticks: u32,
    pub steps: Vec<ScenarioStep>,
    pub expect: Vec<Expect>,
}

fn default_settle() -> u32 {
    5
}

impl Scenario {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let scenario: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidScenario(e.to_string()))?;
        scenario.validate()?;
        Ok(scenario)
    }

    /// The version is known, there is something to check, and the run fits the tick limit.
    pub fn validate(&self) -> Result<(), GameplayError> {
        let bad = |m: String| Err(GameplayError::InvalidScenario(m));
        if self.version != SCENARIO_VERSION {
            return bad(format!(
                "version {} is not {SCENARIO_VERSION}",
                self.version
            ));
        }
        if self.expect.is_empty() {
            return bad("expect is empty, so the scenario checks nothing".into());
        }
        let mut ticks = u64::from(self.settle_ticks);
        for (i, step) in self.steps.iter().enumerate() {
            ticks += u64::from(step.ticks);
            let axes = [step.forward, step.right, step.yaw_deg];
            if axes.iter().any(|v| !v.is_finite())
                || step.forward.abs() > 1.0
                || step.right.abs() > 1.0
            {
                return bad(format!(
                    "step {i}: forward and right are -1 to 1 and yaw_deg is finite"
                ));
            }
            if step.ticks == 0 {
                return bad(format!("step {i}: ticks is 0"));
            }
        }
        if ticks > u64::from(MAX_SCENARIO_TICKS) {
            return bad(format!(
                "runs {ticks} ticks, more than {MAX_SCENARIO_TICKS}"
            ));
        }
        for expect in &self.expect {
            let numbers: &[f64] = match expect {
                Expect::EndsPastX(v) | Expect::ReachesHeight(v) | Expect::StaysBelow(v) => {
                    &[*v][..]
                }
                Expect::EndsNear { x, y, z, radius } => &[*x, *y, *z, *radius][..],
                _ => &[],
            };
            if numbers.iter().any(|v| !v.is_finite()) {
                return bad(format!("{expect:?} has a number that is not finite"));
            }
        }
        Ok(())
    }

    pub fn ticks(&self) -> u32 {
        self.settle_ticks + self.steps.iter().map(|s| s.ticks).sum::<u32>()
    }
}

/// One expectation's result.
#[derive(Clone, Debug, PartialEq)]
pub struct Assertion {
    pub expect: Expect,
    pub passed: bool,
    /// What the run did, for a failure message.
    pub actual: String,
}

/// What a scenario run did.
#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioReport {
    pub name: String,
    pub passed: bool,
    pub ticks: u64,
    pub assertions: Vec<Assertion>,
    /// Each mode the pawn was in, with the first tick it was in it, in order.
    pub modes: Vec<(MovementMode, u64)>,
    pub end: WorldPos,
    pub end_mode: MovementMode,
    pub max_y: f64,
    /// [`Trace::hash`] of every tick after settling.
    pub trace_hash: u64,
}

/// Runs a scenario headless with `params`, jobs inline.
pub fn run_scenario(
    scenario: &Scenario,
    params: MovementParams,
) -> Result<ScenarioReport, GameplayError> {
    scenario.validate()?;
    params.validate()?;
    let lane = scenario.lane;
    let (mut harness, _) = TraversalHarness::on_course(0, params, |c| lane.start(c))?;
    let settle = MoveIntent::idle_at(FACE_PLUS_X);
    for _ in 0..scenario.settle_ticks {
        harness.step(settle);
    }
    let mut trace = Trace::default();
    for step in &scenario.steps {
        let intent = step.intent();
        for _ in 0..step.ticks {
            trace.samples.push(harness.step(intent));
            if step.done(&harness) {
                break;
            }
        }
    }
    let last = trace
        .last()
        .copied()
        .unwrap_or_else(|| harness.sample(harness.pawn));
    let mut modes: Vec<(MovementMode, u64)> = Vec::new();
    for s in &trace.samples {
        if !modes.iter().any(|(m, _)| *m == s.mode) {
            modes.push((s.mode, s.tick));
        }
    }
    let max_y = if trace.samples.is_empty() {
        last.position.0.y
    } else {
        trace.max_y()
    };
    let p = last.position.0;
    let assertions: Vec<Assertion> = scenario
        .expect
        .iter()
        .map(|expect| {
            let (passed, actual) = match *expect {
                Expect::ReachesMode(m) => (
                    modes.iter().any(|(seen, _)| *seen == m),
                    format!(
                        "modes {:?}",
                        modes.iter().map(|(m, _)| *m).collect::<Vec<_>>()
                    ),
                ),
                Expect::NeverMode(m) => (
                    !modes.iter().any(|(seen, _)| *seen == m),
                    format!(
                        "modes {:?}",
                        modes.iter().map(|(m, _)| *m).collect::<Vec<_>>()
                    ),
                ),
                Expect::EndsInMode(m) => (last.mode == m, format!("ends {:?}", last.mode)),
                Expect::EndsGrounded => (last.grounded, format!("grounded {}", last.grounded)),
                Expect::EndsPastX(x) => (p.x >= x, format!("ends at x {:.3}", p.x)),
                Expect::ReachesHeight(y) => (max_y >= y, format!("highest y {max_y:.3}")),
                Expect::StaysBelow(y) => (max_y < y, format!("highest y {max_y:.3}")),
                Expect::EndsNear { x, y, z, radius } => {
                    let (dx, dy, dz) = (p.x - x, p.y - y, p.z - z);
                    let d = (dx * dx + dy * dy + dz * dz).sqrt();
                    (d <= radius, format!("ends {d:.3} m away at {p:?}"))
                }
            };
            Assertion {
                expect: *expect,
                passed,
                actual,
            }
        })
        .collect();
    Ok(ScenarioReport {
        name: scenario.name.clone(),
        passed: assertions.iter().all(|a| a.passed),
        ticks: harness.tick,
        assertions,
        modes,
        end: last.position,
        end_mode: last.mode,
        max_y,
        trace_hash: trace.hash(),
    })
}

/// A problem in a gameplay asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetFinding {
    pub path: String,
    pub message: String,
}

/// Checks movement params (`.move.ron`), scenario (`.scenario.ron`), item (`.item.ron`),
/// inventory layout (`.inventory.ron`), loot table (`.loot.ron`), effect (`.effect.ron`),
/// ability (`.ability.ron`) and tag table (`tags.ron`) files: each parses and validates on its
/// own (a loot table's items and nested tables are checked when [`crate::LootTables`] is built).
/// Then, across the files given (GAME-18): effects against the tag table, each ability's cost,
/// cooldown and task effects (their kinds too), tag names and `RemoveEffect` order, and every
/// item's `use_ability` against the abilities. With no `tags.ron` among the files, tag names are
/// not checked. `read` returns a file's text by its path. Returns the findings and the number of
/// files checked.
pub fn validate_gameplay_assets(
    paths: &[String],
    read: impl Fn(&str) -> Result<String, String>,
) -> (Vec<AssetFinding>, usize) {
    let mut findings = Vec::new();
    let mut checked = 0;
    for path in paths {
        let check: fn(&str) -> Result<(), GameplayError> = if path.ends_with(MOVE_PARAMS_EXTENSION)
        {
            |t| MovementParams::from_ron(t).map(|_| ())
        } else if path.ends_with(SCENARIO_EXTENSION) {
            |t| Scenario::from_ron(t).map(|_| ())
        } else if path.ends_with(crate::ITEM_EXTENSION) {
            |t| crate::ItemDef::from_ron(t).map(|_| ())
        } else if path.ends_with(crate::INVENTORY_LAYOUT_EXTENSION) {
            |t| crate::InventoryLayout::from_ron(t).map(|_| ())
        } else if path.ends_with(crate::LOOT_EXTENSION) {
            |t| crate::LootTableDef::from_ron(t).map(|_| ())
        } else if path.ends_with(EFFECT_EXTENSION) {
            |t| crate::GameplayEffect::from_ron(t).map(|_| ())
        } else if path.ends_with(crate::ABILITY_EXTENSION) {
            |t| crate::AbilityDef::from_ron(t).map(|_| ())
        } else if is_tag_table(path) {
            |t| crate::TagRegistry::from_ron(t).map(|_| ())
        } else {
            continue;
        };
        checked += 1;
        let result = read(path).and_then(|text| check(&text).map_err(|e| e.to_string()));
        if let Err(message) = result {
            findings.push(AssetFinding {
                path: path.clone(),
                message,
            });
        }
    }
    cross_check_abilities(paths, &read, &mut findings);
    (findings, checked)
}

/// The extension of effect assets.
pub const EFFECT_EXTENSION: &str = ".effect.ron";

/// Whether `path` is a tag table: a file named `tags.ron`.
pub fn is_tag_table(path: &str) -> bool {
    path == "tags.ron" || path.ends_with("/tags.ron")
}

fn cross_check_abilities(
    paths: &[String],
    read: &impl Fn(&str) -> Result<String, String>,
    findings: &mut Vec<AssetFinding>,
) {
    let parsed = |ext: &str| -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = paths
            .iter()
            .filter(|p| p.ends_with(ext))
            .filter_map(|p| read(p).ok().map(|t| (p.clone(), t)))
            .collect();
        out.sort();
        out
    };
    let effects: Vec<(String, crate::GameplayEffect)> = parsed(EFFECT_EXTENSION)
        .into_iter()
        .filter_map(|(p, t)| crate::GameplayEffect::from_ron(&t).ok().map(|e| (p, e)))
        .collect();
    let abilities: Vec<(String, crate::AbilityDef)> = parsed(crate::ABILITY_EXTENSION)
        .into_iter()
        .filter_map(|(p, t)| crate::AbilityDef::from_ron(&t).ok().map(|a| (p, a)))
        .collect();
    let items: Vec<(String, crate::ItemDef)> = parsed(crate::ITEM_EXTENSION)
        .into_iter()
        .filter_map(|(p, t)| crate::ItemDef::from_ron(&t).ok().map(|i| (p, i)))
        .collect();
    if effects.is_empty()
        && abilities.is_empty()
        && items.iter().all(|(_, i)| i.use_ability.is_none())
    {
        return;
    }
    let mut table_paths: Vec<&String> = paths.iter().filter(|p| is_tag_table(p)).collect();
    table_paths.sort();
    let table = table_paths
        .first()
        .and_then(|p| read(p).ok())
        .and_then(|t| crate::TagRegistry::from_ron(&t).ok());
    let tags = match table {
        Some(t) => t,
        None => {
            // No tag table: every name used is taken as a tag, so only the rest is checked.
            let mut t = crate::TagRegistry::new();
            let names = effects
                .iter()
                .flat_map(|(_, e)| {
                    e.granted_tags
                        .iter()
                        .chain(&e.required_tags)
                        .chain(&e.blocked_by_tags)
                        .chain(e.damage_type.iter())
                })
                .chain(abilities.iter().flat_map(|(_, a)| {
                    a.ability_tags
                        .iter()
                        .chain(&a.required_tags)
                        .chain(&a.blocked_by_tags)
                        .chain(&a.granted_tags_while_active)
                        .chain(&a.cancel_abilities_with_tags)
                        .chain(a.tasks.iter().flat_map(|task| {
                            let (one, two): (&[String], &[String]) = match task {
                                crate::AbilityTask::WaitSignal { tag, .. } => {
                                    (std::slice::from_ref(tag), &[])
                                }
                                crate::AbilityTask::TraceTarget {
                                    required_tags,
                                    blocked_by_tags,
                                    ..
                                } => (required_tags, blocked_by_tags),
                                _ => (&[], &[]),
                            };
                            one.iter().chain(two)
                        }))
                }));
            for name in names {
                let _ = t.register(name);
            }
            t
        }
    };
    let mut library = crate::EffectLibrary::new();
    for (path, effect) in effects {
        if let Err(e) = library.add(effect, &tags) {
            findings.push(AssetFinding {
                path,
                message: e.to_string(),
            });
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for (path, ability) in &abilities {
        if seen.contains(&ability.id.as_str()) {
            findings.push(AssetFinding {
                path: path.clone(),
                message: format!("ability `{}` is defined twice", ability.id),
            });
            continue;
        }
        seen.push(&ability.id);
        if let Err(e) = crate::AbilityLibrary::check(ability, &tags, &library) {
            findings.push(AssetFinding {
                path: path.clone(),
                message: e.to_string(),
            });
        }
    }
    for (path, item) in &items {
        if let Some(name) = &item.use_ability
            && !seen.contains(&name.as_str())
        {
            findings.push(AssetFinding {
                path: path.clone(),
                message: format!(
                    "item `{}` uses ability `{name}`, which no ability file defines",
                    item.id
                ),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VAULT: &str = r#"(
        version: 1,
        name: "vault the low box",
        lane: Vault,
        steps: [
            (ticks: 200, forward: 1.0, until_x: Some(8.9)),
            (ticks: 1, forward: 1.0, jump: true),
            (ticks: 60, forward: 1.0),
        ],
        expect: [
            ReachesMode(Mantling),
            ReachesHeight(1.0),
            EndsPastX(10.65),
            EndsGrounded,
            NeverMode(Climbing),
        ],
    )"#;

    #[test]
    fn a_vault_scenario_passes_and_runs_the_same_twice() {
        let scenario = Scenario::from_ron(VAULT).unwrap();
        let a = run_scenario(&scenario, MovementParams::default()).unwrap();
        assert!(a.passed, "{:#?}", a.assertions);
        assert_eq!(a.modes[0].0, MovementMode::Walking);
        let b = run_scenario(&scenario, MovementParams::default()).unwrap();
        assert_eq!(a.trace_hash, b.trace_hash);
        assert_eq!(a.ticks, b.ticks);
    }

    #[test]
    fn a_failed_expectation_says_what_happened() {
        let mut scenario = Scenario::from_ron(VAULT).unwrap();
        scenario.expect = vec![
            Expect::StaysBelow(0.5),
            Expect::EndsInMode(MovementMode::Ladder),
        ];
        let report = run_scenario(&scenario, MovementParams::default()).unwrap();
        assert!(!report.passed);
        assert!(report.assertions.iter().all(|a| !a.passed));
        assert!(report.assertions[0].actual.starts_with("highest y"));
    }

    #[test]
    fn bad_scenarios_and_params_are_found() {
        for bad in [
            VAULT.replace("version: 1", "version: 2"),
            VAULT.replace("forward: 1.0, jump", "forward: 3.0, jump"),
            VAULT.replace("ticks: 60", "ticks: 99999"),
            VAULT.replace("Mantling", "Flying"),
        ] {
            assert!(Scenario::from_ron(&bad).is_err(), "{bad}");
        }
        let files = [
            ("a.move.ron", "(radius: 0.4, skin: 0.5)".to_string()),
            ("b.move.ron", "(walk_speed: 5.0)".to_string()),
            ("c.scenario.ron", VAULT.to_string()),
            ("d.scenario.ron", "(version: 1)".to_string()),
            ("e.ron", "not checked".to_string()),
        ];
        let paths: Vec<String> = files.iter().map(|(p, _)| p.to_string()).collect();
        let (findings, checked) = validate_gameplay_assets(&paths, |p| {
            Ok(files.iter().find(|(f, _)| *f == p).unwrap().1.clone())
        });
        assert_eq!(checked, 4);
        let bad: Vec<&str> = findings.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(bad, ["a.move.ron", "d.scenario.ron"]);
        assert!(findings[0].message.contains("skin"), "{findings:?}");
    }
}
