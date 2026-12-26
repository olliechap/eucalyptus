//! One vehicle on a level ground, driven tick by tick by hand or by the bot, and what it did.

use std::fmt::Write as _;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, ShapeRef, SimJobs, Velocity,
    WorldTransform,
};
use euc_vehicles::{
    capabilities, spawn_vehicle, DamageEffects, GearRequest, SurfaceGripTable, TyreModelKind,
    VehicleCapabilities, VehicleDesc, VehicleInput, VehicleModel, VehicleModels, VehicleSettings,
    VehicleSpawn, VehiclesPlugin, WheelState, Wheels,
};

pub const DT: f32 = 1.0 / 60.0;
pub const G: f32 = 9.81;
/// The most wheels a trace keeps apart.
pub const WHEELS: usize = 8;
const MODEL: AssetId = AssetId(1);
/// From here on a vehicle lies on its side.
const ON_ITS_SIDE_RAD: f32 = 1.0;
/// A vehicle with no wheel on the ground for this long has left it.
const OFF_THE_GROUND_S: f32 = 1.0;
/// Physics' frame around the origin reaches 4,096 m.
const FARTHEST_M: f32 = 3700.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// Level boxes of 100 m.
    Slabs,
    /// Level height fields of 100 m, in cells of 1 m.
    Terrain,
    /// The same height fields with waves 0.2 m high, 50 m long along the way and 33 m across it.
    Rolling,
    /// A road over hills of 6 m, of slabs of 10 m laid end to end: every seam between two of the
    /// same slope is a tilted one, and at the others the slope changes by 2 degrees.
    Seams,
}

/// The slopes of the slabs of one hill, in degrees.
pub const HILL: [f32; 18] = [
    2.0, 4.0, 6.0, 6.0, 6.0, 6.0, 4.0, 2.0, 0.0, -2.0, -4.0, -6.0, -6.0, -6.0, -6.0, -4.0, -2.0,
    0.0,
];
/// Where the first hill starts.
pub const HILLS_FROM_M: f32 = 20.0;
pub const SEAM_M: f32 = 10.0;

/// What a trace is run on and with.
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    pub tyres: TyreModelKind,
    pub ground: Ground,
    /// The ground's grip, and every speed of the manoeuvre, as shares of what they should be.
    pub grip: f32,
    pub pace: f32,
    /// The most the steering is off at any tick, as a share of full lock.
    pub noise: f32,
    /// Which noise.
    pub seed: u64,
    /// How far to the right and behind the start there is level ground at least.
    pub right_m: f32,
    pub behind_m: f32,
    /// Whether the drive ends where the driver can do no more ([`Rig::is_over`]).
    pub gives_up: bool,
}

impl Setup {
    pub fn new(tyres: TyreModelKind, ground: Ground) -> Self {
        Self {
            tyres,
            ground,
            grip: 1.0,
            pace: 1.0,
            noise: 0.0,
            seed: 1,
            right_m: 250.0,
            behind_m: 150.0,
            gives_up: false,
        }
    }
}

/// One tick, after it. Right, ahead and a turn to the right are positive.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub t: f32,
    pub right_m: f32,
    pub ahead_m: f32,
    pub height_m: f32,
    pub speed: f32,
    pub along: f32,
    pub across: f32,
    pub yaw_rate: f32,
    pub sideslip: f32,
    pub roll: f32,
    pub pitch: f32,
    pub steer: f32,
    pub road_angle: f32,
    pub throttle: f32,
    pub brake: f32,
    pub gear: i8,
    pub shifting: bool,
    pub rpm: f32,
    pub grounded: usize,
    pub slip: [f32; WHEELS],
    /// Where the vehicle points, to the right of −Z.
    pub heading: f32,
    /// Of each wheel: how far its suspension is compressed, what it carries and what its tyre
    /// pushes the vehicle to the right with.
    pub travel_m: [f32; WHEELS],
    pub load_n: [f32; WHEELS],
    pub side_n: [f32; WHEELS],
}

