//! The drivetrain: engine, clutch, gearbox and differentials, down to the wheels' spin (vehicles
//! spec, Drivetrain; module decision VEH-D3).
//!
//! Each substep solves the speeds at its end. Every wheel and the engine is a rotating mass with
//! torques that grow with its own speed (the tyre, the engine's braking), and what joins them can
//! carry only so much torque: a brake holds its wheel, a differential's lock holds its two
//! outputs together, the clutch holds the engine to the wheels. The unknowns are the torques of
//! those couplings. Each is found exactly with the others held, brakes and all, and a few rounds
//! settle them against each other: an axle's lock and the clutch hardly meet, because one turns
//! its wheels against each other and the other turns them together.
//!
//! Nothing here reads physics: `wheels` says how each tyre answers its wheel's spin.

use serde::{Deserialize, Serialize};

use crate::desc::{sample_curve, DiffKind, DiffLocation, GearboxDesc, MAX_WHEELS};
use crate::hull::Propeller;
use crate::wheels::within;
use crate::{GearRequest, VehicleDesc, VehicleInput};

const RAD_S_PER_RPM: f32 = std::f32::consts::PI / 30.0;

/// Radians per second as revolutions per minute.
pub(crate) fn rpm(rad_s: f32) -> f32 {
    rad_s / RAD_S_PER_RPM
}
/// What a clutch carries when the description leaves it open, as a share of the engine's peak
/// torque: enough that it slips only while it takes up.
const DEFAULT_CLUTCH: f32 = 1.5;
/// The share of a shift its clutch takes to open. Opened at once, the bend of the driven tyres
/// springs back and pulls the vehicle up.
const LET_GO: f32 = 0.25;
/// Rounds over the couplings in a substep, at most, and steps to find one of them.
const ROUNDS: usize = 8;
const STEPS: usize = 4;

/// The part of a vehicle's state that is not a wheel's. It carries over from step to step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drivetrain {
    /// The engine's speed in radians per second; [`Drivetrain::engine_rpm`] in rpm.
    pub engine_rad_s: f32,
    /// -1 reverse, 0 neutral, 1 and up forward. During a shift, the gear shifted to. A vehicle
    /// starts in neutral; without a gearbox it is always 0.
    pub gear: i8,
    /// How much of a shift is left. Until it is over the clutch is open, or opening.
    pub shift_left_s: f32,
    /// What went through the gearbox's output as the shift began. The opening clutch lets go of it
    /// over the shift's first quarter; shifting up, the engine's lost speed pays for it.
    pub letting_go_nm: f32,
    /// The last gear asked for during a shift, which the box takes once it is over.
    pub asked: GearRequest,
    /// What the engine gives, as a share of its full torque at this speed: a result, for
    /// telemetry.
    pub load: f32,
    /// The mean torque through the clutch in the last step, positive when the engine drives: what
    /// the next shift lets go of.
    pub clutch_nm: f32,
}

impl Drivetrain {
    pub fn engine_rpm(&self) -> f32 {
        rpm(self.engine_rad_s)
    }
}

/// The engine as the step reads it: in radians per second.
#[derive(Clone, Copy, Debug)]
struct Motor {
    idle: f32,
    redline: f32,
    inertia: f32,
    brake_nm: f32,
    /// The most its curve gives.
    peak_nm: f32,
    electric: bool,
    /// What the clutch carries, and the speed from which it carries all of it.
    clutch_nm: f32,
    taken_up: f32,
}

/// A coupling that holds two sides of a differential to one speed, as far as its torque goes.
#[derive(Clone, Copy, Debug)]
struct Lock {
    /// The wheels on both sides and how a unit of its torque reaches each: the second side's are
    /// negative.
    wheels: [(u8, f32); 4],
    count: u8,
    /// `None` for a locked differential, else its preload and its share of the input torque.
    slips: Option<(f32, f32)>,
    /// How much of the engine's torque goes through this differential.
    share: f32,
}

/// A description's drivetrain laid out for the step, once per model.
#[derive(Clone, Debug)]
pub(crate) struct Driveline {
    motor: Option<Motor>,
    /// How much of the gearbox's torque each wheel gets while no differential locks. The
    /// gearbox's output turns at the wheels' mean by the same shares.
    shares: [f32; MAX_WHEELS],
    locks: Vec<Lock>,
}

