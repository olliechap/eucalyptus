//! Gyro aiming and flick stick (INPUT-06, module spec "Gyro").
//!
//! [`GyroLook`] turns the look player's [`RawInputKind::PadMotion`] samples into view turn:
//!
//! - **Calibration.** Each pad has a [`GyroCalibration`] that removes the gyro's bias. With
//!   `input.gyro.auto_calibrate` it learns the bias whenever the pad has been still for a
//!   second: still means the rate stays within 0.03 rad/s of its recent average, the
//!   acceleration within 0.3 m/s² of its own, and the rate under 0.2 rad/s, and the bias is the
//!   mean rate over the still stretch. Any movement starts the second again. Once calibrated, a
//!   still stretch moves the bias only when its mean is within 0.02 rad/s of the bias the
//!   stretch began with, so tracking drift never mistakes a slow, steady pan for bias; a
//!   stretch still for five seconds whose averaged rate stayed within 0.02 rad/s after its
//!   first second
//!   takes its mean outright, so a wrong calibration does not last. A game can also
//!   calibrate by hand ([`GyroCalibration::begin_manual`] and
//!   [`GyroCalibration::finish_manual`]) while the player puts the pad down.
//! - **Space** (`input.gyro.space`), after Jibb Smart's GyroWiki. Local turns about the pad's
//!   own axes: yaw about its up axis, pitch about its right axis. Player (the default) yaws
//!   about gravity, taking a bounded share of the pad's yaw and roll so a tilted pad still
//!   turns the way the hands do. World yaws exactly about gravity and pitches about the
//!   pad's right axis flattened onto the horizontal, fading pitch out as the pad turns on its
//!   side, where that axis is vertical. Gravity is the acceleration low-passed over 0.1 s, not
//!   fused with the gyro.
//! - **Sensitivity** (`input.gyro.sensitivity`) is degrees of view per degree of pad, the same
//!   at every rate: there is no acceleration curve. Turning the pad right turns the view
//!   right and tipping its far edge up looks up; `input.look.invert_y` is for sticks and the
//!   mouse and does not change the gyro.
//! - **Mode** (`input.gyro.mode`): on, off, or automatic, which turns the view only with samples
//!   from a handheld's built-in controls: each pad's `DeviceInfo::handheld`, which platform's SDL
//!   backend reports for the Steam Deck (PLAT-10), or [`GyroLook::handheld`], which the game may
//!   set for every pad. A docked handheld's controls do not turn gyro on for an external pad, and a
//!   desk pad's gyro stays off by default. With `input.gyro.aim_only` the gyro turns only while the
//!   game aims ([`crate::InputRuntime::set_aim`]).
//!
//! [`FlickStick`] (`input.gyro.flick_stick`, off by default): pushing the right stick to its
//! edge turns the view to face the way it points, over `input.gyro.flick_time_ms` with an
//! ease-out; turning the stick around its edge then turns the view by the same angle. The
//! stick is judged once all of a sample's axis events at one time are in, so a diagonal push
//! flicks straight to its angle. A game that turns flick stick on leaves its own right-stick
//! look unbound.
//!
//! The five motion rows (mode, sensitivity, aim only, space, auto-calibration) are read but not
//! live: platform's SDL backend reports `PadMotion` (PLAT-10), but none is verified on a real pad
//! until the person check passes, so PLAT-11 turns them live. The two flick-stick rows are live,
//! since every pad has a right stick.
//!
//! The turn goes to [`crate::LookLatch::add_turn`] at each sample, so it reaches the tick's
//! `InputFrame` and the camera's latched view.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};

use euc_platform::{DeviceEvent, DeviceId, PadAxis, RawInputEvent, RawInputKind};
use euc_reflect::settings::SettingValue;

/// `input.gyro.mode`: `auto`, `off` or `on`.
pub const GYRO_MODE_KEY: &str = "input.gyro.mode";
/// `input.gyro.sensitivity`: degrees of view per degree of pad.
pub const GYRO_SENSITIVITY_KEY: &str = "input.gyro.sensitivity";
/// `input.gyro.aim_only`.
pub const GYRO_AIM_ONLY_KEY: &str = "input.gyro.aim_only";
/// `input.gyro.space`: `local`, `player` or `world`.
pub const GYRO_SPACE_KEY: &str = "input.gyro.space";
/// `input.gyro.auto_calibrate`.
pub const GYRO_AUTO_CALIBRATE_KEY: &str = "input.gyro.auto_calibrate";
/// `input.gyro.flick_stick`.
pub const GYRO_FLICK_STICK_KEY: &str = "input.gyro.flick_stick";
/// `input.gyro.flick_time_ms`.
pub const GYRO_FLICK_TIME_KEY: &str = "input.gyro.flick_time_ms";

/// Every `input.gyro.*` key [`GyroSettings::from_settings`] reads.
pub const GYRO_KEYS: [&str; 7] = [
    GYRO_MODE_KEY,
    GYRO_SENSITIVITY_KEY,
    GYRO_AIM_ONLY_KEY,
    GYRO_SPACE_KEY,
    GYRO_AUTO_CALIBRATE_KEY,
    GYRO_FLICK_STICK_KEY,
    GYRO_FLICK_TIME_KEY,
];

