//! What a vehicle's next step reads beside its body, small enough to send every tick (vehicles
//! spec, Networking; module invariant 2).
//!
//! [`Wheels`] holds what a step carries over and what it found. [`VehicleNetState`] is the first
//! alone, rounded: the engine, the gearbox, the yaw rate the stability assist expects, and of each
//! wheel its spin, how its tyre is bent and what it stands on. A step from the unpacked state goes
//! on as one from the state that was packed would, within the rounding.
//!
//! Ranges come from the description, so that a cart's small numbers are kept as exactly as a
//! truck's large ones: both sides need the same one, and the same tick.
//!
//! **The last pose.** A step measures how far each tyre's patch really went since the step before
//! (`wheels.rs`, Standstill), from where the chassis stood then. That pose is not sent. What is
//! sent is by how much the motion since then differs from the chassis' velocity now, which is
//! small, so [`VehicleNetState::pack`] and [`VehicleNetState::unpack`] take the chassis: as it was
//! when the state was packed.

use euc_math::{det, BitError, BitReader, BitWriter, Quat, Vec3};
use euc_physics::{SurfaceType, WorldTransform};

use crate::desc::AxleDesc;
use crate::model::vec3;
use crate::tyre_models::FULL_SLIDE;
use crate::wheels::{LARGEST_DRIFT_MPS, LEAST_RELAXATION_M};
use crate::{
    ChassisKinematics, Drivetrain, GearRequest, VehicleError, VehicleModel, WheelState, Wheels,
    MAX_WHEELS,
};

const ENGINE_BITS: u32 = 14;
const GEAR_BITS: u32 = 6;
const SHIFT_BITS: u32 = 10;
const TORQUE_BITS: u32 = 10;
const YAW_BITS: u32 = 13;
const DRIFT_BITS: u32 = 7;
const RIM_BITS: u32 = 16;
const BEND_BITS: u32 = 11;
/// Of a vehicle that stands still, whose bent tyres are all that holds it. Its state is no larger:
/// it has no drift.
const STILL_BEND_BITS: u32 = 16;
const COUNT_BITS: u32 = 5;
const GROUND_BITS: u32 = 16;

/// An engine that its wheels or a shift drive past the redline is still a number.
const ENGINE_ROOM: f32 = 2.0;
/// The fastest a wheel's rim turns.
const FASTEST_RIM_MPS: f32 = 256.0;
/// The fastest the stability assist expects a vehicle to turn.
const FASTEST_YAW_RAD_S: f32 = 8.0;
/// Past [`LARGEST_DRIFT_MPS`] a step no longer believes the motion since the last pose. The range
/// goes a little further, so that such a motion arrives as one.
const DRIFT_RANGE: f32 = 1.26 * LARGEST_DRIFT_MPS;
/// A chassis that went and turned slower than this since the last pose, in m/s and rad/s, stands.
const STILL: f32 = 1e-3;
/// Slower than this, in m/s, a two-wheeler crawls, in 2 bits more than a drift and its bends take: one step of the drift, or of a bend, is as much as
/// its motion in a tick, and tyres that do not hear of that do not hold it. Its rider never quite
/// rests, so it stands only below the least step of this.
const CRAWL: f32 = 0.02;
/// How much more than at its nominal load, on dry road, a tyre may hold and be bent. A bend past
/// the range, as on ground that grips harder still, is held to it.
const GRIP_ROOM: f32 = 1.5;
/// How many times its nominal load a wheel carries at most, for the same range: as the vehicle
/// lands from a drop, and while it stands still, which wants the finer steps instead.
const LANDING_LOADS: f32 = 6.0;
const STANDING_LOADS: f32 = 2.0;
const STANDARD_GRAVITY: f32 = 9.81;

/// How near two engines are, as a share of the redline, and two rims, for
/// [`VehicleNetState::is_near`].
const NEAR_ENGINE: f32 = 0.02;
const NEAR_RIM_MPS: f32 = 0.5;

