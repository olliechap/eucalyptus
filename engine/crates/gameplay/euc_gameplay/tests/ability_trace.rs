//! The `TraceTarget` task (GAME-66): what an ability's owner aims at becomes its target. Ruling:
//! `reviews/game66-ruling.md`.

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::*;
use euc_math::{Rng, StreamId, Transform, Vec3, WorldPos};
use euc_physics::{
    Collider, CollisionLayer, LayerMask, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, WorldTransform,
};

const SET: &str = r#"(
    name: "character",
    attributes: [
        (name: "health", default: 100.0, min: Some(0.0), max: Some(200.0)),
        (name: "mana", default: 50.0, min: Some(0.0)),
    ],
)"#;

const TAGS: &[&str] = &[
    "State",
    "State.Dead",
    "Team",
    "Team.Friend",
    "Team.Foe",
    "Input.Released",
];

const EFFECTS: &[&str] = &[
    r#"(name: "mark", duration: Instant,
        modifiers: [(attribute: "health", op: Add, magnitude: 5.0)])"#,
    r#"(name: "cost", duration: Instant,
        modifiers: [(attribute: "mana", op: Add, magnitude: -5.0)])"#,
];

/// The layer of the walls that some traces leave out.
const GLASS: CollisionLayer = CollisionLayer::new(3).unwrap();

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos::ORIGIN.offset(Vec3::new(x as f32, y as f32, z as f32))
}

/// What the logic of every ability here was told.
type Traces = Arc<Mutex<Vec<(Option<Entity>, TargetTrace)>>>;

struct Tell(Traces);

impl AbilityLogic for Tell {
    fn on_task_event(&self, ctx: &mut AbilityCtx, event: AbilityTaskEvent) {
        if let AbilityTaskEvent::Traced(found) = event {
            self.0.lock().unwrap().push((ctx.target, found));
        }
    }
}

/// The owner at the origin, looking down -Z, with everything it can do granted.
struct Scene {
    w: World,
    me: Entity,
    told: Traces,
}

impl Scene {
    fn new(tasks: &[(&str, &str)]) -> Self {
        Self::build(tasks, true)
    }

    fn build(tasks: &[(&str, &str)], physics: bool) -> Self {
        let mut w = World::new(WorldDesc::default());
        if physics {
            PhysicsPlugin::new(PhysicsWorldDesc::default())
                .install(&mut w)
                .unwrap();
        }
        let table = TagTable {
            tags: TAGS.iter().map(|t| t.to_string()).collect(),
            redirects: Vec::new(),
        };
        let tags = TagRegistry::from_table(&table).unwrap();
        let mut effects = EffectLibrary::new();
        for e in EFFECTS {
            let effect = GameplayEffect::from_ron(e).unwrap();
            effects.add(effect, &tags).unwrap();
        }
        w.insert_resource(tags);
        w.insert_resource(effects);
        CombatPlugin.install(&mut w);
        let defs = tasks.iter().map(|(id, tasks)| {
            let ron = format!(r#"(id: "{id}", cost: Some("cost"), tasks: [{tasks}])"#);
            AbilityDef::from_ron(&ron).unwrap()
        });
        install_abilities(&mut w, defs.collect()).unwrap();
        let library = w.resource::<AbilityLibrary>().unwrap().clone();
        let told = Traces::default();
        for (id, _) in tasks {
            let logic = w.resource_mut::<AbilityLogicRegistry>().unwrap();
            logic.register(&library, id, Tell(told.clone())).unwrap();
        }
        let me = w.spawn();
        let mut scene = Self { w, me, told };
        scene.dress(me, WorldPos::ORIGIN);
        scene.look(0.0, 0.0);
        for (id, _) in tasks {
            let id = library.id(id).unwrap();
            grant_ability(&mut scene.w, me, id).unwrap();
        }
        scene.tick();
        scene
    }

    /// One pawn ahead, 10 m off, and the ability `it`.
    fn facing(tasks: &str) -> (Self, Entity) {
        let mut s = Self::new(&[("it", tasks)]);
        let foe = s.pawn(0.0, -10.0);
        (s, foe)
    }

    /// Attributes, tags and a box 0.6 m wide and 1.8 m tall on `feet`.
    fn dress(&mut self, e: Entity, feet: WorldPos) {
        let set = AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap());
        self.w.insert(e, set).unwrap();
        self.w.insert(e, TagSet::new()).unwrap();
        self.w.insert(e, WorldTransform::at(feet)).unwrap();
        let collider = Collider {
            local: Transform {
                translation: Vec3::new(0.0, 0.9, 0.0),
                ..Transform::IDENTITY
            },
            ..Collider::new(ShapeRef::cuboid(Vec3::new(0.3, 0.9, 0.3)))
        };
        self.w.insert(e, collider).unwrap();
    }

