//! Controller aim assist (INPUT-05): target selection through the game's [`AimAssist`]
//! callback, slowdown near the chosen target and rotation that follows it, clamped and written
//! as the frame's [`AimAssistDelta`], apart from the player's own look so the server can audit
//! it ([`AimAssistAudit`], [`audit_check`]).
//!
//! Everything here is a pure function of the tick's inputs, the settings and the candidate list,
//! with `euc_math::det` trig, so a server that queries its own rewound targets recomputes the
//! same delta. Mouse look never gets assist.
//!
//! Angles follow gameplay's look convention: yaw 0 looks down -Z, positive pitch looks up.

use std::f32::consts::{PI, TAU};

use euc_math::{det, Vec3};
use euc_platform::DeviceKind;
use euc_reflect::settings::SettingValue;

use crate::frame::{AimAssistDelta, ViewAngles, AIM_ASSIST_MAX_RAD};
use crate::map::PlayerSlot;

/// The most candidates one tick considers; the rest are dropped in callback order.
pub const MAX_AIM_TARGETS: usize = 16;

pub const AIM_ASSIST_TIER_KEY: &str = "input.aim_assist.tier";
pub const AIM_ASSIST_MAX_TIER_KEY: &str = "input.aim_assist.max_tier";
pub const AIM_ASSIST_GYRO_KEY: &str = "input.aim_assist.gyro";
pub const AIM_ASSIST_INNER_KEY: &str = "input.aim_assist.inner_radius_deg";
pub const AIM_ASSIST_OUTER_KEY: &str = "input.aim_assist.outer_radius_deg";
pub const AIM_ASSIST_SLOWDOWN_KEY: &str = "input.aim_assist.slowdown";
pub const AIM_ASSIST_ROTATION_KEY: &str = "input.aim_assist.rotation_strength";
pub const AIM_ASSIST_MAX_DEG_PER_S_KEY: &str = "input.aim_assist.max_deg_per_s";
pub const AIM_ASSIST_SWITCH_MARGIN_KEY: &str = "input.aim_assist.switch_margin";

/// The spec's cap on the share of a target's angular velocity rotation may follow.
pub const MAX_ROTATION_SHARE: f32 = 0.4;

/// One candidate, as the game's callback reports it for this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimTarget {
    /// The aim point minus the eye, in world axes, metres.
    pub offset: Vec3,
    /// The target's velocity minus the player's, in world axes, m/s: strafing past a still
    /// target gives it angular velocity too.
    pub velocity: Vec3,
    pub net_id: u32,
    pub visible: bool,
    /// Above 1 makes the target easier to pick, below 1 harder.
    pub priority: f32,
}

/// Implemented by gameplay and registered by the game: input cannot see physics or ECS
/// gameplay types. A server implements it over its rewound state for [`audit_check`].
pub trait AimAssist: Send + Sync {
    /// Candidates for `player` looking along `view` this tick, nearest the game's own rules
    /// first. Only the first [`MAX_AIM_TARGETS`] are used.
    fn targets(&self, player: PlayerSlot, view: ViewAngles, out: &mut Vec<AimTarget>);
}

/// The aim assist tiers, weakest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssistTier {
    Off,
    Low,
    #[default]
    Standard,
    High,
}

impl AssistTier {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(Self::Off),
            "low" => Some(Self::Low),
            "standard" => Some(Self::Standard),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    /// How strongly the tier applies the settings. These are fairness defaults: a change
    /// needs human review, as the settings' own defaults do.
    pub fn strength(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Low => 0.5,
            Self::Standard => 1.0,
            Self::High => 1.25,
        }
    }
}

/// The `input.aim_assist.*` settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimAssistSettings {
    pub tier: AssistTier,
    /// The highest tier the mode allows; the tier in force is the lower of the two.
    pub max_tier: AssistTier,
    pub gyro: bool,
    pub inner_radius_deg: f32,
    pub outer_radius_deg: f32,
    /// Look sensitivity multiplier at the inner radius.
    pub slowdown: f32,
    pub rotation_strength: f32,
    /// Most rotation assist may add.
    pub max_deg_per_s: f32,
    /// Share by which a new target must beat the current one, 0 to 1.
    pub switch_margin: f32,
}

