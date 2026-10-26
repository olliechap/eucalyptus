//! Detectors: rules over each player's [`DetectorObservation`] every tick, from the
//! verification spec's table. Stuck, fall-through, out-of-bounds and soft-lock fire once and
//! re-arm when their condition clears; explosion fires once per body until a reset; hitch
//! reports every slow tick, once per world.

use std::collections::{BTreeMap, VecDeque};

use euc_math::WorldPos;
use euc_verify::{FindingDraft, FindingKind};

use crate::{BotObservation, BotSettings, Detector};

/// What detectors see of one player: the bot's view and what the engine knows.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectorObservation {
    pub bot: BotObservation,
    /// The bot asked to move this tick.
    pub input_active: bool,
    /// The game means the pawn to stand still: a cutscene, an interaction, a menu.
    pub idle_intended: bool,
    /// The game says the pawn is falling (a jump, a ledge), so being low is expected.
    pub falling: bool,
    /// Height of the ground under the pawn, when there is ground.
    pub ground_height: Option<f64>,
    /// Below this height everything has left the world.
    pub kill_z: f64,
    /// Inside the navigable or authored bounds.
    pub in_bounds: bool,
    /// Non-vehicle bodies near the player: speed in m/s and kinetic energy in J, by id.
    pub bodies: Vec<(u64, f64, f64)>,
    /// How long the last tick took, and its budget, in milliseconds.
    pub tick_ms: f64,
    pub tick_budget_ms: f64,
    pub tick_hz: u32,
}

fn pos(p: WorldPos) -> [f64; 3] {
    [p.0.x, p.0.y, p.0.z]
}

/// A draft at the pawn's position, identified by the detector and the metre cell it is in.
fn draft(kind: FindingKind, detector: &str, message: String, at: WorldPos) -> FindingDraft {
    let p = pos(at);
    // `+ 0.0` turns -0 into 0, so both sides of zero name one cell.
    let cell = format!(
        "{:.0},{:.0},{:.0}",
        p[0].floor() + 0.0,
        p[1].floor() + 0.0,
        p[2].floor() + 0.0
    );
    let mut draft = FindingDraft::new(kind, message, vec![detector.to_string(), cell]);
    draft.world_pos = Some(p);
    draft
}

/// Input active and the pawn's position variance under `verify.detect.stuck_variance_m2` for
/// `verify.detect.stuck_s`, not in an intended idle.
pub struct StuckDetector {
    window: usize,
    variance_m2: f64,
    positions: VecDeque<[f64; 3]>,
    fired: bool,
}

impl StuckDetector {
    pub fn new(settings: &BotSettings, tick_hz: u32) -> Self {
        Self {
            window: ((settings.stuck_s * f64::from(tick_hz)).ceil() as usize).max(2),
            variance_m2: settings.stuck_variance_m2,
            positions: VecDeque::new(),
            fired: false,
        }
    }
}

/// Mean squared distance from the centroid.
fn variance(points: &VecDeque<[f64; 3]>) -> f64 {
    let n = points.len().max(1) as f64;
    let mut mean = [0.0; 3];
    for p in points {
        for (m, v) in mean.iter_mut().zip(p) {
            *m += v / n;
        }
    }
    points
        .iter()
        .map(|p| (0..3).map(|i| (p[i] - mean[i]).powi(2)).sum::<f64>())
        .sum::<f64>()
        / n
}

impl Detector for StuckDetector {
    fn name(&self) -> &'static str {
        "stuck"
    }

    fn observe(&mut self, obs: &DetectorObservation, _tick: u64) -> Option<FindingDraft> {
        if !obs.input_active || obs.idle_intended {
            self.positions.clear();
            return None;
        }
        self.positions.push_back(pos(obs.bot.pose));
        if self.positions.len() > self.window {
            self.positions.pop_front();
        }
        if self.positions.len() < self.window {
            return None;
        }
        let spread = variance(&self.positions);
        if spread >= self.variance_m2 {
            self.fired = false;
            return None;
        }
        if self.fired {
            return None;
        }
        self.fired = true;
        let seconds = self.window as f64 / f64::from(obs.tick_hz.max(1));
        Some(draft(
            FindingKind::Stuck,
            self.name(),
            format!(
                "player {} pressed to move for {seconds:.1} s but stayed within {:.3} m² (under {} m²)",
                obs.bot.player, spread, self.variance_m2
            ),
            obs.bot.pose,
        ))
    }

    fn reset(&mut self) {
        self.positions.clear();
        self.fired = false;
    }
}

