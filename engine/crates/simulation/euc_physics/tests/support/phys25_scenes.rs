//! PHYS-25 PR B's cost scenes (R84 of `reviews/phys25-prb-measurement-plan-review.md`), shared
//! by the cost bench (`phys25_cost.rs`) and the allocation count (`mover_alloc.rs`): the open
//! field, a wall, a 90° corner, a crease, stairs, a 2 m trimesh, dense floors (0.25 m and 0.1 m
//! meshes and height fields) and crowds of 16 and 150, at 0 and 1,000 m, and row M's floors
//! 1,088 m from their own origin (the dense floors and row M under R84(4) since PHYS-35); the
//! reported ones (R84(7)): the same open field and wall at 1,088 m (R85); and
//! one all-axes row, the crowd of 16 at (1000, 1000, 1000).
//!
//! Every other offset is along x and z only, with the height near 0: the far-field case of R162, where
//! the axes' ulps differ (R164(3)).

#![allow(dead_code)]

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Walk speed per tick.
pub const V: f32 = 4.0 / 60.0;

/// Which of R84's bars a scene is under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bar {
    /// R84(2): mean ≤ 8 µs, no more part-queries per tick than today's casts.
    OpenField,
    /// R84(3): mean ≤ 15 µs (8 µs reported).
    Wall,
    /// R84(4): mean and p99 at most 2× today's (the valve: 3×), 15 µs reported.
    Stress,
    /// R84(7): reported only.
    Reported,
}

/// One scene: its bodies, the pawns' starts and each pawn's wish per tick.
pub struct Scene {
    pub name: String,
    pub off: f64,
    pub bar: Bar,
    pub bodies: Vec<(WorldPos, Quat, ShapeRef)>,
    pub feet: Vec<WorldPos>,
    pub wish: Box<dyn Fn(usize, usize) -> Vec3>,
    pub ticks: usize,
}

fn floor(off: f64) -> (WorldPos, Quat, ShapeRef) {
    (
        wp(off, -0.5, off),
        Quat::IDENTITY,
        ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
    )
}

fn boxed(at: WorldPos, half: Vec3) -> (WorldPos, Quat, ShapeRef) {
    (at, Quat::IDENTITY, ShapeRef::cuboid(half))
}

/// A circle at speed V and turn rate `w` a tick, about the start's centre.
fn circle(w: f32) -> Box<dyn Fn(usize, usize) -> Vec3> {
    Box::new(move |_, i| {
        let a = w * i as f32;
        Vec3::new(-a.sin() * V, 0.0, a.cos() * V)
    })
}

/// A flat square floor 6 m across at (`off`, 0, `off`): a trimesh of `edge` m squares, or a
/// height field of `edge` m cells.
pub fn dense_floor(kind: &str, edge: f32, off: f64) -> (WorldPos, Quat, ShapeRef) {
    let half = 3.0f32;
    let n = (2.0 * half / edge).round() as u32;
    let shape = match kind {
        "mesh" => {
            let mut vertices = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    vertices.push(Vec3::new(
                        -half + j as f32 * edge,
                        0.0,
                        -half + i as f32 * edge,
                    ));
                }
            }
            let id = |i: u32, j: u32| i * (n + 1) + j;
            let mut indices = Vec::new();
            for i in 0..n {
                for j in 0..n {
                    indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                    indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                }
            }
            ShapeRef::TriMesh { vertices, indices }
        }
        _ => ShapeRef::HeightField {
            rows: n + 1,
            cols: n + 1,
            heights: vec![0.0; ((n + 1) * (n + 1)) as usize],
            scale: Vec3::new(2.0 * half, 1.0, 2.0 * half),
        },
    };
    (wp(off, 0.0, off), Quat::IDENTITY, shape)
}