impl Default for AimAssistSettings {
    fn default() -> Self {
        Self {
            tier: AssistTier::Standard,
            max_tier: AssistTier::High,
            gyro: true,
            inner_radius_deg: 2.0,
            outer_radius_deg: 6.0,
            slowdown: 0.6,
            rotation_strength: 0.3,
            max_deg_per_s: 20.0,
            switch_margin: 0.2,
        }
    }
}

impl AimAssistSettings {
    /// Reads the settings by key; missing keys keep their defaults and numbers clamp to the
    /// typed ranges.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |k: &str| {
            get(k)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| v as f32)
        };
        let tier = |k: &str| get(k).and_then(|v| v.as_str().and_then(AssistTier::parse));
        if let Some(t) = tier(AIM_ASSIST_TIER_KEY) {
            s.tier = t;
        }
        if let Some(t) = tier(AIM_ASSIST_MAX_TIER_KEY) {
            s.max_tier = t;
        }
        if let Some(on) = get(AIM_ASSIST_GYRO_KEY).and_then(|v| v.as_bool()) {
            s.gyro = on;
        }
        if let Some(v) = num(AIM_ASSIST_INNER_KEY) {
            s.inner_radius_deg = v.clamp(0.0, 20.0);
        }
        if let Some(v) = num(AIM_ASSIST_OUTER_KEY) {
            s.outer_radius_deg = v.clamp(0.0, 30.0);
        }
        if let Some(v) = num(AIM_ASSIST_SLOWDOWN_KEY) {
            s.slowdown = v.clamp(0.0, 1.0);
        }
        if let Some(v) = num(AIM_ASSIST_ROTATION_KEY) {
            s.rotation_strength = v.clamp(0.0, MAX_ROTATION_SHARE);
        }
        if let Some(v) = num(AIM_ASSIST_MAX_DEG_PER_S_KEY) {
            s.max_deg_per_s = v.clamp(0.0, 90.0);
        }
        if let Some(v) = num(AIM_ASSIST_SWITCH_MARGIN_KEY) {
            s.switch_margin = (v / 100.0).clamp(0.0, 1.0);
        }
        s
    }

    /// The tier in force: the player's, never above the mode's limit.
    pub fn effective_tier(&self) -> AssistTier {
        self.tier.min(self.max_tier)
    }

    /// The sensitivity multiplier at the inner radius for the tier in force.
    pub fn effective_slowdown(&self) -> f32 {
        let strength = self.effective_tier().strength();
        (1.0 - (1.0 - self.slowdown) * strength).clamp(0.0, 1.0)
    }

    /// The share of a target's angular velocity rotation follows, for the tier in force.
    pub fn effective_rotation(&self) -> f32 {
        (self.rotation_strength * self.effective_tier().strength()).clamp(0.0, MAX_ROTATION_SHARE)
    }
}

/// Where this tick's look came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LookSource {
    #[default]
    Mouse,
    Stick,
    Gyro,
}

impl LookSource {
    /// The source a frame's device implies: a keyboard or mouse frame is mouse look.
    pub fn of_device(kind: DeviceKind, gyro: bool) -> Self {
        match kind {
            DeviceKind::Keyboard | DeviceKind::Mouse => Self::Mouse,
            DeviceKind::Gamepad if gyro => Self::Gyro,
            DeviceKind::Gamepad => Self::Stick,
        }
    }

    /// The source a frame says its view came from: its device kind and
    /// [`InputFrameFlags::GYRO_LOOK`](crate::InputFrameFlags::GYRO_LOOK).
    pub fn of_frame(frame: &crate::InputFrame) -> Self {
        Self::of_device(
            frame.device_kind,
            frame.flags.contains(crate::InputFrameFlags::GYRO_LOOK),
        )
    }

    /// Writes this source on `frame`: sets [`InputFrameFlags::GYRO_LOOK`](crate::InputFrameFlags::GYRO_LOOK)
    /// for gyro look on a gamepad frame and clears it otherwise. The game calls it when it fills
    /// in the frame's view, so the server holds a gyro turn to no stick turn rate.
    pub fn mark(self, frame: &mut crate::InputFrame) {
        let gyro = crate::InputFrameFlags::GYRO_LOOK;
        frame.flags.0 &= !gyro;
        if self == Self::Gyro && frame.device_kind == DeviceKind::Gamepad {
            frame.flags.0 |= gyro;
        }
    }
}

