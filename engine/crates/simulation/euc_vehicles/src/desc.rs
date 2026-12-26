//! `VehicleDesc`: the reflected description of one vehicle model (vehicles spec, What to build
//! item 1 and Data formats and schemas).
//!
//! A description is data: RON at source, `euc_reflect` binary when cooked. Everything that
//! changes handling is in it (module invariant 7), and a description that could put a NaN into
//! the simulation is refused when it is loaded ([`VehicleDesc::validate`], invariant 6).
//!
//! Frames and units: positions are in the chassis frame in metres, measured from the chassis
//! body's origin: +X right, +Y up, −Z forward, the engine's frame everywhere (math module).
//! Angles are radians, forces newtons, torques newton metres, masses kilograms, speeds metres
//! per second.

use euc_asset_db::AssetId;
use euc_reflect::{FromReflect, Reflect, Value};
use serde::{Deserialize, Serialize};

use crate::VehicleError;

/// Most axles one description may have.
pub const MAX_AXLES: usize = 8;
/// Most wheels one description may have: a pair on every axle. A wheel index fits a `u8` and
/// per-wheel net state stays small.
pub const MAX_WHEELS: usize = MAX_AXLES * 2;
/// Most seats one description may have.
pub const MAX_SEATS: usize = 32;
/// The farthest from the origin that any part of a hull may be, and the tallest a point of it. The
/// longest ship is 458 m.
pub const MAX_HULL_M: f32 = 1_000.0;
/// The most that one buoyancy point may stand for. The heaviest ship displaces 660,000 m³.
pub const MAX_POINT_M3: f32 = 1.0e6;
/// Most buoyancy points a hull may have (vehicles spec, Two-wheelers, boats and aircraft).
pub const MAX_BUOYANCY_POINTS: usize = 64;
/// Most wing surfaces one description may have.
pub const MAX_WING_SURFACES: usize = 16;
/// Most damage components one description may have: each has a bit in the net state's
/// `damage_bits`.
pub const MAX_DAMAGE_COMPONENTS: usize = 32;
/// Most control points a curve may have. Curves are baked to 64-entry tables at cook time.
pub const MAX_CURVE_POINTS: usize = 64;

/// What kind of vehicle a description is. It decides which parts the description must have
/// and which simulation modules run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::VehicleClass")]
pub enum VehicleClass {
    #[default]
    Car,
    Truck,
    Motorbike,
    Bicycle,
    Boat,
    Helicopter,
    FixedWing,
    /// A ridden animal. It moves through physics' character-controller primitives and shares
    /// seats, net state, LOD and AI riders with vehicles.
    Mount,
}

impl VehicleClass {
    /// Every class, in declaration order.
    pub const ALL: [Self; 8] = [
        Self::Car,
        Self::Truck,
        Self::Motorbike,
        Self::Bicycle,
        Self::Boat,
        Self::Helicopter,
        Self::FixedWing,
        Self::Mount,
    ];

    /// True for the classes that stand on wheels and so need at least one axle.
    pub const fn is_wheeled(self) -> bool {
        matches!(
            self,
            Self::Car | Self::Truck | Self::Motorbike | Self::Bicycle
        )
    }

    /// True for the classes that balance on two wheels in line.
    pub const fn is_two_wheeler(self) -> bool {
        matches!(self, Self::Motorbike | Self::Bicycle)
    }
}

/// One control point of a curve: `y` at `x`. A curve is linear between its points and holds
/// its end values outside them. What `x` and `y` measure is the owning field's business.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::CurvePoint")]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

/// Samples a curve of [`CurvePoint`]s: linear between points, the end values outside them, 0
/// for an empty curve. A non-finite `x` reads as the first point.
pub fn sample_curve(points: &[CurvePoint], x: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if x.is_nan() || x <= first.x {
        return first.y;
    }
    if x >= last.x {
        return last.y;
    }
    // The first point past `x`; there is one, and it is not the first, by the checks above.
    let upper = points.partition_point(|point| point.x <= x);
    let (a, b) = (points[upper - 1], points[upper]);
    let span = b.x - a.x;
    if span <= 0.0 {
        return b.y;
    }
    a.y + (b.y - a.y) * ((x - a.x) / span)
}

/// The rigid body every other part hangs off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::ChassisDesc")]
#[serde(default)]
pub struct ChassisDesc {
    /// Mass of the whole vehicle without its occupants.
    #[reflect(hint(unit = "kg"))]
    pub mass_kg: f32,
    /// Principal moments of inertia about the centre of mass (pitch about X, yaw about Y, roll
    /// about Z), in kg m².
    pub inertia: [f32; 3],
    /// Centre of mass, from the body's origin.
    pub com_offset: [f32; 3],
    /// The cooked collision shape. Without one the chassis collides as the box
    /// `half_extents_m`.
    pub collider: Option<AssetId>,
    /// Half the size of the chassis box: the collider when `collider` is `None`, and the bounds
    /// tools draw.
    pub half_extents_m: [f32; 3],
}

impl Default for ChassisDesc {
    fn default() -> Self {
        Self {
            mass_kg: 1200.0,
            inertia: [1500.0, 1800.0, 500.0],
            com_offset: [0.0, 0.0, 0.0],
            collider: None,
            half_extents_m: [0.9, 0.6, 2.1],
        }
    }
}

/// Spring, damper and bump stop of one wheel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::SuspensionDesc")]
#[serde(default)]
pub struct SuspensionDesc {
    /// Length at no load.
    #[reflect(hint(unit = "m"))]
    pub rest_length_m: f32,
    /// How far the wheel can move up from rest before the bump stop.
    #[reflect(hint(unit = "m"))]
    pub travel_m: f32,
    /// Spring rate.
    #[reflect(hint(unit = "N/m"))]
    pub spring_n_per_m: f32,
    /// How much the spring rate rises over the travel: 0 is linear, 1 doubles it at full
    /// compression.
    pub progression: f32,
    /// Damping while compressing.
    #[reflect(hint(unit = "N s/m"))]
    pub bump_damping: f32,
    /// Damping while extending.
    #[reflect(hint(unit = "N s/m"))]
    pub rebound_damping: f32,
    /// The bump stop's spring rate, added past `travel_m`.
    #[reflect(hint(unit = "N/m"))]
    pub bump_stop_n_per_m: f32,
}

impl Default for SuspensionDesc {
    fn default() -> Self {
        Self {
            rest_length_m: 0.35,
            travel_m: 0.2,
            spring_n_per_m: 35_000.0,
            progression: 0.0,
            bump_damping: 2_500.0,
            rebound_damping: 3_500.0,
            bump_stop_n_per_m: 200_000.0,
        }
    }
}

/// The shape of the Magic Formula's curves ([`crate::MagicFormulaTyre`]). The stiffnesses and the
/// peak are [`TyreParams`]', so a tyre fitted to measured data and a tyre tuned by hand share
/// them; the brush model reads none of these.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::MagicFormulaParams")]
#[serde(default)]
pub struct MagicFormulaParams {
    /// Longitudinal shape factor (Pacejka's C): 1 never falls after the peak, 2 falls to nothing.
    #[reflect(hint(range(min = 1, max = 2)))]
    pub longitudinal_shape: f32,
    /// Lateral shape factor.
    #[reflect(hint(range(min = 1, max = 2)))]
    pub lateral_shape: f32,
    /// Longitudinal curvature factor (Pacejka's E), at most 1: lower gives a sharper peak.
    #[reflect(hint(range(min = -10, max = 1)))]
    pub longitudinal_curvature: f32,
    /// Lateral curvature factor.
    #[reflect(hint(range(min = -10, max = 1)))]
    pub lateral_curvature: f32,
}

impl Default for MagicFormulaParams {
    fn default() -> Self {
        Self {
            longitudinal_shape: 1.65,
            lateral_shape: 1.3,
            longitudinal_curvature: 0.3,
            lateral_curvature: -0.5,
        }
    }
}