    fn pawn(&mut self, x: f64, z: f64) -> Entity {
        let e = self.w.spawn();
        self.dress(e, wp(x, 0.0, z));
        self.tick();
        e
    }

    /// A box with an entity of its own, but no attributes or tags.
    fn wall(&mut self, centre: WorldPos, half: Vec3, layer: CollisionLayer) -> Entity {
        let e = self.w.spawn();
        self.w.insert(e, WorldTransform::at(centre)).unwrap();
        let collider = Collider {
            layer,
            ..Collider::new(ShapeRef::cuboid(half))
        };
        self.w.insert(e, collider).unwrap();
        self.tick();
        e
    }

    fn look(&mut self, yaw: f32, pitch: f32) {
        let intent = MoveIntent {
            look_pitch: pitch,
            ..MoveIntent::idle_at(yaw)
        };
        self.w.insert(self.me, PawnInput(intent)).unwrap();
    }

    fn tick(&mut self) {
        self.w.run_fixed_ticks(1);
    }

    fn id(&self, name: &str) -> AbilityId {
        let library = self.w.resource::<AbilityLibrary>().unwrap();
        library.id(name).unwrap()
    }

    fn tag(&mut self, e: Entity, name: &str) {
        let registry = self.w.resource::<TagRegistry>().unwrap().clone();
        let tag = registry.get(name).unwrap();
        let tags = self.w.get_mut::<TagSet>(e).unwrap();
        tags.insert(tag, &registry);
    }

    fn start(&mut self, name: &str, target: Option<Entity>) {
        let id = self.id(name);
        try_activate(&mut self.w, self.me, id, target).unwrap();
    }

    /// Starts `name`, and what its trace found.
    fn found(&mut self, name: &str) -> TargetTrace {
        self.start(name, None);
        let last = *self.told.lock().unwrap().last().expect("it traced");
        last.1
    }

    fn has(&self, e: Entity, name: &str) -> f32 {
        self.w
            .get::<AttributeSet>(e)
            .unwrap()
            .current(name)
            .unwrap()
    }

    /// Whether the effect of an ability landed on `e`.
    fn marked(&self, e: Entity) -> bool {
        self.has(e, "health") > 100.0
    }

    fn active(&self) -> Vec<ActiveAbility> {
        let system = self.w.get::<AbilitySystem>(self.me).unwrap();
        system.active().to_vec()
    }

    fn ended(&mut self) -> Vec<AbilityEndReason> {
        self.tick();
        let ends = self.w.read_events::<AbilityEnded>();
        ends.into_iter().map(|e| e.reason).collect()
    }
}

const MARK: &str = r#"ApplyEffect(effect: "mark", to: Target)"#;

fn traced(rest: &str) -> String {
    format!("TraceTarget({rest}), {MARK}")
}

#[test]
fn a_trace_makes_what_is_looked_at_the_target() {
    let (mut s, foe) = Scene::facing(&traced("reach_m: 20.0"));
    s.start("it", None);
    assert!(s.marked(foe) && !s.marked(s.me));

    let (mut s, foe) = Scene::facing(&traced("reach_m: 20.0"));
    s.look(1.0, 0.0);
    s.start("it", None);
    assert!(!s.marked(foe), "it looked elsewhere");
}