/// One tick's inputs to the pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AssistInput {
    /// The view at the start of the tick, before the player's look.
    pub view: ViewAngles,
    /// The player's own look change this tick, radians.
    pub look: ViewAngles,
    /// The look or move input is outside its dead zone: the player's own look turned the view,
    /// or a move or look action's axis is non-zero ([`assist_moving`]). Any other axis, such as
    /// a trigger or aim-down-sights, does not count.
    pub moving: bool,
    pub source: LookSource,
    /// The tick's length, seconds.
    pub dt: f32,
}

/// What persists between ticks: the target assist is holding, by net id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AimAssistState {
    pub target: Option<u32>,
}

/// Wraps an angle into (-π, π].
fn wrap(a: f32) -> f32 {
    let w = (a + PI).rem_euclid(TAU) - PI;
    if w <= -PI {
        w + TAU
    } else {
        w
    }
}

/// The yaw and pitch a direction looks along.
fn angles_of(d: Vec3) -> ViewAngles {
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    ViewAngles {
        yaw: det::atan2(-d.x, -d.z),
        pitch: det::atan2(d.y, flat),
    }
}

/// A target's yaw and pitch rates, radians per second.
fn angular_rate(t: &AimTarget) -> (f32, f32) {
    let (p, v) = (t.offset, t.velocity);
    let flat2 = p.x * p.x + p.z * p.z;
    if flat2 <= f32::EPSILON {
        return (0.0, 0.0);
    }
    let flat = flat2.sqrt();
    let yaw = (v.x * p.z - p.x * v.z) / flat2;
    let flat_rate = (p.x * v.x + p.z * v.z) / flat;
    let pitch = (v.y * flat - p.y * flat_rate) / (p.y * p.y + flat2);
    (yaw, pitch)
}

/// The angle from the crosshair at `view` to `t`, and the yaw and pitch offsets.
fn offset_from(view: ViewAngles, t: &AimTarget) -> (f32, f32, f32) {
    let at = angles_of(t.offset);
    let dyaw = wrap(at.yaw - view.yaw);
    let dpitch = at.pitch - view.pitch;
    ((dyaw * dyaw + dpitch * dpitch).sqrt(), dyaw, dpitch)
}

/// Lower is better: angular distance over priority.
fn score(distance: f32, t: &AimTarget) -> f32 {
    distance / t.priority.max(0.01)
}

/// The target to hold this tick: the best visible candidate inside the outer radius, kept
/// unless another beats it by the switch margin. Its index in `targets` and its distance.
fn choose(
    settings: &AimAssistSettings,
    state: &AimAssistState,
    view: ViewAngles,
    targets: &[AimTarget],
) -> Option<(usize, f32)> {
    let outer = settings
        .outer_radius_deg
        .max(settings.inner_radius_deg)
        .to_radians();
    let mut best: Option<(usize, f32, f32)> = None;
    let mut current: Option<(usize, f32, f32)> = None;
    for (i, t) in targets.iter().enumerate().take(MAX_AIM_TARGETS) {
        if !t.visible {
            continue;
        }
        let (d, _, _) = offset_from(view, t);
        if d > outer {
            continue;
        }
        let s = score(d, t);
        if best.is_none_or(|(_, _, b)| s < b) {
            best = Some((i, d, s));
        }
        if state.target == Some(t.net_id) && current.is_none() {
            current = Some((i, d, s));
        }
    }
    let pick = match (current, best) {
        (Some(c), Some(b)) if b.2 < c.2 * (1.0 - settings.switch_margin) => b,
        (Some(c), _) => c,
        (None, b) => b?,
    };
    Some((pick.0, pick.1))
}

