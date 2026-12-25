mod support;
use euc_math::Vec3;
use euc_physics::PhysicsWorld;
use euc_vehicles::*;
use support::{Drive, Ground, DT};

#[derive(Clone, Copy, Debug, Default)]
struct Now {
    lean: f32,
    nose: f32,
    speed: f32,
    yaw: f32,
    slide: f32,
    /// How far the rear wheel goes sideways.
    rear: f32,
    steer: f32,
    loads: [f32; 2],
}

fn now(d: &Drive) -> Now {
    let c = d.chassis();
    let t = c.rotation;
    let (up, ahead) = (t.rotate(Vec3::Y), t.rotate(-Vec3::Z));
    let flat = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
    let side = Vec3::new(-flat.z, 0.0, flat.x);
    let w = d.wheels();
    let v = c.linear;
    Now {
        lean: up.dot(side).atan2(up.y).to_degrees(),
        nose: ahead.y.asin().to_degrees(),
        speed: v.dot(flat),
        yaw: -c.angular.y,
        slide: if v.length() > 2.0 {
            v.dot(side).atan2(v.dot(flat)).to_degrees()
        } else {
            0.0
        },
        rear: if v.dot(flat) > 1.0 {
            (v.dot(side) - 0.7 * -c.angular.y)
                .atan2(v.dot(flat))
                .to_degrees()
        } else {
            0.0
        },
        steer: w.states().first().map_or(0.0, |w| w.steer_rad.to_degrees()),
        loads: [0, 1].map(|k| w.states().get(k).map_or(0.0, |w| w.load_n)),
    }
}

struct Ride {
    d: Drive,
    hold: Option<f32>,
    pressed: f32,
    log: Vec<Now>,
}

impl Ride {
    fn new(ground: Ground, fidelity: Fidelity, speed: f32) -> Self {
        let mut desc = examples::motorbike().unwrap();
        for (k, v) in std::env::vars() {
            if let Some(k) = k.strip_prefix("L_") {
                let v: f32 = v.parse().unwrap();
                match k {
                    "follow" => desc.lean.follow = v,
                    "counter" => desc.lean.counter_mps2 = v,
                    "pace" => desc.lean.pace_rad_s = v,
                    "steady" => desc.lean.steady_s = v,
                    "keep" => desc.lean.keep_rear = v,
                    "ease" => desc.lean.ease_rear = v,
                    "lift" => desc.lean.lift_rad = v,
                    "look" => desc.lean.look_s = v,
                    "rate" => desc.lean.rate_rad_s = v,
                    "share" => desc.lean.grip_share = v,
                    "couple" => desc.lean.couple_share = v,
                    _ => panic!(),
                }
            }
        }
        let mut d = Drive::new(&desc, ground, speed);
        d.fidelity(fidelity);
        let mut r = Self {
            d,
            hold: Some(speed),
            pressed: 0.0,
            log: vec![],
        };
        let gear = [6.0, 12.0, 18.0, 24.0, 29.0]
            .iter()
            .filter(|v| speed >= **v)
            .count() as i32
            + 1;
        for t in 0..60 {
            let ask = if t == 1 && speed > 0.0 {
                GearRequest::Set(gear)
            } else {
                GearRequest::None
            };
            r.step(VehicleInput {
                gear_request: ask,
                ..Default::default()
            });
        }
        r.log.clear();
        r
    }
    fn step(&mut self, mut input: VehicleInput) -> Now {
        if let Some(speed) = self.hold {
            let off = speed - now(&self.d).speed;
            self.pressed = (self.pressed + 0.3 * off * DT).clamp(0.0, 1.0);
            input.throttle = (0.3 * off + self.pressed).clamp(0.0, 1.0);
        }
        self.d.step(input);
        let n = now(&self.d);
        self.log.push(n);
        n
    }
    fn kick(&mut self, by: f32) {
        let physics = self.d.world.resource_mut::<PhysicsWorld>().unwrap();
        let body = physics.body_of(self.d.vehicle).unwrap();
        let (at, _) = physics.body_pose(body).unwrap();
        physics
            .apply_impulse(body, Vec3::X * by, at.offset(Vec3::Y * 0.4))
            .unwrap();
    }
    fn most(&self, of: impl Fn(&Now) -> f32) -> f32 {
        self.log.iter().map(|n| of(n).abs()).fold(0.0, f32::max)
    }
    /// The longest a wheel had no load.
    fn off(&self, wheel: usize) -> f32 {
        let (mut most, mut now) = (0, 0);
        for n in &self.log {
            now = if n.loads[wheel] <= 0.0 { now + 1 } else { 0 };
            most = most.max(now);
        }
        most as f32 * DT
    }
}

