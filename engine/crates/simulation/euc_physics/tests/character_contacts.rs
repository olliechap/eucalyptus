//! PHYS-37: how characters meet each other, chosen per pair: solid, soft or not at all.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::CharacterContact::{PassThrough, Soft, Solid};
use euc_physics::*;

const TICK: f32 = 1.0 / 60.0;
/// The soft push allowed here, m a tick: 1.5 m/s.
const PUSH: f32 = 1.5 * TICK;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Pawns on a floor at y = 0, moved in handle order each tick from one view of the world.
struct Pawns {
    world: PhysicsWorld,
    bodies: Vec<BodyHandle>,
    contacts: Vec<CharacterContacts>,
    feet: Vec<WorldPos>,
}

impl Pawns {
    fn new(pawns: &[(WorldPos, CharacterContacts)]) -> Self {
        let desc = PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        };
        let mut this = Self {
            world: PhysicsWorld::new(desc).unwrap(),
            bodies: Vec::new(),
            contacts: Vec::new(),
            feet: Vec::new(),
        };
        this.solid(wp(0.0, -0.5, 0.0), Vec3::new(50.0, 0.5, 50.0));
        let shape = CharacterShape::default();
        for &(feet, contacts) in pawns {
            let up = Vec3::UP * shape.center_height();
            let body = this
                .world
                .create_body(&BodyDesc::kinematic(feet.offset(up)))
                .unwrap();
            let collider = ColliderDesc {
                character: true,
                contacts,
                ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
            };
            this.world.attach_collider(body, &collider).unwrap();
            this.bodies.push(body);
            this.contacts.push(contacts);
            this.feet.push(feet);
        }
        this
    }

    fn solid(&mut self, at: WorldPos, half: Vec3) {
        let body = self.world.create_body(&BodyDesc::fixed(at)).unwrap();
        let collider = ColliderDesc::new(ShapeRef::cuboid(half));
        self.world.attach_collider(body, &collider).unwrap();
    }

    /// One tick of every pawn by its `wish`, all from the same view.
    fn step(&mut self, wish: impl Fn(usize) -> Vec3) -> Vec<MoveResult> {
        let query = self.world.query();
        let shape = CharacterShape::default();
        let moves: Vec<MoveResult> = (0..self.feet.len())
            .map(|i| {
                let filter = QueryFilter::default()
                    .exclude_body(self.bodies[i])
                    .as_character(self.contacts[i], PUSH);
                let settings = MoveSettings::default();
                move_and_slide(&query, &shape, self.feet[i], wish(i), &settings, &filter)
            })
            .collect();
        for (i, r) in moves.iter().enumerate() {
            self.feet[i] = r.position;
            let at = r.position.offset(Vec3::UP * shape.center_height());
            self.world
                .teleport_body(self.bodies[i], at, Quat::IDENTITY)
                .unwrap();
        }
        moves
    }

    /// How far apart the axes of pawns `a` and `b` are, across.
    fn apart(&self, a: usize, b: usize) -> f64 {
        let (a, b) = (self.feet[a].0, self.feet[b].0);
        ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
    }
}

fn all(contact: CharacterContact) -> CharacterContacts {
    CharacterContacts::all(contact)
}

#[test]
fn a_pair_takes_the_softer_choice_from_either_side() {
    let choices = [Solid, Soft, PassThrough];
    let mut every = Vec::new();
    for group in [0, 7] {
        for same in choices {
            for other in choices {
                every.push(CharacterContacts { group, same, other });
            }
        }
    }
    for a in &every {
        for b in &every {
            assert_eq!(a.with(*b), b.with(*a));
            let (mine, theirs) = if a.group == b.group {
                (a.same, b.same)
            } else {
                (a.other, b.other)
            };
            assert_eq!(a.with(*b), mine.max(theirs));
        }
    }
    assert_eq!(CharacterContacts::default(), all(Solid));
}

/// Two pawns walking at each other head-on at 4 m/s for a second.
#[test]
fn head_on_solid_pawns_stop_and_the_others_get_past() {
    let teams = |same, other, group| CharacterContacts { group, same, other };
    for (a, b, pair) in [
        (all(Solid), all(Solid), Solid),
        (all(Soft), all(Soft), Soft),
        (all(Solid), all(Soft), Soft),
        (all(Soft), all(PassThrough), PassThrough),
        (
            teams(PassThrough, Solid, 1),
            teams(PassThrough, Solid, 1),
            PassThrough,
        ),
        (
            teams(PassThrough, Solid, 1),
            teams(PassThrough, Solid, 2),
            Solid,
        ),
    ] {
        let mut pawns = Pawns::new(&[(wp(-1.0, 0.02, 0.0), a), (wp(1.0, 0.02, 0.0), b)]);
        for _ in 0..60 {
            let x = 4.0 * TICK;
            for r in pawns.step(|i| Vec3::new(if i == 0 { x } else { -x }, 0.0, 0.0)) {
                assert!(r.grounded.is_some());
                assert!(r.position.0.y.abs() < 0.03, "nobody climbs anybody: {r:?}");
                match pair {
                    // They moved from the same view, so they can meet a little inside each other.
                    Solid => {}
                    Soft => assert!(r.character_push.length() <= PUSH + 1e-6, "{r:?}"),
                    PassThrough => assert_eq!(r.character_push, Vec3::ZERO),
                }
            }
        }
        let (a, b) = (pawns.feet[0].0, pawns.feet[1].0);
        match pair {
            Solid => assert!(pawns.apart(0, 1) > 0.6 && a.x < b.x, "{a:?} {b:?}"),
            // Slowed by the push while they part, never held.
            Soft => assert!(a.x > 1.0 && b.x < -1.0, "{a:?} {b:?}"),
            PassThrough => assert!((a.x - 3.0).abs() < 1e-3 && a.z == 0.0, "{a:?} {b:?}"),
        }
    }
}