/// Row M's noisy floor: a 2 m trimesh or height field whose own origin is `from` m from the
/// contact along x and z, heights within 1 mm (a fixed generator).
fn far_floor(kind: &str, from: f64) -> (WorldPos, Quat, ShapeRef) {
    let mut s = 17u64;
    let mut rnd = move || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 11) as f64 / (1u64 << 53) as f64) as f32
    };
    let (cells, edge) = (8u32, 2.0f32);
    let half = cells as f32 * edge / 2.0;
    let shape = if kind == "trimesh" {
        let mut vertices = Vec::new();
        for i in 0..=cells {
            for j in 0..=cells {
                vertices.push(Vec3::new(
                    -half + j as f32 * edge,
                    1e-3 * (rnd() - 0.5),
                    -half + i as f32 * edge,
                ));
            }
        }
        let id = |i: u32, j: u32| i * (cells + 1) + j;
        let mut indices = Vec::new();
        for i in 0..cells {
            for j in 0..cells {
                indices.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                indices.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        ShapeRef::TriMesh { vertices, indices }
    } else {
        ShapeRef::HeightField {
            rows: cells + 1,
            cols: cells + 1,
            heights: (0..(cells + 1) * (cells + 1))
                .map(|_| 1e-3 * (rnd() - 0.5))
                .collect(),
            scale: Vec3::new(2.0 * half, 1.0, 2.0 * half),
        }
    };
    // The shape's origin `from` m back along x and z, its vertices shifted forward by as much.
    let shift = Vec3::new(from as f32, 0.0, from as f32);
    let shape = match shape {
        ShapeRef::TriMesh { vertices, indices } => ShapeRef::TriMesh {
            vertices: vertices.into_iter().map(|v| v + shift).collect(),
            indices,
        },
        other => other,
    };
    let at = match shape {
        ShapeRef::TriMesh { .. } => wp(-from, 0.0, -from),
        _ => wp(0.0, 0.0, 0.0),
    };
    (at, Quat::IDENTITY, shape)
}

pub fn scenes() -> Vec<Scene> {
    let shape = CharacterShape::default();
    let skin = f64::from(shape.skin);
    let rad = |w: f32| f64::from(V / w);
    let mut out = Vec::new();
    for off in [0.0, 1000.0, 1088.0] {
        let tail = off == 1088.0;
        out.push(Scene {
            name: "open field".into(),
            off,
            bar: if tail { Bar::Reported } else { Bar::OpenField },
            bodies: vec![floor(off)],
            feet: vec![wp(off + rad(0.01), skin, off)],
            wish: circle(0.01),
            ticks: 600,
        });
        // Along a wall at x = +1, pressed into it at 45°, turning back every 300 ticks.
        out.push(Scene {
            name: "wall".into(),
            off,
            bar: if tail { Bar::Reported } else { Bar::Wall },
            bodies: vec![
                floor(off),
                boxed(wp(off + 1.5, 2.0, off), Vec3::new(0.5, 2.0, 10.0)),
            ],
            feet: vec![wp(off + 0.5, skin, off - 7.0)],
            wish: Box::new(|_, i| {
                let s = if (i / 300).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                Vec3::new(1.0, 0.0, s) * (V * std::f32::consts::FRAC_1_SQRT_2)
            }),
            ticks: 600,
        });
        if tail {
            continue;
        }
        out.push(Scene {
            name: "90° corner".into(),
            off,
            bar: Bar::Stress,
            bodies: vec![
                floor(off),
                boxed(wp(off + 1.5, 2.0, off), Vec3::new(0.5, 2.0, 5.0)),
                boxed(wp(off, 2.0, off + 1.5), Vec3::new(5.0, 2.0, 0.5)),
            ],
            feet: vec![wp(off - 1.0, skin, off - 1.0)],
            wish: Box::new(|_, _| Vec3::new(1.0, 0.0, 1.0) * (V * std::f32::consts::FRAC_1_SQRT_2)),
            ticks: 600,
        });
        // A valley of two 30° ramps meeting along z at x = 0, walked along z pressed into one
        // side, turning back every 300 ticks.
        let ramp = |sgn: f64| {
            let a = 30f64.to_radians();
            let n = (-sgn * a.sin(), a.cos());
            let s = (sgn * 5.0 * a.cos(), 5.0 * a.sin());
            (
                wp(off + s.0 - 0.5 * n.0, s.1 - 0.5 * n.1, off),
                Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), (sgn * a) as f32),
                ShapeRef::cuboid(Vec3::new(5.0, 0.5, 12.0)),
            )
        };
        out.push(Scene {
            name: "crease".into(),
            off,
            bar: Bar::Stress,
            bodies: vec![ramp(-1.0), ramp(1.0)],
            feet: vec![wp(off, 0.3, off - 7.0)],
            wish: Box::new(|_, i| {
                let s = if (i / 300).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                Vec3::new(0.3, 0.0, s).normalize_or_zero() * V
            }),
            ticks: 600,
        });
        // Ten 0.15 m steps up to a platform and back, turning every 150 ticks.
        let mut stairs = vec![floor(off)];
        for i in 0..10 {
            let x0 = 1.0 + 0.5 * f64::from(i);
            let h = 0.15 * f64::from(i + 1);
            stairs.push(boxed(
                wp(off + (x0 + 12.0) / 2.0, h, off),
                Vec3::new(((12.0 - x0) / 2.0) as f32, h as f32, 5.0),
            ));
        }
        out.push(Scene {
            name: "stairs".into(),
            off,
            bar: Bar::Stress,
            bodies: stairs,
            feet: vec![wp(off, skin, off)],
            wish: Box::new(|_, i| {
                let s = if (i / 150).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                Vec3::new(s * V, -V, 0.0)
            }),
            ticks: 600,
        });
        for (name, kind, edge, bar) in [
            ("2 m trimesh", "mesh", 2.0f32, Bar::Stress),
            // PHYS-35: dense floors are under R84(4)'s bar at every offset.
            ("dense 0.25 m mesh", "mesh", 0.25, Bar::Stress),
            ("dense 0.1 m mesh", "mesh", 0.1, Bar::Stress),
            ("height field 0.25 m", "height field", 0.25, Bar::Stress),
            ("height field 0.1 m", "height field", 0.1, Bar::Stress),
        ] {
            out.push(Scene {
                name: name.into(),
                off,
                bar,
                bodies: vec![dense_floor(kind, edge, off)],
                feet: vec![wp(off + rad(0.03), skin, off)],
                wish: circle(0.03),
                ticks: 600,
            });
        }
        for n in [16usize, 150] {
            out.push(crowd(n, off, 0.0, format!("crowd of {n}"), skin, &shape));
        }
    }
    // The one all-axes row (addendum 20): the crowd of 16 with its origin at (1000, 1000, 1000),
    // for tall worlds and aircraft. Cost only, and reported, not barred (R169): every axis at
    // 1,000 m is not a supported play space. The screen's soundness on all axes is the property
    // test's.
    let mut all_axes = crowd(
        16,
        1000.0,
        1000.0,
        "crowd of 16, all axes".into(),
        skin,
        &shape,
    );
    all_axes.bar = Bar::Reported;
    out.push(all_axes);
    let from = 1088.0 / std::f64::consts::SQRT_2;
    for kind in ["trimesh", "height field"] {
        out.push(Scene {
            name: format!("row M {kind}"),
            off: 1088.0,
            // PHYS-35: under R84(4)'s bar.
            bar: Bar::Stress,
            bodies: vec![far_floor(kind, from)],
            feet: vec![wp(rad(0.03), skin, 0.0)],
            wish: circle(0.03),
            ticks: 600,
        });
    }
    out
}