/// What the tyre models read (vehicles spec, Tyre model). The stiffnesses, the peak, the load
/// sensitivity and the trail mean the same to every model; the relaxation length and the rolling
/// resistance are the wheel step's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::TyreParams")]
#[serde(default)]
pub struct TyreParams {
    /// Longitudinal force per unit slip ratio at the nominal load.
    #[reflect(hint(unit = "N"))]
    pub longitudinal_stiffness: f32,
    /// Lateral force per radian of slip angle at the nominal load.
    #[reflect(hint(unit = "N/rad"))]
    pub cornering_stiffness: f32,
    /// Peak friction coefficient at the nominal load on a surface of grip 1.
    pub peak_mu: f32,
    /// How much of `peak_mu` is lost per doubling of load above the nominal, and gained per
    /// halving below it: 0 keeps the peak at every load.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub load_sensitivity: f32,
    /// The load the stiffnesses and the peak are given at.
    #[reflect(hint(unit = "N"))]
    pub nominal_load_n: f32,
    /// Distance the tyre rolls before its slip catches up with the wheel's.
    #[reflect(hint(unit = "m"))]
    pub relaxation_length_m: f32,
    /// Rolling resistance as a fraction of the load.
    pub rolling_resistance: f32,
    /// How far behind the middle of the contact patch the lateral force acts at small slip. It
    /// makes the self-aligning torque, which fades as the patch slides.
    #[reflect(hint(unit = "m"))]
    pub pneumatic_trail_m: f32,
    pub magic_formula: MagicFormulaParams,
}

impl Default for TyreParams {
    fn default() -> Self {
        Self {
            longitudinal_stiffness: 60_000.0,
            cornering_stiffness: 50_000.0,
            peak_mu: 1.0,
            load_sensitivity: 0.1,
            nominal_load_n: 3_500.0,
            relaxation_length_m: 0.3,
            rolling_resistance: 0.012,
            pneumatic_trail_m: 0.03,
            magic_formula: MagicFormulaParams::default(),
        }
    }
}

/// One wheel. Both wheels of an axle share one description.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::WheelDesc")]
#[serde(default)]
pub struct WheelDesc {
    #[reflect(hint(unit = "m"))]
    pub radius_m: f32,
    #[reflect(hint(unit = "m"))]
    pub width_m: f32,
    #[reflect(hint(unit = "kg"))]
    pub mass_kg: f32,
    /// Moment of inertia about the axle, in kg m².
    pub inertia: f32,
    pub suspension: SuspensionDesc,
    pub tyre: TyreParams,
    /// The radius it rolls on once its tyre has burst, from half to all of `radius_m`. Without one,
    /// 0.7 of it.
    #[reflect(hint(unit = "m"))]
    pub rim_radius_m: Option<f32>,
    /// The rolling resistance of the bare rim, in place of the tyre's.
    pub rim_rolling_resistance: f32,
    /// How fast it slows by its bearings while it hangs in the air, in rad/s². On the ground that is
    /// part of the rolling resistance.
    #[reflect(hint(unit = "rad/s²"))]
    pub runs_down_rad_s2: f32,
}

impl WheelDesc {
    /// The radius it rolls on once its tyre has burst.
    pub fn rim_radius(&self) -> f32 {
        self.rim_radius_m.unwrap_or(0.7 * self.radius_m)
    }
}

impl Default for WheelDesc {
    fn default() -> Self {
        Self {
            radius_m: 0.32,
            width_m: 0.2,
            mass_kg: 18.0,
            inertia: 1.0,
            suspension: SuspensionDesc::default(),
            tyre: TyreParams::default(),
            rim_radius_m: None,
            rim_rolling_resistance: 0.1,
            runs_down_rad_s2: 4.0,
        }
    }
}

/// One axle: a pair of wheels across the chassis, or a single wheel on the centre line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::AxleDesc")]
#[serde(default)]
pub struct AxleDesc {
    /// Where the suspension meets the chassis, at the middle of the axle.
    pub position: [f32; 3],
    /// Half the distance between the two wheels. 0 makes this a single wheel on the centre
    /// line (a motorbike's, a bicycle's, an aircraft's nose wheel).
    #[reflect(hint(unit = "m"))]
    pub half_track_m: f32,
    pub wheel: WheelDesc,
    /// Steering angle at full lock. 0 for an axle that does not steer; negative steers against
    /// the input (rear-wheel steering).
    #[reflect(hint(unit = "rad"))]
    pub max_steer_rad: f32,
    /// This axle's share of the drive torque. The shares of all axles add up to 1, or to 0 for
    /// a vehicle nothing drives.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub drive_share: f32,
    /// Brake torque per wheel at full brake.
    #[reflect(hint(unit = "N m"))]
    pub brake_torque_nm: f32,
    /// True when the handbrake locks this axle.
    pub handbrake: bool,
    /// Anti-roll bar rate between the two wheels. 0 for none, and for a single wheel.
    #[reflect(hint(unit = "N/m"))]
    pub anti_roll_n_per_m: f32,
}

impl Default for AxleDesc {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            half_track_m: 0.78,
            wheel: WheelDesc::default(),
            max_steer_rad: 0.0,
            drive_share: 0.0,
            brake_torque_nm: 1_500.0,
            handbrake: false,
            anti_roll_n_per_m: 0.0,
        }
    }
}

impl AxleDesc {
    /// How many wheels the axle has: one on the centre line, or a pair.
    pub fn wheel_count(&self) -> usize {
        if self.half_track_m > 0.0 {
            2
        } else {
            1
        }
    }
}

/// An engine or an electric motor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::EngineDesc")]
#[serde(default)]
pub struct EngineDesc {
    /// Torque at full throttle by engine speed: `x` in rpm, `y` in newton metres.
    pub torque_curve: Vec<CurvePoint>,
    #[reflect(hint(unit = "rpm"))]
    pub idle_rpm: f32,
    /// The rev limiter cuts torque above this.
    #[reflect(hint(unit = "rpm"))]
    pub redline_rpm: f32,
    /// Moment of inertia of the engine and flywheel, in kg m².
    pub inertia: f32,
    /// Braking torque with the throttle closed, at the redline; it scales with engine speed.
    #[reflect(hint(unit = "N m"))]
    pub engine_brake_nm: f32,
    /// True for an electric motor: no idle, no clutch, torque from standstill.
    pub electric: bool,
}

impl Default for EngineDesc {
    fn default() -> Self {
        Self {
            torque_curve: vec![
                CurvePoint {
                    x: 1_000.0,
                    y: 120.0,
                },
                CurvePoint {
                    x: 4_000.0,
                    y: 180.0,
                },
                CurvePoint {
                    x: 6_500.0,
                    y: 140.0,
                },
            ],
            idle_rpm: 900.0,
            redline_rpm: 6_500.0,
            inertia: 0.2,
            engine_brake_nm: 40.0,
            electric: false,
        }
    }
}

/// A gearbox between the engine and the differentials.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::GearboxDesc")]
#[serde(default)]
pub struct GearboxDesc {
    /// Forward gear ratios, first gear first. One ratio is a single-speed drive.
    pub ratios: Vec<f32>,
    /// Reverse gear ratio, as a positive number. 0 for no reverse gear.
    pub reverse_ratio: f32,
    pub final_drive: f32,
    /// How long a shift takes; drive torque is cut for that long.
    #[reflect(hint(unit = "s"))]
    pub shift_time_s: f32,
    /// The most torque the clutch carries, at the engine's side; 0 for half as much again as the
    /// engine's peak. An electric motor has no clutch.
    #[reflect(hint(unit = "N m"))]
    pub clutch_torque_nm: f32,
    /// True when the gearbox shifts by itself. It leaves neutral with the throttle, so it does not
    /// rev in neutral.
    pub automatic: bool,
    /// An automatic shifts up above this engine speed at full throttle, and earlier with less.
    #[reflect(hint(unit = "rpm"))]
    pub upshift_rpm: f32,
    /// An automatic shifts down below this engine speed. The clutch of any gearbox is fully
    /// closed from it up, and open at idle.
    #[reflect(hint(unit = "rpm"))]
    pub downshift_rpm: f32,
    /// How far an automatic keeps its gentlest shift up from the shift down that would follow, as
    /// a ratio of engine speeds above 1. Nearer 1 it shifts up earlier and hunts sooner.
    pub shift_gap: f32,
}

