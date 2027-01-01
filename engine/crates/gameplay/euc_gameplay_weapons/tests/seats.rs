//! Shooting from a seat (GAME-78): which seats may, how far round, and what a shot goes through.

use std::f32::consts::{FRAC_PI_2, PI};

use euc_animation::AnimationPlugin;
use euc_ecs::Entity;
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::{Quat, Transform, Vec3};
use euc_physics::{Collider, PhysicsWorld, RigidBody, ShapeRef, WorldTransform};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");
const AHEAD: f32 = 0.0;
const RIGHT: f32 = -FRAC_PI_2;

struct Scene {
    h: TraversalHarness,
    car: Entity,
    weapon: Entity,
}

fn spawn(h: &mut TraversalHarness, at: WorldTransform, half: Vec3) -> Entity {
    let e = h.world.spawn();
    h.world.insert(e, at).unwrap();
    h.world.insert(e, RigidBody::fixed()).unwrap();
    let solid = Collider::new(ShapeRef::cuboid(half));
    h.world.insert(e, solid).unwrap();
    e
}

fn zone(h: &mut TraversalHarness, owner: Entity, x: f64, half: Vec3) {
    let e = spawn(h, WorldTransform::at(wp(x, 1.6, 0.0)), half);
    let zone = HitZone::Torso;
    h.world.insert(e, HitZoneCollider { owner, zone }).unwrap();
}

/// A seat 1.1 m below the middle of a hull 2.4 m high, so that whoever stands there has their eyes
/// inside.
fn seat(x: f32, shoot: SeatShot) -> MountSeat {
    let offset = Transform {
        translation: Vec3::new(x, -1.1, 0.0),
        ..Transform::IDENTITY
    };
    MountSeat {
        shoot,
        ..MountSeat::on_entity(offset)
    }
}

fn arc(yaw_deg: (f32, f32), pitch_deg: (f32, f32)) -> SeatShot {
    SeatShot::Arc(ShootArc { yaw_deg, pitch_deg })
}

fn rifle(_: &mut WeaponDef) {}

fn rocket(speed_mps: f32) -> impl Fn(&mut WeaponDef) {
    move |def| {
        def.fire_mode = FireMode::Single;
        def.delivery = Delivery::Projectile {
            speed_mps,
            gravity_scale: 0.0,
            drag: 0.0,
            radius_m: 0.05,
            lifetime_s: 3.0,
            inherits: 0.0,
        };
    }
}

/// `speed_mps` on top of `inherits` of the vehicle's.
fn thrown(speed: f32, share: f32) -> impl Fn(&mut WeaponDef) {
    move |def| {
        rocket(speed)(def);
        if let Delivery::Projectile { inherits, .. } = &mut def.delivery {
            *inherits = share;
        }
    }
}

fn blade(def: &mut WeaponDef) {
    def.fire_mode = FireMode::Single;
    def.delivery = Delivery::Melee {
        reach_m: 3.0,
        radius_m: 0.2,
        swing_secs: 0.2,
        window_s: (0.0, 0.2),
        max_targets: 4,
    };
}

/// The pawn sits in a car at the origin that is turned by `turned`, on a seat that shoots as
/// `shoot` says.
fn aboard(shoot: SeatShot, turned: f32, edit: impl Fn(&mut WeaponDef)) -> Scene {
    let floor = GreyboxBuilder::new().block(wp(-50.0, -1.0, -50.0), wp(50.0, 0.0, 50.0), 0);
    let rules = RespawnRules { kill_height: -50.0 };
    let start = wp(0.0, 0.0, 4.0);
    let params = MovementParams::default();
    let mut h = TraversalHarness::new(0, params, &floor, rules, start, FACE_PLUS_X).unwrap();
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    let tags = TagRegistry::from_table(&table).unwrap();
    h.world.insert_resource(tags.clone());
    AnimationPlugin::default().install(&mut h.world);
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    def.recoil = RecoilPattern::default();
    def.spread = SpreadModel::default();
    def.ammo_item = None;
    edit(&mut def);
    let library = h.world.resource_mut::<WeaponLibrary>().unwrap();
    let id = library.add(def, &tags).unwrap();
    let library = library.clone();
    let weapon = h.world.spawn();
    let held = Weapon::new(id, h.pawn, &library);
    h.world.insert(weapon, held).unwrap();
    h.world.insert(h.pawn, ActiveWeapon(weapon)).unwrap();
    let at = WorldTransform {
        position: wp(0.0, 1.2, 0.0),
        rotation: Quat::from_axis_angle(Vec3::UP, turned),
    };
    let car = spawn(&mut h, at, Vec3::new(1.5, 1.2, 1.5));
    let seats = vec![seat(-1.0, shoot), seat(0.0, SeatShot::Never)];
    let exits = vec![Vec3::new(3.0, -1.2, 0.0)];
    h.world.insert(car, Mountable::new(seats, exits)).unwrap();
    h.step(MoveIntent::default());
    let pawn = h.pawn;
    start_mount(&mut h.world, pawn, car).unwrap();
    let mut scene = Scene { h, car, weapon };
    for _ in 0..30 {
        scene.look(FACE_PLUS_X, 0.0, false);
    }
    let riding = scene.h.world.get::<Riding>(pawn).unwrap();
    assert_eq!((riding.phase, riding.seat), (RidePhase::Seated, 0));
    scene
}