impl Driveline {
    /// The engine's speed at its redline and what its clutch carries; nothing without an engine.
    pub fn redline_and_clutch(&self) -> Option<(f32, f32)> {
        let motor = self.motor.as_ref()?;
        Some((motor.redline, motor.clutch_nm))
    }

    /// What each wheel gets of the gearbox's torque.
    pub fn shares(&self) -> &[f32; MAX_WHEELS] {
        &self.shares
    }

    /// The most that comes out of the gearbox in a forward gear, from 1, with its output turning at
    /// `output`, and the inertia of what turns with it there. `None` past the redline. An engine
    /// slower than its clutch closes at is held at that speed by the clutch.
    pub fn pull(&self, desc: &VehicleDesc, gear: i8, output: f32) -> Option<(f32, f32)> {
        let motor = self.motor.as_ref()?;
        let gearbox = desc.gearbox.as_ref();
        let ratio = ratio(gearbox, gear);
        let turns = output * ratio;
        if ratio <= 0.0 || turns > motor.redline {
            return None;
        }
        let slips = gearbox.is_some() && !motor.electric;
        let state = Drivetrain {
            engine_rad_s: if slips {
                turns.max(motor.taken_up)
            } else {
                turns
            },
            ..Drivetrain::default()
        };
        let mut torque = full_torque(desc, &state);
        if slips {
            torque = torque.min(motor.clutch_nm);
        }
        Some((torque * ratio, motor.inertia * ratio * ratio))
    }

    /// How much of what it gives where its clutch closes an engine that has not got there gives.
    pub fn slipping(&self, desc: &VehicleDesc, state: &Drivetrain) -> f32 {
        let Some(motor) = &self.motor else { return 1.0 };
        if motor.electric || state.engine_rad_s >= motor.taken_up {
            return 1.0;
        }
        let closed = Drivetrain {
            engine_rad_s: motor.taken_up,
            ..Drivetrain::default()
        };
        let most = full_torque(desc, &closed);
        if most > 0.0 {
            (full_torque(desc, state) / most).clamp(0.1, 1.0)
        } else {
            1.0
        }
    }

    /// What the engine holds the gearbox's output back with in a forward gear, its throttle closed
    /// and the output turning at `output`: 0 at its idling speed and below, and in neutral.
    pub fn held_back(&self, desc: &VehicleDesc, gear: i8, output: f32) -> f32 {
        let Some(motor) = &self.motor else { return 0.0 };
        let ratio = ratio(desc.gearbox.as_ref(), gear).max(0.0);
        let turns = output * ratio;
        if turns <= motor.idle {
            return 0.0;
        }
        motor.brake_nm * (turns / motor.redline) * ratio
    }

    pub fn new(desc: &VehicleDesc) -> Self {
        let motor = desc.engine.as_ref().map(|engine| {
            let peak = engine.torque_curve.iter().fold(0.0f32, |m, p| m.max(p.y));
            let gearbox = desc.gearbox.as_ref();
            let idle = engine.idle_rpm;
            let taken_up = gearbox
                .map(|g| g.downshift_rpm)
                .filter(|rpm| *rpm > idle)
                .unwrap_or(2.0 * idle);
            Motor {
                idle: idle * RAD_S_PER_RPM,
                redline: engine.redline_rpm * RAD_S_PER_RPM,
                inertia: engine.inertia,
                brake_nm: engine.engine_brake_nm,
                peak_nm: peak,
                electric: engine.electric,
                clutch_nm: gearbox
                    .map(|g| g.clutch_torque_nm)
                    .filter(|nm| *nm > 0.0)
                    .unwrap_or(DEFAULT_CLUTCH * peak),
                taken_up: taken_up * RAD_S_PER_RPM,
            }
        });
        let mut shares = [0.0; MAX_WHEELS];
        // Each axle's first wheel and how many it has.
        let mut axles = Vec::with_capacity(desc.axles.len());
        let mut first = 0;
        for axle in &desc.axles {
            let count = axle.wheel_count();
            axles.push((first, count));
            for share in &mut shares[first..first + count] {
                *share = axle.drive_share / count as f32;
            }
            first += count;
        }
        let side = |axle: usize, sign: f32| {
            let (first, count) = axles[axle];
            (first..first + count).map(move |wheel| (wheel as u8, sign / count as f32))
        };
        let mut locks = Vec::new();
        for diff in &desc.differentials {
            let slips = match diff.kind {
                DiffKind::Open => continue,
                DiffKind::Locked => None,
                DiffKind::LimitedSlip => Some((diff.preload_nm, diff.lock_ratio)),
            };
            let mut join = |ends: &mut dyn Iterator<Item = (u8, f32)>, share: f32| {
                let mut lock = Lock {
                    wheels: [(0, 0.0); 4],
                    count: 0,
                    slips,
                    share,
                };
                for end in ends {
                    lock.wheels[usize::from(lock.count)] = end;
                    lock.count += 1;
                }
                locks.push(lock);
            };
            match diff.location {
                DiffLocation::Axle(axle) => {
                    let axle = usize::from(axle);
                    let first = axles[axle].0 as u8;
                    join(
                        &mut [(first, 1.0), (first + 1, -1.0)].into_iter(),
                        desc.axles[axle].drive_share,
                    );
                }
                DiffLocation::Centre => {
                    // Each driven axle to the next.
                    let driven: Vec<usize> = (0..axles.len())
                        .filter(|axle| desc.axles[*axle].drive_share > 0.0)
                        .collect();
                    for pair in driven.windows(2) {
                        join(&mut side(pair[0], 1.0).chain(side(pair[1], -1.0)), 1.0);
                    }
                }
            }
        }
        Self {
            motor,
            shares,
            locks,
        }
    }

