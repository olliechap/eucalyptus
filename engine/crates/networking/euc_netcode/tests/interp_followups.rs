//! NETC-46: the interpolation follow-ups left open by NETC-05, on a bare client world drawn a
//! frame at a time as NETC-05's fixture draws it: per-class extrapolation caps, the blend-out
//! when data resumes, the per-type delay multiplier and its hit-relevance guard, the sweep that
//! stops a run-on short of static geometry, and afterimages of despawned proxies.

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    clear_afterimages, Afterimages, InterpClass, InterpOptions, Interpolated, InterpolatedPose,
    InterpolationBuffer, InterpolationClock, InterpolationConfig, Lingering, PredictedComponent,
    PredictedPose, Prediction, PredictionClient, PredictionConfig, VisualError,
    INTERPOLATION_STATES, MAX_AFTERIMAGES, MAX_EXTRAPOLATION_SWEEPS, MAX_INTERPOLATION_STATES,
};
use euc_physics::{
    BodyDesc, BodyKind, Collider, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef,
    VisualOffset, WorldTransform,
};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

const DT: f64 = 1.0 / 60.0;
/// Every entity runs along +x at this speed.
const SPEED: f32 = 6.0;

#[derive(
    Reflect, NetCodec, Replicated, PredictedComponent, Interpolated, Clone, Copy, Debug, PartialEq,
)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
#[interpolated(pose)]
pub struct Mover {
    #[net(range = -1024.0..=1024.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    #[interpolate(hermite = vx)]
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
}

impl Component for Mover {}

impl PredictedPose for Mover {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, new.y - old.y, new.z - old.z),
            rotation: Quat::IDENTITY,
        }
    }
}

impl InterpolatedPose for Mover {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        (
            WorldPos(DVec3::new(
                f64::from(self.x),
                f64::from(self.y),
                f64::from(self.z),
            )),
            Quat::IDENTITY,
        )
    }
}

/// Entity `i`'s state at server tick `tick`: along +x from 0 at tick 1000, its own lane in z.
fn state(i: usize, tick: u64) -> Mover {
    Mover {
        x: (tick as f32 - 1000.0) * SPEED / 60.0,
        y: 0.5,
        z: i as f32 * 3.0,
        vx: SPEED,
    }
}

struct Fixture {
    world: World,
    client: PredictionClient,
    entities: Vec<Entity>,
    tick: u64,
    /// Whether a state arrives each frame (false: an outage).
    sending: bool,
    /// States arrive this many ticks old (an extrapolating stream).
    stale: u64,
}

impl Fixture {
    fn new(n: usize, prediction: Prediction) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(InterpolationClock::new(InterpolationConfig::default()));
        world.insert_resource(prediction.afterimages());
        let entities = (0..n)
            .map(|i| {
                let e = world.spawn();
                let s = state(i, 1000);
                world
                    .insert(e, WorldTransform::at(s.pose().unwrap().0))
                    .unwrap();
                world.insert(e, VisualOffset::default()).unwrap();
                world.insert(e, s).unwrap();
                world
                    .insert(e, InterpolationBuffer::<Mover>::new(60))
                    .unwrap();
                e
            })
            .collect();
        Self {
            world,
            client: PredictionClient::new(prediction, PredictionConfig::default()),
            entities,
            tick: 1000,
            sending: true,
            stale: 0,
        }
    }

    fn with(options: InterpOptions, n: usize) -> Self {
        let mut p = Prediction::new();
        p.interpolate::<Mover>();
        p.interpolation_options::<Mover>(options).unwrap();
        Self::new(n, p)
    }

    fn frame(&mut self) {
        self.tick += 1;
        let clock = self.world.resource_mut::<InterpolationClock>().unwrap();
        clock.tick_render(DT);
        if self.sending {
            clock.on_server_tick(self.tick);
        }
        let now = clock.now_s();
        if self.sending {
            let at = self.tick - self.stale;
            for (i, &e) in self.entities.iter().enumerate() {
                let s = state(i, at);
                if let Some(b) = self.world.get_mut::<InterpolationBuffer<Mover>>(e) {
                    b.push(at, now, s);
                }
                if let Some(wt) = self.world.get_mut::<WorldTransform>(e) {
                    *wt = WorldTransform::at(s.pose().unwrap().0);
                }
            }
        }
        self.client.interpolate(&mut self.world, DT);
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame();
        }
    }

    /// Where `e` is drawn on x.
    fn drawn_x(&self, e: Entity) -> f64 {
        let wt = self.world.get::<WorldTransform>(e).unwrap();
        let off = self.world.get::<VisualOffset>(e).unwrap();
        wt.position.0.x + f64::from(off.translation.x)
    }

    fn newest_x(&self, e: Entity) -> f64 {
        f64::from(
            self.world
                .get::<InterpolationBuffer<Mover>>(e)
                .unwrap()
                .newest()
                .unwrap()
                .x,
        )
    }

    /// Where `e`'s buffer alone puts it at render time: no blend.
    fn raw_x(&self, e: Entity) -> f64 {
        let clock = self.world.resource::<InterpolationClock>().unwrap();
        let b = self.world.get::<InterpolationBuffer<Mover>>(e).unwrap();
        let s = b
            .sample(
                clock.render_tick().unwrap(),
                clock.extrapolate_caps().pawn_s,
            )
            .unwrap();
        f64::from(s.value().x)
    }

    /// The furthest `e` is drawn past its newest state over an outage of `frames`.
    fn run_on(&mut self, e: Entity, frames: usize) -> f64 {
        self.sending = false;
        let mut furthest: f64 = 0.0;
        for _ in 0..frames {
            self.frame();
            furthest = furthest.max(self.drawn_x(e) - self.newest_x(e));
        }
        furthest
    }

    fn stats(&self) -> euc_netcode::InterpolationStats {
        self.world.resource::<InterpolationClock>().unwrap().stats()
    }
}