impl Default for GearboxDesc {
    fn default() -> Self {
        Self {
            ratios: vec![3.4, 2.0, 1.4, 1.0, 0.8],
            reverse_ratio: 3.2,
            final_drive: 3.9,
            shift_time_s: 0.25,
            clutch_torque_nm: 0.0,
            automatic: true,
            upshift_rpm: 5_800.0,
            downshift_rpm: 2_200.0,
            shift_gap: 1.15,
        }
    }
}

/// How a differential shares torque between its two outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DiffKind")]
pub enum DiffKind {
    #[default]
    Open,
    Locked,
    LimitedSlip,
}

/// Where a differential sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DiffLocation")]
pub enum DiffLocation {
    /// Between the two wheels of the axle with this index in [`VehicleDesc::axles`].
    Axle(u8),
    /// Between the driven axles.
    #[default]
    Centre,
}

/// One differential. An axle with no differential of its own is open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DiffDesc")]
#[serde(default)]
pub struct DiffDesc {
    pub location: DiffLocation,
    pub kind: DiffKind,
    /// Limited slip only: the torque the two outputs may differ by before they slip.
    #[reflect(hint(unit = "N m"))]
    pub preload_nm: f32,
    /// Limited slip only: how much of the input torque adds to the locking torque.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub lock_ratio: f32,
}

/// Drag and lift of the body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::AeroDesc")]
#[serde(default)]
pub struct AeroDesc {
    pub drag_coefficient: f32,
    #[reflect(hint(unit = "m²"))]
    pub frontal_area_m2: f32,
    /// Lift coefficient by speed: `x` in metres per second, `y` the coefficient, negative for
    /// downforce. Empty for none.
    pub lift_by_speed: Vec<CurvePoint>,
    /// Where the aerodynamic forces act.
    pub centre_of_pressure: [f32; 3],
}

impl Default for AeroDesc {
    fn default() -> Self {
        Self {
            drag_coefficient: 0.32,
            frontal_area_m2: 2.2,
            lift_by_speed: Vec::new(),
            centre_of_pressure: [0.0, 0.0, 0.0],
        }
    }
}

/// One sample of a hull's volume: an upright column of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::BuoyancyPoint")]
#[serde(default)]
pub struct BuoyancyPoint {
    /// The middle of the column, half way up it.
    pub position: [f32; 3],
    /// The volume of hull this point stands for when fully under water, at most [`MAX_POINT_M3`].
    #[reflect(hint(unit = "m³"))]
    pub volume_m3: f32,
    /// How tall the column is: it goes from dry to fully under water over this. Above 0.
    #[reflect(hint(unit = "m"))]
    pub height_m: f32,
}

impl Default for BuoyancyPoint {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            volume_m3: 0.0,
            height_m: 0.5,
        }
    }
}

/// A boat's hull, propeller and rudder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::HullDesc")]
#[serde(default)]
pub struct HullDesc {
    /// 1 to 64 points sampling the hull's volume.
    pub buoyancy_points: Vec<BuoyancyPoint>,
    /// Drag along the keel in proportion to the speed through the water, in N for each m/s, of the
    /// whole hull when it is all under water. Each point has its share by its volume, and less the
    /// less of it is under.
    pub linear_drag: f32,
    /// The same in proportion to the square of the speed, in N for each (m/s)².
    pub quadratic_drag: f32,
    /// How many times as much drags across the keel.
    pub side_drag: f32,
    /// What holds the whole hull back from rising and sinking where it stands out of the water, in N
    /// for each m/s: the waves it makes. It ends the bobbing. What is all under water makes none, and
    /// drags up and down as it does along the keel.
    pub heave_drag: f32,
    /// The hull starts to plane above this speed, ahead.
    #[reflect(hint(unit = "m/s"))]
    pub planing_speed_mps: f32,
    /// Lift coefficient once planing, over the area that the points stand for (volume over height)
    /// and by how much of them is under water. It grows with the square of the speed from 0 at
    /// `planing_speed_mps`, and pushes square to the way the hull goes through the water, so it
    /// never drives it.
    pub planing_lift: f32,
    /// Thrust at full throttle, with the engine at its redline. It goes with the square of the
    /// engine's speed. At speed there is no more of it than the engine's power gives: thrust times
    /// the propeller's speed through the water. A hull without an engine has no such limit.
    #[reflect(hint(unit = "N"))]
    pub max_thrust_n: f32,
    /// How much of the thrust there is astern, which a boat's brake asks for.
    pub astern_share: f32,
    /// Where the propeller pushes and the rudder turns. Out of the water neither does anything.
    pub propeller_position: [f32; 3],
    /// Rudder and thrust angle at full steer.
    #[reflect(hint(unit = "rad"))]
    pub max_rudder_rad: f32,
    /// The rudder's own area, which steers a boat that goes without thrust. 0 for one that only its
    /// thrust turns. Its lift coefficient is 3 for each radian of angle, a low and broad plate's.
    #[reflect(hint(unit = "m²"))]
    pub rudder_area_m2: f32,
}

impl Default for HullDesc {
    fn default() -> Self {
        Self {
            buoyancy_points: Vec::new(),
            linear_drag: 200.0,
            quadratic_drag: 60.0,
            side_drag: 8.0,
            heave_drag: 25_000.0,
            planing_speed_mps: 6.0,
            planing_lift: 0.04,
            max_thrust_n: 3_000.0,
            astern_share: 0.5,
            propeller_position: [0.0, -0.6, 2.0],
            max_rudder_rad: 0.5,
            rudder_area_m2: 0.03,
        }
    }
}

/// A helicopter's main and tail rotor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::RotorDesc")]
#[serde(default)]
pub struct RotorDesc {
    /// Where the main rotor's thrust acts.
    pub position: [f32; 3],
    #[reflect(hint(unit = "m"))]
    pub radius_m: f32,
    /// Thrust at full collective in still air out of ground effect.
    #[reflect(hint(unit = "N"))]
    pub max_thrust_n: f32,
    /// Torque at full cyclic.
    #[reflect(hint(unit = "N m"))]
    pub cyclic_torque_nm: f32,
    /// Torque the tail rotor gives at full yaw, beyond cancelling the main rotor's.
    #[reflect(hint(unit = "N m"))]
    pub tail_torque_nm: f32,
    /// Ground effect fades out at this height above the ground.
    #[reflect(hint(unit = "m"))]
    pub ground_effect_height_m: f32,
    #[reflect(hint(unit = "rpm"))]
    pub nominal_rpm: f32,
}

impl Default for RotorDesc {
    fn default() -> Self {
        Self {
            position: [0.0, 1.6, 0.0],
            radius_m: 5.0,
            max_thrust_n: 30_000.0,
            cyclic_torque_nm: 8_000.0,
            tail_torque_nm: 4_000.0,
            ground_effect_height_m: 10.0,
            nominal_rpm: 400.0,
        }
    }
}

/// The input axis a wing surface's control deflects with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::ControlAxis")]
pub enum ControlAxis {
    #[default]
    None,
    Pitch,
    Roll,
    Yaw,
}