    /// The gearbox output's speed for these wheel speeds.
    fn output(&self, spin: &[f32]) -> f32 {
        spin.iter().zip(&self.shares).map(|(w, s)| w * s).sum()
    }
}

/// Engine speed over the gearbox output's; 0 in neutral, negative in reverse.
fn ratio(gearbox: Option<&GearboxDesc>, gear: i8) -> f32 {
    let Some(gearbox) = gearbox else { return 1.0 };
    match gear {
        0 => 0.0,
        1.. => gearbox
            .ratios
            .get(gear as usize - 1)
            .map_or(0.0, |ratio| ratio * gearbox.final_drive),
        _ => -gearbox.reverse_ratio * gearbox.final_drive,
    }
}

/// The engine speed an automatic shifts up from `gear` at: `upshift_rpm` at full throttle, and
/// with it closed as soon as the next gear is clear of the shift down.
fn upshift_rpm(gearbox: &GearboxDesc, gear: i8, throttle: f32) -> f32 {
    let step = ratio(Some(gearbox), gear) / ratio(Some(gearbox), gear + 1);
    let gentle = gearbox.downshift_rpm * step * gearbox.shift_gap;
    gentle + (gearbox.upshift_rpm.max(gentle) - gentle) * throttle
}

/// The gear the box should be in: what the driver asks for, or what an automatic picks. `output`
/// is the speed of the gearbox's output.
fn pick_gear(
    gearbox: &GearboxDesc,
    motor: &Motor,
    gear: i8,
    input: &VehicleInput,
    request: GearRequest,
    output: f32,
) -> i8 {
    // At most 32 (validation).
    let top = gearbox.ratios.len() as i8;
    let turns = |gear: i8| output * ratio(Some(gearbox), gear) / RAD_S_PER_RPM;
    // A gear that would turn the engine past its redline, or backwards faster than a clutch
    // takes up, is refused.
    let backwards = motor.idle.max(0.1 * motor.redline) / RAD_S_PER_RPM;
    let redline = motor.redline / RAD_S_PER_RPM;
    let fits = |gear: i8| {
        gear == 0
            || (ratio(Some(gearbox), gear) != 0.0 && (-backwards..=redline).contains(&turns(gear)))
    };
    let asked = match request {
        GearRequest::None => None,
        GearRequest::Up => Some(gear.saturating_add(1)),
        GearRequest::Down => Some(gear.saturating_sub(1)),
        GearRequest::Set(to) => Some(to.clamp(-1, i32::from(top)) as i8),
    };
    if let Some(asked) = asked {
        let asked = asked.clamp(-1, top);
        return if fits(asked) { asked } else { gear };
    }
    if !gearbox.automatic {
        return gear;
    }
    // Under braking it holds its gear, as with the throttle down.
    let eager = if input.brake > 0.0 {
        1.0
    } else {
        input.throttle
    };
    match gear {
        // It pulls away by itself, in the lowest gear that suits the speed.
        0 if input.throttle > 0.0 => (1..top)
            .find(|gear| turns(*gear) < upshift_rpm(gearbox, *gear, eager))
            .unwrap_or(top),
        1.. if gear < top && turns(gear) > upshift_rpm(gearbox, gear, eager) => gear + 1,
        2.. if turns(gear) < gearbox.downshift_rpm && fits(gear - 1) => gear - 1,
        _ => gear,
    }
}

