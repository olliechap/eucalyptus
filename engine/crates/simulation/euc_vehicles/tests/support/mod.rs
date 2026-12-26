//! One vehicle driven tick by tick on a ground, that can be put back and stepped again.
#![allow(dead_code)]

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, Collider, MassProps, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin,
    PhysicsSnapshot, PhysicsWorld, PhysicsWorldDesc, QueryFilter, RegionGrid, RigidBody, ShapeRef,
    SimJobs, SurfaceType, Velocity, WorldTransform,
};
use euc_vehicles::{
    damage_vehicle, spawn_vehicle, step_vehicle, ChassisForces, ChassisKinematics, DamageEffects,
    Fidelity, MovingGround, SurfaceGripTable, TyreModelKind, Vehicle, VehicleDamage, VehicleDesc,
    VehicleInput, VehicleModel, VehicleModels, VehicleNetState, VehicleSettings, VehicleSpawn,
    VehicleStepContext, VehiclesPlugin, Wheels,
};

pub const DT: f32 = 1.0 / 60.0;
const MODEL: AssetId = AssetId(1);
const ICE: SurfaceType = SurfaceType(7);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// Level boxes of 100 m.
    Slabs,
    /// A height field with waves 0.2 m high.
    Rolling,
    /// Level height fields.
    Terrain,
    /// The boxes again, of a surface that grips a quarter as well.
    Ice,
    /// Boxes of road and of ice in strips as wide as a car's wheels are apart.
    Patches,
    /// A slab of 100 m and 60 t that lies loose on the boxes.
    Loose,
}