/// One lifting surface of a fixed-wing aircraft.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::WingSurfaceDesc")]
#[serde(default)]
pub struct WingSurfaceDesc {
    /// The surface's centre of pressure.
    pub position: [f32; 3],
    /// The direction lift acts in at zero angle of attack. Normalised at load.
    pub normal: [f32; 3],
    #[reflect(hint(unit = "m²"))]
    pub area_m2: f32,
    /// Lift coefficient by angle of attack: `x` in radians.
    pub lift_curve: Vec<CurvePoint>,
    /// Drag coefficient by angle of attack: `x` in radians.
    pub drag_curve: Vec<CurvePoint>,
    pub control: ControlAxis,
    /// Angle of attack the control adds at full input; negative for the surface on the other
    /// side of a roll pair.
    #[reflect(hint(unit = "rad"))]
    pub control_authority_rad: f32,
}

impl Default for WingSurfaceDesc {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            area_m2: 8.0,
            lift_curve: vec![
                CurvePoint { x: -0.3, y: -1.0 },
                CurvePoint { x: 0.0, y: 0.2 },
                CurvePoint { x: 0.27, y: 1.4 },
                CurvePoint { x: 0.5, y: 0.7 },
            ],
            drag_curve: vec![
                CurvePoint { x: -0.5, y: 0.4 },
                CurvePoint { x: 0.0, y: 0.02 },
                CurvePoint { x: 0.5, y: 0.4 },
            ],
            control: ControlAxis::None,
            control_authority_rad: 0.0,
        }
    }
}

/// The assists a vehicle has switched on by default (vehicles spec, What to build item 7). A
/// game mode or a player overrides them through [`crate::VehicleInput::assists_override`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::AssistDesc")]
#[serde(default)]
pub struct AssistDesc {
    pub abs: bool,
    pub tcs: bool,
    pub esc: bool,
    /// Keeps the steered wheels within the angle at which their tyres hold the most, so full lock
    /// is there for parking and less the faster the vehicle goes.
    pub steering: bool,
    /// Turns the steered wheels the way the vehicle goes as its rear slides.
    pub countersteer: bool,
    /// ABS and TCS hold the slip ratio near this on a surface of grip 1; in proportion to the grip
    /// on others, and under it as the tyre also corners.
    pub target_slip_ratio: f32,
    /// How far the rear axle may slide sideways before ESC and the counter-steer helper act.
    #[reflect(hint(unit = "rad"))]
    pub stability_slip_rad: f32,
    /// How hard ESC then acts: the share of the outer front brake, and of the throttle taken
    /// away, for each radian past it.
    #[reflect(hint(unit = "1/rad"))]
    pub stability_gain: f32,
    /// How much faster than its steer asks for the vehicle may turn before ESC brakes the outer
    /// front wheel.
    #[reflect(hint(unit = "rad/s"))]
    pub stability_yaw_rad_s: f32,
    /// The share of that brake for each radian per second past it.
    #[reflect(hint(unit = "s/rad"))]
    pub stability_yaw_gain: f32,
    /// Two-wheelers: how hard the rider-balance controller holds the lean, 0 for none.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub balance: f32,
}

impl Default for AssistDesc {
    fn default() -> Self {
        Self {
            abs: true,
            tcs: true,
            esc: true,
            steering: true,
            countersteer: true,
            target_slip_ratio: 0.12,
            stability_slip_rad: 0.1,
            stability_gain: 8.0,
            stability_yaw_rad_s: 0.03,
            stability_yaw_gain: 10.0,
            balance: 1.0,
        }
    }
}

/// Two-wheelers: how the rider leans, balances and holds the vehicle, and when they let go of it.
/// [`AssistDesc::balance`] says whether anybody does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::LeanDesc")]
#[serde(default)]
pub struct LeanDesc {
    /// The deepest the rider leans it. A vehicle whose collider touches the ground before that
    /// scrapes, and is thrown up by it; nothing checks the shape for it.
    #[reflect(hint(unit = "rad"))]
    pub most_rad: f32,
    /// How fast what is missing of a lean is made up: about 4 over this is how long it takes.
    #[reflect(hint(unit = "rad/s"))]
    pub pace_rad_s: f32,
    /// The fastest it leans over. Thrown from side to side faster than about 3.5 rad/s, a vehicle
    /// leaves the ground.
    #[reflect(hint(unit = "rad/s"))]
    pub rate_rad_s: f32,
    /// How much harder, or softer, than the lean needs the tyres push across to change it. This is
    /// what countersteering is worth.
    #[reflect(hint(unit = "m/s²"))]
    pub counter_mps2: f32,
    /// How the handlebars go along with a front wheel that is pushed off its way: 0 holds them, 1
    /// lets them follow it.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub follow: f32,
    /// How far they are turned for each radian per second that the vehicle turns too slowly.
    #[reflect(hint(unit = "s"))]
    pub steady_s: f32,
    /// The most the rider's own weight does, as a share of the vehicle's weight times the height
    /// of its centre of mass, and the same in the air. 1 would lift a vehicle that lies flat.
    pub couple_share: f32,
    pub air_share: f32,
    /// Slower than this `steer` is a share of the lock, and from twice this it is a share of the
    /// deepest turn.
    #[reflect(hint(unit = "m/s"))]
    pub slow_mps: f32,
    /// How much of the lock a turn leaves, at twice that speed and above, to balance with.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub spare_lock: f32,
    /// How much of what the ground holds the rider uses, and how much of that a turn takes at most:
    /// the rest keeps up its speed.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub grip_share: f32,
    #[reflect(hint(range(min = 0, max = 1)))]
    pub turn_share: f32,
    /// How much of the most that would lift the wheel the rider leaves out: of the pull, for the
    /// front, and of the brakes, for the rear.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub keep_front: f32,
    #[reflect(hint(range(min = 0, max = 1)))]
    pub keep_rear: f32,
    /// How much of the brakes a turn that uses all of the ground takes away beside that.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub ease_rear: f32,
    /// How much of a tyre's grip the rider steers by at most: near all of it the slip grows without
    /// giving more, and is not chased. Below 1.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub slip_share: f32,
    /// How much of what the ground has left for the rear wheel the engine may hold it back with,
    /// off the throttle: a touch of throttle takes off the rest.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub coast_share: f32,
    /// How far the nose may rise, over a bump or under full throttle, before the throttle is
    /// closed, and how far ahead the rider sees it coming.
    #[reflect(hint(unit = "rad"))]
    pub lift_rad: f32,
    #[reflect(hint(unit = "s"))]
    pub look_s: f32,
    /// The rider lets go of a vehicle that leans further than this, and, above `slow_mps`, of one
    /// whose rear slides further to the side.
    #[reflect(hint(unit = "rad"))]
    pub fallen_rad: f32,
    #[reflect(hint(unit = "rad"))]
    pub slide_rad: f32,
    /// A hit that changes the vehicle's speed by this throws the rider off.
    #[reflect(hint(unit = "m/s"))]
    pub thrown_mps: f32,
}

impl Default for LeanDesc {
    fn default() -> Self {
        Self {
            most_rad: 0.85,
            pace_rad_s: 6.0,
            rate_rad_s: 2.0,
            counter_mps2: 5.0,
            follow: 0.3,
            steady_s: 0.22,
            couple_share: 0.8,
            air_share: 0.1,
            slow_mps: 3.0,
            spare_lock: 0.4,
            grip_share: 0.92,
            turn_share: 0.95,
            keep_front: 0.1,
            keep_rear: 0.25,
            ease_rear: 0.75,
            slip_share: 0.8,
            coast_share: 0.5,
            lift_rad: 0.3,
            look_s: 0.4,
            fallen_rad: 1.2,
            slide_rad: 0.6,
            thrown_mps: 4.0,
        }
    }
}

/// The deepest lean and slide a rider can be asked to hold: a quarter turn has no tangent.
const DEEPEST_LEAN_RAD: f32 = 1.4;