/// How one wheel answers a torque: at the end of the substep it turns at
/// `(push + torque) / drag`, less what its brake takes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Axis {
    /// What resists a change of speed, per radian per second: inertia over the substep, and the
    /// tyre. Positive.
    pub drag: f32,
    /// The torque that is there already, with the wheel's own momentum over the substep.
    pub push: f32,
    /// The most torque the brake and the rolling resistance hold it with.
    pub hold: f32,
    /// ABS: the speed the brake does not take the wheel below, or above for one that rolls
    /// backwards. 0 for a brake that may lock it.
    pub least: f32,
}

impl Axis {
    /// The speed under a torque, and how much of a further one it follows.
    fn turn(&self, torque: f32) -> (f32, f32) {
        let free = self.push + torque;
        if self.least != 0.0 {
            let way = 1.0f32.copysign(self.least);
            let (free, least) = (free * way / self.drag, self.least * way);
            let held = free - self.hold / self.drag;
            // Slower than that by itself, the wheel is let go.
            return if held > least {
                (held * way, 1.0 / self.drag)
            } else if free < least {
                (free * way, 1.0 / self.drag)
            } else {
                (self.least, 0.0)
            };
        }
        if free.abs() <= self.hold {
            return (0.0, 0.0);
        }
        (
            (free - self.hold.copysign(free)) / self.drag,
            1.0 / self.drag,
        )
    }
}

/// The engine over one substep, against the clutch's torque.
struct EngineAxis {
    drag: f32,
    push: f32,
    /// The throttle's torque, and the most the idle control adds to it.
    given: f32,
    idling: f32,
    idle: f32,
    redline: f32,
    electric: bool,
}

impl EngineAxis {
    /// The speed while the clutch takes `clutch`, and how much of a further torque it follows.
    fn turn(&self, clutch: f32) -> (f32, f32) {
        let left = self.push - clutch;
        let slope = 1.0 / self.drag;
        let full = (left + self.given) * slope;
        // The limiter takes back as much of the throttle as passes the redline.
        if full > self.redline {
            let cut = left * slope;
            return if cut > self.redline {
                (cut, slope)
            } else {
                (self.redline, 0.0)
            };
        }
        if self.electric {
            return (full, slope);
        }
        if full < self.idle {
            let kept = full + self.idling * slope;
            return if kept >= self.idle {
                (self.idle, 0.0)
            } else if kept > 0.0 {
                (kept, slope)
            } else {
                (0.0, 0.0)
            };
        }
        (full, slope)
    }
}

/// Finds the torque at which a coupling's two sides turn alike, or the most it carries either way.
/// `gap` is how much faster its first side turns than its second at a torque, and the slope of
/// that, never falling; `stiffest` is a slope it never exceeds.
fn couple(
    mut torque: f32,
    (least, most): (f32, f32),
    stiffest: f32,
    mut gap: impl FnMut(f32) -> (f32, f32),
) -> f32 {
    torque = within(torque, least, most);
    for _ in 0..STEPS {
        let (apart, slope) = gap(torque);
        let slope = if slope > 0.0 { slope } else { stiffest };
        if slope <= 0.0 {
            break;
        }
        let next = within(torque - apart / slope, least, most);
        if next == torque {
            break;
        }
        torque = next;
    }
    torque
}

/// One step's drivetrain, substep by substep.
pub(crate) struct DriveStep<'a> {
    line: &'a Driveline,
    desc: &'a VehicleDesc,
    input: &'a VehicleInput,
    /// How much of the engine's driving torque damage has left. At 0 it neither drives nor idles.
    works: f32,
    ratio: f32,
    /// The couplings' torques in the last substep, to start the next from.
    locks: [f32; MAX_WHEELS],
    clutch: f32,
    /// What still reaches the gearbox's output through a clutch that opens for a shift.
    let_go: f32,
    /// Traction control: the fastest each driven wheel on the ground may turn, set by
    /// [`Self::limit_slip`]. `None` for a wheel in the air, whose share is then not counted.
    limits: Option<[Option<f32>; MAX_WHEELS]>,
    /// The clutch's torque over time, for its mean.
    carried: f32,
    time: f32,
}

