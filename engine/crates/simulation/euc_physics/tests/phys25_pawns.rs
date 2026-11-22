//! PHYS-25 PR B, R86 and R90 of `reviews/phys25-prb-measurement-plan-review.md`: pawns are solid
//! to each other at the skin, and a pawn that starts overlapping another never locks.
//!
//! The other pawn is a kinematic character collider; the moving pawn is `move_and_slide`'s
//! capsule. Both are upright default capsules at the same height, so the gap between them is
//! the horizontal distance between their axes less two radii.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const V: f32 = 4.0 / 60.0;

fn shape() -> CharacterShape {
    CharacterShape::default()
}

/// A floor, `walls` as (centre, half extents), and a standing pawn at each of `pawns` (feet).
fn world(walls: &[(WorldPos, Vec3)], pawns: &[(f64, f64)]) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let floor = w.create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0))).unwrap();
    w.attach_collider(
        floor,
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, 0.5, 50.0))),
    )
    .unwrap();
    for &(at, half) in walls {
        let b = w
            .create_body(&BodyDesc {
                rotation: Quat::IDENTITY,
                ..BodyDesc::fixed(at)
            })
            .unwrap();
        w.attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    }
    let s = shape();
    for &(x, z) in pawns {
        let b = w
            .create_body(&BodyDesc::kinematic(wp(
                x,
                f64::from(s.skin + s.center_height()),
                z,
            )))
            .unwrap();
        w.attach_collider(
            b,
            &ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(s.half_height, s.radius))
            },
        )
        .unwrap();
    }
    w
}

/// The gap between the moving pawn with feet at `p` and a pawn standing at `(x, z)`.
fn gap(p: WorldPos, (x, z): (f64, f64)) -> f64 {
    (p.0.x - x).hypot(p.0.z - z) - 2.0 * f64::from(shape().radius)
}

/// R90's bound on deepening: ρ at these coordinates (a few f32 ulps of a pose under 16 m) and
/// 1e-6.
const DEEPEN: f64 = 4.0 * 9.5e-7 + 1e-6;

/// Moves the pawn from `from` by `wish` (horizontal, per tick) for `ticks`, against the pawn
/// standing at `other`, and checks R90's bars on every tick: no move deepens the overlap by more
/// than [`DEEPEN`]; a wish with a non-deepening part moves the pawn by that part less 1e-4 m.
/// `free` says the statics leave the non-deepening part free (open ground). The end pose.
fn walk(
    w: &PhysicsWorld,
    from: WorldPos,
    wish: Vec3,
    other: (f64, f64),
    ticks: usize,
    free: bool,
) -> WorldPos {
    let q = w.query();
    let mut at = from;
    for i in 0..ticks {
        let g0 = gap(at, other);
        let r = move_and_slide(
            &q,
            &shape(),
            at,
            wish,
            &MoveSettings::default(),
            &QueryFilter::default(),
        );
        let g1 = gap(r.position, other);
        assert!(
            g1 >= g0.min(f64::from(shape().skin)) - DEEPEN,
            "tick {i}: wish {wish:?} from {at:?} deepened the overlap: {g0} → {g1}"
        );
        if free {
            // The non-deepening part of the wish: what is left after removing its part toward
            // the other pawn, along the line between the axes.
            let (nx, nz) = (at.0.x - other.0, at.0.z - other.1);
            let nl = nx.hypot(nz);
            let (nx, nz) = if nl > 0.0 {
                (nx / nl, nz / nl)
            } else {
                (1.0, 0.0)
            };
            let (wx, wz) = (f64::from(wish.x), f64::from(wish.z));
            let into = (wx * nx + wz * nz).min(0.0);
            let (px, pz) = (wx - nx * into, wz - nz * into);
            let pl = px.hypot(pz);
            if pl > 1e-3 {
                let moved = ((r.position.0.x - at.0.x) * px + (r.position.0.z - at.0.z) * pz) / pl;
                assert!(
                    moved >= pl - 1e-4,
                    "tick {i}: wish {wish:?} from {at:?} moved {moved} of {pl}"
                );
            }
        }
        at = r.position;
    }
    at
}

fn dirs() -> [Vec3; 8] {
    std::array::from_fn(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        Vec3::new(a.cos() * V, 0.0, a.sin() * V)
    })
}