impl LeanDesc {
    fn validate(&self) -> Result<(), VehicleError> {
        for (name, value) in [
            ("most_rad", self.most_rad),
            ("pace_rad_s", self.pace_rad_s),
            ("rate_rad_s", self.rate_rad_s),
            ("slow_mps", self.slow_mps),
            ("grip_share", self.grip_share),
            ("slip_share", self.slip_share),
            ("lift_rad", self.lift_rad),
            ("slide_rad", self.slide_rad),
            ("thrown_mps", self.thrown_mps),
        ] {
            positive(&format!("lean.{name}"), value)?;
        }
        for (name, value) in [
            ("counter_mps2", self.counter_mps2),
            ("steady_s", self.steady_s),
            ("look_s", self.look_s),
        ] {
            not_negative(&format!("lean.{name}"), value)?;
        }
        for (name, value) in [
            ("follow", self.follow),
            ("couple_share", self.couple_share),
            ("air_share", self.air_share),
            ("spare_lock", self.spare_lock),
            ("grip_share", self.grip_share),
            ("turn_share", self.turn_share),
            ("keep_front", self.keep_front),
            ("keep_rear", self.keep_rear),
            ("ease_rear", self.ease_rear),
            ("slip_share", self.slip_share),
            ("coast_share", self.coast_share),
        ] {
            unit(&format!("lean.{name}"), value)?;
        }
        if self.slip_share >= 1.0 {
            return invalid(format!(
                "lean.slip_share is {}; it must be below 1",
                self.slip_share
            ));
        }
        if self.fallen_rad <= self.most_rad || self.fallen_rad > DEEPEST_LEAN_RAD {
            return invalid(format!(
                "lean.fallen_rad is {}; it must be above lean.most_rad ({}) and at most \
                 {DEEPEST_LEAN_RAD}",
                self.fallen_rad, self.most_rad
            ));
        }
        Ok(())
    }
}

/// The part of a vehicle a damage component stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DamagePart")]
pub enum DamagePart {
    #[default]
    Engine,
    /// The wheel with this index, counted axle by axle, left before right.
    Wheel(u8),
    /// The tyre of the wheel with this index.
    Tyre(u8),
    Steering,
    Rotor,
    Hull,
    FuelTank,
}

/// One part that can be damaged, and what damage to it does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DamageComponentDesc")]
#[serde(default)]
pub struct DamageComponentDesc {
    pub name: String,
    pub part: DamagePart,
    pub max_health: f32,
    /// Impacts below this impulse do no damage.
    #[reflect(hint(unit = "N s"))]
    pub impulse_threshold: f32,
    /// Health lost per newton second of impulse above the threshold.
    pub damage_per_impulse: f32,
    /// Where it is, from the chassis' origin. A wheel and a tyre are at their hub with the
    /// suspension at its rest length, unless this says otherwise.
    pub position: Option<[f32; 3]>,
    /// How far from `position` an impact still damages it: all of it there, evenly less further
    /// away. 0 for every impact in full, wherever it is.
    #[reflect(hint(unit = "m"))]
    pub reach_m: f32,
    /// How much of the part's function is left at zero health: 0 none, 1 all. At 0, a burst tyre has
    /// no grip at all.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub function_at_zero: f32,
    /// What a kerb or a hard landing does to a wheel or a tyre, where its suspension runs into the
    /// bump stop. Without it, neither does anything.
    pub bump_stop: Option<BumpStopDamageDesc>,
}

/// What a suspension that runs into its bump stop does to its wheel or tyre: a share of
/// `max_health` that rises evenly between two speeds. A landing on level ground closes the
/// suspension as fast as the vehicle falls, 4.4 m/s from 1 m up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::BumpStopDamageDesc")]
#[serde(default)]
pub struct BumpStopDamageDesc {
    /// The most that does nothing.
    #[reflect(hint(unit = "m/s"))]
    pub harmless_mps: f32,
    /// The least that takes all of its health.
    #[reflect(hint(unit = "m/s"))]
    pub ruinous_mps: f32,
}

impl Default for BumpStopDamageDesc {
    fn default() -> Self {
        Self {
            harmless_mps: 5.5,
            ruinous_mps: 6.2,
        }
    }
}

impl BumpStopDamageDesc {
    /// The share of its health that a wheel loses.
    pub(crate) fn lost(&self, mps: f32) -> f32 {
        ((mps - self.harmless_mps) / (self.ruinous_mps - self.harmless_mps)).max(0.0)
    }
}

impl Default for DamageComponentDesc {
    fn default() -> Self {
        Self {
            name: String::new(),
            part: DamagePart::Engine,
            max_health: 100.0,
            impulse_threshold: 4_000.0,
            damage_per_impulse: 0.005,
            position: None,
            reach_m: 0.0,
            function_at_zero: 0.0,
            bump_stop: None,
        }
    }
}

/// Damage states (vehicles spec, What to build item 13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::DamageDesc")]
#[serde(default)]
pub struct DamageDesc {
    pub components: Vec<DamageComponentDesc>,
    /// True when a fuel tank at zero health sets the vehicle on fire.
    pub can_burn: bool,
    /// How long a burning vehicle takes to explode. 0 never explodes.
    #[reflect(hint(unit = "s"))]
    pub explode_after_s: f32,
    /// How far the steered wheels point to the side they were struck on once nothing of the
    /// steering is left, and in proportion before.
    #[reflect(hint(unit = "rad"))]
    pub misalign_rad: f32,
}

impl Default for DamageDesc {
    fn default() -> Self {
        Self {
            components: Vec::new(),
            can_burn: false,
            explode_after_s: 0.0,
            misalign_rad: 0.05,
        }
    }
}

/// What an occupant of a seat does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::SeatRole")]
pub enum SeatRole {
    Driver,
    #[default]
    Passenger,
}

/// One seat. Camera logic lives in gameplay; the description only carries the hint.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::SeatDesc")]
#[serde(default)]
pub struct SeatDesc {
    pub name: String,
    pub role: SeatRole,
    /// Where the occupant sits.
    pub position: [f32; 3],
    /// Where the occupant stands after getting out.
    pub exit_position: [f32; 3],
    /// Where a camera that follows this seat's occupant looks from, relative to the seat.
    pub camera_offset: [f32; 3],
}

/// Per-model fidelity LOD overrides (vehicles spec, Fidelity LOD). Without one, the
/// `vehicles.full_lod_distance_m` and `vehicles.reduced_lod_distance_m` settings apply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::LodDesc")]
#[serde(default)]
pub struct LodDesc {
    /// AI vehicles of this model within this distance run at full fidelity.
    pub full_distance_m: Option<f32>,
    /// AI vehicles of this model within this distance run at reduced fidelity.
    pub reduced_distance_m: Option<f32>,
    /// A vehicle is demoted this much farther out than it is promoted, so it does not flicker
    /// between two fidelities at a boundary.
    #[reflect(hint(unit = "m"))]
    pub hysteresis_m: f32,
}

impl Default for LodDesc {
    fn default() -> Self {
        Self {
            full_distance_m: None,
            reduced_distance_m: None,
            hysteresis_m: 10.0,
        }
    }
}

/// The description of one vehicle model. One asset per model; every vehicle spawned from it
/// shares it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::VehicleDesc")]
#[serde(default)]
pub struct VehicleDesc {
    pub name: String,
    pub class: VehicleClass,
    pub chassis: ChassisDesc,
    /// Axles, front first (the front is −Z).
    pub axles: Vec<AxleDesc>,
    /// `None` for a vehicle nothing powers (a gravity cart, a glider, a mount).
    pub engine: Option<EngineDesc>,
    /// `None` connects the engine straight to the wheels at a ratio of 1.
    pub gearbox: Option<GearboxDesc>,
    pub differentials: Vec<DiffDesc>,
    pub aero: AeroDesc,
    pub hull: Option<HullDesc>,
    pub rotor: Option<RotorDesc>,
    pub wings: Vec<WingSurfaceDesc>,
    pub assists: AssistDesc,
    pub lean: LeanDesc,
    pub damage: DamageDesc,
    pub seats: Vec<SeatDesc>,
    pub lod: LodDesc,
}