/// How [`NetShift::asked`] numbers a request; 0 is none, and the gears follow from reverse.
const ASKED_UP: u8 = 1;
const ASKED_DOWN: u8 = 2;
const ASKED_GEAR: u8 = 3;

/// A shift that is under way, or that ended this tick with another gear asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NetShift {
    /// How much of it is left, as a share of the description's shift time; 0 only for one that
    /// has ended and has a gear in `asked`, which the box takes in the next tick.
    left: u16,
    /// [`Drivetrain::letting_go_nm`], or once it has ended [`Drivetrain::clutch_nm`].
    letting_go: i16,
    /// The gear asked for next: 0 none, 1 up, 2 down, and from 3 a gear by number, reverse first.
    asked: u8,
}

/// The motion since the last pose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NetMotion {
    /// It stands still, as a parked vehicle does whose velocity holds the tick's share of gravity.
    #[default]
    Still,
    /// How the centre of mass of a two-wheeler went, when that was slower than [`CRAWL`].
    Crawl([i16; 3]),
    /// By how much it differs from the chassis' velocity.
    Drift(NetDrift),
}

/// Of the centre of mass, and of the turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NetDrift {
    linear: [i16; 3],
    angular: [i16; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NetWheel {
    /// The speed of its rim.
    rim: i16,
    /// What it stands on; `None` in the air, where its tyre is not bent.
    ground: Option<u16>,
    bend: [i16; 2],
}

/// The state of a vehicle's wheels and drivetrain, rounded for the network. With the chassis'
/// pose and velocity it is all that a client needs to simulate the vehicle on
/// ([`crate::step_vehicle`]). The chassis is not in it: whoever sends a body's motion sends that.
///
/// [`Self::to_bytes`] and [`Self::from_bytes`] are its form on the wire: at most
/// [`Self::MAX_BYTES`]. A car takes 32 on surface 0, 34 on another and 40 with each wheel on
/// ground of its own, and 2 more in a shift. A two-wheeler takes 22, and 24 in a shift.
///
/// It describes a vehicle that steps on every tick, as every predicted one does. A Reduced vehicle
/// between the two halves of its step has an impulse yet to come that is not in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VehicleNetState {
    count: u8,
    /// False before a vehicle's first step: it then starts as a new one does.
    started: bool,
    /// [`Wheels::has_fallen`]; on the wire only for two wheels.
    fallen: bool,
    engine: i16,
    gear: i8,
    /// [`Drivetrain::clutch_nm`]; 0 in a shift, whose clutch is open.
    clutch: i16,
    shift: Option<NetShift>,
    expected_yaw: i16,
    motion: NetMotion,
    wheels: [NetWheel; MAX_WHEELS],
}

/// The one count of wheels that says more: whether the vehicle fell.
const TWO_WHEELS: u8 = 2;

/// In place of a drift's first number, that a crawl follows: the one that no signed field holds.
const CRAWLS: u64 = (1 << DRIFT_BITS) - 1;

/// The largest whole number of a signed field.
const fn top(bits: u32) -> i32 {
    (1 << (bits - 1)) - 1
}

/// `value` as a share of `most`, rounded, and held within it. 0 stays 0.
fn round(value: f32, most: f32, bits: u32) -> i16 {
    let share = value / most;
    if share.is_nan() {
        return 0;
    }
    (share.clamp(-1.0, 1.0) * top(bits) as f32).round() as i16
}

fn value(rounded: i16, most: f32, bits: u32) -> f32 {
    f32::from(rounded) * most / top(bits) as f32
}