impl Sample {
    pub fn on_its_side(&self) -> bool {
        self.roll.abs() > ON_ITS_SIDE_RAD || self.pitch.abs() > ON_ITS_SIDE_RAD
    }
}

/// The mean of several drives, tick by tick, of what the vehicle's body does.
pub fn mean_drive(drives: &[Vec<Sample>]) -> Vec<Sample> {
    let share = 1.0 / drives.len() as f32;
    let mut out = drives[0].clone();
    for (tick, out) in out.iter_mut().enumerate() {
        let of = |f: fn(&Sample) -> f32| drives.iter().map(|d| f(&d[tick])).sum::<f32>() * share;
        out.right_m = of(|s| s.right_m);
        out.ahead_m = of(|s| s.ahead_m);
        out.height_m = of(|s| s.height_m);
        out.speed = of(|s| s.speed);
        out.along = of(|s| s.along);
        out.across = of(|s| s.across);
        out.yaw_rate = of(|s| s.yaw_rate);
        out.sideslip = of(|s| s.sideslip);
        out.roll = of(|s| s.roll);
        out.pitch = of(|s| s.pitch);
    }
    out
}

/// The line the bot follows, from the origin along −Z.
#[derive(Clone, Copy, Debug)]
pub enum Line {
    Straight,
    /// To the right.
    Circle(f32),
    /// Past cones `spacing` apart, the first after `from`, on arcs that pass `wide` beside each:
    /// to the right of the first.
    Slalom {
        from: f32,
        spacing: f32,
        wide: f32,
        cones: usize,
    },
}

impl Line {
    /// At a place `right` and `ahead` of the origin: how far right of the line it is, the line's
    /// direction as an angle to the right of −Z, and its curvature to the right.
    fn at(self, right: f32, ahead: f32) -> (f32, f32, f32) {
        match self {
            Line::Straight => (right, 0.0, 0.0),
            Line::Circle(radius) => {
                let (x, y) = (right - radius, ahead);
                (radius - x.hypot(y), y.atan2(-x), 1.0 / radius)
            }
            Line::Slalom {
                from,
                spacing,
                wide,
                cones,
            } => {
                let last = cones as f32 - 1.0;
                let nearest = ((ahead - from) / spacing).round().clamp(0.0, last);
                let side = if nearest as i32 % 2 == 0 { wide } else { -wide };
                // Half spacings from the cone.
                let u = 2.0 * (ahead - from) / spacing - 2.0 * nearest;
                let per_m = 2.0 / spacing;
                if (nearest == 0.0 && u < 0.0) || (nearest == last && u > 0.0) {
                    // Gently over from the straight before the first, and back after the last.
                    let s = (1.0 - u.abs() / 3.0).clamp(0.0, 1.0);
                    let per_m = -per_m / 3.0 * u.signum();
                    let bend = if s > 0.0 { 6.0 - 12.0 * s } else { 0.0 };
                    return (
                        right - side * s * s * (3.0 - 2.0 * s),
                        (side * 6.0 * s * (1.0 - s) * per_m).atan(),
                        side * bend * per_m * per_m,
                    );
                }
                let bend = -2.0 * side * per_m * per_m;
                let slope = -2.0 * side * u * per_m;
                (right - side * (1.0 - u * u), slope.atan(), bend)
            }
        }
    }
}

/// The driver: always the same one, whatever he drives. He looks 0.2 s ahead, turns towards the
/// line, and corrects by how the vehicle turns.
#[derive(Clone, Copy, Debug, Default)]
struct Bot {
    turned: f32,
    pressed: f32,
}

pub struct Rig {
    pub world: World,
    pub vehicle: Entity,
    pub desc: VehicleDesc,
    pub samples: Vec<Sample>,
    setup: Setup,
    can: VehicleCapabilities,
    bot: Bot,
    rng: Rng,
    off_the_ground: usize,
    over: bool,
}