/// The slowdown multiplier at angular distance `d`: `slowdown` inside the inner radius, 1×
/// at the outer, linear between; a step at the inner radius when outer ≤ inner.
fn slowdown_at(d: f32, slowdown: f32, inner: f32, outer: f32) -> f32 {
    if d <= inner {
        slowdown
    } else if outer <= inner || d >= outer {
        1.0
    } else {
        slowdown + (1.0 - slowdown) * (d - inner) / (outer - inner)
    }
}

/// Runs one tick of the pipeline. `state` keeps the held target between ticks.
pub fn aim_assist(
    settings: &AimAssistSettings,
    state: &mut AimAssistState,
    input: &AssistInput,
    targets: &[AimTarget],
) -> AimAssistDelta {
    aim_assist_step(settings, state, input, targets).delta
}

/// One tick of the pipeline, taken apart for a trace (INPUT-17).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AimAssistStep {
    /// The held target's net id, if any.
    pub target: Option<u32>,
    /// The slowdown multiplier on the player's own look: 1 with no target.
    pub slowdown: f32,
    /// The rotation that follows the target, radians this tick, before the final clamp.
    pub rotation: ViewAngles,
    pub delta: AimAssistDelta,
}

/// [`aim_assist`] with its parts: the held target, the slowdown and the rotation.
pub fn aim_assist_step(
    settings: &AimAssistSettings,
    state: &mut AimAssistState,
    input: &AssistInput,
    targets: &[AimTarget],
) -> AimAssistStep {
    let none = AimAssistStep {
        slowdown: 1.0,
        ..AimAssistStep::default()
    };
    let applies = match input.source {
        LookSource::Mouse => false,
        LookSource::Stick => true,
        LookSource::Gyro => settings.gyro,
    };
    if !applies || settings.effective_tier() == AssistTier::Off {
        state.target = None;
        return none;
    }
    let Some((index, d)) = choose(settings, state, input.view, targets) else {
        state.target = None;
        return none;
    };
    let target = &targets[index];
    state.target = Some(target.net_id);
    // Slowdown takes back part of the player's own look near the target.
    let m = slowdown_at(
        d,
        settings.effective_slowdown(),
        settings.inner_radius_deg.to_radians(),
        settings.outer_radius_deg.to_radians(),
    );
    let mut yaw = (m - 1.0) * input.look.yaw;
    let mut pitch = (m - 1.0) * input.look.pitch;
    let mut rotation = ViewAngles::default();
    // Rotation follows the target while the player moves or looks.
    if input.moving && input.dt > 0.0 {
        let (yaw_rate, pitch_rate) = angular_rate(target);
        let share = settings.effective_rotation();
        let cap = settings.max_deg_per_s.to_radians() * input.dt;
        rotation.yaw = (yaw_rate * share * input.dt).clamp(-cap, cap);
        rotation.pitch = (pitch_rate * share * input.dt).clamp(-cap, cap);
        yaw += rotation.yaw;
        pitch += rotation.pitch;
    }
    AimAssistStep {
        target: Some(target.net_id),
        slowdown: m,
        rotation,
        delta: AimAssistDelta {
            yaw: yaw.clamp(-AIM_ASSIST_MAX_RAD, AIM_ASSIST_MAX_RAD),
            pitch: pitch.clamp(-AIM_ASSIST_MAX_RAD, AIM_ASSIST_MAX_RAD),
            target: Some(target.net_id),
        },
    }
}

/// The ticks of trace [`AimAssistRunner`] keeps per player: ten seconds at 60 Hz.
pub const AIM_ASSIST_TRACE_TICKS: usize = 600;

/// One tick of [`AimAssistRunner`]'s trace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimAssistTraceRow {
    pub tick: u64,
    pub source: LookSource,
    pub moving: bool,
    pub step: AimAssistStep,
}

/// Runs aim assist on each tick's frames (INPUT-17): the game's [`AimAssist`] callback, the
/// settings in force, each player's held target and view, and a trace of the last
/// [`AIM_ASSIST_TRACE_TICKS`] ticks per player for `input_aim_assist_trace`.
/// [`crate::InputRuntime::assemble_frames`] calls [`Self::apply`] on every frame it builds.
pub struct AimAssistRunner {
    pub settings: AimAssistSettings,
    source: std::sync::Arc<dyn AimAssist>,
    players: std::collections::BTreeMap<PlayerSlot, Held>,
    targets: Vec<AimTarget>,
    /// The frame axes that count as the player moving: the move and look actions' axes.
    motion_axes: Vec<usize>,
}