/// A crowd of `n` pawns in a square against two walls, all walking diagonally into the corner,
/// at (`off`, `y`, `off`).
fn crowd(n: usize, off: f64, y: f64, name: String, skin: f64, shape: &CharacterShape) -> Scene {
    let side = (n as f64).sqrt().ceil() as usize;
    let pitch = 2.0 * f64::from(shape.radius) + 0.15;
    Scene {
        name,
        off,
        bar: Bar::Stress,
        bodies: vec![
            (
                wp(off, y - 0.5, off),
                Quat::IDENTITY,
                ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
            ),
            boxed(
                wp(off + 0.5, y + 2.0, off - 10.0),
                Vec3::new(0.5, 2.0, 10.5),
            ),
            boxed(
                wp(off - 10.0, y + 2.0, off + 0.5),
                Vec3::new(10.5, 2.0, 0.5),
            ),
        ],
        feet: (0..n)
            .map(|i| {
                let (a, b) = ((i % side) as f64, (i / side) as f64);
                wp(off - 0.6 - a * pitch, y + skin, off - 0.6 - b * pitch)
            })
            .collect(),
        wish: Box::new(|_, _| {
            Vec3::new(1.0, 0.0, 1.0) * (0.5 * V * std::f32::consts::FRAC_1_SQRT_2)
        }),
        ticks: 60,
    }
}

