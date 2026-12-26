//! The manoeuvres, and what is measured of each. How is written in the build spec under VEH-06,
//! "How each trace is measured", which came before any of them was run.

use euc_vehicles::{examples, AssistMask, AxleDesc, TyreModelKind, VehicleDesc, VehicleInput};

use crate::rig::{mean_drive, Ground, Line, Rig, Sample, Setup, DT, G};

/// How many drives with noisy hands are taken as one.
const SEEDS: u64 = 16;

/// One number of a trace, and between what it has to be.
#[derive(Clone, Debug)]
pub struct Measure {
    pub trace: &'static str,
    pub what: String,
    pub value: f32,
    pub least: f32,
    pub most: f32,
    /// What a small change to the drive may move by a tenth: the value, or what is left of it over
    /// what physics alone makes of the change.
    pub steady: Option<f32>,
    /// Its bounds are 5 % either side of a design target, which holds for the drive as it is meant.
    pub target: bool,
}

impl Measure {
    pub fn holds(&self) -> bool {
        (self.least..=self.most).contains(&self.value)
    }
}

/// What a vehicle is driven through, from the build spec's tables.
pub struct Vehicle {
    pub name: &'static str,
    pub desc: VehicleDesc,
    /// km/h throughout. Away from rest at full throttle: the time to a speed, and the speed after a
    /// while. Nothing for a vehicle without an engine.
    launch_to: f32,
    launch_s: f32,
    top_after_s: f32,
    top: f32,
    stop_from: f32,
    stop_m: f32,
    skid_pad_m: f32,
    skid_pad_g: f32,
    /// The acceleration across, in g, that the skid-pad is begun at.
    skid_pad_from_g: f32,
    circle_m: f32,
    circle_to_g: f32,
    roll: (f32, f32),
    step_at: f32,
    /// When the step steer is at 90 %, and settled.
    step_s: (f32, f32),
    turn_g: f32,
    turn_brake: f32,
    turn_sideslip: f32,
    slalom_at: f32,
    slalom_m: f32,
    slalom_wide: f32,
    /// Where the slalom needs all the grip there is: the speed small changes are made round, and the
    /// long one is driven at.
    slalom_eased: Option<f32>,
    /// It has not the power to hold the slalom's speed up a hill: there it is judged against the
    /// same way driven straight.
    slowed_by_hills: bool,
    /// What a driver tries, in this order, to make it slide. Nothing for one that is judged by
    /// not rolling over.
    upsets: &'static [Upset],
    /// How long he pulls the handbrake at most.
    handbrake_s: f32,
    /// The speed it goes straight at.
    straight_at: f32,
    bump_at: f32,
    bump_m: f32,
    drop_m: f32,
    /// The design targets of its understeer gradient and its body roll, in degrees a g.
    pub circle_targets: Option<(f32, f32)>,
}

pub fn car() -> Vehicle {
    Vehicle {
        name: "car",
        desc: examples::car().unwrap(),
        launch_to: 100.0,
        launch_s: 7.5,
        top_after_s: 70.0,
        top: 235.0,
        stop_from: 100.0,
        stop_m: 40.0,
        skid_pad_m: 40.0,
        skid_pad_g: 0.93,
        skid_pad_from_g: 0.6,
        circle_m: 60.0,
        circle_to_g: 0.8,
        roll: (2.0, 6.0),
        circle_targets: Some((2.0, 4.0)),
        step_at: 80.0,
        step_s: (0.35, 1.0),
        turn_g: 0.6,
        turn_brake: 0.4,
        turn_sideslip: 8.0,
        slalom_at: 60.0,
        slalom_m: 18.0,
        slalom_wide: 1.1,
        slalom_eased: Some(57.0),
        slowed_by_hills: false,
        upsets: &[Upset::Throttle],
        handbrake_s: 0.5,
        straight_at: 130.0,
        bump_at: 50.0,
        bump_m: 0.1,
        drop_m: 1.0,
    }
}

pub fn cart() -> Vehicle {
    Vehicle {
        name: "cart",
        desc: examples::gravity_cart().unwrap(),
        launch_to: 0.0,
        launch_s: 0.0,
        top_after_s: 0.0,
        top: 0.0,
        stop_from: 40.0,
        stop_m: 17.0,
        skid_pad_m: 10.0,
        skid_pad_g: 0.95,
        skid_pad_from_g: 0.6,
        circle_m: 10.0,
        circle_to_g: 0.7,
        roll: (0.0, 2.0),
        circle_targets: None,
        step_at: 30.0,
        step_s: (0.35, 1.0),
        turn_g: 0.5,
        turn_brake: 0.5,
        turn_sideslip: 15.0,
        slalom_at: 30.0,
        slalom_m: 9.0,
        slalom_wide: 0.6,
        slalom_eased: None,
        slowed_by_hills: false,
        upsets: &[],
        handbrake_s: 0.5,
        straight_at: 40.0,
        bump_at: 20.0,
        bump_m: 0.03,
        drop_m: 0.3,
    }
}

/// The bounds and speeds that every road car of the launch list shares with the example car.
fn like_the_car(name: &'static str, desc: VehicleDesc) -> Vehicle {
    Vehicle {
        name,
        desc,
        ..car()
    }
}

pub fn hatchback() -> Vehicle {
    Vehicle {
        launch_s: 10.5,
        top: 195.0,
        stop_m: 41.0,
        skid_pad_g: 0.9,
        circle_targets: Some((3.0, 4.5)),
        slalom_at: 57.0,
        slalom_eased: Some(54.0),
        upsets: &[Upset::Throttle, Upset::Lift, Upset::Handbrake],
        handbrake_s: 1.0,
        ..like_the_car("hatchback", examples::hatchback().unwrap())
    }
}

pub fn sports_car() -> Vehicle {
    Vehicle {
        launch_s: 4.2,
        top_after_s: 45.0,
        top: 250.0,
        stop_m: 34.0,
        skid_pad_g: 1.1,
        circle_to_g: 0.9,
        circle_targets: Some((1.5, 2.5)),
        turn_g: 0.7,
        slalom_at: 62.0,
        slalom_eased: Some(59.0),
        ..like_the_car("sports_car", examples::sports_car().unwrap())
    }
}

pub fn suv() -> Vehicle {
    Vehicle {
        launch_s: 8.0,
        top: 225.0,
        stop_m: 43.0,
        skid_pad_g: 0.8,
        circle_to_g: 0.7,
        circle_targets: Some((3.0, 5.5)),
        turn_g: 0.5,
        slalom_at: 52.0,
        slalom_eased: Some(49.0),
        upsets: &[Upset::Throttle, Upset::Lift, Upset::Handbrake],
        handbrake_s: 1.0,
        ..like_the_car("suv", examples::suv().unwrap())
    }
}