fn world_pos(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// The height of the origin over the ground at rest on its springs.
pub fn ride_height(desc: &VehicleDesc) -> f32 {
    let axle = &desc.axles[0];
    let suspension = &axle.wheel.suspension;
    let load = desc.chassis.mass_kg * G / desc.wheel_count() as f32;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

/// From the first axle, which steers, to the middle of those that do not.
fn wheelbase(desc: &VehicleDesc) -> f32 {
    let held = || desc.axles[1..].iter().filter(|a| a.max_steer_rad == 0.0);
    let middle = match held().count() {
        0 => desc.axles[1].position[2],
        count => held().map(|a| a.position[2]).sum::<f32>() / count as f32,
    };
    middle - desc.axles[0].position[2]
}

/// The height of rolling ground; level where the vehicle starts.
pub fn rolling(x: f32, z: f32) -> f32 {
    let wave = |at: f32, long: f32| 1.0 - (std::f32::consts::TAU * at / long).cos();
    0.05 * (wave(z, 50.0) + wave(x, 100.0 / 3.0))
}

impl Rig {
    /// The vehicle rolling ahead from the origin at `speed`, with `length` metres before it, on
    /// ground that falls by `slope` radians.
    pub fn new(desc: &VehicleDesc, setup: Setup, speed: f32, length: f32, slope: f32) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(SimJobs::new(0));
        PhysicsPlugin::new(PhysicsWorldDesc::default())
            .install(&mut world)
            .unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        world.insert_resource(
            SurfaceGripTable::from_ron(&format!(
                "(surfaces: [(surface: 0, grip: {:?})])",
                setup.grip
            ))
            .unwrap(),
        );
        world.resource_mut::<VehicleSettings>().unwrap().tyre_model = setup.tyres;
        let model = VehicleModel::new(desc.clone()).unwrap();
        let can = capabilities(&model, &DamageEffects::default(), setup.grip);
        let models = world.resource_mut::<VehicleModels>().unwrap();
        models.insert(MODEL, model);
        let tilt = Quat::from_axis_angle(Vec3::X, -slope);
        let mut rig = Self {
            vehicle: world.spawn(),
            world,
            desc: desc.clone(),
            samples: Vec::new(),
            setup,
            can,
            bot: Bot::default(),
            rng: Rng::stream(0x7665_6836, StreamId(setup.seed)),
            off_the_ground: 0,
            over: false,
        };
        if setup.ground == Ground::Seams && slope == 0.0 {
            rig.hills(length);
        } else if slope == 0.0 {
            // Slabs of 100 m, the first with its middle at the start.
            let last = |far: f32| (far / 100.0 - 0.5).ceil() as i32;
            for z in -(length / 100.0).ceil() as i32 - 1..=last(setup.behind_m) {
                for x in -1..=last(setup.right_m) {
                    rig.ground(100.0 * x as f32, 100.0 * z as f32, [100.0, 100.0], tilt);
                }
            }
        } else {
            // One piece, for want of a seam on a slope (PHYS-57).
            rig.ground(0.0, 0.0, [60.0, 2.0 * length + 100.0], tilt);
        }
        let origin = WorldPos::ORIGIN.offset(tilt.rotate(Vec3::Y) * ride_height(desc));
        rig.vehicle = spawn_vehicle(
            &mut rig.world,
            &VehicleSpawn {
                rotation: tilt,
                velocity: Velocity {
                    linear: tilt.rotate(-Vec3::Z) * speed,
                    angular: Vec3::ZERO,
                },
                ..VehicleSpawn::at(MODEL, origin)
            },
        )
        .unwrap();
        rig
    }

    fn ground(&mut self, x: f32, z: f32, size: [f32; 2], rotation: Quat) {
        let (shape, down) = match self.setup.ground {
            Ground::Slabs | Ground::Seams => (
                ShapeRef::Box {
                    half_extents: Vec3::new(0.5 * size[0], 1.0, 0.5 * size[1]),
                },
                1.0,
            ),
            Ground::Terrain | Ground::Rolling => {
                let [cols, rows] = size.map(|s| s as u32 + 1);
                let mut heights = vec![0.0; (rows * cols) as usize];
                if self.setup.ground == Ground::Rolling && rotation == Quat::IDENTITY {
                    for (i, height) in heights.iter_mut().enumerate() {
                        let (col, row) = (i as u32 % cols, i as u32 / cols);
                        *height = rolling(
                            x + col as f32 - 0.5 * size[0],
                            z + row as f32 - 0.5 * size[1],
                        );
                    }
                }
                (
                    ShapeRef::HeightField {
                        rows,
                        cols,
                        heights,
                        scale: Vec3::new(size[0], 1.0, size[1]),
                    },
                    0.0,
                )
            }
        };
        let entity = self.world.spawn();
        let position = world_pos(x, 0.0, z).offset(rotation.rotate(Vec3::Y) * -down);
        self.world
            .insert(entity, WorldTransform { position, rotation })
            .unwrap();
        self.world.insert(entity, Collider::new(shape)).unwrap();
    }

    /// The road of [`Ground::Seams`], level behind and up to where the hills start.
    fn hills(&mut self, length: f32) {
        let half = |along: f32| Vec3::new(200.0, 1.0, 0.5 * along);
        let mut slab = |ahead: f32, height: f32, along: f32, degrees: f32| {
            let rotation = Quat::from_axis_angle(Vec3::X, degrees.to_radians());
            let entity = self.world.spawn();
            let middle = world_pos(50.0, height, -ahead);
            let position = middle.offset(rotation.rotate(-Vec3::Y));
            self.world
                .insert(entity, WorldTransform { position, rotation })
                .unwrap();
            let half_extents = half(along);
            self.world
                .insert(entity, Collider::new(ShapeRef::Box { half_extents }))
                .unwrap();
        };
        slab(HILLS_FROM_M - 100.0, 0.0, 200.0, 0.0);
        let (mut ahead, mut height) = (HILLS_FROM_M, 0.0);
        for degrees in HILL.iter().cycle() {
            if ahead > length + 100.0 {
                break;
            }
            let (rise, run) = degrees.to_radians().sin_cos();
            let to = (ahead + SEAM_M * run, height + SEAM_M * rise);
            slab(
                0.5 * (ahead + to.0),
                0.5 * (height + to.1),
                SEAM_M,
                *degrees,
            );
            (ahead, height) = to;
        }
    }

    /// A box on the ground across the way, `ahead` of the origin.
    pub fn bump(&mut self, ahead: f32, height: f32, length: f32) {
        let entity = self.world.spawn();
        self.world
            .insert(
                entity,
                WorldTransform::at(world_pos(0.0, 0.5 * height, -ahead)),
            )
            .unwrap();
        let half_extents = Vec3::new(5.0, 0.5 * height, 0.5 * length);
        self.world
            .insert(entity, Collider::new(ShapeRef::Box { half_extents }))
            .unwrap();
    }

    pub fn lift(&mut self, height: f32) {
        let at = self.world.get_mut::<WorldTransform>(self.vehicle).unwrap();
        at.position = at.position.offset(Vec3::Y * height);
    }

    pub fn now(&self) -> Sample {
        self.samples.last().copied().unwrap_or_default()
    }

    /// One tick with this input, its steering as noisy as the setup says.
    pub fn step(&mut self, mut input: VehicleInput) -> Sample {
        if self.setup.noise > 0.0 {
            let part = self.rng.next_u32() as f32 / u32::MAX as f32;
            input.steer += self.setup.noise * (2.0 * part - 1.0);
        }
        if input.gear_request == GearRequest::None {
            input.gear_request = self.shift();
        }
        *self.world.get_mut::<VehicleInput>(self.vehicle).unwrap() = input;
        let before = self.velocity();
        self.world.run_schedule();
        let sample = self.sample(&input.sanitised(), before);
        self.samples.push(sample);
        self.off_the_ground = if sample.grounded == 0 {
            self.off_the_ground + 1
        } else {
            0
        };
        // Not a number is too far as well.
        let near = |m: f32| m.abs() < FARTHEST_M;
        self.over |= sample.on_its_side()
            || self.off_the_ground as f32 * DT > OFF_THE_GROUND_S
            || !(near(sample.right_m) && near(sample.ahead_m) && near(sample.height_m));
        sample
    }

    /// The bot's clutch hand, where the gearbox does not shift by itself.
    fn shift(&self) -> GearRequest {
        let Some(gearbox) = self.desc.gearbox.as_ref().filter(|g| !g.automatic) else {
            return GearRequest::None;
        };
        let Some(wheels) = self.world.get::<Wheels>(self.vehicle) else {
            return GearRequest::None;
        };
        let train = wheels.drivetrain();
        if train.shift_left_s > 0.0 {
            return GearRequest::None;
        }
        // By how fast the road turns the engine: it is slow itself while the clutch slips.
        let driven = self.desc.axles.iter().find(|axle| axle.drive_share > 0.0);
        let radius = driven.map_or(0.3, |axle| axle.wheel.radius_m);
        let turns = self.velocity().length() / radius * gearbox.final_drive;
        let rpm = |gear: i8| {
            let ratio = gearbox.ratios.get(gear.max(1) as usize - 1);
            turns * ratio.copied().unwrap_or(0.0) * 60.0 / std::f32::consts::TAU
        };
        let last = gearbox.ratios.len() as i8;
        if train.gear == 0 {
            let above = (1..last).take_while(|gear| rpm(*gear) > 0.7 * gearbox.upshift_rpm);
            GearRequest::Set(above.count() as i32 + 1)
        } else if rpm(train.gear) > gearbox.upshift_rpm && train.gear < last {
            GearRequest::Up
        } else if rpm(train.gear) < gearbox.downshift_rpm && train.gear > 1 {
            GearRequest::Down
        } else {
            GearRequest::None
        }
    }

    /// True once the vehicle lay on its side, left the ground or came near physics' limit, if the
    /// setup says that the driver gives up then.
    pub fn is_over(&self) -> bool {
        self.setup.gives_up && self.over
    }

    fn velocity(&self) -> Vec3 {
        self.world.get::<Velocity>(self.vehicle).unwrap().linear
    }

    fn sample(&self, input: &VehicleInput, before: Vec3) -> Sample {
        let at = self.world.get::<WorldTransform>(self.vehicle).unwrap();
        let v = self.world.get::<Velocity>(self.vehicle).unwrap();
        let [ahead, right, up] = [-Vec3::Z, Vec3::X, Vec3::Y].map(|to| at.rotation.rotate(to));
        // Along the ground as the vehicle points.
        let flat = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
        let flat_right = Vec3::new(-flat.z, 0.0, flat.x);
        let gained = (v.linear - before) * (1.0 / DT);
        let wheels = self.world.get::<Wheels>(self.vehicle).unwrap();
        let train = wheels.drivetrain();
        let states = wheels.states();
        let of = |f: fn(&WheelState) -> f32| {
            let mut out = [0.0; WHEELS];
            for (out, wheel) in out.iter_mut().zip(states) {
                *out = f(wheel);
            }
            out
        };
        Sample {
            t: (self.samples.len() + 1) as f32 * DT,
            right_m: at.position.0.x as f32,
            ahead_m: -at.position.0.z as f32,
            height_m: at.position.0.y as f32,
            speed: v.linear.dot(flat),
            along: gained.dot(flat),
            across: gained.dot(flat_right),
            yaw_rate: -v.angular.y,
            sideslip: v.linear.dot(flat_right).atan2(v.linear.dot(flat)),
            // To the left is what a turn to the right does; it counts as positive.
            roll: right.y.asin(),
            pitch: ahead.y.asin(),
            steer: input.steer,
            road_angle: states.first().map_or(0.0, |w| w.steer_rad),
            throttle: input.throttle,
            brake: input.brake,
            gear: train.gear,
            shifting: train.shift_left_s > 0.0,
            rpm: train.engine_rpm(),
            grounded: if up.y > 0.0 { wheels.grounded() } else { 0 },
            slip: of(|w| w.slip[0]),
            heading: ahead.x.atan2(-ahead.z),
            travel_m: of(|w| w.compression_m),
            load_n: of(|w| w.load_n),
            side_n: of(|w| w.force_n[1]),
        }
    }

    /// The bot's hands: the steer that keeps to a line.
    pub fn follow(&mut self, line: Line) -> f32 {
        // A two-wheeler has to lean before it turns: he looks further ahead, and takes his time.
        let leans = self.desc.class.is_two_wheeler();
        let look_s: f32 = if leans { 0.45 } else { 0.21 };
        // How quickly he wants to be back on the line, in rad/s.
        let haste: f32 = if leans { 1.8 } else { 3.5 };
        let now = self.now();
        let v = self.velocity();
        let speed = v.x.hypot(v.z).max(1.0);
        // How a two-wheeler turns is told by its lean, not by its front wheel's pull at it.
        let yaws = if leans {
            G * -now.roll.tan() / speed
        } else {
            now.yaw_rate
        };
        let (mut right, mut ahead) = (now.right_m + v.x * look_s, now.ahead_m - v.z * look_s);
        if leans {
            // So far ahead that the way there is bent.
            let by = 0.5 * yaws * look_s * look_s;
            (right, ahead) = (right - v.z * by, ahead - v.x * by);
        }
        let (off, way, bend) = line.at(right, ahead);
        let turn = |a: f32| a.sin().atan2(a.cos());
        let course = turn(v.x.atan2(-v.z) + yaws * look_s - way);
        let wanted = bend - off * (haste / speed).powi(2) - 1.8 * haste / speed * course;
        let base = wheelbase(&self.desc);
        if leans {
            // Out of neutral the clutch drags at the rear wheel, which a leaned one slides on.
            if self.samples.len() < 30 && now.speed > 1.0 {
                return 0.0;
            }
            // Full steer is the tightest curve that the ground holds at this speed, or that the
            // lock draws.
            let by_lock = 1.0 / self.can.min_turn_radius_m.unwrap_or(10.0);
            let tightest = by_lock
                .min(self.can.max_lateral_g * G / (speed * speed))
                .max(1e-4);
            self.bot.turned += (wanted - yaws / speed) * DT;
            self.bot.turned = self.bot.turned.clamp(-0.3 * tightest, 0.3 * tightest);
            return (wanted + self.bot.turned) / tightest;
        }
        self.bot.turned += 2.0 * base * (wanted - now.yaw_rate / speed) * DT;
        let lock = self.desc.axles[0].max_steer_rad;
        self.bot.turned = self.bot.turned.clamp(-0.5 * lock, 0.5 * lock);
        ((base * wanted).atan() + self.bot.turned) / lock
    }

    /// The bot's feet: throttle and brake that hold a speed. A vehicle without an engine is pushed
    /// at its centre of mass instead.
    pub fn hold(&mut self, input: &mut VehicleInput, speed: f32) {
        let off = speed - self.now().speed;
        if self.samples.is_empty() {
            return;
        }
        if self.desc.engine.is_none() {
            let at = *self.world.get::<WorldTransform>(self.vehicle).unwrap();
            let [x, y, z] = self.desc.chassis.com_offset;
            let com = at.position.offset(at.rotation.rotate(Vec3::new(x, y, z)));
            let velocity = self.velocity();
            // One that has turned across its way is held by how fast it goes, whichever way it
            // points: by its nose it would seem too slow, and be pushed ever faster.
            let off = if self.now().sideslip.abs() > std::f32::consts::FRAC_PI_4 {
                speed - velocity.length()
            } else {
                off
            };
            let push = velocity.normalize_or_zero() * (0.2 * self.desc.chassis.mass_kg);
            let world = self.world.resource_mut::<PhysicsWorld>().unwrap();
            if let Some(body) = world.body_of(self.vehicle) {
                // Refused where an extreme description puts the centre of mass out of the world.
                let _ = world.apply_impulse(body, push * off, com);
            }
            return;
        }
        self.bot.pressed = (self.bot.pressed + 0.15 * off * DT).clamp(0.0, 1.0);
        input.throttle = (0.4 * off + self.bot.pressed).clamp(0.0, 1.0);
        input.brake = (-0.1 * (off + 1.0)).clamp(0.0, 0.3);
    }

    /// `seconds` along a line at a speed.
    pub fn cruise(&mut self, line: Line, speed: f32, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            if self.is_over() {
                return;
            }
            let mut input = VehicleInput {
                steer: self.follow(line),
                ..VehicleInput::default()
            };
            self.hold(&mut input, speed);
            self.step(input);
        }
    }

    /// The trace as a table, every `every`th tick.
    pub fn csv(&self, every: usize) -> String {
        let wheels = self.desc.wheel_count().clamp(4, WHEELS);
        let named = |what: &str| -> String {
            let four = ["fl", "fr", "rl", "rr"].map(String::from);
            let more = (0..wheels).map(|i| format!("{}{}", i / 2 + 1, ["l", "r"][i % 2]));
            let names = if wheels == 4 {
                four.to_vec()
            } else {
                more.collect()
            };
            names.iter().map(|name| format!(",{what}_{name}")).collect()
        };
        let mut out = String::from(
            "t_s,right_m,ahead_m,height_m,speed_kmh,along_g,across_g,yaw_deg_s,sideslip_deg,\
             roll_deg,pitch_deg,steer,road_deg,throttle,brake,gear,shifting,rpm,wheels_down",
        );
        let [slip, travel, load, side] = ["slip", "travel_mm", "load_n", "side_n"].map(named);
        let _ = writeln!(out, "{slip},heading_deg{travel}{load}{side}");
        for s in self.samples.iter().step_by(every) {
            let _ = write!(
                out,
                "{:.3},{:.3},{:.3},{:.4},{:.2},{:.3},{:.3},{:.2},{:.2},{:.2},{:.2},{:.4},{:.2},{:.2},{:.2},{},{},{:.0},{}",
                s.t,
                s.right_m,
                s.ahead_m,
                s.height_m,
                s.speed * 3.6,
                s.along / G,
                s.across / G,
                s.yaw_rate.to_degrees(),
                s.sideslip.to_degrees(),
                s.roll.to_degrees(),
                s.pitch.to_degrees(),
                s.steer,
                s.road_angle.to_degrees(),
                s.throttle,
                s.brake,
                s.gear,
                u8::from(s.shifting),
                s.rpm,
                s.grounded,
            );
            for slip in &s.slip[..wheels] {
                let _ = write!(out, ",{slip:.3}");
            }
            let _ = write!(out, ",{:.2}", s.heading.to_degrees());
            for travel in &s.travel_m[..wheels] {
                let _ = write!(out, ",{:.1}", travel * 1000.0);
            }
            for force in s.load_n[..wheels].iter().chain(&s.side_n[..wheels]) {
                let _ = write!(out, ",{force:.0}");
            }
            out.push('\n');
        }
        out
    }
}