/// The scene's world: its fixed bodies, and a kinematic character body per pawn of a crowd.
pub fn world_of(sc: &Scene) -> (PhysicsWorld, Vec<BodyHandle>) {
    let shape = CharacterShape::default();
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for (at, rot, s) in &sc.bodies {
        let b = w
            .create_body(&BodyDesc {
                rotation: *rot,
                ..BodyDesc::fixed(*at)
            })
            .unwrap();
        w.attach_collider(b, &ColliderDesc::new(s.clone())).unwrap();
    }
    let ch = f64::from(shape.center_height());
    let handles = if sc.feet.len() > 1 {
        sc.feet
            .iter()
            .map(|f| {
                let b = w
                    .create_body(&BodyDesc::kinematic(wp(f.0.x, f.0.y + ch, f.0.z)))
                    .unwrap();
                w.attach_collider(
                    b,
                    &ColliderDesc {
                        character: true,
                        ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
                    },
                )
                .unwrap();
                b
            })
            .collect()
    } else {
        Vec::new()
    };
    (w, handles)
}

/// One pawn-tick: its time (s), the mover's part-queries plus today's casts, its advances, and
/// what `probe` counted over the move alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    pub secs: f64,
    pub queries: u64,
    pub advances: u64,
    pub probed: u64,
    /// The move's counters.
    pub c: MoverCounters,
    /// Where the move ended (the feet), and whether it ended grounded.
    pub at: [f64; 3],
    pub grounded: bool,
}

/// Runs the scene `passes` times over in one world, each pass going on from where the last
/// ended: pawns of a crowd move in turn, each excluding its own body, and their bodies follow
/// them. `probe` is read just before and just after each move.
#[allow(clippy::needless_range_loop)]
pub fn run(sc: &Scene, passes: usize, probe: impl Fn() -> u64) -> Vec<Tick> {
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let ch = f64::from(shape.center_height());
    let (mut w, handles) = world_of(sc);
    let mut feet = sc.feet.clone();
    let mut out = Vec::with_capacity(passes * sc.ticks * feet.len());
    let _ = take_mover_counters();
    for i in (0..passes).flat_map(|_| 0..sc.ticks) {
        for p in 0..feet.len() {
            let mut filter = QueryFilter::default();
            if let Some(h) = handles.get(p) {
                filter.exclude[0] = Some(*h);
            }
            let wish = (sc.wish)(p, i);
            let (position, grounded, secs, probed) = {
                let q = w.query();
                let before = probe();
                // A measurement of wall time, outside the simulation.
                #[allow(clippy::disallowed_methods)]
                let t0 = std::time::Instant::now();
                let r = move_and_slide(&q, &shape, feet[p], wish, &settings, &filter);
                // The same measurement.
                #[allow(clippy::disallowed_methods)]
                let secs = t0.elapsed().as_secs_f64();
                (r.position, r.grounded.is_some(), secs, probe() - before)
            };
            let c = take_mover_counters();
            out.push(Tick {
                secs,
                queries: c.queries + c.casts,
                advances: c.advances,
                probed,
                c,
                at: [position.0.x, position.0.y, position.0.z],
                grounded,
            });
            feet[p] = position;
            if let Some(h) = handles.get(p) {
                w.teleport_body(
                    *h,
                    wp(position.0.x, position.0.y + ch, position.0.z),
                    Quat::IDENTITY,
                )
                .unwrap();
            }
        }
    }
    out
}
