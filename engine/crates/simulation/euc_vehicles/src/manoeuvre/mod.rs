//! Standard manoeuvres, driven in a world of their own, for whoever tunes a description: an agent
//! through `vehicles_run_manoeuvre`. The driver and the ground are the ones the handling tests
//! judge the example vehicles with.

#[allow(
    dead_code,
    reason = "the handling tests, which share the file, use the rest"
)]
mod rig;

use euc_vehicles::{
    capabilities, DamageEffects, TyreModelKind, VehicleCapabilities, VehicleDesc, VehicleError,
    VehicleInput, VehicleModel,
};

use rig::{Ground, Line, Rig, Sample, Setup, DT, G};

/// The most points of a [`Run::trajectory`].
pub(crate) const MOST_POINTS: usize = 200;
/// A vehicle whose origin stands higher over the ground than this, or as far under it, is not
/// driven.
const HIGHEST_M: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Manoeuvre {
    /// From rest at full throttle, for 30 s.
    Launch,
    /// From a speed to rest with the brake fully down.
    Brake,
    /// Round a circle, faster and faster until it cannot be held.
    Skidpad,
    /// One steer in one tick, held.
    StepSteer,
    /// Ten cones.
    Slalom,
    /// Round a circle with a slowly rising speed, for the understeer and the body roll.
    Circle,
}

impl Manoeuvre {
    pub const ALL: [Self; 6] = [
        Self::Launch,
        Self::Brake,
        Self::Skidpad,
        Self::StepSteer,
        Self::Slalom,
        Self::Circle,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Brake => "brake_100_0",
            Self::Skidpad => "skidpad",
            Self::StepSteer => "step_steer",
            Self::Slalom => "slalom",
            Self::Circle => "circle",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }
}

/// How a manoeuvre is driven, whichever vehicle drives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Course {
    pub manoeuvre: Manoeuvre,
    /// The ground's, 1 on a dry road.
    pub grip: f32,
    /// Not used by [`Manoeuvre::Launch`], [`Manoeuvre::Skidpad`] and [`Manoeuvre::Circle`], which
    /// find theirs.
    pub speed_mps: f32,
    /// Of the circle of [`Manoeuvre::Skidpad`] and [`Manoeuvre::Circle`].
    pub radius_m: f32,
}

impl Course {
    /// What suits this vehicle, where a speed or a radius is not asked for.
    pub fn suited(
        manoeuvre: Manoeuvre,
        grip: f32,
        speed_mps: Option<f32>,
        radius_m: Option<f32>,
        vehicle: &Drivable,
    ) -> Self {
        let usual = |driven: f32, pushed: f32| {
            if vehicle.desc.engine.is_some() {
                (driven / 3.6).min(0.8 * vehicle.can.max_speed_mps)
            } else {
                pushed / 3.6
            }
        };
        let speed = match manoeuvre {
            Manoeuvre::Brake => usual(100.0, 40.0),
            Manoeuvre::Slalom => usual(60.0, 30.0),
            _ => usual(80.0, 30.0),
        };
        // For a car some 40 m to find its grip on, and 60 m to be settled on.
        let tightest = vehicle.can.min_turn_radius_m.unwrap_or(6.0);
        let times = if manoeuvre == Manoeuvre::Skidpad {
            9.0
        } else {
            13.5
        };
        Self {
            manoeuvre,
            grip,
            speed_mps: speed_mps.unwrap_or(speed.max(2.0)),
            radius_m: radius_m.unwrap_or((times * tightest).round().clamp(8.0, 150.0)),
        }
    }
}

/// A description that the driver can drive.
#[derive(Clone, Debug)]
pub(crate) struct Drivable {
    desc: VehicleDesc,
    can: VehicleCapabilities,
}