/// The most that a tyre of an axle is bent along and across under `loads` times its nominal load.
fn most_bend(axle: &AxleDesc, loads: f32, dt: f32) -> [f32; 2] {
    let tyre = &axle.wheel.tyre;
    [tyre.longitudinal_stiffness, tyre.cornering_stiffness].map(|stiffness| {
        let slip = FULL_SLIDE * GRIP_ROOM * tyre.peak_mu * tyre.nominal_load_n / stiffness;
        // The step lengthens a tyre's relaxation where its patch would be too stiff a spring for
        // the tick, by the weight that the wheel carries over the mass it moves.
        // The patch may push half the weight's mass, and the spring is held to half of what that
        // stands (`Patch::new`).
        let stiff = stiffness / tyre.nominal_load_n * loads * STANDARD_GRAVITY * 4.0;
        let stiff = stiff * dt * dt;
        slip * tyre.relaxation_length_m.max(LEAST_RELAXATION_M).max(stiff)
    })
}

/// The most each number of the drivetrain can be.
struct DriveRanges {
    engine: f32,
    clutch: f32,
    letting_go: f32,
    shift_s: f32,
    gears: i8,
}

impl DriveRanges {
    fn new(model: &VehicleModel) -> Self {
        let (redline, clutch) = model.driveline().redline_and_clutch().unwrap_or((0.0, 0.0));
        let gearbox = model.desc().gearbox.as_ref();
        let ratio = gearbox.map_or(1.0, |g| {
            let most = g.ratios.iter().fold(g.reverse_ratio, |m, r| m.max(*r));
            most * g.final_drive
        });
        Self {
            engine: ENGINE_ROOM * redline,
            clutch: GRIP_ROOM * clutch,
            letting_go: GRIP_ROOM * clutch * ratio,
            shift_s: gearbox.map_or(0.0, |g| g.shift_time_s),
            // At most 32 (validation).
            gears: gearbox.map_or(0, |g| g.ratios.len() as i8),
        }
    }
}

/// The turn that `rotation` is, as an axis times its angle in radians.
pub(crate) fn turn_of(rotation: Quat) -> Vec3 {
    let sign = if rotation.w < 0.0 { -1.0 } else { 1.0 };
    let axis = Vec3::new(rotation.x, rotation.y, rotation.z) * sign;
    let size = axis.length();
    if size <= 0.0 {
        return Vec3::ZERO;
    }
    axis * (2.0 * det::atan2(size, rotation.w * sign) / size)
}

