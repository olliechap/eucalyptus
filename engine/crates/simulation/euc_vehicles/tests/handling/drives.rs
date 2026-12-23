//! The manoeuvres, and what is measured of each. How is written in the build spec under VEH-06,
//! "How each trace is measured", which came before any of them was run.

use euc_vehicles::{examples, AssistMask, VehicleDesc, VehicleInput};

use crate::rig::{Line, Rig, Sample, Setup, DT, G};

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
    /// km/h throughout.
    stop_from: f32,
    stop_m: f32,
    skid_pad_m: f32,
    skid_pad_g: f32,
    circle_m: f32,
    circle_to_g: f32,
    roll: (f32, f32),
    step_at: f32,
    turn_g: f32,
    turn_brake: f32,
    turn_sideslip: f32,
    slalom_at: f32,
    slalom_m: f32,
    slalom_wide: f32,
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
        stop_from: 100.0,
        stop_m: 40.0,
        skid_pad_m: 40.0,
        skid_pad_g: 0.93,
        circle_m: 60.0,
        circle_to_g: 0.8,
        roll: (2.0, 6.0),
        circle_targets: Some((2.0, 4.0)),
        step_at: 80.0,
        turn_g: 0.6,
        turn_brake: 0.4,
        turn_sideslip: 8.0,
        slalom_at: 60.0,
        slalom_m: 18.0,
        slalom_wide: 1.1,
        bump_at: 50.0,
        bump_m: 0.1,
        drop_m: 1.0,
    }
}

pub fn cart() -> Vehicle {
    Vehicle {
        name: "cart",
        desc: examples::gravity_cart().unwrap(),
        stop_from: 40.0,
        stop_m: 17.0,
        skid_pad_m: 10.0,
        skid_pad_g: 0.95,
        circle_m: 10.0,
        circle_to_g: 0.7,
        roll: (0.0, 2.0),
        circle_targets: None,
        step_at: 30.0,
        turn_g: 0.5,
        turn_brake: 0.5,
        turn_sideslip: 15.0,
        slalom_at: 30.0,
        slalom_m: 9.0,
        slalom_wide: 0.6,
        bump_at: 20.0,
        bump_m: 0.03,
        drop_m: 0.3,
    }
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

/// Every trace of one vehicle.
pub fn all(vehicle: &Vehicle, setup: Setup) -> Vec<Trace> {
    let mut out = Vec::new();
    let driven = vehicle.desc.engine.is_some();
    if driven {
        out.push(launch(vehicle, setup));
        out.push(shifts(vehicle, setup));
        out.push(sine_with_dwell(vehicle, setup));
        out.push(response(vehicle, setup));
        out.push(turn(vehicle, setup, "lift_in_turn", 0.0));
        out.push(turn(vehicle, setup, "brake_in_turn", vehicle.turn_brake));
        out.push(catch(vehicle, setup, "power_slide", 1.0));
    } else {
        out.push(let_go(vehicle, setup));
        out.push(turn(vehicle, setup, "brake_in_turn", vehicle.turn_brake));
    }
    out.push(stop(vehicle, setup));
    out.push(skid_pad(vehicle, setup));
    out.push(circle(vehicle, setup));
    out.push(step_steer(vehicle, setup));
    out.push(slalom(vehicle, setup));
    out.push(straight(vehicle, setup));
    out.push(bump(vehicle, setup));
    out.push(drop(vehicle, setup));
    out
}

pub fn launch(vehicle: &Vehicle, setup: Setup) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 0.0, 3800.0, 0.0);
    for _ in 0..60 {
        rig.step(VehicleInput::default());
    }
    let (mut to_100, mut slip) = (f32::NAN, 0.0f32);
    // As long as physics' frame around the origin reaches, 4,096 m.
    for tick in 1..=ticks(70.0) {
        let mut input = VehicleInput {
            steer: rig.follow(Line::Straight),
            ..VehicleInput::default()
        };
        input.throttle = 1.0;
        let now = rig.step(input);
        if to_100.is_nan() {
            if tick > ticks(0.5) {
                slip = slip.max(now.slip[2].max(now.slip[3]));
            }
            if now.speed >= 100.0 / 3.6 {
                to_100 = tick as f32 * DT;
            }
        }
    }
    let top = rig.now().speed * 3.6;
    let mut trace = Trace::new("launch", rig);
    trace.target("0 to 100 km/h, s", to_100, 7.5);
    trace.steady(to_100);
    trace.target("top speed, km/h", top, 235.0);
    trace.most("greatest slip after 0.5 s", slip, 0.2);
    trace
}