#[test]
fn a_trace_replaces_the_activation_s_target() {
    let (mut s, foe) = Scene::facing(&traced("reach_m: 20.0, on_miss: Keep"));
    let other = s.pawn(8.0, 3.0);
    s.start("it", Some(other));
    assert!(s.marked(foe) && !s.marked(other));

    s.look(1.0, 0.0);
    s.start("it", Some(other));
    assert!(s.marked(other), "with nothing ahead it keeps the target");
}

#[test]
fn a_wall_blocks_the_trace() {
    let (mut s, foe) = Scene::facing(&traced("reach_m: 20.0"));
    assert_eq!(s.found("it").target, Some(foe));

    s.wall(
        wp(0.0, 1.0, -5.0),
        Vec3::new(1.0, 1.0, 0.5),
        CollisionLayer::DEFAULT,
    );
    let miss = s.found("it");
    assert_eq!(miss.target, None);
    let (at, normal) = miss.point.unwrap();
    assert!(at.relative_to(wp(0.0, 1.6, -4.5)).length() < 0.01, "{at:?}");
    assert!((normal - Vec3::Z).length() < 1e-3, "{normal:?}");
}

#[test]
fn a_layer_left_out_is_looked_through() {
    let without = LayerMask::ALL.without(GLASS).0;
    let through = format!("TraceTarget(reach_m: 20.0, layers: ({without}))");
    let mut s = Scene::new(&[("through", &through), ("all", "TraceTarget(reach_m: 20.0)")]);
    let foe = s.pawn(0.0, -10.0);
    s.wall(wp(0.0, 1.0, -5.0), Vec3::new(1.0, 1.0, 0.5), GLASS);
    assert_eq!(s.found("through").target, Some(foe));
    assert_eq!(s.found("all").target, None);
}

/// The pawn's near side is 9.7 m from the eye.
#[test]
fn the_reach_is_from_the_eye() {
    let mut s = Scene::new(&[
        ("near", "TraceTarget(reach_m: 9.6)"),
        ("far", "TraceTarget(reach_m: 9.8)"),
    ]);
    let foe = s.pawn(0.0, -10.0);
    assert_eq!(s.found("far").target, Some(foe));
    let near = s.found("near");
    assert_eq!((near.target, near.point), (None, None));
}

#[test]
fn a_ball_finds_a_near_miss_and_never_spoils_a_hit() {
    let abilities = [
        ("line", "TraceTarget(reach_m: 20.0)"),
        ("ball", "TraceTarget(reach_m: 20.0, radius_m: 0.3)"),
    ];
    // Its side is 0.2 m off the line.
    let mut s = Scene::new(&abilities);
    let foe = s.pawn(0.5, -10.0);
    assert_eq!(s.found("line").target, None);
    assert_eq!(s.found("ball").target, Some(foe));

    // The line passes the pillar at 0.1 m, which a ball does not.
    let mut s = Scene::new(&abilities);
    let foe = s.pawn(0.0, -10.0);
    let pillar = Vec3::new(0.1, 2.0, 0.1);
    s.wall(wp(0.2, 1.0, -3.0), pillar, CollisionLayer::DEFAULT);
    assert_eq!(s.found("ball").target, Some(foe));

    // With no target for either, the point is the line's: here it meets nothing.
    let mut s = Scene::new(&abilities);
    s.wall(wp(0.2, 1.0, -3.0), pillar, CollisionLayer::DEFAULT);
    let miss = s.found("ball");
    assert_eq!((miss.target, miss.point), (None, None));
}

#[test]
fn a_hit_zone_is_its_owner() {
    let (mut s, foe) = Scene::facing("TraceTarget(reach_m: 20.0)");
    // The head, half a metre before the body.
    let head = s.wall(
        wp(0.0, 1.6, -9.0),
        Vec3::new(0.2, 0.2, 0.2),
        CollisionLayer::DEFAULT,
    );
    assert_eq!(s.found("it").target, None, "a box as yet");
    let zone = HitZoneCollider {
        owner: foe,
        zone: HitZone::Head,
    };
    s.w.insert(head, zone).unwrap();
    assert_eq!(s.found("it").target, Some(foe));
}