#[test]
fn soft_pawns_inside_each_other_part_gently_and_the_same_way_from_both_sides() {
    // The last pair stands in the very same place: they part along X, the lower handle to +X.
    for (dx, dz) in [(0.3, 0.1), (0.02, -0.4), (0.0, 0.0)] {
        let at = (wp(dx, 0.02, dz), all(Soft));
        let mut pawns = Pawns::new(&[(wp(0.0, 0.02, 0.0), all(Soft)), at]);
        for _ in 0..60 {
            let moves = pawns.step(|_| Vec3::ZERO);
            let (a, b) = (moves[0].displacement, moves[1].displacement);
            assert!(
                (a + b).length() < 1e-5,
                "one moves as far as the other: {a:?} {b:?}"
            );
            assert!(a.length() <= PUSH + 1e-6 && a.y.abs() < 1e-6, "{a:?}");
            assert_eq!(moves[0].character_push, moves[0].raw_character_push);
        }
        let apart = pawns.apart(0, 1);
        assert!((0.698..0.702).contains(&apart), "{dx} {dz}: {apart}");
        if dx == 0.0 && dz == 0.0 {
            assert!(pawns.feet[0].0.x > pawns.feet[1].0.x);
        }
    }
}

#[test]
fn a_wall_holds_against_soft_pawns_and_takes_the_push_back() {
    // A wall's face at x = 0.37, a skin from pawn 0; pawn 1 walks into it from the open side.
    let mut pawns = Pawns::new(&[
        (wp(0.0, 0.02, 0.0), all(Soft)),
        (wp(-0.3, 0.02, 0.1), all(Soft)),
    ]);
    pawns.solid(wp(0.87, 2.0, 0.0), Vec3::new(0.5, 2.0, 10.0));
    for _ in 0..120 {
        let moves = pawns.step(|i| Vec3::new(if i == 1 { 4.0 * TICK } else { 0.0 }, 0.0, 0.0));
        for r in &moves {
            assert!(r.position.0.x < 1e-3, "in the wall: {r:?}");
            assert!(r.character_push.length() <= r.raw_character_push.length() + 1e-6);
        }
        // What the wall took back is not the other pawn's doing.
        assert!(moves[0].character_push.x < 1e-3, "{:?}", moves[0]);
    }
    assert!(pawns.apart(0, 1) > 0.6, "they slid apart along the wall");
}

#[test]
fn nobody_stands_on_a_pawn_that_is_not_solid_to_them() {
    for contact in [Solid, Soft, PassThrough] {
        let over = (wp(0.05, 2.5, 0.0), all(contact));
        let mut pawns = Pawns::new(&[(wp(0.0, 0.02, 0.0), all(contact)), over]);
        for _ in 0..60 {
            pawns.step(|i| Vec3::UP * if i == 1 { -0.05 } else { 0.0 });
        }
        let y = pawns.feet[1].0.y;
        if contact == Solid {
            assert!(y > 1.0, "{y}");
        } else {
            assert!(y < 0.03, "{contact:?}: {y}");
        }
    }
}

#[test]
fn a_soft_pawn_right_over_another_comes_down_beside_it() {
    let over = (wp(0.0, 2.5, 0.0), all(Soft));
    let mut pawns = Pawns::new(&[(wp(0.0, 0.02, 0.0), all(Soft)), over]);
    let mut pushed = [Vec3::ZERO; 2];
    for _ in 0..120 {
        let moves = pawns.step(|i| Vec3::UP * if i == 1 { -0.05 } else { 0.0 });
        for (pushed, r) in pushed.iter_mut().zip(&moves) {
            assert_eq!(r.character_push.y, 0.0, "never up or down: {r:?}");
            *pushed += r.character_push;
        }
    }
    // Along X, the lower handle to +X.
    assert!(pushed[0].x > 0.3 && pushed[1].x < -0.3, "{pushed:?}");
    let apart = pawns.apart(0, 1);
    assert!((0.698..0.702).contains(&apart), "{apart}");
    assert!(pawns.feet[1].0.y < 0.03);
}

#[test]
fn a_crowd_pushes_no_harder_than_one() {
    let mut all_of_them = vec![(wp(0.0, 0.02, 0.0), all(Soft))];
    for i in 0..30 {
        all_of_them.push((wp(-0.2 - 0.005 * f64::from(i), 0.02, 0.0), all(Soft)));
    }
    let mut pawns = Pawns::new(&all_of_them);
    let pushed = pawns.step(|_| Vec3::ZERO)[0].displacement;
    assert!((pushed.x - PUSH).abs() < 1e-5, "{pushed:?}");
    // A move that may not be pushed is not.
    let filter = QueryFilter::default()
        .exclude_body(pawns.bodies[0])
        .as_character(all(Soft), 0.0);
    let (query, shape) = (pawns.world.query(), CharacterShape::default());
    let at = pawns.feet[0];
    let settings = MoveSettings::default();
    let r = move_and_slide(&query, &shape, at, Vec3::ZERO, &settings, &filter);
    assert_eq!(r.displacement.x, 0.0);
}

#[test]
fn a_shot_hits_a_pawn_that_others_walk_through() {
    let pawns = Pawns::new(&[(wp(0.0, 0.02, 0.0), all(PassThrough))]);
    let ray = Ray::new(wp(-3.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 10.0);
    let query = pawns.world.query();
    let shot = query.raycast(&ray, &QueryFilter::default()).unwrap();
    assert_eq!(shot.body, pawns.bodies[0]);
    let own = QueryFilter::default().as_character(all(Solid), 0.0);
    assert!(query.raycast(&ray, &own).is_none());
}