pub fn truck() -> Vehicle {
    Vehicle {
        launch_to: 80.0,
        launch_s: 28.0,
        top: 90.0,
        stop_from: 80.0,
        stop_m: 37.0,
        skid_pad_g: 0.58,
        skid_pad_from_g: 0.35,
        circle_to_g: 0.5,
        circle_targets: Some((3.0, 5.0)),
        step_at: 60.0,
        step_s: (0.45, 1.2),
        turn_g: 0.3,
        turn_sideslip: 5.0,
        slalom_at: 60.0,
        slalom_m: 36.0,
        slalom_wide: 1.45,
        slalom_eased: None,
        slowed_by_hills: true,
        upsets: &[],
        straight_at: 80.0,
        ..like_the_car("truck", examples::truck().unwrap())
    }
}

impl Vehicle {
    /// Whether it is judged as a car that slides, or as one that must not roll over.
    fn slides(&self) -> bool {
        !self.upsets.is_empty()
    }
}

/// The numbers in a [`Sample`] of the wheels of some axles.
fn wheels_of(vehicle: &Vehicle, axles: impl Fn(&AxleDesc) -> bool) -> Vec<usize> {
    let found = vehicle.desc.axles.iter().enumerate();
    let found = found.filter(|(_, axle)| axles(axle));
    found.flat_map(|(i, _)| [2 * i, 2 * i + 1]).collect()
}

/// The measures of one trace, and the drive to look at.
pub struct Trace {
    pub name: &'static str,
    pub measures: Vec<Measure>,
    pub rig: Rig,
}

impl Trace {
    fn new(name: &'static str, rig: Rig) -> Self {
        Self {
            name,
            measures: Vec::new(),
            rig,
        }
    }

    fn within(&mut self, what: impl Into<String>, value: f32, least: f32, most: f32) {
        self.measures.push(Measure {
            trace: self.name,
            what: what.into(),
            value,
            least,
            most,
            steady: None,
            target: false,
        });
    }

    fn most(&mut self, what: impl Into<String>, value: f32, most: f32) {
        self.within(what, value, f32::NEG_INFINITY, most);
    }

    fn target(&mut self, what: impl Into<String>, value: f32, target: f32) {
        self.within(what, value, 0.95 * target, 1.05 * target);
        self.measures.last_mut().unwrap().target = true;
    }

    /// The last measure is one that small changes hardly move, as `value`.
    fn steady(&mut self, value: f32) {
        self.measures.last_mut().unwrap().steady = Some(value);
    }
}

pub fn ticks(seconds: f32) -> usize {
    (seconds / DT).round() as usize
}

fn mean(samples: &[Sample], of: impl Fn(&Sample) -> f32) -> f32 {
    samples.iter().map(of).sum::<f32>() / samples.len().max(1) as f32
}

fn steer(steer: f32) -> VehicleInput {
    VehicleInput {
        steer,
        ..VehicleInput::default()
    }
}

/// The same drive with [`SEEDS`] different noises, or once if the hands are steady: the first of
/// them, and the ticks of them all.
fn seeds(setup: Setup, drive: impl Fn(Setup) -> Rig) -> (Rig, Vec<Vec<Sample>>) {
    let count = if setup.noise > 0.0 { SEEDS } else { 1 };
    let mut rigs = (1..=count).map(|seed| drive(Setup { seed, ..setup }));
    let first = rigs.next().unwrap();
    let mut all = vec![first.samples.clone()];
    all.extend(rigs.map(|rig| rig.samples));
    (first, all)
}

/// Every trace of one vehicle that small changes are made to.
pub fn all(vehicle: &Vehicle, setup: Setup) -> Vec<Trace> {
    let mut out = Vec::new();
    let driven = vehicle.desc.engine.is_some();
    if driven {
        out.push(launch(vehicle, setup));
        out.push(shifts(vehicle, setup));
        if vehicle.slides() {
            out.push(sine_with_dwell(vehicle, setup));
        }
        out.push(response(vehicle, setup));
        out.push(turn(vehicle, setup, "lift_in_turn", 0.0));
        out.push(turn(vehicle, setup, "brake_in_turn", vehicle.turn_brake));
        if vehicle.slides() {
            out.push(power_slide(vehicle, setup));
        }
    } else {
        out.push(let_go(vehicle, setup));
        out.push(turn(vehicle, setup, "brake_in_turn", vehicle.turn_brake));
    }
    out.push(stop(vehicle, setup));
    out.push(skid_pad(vehicle, setup));
    out.push(circle(vehicle, setup));
    out.push(step_steer(vehicle, setup));
    out.extend(slaloms(vehicle, setup));
    out.push(straight(vehicle, setup));
    out.push(bump(vehicle, setup));
    out.push(drop(vehicle, setup));
    out
}

/// The drives that are run as they are meant only.
pub fn once(vehicle: &Vehicle, setup: Setup) -> Vec<Trace> {
    let mut out = vec![long_slalom(vehicle, setup)];
    if vehicle.slides() {
        out.push(hardest_dwell(vehicle, setup));
    } else if vehicle.desc.engine.is_some() {
        out.push(rollover(vehicle, setup));
    }
    out
}

pub fn launch(vehicle: &Vehicle, setup: Setup) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 0.0, 3800.0, 0.0);
    for _ in 0..60 {
        rig.step(VehicleInput::default());
    }
    let (mut reached, mut slip) = (f32::NAN, 0.0f32);
    let driven = wheels_of(vehicle, |axle| axle.drive_share > 0.0);
    // As long as physics' frame around the origin reaches, 4,096 m.
    for tick in 1..=ticks(vehicle.top_after_s) {
        let mut input = VehicleInput {
            steer: rig.follow(Line::Straight),
            ..VehicleInput::default()
        };
        input.throttle = 1.0;
        let now = rig.step(input);
        if reached.is_nan() {
            if tick > ticks(0.5) {
                slip = driven.iter().map(|w| now.slip[*w]).fold(slip, f32::max);
            }
            if now.speed >= vehicle.launch_to / 3.6 {
                reached = tick as f32 * DT;
            }
        }
    }
    let top = rig.now().speed * 3.6;
    let mut trace = Trace::new("launch", rig);
    let what = format!("0 to {} km/h, s", vehicle.launch_to);
    trace.target(what, reached, vehicle.launch_s);
    trace.steady(reached);
    trace.target("top speed, km/h", top, vehicle.top);
    trace.most("greatest slip after 0.5 s", slip, 0.2);
    trace
}