#[test]
fn the_owner_and_its_mount_are_passed() {
    let (mut s, foe) = Scene::facing("TraceTarget(reach_m: 20.0)");
    euc_animation::AnimationPlugin::default().install(&mut s.w);
    let half = Vec3::new(1.0, 1.0, 1.0);
    let mount = s.wall(wp(0.0, 1.0, -2.0), half, CollisionLayer::DEFAULT);
    let passenger = s.pawn(0.0, -4.0);
    let zone = HitZoneCollider {
        owner: passenger,
        zone: HitZone::Head,
    };
    let half = Vec3::new(0.2, 0.2, 0.2);
    let head = s.wall(wp(0.0, 1.6, -4.0), half, CollisionLayer::DEFAULT);
    s.w.insert(head, zone).unwrap();
    assert_eq!(s.found("it").target, None, "a mount it does not sit on");

    // The seats are where the two stand.
    let seat = |z| {
        MountSeat::on_entity(Transform {
            translation: Vec3::new(0.0, -1.0, z),
            ..Transform::IDENTITY
        })
    };
    let seats = vec![seat(2.0), seat(-2.0)];
    let mountable = Mountable::new(seats, vec![Vec3::new(3.0, 0.0, 0.0)]);
    s.w.insert(mount, mountable).unwrap();
    let sit = |s: &mut Scene, who, seat| {
        let walks = CharacterMovement::new(&MovementParams::default(), 0.0);
        s.w.insert(who, walks).unwrap();
        let sat = start_mount_on(&mut s.w, who, mount, seat);
        assert_eq!(sat, Ok(RidePhase::Seated));
        s.tick();
        s.found("it").target
    };
    let me = s.me;
    assert_eq!(sit(&mut s, me, 0), Some(passenger), "not aboard yet");
    assert_eq!(sit(&mut s, passenger, 1), Some(foe));
}

#[test]
fn a_crouched_owner_traces_from_the_lower_eye() {
    let (mut s, foe) = Scene::facing("TraceTarget(reach_m: 20.0)");
    s.wall(
        wp(0.0, 0.6, -3.0),
        Vec3::new(1.0, 0.6, 0.2),
        CollisionLayer::DEFAULT,
    );
    assert_eq!(s.found("it").target, Some(foe));
    let crouched = CharacterMovement {
        crouched: true,
        ..CharacterMovement::new(&MovementParams::default(), 0.0)
    };
    s.w.insert(s.me, crouched).unwrap();
    assert_eq!(s.found("it").target, None);
}

/// The default rig aims from 0.55 m to the right of the eye.
#[test]
fn an_aim_rig_traces_what_the_reticle_covers() {
    let (mut s, ahead) = Scene::facing("TraceTarget(reach_m: 20.0)");
    let beside = s.pawn(0.7, -10.0);
    assert_eq!(s.found("it").target, Some(ahead));
    s.w.insert(s.me, AimRig::default()).unwrap();
    let found = s.found("it");
    assert_eq!(found.target, Some(beside));
    let eye = eye_of(&s.w, s.me).unwrap();
    let aim = solve_aim(&s.w, s.me, look_dir(0.0, 0.0), eye).unwrap();
    let off = found.point.unwrap().0.relative_to(aim.target).length();
    assert!(off < 1e-3, "{off} m from the reticle's point");
}

#[test]
fn the_aim_line_uses_the_layers_of_the_trace() {
    let without = LayerMask::ALL.without(GLASS).0;
    let through = format!("TraceTarget(reach_m: 20.0, layers: ({without}))");
    let mut s = Scene::new(&[("through", &through), ("all", "TraceTarget(reach_m: 20.0)")]);
    let foe = s.pawn(0.7, -10.0);
    s.w.insert(s.me, AimRig::default()).unwrap();
    s.wall(wp(0.55, 1.6, -2.0), Vec3::new(0.2, 0.2, 0.05), GLASS);
    assert_eq!(s.found("through").target, Some(foe));
    assert_eq!(s.found("all").target, None);
}