fn invalid<T>(text: String) -> Result<T, VehicleError> {
    Err(VehicleError::InvalidDesc(text))
}

/// Refuses a value at or below zero.
fn positive(path: &str, value: f32) -> Result<(), VehicleError> {
    if value > 0.0 {
        Ok(())
    } else {
        invalid(format!("{path} is {value}; it must be above 0"))
    }
}

/// Refuses a value below zero.
fn not_negative(path: &str, value: f32) -> Result<(), VehicleError> {
    if value >= 0.0 {
        Ok(())
    } else {
        invalid(format!("{path} is {value}; it must not be negative"))
    }
}

/// Refuses a value above `most`.
fn not_over(path: &str, value: f32, most: f32) -> Result<(), VehicleError> {
    if value <= most {
        Ok(())
    } else {
        invalid(format!("{path} is {value}; the most is {most}"))
    }
}

/// Refuses a value outside `[0, 1]`.
fn unit(path: &str, value: f32) -> Result<(), VehicleError> {
    if (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        invalid(format!("{path} is {value}; it must be from 0 to 1"))
    }
}

/// Refuses more than `max` of something.
fn at_most(path: &str, count: usize, max: usize) -> Result<(), VehicleError> {
    if count <= max {
        Ok(())
    } else {
        invalid(format!("{path} has {count} entries; the most is {max}"))
    }
}

/// Refuses a curve whose `x` values do not rise, or that is too long.
fn curve(path: &str, points: &[CurvePoint]) -> Result<(), VehicleError> {
    at_most(path, points.len(), MAX_CURVE_POINTS)?;
    for (index, pair) in points.windows(2).enumerate() {
        if pair[1].x <= pair[0].x {
            return invalid(format!(
                "{path}[{}].x is {}, not above the point before it ({}); a curve's x values rise",
                index + 1,
                pair[1].x,
                pair[0].x
            ));
        }
    }
    Ok(())
}

/// Walks a reflected value and reports the first number that is NaN or infinite, by path.
fn first_non_finite(value: &Value, path: &mut String) -> Option<String> {
    match value {
        Value::F32(v) if !v.is_finite() => Some(path.clone()),
        Value::F64(v) if !v.is_finite() => Some(path.clone()),
        Value::List(items) => items.iter().enumerate().find_map(|(index, item)| {
            let len = path.len();
            path.push_str(&format!("[{index}]"));
            let found = first_non_finite(item, path);
            path.truncate(len);
            found
        }),
        Value::Struct { fields, .. } => fields.iter().find_map(|(name, field)| {
            let len = path.len();
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(name);
            let found = first_non_finite(field, path);
            path.truncate(len);
            found
        }),
        Value::Enum { payload, .. } => first_non_finite(payload, path),
        _ => None,
    }
}

impl VehicleDesc {
    /// Parses a description from RON and validates it.
    pub fn from_ron(text: &str) -> Result<Self, VehicleError> {
        let desc: Self = euc_reflect::from_ron(text)
            .map_err(|err| VehicleError::InvalidDesc(err.to_string()))?;
        desc.validate()?;
        Ok(desc)
    }

    /// Writes the description as RON.
    pub fn to_ron(&self) -> Result<String, VehicleError> {
        euc_reflect::to_ron(self).map_err(|err| VehicleError::InvalidDesc(err.to_string()))
    }

    /// Reads a description from its cooked form, the `euc_reflect` binary of its value, and
    /// validates it.
    pub fn from_binary(bytes: &[u8]) -> Result<Self, VehicleError> {
        let value = euc_reflect::from_binary(bytes)
            .map_err(|err| VehicleError::InvalidDesc(err.to_string()))?;
        let desc =
            Self::from_value(&value).map_err(|err| VehicleError::InvalidDesc(err.to_string()))?;
        desc.validate()?;
        Ok(desc)
    }

    /// Writes the description in its cooked form. The bytes depend only on the description.
    pub fn to_binary(&self) -> Vec<u8> {
        euc_reflect::to_binary(&self.to_value())
    }

    /// How many wheels the description has, over every axle.
    pub fn wheel_count(&self) -> usize {
        self.axles.iter().map(AxleDesc::wheel_count).sum()
    }

    /// Checks that the description can be simulated: every number finite, every size and mass
    /// positive, every part its class needs present, every index in range. The error names the
    /// first field that is wrong. Loaders call it; nothing simulates a description it refused.
    pub fn validate(&self) -> Result<(), VehicleError> {
        if let Some(path) = first_non_finite(&self.to_value(), &mut String::new()) {
            return invalid(format!("{path} is not a finite number"));
        }
        if self.name.is_empty() {
            return invalid("name is empty".to_string());
        }

        positive("chassis.mass_kg", self.chassis.mass_kg)?;
        for (axis, value) in self.chassis.inertia.iter().enumerate() {
            positive(&format!("chassis.inertia[{axis}]"), *value)?;
        }
        for (axis, value) in self.chassis.half_extents_m.iter().enumerate() {
            positive(&format!("chassis.half_extents_m[{axis}]"), *value)?;
        }

        self.validate_axles()?;
        self.validate_drivetrain()?;

        not_negative("aero.drag_coefficient", self.aero.drag_coefficient)?;
        not_negative("aero.frontal_area_m2", self.aero.frontal_area_m2)?;
        curve("aero.lift_by_speed", &self.aero.lift_by_speed)?;

        self.validate_class_parts()?;
        self.validate_damage_and_seats()?;

        for (name, distance) in [
            ("lod.full_distance_m", self.lod.full_distance_m),
            ("lod.reduced_distance_m", self.lod.reduced_distance_m),
        ] {
            if let Some(distance) = distance {
                not_negative(name, distance)?;
            }
        }
        if let (Some(full), Some(reduced)) = (self.lod.full_distance_m, self.lod.reduced_distance_m)
            && reduced < full
        {
            return invalid(format!(
                "lod.reduced_distance_m is {reduced}, below lod.full_distance_m ({full})"
            ));
        }
        not_negative("lod.hysteresis_m", self.lod.hysteresis_m)
    }