impl Scene {
    fn look(&mut self, yaw: f32, pitch: f32, fire: bool) {
        self.h.step(MoveIntent {
            look_yaw: yaw,
            look_pitch: pitch,
            actions: PawnActions {
                fire,
                ..PawnActions::default()
            },
            ..MoveIntent::default()
        });
    }

    /// Whether a pull of the trigger, let go first, fires.
    fn fires(&mut self, yaw: f32, pitch: f32) -> bool {
        for _ in 0..15 {
            self.look(yaw, pitch, false);
        }
        let had = self.weapon().shot_seq;
        self.look(yaw, pitch, true);
        self.weapon().shot_seq != had
    }

    fn weapon(&self) -> Weapon {
        *self.h.world.get::<Weapon>(self.weapon).unwrap()
    }

    /// Everything that the trigger, pulled once, hits within a second.
    fn hits(&mut self) -> Vec<Option<Entity>> {
        let mut hits = Vec::new();
        for tick in 0..60 {
            self.look(FACE_PLUS_X, 0.0, tick == 0);
            let world = &self.h.world;
            let hit = |h: ShotHit| h.entity.map(|e| hit_owner(world, e));
            hits.extend(world.events::<WeaponFired>().filter_map(|f| f.hit.map(hit)));
            hits.extend(world.events::<ShotImpact>().map(|i| hit(i.hit)));
        }
        hits
    }

    /// Somebody with more hit zones than a filter leaves out bodies, on their own seat or not on
    /// any.
    fn somebody(&mut self, x: f64, on: Option<(Entity, u8)>) -> Entity {
        let who = self.h.world.spawn();
        let at = WorldTransform::at(wp(x, 0.0, 0.0));
        self.h.world.insert(who, at).unwrap();
        for i in 0..7 {
            let half = Vec3::new(0.02, 0.4, 0.3);
            zone(&mut self.h, who, x + f64::from(i) * 0.05, half);
        }
        if let Some((mount, seat)) = on {
            assert!(follow_ride(&mut self.h.world, who, mount, seat));
        }
        who
    }
}

const ALL_ROUND: SeatShot = SeatShot::Arc(ShootArc::ALL_ROUND);

/// Out of one's own vehicle, past who sits there, and into who sits in another.
#[test]
fn a_shot_goes_through_ones_own_vehicle_and_whoever_sits_in_it() {
    type Edit<'a> = &'a dyn Fn(&mut WeaponDef);
    let edits: [(&str, Edit); 3] = [
        ("rifle", &rifle),
        ("rocket", &rocket(30.0)),
        ("point rocket", &|def| {
            rocket(30.0)(def);
            if let Delivery::Projectile { radius_m, .. } = &mut def.delivery {
                *radius_m = 0.0;
            }
        }),
    ];
    for (name, edit) in edits {
        for shoot in [SeatShot::Free, ALL_ROUND] {
            for third_person in [false, true] {
                let mut scene = aboard(shoot, 0.0, edit);
                if third_person {
                    let pawn = scene.h.pawn;
                    scene.h.world.insert(pawn, AimRig::default()).unwrap();
                }
                let car = scene.car;
                scene.somebody(0.0, Some((car, 1)));
                let at = WorldTransform::at(wp(12.0, 0.2, 0.0));
                let other = spawn(&mut scene.h, at, Vec3::new(1.0, 0.2, 1.0));
                let seats = vec![seat(0.0, SeatShot::Never)];
                let seats = Mountable::new(seats, Vec::new());
                scene.h.world.insert(other, seats).unwrap();
                let enemy = scene.somebody(12.0, Some((other, 0)));
                let hits = scene.hits();
                let what = format!("{name}, {shoot:?}, {third_person}");
                assert_eq!(hits, [Some(enemy)], "{what}");
            }
        }
    }
}