/// Whether a tick counts as the player moving for aim assist's rotation (INPUT-17): their own
/// look turned the view, or one of `motion_axes` (the frame axes of the move and look actions)
/// is non-zero. Other axes, such as a trigger or an aim-down-sights axis, never count. Frame axes
/// are past their dead zones already. A server that recomputes a client's assist for the audit
/// uses this same rule, so an honest client's delta matches.
pub fn assist_moving(look: ViewAngles, axes: &[f32], motion_axes: &[usize]) -> bool {
    look.yaw != 0.0
        || look.pitch != 0.0
        || motion_axes
            .iter()
            .any(|&i| axes.get(i).is_some_and(|a| *a != 0.0))
}

#[derive(Default)]
struct Held {
    state: AimAssistState,
    /// The view the player's last frame ended at.
    view: Option<ViewAngles>,
    trace: std::collections::VecDeque<AimAssistTraceRow>,
}

impl AimAssistRunner {
    pub fn new(settings: AimAssistSettings, source: std::sync::Arc<dyn AimAssist>) -> Self {
        Self {
            settings,
            source,
            players: std::collections::BTreeMap::new(),
            targets: Vec::with_capacity(MAX_AIM_TARGETS),
            motion_axes: Vec::new(),
        }
    }

    /// Counts `axes` (frame axis indices) as the player moving ([`assist_moving`]). With none
    /// set, only the player's own look counts.
    pub fn set_motion_axes(&mut self, axes: &[usize]) {
        self.motion_axes.clear();
        self.motion_axes.extend_from_slice(axes);
    }

    /// Counts the frame axes of `actions` (the game's move and look actions) in `assembler`'s
    /// layout as the player moving. An action with no frame axis adds none.
    pub fn with_motion_actions(
        mut self,
        assembler: &crate::InputFrameAssembler,
        actions: &[crate::ActionId],
    ) -> Self {
        self.motion_axes.clear();
        for &action in actions {
            if let Some((x, y)) = assembler.axes_of(action) {
                self.motion_axes.push(x);
                self.motion_axes.extend(y);
            }
        }
        self
    }

    /// The frame axes that count as the player moving.
    pub fn motion_axes(&self) -> &[usize] {
        &self.motion_axes
    }

    /// Fills `frame.aim_assist` for `player`'s frame of a tick `dt` seconds long. The tick's
    /// look is the frame's view less the view the player's previous frame ended at (none on a
    /// first frame); the player moves when that look or a motion axis is non-zero
    /// ([`assist_moving`]); the source is the frame's ([`LookSource::of_frame`]).
    pub fn apply(&mut self, player: PlayerSlot, frame: &mut crate::InputFrame, dt: f32) {
        let held = self.players.entry(player).or_default();
        let end = frame.view;
        let start = held.view.unwrap_or(end);
        let look = ViewAngles {
            yaw: wrap(end.yaw - start.yaw),
            pitch: end.pitch - start.pitch,
        };
        let source = LookSource::of_frame(frame);
        let moving = assist_moving(look, &frame.axes, &self.motion_axes);
        let input = AssistInput {
            view: start,
            look,
            moving,
            source,
            dt,
        };
        self.targets.clear();
        if source != LookSource::Mouse && self.settings.effective_tier() != AssistTier::Off {
            self.source.targets(player, start, &mut self.targets);
        }
        let step = aim_assist_step(&self.settings, &mut held.state, &input, &self.targets);
        frame.aim_assist = step.delta;
        held.view = Some(end);
        if held.trace.len() == AIM_ASSIST_TRACE_TICKS {
            held.trace.pop_front();
        }
        held.trace.push_back(AimAssistTraceRow {
            tick: frame.tick,
            source,
            moving,
            step,
        });
    }

    /// `player`'s last `ticks` trace rows, oldest first.
    pub fn trace(&self, player: PlayerSlot, ticks: usize) -> Vec<AimAssistTraceRow> {
        self.players.get(&player).map_or_else(Vec::new, |held| {
            let skip = held.trace.len().saturating_sub(ticks);
            held.trace.iter().skip(skip).copied().collect()
        })
    }