pub fn shifts(vehicle: &Vehicle, setup: Setup) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 0.0, 1500.0, 0.0);
    for tick in 0..ticks(40.0) {
        let now = rig.now();
        let mut input = steer(0.0);
        let launched = rig
            .samples
            .iter()
            .position(|s| s.speed > 100.0 / 3.6)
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
    let braked: Vec<usize> = vehicle
        .desc
        .axles
        .iter()
        .enumerate()
        .filter(|(_, axle)| axle.brake_torque_nm > 0.0)
        .flat_map(|(axle, _)| [2 * axle, 2 * axle + 1])
        .collect();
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
    trace.target(
        format!("{} to 0 km/h, m", vehicle.stop_from),
        nominal,
        vehicle.stop_m,
    );
    trace.steady(distance / ideal);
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
    let mut speed = (0.6 * G * radius).sqrt();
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
        trace.target("understeer gradient on target", gradient, understeer);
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

pub fn step_steer(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = vehicle.step_at / 3.6 * setup.pace;
    let share = steer_for(vehicle, setup, speed, 0.4);
    let (rig, from) = steered(vehicle, setup, speed, share, 4.0);
    let after = &rig.samples[from..];
    let settled = mean(&after[after.len() - 30..], |s| s.yaw_rate);
    // Between the two ticks where it passes it: a tick is a tenth of this.
    let wanted = 0.9 * settled;
    let at_90 = after
        .windows(2)
        .position(|pair| pair[1].yaw_rate >= wanted)
        .map_or(f32::INFINITY, |tick| {
            let [from, to] = [after[tick].yaw_rate, after[tick + 1].yaw_rate];
            (tick as f32 + 1.0 + (wanted - from) / (to - from)) * DT
        });
    let peak = after.iter().map(|s| s.yaw_rate).fold(0.0, f32::max);
    let still = after
        .iter()
        .rposition(|s| (s.yaw_rate / settled - 1.0).abs() > 0.05)
        .map_or(0.0, |tick| (tick + 2) as f32 * DT);
    let mut trace = Trace::new("step_steer", rig);
    trace.most("to 90 % of the yaw rate, s", at_90, 0.35);
    trace.steady(at_90);
    trace.most("overshoot, %", 100.0 * (peak / settled - 1.0), 15.0);
    trace.steady(peak / settled);
    trace.most("settled after, s", still, 1.0);
    trace
}

/// The throttle closes in a steady turn, with a brake or without.
pub fn turn(vehicle: &Vehicle, setup: Setup, name: &'static str, brake: f32) -> Trace {
    let speed = vehicle.step_at / 3.6 * setup.pace;
    let share = steer_for(vehicle, setup, speed, vehicle.turn_g);
    let (mut rig, _) = steered(vehicle, setup, speed, share, 4.0);
    let end = &rig.samples[rig.samples.len() - 30..];
    let (turning, sliding) = (mean(end, |s| s.yaw_rate), mean(end, |s| s.sideslip));
    let from = rig.samples.len();
    for _ in 0..ticks(3.0) {
        let mut input = steer(share);
        // Down to a walk, and then the brake is let go.
        input.brake = if rig.now().speed > 2.0 { brake } else { 0.0 };
        rig.step(input);
    }
    let after = &rig.samples[from..];
    let peak = after.iter().map(|s| s.yaw_rate).fold(0.0, f32::max);
    let slide = after.iter().map(|s| s.sideslip.abs()).fold(0.0, f32::max);
    let then = after[ticks(1.5)];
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
    trace.most(
        "yaw rate 1.5 s later, % of before",
        100.0 * then.yaw_rate / turning,
        100.0,
    );
    trace.most(
        "sideslip 1.5 s later, degrees off before",
        (then.sideslip - sliding).to_degrees().abs(),
        2.0,
    );
    trace
}

/// FMVSS 126's manoeuvre at every amplitude; the trace is the one that swung longest.
pub fn sine_with_dwell(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = 80.0 / 3.6 * setup.pace;
    let unit = steer_for(vehicle, setup, speed, 0.3);
    let (period, dwell) = (1.0 / 0.7, 0.5);
    let mut worst: Option<(f32, f32, f32, Rig)> = None;
    let mut upright = 1.0f32;
    for half in 3..=13 {
        let size = unit * 0.5 * half as f32;
        let mut rig = Rig::new(&vehicle.desc, setup, speed, 200.0, 0.0);
        rig.cruise(Line::Straight, speed, 2.0);
        let from = rig.samples.len();
        for tick in 0..ticks(period + dwell + 2.5) {
            let t = tick as f32 * DT;
            let phase = if t < 0.75 * period {
                t
            } else {
                (t - dwell).max(0.75 * period)
            };
            let turned = if phase < period {
                (std::f32::consts::TAU * phase / period).sin()
            } else {
                0.0
            };
            rig.step(steer(size * turned));
        }
        let after = &rig.samples[from..];
        for s in after {
            upright = upright.min(s.roll.cos());
        }
        // The second peak is after the steer reversed.
        let half_way = ticks(0.5 * period);
        let peak = after[half_way..]
            .iter()
            .map(|s| -s.yaw_rate)
            .fold(0.0, f32::max);
        let end = ticks(period + dwell);
        let left = |after_s: f32| 100.0 * -after[end + ticks(after_s)].yaw_rate / peak;
        let (one, two) = (left(1.0), left(1.75));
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

pub fn slalom(vehicle: &Vehicle, setup: Setup) -> Trace {
    let speed = vehicle.slalom_at / 3.6 * setup.pace;
    const CONES: usize = 10;
    /// How much wider the bot aims than he has to be: looking ahead, he cuts every corner.
    const WIDER_M: f32 = 0.3;
    let (from, spacing) = (speed * 3.0 + 1.5 * vehicle.slalom_m, vehicle.slalom_m);
    let line = Line::Slalom {
        from,
        spacing,
        wide: vehicle.slalom_wide + WIDER_M,
        cones: CONES,
    };
    let way = from + (CONES as f32 + 0.5) * spacing;
    let mut rig = Rig::new(&vehicle.desc, setup, speed, way, 0.0);
    while rig.now().ahead_m < way && rig.samples.len() < ticks(60.0) {
        rig.cruise(line, speed, DT * 1.5);
    }
    let mut closest = f32::INFINITY;
    for cone in 0..CONES {
        let ahead = from + cone as f32 * spacing;
        let side = if cone % 2 == 0 { 1.0 } else { -1.0 };
        let past = rig.samples.iter().find(|s| s.ahead_m >= ahead);
        closest = closest.min(past.map_or(f32::NEG_INFINITY, |s| s.right_m * side));
    }
    let most = rig
        .samples
        .iter()
        .map(|s| s.steer.abs())
        .fold(0.0, f32::max);
    let slowest = rig.samples.iter().map(|s| s.speed).fold(speed, f32::min);
    let mut trace = Trace::new("slalom", rig);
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
    trace
}

pub fn straight(vehicle: &Vehicle, setup: Setup) -> Trace {
    let driven = vehicle.desc.engine.is_some();
    let (speed, slope) = if driven {
        (130.0 / 3.6 * setup.pace, 0.0)
    } else {
        (40.0 / 3.6 * setup.pace, slope_for(vehicle, 40.0 / 3.6))
    };
    let mut rig = Rig::new(&vehicle.desc, setup, speed, 64.0 * speed, slope);
    for _ in 0..ticks(60.0) {
        let mut input = steer(0.0);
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
    let first = swing(&rig.samples[60..660]);
    let last = swing(&rig.samples[rig.samples.len() - 600..]);
    let mut trace = Trace::new("straight", rig);
    trace.most("greatest drift, m", aside, 0.5);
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
    let after = &trace.rig.samples[from..];
    let down = after.iter().position(|s| s.grounded == 4).unwrap_or(0);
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
    let base = vehicle.desc.axles[1].position[2];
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
    let landed = rig.samples[down..].iter().position(|s| s.grounded == 4);
    let from = landed.map_or(from, |tick| down + tick);
    let mut trace = Trace::new("drop", rig);
    settling(&mut trace, from, rest);
    trace
}

/// Assists off: can the driver make it slide, and catch it?
pub fn catch(vehicle: &Vehicle, setup: Setup, name: &'static str, throttle: f32) -> Trace {
    let mut rig = Rig::new(&vehicle.desc, setup, 60.0 / 3.6, 200.0, 0.0);
    let speed = 60.0 / 3.6 * setup.pace;
    let line = Line::Circle(speed * speed / (0.6 * G));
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
    for _ in 0..ticks(4.0) {
        let mut input = steer(held);
        input.throttle = throttle;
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
    let mut trace = Trace::new(name, rig);
    trace.within("sideslip reached, degrees", most, 10.0, 90.0);
    trace.most("caught to under 3 degrees after, s", caught, 3.0);
    trace
}