impl<'a> DriveStep<'a> {
    /// Chooses the gear and starts a step. `spin` is every wheel's speed.
    pub fn new(
        line: &'a Driveline,
        desc: &'a VehicleDesc,
        input: &'a VehicleInput,
        works: f32,
        state: &mut Drivetrain,
        spin: &[f32],
    ) -> Self {
        let gearbox = desc.gearbox.as_ref();
        if input.gear_request != GearRequest::None {
            state.asked = input.gear_request;
        }
        if let (Some(gearbox), Some(motor)) = (gearbox, &line.motor)
            && state.shift_left_s <= 0.0
        {
            let request = std::mem::take(&mut state.asked);
            // A reloaded model may have fewer gears.
            let gear = state.gear.clamp(-1, gearbox.ratios.len() as i8);
            let next = pick_gear(gearbox, motor, gear, input, request, line.output(spin));
            // Out of neutral nothing has to be let go first: the clutch takes up.
            if next != gear && next != 0 && gear != 0 {
                state.shift_left_s = gearbox.shift_time_s;
                state.letting_go_nm = state.clutch_nm * ratio(Some(gearbox), gear);
            }
            state.gear = next;
        }
        Self {
            line,
            desc,
            input,
            works,
            ratio: ratio(gearbox, state.gear),
            locks: [0.0; MAX_WHEELS],
            clutch: 0.0,
            let_go: 0.0,
            limits: None,
            carried: 0.0,
            time: 0.0,
        }
    }

    /// Which way the engine turns the wheels in this gear: 1, -1 in reverse, or 0.
    pub fn direction(&self) -> f32 {
        if self.ratio == 0.0 {
            0.0
        } else {
            1.0f32.copysign(self.ratio)
        }
    }

    /// Traction control for this step: the fastest `limit` lets each driven wheel turn. With all
    /// of them in the air there is nothing to hold them to.
    pub fn limit_slip(&mut self, wheels: usize, limit: impl Fn(usize) -> Option<f32>) {
        let mut limits = [None; MAX_WHEELS];
        for (wheel, slot) in limits.iter_mut().enumerate().take(wheels) {
            if self.line.shares[wheel] > 0.0 {
                *slot = limit(wheel);
            }
        }
        self.limits = limits.iter().any(Option::is_some).then_some(limits);
    }

    /// The most the clutch may carry before the driven wheels together pass their limits.
    fn cap(&self, axes: &[Axis]) -> f32 {
        let Some(limits) = &self.limits else {
            return f32::INFINITY;
        };
        let way = self.direction();
        let mut torque = 0.0;
        for (axis, limit) in axes.iter().zip(limits) {
            if let Some(limit) = limit {
                torque += (axis.drag * limit - axis.push) * way + axis.hold;
            }
        }
        (torque / self.ratio.abs()).max(0.0)
    }

    /// The engine speed at those limits.
    fn engine_limit(&self) -> f32 {
        let Some(limits) = &self.limits else {
            return f32::INFINITY;
        };
        let (mut speed, mut share) = (0.0, 0.0);
        for (limit, part) in limits.iter().zip(&self.line.shares) {
            if let Some(limit) = limit {
                speed += part * limit;
                share += part;
            }
        }
        speed / share * self.ratio
    }

    /// The torque at the gearbox's output.
    fn driving(&self) -> f32 {
        self.clutch * self.ratio + self.let_go
    }

    /// The torque that reaches a wheel.
    fn torque(&self, wheel: usize) -> f32 {
        let mut torque = self.line.shares[wheel] * self.driving();
        for (lock, held) in self.line.locks.iter().zip(&self.locks) {
            for (index, part) in &lock.wheels[..usize::from(lock.count)] {
                if usize::from(*index) == wheel {
                    torque += part * held;
                }
            }
        }
        torque
    }