pub fn shifts(vehicle: &Vehicle, setup: Setup) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 0.0, 1500.0, 0.0);
    // As much longer than the car's as it takes to get going.
    for tick in 0..ticks(40.0 + (vehicle.launch_s - 7.5).max(0.0)) {
        let now = rig.now();
        let mut input = steer(0.0);
        let launched = rig
            .samples
            .iter()
            .position(|s| s.speed > vehicle.launch_to / 3.6)
            .unwrap_or(usize::MAX);
        let since = tick.saturating_sub(launched.saturating_add(1));
        match () {
            () if tick < 30 => {}
            () if launched == usize::MAX => input.throttle = 1.0,
            () if since < ticks(3.0) => {}
            () if since < ticks(8.0) => input.throttle = 0.5,
            () if now.speed > 0.2 => input.brake = 0.4,
            () => input.brake = 1.0,
        }
        rig.step(input);
    }
    let wanted = vehicle.desc.gearbox.as_ref().unwrap().shift_time_s;
    let (mut worst, mut length, mut count) = (0.0f32, 0, 0);
    let (mut last, mut closest): (Option<(usize, bool)>, f32) = (None, f32::INFINITY);
    for (tick, pair) in rig.samples.windows(2).enumerate() {
        if pair[1].gear != pair[0].gear && pair[0].gear > 0 {
            let up = pair[1].gear > pair[0].gear;
            if let Some((at, was_up)) = last
                && was_up != up
            {
                closest = closest.min((tick - at) as f32 * DT);
            }
            last = Some((tick, up));
        }
        if pair[1].shifting {
            length += 1;
        } else if length > 0 {
            // The tick a shift ends in is still part of it.
            let cut = (length + 1) as f32 * DT;
            worst = worst.max((cut - wanted).abs());
            (length, count) = (0, count + 1);
        }
    }
    let mut trace = Trace::new("shifts", rig);
    trace.within("shifts made", count as f32, 3.0, 20.0);
    trace.most("a shift's length off shift_time_s, ticks", worst / DT, 1.01);
    trace.within(
        "from a shift up to one down, or back, s",
        closest,
        1.5,
        f32::INFINITY,
    );
    trace
}

/// Ticks until a step of one control shows.
pub fn response(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = 60.0 / 3.6 * setup.pace;
    let mut found = Vec::new();
    let mut shown = None;
    for name in ["throttle", "brake", "steer"] {
        // The same drive with and without the step, so nothing else counts.
        let drive = |with: bool| {
            let mut rig = Rig::new(&vehicle.desc, setup, speed, 200.0, 0.0);
            rig.cruise(Line::Straight, speed, 3.0);
            let held = rig.now();
            for _ in 0..30 {
                let mut input = steer(0.0);
                input.throttle = held.throttle;
                if with {
                    match name {
                        "throttle" => input.throttle = 0.5,
                        "brake" => (input.throttle, input.brake) = (0.0, 0.5),
                        _ => input.steer = 0.1,
                    }
                }
                rig.step(input);
            }
            rig
        };
        let (with, without) = (drive(true), drive(false));
        let from = with.samples.len() - 30;
        let turning = |rig: &Rig, i: usize| {
            (rig.samples[from + i].yaw_rate - rig.samples[from + i - 1].yaw_rate) / DT
        };
        let first = (0..30).position(|i| {
            let moved = if name == "steer" {
                turning(&with, i) - turning(&without, i)
            } else {
                with.samples[from + i].along - without.samples[from + i].along
            };
            moved.abs() > 0.05
        });
        found.push((name, first.map_or(f32::INFINITY, |tick| tick as f32 + 1.0)));
        shown = Some(with);
    }
    let mut trace = Trace::new("response", shown.unwrap());
    for (name, first) in found {
        trace.most(format!("{name} to first response, ticks"), first, 2.0);
    }
    trace
}

pub fn stop(vehicle: &Vehicle, setup: Setup) -> Trace {
    let from = vehicle.stop_from / 3.6 * setup.pace;
    let mut rig = Rig::new(&vehicle.desc, setup, from, 300.0, 0.0);
    // Up to a speed a little over it, then the brakes at the speed itself.
    rig.cruise(Line::Straight, from, 3.0);
    let start = rig.now();
    let (mut least, mut most, mut aside) = (f32::INFINITY, 0.0f32, 0.0f32);
    let braked = wheels_of(vehicle, |axle| axle.brake_torque_nm > 0.0);
    for tick in 1..ticks(20.0) {
        let mut input = steer(0.0);
        input.brake = 1.0;
        let now = rig.step(input);
        aside = aside.max((now.right_m - start.right_m).abs());
        if tick > ticks(0.3) && now.speed > 10.0 / 3.6 {
            for wheel in &braked {
                least = least.min(-now.slip[*wheel]);
                most = most.max(-now.slip[*wheel]);
            }
        }
        if now.speed < 0.1 {
            break;
        }
    }
    let end = rig.now();
    let distance = (end.ahead_m - start.ahead_m).hypot(end.right_m - start.right_m);
    let mu = vehicle.desc.axles[1].wheel.tyre.peak_mu * setup.grip;
    let ideal = start.speed * start.speed / (2.0 * mu * G);
    let mut trace = Trace::new("stop", rig);
    // Of the speed there was, which the bot holds to within a few parts in a thousand.
    let nominal = distance * (from / start.speed).powi(2);
    if matches!(setup.ground, Ground::Rolling | Ground::Seams) {
        trace.most("greatest way sideways, m", aside, 0.3);
        trace.most("greatest slip of a braked wheel", most, 0.25);
        if setup.ground == Ground::Rolling && vehicle.desc.assists.abs {
            trace.most("distance over v^2/(2 mu g)", distance / ideal, 1.1);
        }
        return trace;
    }
    trace.target(
        format!("{} to 0 km/h, m", vehicle.stop_from),
        nominal,
        vehicle.stop_m,
    );
    // Without ABS the brakes' torque stops it, whatever the ground holds.
    trace.steady(if vehicle.desc.assists.abs {
        distance / ideal
    } else {
        nominal / (setup.pace * setup.pace)
    });
    trace.most("greatest way sideways, m", aside, 0.3);
    if vehicle.desc.assists.abs {
        trace.most("distance over v^2/(2 mu g)", distance / ideal, 1.05);
        trace.within("least slip of a braked wheel", least, 0.05, 0.25);
        trace.within("greatest slip of a braked wheel", most, 0.05, 0.25);
    } else {
        trace.most("greatest slip of a braked wheel", most, 0.25);
    }
    trace
}