fn vehicle() -> InterpOptions {
    InterpOptions {
        class: InterpClass::Vehicle,
        ..InterpOptions::default()
    }
}

// ---------- item 3: per-class caps ----------

/// A pawn runs on past its newest state for `netcode.extrapolate_cap_ms.pawn` (100 ms), a
/// vehicle for `.vehicle` (250 ms), then each holds.
#[test]
fn a_vehicle_runs_on_for_its_own_cap() {
    let per_s = f64::from(SPEED);
    for (options, cap_s) in [(InterpOptions::default(), 0.1), (vehicle(), 0.25)] {
        let mut f = Fixture::with(options, 1);
        f.frames(60);
        let e = f.entities[0];
        let furthest = f.run_on(e, 40);
        assert!(
            (furthest - cap_s * per_s).abs() < 0.08,
            "{:?}: ran on {furthest} m, the cap is {} m",
            options.class,
            cap_s * per_s
        );
        assert!(f.stats().capped > 0);
    }
}

// ---------- item 4: the blend-out ----------

/// Data resuming after a run-on does not snap to the new sample: the error between where the
/// entity ran on to and where the new data puts it blends out linearly over 150 ms, after which
/// it is drawn exactly where its buffer puts it.
#[test]
fn resumed_data_blends_out_the_extrapolation_error() {
    let mut f = Fixture::with(InterpOptions::default(), 1);
    f.frames(60);
    let e = f.entities[0];
    // Stopped for 12 ticks on the server's side, then on along its path: the client ran on to
    // its cap and held there.
    f.run_on(e, 12);
    f.sending = true;
    let before = f.drawn_x(e);
    f.frame();
    assert_eq!(f.stats().blend_outs, 1, "{:?}", f.stats());
    let first = f.drawn_x(e) - f.raw_x(e);
    assert!((f.drawn_x(e) - before).abs() < 1e-3, "drawn where it was");
    assert!(first.abs() > 0.05, "a gap to blend: {first}");
    let mut last = first.abs();
    // 150 ms is 9 frames: the error shrinks every frame and is gone by then.
    for k in 1..=9 {
        f.frame();
        let err = (f.drawn_x(e) - f.raw_x(e)).abs();
        assert!(err < last || err < 1e-6, "frame {k}: {err} after {last}");
        last = err;
    }
    assert!(last < 1e-3, "{last}");
    f.frames(5);
    assert!((f.drawn_x(e) - f.raw_x(e)).abs() < 1e-6);
    assert_eq!(f.stats().blend_outs, 1);
}

// ---------- item 2: the delay multiplier ----------