impl Drivable {
    /// Refuses what the driver cannot: he steers with the first of two or more axles, on wheels
    /// that stand side by side or with a rider who balances it.
    pub fn new(desc: VehicleDesc) -> Result<Self, VehicleError> {
        let model = VehicleModel::new(desc)?;
        let desc = VehicleDesc::clone(model.desc());
        let refuse = |why: &str| {
            Err(VehicleError::InvalidDesc(format!(
                "no manoeuvre can be driven with it: {why}"
            )))
        };
        let [front, rear, ..] = desc.axles.as_slice() else {
            return refuse("it has fewer than two axles");
        };
        if desc.axles.iter().all(|axle| axle.wheel_count() == 1)
            && !(desc.class.is_two_wheeler() && desc.assists.balance > 0.0)
        {
            return refuse("nothing balances it (assists.balance, class)");
        }
        if front.max_steer_rad <= 0.0 {
            return refuse("its first axle does not steer (axles[0].max_steer_rad)");
        }
        if rear.position[2] <= front.position[2] {
            return refuse("its first axle is not in front of its second (axles[].position[2])");
        }
        let height = rig::ride_height(&desc);
        if height.is_nan() || height.abs() > HIGHEST_M {
            return refuse(&format!(
                "on its springs it would stand {height} m over the ground (axles[0].position[1], \
                 axles[0].wheel.suspension, chassis.mass_kg)"
            ));
        }
        let can = capabilities(&model, &DamageEffects::default(), 1.0);
        Ok(Self { desc, can })
    }

    fn leans(&self) -> bool {
        self.desc.class.is_two_wheeler()
    }

    pub fn has_engine(&self) -> bool {
        self.desc.engine.is_some()
    }
}

/// One point of the way it went. Right, ahead and a turn to the right are positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point {
    pub t_s: f32,
    pub right_m: f32,
    pub ahead_m: f32,
    pub heading_deg: f32,
    pub speed_kmh: f32,
    pub along_g: f32,
    pub across_g: f32,
}

/// What came of a manoeuvre.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// Each by its name, in one order for a manoeuvre. Not finite where it never came about, as the
    /// time to a speed that was not reached.
    pub metrics: Vec<(&'static str, f32)>,
    pub rolled_over: bool,
    /// At most [`MOST_POINTS`], evenly spread.
    pub trajectory: Vec<Point>,
}

fn ticks(seconds: f32) -> usize {
    (seconds / DT).round() as usize
}

fn mean(samples: &[Sample], of: impl Fn(&Sample) -> f32) -> f32 {
    samples.iter().map(of).sum::<f32>() / samples.len().max(1) as f32
}

/// The greatest, and at least 0; not finite of no samples.
fn most(samples: &[Sample], of: impl Fn(&Sample) -> f32) -> f32 {
    if samples.is_empty() {
        return f32::NAN;
    }
    samples.iter().map(of).fold(0.0, f32::max)
}

/// The slope of the best line through points; not finite through fewer than two.
fn slope(points: &[(f32, f32)]) -> f32 {
    let n = points.len() as f32;
    let (mx, my) = (
        points.iter().map(|p| p.0).sum::<f32>() / n,
        points.iter().map(|p| p.1).sum::<f32>() / n,
    );
    let over: f32 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    over / points.iter().map(|p| (p.0 - mx).powi(2)).sum::<f32>()
}

/// Drives a manoeuvre. The same arguments give the same run. Every loop here ends
/// after a fixed time: a run is at most 71 s of driving, and the step steer 17 of 6 s. It ends
/// before that once the vehicle lies on its side, has left the ground or comes near the end of the
/// world, and what would have come about later is not finite then.
/// A vehicle without an engine is pushed to hold its speed.
pub(crate) fn run(vehicle: &Drivable, course: &Course) -> Run {
    let (rig, metrics) = match course.manoeuvre {
        Manoeuvre::Launch => launch(vehicle, course),
        Manoeuvre::Brake => brake(vehicle, course),
        Manoeuvre::Skidpad => skidpad(vehicle, course),
        Manoeuvre::StepSteer => step_steer(vehicle, course),
        Manoeuvre::Slalom => slalom(vehicle, course),
        Manoeuvre::Circle => circle(vehicle, course),
    };
    let samples = &rig.samples;
    Run {
        metrics,
        rolled_over: samples.iter().any(Sample::on_its_side),
        trajectory: samples
            .iter()
            .step_by(samples.len().div_ceil(MOST_POINTS).max(1))
            .map(|s| Point {
                t_s: s.t,
                right_m: s.right_m,
                ahead_m: s.ahead_m,
                heading_deg: s.heading.to_degrees(),
                speed_kmh: s.speed * 3.6,
                along_g: s.along / G,
                across_g: s.across / G,
            })
            .collect(),
    }
}