/// The greatest acceleration across that a circle can be held with, with the drive that found it.
pub fn skid_pad(vehicle: &Vehicle, setup: Setup) -> Trace {
    let radius = vehicle.skid_pad_m;
    let line = Line::Circle(radius);
    let mut speed = (vehicle.skid_pad_from_g * G * radius).sqrt();
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 2.0 * radius, 0.0);
    rig.cruise(line, speed, 8.0);
    let from = rig.samples.len();
    while rig.samples.len() < from + ticks(60.0) {
        rig.cruise(line, speed, DT * 1.5);
        speed += 0.25 * DT;
        let now = rig.now();
        if ((now.right_m - radius).hypot(now.ahead_m) - radius).abs() > 1.0 {
            break;
        }
    }
    let best = rig.samples[from..]
        .windows(60)
        .map(|second| mean(second, |s| s.across) / G)
        .fold(0.0, f32::max);
    let mut trace = Trace::new("skid_pad", rig);
    trace.target("greatest acceleration across, g", best, vehicle.skid_pad_g);
    trace.steady(best / setup.grip);
    trace
}

/// The slope of the best line through points.
fn slope(points: &[(f32, f32)]) -> f32 {
    let n = points.len() as f32;
    let (mx, my) = (
        points.iter().map(|p| p.0).sum::<f32>() / n,
        points.iter().map(|p| p.1).sum::<f32>() / n,
    );
    let over: f32 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    over / points.iter().map(|p| (p.0 - mx).powi(2)).sum::<f32>()
}

/// Understeer and roll gradients, on a circle as the speed rises.
pub fn circle(vehicle: &Vehicle, setup: Setup) -> Trace {
    let radius = vehicle.circle_m;
    let line = Line::Circle(radius);
    let mut speed = (0.06 * G * radius).sqrt();
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 2.0 * radius, 0.0);
    rig.cruise(line, speed, 6.0);
    let from = rig.samples.len();
    // A steady rise of the acceleration across, 0.02 g a second.
    let (mut wanted, end) = (0.06f32, vehicle.circle_to_g + 0.02);
    while wanted < end {
        speed = (wanted * G * radius).sqrt();
        rig.cruise(line, speed, DT * 1.5);
        wanted += 0.02 * DT;
    }
    // Over half a second, so the bot's hands do not count.
    let points: Vec<[f32; 3]> = rig.samples[from..]
        .chunks(30)
        .map(|part| {
            [
                mean(part, |s| s.speed * s.yaw_rate) / G,
                mean(part, |s| s.road_angle).to_degrees(),
                mean(part, |s| s.roll).to_degrees(),
            ]
        })
        .collect();
    let between = |low: f32, high: f32, of: usize| -> Vec<(f32, f32)> {
        points
            .iter()
            .filter(|p| (low..high).contains(&p[0]))
            .map(|p| (p[0], p[of]))
            .collect()
    };
    let gradient = slope(&between(0.1, 0.4, 1));
    let roll = slope(&between(0.1, 0.4, 2));
    let bins = (vehicle.circle_to_g * 10.0).round() as usize;
    let least = (1..bins)
        .map(|bin| slope(&between(0.1 * bin as f32, 0.1 * (bin + 1) as f32, 1)))
        .fold(f32::INFINITY, |a, b| if b.is_nan() { b } else { a.min(b) });
    let mut trace = Trace::new("circle", rig);
    trace.within("understeer gradient, degrees a g", gradient, 1.0, 4.0);
    trace.steady(gradient);
    trace.within(
        format!("least of it in a tenth up to {} g", vehicle.circle_to_g),
        least,
        0.0,
        f32::INFINITY,
    );
    trace.within(
        "body roll, degrees a g",
        roll,
        vehicle.roll.0,
        vehicle.roll.1,
    );
    trace.steady(roll);
    if let Some((understeer, rolls)) = vehicle.circle_targets {
        // One description cannot meet it on both tyres: it is for the default one.
        if setup.tyres == TyreModelKind::Brush {
            trace.target("understeer gradient on target", gradient, understeer);
        }
        trace.target("body roll on target", roll, rolls);
    }
    trace
}

/// Settled at a speed, then this steer in one tick, held for `seconds` with the speed.
fn steered(vehicle: &Vehicle, setup: Setup, speed: f32, share: f32, seconds: f32) -> (Rig, usize) {
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 300.0, 0.0);
    rig.cruise(Line::Straight, speed, 2.0);
    let from = rig.samples.len();
    for _ in 0..ticks(seconds) {
        let mut input = steer(share);
        rig.hold(&mut input, speed);
        rig.step(input);
    }
    (rig, from)
}