/// A type with a multiplier of 2 is drawn a further delay behind, except an entity whose own
/// collider is hit-relevant: that is drawn at the shooter's one view time, counted once.
#[test]
fn a_multiplied_type_is_drawn_further_behind_except_a_hit_relevant_entity() {
    let mut f = Fixture::with(
        InterpOptions {
            delay_multiplier: 2.0,
            ..InterpOptions::default()
        },
        2,
    );
    let mut plain = Fixture::with(InterpOptions::default(), 2);
    let mut c = Collider::new(ShapeRef::Sphere { radius: 0.25 });
    c.hit_relevant = true;
    f.world.insert(f.entities[1], c).unwrap();
    f.frames(90);
    plain.frames(90);
    let delay_ticks = f
        .world
        .resource::<InterpolationClock>()
        .unwrap()
        .delay_ticks();
    let behind = |f: &Fixture, e: Entity| f.newest_x(e) - f.drawn_x(e);
    let (far, guarded) = (behind(&f, f.entities[0]), behind(&f, f.entities[1]));
    let expected = delay_ticks * f64::from(SPEED) / 60.0;
    assert!(
        (far - guarded - expected).abs() < 0.02,
        "multiplied {far}, hit-relevant {guarded}, one delay is {expected}"
    );
    let one = behind(&plain, plain.entities[1]);
    assert!((guarded - one).abs() < 1e-3, "{guarded} vs {one}");
    assert_eq!(f.stats().multiplier_refused, 1);
}

/// A multiplied type keeps 8 × ⌈m⌉ states (review R2), so a 4× draw at a 100 ms delay, 24
/// ticks back at a state a tick, fits its 32; drawn in a plain 8-state buffer it would pass the
/// oldest state, and each such draw is held there and counted, never silent.
#[test]
fn a_multiplied_draw_fits_its_larger_buffer_and_a_clamped_one_is_counted() {
    assert_eq!(euc_netcode::buffer_states(1.0), INTERPOLATION_STATES);
    assert_eq!(euc_netcode::buffer_states(1.5), 16);
    assert_eq!(euc_netcode::buffer_states(4.0), MAX_INTERPOLATION_STATES);
    let run = |options: InterpOptions, states: usize| {
        let mut f = Fixture::with(options, 1);
        let e = f.entities[0];
        f.world
            .insert(e, InterpolationBuffer::<Mover>::with_states(60, states))
            .unwrap();
        let clock = f.world.resource_mut::<InterpolationClock>().unwrap();
        clock.set_config(InterpolationConfig {
            delay_min_ms: 100.0,
            delay_max_ms: 100.0,
            ..*clock.config()
        });
        f.frames(120);
        let delay = f
            .world
            .resource::<InterpolationClock>()
            .unwrap()
            .delay_ticks();
        assert_eq!(
            f.world
                .get::<InterpolationBuffer<Mover>>(e)
                .unwrap()
                .capacity(),
            states
        );
        (f.newest_x(e) - f.drawn_x(e), delay, f.stats())
    };
    let four = InterpOptions {
        delay_multiplier: 4.0,
        ..InterpOptions::default()
    };
    let (plain, delay, _) = run(InterpOptions::default(), INTERPOLATION_STATES);
    assert!((delay - 6.0).abs() < 0.01, "{delay}");
    let (far, _, stats) = run(four, euc_netcode::buffer_states(4.0));
    let expected = 3.0 * delay * f64::from(SPEED) / 60.0;
    assert!(
        (far - plain - expected).abs() < 0.02,
        "4×: {far}, 1×: {plain}, three delays: {expected}"
    );
    assert_eq!(stats.multiplier_clamped, 0);
    // The same draw in a plain buffer: held at its oldest state, seven ticks back, and counted
    // on every frame once the buffer is full.
    let (held, _, stats) = run(four, INTERPOLATION_STATES);
    assert!(
        (held - 7.0 * f64::from(SPEED) / 60.0).abs() < 0.02,
        "held {held}"
    );
    assert!(stats.multiplier_clamped >= 110, "{stats:?}");
}

/// The multiplier is 1 to 4, for an interpolated type, and never for a type declared
/// hit-relevant: refused in either order.
#[test]
fn the_multiplier_is_refused_for_hit_relevant_types_in_either_order() {
    let two = InterpOptions {
        delay_multiplier: 2.0,
        ..InterpOptions::default()
    };
    let mut p = Prediction::new();
    assert!(
        p.interpolation_options::<Mover>(two).is_err(),
        "not interpolated"
    );
    p.interpolate::<Mover>();
    for m in [0.5, 4.5, f32::NAN] {
        let bad = InterpOptions {
            delay_multiplier: m,
            ..InterpOptions::default()
        };
        assert!(p.interpolation_options::<Mover>(bad).is_err(), "{m}");
    }
    // Declared first, then multiplied.
    p.hit_relevant::<Mover>().unwrap();
    assert!(p.interpolation_options::<Mover>(two).is_err());
    assert!(p.interpolation_options::<Mover>(vehicle()).is_ok());
    // Multiplied first, then declared.
    let mut q = Prediction::new();
    q.interpolate::<Mover>();
    q.interpolation_options::<Mover>(two).unwrap();
    assert!(q.hit_relevant::<Mover>().is_err());
}