/// Two pawns overlapped by 1, 5 and 20 cm, and coincident, in the open: from each start, each
/// of 8 wishes neither deepens the overlap nor stalls, and the pair separates.
#[test]
fn an_overlapped_start_never_locks_in_the_open() {
    let diam = 2.0 * f64::from(shape().radius);
    for depth in [0.01, 0.05, 0.20, diam] {
        let other = (diam - depth, 0.0);
        let w = world(&[], &[other]);
        let _ = take_mover_counters();
        for wish in dirs() {
            let end = walk(
                &w,
                wp(0.0, f64::from(shape().skin), 0.0),
                wish,
                other,
                30,
                true,
            );
            assert!(
                gap(end, other) >= -DEEPEN,
                "depth {depth}, wish {wish:?}: still overlapped at {end:?}"
            );
        }
        let c = take_mover_counters();
        println!(
            "overlap {depth} m: {} advances started overlapped, deepest {} µm",
            c.pawn_start_overlaps, c.pawn_overlap_max_um
        );
    }
}

/// The same pairs in a 1 m corridor between two walls along X, the second pawn beside the first
/// across the corridor: the statics win and the overlap cannot clear, but no wish deepens it and
/// walking along the corridor makes progress.
#[test]
fn an_overlapped_start_in_a_corridor_never_locks() {
    let r = f64::from(shape().radius);
    let half = 0.5;
    let walls = [
        (wp(0.0, 1.25, half + 0.5), Vec3::new(10.0, 1.25, 0.5)),
        (wp(0.0, 1.25, -half - 0.5), Vec3::new(10.0, 1.25, 0.5)),
    ];
    for depth in [0.01, 0.05, 0.20] {
        // Pawn 0 against the south wall, the other as far north as its own overlap puts it.
        let z0 = -half + r + f64::from(shape().skin);
        let other = (0.0, z0 + 2.0 * r - depth);
        let w = world(&walls, &[other]);
        for wish in dirs() {
            let end = walk(
                &w,
                wp(0.0, f64::from(shape().skin), z0),
                wish,
                other,
                20,
                false,
            );
            if wish.z.abs() < 1e-6 {
                assert!(
                    (end.0.x).abs() > 0.5,
                    "depth {depth}, wish {wish:?}: no progress along the corridor ({end:?})"
                );
            }
        }
    }
}

/// A pawn starting 1 cm inside another beside a wall walks out along the wall.
#[test]
fn a_pawn_overlapped_beside_a_wall_walks_along_it() {
    let r = f64::from(shape().radius);
    let skin = f64::from(shape().skin);
    let face = -(r + skin);
    let walls = [(wp(0.0, 1.25, face - 0.5), Vec3::new(10.0, 1.25, 0.5))];
    let other = (0.0, 2.0 * r - 0.01);
    let w = world(&walls, &[other]);
    for s in [1.0f32, -1.0] {
        let end = walk(
            &w,
            wp(0.0, f64::from(shape().skin), 0.0),
            Vec3::new(s * V, 0.0, 0.0),
            other,
            30,
            false,
        );
        assert!(
            f64::from(s) * end.0.x > 1.5,
            "walking {s} along the wall: {end:?}"
        );
    }
}

/// The squeeze `euc_gameplay_net`'s pinch test found (R86, R90's reproduction): a pawn walking
/// along a wall past a pawn standing 1 cm inside its line. The controller before PR B passed into
/// the overlap and squeezed by; the mover stops at the skin, and stays there.
#[test]
fn a_closed_pinch_stops_at_the_skin() {
    let face = -0.37;
    let walls = [(wp(-10.0, 1.25, face - 0.5), Vec3::new(6.0, 1.25, 0.5))];
    let other = (-11.5, 0.69);
    let w = world(&walls, &[other]);
    let q = w.query();
    let run = |mover_off: bool| {
        let was = faults::set_mover_off(mover_off);
        let mut at = wp(-14.0, f64::from(shape().skin), 0.0);
        let mut least = f64::INFINITY;
        for _ in 0..100 {
            at = move_and_slide(
                &q,
                &shape(),
                at,
                Vec3::new(V, -0.1, 0.0),
                &MoveSettings::default(),
                &QueryFilter::default(),
            )
            .position;
            least = least.min(gap(at, other));
        }
        faults::set_mover_off(was);
        (at, least)
    };
    let (end, least) = run(false);
    assert!(
        end.0.x < other.0,
        "the mover stops before the pawn: {end:?}"
    );
    assert!(
        least >= f64::from(shape().skin) - 1e-4 - 1e-6,
        "the mover's least gap {least}"
    );
    let (end, least) = run(true);
    assert!(
        end.0.x > -9.0,
        "the controller before PR B squeezed by: {end:?}"
    );
    assert!(least < 0.0, "through a {least} m overlap");
}