fn rig(vehicle: &Drivable, course: &Course, speed: f32, length: f32) -> Rig {
    let setup = Setup {
        grip: course.grip,
        // Round a circle, and some way off it.
        right_m: (2.0 * course.radius_m + 50.0).max(250.0),
        behind_m: (course.radius_m + 50.0).max(150.0),
        gives_up: true,
        ..Setup::new(TyreModelKind::default(), Ground::Slabs)
    };
    Rig::new(&vehicle.desc, setup, speed, length, 0.0)
}

type Metrics = Vec<(&'static str, f32)>;

fn launch(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    const FOR_S: f32 = 30.0;
    let mut rig = rig(vehicle, course, 0.0, 3800.0);
    for _ in 0..ticks(1.0) {
        if !rig.is_over() {
            rig.step(VehicleInput::default());
        }
    }
    let from = rig.samples.len();
    let start = rig.now().ahead_m;
    for _ in 0..ticks(FOR_S) {
        if rig.is_over() {
            break;
        }
        let input = VehicleInput {
            steer: rig.follow(Line::Straight),
            throttle: 1.0,
            ..VehicleInput::default()
        };
        rig.step(input);
    }
    let after = &rig.samples[from..];
    let when = |reached: &dyn Fn(&Sample) -> bool| {
        after
            .iter()
            .position(reached)
            .map_or(f32::NAN, |tick| (tick + 1) as f32 * DT)
    };
    let metrics = vec![
        ("to_50_kmh_s", when(&|s| s.speed >= 50.0 / 3.6)),
        ("to_100_kmh_s", when(&|s| s.speed >= 100.0 / 3.6)),
        ("to_400_m_s", when(&|s| s.ahead_m - start >= 400.0)),
        ("fastest_kmh", most(after, |s| s.speed) * 3.6),
        ("greatest_accel_g", most(after, |s| s.along) / G),
        (
            "greatest_wheel_slip",
            most(after, |s| s.slip.iter().copied().fold(0.0, f32::max)),
        ),
    ];
    (rig, metrics)
}

fn brake(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    let speed = course.speed_mps;
    let mut rig = rig(vehicle, course, speed, 15.0 * speed);
    rig.cruise(Line::Straight, speed, 3.0);
    let start = rig.now();
    let from = rig.samples.len();
    for _ in 0..ticks(40.0) {
        if rig.is_over() {
            break;
        }
        let input = VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        };
        if rig.step(input).speed < 0.1 {
            break;
        }
    }
    let (end, after) = (rig.now(), &rig.samples[from..]);
    let stopped = end.speed < 0.1 && !rig.is_over();
    let or_never = |value: f32| if stopped { value } else { f32::NAN };
    let way = (end.ahead_m - start.ahead_m).hypot(end.right_m - start.right_m);
    let took = after.len() as f32 * DT;
    let metrics = vec![
        ("from_kmh", start.speed * 3.6),
        ("stopping_m", or_never(way)),
        ("stopping_s", or_never(took)),
        (
            "mean_decel_g",
            or_never((start.speed - end.speed) / took / G),
        ),
        (
            "greatest_way_sideways_m",
            most(after, |s| (s.right_m - start.right_m).abs()),
        ),
        // Of the wheels a sample holds, while it is fast enough to tell.
        (
            "greatest_wheel_slip",
            most(after, |s| {
                let locked = s.slip.iter().map(|slip| -slip).fold(0.0, f32::max);
                if s.speed > 3.0 {
                    locked
                } else {
                    0.0
                }
            }),
        ),
    ];
    (rig, metrics)
}