/// The steer that settles at `g` across, by bisection. `None` if no steer does.
fn steer_for(vehicle: &Vehicle, setup: Setup, speed: f32, g: f32) -> f32 {
    let calm = Setup {
        noise: 0.0,
        ..setup
    };
    let (mut low, mut high) = (0.0f32, 0.5f32);
    for _ in 0..12 {
        let middle = 0.5 * (low + high);
        let (rig, _) = steered(vehicle, calm, speed, middle, 4.0);
        let end = &rig.samples[rig.samples.len() - 30..];
        if mean(end, |s| s.speed * s.yaw_rate) / G < g {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

/// When a yaw rate is first at `wanted`, between the two ticks where it passes it: a tick is a
/// tenth of what is measured.
fn passes(after: &[Sample], wanted: f32) -> f32 {
    after
        .windows(2)
        .position(|pair| pair[1].yaw_rate >= wanted)
        .map_or(f32::INFINITY, |tick| {
            let [from, to] = [after[tick].yaw_rate, after[tick + 1].yaw_rate];
            (tick as f32 + 1.0 + (wanted - from) / (to - from)) * DT
        })
}

pub fn step_steer(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = vehicle.step_at / 3.6 * setup.pace;
    let share = steer_for(vehicle, setup, speed, 0.4);
    let (rig, drives) = seeds(setup, |setup| steered(vehicle, setup, speed, share, 4.0).0);
    let mean_of = mean_drive(&drives);
    let from = mean_of.len() - ticks(4.0);
    let after = &mean_of[from..];
    let settled = mean(&after[after.len() - 30..], |s| s.yaw_rate);
    let at_90 = passes(after, 0.9 * settled);
    let latest = drives
        .iter()
        .map(|drive| passes(&drive[from..], 0.9 * settled))
        .fold(0.0, f32::max);
    let peak = after.iter().map(|s| s.yaw_rate).fold(0.0, f32::max);
    let still = after
        .iter()
        .rposition(|s| (s.yaw_rate / settled - 1.0).abs() > 0.05)
        .map_or(0.0, |tick| (tick + 2) as f32 * DT);
    let mut trace = Trace::new("step_steer", rig);
    trace.most("to 90 % of the yaw rate, s", at_90, vehicle.step_s.0);
    trace.steady(at_90);
    trace.most("overshoot, %", 100.0 * (peak / settled - 1.0), 15.0);
    trace.steady(peak / settled);
    trace.most("settled after, s", still, vehicle.step_s.1);
    if drives.len() > 1 {
        trace.most(
            "the latest of all seeds to 90 %, s",
            latest,
            vehicle.step_s.0,
        );
    }
    trace
}

/// The throttle closes in a steady turn, with a brake or without.
pub fn turn(vehicle: &Vehicle, setup: Setup, name: &'static str, brake: f32) -> Trace {
    const AFTER_S: f32 = 3.0;
    let speed = vehicle.step_at / 3.6 * setup.pace;
    let level = match setup.ground {
        Ground::Rolling | Ground::Seams => Ground::Slabs,
        level => level,
    };
    let share = steer_for(
        vehicle,
        Setup {
            ground: level,
            ..setup
        },
        speed,
        vehicle.turn_g,
    );
    let drive = |setup| {
        let (mut rig, _) = steered(vehicle, setup, speed, share, 4.0);
        for _ in 0..ticks(AFTER_S) {
            let mut input = steer(share);
            // Down to a walk, and then the brake is let go.
            input.brake = if rig.now().speed > 2.0 { brake } else { 0.0 };
            rig.step(input);
        }
        rig
    };
    let (rig, samples) = if brake > 0.0 {
        let rig = drive(setup);
        let samples = rig.samples.clone();
        (rig, samples)
    } else {
        let (rig, drives) = seeds(setup, drive);
        (rig, mean_drive(&drives))
    };
    let (before, after) = samples.split_at(samples.len() - ticks(AFTER_S));
    let end = &before[before.len() - 30..];
    let (turning, sliding) = (mean(end, |s| s.yaw_rate), mean(end, |s| s.sideslip));
    let across = mean(end, |s| s.speed * s.yaw_rate);
    let peak = after.iter().map(|s| s.yaw_rate).fold(0.0, f32::max);
    let slide = after.iter().map(|s| s.sideslip.abs()).fold(0.0, f32::max);
    let then = after[ticks(1.5) - 1];
    // Over half a second, so that one tick does not count.
    let late: Vec<(f32, f32)> = after[ticks(1.0) - 1..ticks(1.5)]
        .iter()
        .map(|s| (s.t, 100.0 * s.yaw_rate / turning))
        .collect();
    let rising = slope(&late);
    let mut trace = Trace::new(name, rig);
    trace.most(
        "rise of the yaw rate, %",
        100.0 * (peak / turning - 1.0),
        20.0,
    );
    trace.most(
        "greatest sideslip, degrees",
        slide.to_degrees(),
        vehicle.turn_sideslip,
    );
    if setup.ground != level {
        return trace;
    }
    trace.most(
        "yaw rate 1.5 s later, % of before",
        100.0 * then.yaw_rate / turning,
        105.0,
    );
    trace.most(
        "it rises from 1 to 1.5 s, % of before a second",
        rising,
        0.0,
    );
    trace.most(
        "acceleration across 1.5 s later, % of before",
        100.0 * then.speed * then.yaw_rate / across,
        100.0,
    );
    trace.most(
        "sideslip 1.5 s later, degrees off before",
        (then.sideslip - sliding).to_degrees().abs(),
        2.0,
    );
    trace
}

const DWELL_S: f32 = 0.5;
const DWELL_PERIOD_S: f32 = 1.0 / 0.7;

/// FMVSS 126's manoeuvre at one amplitude, and the tick it starts at.
fn dwell(vehicle: &Vehicle, setup: Setup, speed: f32, size: f32) -> (Rig, usize) {
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 200.0, 0.0);
    rig.cruise(Line::Straight, speed, 2.0);
    let from = rig.samples.len();
    for tick in 0..ticks(DWELL_PERIOD_S + DWELL_S + 2.5) {
        let t = tick as f32 * DT;
        let phase = if t < 0.75 * DWELL_PERIOD_S {
            t
        } else {
            (t - DWELL_S).max(0.75 * DWELL_PERIOD_S)
        };
        let turned = if phase < DWELL_PERIOD_S {
            (std::f32::consts::TAU * phase / DWELL_PERIOD_S).sin()
        } else {
            0.0
        };
        rig.step(steer(size * turned));
    }
    (rig, from)
}

/// The yaw rate left 1 and 1.75 s after the steer is back, in % of its second peak.
fn dwell_left(after: &[Sample]) -> [f32; 2] {
    // The second peak is after the steer reversed.
    let half_way = ticks(0.5 * DWELL_PERIOD_S);
    let peak = after[half_way..]
        .iter()
        .map(|s| -s.yaw_rate)
        .fold(0.0, f32::max);
    let end = ticks(DWELL_PERIOD_S + DWELL_S);
    [1.0, 1.75].map(|after_s| 100.0 * -after[end + ticks(after_s)].yaw_rate / peak)
}

/// FMVSS 126's manoeuvre at every amplitude; the trace is the one that swung longest.
pub fn sine_with_dwell(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = 80.0 / 3.6 * setup.pace;
    let unit = steer_for(vehicle, setup, speed, 0.3);
    let mut worst: Option<(f32, f32, f32, Rig)> = None;
    let mut upright = 1.0f32;
    for half in 3..=13 {
        let (rig, from) = dwell(vehicle, setup, speed, unit * 0.5 * half as f32);
        let after = &rig.samples[from..];
        for s in after {
            upright = upright.min(s.roll.cos());
        }
        let [one, two] = dwell_left(after);
        if worst.as_ref().is_none_or(|w| one > w.0) {
            worst = Some((one, two, 0.5 * half as f32, rig));
        } else if let Some(w) = &mut worst {
            w.1 = w.1.max(two);
        }
    }
    let (one, two, size, rig) = worst.unwrap();
    let mut trace = Trace::new("sine_with_dwell", rig);
    trace.most(
        format!("yaw rate left after 1 s, % (worst, at {size} A)"),
        one,
        35.0,
    );
    trace.most("yaw rate left after 1.75 s, %", two, 20.0);
    trace.within("least cosine of its roll", upright, 0.9, 1.0);
    trace
}

/// The largest amplitude by itself, and what it does to the car's way.
pub fn hardest_dwell(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = 80.0 / 3.6 * setup.pace;
    let unit = steer_for(vehicle, setup, speed, 0.3);
    let (rig, from) = dwell(vehicle, setup, speed, 6.5 * unit);
    let after = &rig.samples[from..];
    let [one, two] = dwell_left(after);
    let slide = after.iter().map(|s| s.sideslip.abs()).fold(0.0, f32::max);
    // FMVSS 126, S5.2.3: 1.07 s after the steer starts.
    let aside = after[ticks(1.07) - 1].right_m - after[0].right_m;
    let mut trace = Trace::new("dwell_6_5", rig);
    trace.most("yaw rate left after 1 s, %", one, 35.0);
    trace.most("yaw rate left after 1.75 s, %", two, 20.0);
    trace.most(
        "greatest sideslip, degrees",
        slide.to_degrees(),
        f32::INFINITY,
    );
    trace.within("sideways after 1.07 s, m", aside, 1.83, f32::INFINITY);
    trace
}

/// Full steer at once and held, then the other way: whatever the assists and the grip, it stays on
/// its wheels. The trace is the drive that rolled furthest.
pub fn rollover(vehicle: &Vehicle, setup: Setup) -> Trace {
    const HELD_S: f32 = 4.0;
    let mut worst: Option<(f32, String, Rig)> = None;
    for at in [40.0, 60.0, 80.0] {
        for (assists, grip) in [(true, 1.0), (true, 1.1), (false, 1.0), (false, 1.1)] {
            let setup = Setup { grip, ..setup };
            let mut rig = Rig::new(&vehicle.desc, setup, at / 3.6, 300.0, 0.0);
            rig.cruise(Line::Straight, at / 3.6, 2.0);
            let from = rig.samples.len();
            for tick in 0..ticks(2.0 * HELD_S) {
                let mut input = steer(if tick < ticks(HELD_S) { 1.0 } else { -1.0 });
                rig.hold(&mut input, at / 3.6);
                input.assists_override = (!assists).then_some(AssistMask::NONE);
                rig.step(input);
            }
            let upright = rig.samples[from..].iter().map(|s| s.roll.cos());
            let least = upright.fold(1.0, f32::min);
            if worst.as_ref().is_none_or(|worst| least < worst.0) {
                let with = if assists { "with" } else { "without" };
                worst = Some((
                    least,
                    format!("{at} km/h {with} assists at grip {grip}"),
                    rig,
                ));
            }
        }
    }
    let (least, when, rig) = worst.unwrap();
    let mut trace = Trace::new("rollover", rig);
    trace.within(
        format!("least cosine of its roll (worst, {when})"),
        least,
        0.9,
        1.0,
    );
    trace
}

/// What a slalom is judged by.
#[derive(Clone, Copy, PartialEq)]
enum Judged {
    /// Every cone passed.
    Passes,
    /// As the first, and by its swings, which must not grow over a row of cones this long.
    Steady,
    /// Too fast for the grip there is: how it goes wrong.
    Gently,
}

/// The slalom as it is meant. Of a small change, one at a speed the changed grip still allows,
/// which must hold, and one at the speed it is meant at, which may only fail gently.
fn slaloms(vehicle: &Vehicle, setup: Setup) -> Vec<Trace> {
    let meant = vehicle.slalom_at * setup.pace;
    let changed = setup.grip != 1.0 || setup.pace != 1.0;
    let passes = |at| slalom(vehicle, setup, "slalom", at, Judged::Passes);
    match vehicle.slalom_eased {
        Some(eased) if changed => {
            let at = if setup.grip != 1.0 {
                meant * setup.grip.sqrt()
            } else {
                eased * setup.pace
            };
            let gently = slalom(vehicle, setup, "slalom_unscaled", meant, Judged::Gently);
            vec![passes(at), gently]
        }
        _ => vec![passes(meant)],
    }
}

/// Twenty cones at a speed the car has some grip left at.
pub fn long_slalom(vehicle: &Vehicle, setup: Setup) -> Trace {
    let at = vehicle.slalom_eased.unwrap_or(vehicle.slalom_at);
    slalom(vehicle, setup, "slalom_20", at, Judged::Steady)
}

/// `at` is in km/h.
fn slalom(vehicle: &Vehicle, setup: Setup, name: &'static str, at: f32, judged: Judged) -> Trace {
    let speed = at / 3.6;
    let cones = if judged == Judged::Steady { 20 } else { 10 };
    // After a long row stands one more that is not measured: the way back to the axis swings wider
    // whatever the vehicle, and here it would pass for growth.
    let more = usize::from(judged == Judged::Steady);
    /// How much wider the bot aims than he has to be: looking ahead, he cuts every corner.
    const WIDER_M: f32 = 0.3;
    /// How long after the last cone the vehicle is watched.
    const AFTER_S: f32 = 3.0;
    let (from, spacing) = (speed * 3.0 + 1.5 * vehicle.slalom_m, vehicle.slalom_m);
    let line = Line::Slalom {
        from,
        spacing,
        wide: vehicle.slalom_wide + WIDER_M,
        cones: cones + more,
    };
    let last = from + (cones + more - 1) as f32 * spacing;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, last + AFTER_S * speed, 0.0);
    while rig.now().ahead_m < last && rig.samples.len() < ticks(60.0) {
        rig.cruise(line, speed, DT * 1.5);
    }
    for _ in 0..ticks(AFTER_S) {
        rig.cruise(line, speed, DT * 1.5);
    }
    let samples = &rig.samples;
    let mut closest = f32::INFINITY;
    for cone in 0..cones {
        let ahead = from + cone as f32 * spacing;
        let side = if cone % 2 == 0 { 1.0 } else { -1.0 };
        let past = samples.iter().find(|s| s.ahead_m >= ahead);
        closest = closest.min(past.map_or(f32::NEG_INFINITY, |s| s.right_m * side));
    }
    // The widest near each cone, of the way and of the steer.
    let near = |cone: usize, of: fn(&Sample) -> f32| {
        let ahead = from + cone as f32 * spacing;
        samples
            .iter()
            .filter(|s| (s.ahead_m - ahead).abs() < 0.5 * spacing)
            .map(|s| of(s).abs())
            .fold(0.0, f32::max)
    };
    // The last three against the third to the fifth: the one furthest off, in %.
    let grown = |of: fn(&Sample) -> f32| {
        let early = (2..5).map(|cone| near(cone, of)).sum::<f32>() / 3.0;
        (cones - 3..cones)
            .map(|cone| 100.0 * (near(cone, of) / early - 1.0))
            .fold(0.0f32, |a, b| if b.abs() > a.abs() { b } else { a })
    };
    let (wider, harder) = (grown(|s| s.right_m), grown(|s| s.steer));
    let greatest = |of: fn(&Sample) -> f32| samples.iter().map(of).fold(0.0, f32::max);
    let (most, slide) = (
        greatest(|s| s.steer.abs()),
        greatest(|s| s.sideslip.abs()).to_degrees(),
    );
    let off = rig.now().right_m.abs();
    let slowest = samples.iter().map(|s| s.speed).fold(speed, f32::min);
    let mut trace = Trace::new(name, rig);
    if judged == Judged::Gently {
        trace.most("greatest sideslip, degrees", slide, 8.0);
        trace.most("off the axis 3 s after the last cone, m", off, 0.5);
        trace.most("nearest pass of a cone, m", closest, f32::INFINITY);
        return trace;
    }
    trace.within(
        "nearest pass of a cone, m",
        closest,
        vehicle.slalom_wide,
        f32::INFINITY,
    );
    trace.most("greatest steer, share of lock", most, 0.999);
    trace.within(
        "lowest speed, % of asked",
        100.0 * slowest / speed,
        95.0,
        101.0,
    );
    if judged == Judged::Steady {
        trace.within(
            "last swings against the third to fifth, %",
            wider,
            -10.0,
            10.0,
        );
        trace.most("their steer against the same, %", harder, f32::INFINITY);
    }
    trace
}

/// Rolling ground and a road of tilted slabs: the drives an uneven ground can upset, and what it
/// must not do to them.
pub fn rough(vehicle: &Vehicle, setup: Setup) -> Vec<Trace> {
    let speed = vehicle.step_at / 3.6;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 22.0 * speed, 0.0);
    rig.cruise(Line::Straight, speed, 20.0);
    let greatest = |of: fn(&Sample) -> f32| rig.samples.iter().map(of).fold(0.0, f32::max);
    let (aside, slide) = (
        greatest(|s| s.right_m.abs()),
        greatest(|s| s.sideslip.abs()),
    );
    let lost = rig
        .samples
        .windows(2)
        .map(|pair| pair[0].speed - pair[1].speed)
        .fold(0.0, f32::max);
    let mut over = Trace::new("over", rig);
    over.most("greatest drift, m", aside, 0.5);
    over.most(
        "greatest sideslip, degrees",
        slide.to_degrees(),
        vehicle.turn_sideslip,
    );
    over.most("greatest speed lost in a tick, m/s", lost, 0.5);
    let at = vehicle.slalom_eased.unwrap_or(vehicle.slalom_at);
    let mut coned = slalom(vehicle, setup, "slalom", at, Judged::Passes);
    if vehicle.slowed_by_hills && setup.ground == Ground::Seams {
        let kept = kept_of_straight(vehicle, setup, at / 3.6, &coned.rig.samples);
        let speed = coned
            .measures
            .iter_mut()
            .find(|m| m.what.starts_with("lowest speed"));
        let speed = speed.unwrap();
        speed.what = "lowest speed, % of that driven straight".to_string();
        (speed.value, speed.most) = (kept, f32::INFINITY);
    }
    let mut out = vec![
        over,
        coned,
        turn(vehicle, setup, "brake_in_turn", vehicle.turn_brake),
        stop(vehicle, setup),
    ];
    if vehicle.desc.engine.is_some() {
        out.push(turn(vehicle, setup, "lift_in_turn", 0.0));
    }
    out
}