/// Seconds a pad must stay still before auto-calibration takes its bias.
pub const CALIBRATION_STILL_SECS: f32 = 1.0;
/// Seconds of stillness after which auto-calibration takes the mean whatever the bias was.
pub const CALIBRATION_RESET_SECS: f32 = 5.0;
/// Rate noise, in radians per second, still allowed around the recent average.
const STILL_RATE_NOISE: f32 = 0.03;
/// Acceleration noise, in metres per second squared, still allowed around the recent average.
const STILL_ACCEL_NOISE: f32 = 0.3;
/// No bias is this large: a rate above it is the pad turning, and a first calibration never
/// takes a bias above it.
const MAX_BIAS: f32 = 0.2;
/// Once calibrated, how far a still stretch's mean may sit from the bias it began with and
/// still move it: drift, not a slow pan.
const MAX_DRIFT: f32 = 0.02;
/// Time constant of the averages stillness compares against.
const STILL_AVERAGE_SECS: f32 = 0.05;
/// Time constant of the gravity estimate.
const GRAVITY_SECS: f32 = 0.1;
/// Player space takes the pad's yaw and roll up to this multiple of its yaw about gravity.
const YAW_RELAX: f32 = 1.41;
/// The longest gap between two samples that still counts as turning: a pad that stalls does not
/// throw the view.
const MAX_SAMPLE_GAP_NS: u64 = 50_000_000;
/// Stick magnitude that starts a flick, and the one it must fall below to end it.
pub const FLICK_THRESHOLD: f32 = 0.9;
const FLICK_RELEASE: f32 = 0.8;

/// `input.gyro.mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GyroMode {
    /// On for a handheld, off for a desk pad.
    #[default]
    Auto,
    Off,
    On,
}

/// `input.gyro.space`: how pad rotation becomes view rotation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GyroSpace {
    /// The pad's own axes.
    Local,
    /// Yaw about gravity with a bounded share of the pad's own yaw and roll.
    #[default]
    Player,
    /// Yaw exactly about gravity, pitch about the horizontal.
    World,
}

/// The player's gyro and flick-stick settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GyroSettings {
    pub mode: GyroMode,
    /// Degrees of view per degree of pad.
    pub sensitivity: f32,
    pub aim_only: bool,
    pub space: GyroSpace,
    pub auto_calibrate: bool,
    pub flick_stick: bool,
    /// Milliseconds a flick takes; 0 turns at once.
    pub flick_time_ms: u32,
}

impl Default for GyroSettings {
    fn default() -> Self {
        Self {
            mode: GyroMode::Auto,
            sensitivity: 1.0,
            aim_only: false,
            space: GyroSpace::Player,
            auto_calibrate: true,
            flick_stick: false,
            flick_time_ms: 100,
        }
    }
}

impl GyroSettings {
    /// Reads the `input.gyro.*` settings by key. Missing keys and unknown choices keep their
    /// defaults; numbers clamp to the typed ranges (sensitivity 0.1 to 10, flick time 0 to
    /// 500 ms).
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |k: &str| get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        let flag = |k: &str| get(k).and_then(|v| v.as_bool());
        let choice = |k: &str| get(k).and_then(|v| v.as_str().map(str::to_owned));
        match choice(GYRO_MODE_KEY).as_deref() {
            Some("auto") => s.mode = GyroMode::Auto,
            Some("off") => s.mode = GyroMode::Off,
            Some("on") => s.mode = GyroMode::On,
            _ => {}
        }
        if let Some(v) = num(GYRO_SENSITIVITY_KEY) {
            s.sensitivity = v.clamp(0.1, 10.0) as f32;
        }
        if let Some(v) = flag(GYRO_AIM_ONLY_KEY) {
            s.aim_only = v;
        }
        match choice(GYRO_SPACE_KEY).as_deref() {
            Some("local") => s.space = GyroSpace::Local,
            Some("player") => s.space = GyroSpace::Player,
            Some("world") => s.space = GyroSpace::World,
            _ => {}
        }
        if let Some(v) = flag(GYRO_AUTO_CALIBRATE_KEY) {
            s.auto_calibrate = v;
        }
        if let Some(v) = flag(GYRO_FLICK_STICK_KEY) {
            s.flick_stick = v;
        }
        if let Some(v) = num(GYRO_FLICK_TIME_KEY) {
            s.flick_time_ms = v.clamp(0.0, 500.0).round() as u32;
        }
        s
    }

    /// Whether the gyro turns the view, for a pad that is (or is not) a handheld.
    pub fn gyro_on(&self, handheld: bool) -> bool {
        match self.mode {
            GyroMode::On => true,
            GyroMode::Off => false,
            GyroMode::Auto => handheld,
        }
    }
}

type Vec3 = [f32; 3];

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

/// `from` moved towards `to` by `alpha`.
fn blend(from: Vec3, to: Vec3, alpha: f32) -> Vec3 {
    [
        from[0] + (to[0] - from[0]) * alpha,
        from[1] + (to[1] - from[1]) * alpha,
        from[2] + (to[2] - from[2]) * alpha,
    ]
}

/// The share of the way an average with time constant `tau` moves in `dt` seconds.
fn smoothing(dt: f32, tau: f32) -> f32 {
    1.0 - euc_math::det::exp(-dt / tau)
}

/// One pad's gyro bias, learned while it is still or by hand.
#[derive(Clone, Debug, Default)]
pub struct GyroCalibration {
    bias: Vec3,
    /// Recent averages of the rate and the acceleration, which stillness compares against.
    rate_average: Option<Vec3>,
    accel_average: Vec3,
    /// When the current still stretch began, and the rates summed over it.
    still_since_ns: Option<u64>,
    /// The bias when the current still stretch began, which drift is measured from.
    stretch_bias: Vec3,
    /// The lowest and highest averaged rate over the stretch after its first second, per axis:
    /// a ramp spreads them.
    stretch_low: Vec3,
    stretch_high: Vec3,
    still_sum: [f64; 3],
    still_count: u32,
    manual: bool,
    calibrated: bool,
}

impl GyroCalibration {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bias removed from every rate.
    pub fn bias(&self) -> Vec3 {
        self.bias
    }

    /// Whether a bias has been learned (automatically or by hand).
    pub fn calibrated(&self) -> bool {
        self.calibrated
    }

    /// Whether the pad has been still for [`CALIBRATION_STILL_SECS`] up to now.
    pub fn still(&self, t_ns: u64) -> bool {
        self.still_for(t_ns) >= CALIBRATION_STILL_SECS
    }