    /// Finds the couplings' torques with the engine as `engine`, where the clutch carries at most
    /// `grip`, and every wheel's speed with them.
    fn solve(&mut self, axes: &[Axis], engine: Option<&EngineAxis>, grip: f32, out: &mut [f32]) {
        let shares = &self.line.shares[..axes.len()];
        for _ in 0..ROUNDS {
            let mut settled = true;
            for (index, lock) in self.line.locks.iter().enumerate() {
                let ends = &lock.wheels[..usize::from(lock.count)];
                let input = (self.driving() * lock.share).abs();
                let most = lock.slips.map_or(f32::INFINITY, |(preload, part)| {
                    0.5 * (preload + part * input)
                });
                let before = self.locks[index];
                // What reaches each end but for this coupling.
                let mut others = [0.0; 4];
                for (other, (wheel, part)) in others.iter_mut().zip(ends) {
                    *other = self.torque(usize::from(*wheel)) - part * before;
                }
                let stiffest = ends
                    .iter()
                    .map(|(wheel, part)| part * part / axes[usize::from(*wheel)].drag)
                    .sum();
                let held = couple(before, (-most, most), stiffest, |torque| {
                    let (mut apart, mut slope) = (0.0, 0.0);
                    for ((wheel, part), other) in ends.iter().zip(&others) {
                        let (speed, follows) =
                            axes[usize::from(*wheel)].turn(other + part * torque);
                        apart += part * speed;
                        slope += part * part * follows;
                    }
                    (apart, slope)
                });
                settled &= (held - before).abs() <= 1e-3 * (1.0 + held.abs());
                self.locks[index] = held;
            }
            let before = self.clutch;
            self.clutch = match engine {
                Some(engine) if grip > 0.0 && self.ratio != 0.0 => {
                    let mut others = [0.0; MAX_WHEELS];
                    for (wheel, other) in others.iter_mut().enumerate().take(axes.len()) {
                        *other = self.torque(wheel) - shares[wheel] * self.ratio * before;
                    }
                    let stiffest = 1.0 / engine.drag
                        + axes
                            .iter()
                            .zip(shares)
                            .map(|(axis, share)| {
                                (share * self.ratio) * (share * self.ratio) / axis.drag
                            })
                            .sum::<f32>();
                    couple(
                        before,
                        (-grip, grip.min(self.cap(axes))),
                        stiffest,
                        |torque| {
                            let (engine_speed, engine_follows) = engine.turn(torque);
                            let (mut apart, mut slope) = (-engine_speed, engine_follows);
                            for ((axis, share), other) in axes.iter().zip(shares).zip(&others) {
                                let part = share * self.ratio;
                                if part != 0.0 {
                                    let (speed, follows) = axis.turn(other + part * torque);
                                    apart += part * speed;
                                    slope += part * part * follows;
                                }
                            }
                            (apart, slope)
                        },
                    )
                }
                _ => 0.0,
            };
            settled &= (self.clutch - before).abs() <= 1e-3 * (1.0 + self.clutch.abs());
            if settled || self.line.locks.is_empty() {
                break;
            }
        }
        for (wheel, (axis, speed)) in axes.iter().zip(out).enumerate() {
            *speed = axis.turn(self.torque(wheel)).0;
        }
    }

    /// One substep of `h` seconds from the speeds `spin`: `axes` says how each wheel answers, and
    /// each wheel's speed at the end goes to `out`. It changes only what the next call starts its
    /// search from, so a caller may ask twice; [`Self::advance`] then takes the substep.
    pub fn speeds(
        &mut self,
        state: &Drivetrain,
        axes: &[Axis],
        spin: &[f32],
        h: f32,
        out: &mut [f32],
    ) {
        let Some(motor) = &self.line.motor else {
            self.solve(axes, None, 0.0, out);
            return;
        };
        if state.shift_left_s > 0.0 {
            // The mean over this substep of what falls evenly to nothing.
            let whole = self.desc.gearbox.as_ref().map_or(0.0, |g| g.shift_time_s);
            // A model reloaded in mid-shift may shift faster.
            let whole = whole.max(state.shift_left_s);
            let gone = (whole - state.shift_left_s + 0.5 * h) / (LET_GO * whole);
            self.let_go = state.letting_go_nm * (1.0 - gone).clamp(0.0, 1.0);
            self.solve(axes, None, 0.0, out);
            return;
        }
        self.let_go = 0.0;
        let engine = self.engine(motor, state, h);
        let grip = self.grip(motor, state, spin);
        self.solve(axes, Some(&engine), grip, out);
    }

    /// The most the clutch carries now. Below idle speed it is open, and it closes as the engine,
    /// or the wheels when they turn it, come up to speed: so nothing stalls.
    fn grip(&self, motor: &Motor, state: &Drivetrain, spin: &[f32]) -> f32 {
        if self.ratio == 0.0 {
            return 0.0;
        }
        if motor.electric {
            return f32::INFINITY;
        }
        let pedal = match &self.desc.gearbox {
            Some(gearbox) if !gearbox.automatic => self.input.clutch,
            _ => 0.0,
        };
        let turning = state.engine_rad_s.max(self.line.output(spin) * self.ratio);
        let band = motor.taken_up - motor.idle;
        let taken = if band > 0.0 {
            ((turning - motor.idle) / band).clamp(0.0, 1.0)
        } else {
            1.0
        };
        motor.clutch_nm * taken * (1.0 - pedal)
    }