pub struct Drive {
    /// Whether the vehicle's step alone takes dynamic bodies for ground that moves.
    moving: bool,
    pub world: World,
    pub vehicle: Entity,
    pub model: VehicleModel,
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// The height of the origin over level ground, a little down on its springs.
fn ride_height(desc: &VehicleDesc) -> f32 {
    let axle = &desc.axles[0];
    let load = desc.chassis.mass_kg * 9.81 / desc.wheel_count() as f32;
    let suspension = &axle.wheel.suspension;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

fn solid(
    world: &mut World,
    at: WorldTransform,
    shape: ShapeRef,
    material: PhysicsMaterialId,
) -> Entity {
    let entity = world.spawn();
    world.insert(entity, at).unwrap();
    let collider = Collider {
        material,
        ..Collider::new(shape)
    };
    world.insert(entity, collider).unwrap();
    entity
}

impl Drive {
    fn empty(vehicle: &VehicleDesc) -> (World, VehicleModel) {
        Self::empty_with(vehicle, PhysicsWorldDesc::default())
    }

    fn empty_with(vehicle: &VehicleDesc, mut desc: PhysicsWorldDesc) -> (World, VehicleModel) {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(SimJobs::new(0));
        let ice = PhysicsMaterial {
            name: "ice".to_string(),
            surface: ICE,
            ..PhysicsMaterial::default()
        };
        assert_eq!(desc.materials.add(ice), Ok(PhysicsMaterialId(1)));
        PhysicsPlugin::new(desc).install(&mut world).unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        let model = VehicleModel::new(vehicle.clone()).unwrap();
        let models = world.resource_mut::<VehicleModels>().unwrap();
        models.insert(MODEL, model.clone());
        let ice = "(surfaces: [(surface: 7, grip: 0.25)])";
        world.insert_resource(SurfaceGripTable::from_ron(ice).unwrap());
        (world, model)
    }

    fn spawned(mut world: World, model: VehicleModel, tilt: Quat, speed: f32) -> Self {
        let up = tilt.rotate(Vec3::Y) * ride_height(model.desc());
        let spawn = VehicleSpawn {
            rotation: tilt,
            velocity: Velocity {
                linear: tilt.rotate(-Vec3::Z) * speed,
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(MODEL, WorldPos::ORIGIN.offset(up))
        };
        let vehicle = spawn_vehicle(&mut world, &spawn).unwrap();
        Self {
            moving: false,
            world,
            vehicle,
            model,
        }
    }

    /// Rolling ahead at `speed` in the middle of 300 m of ground.
    pub fn new(desc: &VehicleDesc, ground: Ground, speed: f32) -> Self {
        Self::new_in(PhysicsWorldDesc::default(), desc, ground, speed)
    }

    /// The same in a world of that kind.
    pub fn new_in(world: PhysicsWorldDesc, desc: &VehicleDesc, ground: Ground, speed: f32) -> Self {
        let (mut world, model) = Self::empty_with(desc, world);
        if ground == Ground::Patches {
            for strip in -100..100 {
                let place = WorldTransform::at(at(strip as f32 + 0.5, -1.0, 0.0));
                let shape = ShapeRef::cuboid(Vec3::new(0.5, 1.0, 150.0));
                let material = PhysicsMaterialId((strip & 1) as u16);
                solid(&mut world, place, shape, material);
            }
            return Self::spawned(world, model, Quat::IDENTITY, speed);
        }
        if ground == Ground::Loose {
            let place = WorldTransform::at(at(0.0, -0.25, 0.0));
            let shape = ShapeRef::cuboid(Vec3::new(50.0, 0.25, 50.0));
            let slab = solid(&mut world, place, shape, PhysicsMaterialId(0));
            let (mass, turn) = (60_000.0, 60_000.0 * 2500.0 / 3.0);
            let body = RigidBody {
                mass: MassProps::Explicit {
                    mass,
                    center_of_mass: Vec3::ZERO,
                    inertia: Vec3::new(turn, 2.0 * turn, turn),
                },
                ..RigidBody::dynamic()
            };
            world.insert(slab, body).unwrap();
        }
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            let middle = (100.0 * x as f32, 100.0 * z as f32);
            let (shape, y) = match ground {
                Ground::Slabs | Ground::Ice | Ground::Patches => {
                    (ShapeRef::cuboid(Vec3::new(50.0, 1.0, 50.0)), -1.0)
                }
                Ground::Loose => (ShapeRef::cuboid(Vec3::new(50.0, 1.0, 50.0)), -1.5),
                Ground::Rolling => (rolling(middle), 0.0),
                Ground::Terrain => (level(), 0.0),
            };
            let place = WorldTransform::at(at(middle.0, y, middle.1));
            let material = PhysicsMaterialId(u16::from(ground == Ground::Ice));
            solid(&mut world, place, shape, material);
        }
        let mut drive = Self::spawned(world, model, Quat::IDENTITY, speed);
        drive.moving = ground == Ground::Loose;
        drive
    }

    /// At rest on a slab, in a world of regions with nothing else in its own.
    pub fn in_regions(desc: &VehicleDesc) -> Self {
        let regions = PhysicsWorldDesc {
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
            ..PhysicsWorldDesc::default()
        };
        let (mut world, model) = Self::empty_with(desc, regions);
        let shape = ShapeRef::cuboid(Vec3::new(50.0, 1.0, 50.0));
        let place = WorldTransform::at(at(0.0, -1.0, 0.0));
        solid(&mut world, place, shape, PhysicsMaterialId(0));
        Self::spawned(world, model, Quat::IDENTITY, 0.0)
    }

    /// At rest on a slope that falls ahead of it and to its side.
    pub fn on_slope(desc: &VehicleDesc, degrees: f32) -> Self {
        let axis = Vec3::new(-1.0, 0.0, -0.5);
        let tilt = Quat::from_axis_angle(axis, degrees.to_radians());
        Self::on_tilted(desc, tilt, Quat::IDENTITY)
    }

    /// On a slope with the nose turned from straight down it by `heading`, in degrees.
    pub fn on_slope_heading(desc: &VehicleDesc, degrees: f32, heading: f32) -> Self {
        let tilt = Quat::from_axis_angle(-Vec3::X, degrees.to_radians());
        let turn = Quat::from_axis_angle(Vec3::Y, heading.to_radians());
        Self::on_tilted(desc, tilt, turn)
    }

    fn on_tilted(desc: &VehicleDesc, tilt: Quat, turn: Quat) -> Self {
        let (mut world, model) = Self::empty(desc);
        let place = WorldTransform {
            position: WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y)),
            rotation: tilt,
        };
        let shape = ShapeRef::cuboid(Vec3::new(10.0, 1.0, 10.0));
        solid(&mut world, place, shape, PhysicsMaterialId(0));
        Self::spawned(world, model, tilt * turn, 0.0)
    }

    pub fn tyres(&mut self, tyres: TyreModelKind) {
        let settings = self.world.resource_mut::<VehicleSettings>().unwrap();
        settings.tyre_model = tyres;
    }

    pub fn fidelity(&mut self, fidelity: Fidelity) {
        let vehicle = self.world.get_mut::<Vehicle>(self.vehicle).unwrap();
        vehicle.fidelity = fidelity;
    }

    pub fn step(&mut self, input: VehicleInput) {
        *self.world.get_mut::<VehicleInput>(self.vehicle).unwrap() = input;
        self.world.run_schedule();
    }