fn skidpad(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    let radius = course.radius_m;
    let line = Line::Circle(radius);
    let mut speed = (0.6 * course.grip.min(1.0) * G * radius).sqrt();
    let mut rig = rig(vehicle, course, speed, 2.0 * radius);
    rig.cruise(line, speed, 8.0);
    let from = rig.samples.len();
    let mut left_at = f32::NAN;
    while rig.samples.len() < from + ticks(60.0) && !rig.is_over() {
        rig.cruise(line, speed, DT * 1.5);
        speed += 0.25 * DT;
        let now = rig.now();
        if ((now.right_m - radius).hypot(now.ahead_m) - radius).abs() > 1.0 {
            left_at = now.speed * 3.6;
            break;
        }
    }
    let after = &rig.samples[from..];
    let best = after
        .windows(60)
        .map(|second| mean(second, |s| s.across) / G)
        .fold(f32::NAN, f32::max);
    let metrics = vec![
        ("radius_m", radius),
        ("greatest_lateral_g", best),
        ("left_the_circle_at_kmh", left_at),
        (
            "greatest_sideslip_deg",
            most(after, |s| s.sideslip.abs()).to_degrees(),
        ),
        (
            "greatest_roll_deg",
            most(after, |s| s.roll.abs()).to_degrees(),
        ),
    ];
    (rig, metrics)
}

fn circle(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    let (radius, grip) = (course.radius_m, course.grip.min(1.0));
    let line = Line::Circle(radius);
    let speed_at = |g: f32| (g * G * radius).sqrt();
    let mut wanted = 0.06 * grip;
    let mut rig = rig(vehicle, course, speed_at(wanted), 2.0 * radius);
    rig.cruise(line, speed_at(wanted), 6.0);
    let from = rig.samples.len();
    // A steady rise, slow enough that the vehicle is settled throughout.
    while wanted < 0.5 * grip && !rig.is_over() {
        rig.cruise(line, speed_at(wanted), DT * 1.5);
        wanted += 0.02 * grip * DT;
    }
    // Over half a second each, so the driver's hands do not count.
    let points = |of: fn(&Sample) -> f32| -> Vec<(f32, f32)> {
        rig.samples[from..]
            .chunks(30)
            .map(|part| {
                (
                    mean(part, |s| s.speed * s.yaw_rate) / G,
                    mean(part, of).to_degrees(),
                )
            })
            .filter(|(g, _)| (0.1 * grip..0.4 * grip).contains(g))
            .collect()
    };
    let slope_of = |of: fn(&Sample) -> f32| {
        // A two-wheeler steers by how it leans, and leans by how it turns: neither tells how it is
        // balanced or sprung.
        if rig.is_over() || vehicle.leans() {
            f32::NAN
        } else {
            slope(&points(of))
        }
    };
    let (understeer, roll) = (slope_of(|s| s.road_angle), slope_of(|s| s.roll));
    let steer = if rig.is_over() {
        f32::NAN
    } else {
        rig.now().steer
    };
    let metrics = vec![
        ("radius_m", radius),
        ("understeer_deg_per_g", understeer),
        ("roll_deg_per_g", roll),
        ("steer_at_the_end", steer),
    ];
    (rig, metrics)
}

/// Settled at a speed, then this steer in one tick, held with the speed.
fn steered(vehicle: &Drivable, course: &Course, steer: f32) -> (Rig, usize) {
    let speed = course.speed_mps;
    let mut rig = rig(vehicle, course, speed, 10.0 * speed);
    rig.cruise(Line::Straight, speed, 2.0);
    let from = rig.samples.len();
    for _ in 0..ticks(4.0) {
        if rig.is_over() {
            break;
        }
        let mut input = VehicleInput {
            steer,
            ..VehicleInput::default()
        };
        rig.hold(&mut input, speed);
        rig.step(input);
    }
    (rig, from)
}