#[test]
fn the_filter_reads_tags_by_hierarchy() {
    let mut s = Scene::new(&[
        (
            "team",
            r#"TraceTarget(reach_m: 20.0, required_tags: ["Team"])"#,
        ),
        (
            "friend",
            r#"TraceTarget(reach_m: 20.0, required_tags: ["Team.Friend"])"#,
        ),
        (
            "well",
            r#"TraceTarget(reach_m: 20.0, blocked_by_tags: ["State"])"#,
        ),
    ]);
    let foe = s.pawn(0.0, -10.0);
    assert_eq!(s.found("team").target, None);
    assert_eq!(s.found("well").target, Some(foe));
    s.tag(foe, "Team.Foe");
    assert_eq!(s.found("team").target, Some(foe), "a child for its parent");
    assert_eq!(s.found("friend").target, None);
    s.tag(foe, "State.Dead");
    assert_eq!(s.found("well").target, None);
}

#[test]
fn a_refused_pawn_blocks_the_one_behind() {
    let friend = r#"TraceTarget(reach_m: 20.0, required_tags: ["Team.Friend"])"#;
    let (mut s, behind) = Scene::facing(friend);
    s.tag(behind, "Team.Friend");
    assert_eq!(s.found("it").target, Some(behind));
    s.pawn(0.0, -5.0);
    let miss = s.found("it");
    assert_eq!(miss.target, None);
    assert!(miss.point.is_some(), "where the one before it stands");
}

#[test]
fn each_miss_does_what_the_data_says() {
    use AbilityEndReason::{Completed, Interrupted};
    // Whether the first target and the owner are marked, and how the ability ends: `None` still
    // runs.
    let cases = [
        ("End", (false, false), Some(Completed)),
        ("Keep", (true, false), None),
        ("Clear", (false, false), Some(Interrupted)),
        ("Owner", (false, true), None),
    ];
    for (on_miss, marks, end) in cases {
        let rest = format!("reach_m: 20.0, on_miss: {on_miss}");
        let mut s = Scene::new(&[("it", &format!("{}, WaitSecs(secs: 1.0)", traced(&rest)))]);
        let first = s.pawn(8.0, 3.0);
        s.start("it", Some(first));
        assert_eq!((s.marked(first), s.marked(s.me)), marks, "{on_miss}");
        assert_eq!(s.active().len(), usize::from(end.is_none()), "{on_miss}");
        assert_eq!(s.ended(), Vec::from_iter(end), "{on_miss}");
        assert_eq!(s.has(s.me, "mana"), 45.0, "{on_miss}: the cost stays paid");
    }
    // `End` is the default.
    let mut s = Scene::new(&[("it", &traced("reach_m: 20.0"))]);
    s.start("it", None);
    assert_eq!(s.ended(), [Completed]);
}

#[test]
fn without_physics_or_a_look_it_misses() {
    let tasks = traced("reach_m: 20.0, on_miss: Owner");
    let mut s = Scene::build(&[("it", &tasks)], false);
    s.start("it", None);
    assert!(s.marked(s.me), "no physics");

    let (mut s, _) = Scene::facing(&tasks);
    s.w.remove::<PawnInput>(s.me).unwrap();
    s.start("it", None);
    assert!(s.marked(s.me), "no look");

    let (mut s, _) = Scene::facing(&tasks);
    s.w.remove::<WorldTransform>(s.me).unwrap();
    s.start("it", None);
    assert!(s.marked(s.me), "no place");
}

#[test]
fn the_logic_sees_the_new_target_and_the_point() {
    let (mut s, foe) = Scene::facing("TraceTarget(reach_m: 20.0, on_miss: Clear)");
    let other = s.pawn(8.0, 3.0);
    s.wall(
        wp(0.0, 1.0, 5.0),
        Vec3::new(1.0, 1.0, 0.5),
        CollisionLayer::DEFAULT,
    );
    s.start("it", Some(other));
    s.look(std::f32::consts::PI, 0.0);
    s.start("it", Some(other));
    let told = s.told.lock().unwrap().clone();
    let [(on_hit, hit), (on_miss, miss)] = told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((on_hit, hit.target), (Some(foe), Some(foe)));
    let at = hit.point.unwrap().0.relative_to(wp(0.0, 1.6, -9.7));
    assert!(at.length() < 0.01, "{at:?}");
    assert_eq!((on_miss, miss.target), (None, None));
    let at = miss.point.unwrap().0.relative_to(wp(0.0, 1.6, 4.5));
    assert!(at.length() < 0.01, "{at:?}");
}