pub(crate) fn turned_by(turn: Vec3) -> Quat {
    let angle = turn.length();
    if angle <= 0.0 {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(turn * (1.0 / angle), angle)
}

impl VehicleNetState {
    /// The most bytes a state takes on the wire: [`MAX_WHEELS`] wheels on different grounds, in a
    /// shift.
    pub const MAX_BYTES: usize = {
        let train = ENGINE_BITS + GEAR_BITS + 1 + SHIFT_BITS + TORQUE_BITS + GEAR_BITS;
        let wheel = RIM_BITS + 1 + GROUND_BITS + 2 * STILL_BEND_BITS;
        // With no drift, its bends are the wide ones; that is the larger from five wheels on.
        let bits = 1 + COUNT_BITS + 1 + train + YAW_BITS + 1 + 2;
        (bits as usize + MAX_WHEELS * wheel as usize).div_ceil(8)
    };

    /// Whether a prediction that came to `self` where the other side came to `other` may go on: the
    /// gear and a shift are the same, and the engine and each rim turn nearly as fast. How the
    /// tyres are bent, and what the wheels stand on, show in the chassis soon enough.
    pub fn is_near(&self, other: &Self) -> bool {
        let shifts = |s: &Self| s.shift.map(|shift| shift.asked);
        let near = |a: i16, b: i16, most: f32| (f32::from(a) - f32::from(b)).abs() <= most;
        let engine = NEAR_ENGINE / ENGINE_ROOM * top(ENGINE_BITS) as f32;
        let rim = NEAR_RIM_MPS / FASTEST_RIM_MPS * top(RIM_BITS) as f32;
        self.count == other.count
            && self.started == other.started
            && self.fallen == other.fallen
            && self.gear == other.gear
            && shifts(self) == shifts(other)
            && near(self.engine, other.engine, engine)
            && self
                .wheels
                .iter()
                .zip(&other.wheels)
                .all(|(a, b)| near(a.rim, b.rim, rim))
    }

    /// `wheels` after a step of `dt` seconds, with the chassis as physics left it that tick.
    pub fn pack(
        model: &VehicleModel,
        chassis: &ChassisKinematics,
        dt: f32,
        wheels: &Wheels,
    ) -> Self {
        let mut out = Self::default();
        let desc = model.desc();
        let Some(last) = &wheels.last else {
            return out;
        };
        if wheels.states().len() != desc.wheel_count() {
            // Of a model that was reloaded with other wheels since: the next step starts anew.
            return out;
        }
        out.count = wheels.count;
        out.started = true;
        out.fallen = wheels.fallen && wheels.count == TWO_WHEELS;

        let ranges = DriveRanges::new(model);
        let train = &wheels.drivetrain;
        out.engine = round(train.engine_rad_s, ranges.engine, ENGINE_BITS);
        out.gear = train.gear.clamp(-1, ranges.gears.max(0));
        // A model reloaded in mid-shift may shift in no time: its shift is over.
        let shifts = train.shift_left_s > 0.0;
        if ranges.shift_s > 0.0 && (shifts || train.asked != GearRequest::None) {
            let share = (train.shift_left_s / ranges.shift_s).clamp(0.0, 1.0);
            let whole = ((1 << SHIFT_BITS) - 1) as f32;
            out.shift = Some(NetShift {
                left: if shifts {
                    (share * whole).round().max(1.0) as u16
                } else {
                    0
                },
                letting_go: if shifts {
                    round(train.letting_go_nm, ranges.letting_go, TORQUE_BITS)
                } else {
                    round(train.clutch_nm, ranges.clutch, TORQUE_BITS)
                },
                asked: match train.asked {
                    GearRequest::None => 0,
                    GearRequest::Up => ASKED_UP,
                    GearRequest::Down => ASKED_DOWN,
                    GearRequest::Set(to) => {
                        ASKED_GEAR + (to.clamp(-1, i32::from(ranges.gears)) + 1) as u8
                    }
                },
            });
        } else {
            out.clutch = round(train.clutch_nm, ranges.clutch, TORQUE_BITS);
        }
        out.expected_yaw = round(wheels.expected_rad_s, FASTEST_YAW_RAD_S, YAW_BITS);

        let com = vec3(desc.chassis.com_offset);
        let now = chassis.position.offset(chassis.rotation.rotate(com));
        let then = last.position.offset(last.rotation.rotate(com));
        let went = now.relative_to(then) * (1.0 / dt);
        let turned = turn_of(chassis.rotation * last.rotation.inverse()) * (1.0 / dt);
        let (linear, angular) = (went - chassis.linear, turned - chassis.angular);
        let rounded = |v: Vec3, most| [v.x, v.y, v.z].map(|v| round(v, most, DRIFT_BITS));
        let crawl = rounded(went, CRAWL);
        let slow = went.length().max(turned.length());
        out.motion = if out.count == TWO_WHEELS && slow < CRAWL {
            let least = CRAWL / top(DRIFT_BITS) as f32;
            if slow < 0.5 * least {
                NetMotion::Still
            } else {
                NetMotion::Crawl(crawl)
            }
        } else if slow <= STILL {
            NetMotion::Still
        } else if linear.length() <= LARGEST_DRIFT_MPS && angular.length() <= DRIFT_RANGE {
            NetMotion::Drift(NetDrift {
                linear: rounded(linear, DRIFT_RANGE),
                angular: rounded(angular, DRIFT_RANGE),
            })
        } else {
            // Put elsewhere, or struck: past belief on the other side too.
            NetMotion::Drift(NetDrift {
                linear: [top(DRIFT_BITS) as i16; 3],
                angular: [0; 3],
            })
        };

        let (loads, bend_bits) = out.bend_scale();
        let mut first = 0;
        for axle in &desc.axles {
            let most = most_bend(axle, loads, dt);
            for index in first..first + axle.wheel_count() {
                let state = &wheels.states[index];
                let rim = state.spin_rad_s * axle.wheel.radius_m;
                out.wheels[index] = NetWheel {
                    rim: round(rim, FASTEST_RIM_MPS, RIM_BITS),
                    ground: state.grounded.then_some(state.surface.0),
                    bend: if state.grounded {
                        [0, 1].map(|k| round(state.deflection_m[k], most[k], bend_bits))
                    } else {
                        [0; 2]
                    },
                };
            }
            first += axle.wheel_count();
        }
        out
    }

    /// The state to step on from, with the same description, chassis and tick it was packed with.
    /// What the last step merely found ([`WheelState`]'s loads, forces and slips) is not in it and
    /// is 0 until the next one.
    ///
    /// Refuses a state that has other wheels or gears than the model.
    pub fn unpack(
        &self,
        model: &VehicleModel,
        chassis: &ChassisKinematics,
        dt: f32,
    ) -> Result<Wheels, VehicleError> {
        if !self.started {
            return Ok(Wheels::default());
        }
        let desc = model.desc();
        let ranges = DriveRanges::new(model);
        let most_asked = ASKED_GEAR + ranges.gears as u8 + 1;
        if usize::from(self.count) != desc.wheel_count()
            || !(-1..=ranges.gears).contains(&self.gear)
            || self
                .shift
                .is_some_and(|s| ranges.shift_s <= 0.0 || s.asked > most_asked)
        {
            return Err(VehicleError::NetStateMismatch);
        }
        let mut out = Wheels {
            count: self.count,
            expected_rad_s: value(self.expected_yaw, FASTEST_YAW_RAD_S, YAW_BITS),
            drivetrain: Drivetrain {
                engine_rad_s: value(self.engine, ranges.engine, ENGINE_BITS),
                gear: self.gear,
                clutch_nm: value(self.clutch, ranges.clutch, TORQUE_BITS),
                ..Drivetrain::default()
            },
            step_s: dt,
            fallen: self.fallen,
            ..Wheels::default()
        };
        if let Some(shift) = &self.shift {
            let whole = ((1 << SHIFT_BITS) - 1) as f32;
            out.drivetrain.shift_left_s = ranges.shift_s * (f32::from(shift.left) / whole);
            if shift.left > 0 {
                out.drivetrain.letting_go_nm =
                    value(shift.letting_go, ranges.letting_go, TORQUE_BITS);
            } else {
                out.drivetrain.clutch_nm = value(shift.letting_go, ranges.clutch, TORQUE_BITS);
            }
            out.drivetrain.asked = match shift.asked {
                0 => GearRequest::None,
                ASKED_UP => GearRequest::Up,
                ASKED_DOWN => GearRequest::Down,
                gear => GearRequest::Set(i32::from(gear - ASKED_GEAR) - 1),
            };
        }

        out.last = Some(self.last_pose(vec3(desc.chassis.com_offset), chassis, dt));

        let (loads, bend_bits) = self.bend_scale();
        let mut first = 0;
        for axle in &desc.axles {
            let most = most_bend(axle, loads, dt);
            for index in first..first + axle.wheel_count() {
                let wheel = &self.wheels[index];
                out.states[index] = WheelState {
                    deflection_m: [0, 1].map(|k| value(wheel.bend[k], most[k], bend_bits)),
                    spin_rad_s: value(wheel.rim, FASTEST_RIM_MPS, RIM_BITS) / axle.wheel.radius_m,
                    grounded: wheel.ground.is_some(),
                    surface: SurfaceType(wheel.ground.unwrap_or(0)),
                    ..WheelState::default()
                };
            }
            first += axle.wheel_count();
        }
        Ok(out)
    }

    /// Where the chassis stood a tick before.
    fn last_pose(&self, com: Vec3, chassis: &ChassisKinematics, dt: f32) -> WorldTransform {
        let real = |v: [i16; 3], most| vec3(v.map(|v| value(v, most, DRIFT_BITS)));
        let (went, turned) = match self.motion {
            NetMotion::Still => {
                return WorldTransform {
                    position: chassis.position,
                    rotation: chassis.rotation,
                }
            }
            NetMotion::Crawl(went) => (real(went, CRAWL), Vec3::ZERO),
            NetMotion::Drift(drift) => (
                chassis.linear + real(drift.linear, DRIFT_RANGE),
                real(drift.angular, DRIFT_RANGE),
            ),
        };
        let turn = turned_by((chassis.angular + turned) * dt);
        let rotation = (turn.inverse() * chassis.rotation).normalize_or_identity();
        let now = chassis.position.offset(chassis.rotation.rotate(com));
        let then = now.offset(went * -dt);
        WorldTransform {
            position: then.offset(-rotation.rotate(com)),
            rotation,
        }
    }

    /// The loads that set the bends' range, and their width.
    fn bend_scale(&self) -> (f32, u32) {
        match self.motion {
            NetMotion::Drift(_) => (LANDING_LOADS, BEND_BITS),
            _ => (STANDING_LOADS, STILL_BEND_BITS),
        }
    }

    fn used(&self) -> &[NetWheel] {
        &self.wheels[..usize::from(self.count).min(MAX_WHEELS)]
    }

    /// The ground under every wheel that stands on some, when it is the same.
    fn same_ground(&self) -> Option<u16> {
        let mut grounds = self.used().iter().filter_map(|w| w.ground);
        let first = grounds.next().unwrap_or(0);
        grounds.all(|g| g == first).then_some(first)
    }

    /// Appends the state's bytes to `out`.
    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        let mut buffer = [0u8; Self::MAX_BYTES];
        let mut w = BitWriter::new(&mut buffer);
        // Every field was rounded to its width, and the buffer holds the largest state.
        let written = self.write(&mut w).map(|()| w.finish());
        debug_assert!(written.is_ok(), "{written:?} of {self:?}");
        if let Ok(bytes) = written {
            out.extend_from_slice(&buffer[..bytes]);
        }
    }

    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bool(self.started)?;
        if !self.started {
            return Ok(());
        }
        w.write_bits(u64::from(self.count), COUNT_BITS)?;
        if self.count == TWO_WHEELS {
            w.write_bool(self.fallen)?;
        }
        signed(w, self.engine, ENGINE_BITS)?;
        w.write_bits((i64::from(self.gear) + 1) as u64, GEAR_BITS)?;
        w.write_bool(self.shift.is_some())?;
        match &self.shift {
            Some(shift) => {
                w.write_bits(u64::from(shift.left), SHIFT_BITS)?;
                signed(w, shift.letting_go, TORQUE_BITS)?;
                w.write_bits(u64::from(shift.asked), GEAR_BITS)?;
            }
            None => signed(w, self.clutch, TORQUE_BITS)?,
        }
        signed(w, self.expected_yaw, YAW_BITS)?;
        w.write_bool(self.motion != NetMotion::Still)?;
        match &self.motion {
            NetMotion::Still => {}
            NetMotion::Crawl(went) => {
                w.write_bits(CRAWLS, DRIFT_BITS)?;
                for part in went {
                    signed(w, *part, DRIFT_BITS)?;
                }
            }
            NetMotion::Drift(drift) => {
                for part in drift.linear.iter().chain(&drift.angular) {
                    signed(w, *part, DRIFT_BITS)?;
                }
            }
        }
        let same = self.same_ground();
        w.write_bool(same == Some(0))?;
        if same != Some(0) {
            w.write_bool(same.is_some())?;
            if let Some(ground) = same {
                w.write_bits(u64::from(ground), GROUND_BITS)?;
            }
        }
        let (_, bend_bits) = self.bend_scale();
        for wheel in self.used() {
            signed(w, wheel.rim, RIM_BITS)?;
            w.write_bool(wheel.ground.is_some())?;
            if let Some(ground) = wheel.ground {
                if same.is_none() {
                    w.write_bits(u64::from(ground), GROUND_BITS)?;
                }
                for bend in wheel.bend {
                    signed(w, bend, bend_bits)?;
                }
            }
        }
        Ok(())
    }

    /// Reads a state from exactly the bytes that [`Self::to_bytes`] wrote.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VehicleError> {
        let mut r = BitReader::new(bytes);
        let state = Self::read(&mut r).map_err(|_| VehicleError::NetStateMismatch)?;
        // One state has one form, so nothing travels in what is left over or written another way.
        let mut again = [0u8; Self::MAX_BYTES];
        let mut w = BitWriter::new(&mut again);
        match state.write(&mut w).map(|()| w.finish()) {
            Ok(len) if again[..len] == *bytes => Ok(state),
            _ => Err(VehicleError::NetStateMismatch),
        }
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let mut out = Self {
            started: r.read_bool()?,
            ..Self::default()
        };
        if !out.started {
            return Ok(out);
        }
        out.count = r.read_bits(COUNT_BITS)? as u8;
        if usize::from(out.count) > MAX_WHEELS {
            return Err(BitError::OutOfRange);
        }
        if out.count == TWO_WHEELS {
            out.fallen = r.read_bool()?;
        }
        out.engine = read_signed(r, ENGINE_BITS)?;
        out.gear = r.read_bits(GEAR_BITS)? as i8 - 1;
        if r.read_bool()? {
            out.shift = Some(NetShift {
                left: r.read_bits(SHIFT_BITS)? as u16,
                letting_go: read_signed(r, TORQUE_BITS)?,
                asked: r.read_bits(GEAR_BITS)? as u8,
            });
            if out.shift.is_some_and(|s| s.left == 0 && s.asked == 0) {
                return Err(BitError::OutOfRange);
            }
        } else {
            out.clutch = read_signed(r, TORQUE_BITS)?;
        }
        out.expected_yaw = read_signed(r, YAW_BITS)?;
        if r.read_bool()? {
            let first = r.read_bits(DRIFT_BITS)?;
            out.motion = if first == CRAWLS && out.count == TWO_WHEELS {
                NetMotion::Crawl(read_three(r)?)
            } else {
                let [y, z] = [read_signed(r, DRIFT_BITS)?, read_signed(r, DRIFT_BITS)?];
                NetMotion::Drift(NetDrift {
                    linear: [from_least(first, DRIFT_BITS)?, y, z],
                    angular: read_three(r)?,
                })
            };
        }
        let same = if r.read_bool()? {
            Some(0)
        } else if r.read_bool()? {
            Some(r.read_bits(GROUND_BITS)? as u16)
        } else {
            None
        };
        let (_, bend_bits) = out.bend_scale();
        for wheel in &mut out.wheels[..usize::from(out.count)] {
            wheel.rim = read_signed(r, RIM_BITS)?;
            if r.read_bool()? {
                wheel.ground = Some(match same {
                    Some(ground) => ground,
                    None => r.read_bits(GROUND_BITS)? as u16,
                });
                for bend in &mut wheel.bend {
                    *bend = read_signed(r, bend_bits)?;
                }
            }
        }
        Ok(out)
    }
}