/// The least share, in %, of the speed that the vehicle has at the same place driven straight.
fn kept_of_straight(vehicle: &Vehicle, setup: Setup, speed: f32, drive: &[Sample]) -> f32 {
    let to = drive.last().unwrap().ahead_m;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, to, 0.0);
    while rig.now().ahead_m < to && rig.samples.len() < ticks(90.0) {
        rig.cruise(Line::Straight, speed, DT * 1.5);
    }
    let mut least = f32::INFINITY;
    let mut there = rig.samples.iter().peekable();
    for s in drive {
        while there.next_if(|t| t.ahead_m < s.ahead_m).is_some() {}
        if let Some(t) = there.peek() {
            least = least.min(100.0 * s.speed / t.speed);
        }
    }
    least
}

pub fn straight(vehicle: &Vehicle, setup: Setup) -> Trace {
    let driven = vehicle.desc.engine.is_some();
    let (speed, slope) = if driven {
        (vehicle.straight_at / 3.6 * setup.pace, 0.0)
    } else {
        let speed = vehicle.straight_at / 3.6;
        (speed * setup.pace, slope_for(vehicle, speed))
    };
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 64.0 * speed, slope);
    // Hands that shake are on the wheel: then the bot keeps to the line.
    let steered = setup.noise > 0.0;
    for _ in 0..ticks(60.0) {
        let mut input = steer(if steered {
            rig.follow(Line::Straight)
        } else {
            0.0
        });
        if driven {
            rig.hold(&mut input, speed);
        }
        rig.step(input);
    }
    let aside = rig
        .samples
        .iter()
        .map(|s| s.right_m.abs())
        .fold(0.0, f32::max);
    let swing = |part: &[Sample]| {
        let of = |f: fn(f32, f32) -> f32, from| part.iter().map(|s| s.yaw_rate).fold(from, f);
        of(f32::max, f32::NEG_INFINITY) - of(f32::min, f32::INFINITY)
    };
    let shake = |part: &[Sample]| mean(part, |s| s.yaw_rate * s.yaw_rate).sqrt();
    let (early, late) = rig.samples.split_at(ticks(30.0));
    let grown = shake(late) / shake(early);
    let first = swing(&rig.samples[60..660]);
    let last = swing(&rig.samples[rig.samples.len() - 600..]);
    let mut trace = Trace::new("straight", rig);
    trace.most("greatest drift, m", aside, 0.5);
    if steered {
        trace.most("RMS yaw rate, last 30 s over the first", grown, 1.25);
        return trace;
    }
    trace.most(
        "yaw rate's swing in the last 10 s, rad/s",
        last,
        first.max(0.001),
    );
    trace
}