// ---------- item 5: the sweep ----------

/// A physics world with a floor the movers rest on and, when `wall`, a wall across +x at
/// `wall` metres; static.
fn level(wall: Option<f64>) -> PhysicsWorld {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let floor = physics
        .create_body(&BodyDesc::new(
            BodyKind::Static,
            WorldPos(DVec3::new(0.0, -0.5, 0.0)),
        ))
        .unwrap();
    physics
        .attach_collider(
            floor,
            &ColliderDesc::new(ShapeRef::Box {
                half_extents: Vec3::new(500.0, 0.25, 500.0),
            }),
        )
        .unwrap();
    if let Some(x) = wall {
        let w = physics
            .create_body(&BodyDesc::new(
                BodyKind::Static,
                WorldPos(DVec3::new(x + 0.1, 0.5, 0.0)),
            ))
            .unwrap();
        physics
            .attach_collider(
                w,
                &ColliderDesc::new(ShapeRef::Box {
                    half_extents: Vec3::new(0.1, 2.0, 500.0),
                }),
            )
            .unwrap();
    }
    physics.step(&JobSystem::new(0), 1.0 / 60.0);
    physics
}

const RADIUS: f32 = 0.25;

/// A vehicle-class fixture of `n` movers with sphere colliders, over `level`.
fn swept(n: usize, physics: PhysicsWorld) -> Fixture {
    let mut f = Fixture::with(vehicle(), n);
    f.world.insert_resource(physics);
    for &e in &f.entities {
        f.world
            .insert(e, Collider::new(ShapeRef::Sphere { radius: RADIUS }))
            .unwrap();
    }
    f
}

/// A run-on toward a wall stops 2 cm short of it, swept with the entity's own collider and
/// counted; one resting on the floor slides over it unblocked.
#[test]
fn a_run_on_stops_short_of_static_geometry() {
    let mut open = swept(1, level(None));
    open.frames(60);
    let e = open.entities[0];
    let newest = open.newest_x(e);
    let free = open.run_on(e, 30);
    assert!(free > 1.3, "on the floor alone it runs on {free} m");
    assert_eq!(open.stats().blocked, 0, "{:?}", open.stats());
    assert!(open.stats().sweeps > 0);

    // The same, with a wall 0.6 m past where it was last heard of.
    let mut f = swept(1, level(Some(newest + 0.6)));
    f.frames(60);
    assert!((f.newest_x(e) - newest).abs() < 1e-6);
    let ran = f.run_on(e, 30);
    let limit = 0.6 - f64::from(RADIUS) - 0.02;
    assert!(
        ran <= limit + 1e-3 && ran > limit - 0.05,
        "ran on {ran} m; the wall stops it at {limit} m"
    );
    assert!(f.stats().blocked > 0, "{:?}", f.stats());
}

/// Steady interpolation casts nothing; a frame casts at most its budget, and an entity past it
/// holds its newest state, counted.
#[test]
fn sweeps_are_cast_only_while_extrapolating_and_within_a_frame_budget() {
    let n = MAX_EXTRAPOLATION_SWEEPS as usize + 8;
    let mut f = swept(n, level(None));
    f.frames(60);
    assert_eq!(f.stats().sweeps, 0, "steady: {:?}", f.stats());
    f.sending = false;
    f.frames(4);
    // Every frame that ran them on cast its budget and held the other 8.
    let s = f.stats();
    let budget = u64::from(MAX_EXTRAPOLATION_SWEEPS);
    assert!(
        s.sweeps >= budget && s.sweeps.is_multiple_of(budget),
        "{s:?}"
    );
    assert_eq!(s.sweeps_over_budget, s.sweeps / budget * 8, "{s:?}");
    let held = f
        .entities
        .iter()
        .filter(|&&e| (f.drawn_x(e) - f.newest_x(e)).abs() < 1e-6)
        .count();
    assert!(held >= 8, "{held} held");
}

// ---------- item 1: afterimages ----------

fn lingering() -> Prediction {
    let mut p = Prediction::new();
    p.interpolate::<Mover>();
    p.linger::<Mover>().unwrap();
    p
}

fn afterimages(world: &World) -> Vec<Entity> {
    let mut q = euc_ecs::QueryState::<Entity, euc_ecs::With<Lingering>>::new(world);
    q.iter(world).collect()
}

