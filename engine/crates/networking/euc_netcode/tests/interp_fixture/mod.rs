//! A client world drawing remote entities from their interpolation buffers (NETC-05), stepped a
//! frame at a time with a new server state for every entity each frame: the bench and the
//! allocation count share it.

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    hermite, lerp_angle, Interpolated, InterpolationBuffer, InterpolationClock,
    InterpolationConfig, PredictedComponent, PredictedPose, Prediction, PredictionClient,
    PredictionConfig, VisualError,
};
use euc_physics::WorldTransform;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

const DT: f64 = 1.0 / 60.0;

/// A remote pawn's or prop's pose and velocity.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted(pose)]
pub struct Remote {
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    pub x: f32,
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    pub y: f32,
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    pub z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    pub vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    pub vz: f32,
    #[net(range = -4.0..=4.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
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

impl Interpolated for Remote {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
        Self {
            x: hermite(a.x, a.vx, b.x, b.vx, t, dt_s),
            y: a.y + (b.y - a.y) * t,
            z: hermite(a.z, a.vz, b.z, b.vz, t, dt_s),
            vx: a.vx + (b.vx - a.vx) * t,
            vz: a.vz + (b.vz - a.vz) * t,
            yaw: lerp_angle(a.yaw, b.yaw, t),
            grounded: a.grounded,
        }
    }

    fn extrapolate(last: &Self, dt_s: f32) -> Self {
        Self {
            x: last.x + last.vx * dt_s,
            z: last.z + last.vz * dt_s,
            ..*last
        }
    }

    fn pose(&self) -> Option<(WorldPos, Quat)> {
        Some((
            WorldPos(DVec3::new(
                f64::from(self.x),
                f64::from(self.y),
                f64::from(self.z),
            )),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), self.yaw),
        ))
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
}

impl Fixture {
    /// `n` remote entities, each with a full buffer and a first drawn frame behind it.
    pub fn new(n: usize) -> Self {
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
        prediction.interpolate::<Remote>();
        let client = PredictionClient::new(prediction, PredictionConfig::default());
        let mut f = Self {
            world,
            client,
            entities,
            tick: 1000,
        };
        for _ in 0..60 {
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
            let s = state(i, self.tick);
            self.world
                .get_mut::<InterpolationBuffer<Remote>>(e)
                .unwrap()
                .push(self.tick, now, s);
            *self.world.get_mut::<WorldTransform>(e).unwrap() =
                WorldTransform::at(s.pose().unwrap().0);
        }
        self.client.interpolate(&mut self.world, DT);
    }
}