/// The slope a vehicle without an engine keeps a speed on, from its drag and rolling resistance.
fn slope_for(vehicle: &Vehicle, speed: f32) -> f32 {
    let aero = &vehicle.desc.aero;
    let drag = 0.6125 * aero.drag_coefficient * aero.frontal_area_m2 * speed * speed;
    let rolling = vehicle.desc.axles[0].wheel.tyre.rolling_resistance;
    (drag / (vehicle.desc.chassis.mass_kg * G) + rolling).asin()
}

/// Released on a slope of 10 degrees.
pub fn let_go(vehicle: &Vehicle, setup: Setup) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 0.0, 900.0, 10.0f32.to_radians());
    for _ in 0..ticks(60.0) {
        rig.step(steer(0.0));
    }
    let slope = 10.0f32.to_radians().cos();
    // The rig measures along the level.
    let end = rig.now().speed / slope * 3.6;
    let mut trace = Trace::new("let_go", rig);
    trace.target("final speed on 10 degrees, km/h", end, 50.0);
    trace
}

/// Bobs and the time to rest of a body that came down at `from`, against how it stood at rest.
fn settling(trace: &mut Trace, from: usize, rest: Sample) {
    let wheels = trace.rig.desc.wheel_count();
    let after = &trace.rig.samples[from..];
    let down = after.iter().position(|s| s.grounded == wheels).unwrap_or(0);
    let after = &after[down..];
    let off = |s: &Sample| s.height_m - rest.height_m;
    let bobs = after
        .windows(3)
        .filter(|w| off(&w[1]) > 0.005 && off(&w[1]) >= off(&w[0]) && off(&w[1]) > off(&w[2]))
        .count();
    let still = after
        .iter()
        .rposition(|s| {
            off(s).abs() > 0.005
                || (s.pitch - rest.pitch).abs() > 0.5f32.to_radians()
                || (s.roll - rest.roll).abs() > 0.5f32.to_radians()
        })
        .map_or(0.0, |tick| (tick + 1) as f32 * DT);
    trace.most("bobs", bobs as f32, 2.0);
    trace.most("settled after, s", still, 1.5);
}