/// A signed number as its distance from the least one.
fn signed(w: &mut BitWriter<'_>, value: i16, bits: u32) -> Result<(), BitError> {
    let above = i32::from(value) + top(bits);
    w.write_bits(above as u64, bits)
}

fn read_signed(r: &mut BitReader<'_>, bits: u32) -> Result<i16, BitError> {
    let value = r.read_bits(bits)?;
    from_least(value, bits)
}

fn read_three(r: &mut BitReader<'_>) -> Result<[i16; 3], BitError> {
    let mut out = [0; 3];
    for part in &mut out {
        *part = read_signed(r, DRIFT_BITS)?;
    }
    Ok(out)
}

fn from_least(above: u64, bits: u32) -> Result<i16, BitError> {
    let value = above as i32 - top(bits);
    // The width holds one number more than the range has.
    if value > top(bits) {
        return Err(BitError::OutOfRange);
    }
    Ok(value as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest state there can be fits, and each of its numbers survives at its ends.
    #[test]
    fn the_largest_state_fits_its_bytes() {
        let ends = |bits: u32| [top(bits) as i16, -top(bits) as i16];
        let mut state = VehicleNetState {
            count: MAX_WHEELS as u8,
            started: true,
            engine: ends(ENGINE_BITS)[1],
            gear: 32,
            shift: Some(NetShift {
                left: (1 << SHIFT_BITS) - 1,
                letting_go: ends(TORQUE_BITS)[0],
                asked: ASKED_GEAR + 33,
            }),
            expected_yaw: ends(YAW_BITS)[1],
            ..VehicleNetState::default()
        };
        for (count, motion) in [
            (MAX_WHEELS as u8, NetMotion::Still),
            (
                TWO_WHEELS,
                NetMotion::Crawl([ends(DRIFT_BITS)[0], ends(DRIFT_BITS)[1], 0]),
            ),
            (
                MAX_WHEELS as u8,
                NetMotion::Drift(NetDrift {
                    linear: [ends(DRIFT_BITS)[0]; 3],
                    angular: [ends(DRIFT_BITS)[1]; 3],
                }),
            ),
        ] {
            state.count = count;
            state.motion = motion;
            let bend = ends(state.bend_scale().1);
            state.wheels = Default::default();
            let used = usize::from(count);
            for (index, wheel) in state.wheels[..used].iter_mut().enumerate() {
                *wheel = NetWheel {
                    rim: ends(RIM_BITS)[index % 2],
                    ground: Some(u16::MAX - index as u16),
                    bend,
                };
            }
            let mut bytes = Vec::new();
            state.to_bytes(&mut bytes);
            assert!(!bytes.is_empty() && bytes.len() <= VehicleNetState::MAX_BYTES);
            assert_eq!(VehicleNetState::from_bytes(&bytes), Ok(state));
        }
    }

    /// Only a two-wheeler crawls: for a car the same bits are no number.
    #[test]
    fn a_crawl_of_a_car_is_refused() {
        let read = |count| {
            let state = VehicleNetState {
                count,
                started: true,
                motion: NetMotion::Crawl([1, 2, 3]),
                ..VehicleNetState::default()
            };
            let mut bytes = Vec::new();
            state.to_bytes(&mut bytes);
            VehicleNetState::from_bytes(&bytes).map(|read| assert_eq!(read, state))
        };
        assert!(read(2).is_ok());
        assert!(read(1).is_err() && read(4).is_err());
    }

    #[test]
    fn a_number_is_rounded_to_the_nearest_and_held_in_range() {
        assert_eq!(round(0.0, 5.0, 8), 0);
        assert_eq!(value(0, 5.0, 8), 0.0);
        assert_eq!(value(round(9.0, 5.0, 8), 5.0, 8), 5.0);
        assert_eq!(value(round(-9.0, 5.0, 8), 5.0, 8), -5.0);
        // A vehicle without an engine has no range for one.
        assert_eq!(round(0.0, 0.0, 8), 0);
        for step in 0..1000 {
            let x = step as f32 * 0.01 - 5.0;
            let off = (value(round(x, 5.0, 8), 5.0, 8) - x).abs();
            assert!(off <= 0.5 * 5.0 / 127.0 + 1e-6, "{x} is off by {off}");
        }
    }

    #[test]
    fn a_turn_survives_as_its_axis_and_angle() {
        for turn in [
            Vec3::ZERO,
            Vec3::new(1e-6, 0.0, 0.0),
            Vec3::new(0.02, -0.3, 0.1),
        ] {
            for sign in [1.0, -1.0] {
                let q = turned_by(turn);
                let q = Quat {
                    x: q.x * sign,
                    y: q.y * sign,
                    z: q.z * sign,
                    w: q.w * sign,
                };
                assert!((turn_of(q) - turn).length() < 1e-6, "{turn:?}");
            }
        }
    }
}