/// The pawn below the ground by `verify.detect.fall_below_m`, or below kill-Z, without a fall
/// state.
pub struct FallThroughDetector {
    below_m: f64,
    fired: bool,
}

impl FallThroughDetector {
    pub fn new(settings: &BotSettings) -> Self {
        Self {
            below_m: settings.fall_below_m,
            fired: false,
        }
    }
}

impl Detector for FallThroughDetector {
    fn name(&self) -> &'static str {
        "fall_through"
    }

    fn observe(&mut self, obs: &DetectorObservation, _tick: u64) -> Option<FindingDraft> {
        let y = obs.bot.pose.0.y;
        let below_ground = obs.ground_height.is_some_and(|g| y < g - self.below_m);
        let through = !obs.falling && (below_ground || y < obs.kill_z);
        if !through {
            self.fired = false;
            return None;
        }
        if std::mem::replace(&mut self.fired, true) {
            return None;
        }
        Some(draft(
            FindingKind::FallThrough,
            self.name(),
            format!(
                "player {} is at y {y:.2} m with no fall state (ground {:?}, kill-Z {})",
                obs.bot.player, obs.ground_height, obs.kill_z
            ),
            obs.bot.pose,
        ))
    }

    fn reset(&mut self) {
        self.fired = false;
    }
}

/// The pawn outside the bounds for more than `verify.detect.out_of_bounds_s`.
pub struct OutOfBoundsDetector {
    limit_ticks: u64,
    outside: u64,
    fired: bool,
}

impl OutOfBoundsDetector {
    pub fn new(settings: &BotSettings, tick_hz: u32) -> Self {
        Self {
            limit_ticks: (settings.out_of_bounds_s * f64::from(tick_hz)).ceil() as u64,
            outside: 0,
            fired: false,
        }
    }
}

impl Detector for OutOfBoundsDetector {
    fn name(&self) -> &'static str {
        "out_of_bounds"
    }

    fn observe(&mut self, obs: &DetectorObservation, _tick: u64) -> Option<FindingDraft> {
        if obs.in_bounds {
            self.outside = 0;
            self.fired = false;
            return None;
        }
        self.outside += 1;
        if self.outside <= self.limit_ticks || std::mem::replace(&mut self.fired, true) {
            return None;
        }
        Some(draft(
            FindingKind::OutOfBounds,
            self.name(),
            format!(
                "player {} has been outside the bounds for {} ticks",
                obs.bot.player, self.outside
            ),
            obs.bot.pose,
        ))
    }

    fn reset(&mut self) {
        self.outside = 0;
        self.fired = false;
    }
}

/// A body faster than `verify.detect.explosion_speed_mps`, or whose kinetic energy grows more
/// than `verify.detect.explosion_energy_ratio` times in one tick.
pub struct ExplosionDetector {
    speed_mps: f64,
    energy_ratio: f64,
    last: Vec<(u64, f64)>,
    fired: Vec<u64>,
    /// Findings for other bodies that exploded in the same tick, reported on the next ticks.
    queued: VecDeque<FindingDraft>,
}

impl ExplosionDetector {
    pub fn new(settings: &BotSettings) -> Self {
        Self {
            speed_mps: settings.explosion_speed_mps,
            energy_ratio: settings.explosion_energy_ratio,
            last: Vec::new(),
            fired: Vec::new(),
            queued: VecDeque::new(),
        }
    }
}