/// A despawned remote proxy leaves an afterimage that carries only the draw components, is
/// drawn on from where the proxy was, and ends when render time reaches the despawn tick with
/// exactly one cue.
#[test]
fn a_despawned_proxy_is_drawn_until_render_time_reaches_its_despawn() {
    let mut f = Fixture::new(1, lingering());
    f.frames(60);
    let e = f.entities[0];
    let drawn = f.drawn_x(e);
    let tick = f.tick;
    euc_netcode::__test::on_despawned(&mut f.world, e, tick);
    f.world.despawn(e).unwrap();
    f.entities.clear();
    let images = afterimages(&f.world);
    assert_eq!(images.len(), 1);
    let image = images[0];
    // A picture, not a live entity: no gameplay, replicated or physics component.
    assert!(f.world.get::<Mover>(image).is_none());
    assert!(f.world.get::<Collider>(image).is_none());
    assert!(f.world.get::<InterpolationBuffer<Mover>>(image).is_some());
    let until = f.world.get::<Lingering>(image).unwrap().until_tick;
    assert!(until <= tick);
    let images_x = |f: &Fixture| f.drawn_x(image);
    assert!((images_x(&f) - drawn).abs() < 1e-6);
    let mut frames = 0;
    let mut last = images_x(&f);
    while !afterimages(&f.world).is_empty() {
        f.frame();
        frames += 1;
        assert!(frames < 30, "never ended");
        if f.world.get::<Lingering>(image).is_some() {
            let x = images_x(&f);
            assert!(x > last, "drawn on along its path");
            last = x;
        }
    }
    let delay = f
        .world
        .resource::<InterpolationClock>()
        .unwrap()
        .delay_ticks();
    assert!(
        (frames as f64 - delay).abs() <= 2.0,
        "{frames} frames for a {delay}-tick delay"
    );
    let a = f.world.resource_mut::<Afterimages>().unwrap();
    let cues: Vec<_> = a.drain_despawns().collect();
    assert_eq!(cues.len(), 1, "{cues:?}");
    assert_eq!(cues[0].tick, tick);
    assert!(
        cues[0].component.ends_with("Mover"),
        "{}",
        cues[0].component
    );
    let s = a.stats();
    assert_eq!((s.spawned, s.ended, s.not_needed), (1, 1, 0));
}

/// A despawn render time has already reached spawns nothing and cues at once; a predicted
/// entity's despawn is the client's own and does neither.
#[test]
fn an_afterimage_is_spawned_only_for_a_remote_proxy_still_ahead_of_render_time() {
    let mut f = Fixture::new(2, lingering());
    f.frames(60);
    let render = f
        .world
        .resource::<InterpolationClock>()
        .unwrap()
        .render_tick()
        .unwrap();
    let e = f.entities[0];
    euc_netcode::__test::on_despawned(&mut f.world, e, render.floor() as u64 - 1);
    assert!(afterimages(&f.world).is_empty());
    let p = f.entities[1];
    f.world.insert(p, euc_netcode::Predicted).unwrap();
    euc_netcode::__test::on_despawned(&mut f.world, p, f.tick);
    assert!(afterimages(&f.world).is_empty());
    let a = f.world.resource_mut::<Afterimages>().unwrap();
    assert_eq!(a.drain_despawns().count(), 1);
    assert_eq!(a.stats().not_needed, 1);
}

/// At most [`MAX_AFTERIMAGES`] exist: the oldest ends at once, with its cue, counted. A clear
/// (resync, lost connection, unload) removes every one with no cue.
#[test]
fn afterimages_are_capped_and_cleared() {
    let n = MAX_AFTERIMAGES + 3;
    let mut f = Fixture::new(n, lingering());
    f.frames(60);
    let tick = f.tick;
    for &e in &f.entities.clone() {
        euc_netcode::__test::on_despawned(&mut f.world, e, tick);
        f.world.despawn(e).unwrap();
    }
    f.entities.clear();
    assert_eq!(afterimages(&f.world).len(), MAX_AFTERIMAGES);
    {
        let a = f.world.resource_mut::<Afterimages>().unwrap();
        assert_eq!(a.stats().over_cap, 3);
        assert_eq!(a.drain_despawns().count(), 3);
    }
    clear_afterimages(&mut f.world);
    assert!(afterimages(&f.world).is_empty());
    let a = f.world.resource_mut::<Afterimages>().unwrap();
    assert_eq!(a.stats().cleared, MAX_AFTERIMAGES as u64);
    assert_eq!(a.drain_despawns().count(), 0);
}