    fn engine(&self, motor: &Motor, state: &Drivetrain, h: f32) -> EngineAxis {
        let dead = self.works <= 0.0;
        let throttle = if dead { 0.0 } else { self.input.throttle };
        let inertia = motor.inertia / h;
        // A clutch that still takes up needs the engine at the speed that closes it.
        let taking_up = if motor.electric { 0.0 } else { motor.taken_up };
        EngineAxis {
            drag: inertia + motor.brake_nm * (1.0 - throttle) / motor.redline,
            push: inertia * state.engine_rad_s,
            given: throttle * self.works * full_torque(self.desc, state),
            idling: if dead { 0.0 } else { motor.peak_nm },
            idle: if dead { 0.0 } else { motor.idle },
            redline: motor.redline.min(self.engine_limit().max(taking_up)),
            electric: motor.electric,
        }
    }

    /// Moves the engine on by one substep, with the torques [`Self::speeds`] found. `spin` is the
    /// wheels' speed after it.
    pub fn advance(&mut self, state: &mut Drivetrain, spin: &[f32], h: f32) {
        self.time += h;
        self.carried += self.clutch * h;
        let Some(motor) = &self.line.motor else {
            return;
        };
        if state.shift_left_s > 0.0 {
            // The box brings the engine to the new gear's speed while the clutch is open.
            let low = if motor.electric {
                -motor.redline
            } else if self.works <= 0.0 {
                0.0
            } else {
                motor.idle
            };
            let new = within(self.line.output(spin) * self.ratio, low, motor.redline);
            state.engine_rad_s += (new - state.engine_rad_s) * (h / state.shift_left_s).min(1.0);
            state.shift_left_s = (state.shift_left_s - h).max(0.0);
            if state.shift_left_s <= 0.0 {
                state.letting_go_nm = 0.0;
            }
            state.load = 0.0;
            return;
        }
        let engine = self.engine(motor, state, h);
        let full = self.works * full_torque(self.desc, state);
        let speed = engine.turn(self.clutch).0;
        let given = engine.drag * speed - engine.push + self.clutch;
        state.engine_rad_s = speed;
        state.load = if full > 0.0 {
            (given / full).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Ends the step.
    pub fn finish(self, state: &mut Drivetrain) {
        state.clutch_nm = if self.time > 0.0 {
            self.carried / self.time
        } else {
            0.0
        };
    }
}

/// A boat's engine over one step: it turns the propeller, whose load goes with the square of its
/// speed and is what the engine gives at the redline. `throttle` runs it, negative astern. Out of
/// the water, and with the throttle closed, it turns free. With no engine the propeller turns by the
/// throttle alone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn turn_propeller(
    line: &Driveline,
    desc: &VehicleDesc,
    throttle: f32,
    works: f32,
    bites: bool,
    state: &mut Drivetrain,
    dt: f32,
    substeps: u32,
) -> Propeller {
    let Some(motor) = &line.motor else {
        return by_throttle(throttle);
    };
    let input = VehicleInput {
        throttle: throttle.abs(),
        ..VehicleInput::default()
    };
    let loads = bites && throttle != 0.0;
    let per = if loads {
        propeller_nm(desc, motor)
    } else {
        0.0
    };
    let h = dt / substeps as f32;
    for _ in 0..substeps {
        let drive = DriveStep::new(line, desc, &input, works, state, &[]);
        let mut engine = drive.engine(motor, state, h);
        engine.drag += per * state.engine_rad_s.abs() / (motor.redline * motor.redline);
        let speed = engine.turn(0.0).0;
        let given = engine.drag * speed - engine.push;
        let full = works * full_torque(desc, state);
        if speed.is_finite() {
            state.engine_rad_s = speed;
            state.load = if full > 0.0 {
                (given / full).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
    }
    state.clutch_nm = 0.0;
    propeller(desc, motor, throttle, works, state)
}

/// A propeller without an engine: it turns by the throttle, with no shaft whose power ends.
fn by_throttle(throttle: f32) -> Propeller {
    Propeller {
        turns: throttle.abs().sqrt().copysign(throttle),
        power_w: None,
    }
}

/// The propeller as the engine turns it: what it takes at that speed, and no more than the engine
/// gives then.
fn propeller(
    desc: &VehicleDesc,
    motor: &Motor,
    throttle: f32,
    works: f32,
    state: &Drivetrain,
) -> Propeller {
    if throttle == 0.0 {
        return Propeller::default();
    }
    let speed = state.engine_rad_s.abs();
    let share = speed / motor.redline;
    let takes = propeller_nm(desc, motor) * share * share;
    let gives = throttle.abs() * works * full_torque(desc, state);
    Propeller {
        turns: share.copysign(throttle),
        power_w: Some(takes.min(gives) * speed),
    }
}

/// How fast the propeller of a vehicle that also has wheels turns: with the engine, which the wheels
/// hold, and the other way round in reverse gear. It does not load the engine.
pub(crate) fn propeller_beside_wheels(
    line: &Driveline,
    desc: &VehicleDesc,
    throttle: f32,
    works: f32,
    state: &Drivetrain,
) -> Propeller {
    match &line.motor {
        Some(motor) => {
            let way = if state.gear < 0 { -throttle } else { throttle };
            propeller(desc, motor, way, works, state)
        }
        None => by_throttle(throttle),
    }
}

/// The torque that a propeller takes at the redline.
fn propeller_nm(desc: &VehicleDesc, motor: &Motor) -> f32 {
    let at_redline = Drivetrain {
        engine_rad_s: motor.redline,
        ..Drivetrain::default()
    };
    let there = full_torque(desc, &at_redline);
    if there > 0.0 {
        there
    } else {
        motor.peak_nm
    }
}

/// The propeller that an engine which gives `works` of its torque turns at full throttle.
pub(crate) fn propeller_at_full(line: &Driveline, desc: &VehicleDesc, works: f32) -> Propeller {
    let Some(motor) = &line.motor else {
        return by_throttle(1.0);
    };
    if works <= 0.0 {
        return Propeller::default();
    }
    let most = propeller_nm(desc, motor);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let share = 0.5 * (low + high);
        let state = Drivetrain {
            engine_rad_s: share * motor.redline,
            ..Drivetrain::default()
        };
        if works * full_torque(desc, &state) >= most * share * share {
            low = share;
        } else {
            high = share;
        }
    }
    let state = Drivetrain {
        engine_rad_s: high * motor.redline,
        ..Drivetrain::default()
    };
    propeller(desc, motor, 1.0, works, &state)
}

/// The engine's torque at full throttle at its speed.
fn full_torque(desc: &VehicleDesc, state: &Drivetrain) -> f32 {
    desc.engine.as_ref().map_or(0.0, |engine| {
        sample_curve(&engine.torque_curve, state.engine_rpm().abs()).max(0.0)
    })
}

/// The state a vehicle starts in: neutral, its engine idling unless it is `dead`.
pub(crate) fn at_rest(line: &Driveline, dead: bool) -> Drivetrain {
    Drivetrain {
        engine_rad_s: line
            .motor
            .filter(|motor| !motor.electric && !dead)
            .map_or(0.0, |motor| motor.idle),
        ..Drivetrain::default()
    }
}

/// The state of a drivetrain that has turned its wheels at `spin` for a while: in the gear that an
/// automatic would hold there with the throttle closed. Below the engine's idling speed in first,
/// or rolling backwards, it is [`at_rest`].
pub(crate) fn cruising(
    line: &Driveline,
    gearbox: Option<&GearboxDesc>,
    spin: &[f32],
    dead: bool,
) -> Drivetrain {
    let rest = at_rest(line, dead);
    let Some(motor) = &line.motor else {
        return rest;
    };
    let output = line.output(spin);
    let turns = |gear: i8| output * ratio(gearbox, gear);
    let gear = gearbox.map_or(0, |gearbox| {
        // At most 32 (validation).
        let top = gearbox.ratios.len() as i8;
        (1..top)
            .find(|gear| turns(*gear) / RAD_S_PER_RPM < upshift_rpm(gearbox, *gear, 0.0))
            .unwrap_or(top)
    });
    let engine_rad_s = turns(gear);
    let least = if motor.electric { 0.0 } else { motor.idle };
    if engine_rad_s.is_nan() || engine_rad_s < least {
        return rest;
    }
    Drivetrain {
        engine_rad_s: engine_rad_s.min(motor.redline),
        gear,
        ..rest
    }
}