/// On foot it does not, whoever they are, and neither from a seat on a mount's skeleton.
#[test]
fn a_shot_does_not_go_through_other_vehicles_and_mounts() {
    let mut scene = aboard(ALL_ROUND, 0.0, rifle);
    let (car, pawn) = (scene.car, scene.h.pawn);
    let rider = scene.somebody(0.0, Some((car, 1)));
    let own = ShotPasses::of(&scene.h.world, pawn);
    assert_eq!(own.mount, Some(car));
    assert!(own.passes(&scene.h.world, Some(car)) && own.passes(&scene.h.world, Some(rider)));
    let on_foot = scene.somebody(5.0, None);
    let theirs = ShotPasses::of(&scene.h.world, on_foot);
    assert_eq!(theirs.mount, None);
    assert!(theirs.passes(&scene.h.world, Some(on_foot)));
    assert!(
        !theirs.passes(&scene.h.world, Some(car)) && !theirs.passes(&scene.h.world, Some(rider))
    );
    assert!(!own.passes(&scene.h.world, Some(on_foot)));

    let horse = scene.h.world.spawn();
    let seats = Mountable::new(vec![MountSeat::new("back"); 2], Vec::new());
    scene.h.world.insert(horse, seats).unwrap();
    let (first, second) = (
        scene.somebody(6.0, Some((horse, 0))),
        scene.somebody(7.0, Some((horse, 1))),
    );
    let ridden = ShotPasses::of(&scene.h.world, first);
    assert_eq!(ridden.mount, None);
    assert!(
        !ridden.passes(&scene.h.world, Some(horse)) && !ridden.passes(&scene.h.world, Some(second))
    );
    assert!(may_shoot(&scene.h.world, first, Vec3::X));
}

/// The arc turns with the vehicle, and may go over the back.
#[test]
fn a_seat_shoots_within_its_arc() {
    let side = arc((-120.0, -60.0), (-20.0, 30.0));
    for turned in [0.0, 0.7, PI, -2.5] {
        let mut scene = aboard(side, turned, rifle);
        let deg = f32::to_radians;
        for (yaw, pitch, fires) in [
            (-90.0, 0.0, true),
            (-61.0, 0.0, true),
            (-59.0, 0.0, false),
            (-119.0, 29.0, true),
            (-121.0, 0.0, false),
            (-90.0, 31.0, false),
            (-90.0, -21.0, false),
            (90.0, 0.0, false),
        ] {
            let got = scene.fires(turned + deg(yaw), deg(pitch));
            assert_eq!(got, fires, "{yaw}, {pitch}, turned {turned}");
        }
    }
    for back in [
        arc((150.0, -150.0), (-90.0, 90.0)),
        arc((150.0, 210.0), (-90.0, 90.0)),
    ] {
        for (yaw, holds) in [(151.0, true), (180.0, true), (-151.0, true), (149.0, false)] {
            let look = look_dir(f32::to_radians(yaw), 0.0);
            assert_eq!(back.allows(Quat::IDENTITY, look), holds, "{yaw}");
        }
    }
    assert!(!ALL_ROUND.allows(Quat::IDENTITY, Vec3::ZERO));
}

/// The trigger held across the edge fires while the look is within, and spends nothing without.
#[test]
fn a_held_trigger_stops_at_the_edge_of_the_arc() {
    let mut scene = aboard(arc((-120.0, -60.0), (-90.0, 90.0)), 0.0, rifle);
    let mut shot = |yaw: f32| {
        let had = scene.weapon();
        for _ in 0..60 {
            scene.look(yaw, 0.0, true);
        }
        let has = scene.weapon();
        let shots = has.shot_seq - had.shot_seq;
        assert_eq!(u32::from(had.ammo_in_mag - has.ammo_in_mag), shots);
        shots
    };
    let within = shot(RIGHT);
    assert!(within > 5, "{within}");
    assert_eq!(shot(AHEAD), 0);
    assert_eq!(shot(RIGHT), within);
}