impl Detector for ExplosionDetector {
    fn name(&self) -> &'static str {
        "physics_explosion"
    }

    fn observe(&mut self, obs: &DetectorObservation, _tick: u64) -> Option<FindingDraft> {
        for &(id, speed, energy) in &obs.bodies {
            let before = self.last.iter().find(|(b, _)| *b == id).map(|(_, e)| *e);
            // A body at rest gaining energy is starting to move, not exploding: only a jump
            // from at least a joule counts.
            let jump = before.is_some_and(|e| e >= 1.0 && energy > e * self.energy_ratio);
            if (speed > self.speed_mps || jump) && !self.fired.contains(&id) {
                self.fired.push(id);
                let mut finding = draft(
                    FindingKind::PhysicsExplosion,
                    self.name(),
                    format!(
                        "body {id} near player {} moves at {speed:.1} m/s with {energy:.1} J (was {:?} J)",
                        obs.bot.player, before
                    ),
                    obs.bot.pose,
                );
                finding.identity.push(format!("body {id}"));
                self.queued.push_back(finding);
            }
        }
        self.last = obs.bodies.iter().map(|&(id, _, e)| (id, e)).collect();
        self.queued.pop_front()
    }

    fn reset(&mut self) {
        self.last.clear();
        self.fired.clear();
        self.queued.clear();
    }
}

/// A tick slower than `verify.detect.hitch_ratio` times its budget.
pub struct HitchDetector {
    ratio: f64,
}

impl HitchDetector {
    pub fn new(settings: &BotSettings) -> Self {
        Self {
            ratio: settings.hitch_ratio,
        }
    }
}

impl Detector for HitchDetector {
    fn name(&self) -> &'static str {
        "hitch"
    }

    fn observe(&mut self, obs: &DetectorObservation, tick: u64) -> Option<FindingDraft> {
        if obs.tick_budget_ms <= 0.0 || obs.tick_ms <= obs.tick_budget_ms * self.ratio {
            return None;
        }
        // Every slow tick reports; filing dedupes them by place.
        Some(draft(
            FindingKind::Hitch,
            self.name(),
            format!(
                "tick {tick} took {:.2} ms, over {} × its {:.2} ms budget",
                obs.tick_ms, self.ratio, obs.tick_budget_ms
            ),
            obs.bot.pose,
        ))
    }

    fn per_world(&self) -> bool {
        true
    }
}

/// An active objective the game says it cannot reach (`reachable: Some(false)`) for
/// `verify.detect.soft_lock_s`. Objectives that are done, or whose reachability is unknown, never
/// count.
pub struct SoftLockDetector {
    window: u64,
    /// Ticks each objective has been unreachable, and whether it has fired.
    blocked: BTreeMap<String, (u64, bool)>,
}

impl SoftLockDetector {
    pub fn new(settings: &BotSettings, tick_hz: u32) -> Self {
        Self {
            window: ((settings.soft_lock_s * f64::from(tick_hz)).ceil() as u64).max(1),
            blocked: BTreeMap::new(),
        }
    }
}