/// On a miss it looks ahead, and starts the ability again.
struct Again;

impl AbilityLogic for Again {
    fn on_task_event(&self, ctx: &mut AbilityCtx, event: AbilityTaskEvent) {
        if let AbilityTaskEvent::Traced(TargetTrace { target: None, .. }) = event {
            let look = PawnInput(MoveIntent::idle_at(0.0));
            ctx.world.insert(ctx.owner, look).unwrap();
            ctx.cancel();
            ctx.activate(ctx.owner, ctx.ability, None);
        }
    }
}

/// Without a wait before the trace, the new one has the tick and the slot of the old, so its key.
#[test]
fn logic_that_restarts_its_ability_on_a_miss_keeps_the_new_one() {
    for wait in ["", "WaitSecs(secs: 0.05), "] {
        let tasks = format!("{wait}TraceTarget(reach_m: 20.0), WaitSecs(secs: 1.0)");
        let (mut s, foe) = Scene::facing(&tasks);
        let library = s.w.resource::<AbilityLibrary>().unwrap().clone();
        let logic = s.w.resource_mut::<AbilityLogicRegistry>().unwrap();
        logic.register(&library, "it", Again).unwrap();
        s.look(1.0, 0.0);
        s.start("it", None);
        let mut ends = Vec::new();
        for _ in 0..10 {
            ends.extend(s.ended());
        }
        assert_eq!(ends, [AbilityEndReason::Cancelled], "{tasks}");
        let [now] = s.active()[..] else {
            panic!("{tasks}: {:?}", s.active());
        };
        assert_eq!(now.target, Some(foe), "{tasks}");
    }
}

#[test]
fn a_trace_after_a_wait_uses_the_look_of_that_tick() {
    let tasks = format!("WaitSecs(secs: 0.05), {}", traced("reach_m: 20.0"));
    let (mut s, ahead) = Scene::facing(&tasks);
    let behind = s.pawn(0.0, 10.0);
    s.start("it", None);
    s.tick();
    s.look(std::f32::consts::PI, 0.0);
    for _ in 0..4 {
        s.tick();
    }
    assert!(s.marked(behind) && !s.marked(ahead));
}

#[test]
fn a_preview_changes_nothing_and_agrees() {
    let mut s = Scene::new(&[
        ("it", "TraceTarget(reach_m: 20.0, radius_m: 0.2)"),
        ("none", "WaitSecs(secs: 1.0)"),
    ]);
    let foe = s.pawn(0.0, -10.0);
    s.tick();
    let it = s.id("it");
    for (yaw, target) in [(0.0, Some(foe)), (1.0, None)] {
        s.look(yaw, 0.0);
        let state = |s: &Scene| {
            let of = |e| {
                (
                    s.w.get::<AttributeSet>(e).cloned(),
                    s.w.get::<TagSet>(e).cloned(),
                    s.w.get::<AbilitySystem>(e).cloned(),
                    s.w.get::<ActiveEffects>(e).cloned(),
                )
            };
            let events = s.w.read_events::<AbilityActivated>().len();
            format!("{:?} {:?} {events}", of(s.me), of(foe))
        };
        let before = state(&s);
        let seen = preview_target(&s.w, s.me, it).unwrap();
        assert_eq!(state(&s), before);
        assert_eq!(seen.target, target);
        assert_eq!(s.found("it"), seen);
    }
    assert_eq!(preview_target(&s.w, s.me, s.id("none")), None);
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + rng.f32() * (high - low)
}