/// R89: the crowd rows' closed pinch. A pawn walks along a wall, at the skin from it, past a pawn
/// standing beside its line: with the pinch open by 1 mm at the skins it passes; closed by 1 mm
/// it stops with its gap at or above skin − τ, and nothing pushes it out of the wall or floor.
#[test]
fn a_pinch_open_by_a_millimetre_passes_and_one_closed_by_a_millimetre_stops() {
    let s = shape();
    let (r, skin) = (f64::from(s.radius), f64::from(s.skin));
    let face = -(r + skin);
    let walls = [(wp(0.0, 1.25, face - 0.5), Vec3::new(10.0, 1.25, 0.5))];
    for (open, mm) in [(true, 0.001), (false, -0.001)] {
        let other = (0.0, 2.0 * r + skin + mm);
        let w = world(&walls, &[other]);
        let q = w.query();
        let _ = take_mover_counters();
        let mut at = wp(-3.0, f64::from(s.skin), 0.0);
        let mut least = f64::INFINITY;
        for _ in 0..90 {
            at = move_and_slide(
                &q,
                &s,
                at,
                Vec3::new(V, -0.1, 0.0),
                &MoveSettings::default(),
                &QueryFilter::default(),
            )
            .position;
            least = least.min(gap(at, other));
        }
        let c = take_mover_counters();
        println!(
            "pinch {} by 1 mm: end x {:.6}, least gap {least:.7} m, static pushes {}",
            if open { "open" } else { "closed" },
            at.0.x,
            c.static_pushes
        );
        assert_eq!(c.static_pushes, 0, "open {open}");
        if open {
            assert!(at.0.x > 1.5, "the open pinch passes: {at:?}");
        } else {
            assert!(at.0.x < 0.0, "the closed pinch stops: {at:?}");
            assert!(least >= skin - 1e-4 - 1e-6, "least gap {least}");
        }
    }
}

/// R88: the declared change measured against today. A pawn walks along X past a pawn standing
/// beside its line, with a wall on its other side at the skin (and the same with no wall); the
/// pinch's closure at contact plus the wall's skin is −2 to 10 cm (negative: closed). For each
/// controller, whether it passes and the least gap to the standing pawn (negative: the deepest
/// overlap it entered). Run with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn r88_passing_a_pawn_beside_a_wall_today_and_with_the_mover() {
    let s = shape();
    let (r, skin) = (f64::from(s.radius), f64::from(s.skin));
    let face = -(r + skin);
    println!("| wall | closure cm | today | today's least gap m | mover | mover's least gap m |");
    println!("|---|---|---|---|---|---|");
    for wall in [true, false] {
        for cm in [-2.0, -1.0, 0.0, 0.5, 1.0, 2.0, 3.0, 5.0, 10.0] {
            let other = (0.0, 2.0 * r + skin + cm / 100.0);
            let walls = [(wp(0.0, 1.25, face - 0.5), Vec3::new(10.0, 1.25, 0.5))];
            let w = world(if wall { &walls } else { &[] }, &[other]);
            let q = w.query();
            let run = |mover_off: bool| {
                let was = faults::set_mover_off(mover_off);
                let mut at = wp(-3.0, skin, 0.0);
                let mut least = f64::INFINITY;
                for _ in 0..120 {
                    at = move_and_slide(
                        &q,
                        &s,
                        at,
                        Vec3::new(V, -0.1, 0.0),
                        &MoveSettings::default(),
                        &QueryFilter::default(),
                    )
                    .position;
                    least = least.min(gap(at, other));
                }
                faults::set_mover_off(was);
                (if at.0.x > 1.5 { "passes" } else { "stops" }, least)
            };
            let (today, today_least) = run(true);
            let (mover, mover_least) = run(false);
            println!(
                "| {} | {cm} | {today} | {today_least:.4} | {mover} | {mover_least:.4} |",
                if wall { "yes" } else { "no" }
            );
        }
    }
}