pub fn bump(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = vehicle.bump_at / 3.6 * setup.pace;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 200.0, 0.0);
    rig.bump(4.0 * speed, vehicle.bump_m, 0.4);
    let base = vehicle.desc.axles.last().unwrap().position[2];
    let mut rest = Sample::default();
    let mut over = None;
    for _ in 0..ticks(9.0) {
        rig.cruise(Line::Straight, speed, DT * 1.5);
        let now = rig.now();
        if now.ahead_m < 4.0 * speed - 5.0 {
            rest = now;
        }
        // The back wheels are off it.
        if over.is_none() && now.ahead_m > 4.0 * speed + base + 0.4 {
            over = Some(rig.samples.len());
        }
    }
    let mut trace = Trace::new("bump", rig);
    settling(&mut trace, over.unwrap(), rest);
    trace
}

pub fn drop(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = vehicle.bump_at / 3.6 * setup.pace;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 200.0, 0.0);
    rig.cruise(Line::Straight, speed, 3.0);
    let rest = rig.now();
    rig.lift(vehicle.drop_m);
    let from = rig.samples.len();
    rig.cruise(Line::Straight, speed, 0.1);
    let down = rig.samples.len();
    rig.cruise(Line::Straight, speed, 5.0);
    let wheels = vehicle.desc.wheel_count();
    let landed = rig.samples[down..]
        .iter()
        .position(|s| s.grounded == wheels);
    let from = landed.map_or(from, |tick| down + tick);
    let mut trace = Trace::new("drop", rig);
    settling(&mut trace, from, rest);
    trace
}

/// What a driver starts a slide with.
#[derive(Clone, Copy, Debug)]
pub enum Upset {
    Throttle,
    Lift,
    /// Pulled for as long as the vehicle needs at most.
    Handbrake,
}

/// Assists off: can the driver make it slide, and catch it? Where the ground holds more than the
/// second gear can break loose, he may lift, or pull the handbrake.
pub fn power_slide(vehicle: &Vehicle, setup: Setup) -> Trace {
    let ways: &[Upset] = if setup.grip > 1.0 {
        &[Upset::Throttle, Upset::Lift, Upset::Handbrake]
    } else {
        vehicle.upsets
    };
    let mut best: Option<(f32, f32, Upset, Rig)> = None;
    for &way in ways {
        let (most, caught, rig) = catch(vehicle, setup, way);
        if best.as_ref().is_none_or(|best| most > best.0) {
            best = Some((most, caught, way, rig));
        }
        if most > 10.0 {
            break;
        }
    }
    let (most, caught, way, rig) = best.unwrap();
    let mut trace = Trace::new("power_slide", rig);
    let way = format!("{way:?}").to_lowercase();
    trace.within(
        format!("sideslip reached by {way}, degrees"),
        most,
        10.0,
        90.0,
    );
    trace.most("caught to under 3 degrees after, s", caught, 3.0);
    trace
}

/// The greatest sideslip in degrees, how long it took to catch, and the drive.
fn catch(vehicle: &Vehicle, setup: Setup, way: Upset) -> (f32, f32, Rig) {
    let mut rig = Rig::new(&vehicle.desc, setup, 60.0 / 3.6, 200.0, 0.0);
    let speed = 60.0 / 3.6 * setup.pace;
    let line = Line::Circle(speed * speed / (0.6 * G * setup.grip));
    let bare = |mut input: VehicleInput| {
        input.assists_override = Some(AssistMask::NONE);
        input
    };
    for _ in 0..ticks(5.0) {
        let mut input = steer(rig.follow(line));
        rig.hold(&mut input, speed);
        rig.step(bare(input));
    }
    let held = mean(&rig.samples[rig.samples.len() - 30..], |s| s.steer);
    let sliding = |s: Sample| s.sideslip.abs().to_degrees();
    let mut most = 0.0f32;
    for tick in 0..ticks(4.0) {
        let mut input = steer(held);
        match way {
            Upset::Throttle => input.throttle = 1.0,
            Upset::Lift => {}
            Upset::Handbrake => input.handbrake = tick < ticks(vehicle.handbrake_s),
        }
        most = most.max(sliding(rig.step(bare(input))));
        if most > 10.0 {
            break;
        }
    }
    let lock = vehicle.desc.axles[0].max_steer_rad;
    let mut caught = f32::INFINITY;
    if most > 10.0 {
        let from = rig.samples.len();
        for _ in 0..ticks(5.0) {
            let now = rig.now();
            // Towards where it goes, less for a turn that already comes back.
            let input = steer((now.sideslip - 0.15 * now.yaw_rate) / lock);
            rig.step(bare(input));
        }
        let after = &rig.samples[from..];
        most = after.iter().copied().map(sliding).fold(most, f32::max);
        caught = after
            .iter()
            .rposition(|s| sliding(*s) > 3.0)
            .map_or(0.0, |tick| (tick + 1) as f32 * DT);
    }
    (most, caught, rig)
}