impl Detector for SoftLockDetector {
    fn name(&self) -> &'static str {
        "soft_lock"
    }

    fn observe(&mut self, obs: &DetectorObservation, _tick: u64) -> Option<FindingDraft> {
        let stuck: Vec<&str> = obs
            .bot
            .objectives
            .iter()
            .filter(|o| !o.done && o.reachable == Some(false))
            .map(|o| o.id.as_str())
            .collect();
        self.blocked.retain(|id, _| stuck.contains(&id.as_str()));
        let mut found = None;
        for id in stuck {
            let (ticks, fired) = self.blocked.entry(id.to_string()).or_default();
            *ticks += 1;
            if *ticks >= self.window && !*fired && found.is_none() {
                *fired = true;
                let seconds = *ticks as f64 / f64::from(obs.tick_hz.max(1));
                let mut finding = FindingDraft::new(
                    FindingKind::SoftLock,
                    format!(
                        "objective `{id}` stayed active with no reachable completion for {seconds:.1} s (player {})",
                        obs.bot.player
                    ),
                    vec![self.name().to_string(), id.to_string()],
                );
                finding.world_pos = Some(pos(obs.bot.pose));
                found = Some(finding);
            }
        }
        found
    }

    fn reset(&mut self) {
        self.blocked.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, Vec3};

    fn at(x: f64, y: f64, z: f64) -> DetectorObservation {
        DetectorObservation {
            bot: BotObservation {
                player: 0,
                pose: WorldPos(DVec3::new(x, y, z)),
                velocity: Vec3::ZERO,
                on_ground: true,
                nav_cell: None,
                visible: Vec::new(),
                objectives: Vec::new(),
            },
            input_active: true,
            idle_intended: false,
            falling: false,
            ground_height: Some(0.0),
            kill_z: -100.0,
            in_bounds: true,
            bodies: Vec::new(),
            tick_ms: 1.0,
            tick_budget_ms: 16.0,
            tick_hz: 10,
        }
    }

    fn quick() -> BotSettings {
        BotSettings {
            stuck_s: 1.0,
            out_of_bounds_s: 0.5,
            ..BotSettings::default()
        }
    }

    #[test]
    fn stuck_fires_once_and_not_while_idle_or_moving() {
        let mut stuck = StuckDetector::new(&quick(), 10);
        let fired: Vec<u64> = (0..30)
            .filter(|&t| stuck.observe(&at(1.0, 0.0, 1.0), t).is_some())
            .collect();
        assert_eq!(fired, [9], "after a second of ticks, once");
        let mut moving = StuckDetector::new(&quick(), 10);
        assert!((0..30).all(|t| moving.observe(&at(t as f64, 0.0, 0.0), t).is_none()));
        let mut idle = StuckDetector::new(&quick(), 10);
        let mut obs = at(1.0, 0.0, 1.0);
        obs.idle_intended = true;
        assert!((0..30).all(|t| idle.observe(&obs, t).is_none()));
    }

    #[test]
    fn falls_bounds_explosions_and_hitches() {
        let settings = quick();
        let mut fall = FallThroughDetector::new(&settings);
        assert!(fall.observe(&at(0.0, -1.0, 0.0), 0).is_none());
        let deep = fall.observe(&at(0.0, -3.0, 0.0), 1).unwrap();
        assert_eq!(deep.kind, FindingKind::FallThrough);
        assert_eq!(deep.world_pos, Some([0.0, -3.0, 0.0]));
        let mut jumping = at(0.0, -3.0, 0.0);
        jumping.falling = true;
        assert!(FallThroughDetector::new(&settings)
            .observe(&jumping, 0)
            .is_none());

        let mut bounds = OutOfBoundsDetector::new(&settings, 10);
        let mut outside = at(50.0, 0.0, 0.0);
        outside.in_bounds = false;
        let fired: Vec<u64> = (0..20)
            .filter(|&t| bounds.observe(&outside, t).is_some())
            .collect();
        assert_eq!(fired, [5]);

        let mut boom = ExplosionDetector::new(&settings);
        let mut calm = at(0.0, 0.0, 0.0);
        calm.bodies = vec![(7, 2.0, 10.0), (8, 0.0, 0.0)];
        assert!(boom.observe(&calm, 0).is_none());
        let mut kicked = calm.clone();
        kicked.bodies = vec![(7, 30.0, 900.0), (8, 1.0, 5.0)];
        let found = boom.observe(&kicked, 1).unwrap();
        assert!(found.message.contains("body 7"), "{}", found.message);

        let mut hitch = HitchDetector::new(&settings);
        let mut slow = at(0.0, 0.0, 0.0);
        assert!(hitch.observe(&slow, 0).is_none());
        slow.tick_ms = 40.0;
        assert_eq!(hitch.observe(&slow, 1).unwrap().kind, FindingKind::Hitch);
    }
}