/// Pawns and walls that move about while the owner looks round.
fn moving(seed: u64) -> (Vec<String>, [usize; 2]) {
    let mut rng = Rng::stream(seed, StreamId::from_name("game66.moving"));
    let mut s = Scene::new(&[(
        "it",
        "WaitSecs(secs: 0.03), TraceTarget(reach_m: 15.0, radius_m: 0.3), WaitSecs(secs: 0.03)",
    )]);
    let mut things: Vec<Entity> = (0..12).map(|_| s.pawn(0.0, -10.0)).collect();
    let half = Vec3::new(0.5, 1.0, 0.5);
    things.extend((0..6).map(|_| s.wall(WorldPos::ORIGIN, half, CollisionLayer::DEFAULT)));
    let mut log = Vec::new();
    for _ in 0..40 {
        for &e in &things {
            let (x, z) = (between(&mut rng, -12.0, 12.0), between(&mut rng, 1.5, 12.0));
            let at = WorldTransform::at(wp(f64::from(x), 0.0, f64::from(-z)));
            s.w.insert(e, at).unwrap();
        }
        s.look(between(&mut rng, -1.2, 1.2), between(&mut rng, -0.1, 0.1));
        if s.active().is_empty() {
            let set = AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap());
            s.w.insert(s.me, set).unwrap();
            s.start("it", None);
        }
        for end in s.ended() {
            log.push(format!("{end:?}"));
        }
    }
    let told = s.told.lock().unwrap();
    let hits = told.iter().filter(|(target, _)| target.is_some()).count();
    log.extend(told.iter().map(|t| format!("{t:?}")));
    (log, [hits, told.len() - hits])
}

#[test]
fn seeded_runs_are_the_same_twice() {
    let mut all = [0, 0];
    for seed in 0..200 {
        let (log, counts) = moving(seed);
        assert_eq!(moving(seed).0, log, "seed {seed}");
        all = [all[0] + counts[0], all[1] + counts[1]];
    }
    assert!(all.iter().all(|n| *n > 400), "hits and misses: {all:?}");
}

#[test]
fn restoring_the_components_before_the_trace_finds_the_same_target() {
    let tasks = format!("WaitSecs(secs: 0.05), {}", traced("reach_m: 20.0"));
    let (mut s, foe) = Scene::facing(&format!("{tasks}, WaitSecs(secs: 0.05)"));
    s.start("it", None);
    s.tick();
    let system = s.w.get::<AbilitySystem>(s.me).unwrap().clone();
    let clock = *s.w.resource::<GameplayClock>().unwrap();
    let health = s.w.get::<AttributeSet>(foe).unwrap().clone();
    assert_eq!(s.active()[0].target, None);
    let run = |s: &mut Scene| {
        let mut out = Vec::new();
        for _ in 0..8 {
            s.tick();
            out.push((s.active(), s.has(foe, "health")));
        }
        out
    };
    let first = run(&mut s);
    assert!(first
        .iter()
        .any(|(a, _)| a.iter().any(|a| a.target == Some(foe))));
    s.w.insert(s.me, system).unwrap();
    s.w.insert(foe, health).unwrap();
    s.w.insert_resource(clock);
    assert_eq!(run(&mut s), first);
}

/// The task reads physics and transforms, so the abilities are ordered against all that writes
/// them, also in a world without the gameplay plugin.
#[test]
fn the_abilities_are_ordered_without_the_gameplay_plugin() {
    for combat_first in [false, true] {
        let mut w = World::new(WorldDesc::default());
        PhysicsPlugin::new(PhysicsWorldDesc::default())
            .install(&mut w)
            .unwrap();
        if combat_first {
            CombatPlugin.install(&mut w);
        }
        euc_animation::AnimationPlugin::default().install(&mut w);
        #[cfg(feature = "vehicles")]
        euc_vehicles::VehiclesPlugin.install(&mut w).unwrap();
        if !combat_first {
            CombatPlugin.install(&mut w);
        }
        let report = w.schedule_report(euc_ecs::ScheduleLabel::Tick);
        assert!(report.ambiguities.is_empty(), "{:?}", report.ambiguities);
        assert!(report.cycles.is_empty(), "{:?}", report.cycles);
    }
}