/// R140 and R143: the move's report of its static and raw character pushes. A pawn walking
/// along a wall with its wish 10° into it: with the mover off (today's controller), moves end
/// inside the wall's skin and the next move reports the wall's pop as a steep static push;
/// with the mover, none does. A pawn pressed into the wall by another pawn reports the push out
/// of the other as raw, and what the credit rule kept as `character_push`. Pinned bit for bit.
#[test]
fn the_move_report_tells_a_wall_pop_from_a_pawn_press() {
    let s = shape();
    let (r, skin) = (f64::from(s.radius), f64::from(s.skin));
    // The wall's face at z = 0, the pawn on its +z side.
    let walls = [(wp(0.0, 1.25, -0.5), Vec3::new(20.0, 1.25, 0.5))];
    let w = world(&walls, &[]);
    let q = w.query();
    let (sin, cos) = 10f32.to_radians().sin_cos();
    let wish = Vec3::new(V * cos, -0.1, -V * sin);
    let run = |mover_off: bool| {
        let was = faults::set_mover_off(mover_off);
        let mut at = wp(-3.0, skin, r + skin + 0.05);
        let mut pops = Vec::new();
        for _ in 0..60 {
            let m = move_and_slide(
                &q,
                &s,
                at,
                wish,
                &MoveSettings::default(),
                &QueryFilter::default(),
            );
            assert_eq!(m.raw_character_push, Vec3::ZERO);
            assert_eq!(m.character_push, Vec3::ZERO);
            if m.steep_static_push != Vec3::ZERO {
                pops.push(m.steep_static_push.z.to_bits());
            }
            at = m.position;
        }
        faults::set_mover_off(was);
        (pops, at)
    };
    let (today, today_end) = run(true);
    let (mover, mover_end) = run(false);
    // Today: 55 of the 60 moves start inside the wall's skin and are popped out along +z, the
    // first by 7.9 mm and the rest by 11.6 mm.
    assert_eq!(today.len(), 55);
    assert_eq!(f32::from_bits(today[0]), 0.007884253);
    assert_eq!(f32::from_bits(today[54]), 0.011567015);
    assert!(today
        .iter()
        .all(|&b| (0.0078..0.0116).contains(&f32::from_bits(b))));
    assert_eq!(
        (today_end.0.x, today_end.0.z),
        (0.9392017722129822, 0.35842350125312805)
    );
    // The mover: no pop, and the pawn rides the wall's skin.
    assert!(mover.is_empty());
    assert_eq!(
        (mover_end.0.x, mover_end.0.z),
        (0.9392297863960266, 0.3700000047683716)
    );

    // Pressed: a pawn standing 1 cm inside the moving pawn, which stands at the wall's skin.
    let z0 = r + skin;
    let w = world(&walls, &[(0.0, z0 + 2.0 * r - 0.01)]);
    let q = w.query();
    let m = move_and_slide(
        &q,
        &s,
        wp(0.0, skin, z0),
        Vec3::new(V, -0.1, 0.0),
        &MoveSettings::default(),
        &QueryFilter::default(),
    );
    // The push out of the other pawn is reported in full as raw; the wall cancels it, so the
    // credit rule keeps almost nothing, and the wall's push back is a steep static push.
    assert_eq!(
        m.raw_character_push,
        Vec3::new(-4.001609e-10, 0.0, -0.0600001)
    );
    assert_eq!(m.character_push, Vec3::new(-1.880751e-8, 0.0, 0.0));
    assert_eq!(
        m.steep_static_push,
        Vec3::new(-1.8407349e-8, -2.235178e-8, 0.0600001)
    );
    assert_eq!(m.static_push, Vec3::ZERO);
    assert_eq!(
        (m.position.0.x, m.position.0.z),
        (0.06666664779186249, 0.3700000047683716)
    );
}
