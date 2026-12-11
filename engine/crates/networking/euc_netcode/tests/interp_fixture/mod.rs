//! A client world drawing remote entities from their interpolation buffers (NETC-05), stepped a
//! frame at a time with a new server state for every entity each frame: the bench and the
//! allocation count share it.

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    Interpolated, InterpolatedPose, InterpolationBuffer, InterpolationClock, InterpolationConfig,
    PredictedComponent, PredictedPose, Prediction, PredictionClient, PredictionConfig, VisualError,
};
use euc_physics::WorldTransform;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

const DT: f64 = 1.0 / 60.0;

/// A remote pawn's or prop's pose and velocity.
#[derive(
    Reflect, NetCodec, Replicated, PredictedComponent, Interpolated, Clone, Copy, Debug, PartialEq,
)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
#[interpolated(pose)]
pub struct Remote {
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    #[interpolate(hermite = vx)]
    pub x: f32,
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    pub y: f32,
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    #[interpolate(hermite = vz)]
    pub z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    pub vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    pub vz: f32,
    #[net(range = -4.0..=4.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    #[interpolate(angle)]
    pub yaw: f32,
    pub grounded: bool,
}

impl Component for Remote {}

impl PredictedPose for Remote {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, new.y - old.y, new.z - old.z),
            rotation: Quat::IDENTITY,
        }
    }
}

impl InterpolatedPose for Remote {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        (
            WorldPos(DVec3::new(
                f64::from(self.x),
                f64::from(self.y),
                f64::from(self.z),
            )),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), self.yaw),
        )
    }
}

/// Entity `i`'s state at server tick `tick`: each walks its own circle.
fn state(i: usize, tick: u64) -> Remote {
    let t = tick as f32 / 60.0 + i as f32;
    let (r, w) = (2.0 + (i % 7) as f32, 0.5 + (i % 5) as f32 * 0.1);
    Remote {
        x: r * (w * t).cos() + i as f32,
        y: 0.0,
        z: r * (w * t).sin(),
        vx: -r * w * (w * t).sin(),
        vz: r * w * (w * t).cos(),
        yaw: (w * t).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI,
        grounded: true,
    }
}

pub struct Fixture {
    pub world: World,
    pub client: PredictionClient,
    pub entities: Vec<Entity>,
    tick: u64,
    /// States arrive this many ticks old: render time runs past every entity's newest state.
    stale: u64,
}

impl Fixture {
    /// `n` remote entities, each with a full buffer and a first drawn frame behind it.
    pub fn new(n: usize) -> Self {
        Self::registered(n, false)
    }

    /// [`Self::new`], with `Remote` registered interpolated-only (NETC-17) when `only`: drawn
    /// as a door or NPC nothing predicts is.
    pub fn registered(n: usize, only: bool) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(InterpolationClock::new(InterpolationConfig::default()));
        let entities = (0..n)
            .map(|i| {
                let e = world.spawn();
                let s = state(i, 0);
                world
                    .insert(e, WorldTransform::at(s.pose().unwrap().0))
                    .unwrap();
                world.insert(e, s).unwrap();
                world
                    .insert(e, InterpolationBuffer::<Remote>::new(60))
                    .unwrap();
                e
            })
            .collect();
        let mut prediction = Prediction::new();
        if only {
            prediction.interpolate_only::<Remote>();
        } else {
            prediction.interpolate::<Remote>();
        }
        let client = PredictionClient::new(prediction, PredictionConfig::default());
        let mut f = Self {
            world,
            client,
            entities,
            tick: 1000,
            stale: 0,
        };
        for _ in 0..60 {
            f.frame();
        }
        f
    }

    /// NETC-46's worst case: every one of `n` entities extrapolating every frame, each with a
    /// capsule collider over a static floor, so every run-on is swept until the frame's budget
    /// of sweeps is spent and the rest hold.
    pub fn extrapolating(n: usize) -> Self {
        let mut f = Self::new(n);
        let mut physics = euc_physics::PhysicsWorld::new(euc_physics::PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            ..euc_physics::PhysicsWorldDesc::default()
        })
        .unwrap();
        let floor = physics
            .create_body(&euc_physics::BodyDesc::new(
                euc_physics::BodyKind::Static,
                WorldPos(DVec3::new(0.0, -1.5, 0.0)),
            ))
            .unwrap();
        physics
            .attach_collider(
                floor,
                &euc_physics::ColliderDesc::new(euc_physics::ShapeRef::Box {
                    half_extents: Vec3::new(1000.0, 0.5, 1000.0),
                }),
            )
            .unwrap();
        physics.step(&euc_kernel::JobSystem::new(0), DT);
        f.world.insert_resource(physics);
        for &e in &f.entities {
            f.world
                .insert(
                    e,
                    euc_physics::Collider::new(euc_physics::ShapeRef::Capsule {
                        half_height: 0.5,
                        radius: 0.3,
                    }),
                )
                .unwrap();
        }
        // Two ticks past the delay: inside the pawn cap of 6 ticks, so every sample runs on.
        let delay = f
            .world
            .resource::<InterpolationClock>()
            .unwrap()
            .delay_ticks();
        f.stale = delay.ceil() as u64 + 2;
        for _ in 0..30 {
            f.frame();
        }
        f
    }

    /// One frame: the render clock moves on, a server state for every entity arrives (as the
    /// prediction sink pushes it), and every entity is drawn at render time.
    pub fn frame(&mut self) {
        self.tick += 1;
        let clock = self.world.resource_mut::<InterpolationClock>().unwrap();
        clock.tick_render(DT);
        clock.on_server_tick(self.tick);
        let now = clock.now_s();
        for (i, &e) in self.entities.iter().enumerate() {
            let at = self.tick - self.stale;
            let s = state(i, at);
            self.world
                .get_mut::<InterpolationBuffer<Remote>>(e)
                .unwrap()
                .push(at, now, s);
            *self.world.get_mut::<WorldTransform>(e).unwrap() =
                WorldTransform::at(s.pose().unwrap().0);
        }
        self.client.interpolate(&mut self.world, DT);
    }
}