    /// Seconds the pad has been still up to `t_ns`.
    fn still_for(&self, t_ns: u64) -> f32 {
        self.still_since_ns
            .map_or(0.0, |since| t_ns.saturating_sub(since) as f32 * 1e-9)
    }

    /// Starts calibrating by hand: every sample until [`Self::finish_manual`] counts, still or
    /// not, and auto-calibration waits.
    pub fn begin_manual(&mut self) {
        self.manual = true;
        self.still_sum = [0.0; 3];
        self.still_count = 0;
    }

    /// Ends a hand calibration and takes the mean rate since [`Self::begin_manual`] as the
    /// bias. Without samples the bias stays as it was.
    pub fn finish_manual(&mut self) {
        if self.manual && self.still_count > 0 {
            self.bias = self.mean();
            self.calibrated = true;
        }
        self.manual = false;
        self.reset_still();
    }

    fn mean(&self) -> Vec3 {
        let n = f64::from(self.still_count);
        self.still_sum.map(|sum| (sum / n) as f32)
    }

    fn reset_still(&mut self) {
        self.still_since_ns = None;
        self.still_sum = [0.0; 3];
        self.still_count = 0;
    }

    /// Takes one raw sample `dt` seconds after the last at `t_ns` and returns the rate with the
    /// bias removed. `auto` lets a still second set the bias.
    pub fn sample(&mut self, gyro: Vec3, accel: Vec3, dt: f32, t_ns: u64, auto: bool) -> Vec3 {
        let Some(rate_average) = self.rate_average else {
            self.rate_average = Some(gyro);
            self.accel_average = accel;
            self.track(gyro, t_ns, auto);
            return sub(gyro, self.bias);
        };
        let alpha = smoothing(dt, STILL_AVERAGE_SECS);
        let rate_average = blend(rate_average, gyro, alpha);
        self.accel_average = blend(self.accel_average, accel, alpha);
        self.rate_average = Some(rate_average);
        let still = length(sub(gyro, rate_average)) < STILL_RATE_NOISE
            && length(sub(accel, self.accel_average)) < STILL_ACCEL_NOISE
            && length(gyro) < MAX_BIAS;
        if self.manual || still {
            // The spread counts from the stretch's first second on, once the average has
            // settled from whatever came before.
            if self.still(t_ns) {
                for ((low, high), v) in self
                    .stretch_low
                    .iter_mut()
                    .zip(self.stretch_high.iter_mut())
                    .zip(rate_average)
                {
                    *low = low.min(v);
                    *high = high.max(v);
                }
            } else {
                self.stretch_low = rate_average;
                self.stretch_high = rate_average;
            }
            self.track(gyro, t_ns, auto);
        } else {
            self.reset_still();
        }
        sub(gyro, self.bias)
    }

    fn track(&mut self, gyro: Vec3, t_ns: u64, auto: bool) {
        if self.still_since_ns.is_none() {
            self.still_since_ns = Some(t_ns);
            self.stretch_bias = self.bias;
        }
        for (sum, v) in self.still_sum.iter_mut().zip(gyro) {
            *sum += f64::from(v);
        }
        self.still_count += 1;
        if auto && !self.manual && self.still(t_ns) {
            let mean = self.mean();
            let steady = length(sub(self.stretch_high, self.stretch_low)) < MAX_DRIFT;
            let accept = if !self.calibrated {
                length(mean) < MAX_BIAS
            } else if steady && self.still_for(t_ns) >= CALIBRATION_RESET_SECS {
                // Long and level: whatever the bias was, this is the pad at rest.
                length(mean) < MAX_BIAS
            } else {
                length(sub(mean, self.stretch_bias)) < MAX_DRIFT
            };
            if accept {
                self.bias = mean;
                self.calibrated = true;
            }
        }
    }
}

/// The view's yaw and pitch rates, in radians per second (yaw by the pad's own sign:
/// positive turns left), from the calibrated `gyro` with gravity pointing along `down`.
pub fn space_rates(space: GyroSpace, gyro: Vec3, down: Vec3) -> (f32, f32) {
    let local = (gyro[1], gyro[0]);
    let g = length(down);
    if space == GyroSpace::Local || g.is_nan() || g <= 1e-3 {
        return local;
    }
    let down = down.map(|v| v / g);
    match space {
        GyroSpace::Local => local,
        GyroSpace::Player => {
            // Yaw and roll only: the pad's pitch stays pitch.
            let world_yaw = -(down[1] * gyro[1] + down[2] * gyro[2]);
            let reach = (gyro[1] * gyro[1] + gyro[2] * gyro[2]).sqrt();
            let yaw = world_yaw.signum() * (world_yaw.abs() * YAW_RELAX).min(reach);
            (yaw, gyro[0])
        }
        GyroSpace::World => {
            let world_yaw = -dot(down, gyro);
            // The pad's right axis with its vertical part removed; on its side that axis is
            // vertical, so pitch fades out (GyroWiki's side reduction) rather than taking yaw.
            let right = sub([1.0, 0.0, 0.0], down.map(|v| v * down[0]));
            let len = length(right);
            let side = ((down[1].abs().max(down[2].abs()) - 0.125) / 0.125).clamp(0.0, 1.0);
            let pitch = if len > 1e-3 {
                dot(gyro, right) / len * side
            } else {
                0.0
            };
            (world_yaw, pitch)
        }
    }
}

/// One pad's motion state.
#[derive(Clone, Debug, Default)]
struct PadGyro {
    calibration: GyroCalibration,
    last_ns: Option<u64>,
    /// Gravity's direction (the acceleration's opposite), averaged.
    down: Option<Vec3>,
}

/// The right stick turning the view to face where it points (see the module docs).
#[derive(Clone, Debug, Default)]
pub struct FlickStick {
    stick: [f32; 2],
    held: bool,
    /// The stick's angle when last seen at its edge, clockwise from up.
    angle: f32,
    /// The time of axis events taken but not yet judged.
    pending_ns: Option<u64>,
    /// The flick under way: its whole turn, the share given so far, and when it began.
    flick: f32,
    flick_given: f32,
    flick_start_ns: u64,
    flick_ns: u64,
}