    fn validate_axles(&self) -> Result<(), VehicleError> {
        at_most("axles", self.axles.len(), MAX_AXLES)?;
        if self.class.is_wheeled() && self.axles.is_empty() {
            return invalid(format!("class {:?} needs at least one axle", self.class));
        }
        if self.class.is_two_wheeler() {
            if self.axles.len() != 2 {
                return invalid(format!(
                    "class {:?} needs exactly two axles; there are {}",
                    self.class,
                    self.axles.len()
                ));
            }
            if let Some(index) = self.axles.iter().position(|axle| axle.half_track_m != 0.0) {
                return invalid(format!(
                    "axles[{index}].half_track_m is {}; class {:?} has single wheels (0)",
                    self.axles[index].half_track_m, self.class
                ));
            }
            let [front, rear] = [0, 1].map(|k| self.axles[k].position[2]);
            if front >= rear {
                return invalid(format!(
                    "axles[0].position[2] is {front}; class {:?} has its front wheel first, ahead of \
                     (below) axles[1].position[2] ({rear})",
                    self.class
                ));
            }
        }
        let mut drive_total = 0.0f32;
        for (index, axle) in self.axles.iter().enumerate() {
            let at = format!("axles[{index}]");
            not_negative(&format!("{at}.half_track_m"), axle.half_track_m)?;
            unit(&format!("{at}.drive_share"), axle.drive_share)?;
            drive_total += axle.drive_share;
            not_negative(&format!("{at}.brake_torque_nm"), axle.brake_torque_nm)?;
            not_negative(&format!("{at}.anti_roll_n_per_m"), axle.anti_roll_n_per_m)?;
            if axle.max_steer_rad.abs() >= core::f32::consts::FRAC_PI_2 {
                return invalid(format!(
                    "{at}.max_steer_rad is {}; it must be within a quarter turn",
                    axle.max_steer_rad
                ));
            }

            let wheel = &axle.wheel;
            positive(&format!("{at}.wheel.radius_m"), wheel.radius_m)?;
            positive(&format!("{at}.wheel.width_m"), wheel.width_m)?;
            positive(&format!("{at}.wheel.mass_kg"), wheel.mass_kg)?;
            positive(&format!("{at}.wheel.inertia"), wheel.inertia)?;
            let rim = wheel.rim_radius();
            if !(0.5 * wheel.radius_m..=wheel.radius_m).contains(&rim) {
                return invalid(format!(
                    "{at}.wheel.rim_radius_m is {rim}; it must be from half to all of radius_m ({})",
                    wheel.radius_m
                ));
            }
            not_negative(
                &format!("{at}.wheel.rim_rolling_resistance"),
                wheel.rim_rolling_resistance,
            )?;
            not_negative(
                &format!("{at}.wheel.runs_down_rad_s2"),
                wheel.runs_down_rad_s2,
            )?;

            let suspension = &wheel.suspension;
            let s = format!("{at}.wheel.suspension");
            positive(&format!("{s}.rest_length_m"), suspension.rest_length_m)?;
            positive(&format!("{s}.travel_m"), suspension.travel_m)?;
            if suspension.travel_m > suspension.rest_length_m {
                return invalid(format!(
                    "{s}.travel_m is {}, above rest_length_m ({})",
                    suspension.travel_m, suspension.rest_length_m
                ));
            }
            positive(&format!("{s}.spring_n_per_m"), suspension.spring_n_per_m)?;
            not_negative(&format!("{s}.progression"), suspension.progression)?;
            not_negative(&format!("{s}.bump_damping"), suspension.bump_damping)?;
            not_negative(&format!("{s}.rebound_damping"), suspension.rebound_damping)?;
            not_negative(
                &format!("{s}.bump_stop_n_per_m"),
                suspension.bump_stop_n_per_m,
            )?;

            let tyre = &wheel.tyre;
            let t = format!("{at}.wheel.tyre");
            positive(
                &format!("{t}.longitudinal_stiffness"),
                tyre.longitudinal_stiffness,
            )?;
            positive(
                &format!("{t}.cornering_stiffness"),
                tyre.cornering_stiffness,
            )?;
            positive(&format!("{t}.peak_mu"), tyre.peak_mu)?;
            unit(&format!("{t}.load_sensitivity"), tyre.load_sensitivity)?;
            positive(&format!("{t}.nominal_load_n"), tyre.nominal_load_n)?;
            not_negative(
                &format!("{t}.relaxation_length_m"),
                tyre.relaxation_length_m,
            )?;
            not_negative(&format!("{t}.rolling_resistance"), tyre.rolling_resistance)?;
            not_negative(&format!("{t}.pneumatic_trail_m"), tyre.pneumatic_trail_m)?;
            let magic = &tyre.magic_formula;
            let m = format!("{t}.magic_formula");
            for (name, value, min, max) in [
                ("longitudinal_shape", magic.longitudinal_shape, 1.0, 2.0),
                ("lateral_shape", magic.lateral_shape, 1.0, 2.0),
                (
                    "longitudinal_curvature",
                    magic.longitudinal_curvature,
                    -10.0,
                    1.0,
                ),
                ("lateral_curvature", magic.lateral_curvature, -10.0, 1.0),
            ] {
                if !(min..=max).contains(&value) {
                    return invalid(format!(
                        "{m}.{name} is {value}; it must be from {min} to {max}"
                    ));
                }
            }
        }
        // The shares are authored decimals: a third each over three axles does not add up to 1
        // exactly.
        let driven = drive_total > 0.0;
        if driven && (drive_total - 1.0).abs() > 1e-3 {
            return invalid(format!(
                "the axles' drive_share values add up to {drive_total}; they must add up to 1, \
                 or all be 0"
            ));
        }
        if driven && self.engine.is_none() {
            return invalid("an axle has a drive_share but there is no engine".to_string());
        }
        Ok(())
    }

    fn validate_drivetrain(&self) -> Result<(), VehicleError> {
        if let Some(engine) = &self.engine {
            if engine.torque_curve.is_empty() {
                return invalid("engine.torque_curve is empty".to_string());
            }
            curve("engine.torque_curve", &engine.torque_curve)?;
            if let Some(index) = engine.torque_curve.iter().position(|point| point.x < 0.0) {
                return invalid(format!(
                    "engine.torque_curve[{index}].x is {}; engine speed is not negative",
                    engine.torque_curve[index].x
                ));
            }
            not_negative("engine.idle_rpm", engine.idle_rpm)?;
            positive("engine.redline_rpm", engine.redline_rpm)?;
            if engine.redline_rpm <= engine.idle_rpm {
                return invalid(format!(
                    "engine.redline_rpm is {}, not above idle_rpm ({})",
                    engine.redline_rpm, engine.idle_rpm
                ));
            }
            positive("engine.inertia", engine.inertia)?;
            not_negative("engine.engine_brake_nm", engine.engine_brake_nm)?;
        }
        if let Some(gearbox) = &self.gearbox {
            if self.engine.is_none() {
                return invalid("there is a gearbox but no engine".to_string());
            }
            if gearbox.ratios.is_empty() {
                return invalid("gearbox.ratios is empty".to_string());
            }
            // Gears are numbered in an `i8` on the wire.
            at_most("gearbox.ratios", gearbox.ratios.len(), 32)?;
            for (index, ratio) in gearbox.ratios.iter().enumerate() {
                positive(&format!("gearbox.ratios[{index}]"), *ratio)?;
            }
            not_negative("gearbox.reverse_ratio", gearbox.reverse_ratio)?;
            positive("gearbox.final_drive", gearbox.final_drive)?;
            not_negative("gearbox.shift_time_s", gearbox.shift_time_s)?;
            not_negative("gearbox.clutch_torque_nm", gearbox.clutch_torque_nm)?;
            not_negative("gearbox.downshift_rpm", gearbox.downshift_rpm)?;
            positive("gearbox.shift_gap", gearbox.shift_gap)?;
            if gearbox.shift_gap <= 1.0 {
                return invalid(format!(
                    "gearbox.shift_gap is {}, not above 1; an automatic would hunt between gears",
                    gearbox.shift_gap
                ));
            }
            if gearbox.automatic && gearbox.upshift_rpm <= gearbox.downshift_rpm {
                return invalid(format!(
                    "gearbox.upshift_rpm is {}, not above downshift_rpm ({}); an automatic would \
                     hunt between gears",
                    gearbox.upshift_rpm, gearbox.downshift_rpm
                ));
            }
        }
        // One per axle and one centre: more cannot be told apart.
        at_most(
            "differentials",
            self.differentials.len(),
            self.axles.len() + 1,
        )?;
        let mut seen_centre = false;
        let mut seen_axle = [false; MAX_AXLES];
        for (index, diff) in self.differentials.iter().enumerate() {
            let at = format!("differentials[{index}]");
            match diff.location {
                DiffLocation::Centre => {
                    if seen_centre {
                        return invalid(format!("{at} is a second centre differential"));
                    }
                    seen_centre = true;
                }
                DiffLocation::Axle(axle) => {
                    let axle = usize::from(axle);
                    let Some(desc) = self.axles.get(axle) else {
                        return invalid(format!(
                            "{at}.location names axle {axle}; there are {}",
                            self.axles.len()
                        ));
                    };
                    if desc.wheel_count() != 2 {
                        return invalid(format!(
                            "{at}.location names axle {axle}, which has a single wheel"
                        ));
                    }
                    if seen_axle[axle] {
                        return invalid(format!("{at} is a second differential on axle {axle}"));
                    }
                    seen_axle[axle] = true;
                }
            }
            not_negative(&format!("{at}.preload_nm"), diff.preload_nm)?;
            unit(&format!("{at}.lock_ratio"), diff.lock_ratio)?;
        }
        Ok(())
    }