    /// Forgets `player`'s held target, view and trace, as when they leave.
    pub fn forget(&mut self, player: PlayerSlot) {
        self.players.remove(&player);
    }
}

/// What the client recorded for one tick, for the server to check against its own rewound
/// targets. Targets are not part of it: the server never trusts the client's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimAssistAudit {
    pub tick: u64,
    pub player: PlayerSlot,
    pub input: AssistInput,
    pub settings: AimAssistSettings,
    /// The held target before this tick.
    pub previous: Option<u32>,
    /// The net id of the target the delta names (the delta's own `target` since
    /// `INPUT_FRAME_VERSION` 3).
    pub target_net_id: Option<u32>,
    pub delta: AimAssistDelta,
}

/// The result of checking one audit record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditVerdict {
    /// The delta matches the server's recomputation within one codec step.
    Agrees,
    /// A mouse frame carried assist.
    MouseAssist,
    /// An axis exceeds the codec's limit.
    OutOfBounds,
    /// The recomputation differs by more than one codec step, or chose another target.
    Differs,
}

/// One step of the codec's 10-bit aim assist quantisation.
pub fn audit_step() -> f32 {
    AIM_ASSIST_MAX_RAD / 511.0
}

/// Checks `record` by recomputing it from `targets` (the server's own query on its rewound
/// state) with the mode's limit `max_tier` from the server, never the client's.
pub fn audit_check(
    record: &AimAssistAudit,
    targets: &[AimTarget],
    max_tier: AssistTier,
) -> AuditVerdict {
    let d = record.delta;
    if record.input.source == LookSource::Mouse && (d.yaw != 0.0 || d.pitch != 0.0) {
        return AuditVerdict::MouseAssist;
    }
    if d.yaw.abs() > AIM_ASSIST_MAX_RAD || d.pitch.abs() > AIM_ASSIST_MAX_RAD {
        return AuditVerdict::OutOfBounds;
    }
    let settings = AimAssistSettings {
        max_tier: record.settings.max_tier.min(max_tier),
        ..record.settings
    };
    let mut state = AimAssistState {
        target: record.previous,
    };
    let again = aim_assist(&settings, &mut state, &record.input, targets);
    let step = audit_step();
    let close = (again.yaw - d.yaw).abs() <= step && (again.pitch - d.pitch).abs() <= step;
    if close && state.target == record.target_net_id {
        AuditVerdict::Agrees
    } else {
        AuditVerdict::Differs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// A target `deg` degrees to the right of the crosshair at 10 m, moving right at `speed`.
    fn target(net_id: u32, deg: f32, speed: f32) -> AimTarget {
        let a = deg.to_radians();
        AimTarget {
            offset: Vec3::new(10.0 * a.sin(), 0.0, -10.0 * a.cos()),
            velocity: Vec3::new(speed, 0.0, 0.0),
            net_id,
            visible: true,
            priority: 1.0,
        }
    }

    fn stick(look_yaw: f32) -> AssistInput {
        AssistInput {
            view: ViewAngles::default(),
            look: ViewAngles {
                yaw: look_yaw,
                pitch: 0.0,
            },
            moving: true,
            source: LookSource::Stick,
            dt: DT,
        }
    }

    #[test]
    fn assist_off_gives_zero_delta() {
        let targets = [target(1, 1.0, 5.0)];
        for settings in [
            AimAssistSettings {
                tier: AssistTier::Off,
                ..AimAssistSettings::default()
            },
            AimAssistSettings {
                max_tier: AssistTier::Off,
                ..AimAssistSettings::default()
            },
        ] {
            let mut state = AimAssistState::default();
            let delta = aim_assist(&settings, &mut state, &stick(0.01), &targets);
            assert_eq!(delta, AimAssistDelta::default());
            assert_eq!(state.target, None);
        }
        // Nothing to hold: no delta either.
        let mut state = AimAssistState::default();
        let none = aim_assist(&AimAssistSettings::default(), &mut state, &stick(0.01), &[]);
        assert_eq!(none, AimAssistDelta::default());
    }

    #[test]
    fn mouse_look_never_gets_assist() {
        let targets = [target(1, 0.5, 8.0)];
        let mut state = AimAssistState::default();
        let input = AssistInput {
            source: LookSource::of_device(DeviceKind::Mouse, false),
            ..stick(0.01)
        };
        let settings = AimAssistSettings {
            tier: AssistTier::High,
            ..AimAssistSettings::default()
        };
        assert_eq!(
            aim_assist(&settings, &mut state, &input, &targets),
            AimAssistDelta::default()
        );
        // Gyro gets it only with the gyro row on.
        let gyro = AssistInput {
            source: LookSource::Gyro,
            ..stick(0.01)
        };
        let off = AimAssistSettings {
            gyro: false,
            ..settings
        };
        assert_eq!(
            aim_assist(&off, &mut state, &gyro, &targets),
            AimAssistDelta::default()
        );
        assert_ne!(
            aim_assist(&settings, &mut state, &gyro, &targets),
            AimAssistDelta::default()
        );
    }

    #[test]
    fn assist_bounded_by_limits() {
        // A very fast target right on the crosshair, at the strongest tier and the widest
        // settings: rotation stops at max_deg_per_s and the total at the codec's limit.
        let settings = AimAssistSettings {
            tier: AssistTier::High,
            rotation_strength: 0.4,
            max_deg_per_s: 90.0,
            slowdown: 0.0,
            ..AimAssistSettings::default()
        };
        let fast = [target(1, 0.0, 500.0)];
        let mut state = AimAssistState::default();
        let rotation_only = aim_assist(&settings, &mut state, &stick(0.0), &fast);
        let cap = 90f32.to_radians() * DT;
        assert!(rotation_only.yaw.abs() <= cap + 1e-6, "{rotation_only:?}");
        assert!(rotation_only.yaw < 0.0);
        // A long tick and a huge stick look still stay inside ±0.05 rad on each axis.
        let input = AssistInput {
            dt: 1.0,
            look: ViewAngles {
                yaw: 3.0,
                pitch: -3.0,
            },
            ..stick(0.0)
        };
        let big = aim_assist(&settings, &mut state, &input, &fast);
        assert!(big.yaw.abs() <= AIM_ASSIST_MAX_RAD && big.pitch.abs() <= AIM_ASSIST_MAX_RAD);
        assert_eq!(big.pitch, AIM_ASSIST_MAX_RAD);
        // The rotation share never passes the spec's 40% cap, whatever the tier.
        assert!(settings.effective_rotation() <= MAX_ROTATION_SHARE);
        // The tier in force never passes the mode's limit.
        let capped = AimAssistSettings {
            max_tier: AssistTier::Low,
            ..settings
        };
        assert_eq!(capped.effective_tier(), AssistTier::Low);
        assert!(capped.effective_slowdown() > settings.effective_slowdown());
    }

    #[test]
    fn slowdown_fades_from_inner_to_outer_radius() {
        let settings = AimAssistSettings::default();
        let look = 0.01;
        let at = |deg: f32| {
            let mut state = AimAssistState::default();
            let input = AssistInput {
                moving: false,
                ..stick(look)
            };
            aim_assist(&settings, &mut state, &input, &[target(1, deg, 0.0)]).yaw
        };
        // Inside the inner radius: look scaled to 0.6×.
        assert!((at(1.0) - (0.6 - 1.0) * look).abs() < 1e-6);
        // Half way between 2° and 6°: 0.8×.
        assert!((at(4.0) - (0.8 - 1.0) * look).abs() < 1e-5, "{}", at(4.0));
        // Outside the outer radius there is no target to hold.
        assert_eq!(at(7.0), 0.0);
        assert_eq!(slowdown_at(0.05, 0.6, 0.03, 0.03), 1.0);
        assert_eq!(slowdown_at(0.02, 0.6, 0.03, 0.01), 0.6);
    }

    #[test]
    fn targets_switch_only_past_the_margin() {
        let settings = AimAssistSettings::default();
        let mut state = AimAssistState::default();
        let input = AssistInput {
            moving: false,
            ..stick(0.0)
        };
        aim_assist(&settings, &mut state, &input, &[target(1, 3.0, 0.0)]);
        assert_eq!(state.target, Some(1));
        // 10% closer is not enough to switch.
        let near = [target(1, 3.0, 0.0), target(2, 2.7, 0.0)];
        let d = aim_assist(&settings, &mut state, &input, &near);
        // The frame names the target by its net id (INPUT_FRAME_VERSION 3), not its index.
        assert_eq!((state.target, d.target), (Some(1), Some(1)));
        // Half the distance is.
        let nearer = [target(1, 3.0, 0.0), target(2, 1.5, 0.0)];
        let d = aim_assist(&settings, &mut state, &input, &nearer);
        assert_eq!((state.target, d.target), (Some(2), Some(2)));
        // A target that hides is dropped.
        let mut hidden = nearer;
        hidden[1].visible = false;
        aim_assist(&settings, &mut state, &input, &hidden);
        assert_eq!(state.target, Some(1));
    }

    #[test]
    fn strafing_past_a_still_target_rotates_towards_it() {
        // The player strafes left, so the target moves right relative to the eye.
        let settings = AimAssistSettings::default();
        let mut state = AimAssistState::default();
        let t = AimTarget {
            velocity: Vec3::new(4.0, 0.0, 0.0),
            ..target(1, 1.0, 0.0)
        };
        let d = aim_assist(&settings, &mut state, &stick(0.0), &[t]);
        // Moving towards +X at 4 m/s, 10 m out: about 0.4 rad/s, and +X is negative yaw
        // (yaw 0 looks down -Z). Rotation follows 30% of it over one tick.
        let want = -0.4 * 0.3 * DT;
        assert!((d.yaw - want).abs() < want.abs() * 0.05, "{d:?} vs {want}");
        assert!(angles_of(Vec3::new(1.0, 0.0, -1.0)).yaw < 0.0);
    }

    #[test]
    fn the_audit_record_matches_the_delta() {
        let settings = AimAssistSettings::default();
        let targets = [target(7, 1.0, 3.0), target(9, 4.0, -2.0)];
        let mut state = AimAssistState::default();
        let input = stick(0.004);
        let previous = state.target;
        let delta = aim_assist(&settings, &mut state, &input, &targets);
        let record = AimAssistAudit {
            tick: 42,
            player: PlayerSlot(0),
            input,
            settings,
            previous,
            target_net_id: state.target,
            delta,
        };
        assert_eq!(record.target_net_id, Some(7));
        // The server's own query finds the same targets: it agrees, after the codec too.
        assert_eq!(
            audit_check(&record, &targets, AssistTier::High),
            AuditVerdict::Agrees
        );
        let mut frame = crate::InputFrame::new(42, 0);
        frame.aim_assist = delta;
        let schema = crate::InputSchema::new(&[], &[]).unwrap();
        let decoded = frame.quantized(&schema);
        let sent = AimAssistAudit {
            delta: decoded.aim_assist,
            ..record
        };
        assert_eq!(
            audit_check(&sent, &targets, AssistTier::High),
            AuditVerdict::Agrees
        );
        // A tampered delta, a mouse frame with assist, and a mode that allows none all fail.
        let tampered = AimAssistAudit {
            delta: AimAssistDelta {
                yaw: delta.yaw + 0.01,
                ..delta
            },
            ..record
        };
        assert_eq!(
            audit_check(&tampered, &targets, AssistTier::High),
            AuditVerdict::Differs
        );
        let mouse = AimAssistAudit {
            input: AssistInput {
                source: LookSource::Mouse,
                ..input
            },
            ..record
        };
        assert_eq!(
            audit_check(&mouse, &targets, AssistTier::High),
            AuditVerdict::MouseAssist
        );
        assert_eq!(
            audit_check(&record, &targets, AssistTier::Off),
            AuditVerdict::Differs
        );
        let wild = AimAssistAudit {
            delta: AimAssistDelta { yaw: 0.2, ..delta },
            ..record
        };
        assert_eq!(
            audit_check(&wild, &targets, AssistTier::High),
            AuditVerdict::OutOfBounds
        );
    }
}