#[test]
fn a_seat_that_does_not_shoot_fires_nothing_and_nobody_swings_in_a_vehicle() {
    let mut scene = aboard(SeatShot::Never, 0.0, rifle);
    assert!(!scene.fires(RIGHT, 0.0) && !scene.fires(AHEAD, 0.0));
    for shoot in [SeatShot::Free, ALL_ROUND] {
        assert!(!aboard(shoot, 0.0, blade).fires(RIGHT, 0.0));
    }
}

/// With its roof against a ceiling, the eyes of who sits there are above that.
#[test]
fn nobody_shoots_with_their_eyes_past_a_wall() {
    let mut scene = aboard(ALL_ROUND, 0.0, rifle);
    assert!(scene.fires(RIGHT, 0.0));
    let slab = WorldTransform::at(wp(-1.0, 1.0, 0.0));
    spawn(&mut scene.h, slab, Vec3::new(0.3, 0.1, 0.3));
    assert!(!scene.fires(RIGHT, 0.0));
}

/// What was fired from a vehicle goes through it also when whoever fired it has left.
#[test]
fn a_rocket_goes_through_the_vehicle_that_it_came_from() {
    let mut scene = aboard(ALL_ROUND, 0.0, rocket(6.0));
    let at = WorldTransform::at(wp(5.0, 1.5, 0.0));
    let wall = spawn(&mut scene.h, at, Vec3::new(0.2, 1.5, 3.0));
    scene.look(FACE_PLUS_X, 0.0, true);
    let pawn = scene.h.pawn;
    request_dismount(&mut scene.h.world, pawn, None).unwrap();
    let mut hits = Vec::new();
    for _ in 0..90 {
        scene.look(FACE_PLUS_X, 0.0, false);
        let events = scene.h.world.events::<ShotImpact>();
        hits.extend(events.map(|i| i.hit.entity));
    }
    assert!(scene.h.world.get::<Riding>(pawn).is_none());
    assert_eq!(hits, [Some(wall)]);
}

/// What is thrown from a seat leaves with the share of the vehicle's velocity that its weapon says,
/// where the seat is on a vehicle that turns too; on foot with nothing.
#[test]
fn a_grenade_leaves_with_the_vehicles_velocity() {
    let went = |share: f32, seated: bool| {
        let mut scene = aboard(ALL_ROUND, 0.0, thrown(20.0, share));
        let (car, pawn) = (scene.car, scene.h.pawn);
        if !seated {
            request_dismount(&mut scene.h.world, pawn, None).unwrap();
            for _ in 0..60 {
                scene.look(FACE_PLUS_X, 0.0, false);
            }
        }
        scene.h.world.insert(car, RigidBody::dynamic()).unwrap();
        scene.look(FACE_PLUS_X, 0.0, false);
        let physics = scene.h.world.resource_mut::<PhysicsWorld>().unwrap();
        let body = physics.body_of(car).unwrap();
        let (linear, angular) = (Vec3::new(0.0, 0.0, -10.0), Vec3::new(0.0, 2.0, 0.0));
        physics.set_velocity(body, linear, angular).unwrap();
        scene.look(FACE_PLUS_X, 0.0, true);
        let mut shots = scene.h.world.query::<&ProjectileShot>();
        let shots: Vec<Vec3> = shots.iter(&scene.h.world).map(|s| s.velocity).collect();
        assert_eq!(shots.len(), 1);
        shots[0]
    };
    let own = went(0.0, true);
    assert!((own.length() - 20.0).abs() < 1e-3, "{own:?}");
    // 1 m left of the middle, which a turn to the left takes back.
    let more = Vec3::new(0.0, 0.0, -10.0 + 2.0);
    for share in [1.0, 0.5] {
        let off = went(share, true) - own - more * share;
        assert!(off.length() < 0.5, "{share}: {off:?}");
    }
    let on_foot = went(1.0, false);
    assert!((on_foot.length() - 20.0).abs() < 1e-3, "{on_foot:?}");
}