    fn validate_class_parts(&self) -> Result<(), VehicleError> {
        match (&self.hull, self.class) {
            (None, VehicleClass::Boat) => return invalid("class Boat needs a hull".to_string()),
            (Some(hull), _) => {
                if hull.buoyancy_points.is_empty() {
                    return invalid("hull.buoyancy_points is empty".to_string());
                }
                at_most(
                    "hull.buoyancy_points",
                    hull.buoyancy_points.len(),
                    MAX_BUOYANCY_POINTS,
                )?;
                for (index, point) in hull.buoyancy_points.iter().enumerate() {
                    let at = format!("hull.buoyancy_points[{index}]");
                    let (volume, height) = (point.volume_m3, point.height_m);
                    positive(&format!("{at}.volume_m3"), volume)?;
                    not_over(&format!("{at}.volume_m3"), volume, MAX_POINT_M3)?;
                    positive(&format!("{at}.height_m"), height)?;
                    not_over(&format!("{at}.height_m"), height, MAX_HULL_M)?;
                    for v in point.position {
                        not_over(&format!("{at}.position"), v.abs(), MAX_HULL_M)?;
                    }
                }
                for v in hull.propeller_position {
                    not_over("hull.propeller_position", v.abs(), MAX_HULL_M)?;
                }
                not_negative("hull.linear_drag", hull.linear_drag)?;
                not_negative("hull.quadratic_drag", hull.quadratic_drag)?;
                not_negative("hull.side_drag", hull.side_drag)?;
                not_negative("hull.heave_drag", hull.heave_drag)?;
                not_negative("hull.astern_share", hull.astern_share)?;
                not_negative("hull.rudder_area_m2", hull.rudder_area_m2)?;
                not_negative("hull.planing_speed_mps", hull.planing_speed_mps)?;
                not_negative("hull.planing_lift", hull.planing_lift)?;
                not_negative("hull.max_thrust_n", hull.max_thrust_n)?;
            }
            (None, _) => {}
        }
        match (&self.rotor, self.class) {
            (None, VehicleClass::Helicopter) => {
                return invalid("class Helicopter needs a rotor".to_string())
            }
            (Some(rotor), _) => {
                positive("rotor.radius_m", rotor.radius_m)?;
                positive("rotor.max_thrust_n", rotor.max_thrust_n)?;
                not_negative("rotor.cyclic_torque_nm", rotor.cyclic_torque_nm)?;
                not_negative("rotor.tail_torque_nm", rotor.tail_torque_nm)?;
                positive("rotor.ground_effect_height_m", rotor.ground_effect_height_m)?;
                positive("rotor.nominal_rpm", rotor.nominal_rpm)?;
            }
            (None, _) => {}
        }
        if self.class == VehicleClass::FixedWing && self.wings.is_empty() {
            return invalid("class FixedWing needs at least one wing surface".to_string());
        }
        at_most("wings", self.wings.len(), MAX_WING_SURFACES)?;
        for (index, wing) in self.wings.iter().enumerate() {
            let at = format!("wings[{index}]");
            positive(&format!("{at}.area_m2"), wing.area_m2)?;
            if wing.normal.iter().map(|v| v * v).sum::<f32>() <= 1e-12 {
                return invalid(format!("{at}.normal has no length"));
            }
            if wing.lift_curve.is_empty() {
                return invalid(format!("{at}.lift_curve is empty"));
            }
            curve(&format!("{at}.lift_curve"), &wing.lift_curve)?;
            curve(&format!("{at}.drag_curve"), &wing.drag_curve)?;
        }
        not_negative("assists.target_slip_ratio", self.assists.target_slip_ratio)?;
        not_negative(
            "assists.stability_slip_rad",
            self.assists.stability_slip_rad,
        )?;
        not_negative("assists.stability_gain", self.assists.stability_gain)?;
        not_negative(
            "assists.stability_yaw_rad_s",
            self.assists.stability_yaw_rad_s,
        )?;
        not_negative(
            "assists.stability_yaw_gain",
            self.assists.stability_yaw_gain,
        )?;
        unit("assists.balance", self.assists.balance)?;
        self.lean.validate()
    }

    fn validate_damage_and_seats(&self) -> Result<(), VehicleError> {
        at_most(
            "damage.components",
            self.damage.components.len(),
            MAX_DAMAGE_COMPONENTS,
        )?;
        let wheels = self.wheel_count();
        for (index, component) in self.damage.components.iter().enumerate() {
            let at = format!("damage.components[{index}]");
            if component.name.is_empty() {
                return invalid(format!("{at}.name is empty"));
            }
            if self.damage.components[..index]
                .iter()
                .any(|earlier| earlier.name == component.name)
            {
                return invalid(format!(
                    "{at}.name is {:?}, which an earlier component has",
                    component.name
                ));
            }
            match component.part {
                DamagePart::Wheel(wheel) | DamagePart::Tyre(wheel)
                    if usize::from(wheel) >= wheels =>
                {
                    return invalid(format!("{at}.part names wheel {wheel}; there are {wheels}"));
                }
                DamagePart::Engine if self.engine.is_none() => {
                    return invalid(format!("{at}.part is Engine but there is no engine"));
                }
                DamagePart::Rotor if self.rotor.is_none() => {
                    return invalid(format!("{at}.part is Rotor but there is no rotor"));
                }
                DamagePart::Hull if self.hull.is_none() => {
                    return invalid(format!("{at}.part is Hull but there is no hull"));
                }
                _ => {}
            }
            positive(&format!("{at}.max_health"), component.max_health)?;
            not_negative(
                &format!("{at}.impulse_threshold"),
                component.impulse_threshold,
            )?;
            not_negative(
                &format!("{at}.damage_per_impulse"),
                component.damage_per_impulse,
            )?;
            not_negative(&format!("{at}.reach_m"), component.reach_m)?;
            let placed = matches!(component.part, DamagePart::Wheel(_) | DamagePart::Tyre(_));
            if component.reach_m > 0.0 && component.position.is_none() && !placed {
                return invalid(format!("{at}.reach_m needs a position to reach from"));
            }
            unit(
                &format!("{at}.function_at_zero"),
                component.function_at_zero,
            )?;
            if let Some(stop) = &component.bump_stop {
                if !placed {
                    return invalid(format!("{at}.bump_stop is for a wheel or a tyre"));
                }
                not_negative(&format!("{at}.bump_stop.harmless_mps"), stop.harmless_mps)?;
                positive(&format!("{at}.bump_stop.ruinous_mps"), stop.ruinous_mps)?;
                if stop.ruinous_mps <= stop.harmless_mps {
                    return invalid(format!(
                        "{at}.bump_stop.ruinous_mps must be more than harmless_mps"
                    ));
                }
            }
        }
        not_negative("damage.explode_after_s", self.damage.explode_after_s)?;
        not_negative("damage.misalign_rad", self.damage.misalign_rad)?;
        if self.damage.misalign_rad >= core::f32::consts::FRAC_PI_4 {
            return invalid(format!(
                "damage.misalign_rad is {}; it must be less than an eighth of a turn",
                self.damage.misalign_rad
            ));
        }

        at_most("seats", self.seats.len(), MAX_SEATS)?;
        let drivers = self
            .seats
            .iter()
            .filter(|seat| seat.role == SeatRole::Driver)
            .count();
        if drivers > 1 {
            return invalid(format!(
                "{drivers} seats have the Driver role; at most one may"
            ));
        }
        Ok(())
    }
}