fn aim(speed: f32, steer: f32, grip: f32) -> f32 {
    let most = (0.95 * 0.92 * grip * 1.15f32).min(0.85f32.tan()).min(
        speed * speed * (0.55f32 * (1.0 - 0.4 * ((speed - 3.0) / 3.0).clamp(0.0, 1.0))).tan()
            / 1.42
            / 9.81,
    );
    (steer * most).atan().to_degrees()
}

fn show(n: &Now) -> String {
    format!(
        "lean {:6.1} nose {:5.1} v {:5.1} a {:5.2}g slide {:5.1} steer {:5.1} loads {:5.0} {:5.0}",
        n.lean,
        n.nose,
        n.speed,
        n.yaw * n.speed / 9.81,
        n.slide,
        n.steer,
        n.loads[0],
        n.loads[1]
    )
}

fn turn(ground: Ground, fidelity: Fidelity, speed: f32, detail: bool) {
    let mut r = Ride::new(ground, fidelity, speed);
    let steer = |steer| VehicleInput {
        steer,
        ..Default::default()
    };
    for t in 0..120 {
        let n = r.step(steer(1.0));
        if detail && [1, 3, 5, 8, 11, 17, 23, 35, 59, 89].contains(&t) {
            println!("   {:.2} {}", t as f32 * DT, show(&n));
        }
    }
    let first = r.log[..8].iter().map(|n| n.steer).fold(0.0, f32::min);
    let grip = if ground == Ground::Ice { 0.25 } else { 1.0 };
    let v = r.log[119].speed;
    let off = r.log[90..]
        .iter()
        .map(|n| (n.lean - aim(n.speed, 1.0, grip)).abs())
        .fold(0.0, f32::max);
    let slide = r.log[90..].iter().map(|n| n.rear.abs()).fold(0.0, f32::max);
    let peak = r.most(|n| n.lean);
    r.log.clear();
    for t in 0..150 {
        let n = r.step(steer(-1.0));
        if detail && [1, 3, 5, 8, 11, 17, 23, 35, 59, 89, 149].contains(&t) {
            println!("  <{:.2} {}", t as f32 * DT, show(&n));
        }
    }
    let back = r.log[100..]
        .iter()
        .map(|n| (n.lean + aim(n.speed, 1.0, grip)).abs())
        .fold(0.0, f32::max);
    println!("{ground:?} {fidelity:?} {speed}: v {v:.1} first {first:.2} peak {peak:.1} off aim {off:.1} slide {slide:.1}; flipped: off {back:.1} slide {:.1} most lean {:.1}", r.most(|n| n.rear), r.most(|n| n.lean));
}

#[test]
fn turns() {
    turn(Ground::Slabs, Fidelity::Full, 15.0, true);
    for ground in [Ground::Slabs, Ground::Rolling, Ground::Ice] {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            for speed in [
                3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0,
            ] {
                turn(ground, fidelity, speed, false);
            }
        }
    }
}