    pub fn body(&self) -> BodyHandle {
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        physics.body_of(self.vehicle).unwrap()
    }

    pub fn wheels(&self) -> Wheels {
        // A vehicle that has not run yet has none.
        let wheels = self.world.get::<Wheels>(self.vehicle);
        wheels.copied().unwrap_or_default()
    }

    /// The chassis as physics has it.
    pub fn chassis(&self) -> ChassisKinematics {
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let Some(body) = physics.body_of(self.vehicle) else {
            let at = self.world.get::<WorldTransform>(self.vehicle).unwrap();
            return ChassisKinematics {
                position: at.position,
                rotation: at.rotation,
                linear: Vec3::ZERO,
                angular: Vec3::ZERO,
                body: None,
            };
        };
        let (position, rotation) = physics.body_pose(body).unwrap();
        let (linear, angular) = physics.body_velocity(body).unwrap();
        ChassisKinematics {
            position,
            rotation,
            linear,
            angular,
            body: Some(body),
        }
    }

    /// Everything that decides the next tick.
    pub fn state(&self) -> (ChassisKinematics, Wheels) {
        (self.chassis(), self.wheels())
    }

    pub fn net_state(&self) -> VehicleNetState {
        VehicleNetState::pack(&self.model, &self.chassis(), DT, &self.wheels())
    }

    /// The wheels as they come out of the network's state.
    pub fn round_trip(&mut self) {
        let mut bytes = Vec::new();
        self.net_state().to_bytes(&mut bytes);
        let net = VehicleNetState::from_bytes(&bytes).unwrap();
        let wheels = net.unpack(&self.model, &self.chassis(), DT).unwrap();
        self.set_wheels(wheels);
    }

    fn set_wheels(&mut self, wheels: Wheels) {
        // A vehicle that has not run yet has none to replace.
        if let Some(slot) = self.world.get_mut::<Wheels>(self.vehicle) {
            *slot = wheels;
        }
    }

    pub fn restore(&mut self, physics: &PhysicsSnapshot, wheels: Wheels) {
        let world = self.world.resource_mut::<PhysicsWorld>().unwrap();
        world.restore(physics).unwrap();
        self.set_wheels(wheels);
        // Physics takes a component that says another place than its body for a teleport.
        let chassis = self.chassis();
        *self.world.get_mut::<WorldTransform>(self.vehicle).unwrap() = WorldTransform {
            position: chassis.position,
            rotation: chassis.rotation,
        };
    }

    /// The vehicle put where another one is.
    pub fn put(&mut self, chassis: ChassisKinematics, wheels: Wheels) {
        let body = self.body();
        let physics = self.world.resource_mut::<PhysicsWorld>().unwrap();
        physics
            .teleport_body(body, chassis.position, chassis.rotation)
            .unwrap();
        physics
            .set_velocity(body, chassis.linear, chassis.angular)
            .unwrap();
        self.set_wheels(wheels);
        *self.world.get_mut::<WorldTransform>(self.vehicle).unwrap() = WorldTransform {
            position: chassis.position,
            rotation: chassis.rotation,
        };
    }

    /// Before the first step: so far behind the middle of its ground.
    pub fn start_back(&mut self, metres: f32) {
        let at = self.world.get_mut::<WorldTransform>(self.vehicle).unwrap();
        at.position = at.position.offset(Vec3::Z * metres);
    }

    /// A box that stands there.
    pub fn block(&mut self, middle: Vec3, half_extents: Vec3) {
        let place = WorldTransform::at(WorldPos::ORIGIN.offset(middle));
        let shape = ShapeRef::cuboid(half_extents);
        solid(&mut self.world, place, shape, PhysicsMaterialId(0));
    }

    /// A blow to the chassis, to the right of the world, so far above its origin.
    pub fn kick(&mut self, impulse: f32, above_m: f32) {
        let (body, at) = (self.body(), self.chassis().position);
        let physics = self.world.resource_mut::<PhysicsWorld>().unwrap();
        physics
            .apply_impulse(body, Vec3::X * impulse, at.offset(Vec3::Y * above_m))
            .unwrap();
    }

    /// The vehicle lifted straight up as it goes.
    pub fn lift(&mut self, height: f32) {
        let mut chassis = self.chassis();
        chassis.position = chassis.position.offset(Vec3::new(0.0, height, 0.0));
        self.put(chassis, self.wheels());
    }