/// `angle` wrapped into `[-pi, pi)`.
fn wrap(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

impl FlickStick {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the stick is at its edge.
    pub fn held(&self) -> bool {
        self.held
    }

    /// Takes one right-stick axis event (up and right positive) at `t_ns` with flicks lasting
    /// `flick_ns`, and returns the yaw, right positive, it turns at once. The stick is judged
    /// when an event at a later time arrives, or at [`Self::flush`], so the X and Y of one
    /// report count together.
    pub fn axis(&mut self, axis: PadAxis, value: f32, t_ns: u64, flick_ns: u64) -> f32 {
        let value = if value.is_finite() { value } else { 0.0 };
        if !matches!(axis, PadAxis::RightX | PadAxis::RightY) {
            return 0.0;
        }
        let turn = match self.pending_ns {
            Some(pending) if pending != t_ns => self.flush(flick_ns),
            _ => 0.0,
        };
        match axis {
            PadAxis::RightX => self.stick[0] = value,
            _ => self.stick[1] = value,
        }
        self.pending_ns = Some(t_ns);
        turn
    }

    /// Judges the axis events taken so far, and returns the yaw it turns at once.
    pub fn flush(&mut self, flick_ns: u64) -> f32 {
        let Some(t_ns) = self.pending_ns.take() else {
            return 0.0;
        };
        let [x, y] = self.stick;
        let magnitude = (x * x + y * y).sqrt();
        let angle = euc_math::det::atan2(x, y);
        if !self.held {
            if magnitude < FLICK_THRESHOLD {
                return 0.0;
            }
            self.held = true;
            self.angle = angle;
            // A flick still under way finishes at once.
            let rest = self.flick - self.flick_given;
            self.flick = angle;
            self.flick_given = 0.0;
            self.flick_start_ns = t_ns;
            self.flick_ns = flick_ns;
            return rest + self.advance(t_ns);
        }
        if magnitude < FLICK_RELEASE {
            self.held = false;
            return 0.0;
        }
        let turn = wrap(angle - self.angle);
        self.angle = angle;
        turn
    }

    /// The share of the flick under way that falls due by `now_ns`, as yaw.
    pub fn advance(&mut self, now_ns: u64) -> f32 {
        let progress = if self.flick_ns == 0 {
            1.0
        } else {
            (now_ns.saturating_sub(self.flick_start_ns) as f32 / self.flick_ns as f32).min(1.0)
        };
        let eased = 1.0 - (1.0 - progress) * (1.0 - progress);
        let due = if progress >= 1.0 {
            self.flick
        } else {
            self.flick * eased
        };
        let turn = due - self.flick_given;
        self.flick_given = due;
        turn
    }
}

/// The look player's gyro and flick stick: motion samples and right-stick events in, view turn
/// out.
#[derive(Clone, Debug, Default)]
pub struct GyroLook {
    pub settings: GyroSettings,
    /// Treats every pad as a handheld for `input.gyro.mode` automatic. The game may set it;
    /// platform's per-pad `DeviceInfo::handheld` (from [`Self::device_event`]) applies without it.
    pub handheld: bool,
    pads: BTreeMap<DeviceId, PadGyro>,
    /// Pads that are a handheld's built-in controls, from device events.
    handhelds: BTreeSet<DeviceId>,
    flick: FlickStick,
}

impl GyroLook {
    pub fn new(settings: GyroSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// A pad's calibration, once it has sent motion.
    pub fn calibration(&self, device: DeviceId) -> Option<&GyroCalibration> {
        self.pads.get(&device).map(|pad| &pad.calibration)
    }

    /// A pad's calibration for a hand calibration, made if it has not sent motion yet.
    pub fn calibration_mut(&mut self, device: DeviceId) -> &mut GyroCalibration {
        &mut self.pads.entry(device).or_default().calibration
    }

    /// Forgets a pad that went away.
    pub fn remove(&mut self, device: DeviceId) {
        self.pads.remove(&device);
        self.handhelds.remove(&device);
    }

    /// Keeps each pad's handheld flag from hot-plug events, and forgets a pad that went away.
    pub fn device_event(&mut self, event: &DeviceEvent) {
        match event {
            DeviceEvent::Added(info) if info.handheld => {
                self.handhelds.insert(info.id);
            }
            DeviceEvent::Added(info) => {
                self.handhelds.remove(&info.id);
            }
            DeviceEvent::Removed(id) => self.remove(*id),
        }
    }

    /// Whether `device` is a handheld's built-in controls, by its device events.
    pub fn is_handheld(&self, device: DeviceId) -> bool {
        self.handhelds.contains(&device)
    }

    /// Takes the player's events from one sample at `now_ns` and returns the turn they give,
    /// in radians, yaw right and pitch up. `aiming` is whether the game aims now, for
    /// `input.gyro.aim_only`. Calibration keeps learning while the gyro is off.
    pub fn observe(&mut self, events: &[RawInputEvent], now_ns: u64, aiming: bool) -> (f32, f32) {
        let settings = self.settings;
        let aim_ok = aiming || !settings.aim_only;
        let scale = settings.sensitivity;
        let flick_ns = u64::from(settings.flick_time_ms) * 1_000_000;
        let (mut yaw, mut pitch) = (0.0, 0.0);
        for event in events {
            match event.kind {
                RawInputKind::PadMotion { gyro, accel } => {
                    if !gyro.iter().chain(&accel).all(|v| v.is_finite()) {
                        continue;
                    }
                    let handheld = self.handheld || self.handhelds.contains(&event.device);
                    let gyro_on = settings.gyro_on(handheld) && aim_ok;
                    let pad = self.pads.entry(event.device).or_default();
                    let gap = pad.last_ns.map_or(0, |last| {
                        event.t_ns.saturating_sub(last).min(MAX_SAMPLE_GAP_NS)
                    });
                    pad.last_ns = Some(event.t_ns);
                    let dt = gap as f32 * 1e-9;
                    let rate = pad.calibration.sample(
                        gyro,
                        accel,
                        dt,
                        event.t_ns,
                        settings.auto_calibrate,
                    );
                    let gravity = accel.map(|v| -v);
                    let down = match pad.down {
                        Some(down) => blend(down, gravity, smoothing(dt, GRAVITY_SECS)),
                        None => gravity,
                    };
                    pad.down = Some(down);
                    if gyro_on && dt > 0.0 {
                        let (yaw_rate, pitch_rate) = space_rates(settings.space, rate, down);
                        yaw -= yaw_rate * dt * scale;
                        pitch += pitch_rate * dt * scale;
                    }
                }
                RawInputKind::PadAxis { axis, value } if settings.flick_stick => {
                    yaw += self.flick.axis(axis, value, event.t_ns, flick_ns);
                }
                _ => {}
            }
        }
        if settings.flick_stick {
            yaw += self.flick.flush(flick_ns);
            yaw += self.flick.advance(now_ns);
        }
        (yaw, pitch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_1_SQRT_2;

    const PAD: DeviceId = DeviceId(2);
    /// 1 kHz.
    const STEP_NS: u64 = 1_000_000;
    const FLAT: Vec3 = [0.0, 9.81, 0.0];

    fn motion(t_ns: u64, gyro: Vec3, accel: Vec3) -> RawInputEvent {
        RawInputEvent {
            device: PAD,
            t_ns,
            kind: RawInputKind::PadMotion { gyro, accel },
        }
    }

    fn stick(t_ns: u64, axis: PadAxis, value: f32) -> RawInputEvent {
        RawInputEvent {
            device: PAD,
            t_ns,
            kind: RawInputKind::PadAxis { axis, value },
        }
    }

    fn on() -> GyroSettings {
        GyroSettings {
            mode: GyroMode::On,
            ..GyroSettings::default()
        }
    }

    /// A small deterministic wobble, well inside the stillness noise.
    fn noise(i: u64) -> f32 {
        ((i * 7919 % 101) as f32 / 100.0 - 0.5) * 0.004
    }

    /// Feeds `secs` of 1 kHz samples from `start_ns` with `gyro(i)`, one sample per call.
    fn run(
        look: &mut GyroLook,
        start_ns: u64,
        secs: f32,
        gyro: impl Fn(u64) -> Vec3,
    ) -> (f32, f32) {
        let n = (secs * 1000.0).round() as u64;
        let (mut yaw, mut pitch) = (0.0, 0.0);
        for i in 0..n {
            let t = start_ns + i * STEP_NS;
            let (y, p) = look.observe(&[motion(t, gyro(i), FLAT)], t, false);
            yaw += y;
            pitch += p;
        }
        (yaw, pitch)
    }

    const BIAS: Vec3 = [0.02, -0.015, 0.01];

    #[test]
    fn calibration_learns_the_bias_after_a_still_second() {
        let mut look = GyroLook::new(on());
        let biased = |i| BIAS.map(|b| b + noise(i));
        run(&mut look, 0, 0.9, biased);
        let cal = look.calibration(PAD).unwrap();
        assert!(!cal.calibrated(), "not still for a second yet");
        run(&mut look, 900 * STEP_NS, 0.3, biased);
        let cal = look.calibration(PAD).unwrap();
        assert!(cal.calibrated());
        for (b, want) in cal.bias().into_iter().zip(BIAS) {
            assert!((b - want).abs() < 5e-4, "{:?}", cal.bias());
        }
        // Calibrated and still: the view barely drifts.
        let (yaw, pitch) = run(&mut look, 1200 * STEP_NS, 1.0, biased);
        assert!(yaw.abs() < 1e-3 && pitch.abs() < 1e-3, "{yaw} {pitch}");
    }

    #[test]
    fn movement_restarts_the_still_second() {
        let mut look = GyroLook::new(on());
        let biased = |i| BIAS.map(|b| b + noise(i));
        run(&mut look, 0, 0.6, biased);
        // A turn of the pad.
        run(&mut look, 600 * STEP_NS, 0.1, |_| [0.0, 1.0, 0.0]);
        run(&mut look, 700 * STEP_NS, 0.8, biased);
        assert!(!look.calibration(PAD).unwrap().calibrated());
        run(&mut look, 1500 * STEP_NS, 0.4, biased);
        assert!(look.calibration(PAD).unwrap().calibrated());
    }

    #[test]
    fn auto_calibration_off_never_learns_but_hand_calibration_does() {
        let mut look = GyroLook::new(GyroSettings {
            auto_calibrate: false,
            ..on()
        });
        run(&mut look, 0, 2.0, |_| BIAS);
        assert!(!look.calibration(PAD).unwrap().calibrated());
        look.calibration_mut(PAD).begin_manual();
        run(&mut look, 2000 * STEP_NS, 0.2, |_| BIAS);
        look.calibration_mut(PAD).finish_manual();
        let cal = look.calibration(PAD).unwrap();
        assert!(cal.calibrated());
        assert!(sub(cal.bias(), BIAS).iter().all(|d| d.abs() < 1e-6));
    }

    #[test]
    fn turning_right_and_tipping_up_follow_the_sensitivity() {
        for sensitivity in [1.0, 2.5] {
            let mut look = GyroLook::new(GyroSettings {
                sensitivity,
                ..on()
            });
            // Half a second at 1 rad/s clockwise seen from above (negative about up), then
            // tipping the far edge up.
            let (yaw, _) = run(&mut look, 0, 0.5, |_| [0.0, -1.0, 0.0]);
            let (_, pitch) = run(&mut look, 500 * STEP_NS, 0.5, |_| [0.4, 0.0, 0.0]);
            // The first sample has no interval, so 499 steps turn.
            let secs = 0.499;
            assert!((yaw - secs * sensitivity).abs() < 1e-3, "{yaw}");
            assert!((pitch - 0.2 * sensitivity).abs() < 1e-3, "{pitch}");
        }
    }

    #[test]
    fn player_space_yaws_about_gravity_when_the_pad_is_tilted() {
        // The pad tipped back 60 degrees: its up axis leans towards the player, so gravity
        // has a part along its z.
        let tilt = 60f32.to_radians();
        let accel = [0.0, 9.81 * tilt.cos(), 9.81 * tilt.sin()];
        let down = accel.map(|v| -v);
        // Turning about true vertical at 1 rad/s shows on the pad's y and z.
        let turn = [0.0, tilt.cos(), tilt.sin()];
        let (local, _) = space_rates(GyroSpace::Local, turn, down);
        let (player, _) = space_rates(GyroSpace::Player, turn, down);
        let (world, _) = space_rates(GyroSpace::World, turn, down);
        assert!(
            (local - 0.5).abs() < 1e-5,
            "local loses half the turn: {local}"
        );
        assert!((player - 1.0).abs() < 1e-5, "{player}");
        assert!((world - 1.0).abs() < 1e-5, "{world}");
        // Rolling the tilted pad (about its z) gives player space a bounded share of yaw.
        let (roll, _) = space_rates(GyroSpace::Player, [0.0, 0.0, 1.0], down);
        let (world_roll, _) = space_rates(GyroSpace::World, [0.0, 0.0, 1.0], down);
        assert!((world_roll - tilt.sin()).abs() < 1e-5);
        assert!(roll > world_roll && roll <= 1.0, "{roll}");
        // Flat, every space agrees with local.
        let flat = FLAT.map(|v| -v);
        for space in [GyroSpace::Local, GyroSpace::Player, GyroSpace::World] {
            let (yaw, pitch) = space_rates(space, [0.3, 0.7, 0.0], flat);
            assert!(
                (yaw - 0.7).abs() < 1e-5 && (pitch - 0.3).abs() < 1e-5,
                "{space:?}"
            );
        }
    }

    #[test]
    fn automatic_gyro_follows_the_pad_that_moves() {
        use euc_platform::{DeviceInfo, DeviceKind};
        let deck = DeviceId(3);
        let desk = DeviceId(4);
        let info = |id, handheld| {
            DeviceEvent::Added(DeviceInfo {
                id,
                name: "Pad".into(),
                kind: DeviceKind::Gamepad,
                virtual_device: false,
                rumble: true,
                motion: true,
                handheld,
                make: euc_platform::PadMake::Generic,
            })
        };
        let mut look = GyroLook::new(GyroSettings::default());
        assert_eq!(look.settings.mode, GyroMode::Auto);
        look.device_event(&info(deck, true));
        look.device_event(&info(desk, false));
        assert!(look.is_handheld(deck) && !look.is_handheld(desk));
        let turn = |device, t| RawInputEvent {
            device,
            t_ns: t,
            kind: RawInputKind::PadMotion {
                gyro: [0.0, -1.0, 0.0],
                accel: FLAT,
            },
        };
        look.observe(&[turn(deck, 0), turn(desk, 0)], 0, false);
        // The Deck's motion turns the view; the desk pad's does not.
        let (yaw, _) = look.observe(&[turn(deck, STEP_NS)], STEP_NS, false);
        assert!((yaw - 1e-3).abs() < 1e-6, "{yaw}");
        assert_eq!(
            look.observe(&[turn(desk, STEP_NS)], STEP_NS, false),
            (0.0, 0.0)
        );
        // The Deck's removal clears its flag.
        look.device_event(&DeviceEvent::Removed(deck));
        assert!(!look.is_handheld(deck));
        look.device_event(&info(deck, false));
        look.observe(&[turn(deck, 2 * STEP_NS)], 2 * STEP_NS, false);
        assert_eq!(
            look.observe(&[turn(deck, 3 * STEP_NS)], 3 * STEP_NS, false),
            (0.0, 0.0)
        );
        // The game's override still turns every pad on.
        look.handheld = true;
        let (yaw, _) = look.observe(&[turn(desk, 2 * STEP_NS)], 2 * STEP_NS, false);
        assert!(yaw.abs() > 0.0);
    }

    #[test]
    fn aim_only_turns_only_while_aiming() {
        let mut look = GyroLook::new(GyroSettings {
            aim_only: true,
            ..on()
        });
        let turn = |t| motion(t, [0.0, -1.0, 0.0], FLAT);
        look.observe(&[turn(0)], 0, false);
        assert_eq!(look.observe(&[turn(STEP_NS)], STEP_NS, false), (0.0, 0.0));
        let (yaw, _) = look.observe(&[turn(2 * STEP_NS)], 2 * STEP_NS, true);
        assert!((yaw - 1e-3).abs() < 1e-6, "{yaw}");
    }

    #[test]
    fn gyro_and_flick_stick_are_off_by_default() {
        let settings = GyroSettings::from_settings(|_| None);
        assert_eq!(settings, GyroSettings::default());
        assert!(
            !settings.gyro_on(false),
            "automatic is off without a handheld"
        );
        assert!(settings.gyro_on(true));
        let mut look = GyroLook::new(settings);
        let (yaw, pitch) = run(&mut look, 0, 0.5, |_| [1.0, 1.0, 0.0]);
        assert_eq!((yaw, pitch), (0.0, 0.0));
        let defaults = GyroSettings::default();
        assert_eq!(defaults.mode, GyroMode::Auto);
        assert!(!defaults.flick_stick);
        // A full push, then long past any flick time: nothing turns.
        let (yaw, _) = look.observe(&[stick(STEP_NS, PadAxis::RightX, 1.0)], STEP_NS, false);
        assert_eq!(yaw, 0.0);
        assert_eq!(look.observe(&[], 200 * STEP_NS, false), (0.0, 0.0));
    }

    #[test]
    fn a_misconfigured_mode_stays_off() {
        for value in [
            SettingValue::Text("AUTO".into()),
            SettingValue::Text("On".into()),
            SettingValue::Text("true".into()),
            SettingValue::Text(String::new()),
            SettingValue::Bool(true),
            SettingValue::Int(1),
        ] {
            let s = GyroSettings::from_settings(|k| (k == GYRO_MODE_KEY).then(|| value.clone()));
            assert_eq!(s.mode, GyroMode::Auto, "{value:?}");
            assert!(!s.gyro_on(false), "{value:?}");
        }
    }

    #[test]
    fn a_slow_steady_pan_is_not_learned_as_bias() {
        let mut look = GyroLook::new(on());
        let biased = |i| BIAS.map(|b| b + noise(i));
        run(&mut look, 0, 1.2, biased);
        assert!(look.calibration(PAD).unwrap().calibrated());
        // Pans of a flat pad about vertical: the accelerometer does not change, and the rate
        // is steady, so only the bias limits tell them from drift.
        let mut start = 1200 * STEP_NS;
        for pan in [0.3, 0.1] {
            let (yaw, _) = run(&mut look, start, 2.0, |i| {
                [BIAS[0], BIAS[1] - pan, BIAS[2]].map(|b| b + noise(i))
            });
            let bias = look.calibration(PAD).unwrap().bias();
            assert!(length(sub(bias, BIAS)) < MAX_DRIFT, "{pan}: {bias:?}");
            assert!(
                (yaw - 2.0 * pan).abs() < 0.01,
                "the whole pan turns: {pan} {yaw}"
            );
            start += 2000 * STEP_NS;
        }
        // Small drift is still tracked.
        let drifted = [BIAS[0] + 0.01, BIAS[1], BIAS[2]];
        run(&mut look, start, 1.2, |i| drifted.map(|b| b + noise(i)));
        let bias = look.calibration(PAD).unwrap().bias();
        assert!(length(sub(bias, drifted)) < 1e-3, "{bias:?}");

        // A first calibration never takes a rate past the cap.
        let mut fresh = GyroLook::new(on());
        run(&mut fresh, 0, 2.0, |_| [0.0, 0.25, 0.0]);
        assert!(!fresh.calibration(PAD).unwrap().calibrated());
    }

    #[test]
    fn a_pan_ramping_up_from_rest_does_not_creep_the_bias() {
        let mut look = GyroLook::new(on());
        let biased = |i| BIAS.map(|b| b + noise(i));
        run(&mut look, 0, 2.0, biased);
        // A one second ramp to 0.15 rad/s, smooth enough to stay "still", then a 4 s hold.
        let ramp = |i: u64| (i as f32 / 1000.0).min(1.0) * 0.15;
        run(&mut look, 2000 * STEP_NS, 5.0, |i| {
            [BIAS[0], BIAS[1] + ramp(i), BIAS[2]].map(|b| b + noise(i))
        });
        let bias = look.calibration(PAD).unwrap().bias();
        assert!(length(sub(bias, BIAS)) < MAX_DRIFT, "{bias:?}");
    }

    #[test]
    fn a_wrong_calibration_is_corrected_by_a_long_stillness() {
        let mut look = GyroLook::new(on());
        // A steady 0.15 rad/s turn read as still: a wrong first bias.
        run(&mut look, 0, 1.5, |i| [0.0, 0.15 + noise(i), 0.0]);
        let wrong = look.calibration(PAD).unwrap().bias();
        assert!((wrong[1] - 0.15).abs() < 1e-3, "{wrong:?}");
        // Truly still for 6 s.
        run(&mut look, 1500 * STEP_NS, 6.0, |i| {
            BIAS.map(|b| b + noise(i))
        });
        let bias = look.calibration(PAD).unwrap().bias();
        assert!(length(sub(bias, BIAS)) < 1e-3, "{bias:?}");
    }

    #[test]
    fn a_shaking_pad_is_not_still() {
        let mut look = GyroLook::new(on());
        let n = 2000;
        for i in 0..n {
            let t = i * STEP_NS;
            // Steady rate, but the hand is moving the pad about.
            let shake = if i % 20 < 10 { 1.0 } else { -1.0 };
            let accel = [shake, 9.81, 0.0];
            look.observe(&[motion(t, BIAS, accel)], t, false);
        }
        assert!(!look.calibration(PAD).unwrap().calibrated());
    }

    #[test]
    fn a_stalled_pad_turns_at_most_the_gap_limit() {
        let mut look = GyroLook::new(on());
        let turn = [0.0, -1.0, 0.0];
        look.observe(&[motion(0, turn, FLAT)], 0, false);
        let (yaw, _) = look.observe(&[motion(1_000_000_000, turn, FLAT)], 1_000_000_000, false);
        assert!((yaw - 0.05).abs() < 1e-6, "{yaw}");
    }

    #[test]
    fn world_space_yaws_about_true_vertical_however_the_pad_is_rolled() {
        for roll_deg in [30f32, 90.0] {
            let roll = roll_deg.to_radians();
            // The pad rolled about its z: true up in pad axes.
            let up = [-roll.sin(), roll.cos(), 0.0];
            let down = up.map(|v| -v);
            let (yaw, _) = space_rates(GyroSpace::World, up, down);
            assert!((yaw - 1.0).abs() < 1e-5, "{roll_deg}: {yaw}");
        }
        // On its side the right axis is vertical: no pitch, and none just short of it.
        for down in [[1.0, 0.0, 0.0], [0.999, 0.0447, 0.0]] {
            let (_, pitch) = space_rates(GyroSpace::World, [0.2, 0.0, 0.5], down);
            assert!(pitch.abs() < 1e-6, "{down:?}: {pitch}");
        }
        // Tipped back 30 degrees and rolled 20: tipping about the horizontal right axis is
        // pure pitch.
        let (tip, roll) = (30f32.to_radians(), 20f32.to_radians());
        let up = [-tip.cos() * roll.sin(), tip.cos() * roll.cos(), tip.sin()];
        let right = sub([1.0, 0.0, 0.0], up.map(|v| v * up[0]));
        let right = right.map(|v| v / length(right));
        let (yaw, pitch) = space_rates(GyroSpace::World, right, up.map(|v| -v));
        assert!(
            yaw.abs() < 1e-5 && (pitch - 1.0).abs() < 1e-5,
            "{yaw} {pitch}"
        );
    }

    #[test]
    fn the_stick_stays_held_between_the_release_and_flick_radii() {
        let mut look = flick_look(0);
        look.observe(&[stick(0, PadAxis::RightY, 1.0)], 0, false);
        look.observe(&[stick(STEP_NS, PadAxis::RightY, 0.85)], STEP_NS, false);
        assert!(look.flick.held());
        // Back out to the edge pointing right: a quarter turn of rotation, not a new flick.
        let t = 2 * STEP_NS;
        let (yaw, _) = look.observe(
            &[
                stick(t, PadAxis::RightX, 1.0),
                stick(t, PadAxis::RightY, 0.0),
            ],
            t,
            false,
        );
        assert!((yaw - PI / 2.0).abs() < 1e-5, "{yaw}");
    }

    #[test]
    fn a_diagonal_push_flicks_straight_to_its_angle() {
        let mut look = flick_look(100);
        let a = 70f32.to_radians();
        // Judged on X alone, the push would flick a quarter turn and then turn back 20 degrees
        // at once.
        let (yaw, _) = look.observe(
            &[
                stick(0, PadAxis::RightX, a.sin()),
                stick(0, PadAxis::RightY, a.cos()),
            ],
            0,
            false,
        );
        assert_eq!(yaw, 0.0, "the flick starts at the push");
        let (mut total, mut least) = (0.0f32, f32::MAX);
        for i in 1..=12 {
            let (yaw, _) = look.observe(&[], i * 10 * STEP_NS, false);
            total += yaw;
            least = least.min(yaw);
        }
        assert!((total - a).abs() < 1e-5, "{total}");
        assert!(least >= 0.0, "never turns back: {least}");
    }

    #[test]
    fn settings_read_and_clamp() {
        let s = GyroSettings::from_settings(|k| match k {
            GYRO_MODE_KEY => Some(SettingValue::Text("on".into())),
            GYRO_SENSITIVITY_KEY => Some(SettingValue::Float(50.0)),
            GYRO_SPACE_KEY => Some(SettingValue::Text("world".into())),
            GYRO_FLICK_STICK_KEY => Some(SettingValue::Bool(true)),
            GYRO_FLICK_TIME_KEY => Some(SettingValue::Int(900)),
            GYRO_AUTO_CALIBRATE_KEY => Some(SettingValue::Bool(false)),
            _ => None,
        });
        assert_eq!(s.mode, GyroMode::On);
        assert_eq!(s.sensitivity, 10.0);
        assert_eq!(s.space, GyroSpace::World);
        assert!(s.flick_stick && !s.auto_calibrate);
        assert_eq!(s.flick_time_ms, 500);
    }

    fn flick_look(flick_time_ms: u32) -> GyroLook {
        GyroLook::new(GyroSettings {
            flick_stick: true,
            flick_time_ms,
            ..GyroSettings::default()
        })
    }

    #[test]
    fn flick_stick_turns_to_the_stick_angle_over_the_flick_time() {
        let mut look = flick_look(100);
        let ms = 1_000_000;
        // Push right: a quarter turn right, eased over 100 ms.
        let (first, _) = look.observe(&[stick(0, PadAxis::RightX, 1.0)], 0, false);
        assert_eq!(first, 0.0, "the flick starts at the push");
        let mut total = 0.0;
        let mut steps = Vec::new();
        for i in 1..=12 {
            let (yaw, _) = look.observe(&[], i * 10 * ms, false);
            steps.push(yaw);
            total += yaw;
        }
        assert!((total - PI / 2.0).abs() < 1e-5, "{total}");
        assert!(steps[0] > steps[5], "eases out: {steps:?}");
        assert_eq!(steps[10], 0.0, "done by 100 ms");

        // Instant at 0 ms, and down-left is three eighths of a turn left.
        let mut look = flick_look(0);
        look.observe(&[stick(0, PadAxis::RightX, -FRAC_1_SQRT_2)], 0, false);
        let (yaw, _) = look.observe(&[stick(0, PadAxis::RightY, -FRAC_1_SQRT_2)], 0, false);
        assert!((yaw + 0.75 * PI).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn rotating_the_held_stick_turns_by_the_same_angle() {
        let mut look = flick_look(0);
        let (up, _) = look.observe(&[stick(0, PadAxis::RightY, 1.0)], 0, false);
        assert_eq!(up, 0.0, "pushing up faces where the view already looks");
        // Sweep from up through right to down, past the wrap at the bottom.
        let mut total = 0.0;
        for step in 1..=20 {
            let a = step as f32 / 20.0 * 1.2 * PI;
            let t = step * STEP_NS;
            let events = [
                stick(t, PadAxis::RightX, a.sin()),
                stick(t, PadAxis::RightY, a.cos()),
            ];
            total += look.observe(&events, t, false).0;
        }
        assert!((total - 1.2 * PI).abs() < 1e-3, "{total}");
        // Let go: the stick inside the release radius turns nothing, and the next push flicks.
        look.observe(
            &[stick(30 * STEP_NS, PadAxis::RightX, 0.0)],
            30 * STEP_NS,
            false,
        );
        let (rest, _) = look.observe(
            &[stick(31 * STEP_NS, PadAxis::RightY, 0.1)],
            31 * STEP_NS,
            false,
        );
        assert_eq!(rest, 0.0);
        assert!(!look.flick.held());
    }
}