fn step_steer(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    let wanted = 0.4 * course.grip.min(1.0);
    let settled = |rig: &Rig| {
        // One that tips is steered too much.
        if rig.is_over() {
            return (f32::INFINITY, f32::INFINITY);
        }
        let end = &rig.samples[rig.samples.len() - 30..];
        (
            mean(end, |s| s.speed * s.yaw_rate) / G,
            mean(end, |s| s.yaw_rate),
        )
    };
    let holds = |steer: f32| settled(&steered(vehicle, course, steer).0).0 >= wanted;
    // The steer that settles at that much across, from below: with far more it may slide or tip.
    let (mut low, mut high) = (0.0f32, 1.0 / 64.0);
    while high < 1.0 && !holds(high) {
        (low, high) = (high, 2.0 * high);
    }
    for _ in 0..9 {
        let middle = 0.5 * (low + high);
        if holds(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    let steer = 0.5 * (low + high);
    let (rig, from) = steered(vehicle, course, steer);
    let (across, yaw_rate) = settled(&rig);
    // One that no steer turns so does not settle at anything.
    let settles = (across / wanted - 1.0).abs() < 0.1;
    let or_never = |value: f32| if settles { value } else { f32::NAN };
    let after = &rig.samples[from..];
    let to_90 = after
        .windows(2)
        .position(|pair| pair[1].yaw_rate >= 0.9 * yaw_rate)
        .map_or(f32::NAN, |tick| {
            // Between the two ticks where it passes: a tick is a tenth of what is measured.
            let [was, is] = [after[tick].yaw_rate, after[tick + 1].yaw_rate];
            (tick as f32 + 1.0 + (0.9 * yaw_rate - was) / (is - was)) * DT
        });
    let still = after
        .iter()
        .rposition(|s| (s.yaw_rate / yaw_rate - 1.0).abs() > 0.05)
        .map_or(0.0, |tick| (tick + 2) as f32 * DT);
    let metrics = vec![
        ("speed_kmh", course.speed_mps * 3.6),
        ("steer", steer),
        ("settled_lateral_g", across),
        ("to_90_percent_of_yaw_rate_s", or_never(to_90)),
        (
            "yaw_overshoot_percent",
            or_never(100.0 * (most(after, |s| s.yaw_rate) / yaw_rate - 1.0)),
        ),
        ("settled_after_s", or_never(still)),
    ];
    (rig, metrics)
}

fn slalom(vehicle: &Drivable, course: &Course) -> (Rig, Metrics) {
    const CONES: usize = 10;
    /// Looking ahead, the driver cuts every corner: he aims this much wider than he has to be.
    const WIDER_M: f32 = 0.3;
    let speed = course.speed_mps;
    // A little over a second from cone to cone, and room beside each for half the vehicle.
    let spacing = 1.08 * speed;
    let half = vehicle.desc.chassis.half_extents_m[0];
    let wide = half + 0.2;
    let first = speed * 3.0 + 1.5 * spacing;
    let line = Line::Slalom {
        from: first,
        spacing,
        wide: wide + WIDER_M,
        cones: CONES,
    };
    let last = first + (CONES - 1) as f32 * spacing;
    let mut rig = rig(vehicle, course, speed, last + 3.0 * speed);
    while rig.now().ahead_m < last && rig.samples.len() < ticks(60.0) && !rig.is_over() {
        rig.cruise(line, speed, DT * 1.5);
    }
    for _ in 0..ticks(3.0) {
        rig.cruise(line, speed, DT * 1.5);
    }
    let samples = &rig.samples;
    let (mut cleared, mut nearest) = (0, f32::INFINITY);
    for cone in 0..CONES {
        let side = if cone % 2 == 0 { 1.0 } else { -1.0 };
        let ahead = first + cone as f32 * spacing;
        if let Some(past) = samples.iter().find(|s| s.ahead_m >= ahead) {
            let beside = past.right_m * side;
            nearest = nearest.min(beside);
            cleared += usize::from(beside > half);
        }
    }
    let metrics = vec![
        ("speed_kmh", speed * 3.6),
        ("cone_spacing_m", spacing),
        ("cones_cleared_of_10", cleared as f32),
        ("nearest_pass_m", nearest),
        (
            "slowest_kmh",
            samples.iter().map(|s| s.speed).fold(speed, f32::min) * 3.6,
        ),
        ("greatest_steer", most(samples, |s| s.steer.abs())),
        ("greatest_lateral_g", most(samples, |s| s.across.abs()) / G),
        (
            "greatest_sideslip_deg",
            most(samples, |s| s.sideslip.abs()).to_degrees(),
        ),
    ];
    (rig, metrics)
}

#[cfg(test)]
mod tests {
    use euc_reflect::{FromReflect, Reflect, Value};

    use super::*;
    use crate::{examples, predict_vehicle};

    fn drive(manoeuvre: Manoeuvre, desc: VehicleDesc, grip: f32) -> (Course, Run) {
        let vehicle = Drivable::new(desc).unwrap();
        let course = Course::suited(manoeuvre, grip, None, None, &vehicle);
        (course, run(&vehicle, &course))
    }

    fn metric(run: &Run, name: &str) -> f32 {
        run.metrics.iter().find(|m| m.0 == name).unwrap().1
    }

    /// What the handling tests find of the same car on their own drives.
    #[test]
    fn the_car_does_as_the_handling_tests_say() {
        let of = |manoeuvre| drive(manoeuvre, examples::car().unwrap(), 1.0).1;
        for (manoeuvre, name, least, most) in [
            (Manoeuvre::Launch, "to_100_kmh_s", 7.1, 7.9),
            (Manoeuvre::Brake, "stopping_m", 38.0, 42.0),
            (Manoeuvre::Skidpad, "greatest_lateral_g", 0.88, 0.98),
            (Manoeuvre::Circle, "understeer_deg_per_g", 1.8, 2.2),
            (
                Manoeuvre::StepSteer,
                "to_90_percent_of_yaw_rate_s",
                0.0,
                0.35,
            ),
            (Manoeuvre::Slalom, "cones_cleared_of_10", 10.0, 10.0),
        ] {
            let run = of(manoeuvre);
            println!("{manoeuvre:?} {:?}", run.metrics);
            let value = metric(&run, name);
            assert!((least..=most).contains(&value), "{name}: {value}");
            assert!(!run.rolled_over, "{manoeuvre:?}");
            assert!((100..=MOST_POINTS).contains(&run.trajectory.len()));
        }
    }

    #[test]
    fn a_motorbike_is_ridden() {
        let of = |manoeuvre| drive(manoeuvre, examples::motorbike().unwrap(), 1.0).1;
        for (manoeuvre, name, least, most) in [
            (Manoeuvre::Launch, "to_100_kmh_s", 3.8, 4.2),
            (Manoeuvre::Brake, "stopping_m", 42.8, 47.3),
            (Manoeuvre::Skidpad, "greatest_lateral_g", 0.95, 1.15),
            (Manoeuvre::Skidpad, "greatest_roll_deg", 40.0, 48.0),
            (
                Manoeuvre::StepSteer,
                "to_90_percent_of_yaw_rate_s",
                0.0,
                0.35,
            ),
            (Manoeuvre::Slalom, "cones_cleared_of_10", 10.0, 10.0),
        ] {
            let run = of(manoeuvre);
            println!("{manoeuvre:?} {:?}", run.metrics);
            let value = metric(&run, name);
            assert!((least..=most).contains(&value), "{name}: {value}");
            assert!(!run.rolled_over, "{manoeuvre:?}");
        }
        // Neither means anything of one that leans.
        let run = of(Manoeuvre::Circle);
        assert!(metric(&run, "steer_at_the_end") > 0.4 && !run.rolled_over);
        assert!(metric(&run, "understeer_deg_per_g").is_nan());
        assert!(metric(&run, "roll_deg_per_g").is_nan());
    }

    fn all_end_in_time(grip: f32) {
        for manoeuvre in Manoeuvre::ALL {
            for desc in [
                examples::car(),
                examples::gravity_cart(),
                examples::motorbike(),
            ] {
                let desc = desc.unwrap();
                if manoeuvre == Manoeuvre::Launch && desc.engine.is_none() {
                    continue;
                }
                let (course, run) = drive(manoeuvre, desc, grip);
                println!("{course:?} {} {:?}", run.rolled_over, run.metrics);
                let end = run.trajectory.last().unwrap();
                assert!(end.t_s <= 71.0);
                assert!(end.right_m.is_finite() && end.ahead_m.is_finite());
            }
        }
    }

    #[test]
    fn every_manoeuvre_ends_in_time_on_ice() {
        all_end_in_time(0.05);
    }

    #[test]
    fn every_manoeuvre_ends_in_time_where_tyres_hold_enough_to_tip() {
        all_end_in_time(2.0);
    }

    /// There is ground all the way round.
    #[test]
    fn a_large_circle_is_driven_to_the_end_of_the_grip() {
        let vehicle = Drivable::new(examples::car().unwrap()).unwrap();
        for radius in [150.0, 200.0] {
            let course = Course::suited(Manoeuvre::Skidpad, 1.0, None, Some(radius), &vehicle);
            let run = run(&vehicle, &course);
            println!("{:?}", run.metrics);
            assert!(metric(&run, "greatest_lateral_g") >= 0.9);
            assert!(metric(&run, "greatest_roll_deg") < 10.0);
        }
    }

    /// One that tips or turns round is let go, and does not end up at the end of the world.
    #[test]
    fn a_vehicle_that_cannot_hold_the_course_ends_its_run() {
        let tall = |height: f32| {
            let mut desc = examples::gravity_cart().unwrap();
            desc.chassis.com_offset[1] = height;
            desc
        };
        let steers_behind = || {
            let mut desc = examples::gravity_cart().unwrap();
            desc.axles[1].max_steer_rad = desc.axles[0].max_steer_rad;
            desc
        };
        let kmh = |speed: f32| Some(speed / 3.6);
        let mut tipped = 0;
        for (desc, manoeuvre, speed, radius) in [
            (tall(1.2), Manoeuvre::Circle, None, None),
            (tall(1.5), Manoeuvre::Circle, None, Some(200.0)),
            (tall(1.0), Manoeuvre::Slalom, None, None),
            (tall(1.5), Manoeuvre::Slalom, kmh(5.0), None),
            (tall(1.5), Manoeuvre::Slalom, kmh(200.0), None),
            (tall(1.5), Manoeuvre::StepSteer, None, None),
            (tall(1.5), Manoeuvre::Skidpad, None, None),
            (steers_behind(), Manoeuvre::Circle, None, Some(200.0)),
            (steers_behind(), Manoeuvre::Slalom, None, None),
            (tall(5000.0), Manoeuvre::Slalom, None, None),
            (tall(5000.0), Manoeuvre::Brake, None, None),
        ] {
            let vehicle = Drivable::new(desc).unwrap();
            let course = Course::suited(manoeuvre, 1.0, speed, radius, &vehicle);
            let run = run(&vehicle, &course);
            println!("{course:?} {} {:?}", run.rolled_over, run.metrics);
            tipped += usize::from(run.rolled_over);
            let fastest = 1.5 * course.speed_mps.max(30.0) * 3.6;
            for point in &run.trajectory {
                assert!(point.speed_kmh.abs() < fastest, "{course:?}: {point:?}");
            }
            for (name, value) in &run.metrics {
                let most = match *name {
                    name if name.ends_with("_g") => 5.0,
                    name if name.ends_with("_kmh") => fastest,
                    _ => continue,
                };
                assert!(!value.is_finite() || value.abs() < most, "{name}: {value}");
            }
        }
        assert!(tipped >= 5, "{tipped}");
    }

    /// Replaces the number at `pick`, counted in the order of the fields; true if there was one.
    fn poke(value: &mut Value, pick: &mut usize, to: f32) -> bool {
        match value {
            Value::F32(v) => {
                if *pick == 0 {
                    *v = to;
                    return true;
                }
                *pick -= 1;
                false
            }
            Value::List(items) => items.iter_mut().any(|item| poke(item, pick, to)),
            Value::Struct { fields, .. } => fields.iter_mut().any(|(_, v)| poke(v, pick, to)),
            Value::Enum { payload, .. } => poke(payload, pick, to),
            _ => false,
        }
    }

    /// Whatever one number of a description is, one that validates can be stepped, its path be
    /// predicted and a manoeuvre be driven with it (module invariant 6).
    fn extremes(desc: &VehicleDesc) {
        let mut ran = 0;
        for index in 0.. {
            let numbers = [
                f32::MAX,
                1e25,
                1e9,
                1e-20,
                f32::MIN_POSITIVE,
                0.0,
                -1e9,
                -1e25,
            ];
            for (nth, to) in numbers.into_iter().enumerate() {
                let mut value = desc.to_value();
                if !poke(&mut value, &mut { index }, to) {
                    assert!(index > 80 && ran > 300, "{index} {ran}");
                    return;
                }
                let changed = VehicleDesc::from_value(&value).unwrap();
                let Ok(vehicle) = Drivable::new(changed) else {
                    continue;
                };
                ran += 1;
                let course = Course {
                    manoeuvre: Manoeuvre::Slalom,
                    grip: 1.0,
                    speed_mps: 15.0,
                    radius_m: 30.0,
                };
                let mut rig = rig(&vehicle, &course, course.speed_mps, 100.0);
                let input = VehicleInput {
                    throttle: 1.0,
                    steer: 0.5,
                    ..VehicleInput::default()
                };
                let mut path = Vec::new();
                for ticks in [1, 9] {
                    for _ in 0..ticks {
                        rig.step(input);
                    }
                    predict_vehicle(&rig.world, rig.vehicle, &[input; 8], 2, &mut path);
                    for at in &path {
                        assert!(at.position.0.x.is_finite(), "{index} {to}");
                    }
                }
                // A drive takes longer, so one number of each field is driven, by turns braked and
                // steered.
                if nth != index % numbers.len() {
                    continue;
                }
                let mut course = Course {
                    speed_mps: 4.0,
                    ..course
                };
                if index / numbers.len() % 2 == 0 {
                    course.manoeuvre = Manoeuvre::Brake;
                }
                run(&vehicle, &course);
            }
        }
    }

    #[test]
    fn a_car_of_extreme_numbers_can_be_driven() {
        extremes(&examples::car().unwrap());
    }

    #[test]
    fn a_cart_of_extreme_numbers_can_be_driven() {
        extremes(&examples::gravity_cart().unwrap());
    }

    #[test]
    fn a_motorbike_of_extreme_numbers_can_be_ridden() {
        extremes(&examples::motorbike().unwrap());
    }

    #[test]
    fn what_the_driver_cannot_drive_is_refused() {
        let car = || examples::car().unwrap();
        let why = |desc: VehicleDesc| Drivable::new(desc).unwrap_err().to_string();
        let mut desc = car();
        desc.axles.truncate(1);
        desc.differentials.clear();
        desc.engine = None;
        desc.gearbox = None;
        desc.damage.components.clear();
        desc.validate().unwrap();
        assert!(why(desc).contains("two axles"));
        let mut desc = examples::motorbike().unwrap();
        desc.assists.balance = 0.0;
        assert!(why(desc).contains("assists.balance"));
        assert!(why(examples::boat().unwrap()).contains("two axles"));
        let mut desc = car();
        desc.axles[0].max_steer_rad = 0.0;
        assert!(why(desc).contains("steer"));
        let mut desc = car();
        desc.axles[1].position[2] = desc.axles[0].position[2];
        let refused = why(desc);
        assert!(
            refused.contains("in front") || refused.contains("invalid"),
            "{refused}"
        );
        let mut desc = car();
        desc.axles[0].position[1] = -5000.0;
        assert!(why(desc).contains("over the ground"));
        let mut desc = car();
        desc.chassis.mass_kg = f32::NAN;
        assert!(why(desc).contains("mass_kg"));
    }
}