#[test]
fn others() {
    let mut r = Ride::new(Ground::Slabs, Fidelity::Full, 0.0);
    r.hold = None;
    r.d.step(VehicleInput {
        gear_request: GearRequest::Up,
        ..Default::default()
    });
    let (mut to, mut shifted) = (0.0, 0);
    for t in 0..480 {
        let rpm = r.d.wheels().drivetrain().engine_rpm();
        let up = rpm > 10300.0 && t - shifted > 20;
        if up {
            shifted = t;
        }
        let n = r.step(VehicleInput {
            throttle: 1.0,
            gear_request: if up {
                GearRequest::Up
            } else {
                GearRequest::None
            },
            ..Default::default()
        });
        if t % 30 == 5 {
            println!("   {:.2} {} rpm {rpm:.0}", t as f32 * DT, show(&n));
        }
        if n.speed * 3.6 >= 100.0 {
            to = t as f32 * DT;
            break;
        }
    }
    println!(
        "0-100 {to:.2} s, front off {:.2} s, most nose {:.1}",
        r.off(0),
        r.most(|n| n.nose)
    );
    let mut r = Ride::new(Ground::Slabs, Fidelity::Full, 29.0);
    r.hold = None;
    while now(&r.d).speed * 3.6 > 100.0 {
        r.step(VehicleInput::default());
    }
    let from = r.d.chassis().position;
    r.log.clear();
    for t in 0..300 {
        let n = r.step(VehicleInput {
            brake: 1.0,
            ..Default::default()
        });
        if t % 20 == 5 {
            println!("   {:.2} {}", t as f32 * DT, show(&n));
        }
        if n.speed < 0.1 {
            break;
        }
    }
    println!(
        "100-0 {:.1} m, rear off {:.2} s",
        r.d.chassis().position.relative_to(from).length(),
        r.off(1)
    );
    for ground in [Ground::Slabs, Ground::Ice] {
        for speed in [10.0, 15.0, 20.0, 30.0] {
            for steer in [0.3, 0.6, 1.0] {
                for brake in [0.2, 0.5, 1.0] {
                    let mut r = Ride::new(ground, Fidelity::Full, speed);
                    for _ in 0..60 {
                        r.step(VehicleInput {
                            steer,
                            ..Default::default()
                        });
                    }
                    r.hold = None;
                    r.log.clear();
                    for _ in 0..240 {
                        let n = r.step(VehicleInput {
                            steer,
                            brake,
                            ..Default::default()
                        });
                        if n.speed < 1.0 {
                            break;
                        }
                    }
                    let (slide, lean) = (r.most(|n| n.rear), r.most(|n| n.lean));
                    println!("{}{ground:?} {speed} steer {steer} brake {brake}: slide {slide:.1} lean {lean:.1} took {:.1}", if slide > 20.0 || lean > 65.0 { "BAD " } else { "" }, r.log.len() as f32 * DT);
                }
            }
        }
    }
    for (speed, by) in [
        (0.0, 200.0),
        (15.0, 200.0),
        (0.0, 400.0),
        (15.0, 400.0),
        (15.0, 800.0),
    ] {
        let mut r = Ride::new(Ground::Slabs, Fidelity::Full, speed);
        r.kick(by);
        for _ in 0..120 {
            r.step(VehicleInput::default());
        }
        println!(
            "kick {by} at {speed}: most {:.1}, at 1.5 s {:.1}",
            r.most(|n| n.lean),
            r.log[90].lean
        );
    }
}

#[test]
fn detail() {
    let Ok(d) = std::env::var("D") else { return };
    let d: Vec<f32> = d.split(',').map(|x| x.parse().unwrap()).collect();
    let ground = [Ground::Slabs, Ground::Ice, Ground::Rolling][d[0] as usize];
    let mut r = Ride::new(ground, Fidelity::Full, d[1]);
    let every = d[5] as usize;
    for t in 0..(d[4] as usize) {
        let flip = d.get(6).is_some_and(|f| t >= *f as usize);
        let brake = t >= 60 && d[3] > 0.0;
        if brake {
            r.hold = None;
        }
        let n = r.step(VehicleInput {
            steer: if flip { -d[2] } else { d[2] },
            brake: if brake { d[3] } else { 0.0 },
            ..Default::default()
        });
        let w = r.d.wheels();
        let s = w.states();
        if t % every == 0 {
            println!("D {t:3} {} | F {:5.0} {:5.0} slip {:5.2} {:5.2} | R {:5.0} {:5.0} slip {:5.2} {:5.2} gear {} rpm {:.0}", show(&n), s[0].force_n[0], s[0].force_n[1], s[0].slip[0], s[0].slip[1], s[1].force_n[0], s[1].force_n[1], s[1].slip[0], s[1].slip[1], w.drivetrain().gear, w.drivetrain().engine_rpm());
        }
    }
}