    /// Its model reloaded.
    pub fn reload(&mut self, desc: &VehicleDesc) {
        self.model = VehicleModel::new(desc.clone()).unwrap();
        let models = self.world.resource_mut::<VehicleModels>().unwrap();
        models.insert(MODEL, self.model.clone());
    }

    pub fn damage(&self) -> VehicleDamage {
        *self.world.get::<VehicleDamage>(self.vehicle).unwrap()
    }

    pub fn set_damage(&mut self, damage: VehicleDamage) {
        *self.world.get_mut::<VehicleDamage>(self.vehicle).unwrap() = damage;
    }

    /// What its damage does to its step.
    pub fn effects(&self) -> DamageEffects {
        let damage = self.world.get::<VehicleDamage>(self.vehicle);
        damage.map_or_else(DamageEffects::default, |damage| {
            DamageEffects::of(self.model.desc(), damage)
        })
    }

    /// Takes a share of a component's health.
    pub fn hurt(&mut self, name: &str, share: f32) {
        let id = self.model.damage_component(name).unwrap();
        let most = self.model.desc().damage.components[usize::from(id.0)].max_health;
        damage_vehicle(&mut self.world, self.vehicle, id, share * most, None).unwrap();
    }

    /// How far two vehicles are apart, in metres and in degrees.
    pub fn apart(&self, other: &Self) -> (f32, f32) {
        let (a, b) = (self.chassis(), other.chassis());
        let turned = euc_math::quant::quat_angle_degrees(a.rotation, b.rotation);
        (a.position.relative_to(b.position).length(), turned)
    }

    /// The wheels' part of a tick, outside the schedule.
    pub fn step_alone(&self, input: &VehicleInput, wheels: &mut Wheels) -> ChassisForces {
        self.step_from(input, &self.chassis(), wheels)
    }

    /// The same for a chassis that moves as `chassis` says.
    pub fn step_from(
        &self,
        input: &VehicleInput,
        chassis: &ChassisKinematics,
        wheels: &mut Wheels,
    ) -> ChassisForces {
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let settings = self.world.resource::<VehicleSettings>().unwrap();
        let layer = self.world.get::<Collider>(self.vehicle).unwrap().layer;
        let desc = physics.desc();
        let ctx = VehicleStepContext {
            query: &physics.query(),
            filter: QueryFilter::default().layers(desc.matrix.row(layer)),
            materials: &desc.materials,
            surfaces: self.world.resource::<SurfaceGripTable>().unwrap(),
            tyres: settings.tyre_model,
            wetness: settings.wetness,
            substeps: settings.substeps,
            assists: settings.assists,
            damage: self.effects(),
            ground: self.moving.then(|| MovingGround::new(physics, &[])),
            water: None,
            dt: desc.tick_dt(),
            tick_dt: desc.tick_dt(),
        };
        let fidelity = self.world.get::<Vehicle>(self.vehicle).unwrap().fidelity;
        step_vehicle(&ctx, &self.model, fidelity, input, chassis, wheels)
    }

    /// A tick of this vehicle's body and nothing else, as prediction runs one again.
    pub fn resimulate(&mut self, input: &VehicleInput) {
        let mut wheels = self.wheels();
        let forces = self.step_alone(input, &mut wheels);
        self.set_wheels(wheels);
        let body = self.body();
        let jobs = self.world.resource::<SimJobs>().unwrap().clone();
        let physics = self.world.resource_mut::<PhysicsWorld>().unwrap();
        for (impulse, at) in forces.impulses() {
            physics.apply_impulse(body, *impulse, *at).unwrap();
        }
        physics
            .step_subset(&jobs.0, f64::from(DT), &[body])
            .unwrap();
    }
}

fn level() -> ShapeRef {
    ShapeRef::HeightField {
        rows: 101,
        cols: 101,
        heights: vec![0.0; 101 * 101],
        scale: Vec3::new(100.0, 1.0, 100.0),
    }
}

pub fn rolling((x, z): (f32, f32)) -> ShapeRef {
    let wave = |at: f32, long: f32| 1.0 - (std::f32::consts::TAU * at / long).cos();
    let heights = (0..101 * 101)
        .map(|i| {
            let (col, row) = ((i % 101) as f32, (i / 101) as f32);
            0.05 * (wave(z + row - 50.0, 50.0) + wave(x + col - 50.0, 100.0 / 3.0))
        })
        .collect();
    ShapeRef::HeightField {
        rows: 101,
        cols: 101,
        heights,
        scale: Vec3::new(100.0, 1.0, 100.0),
    }
}
