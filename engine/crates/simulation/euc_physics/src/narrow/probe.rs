//! Runs the kernel over every pair of shapes for `tests/narrow_alloc.rs`, which counts allocations and
//! takes times from outside the crate. Only with `test-faults`, so never in a shipped build.

use std::hint::black_box;
use std::sync::Arc;

use euc_math::{det, Quat, Rng, StreamId, Vec3};

use super::{
    contact, contacts, Compound, Convex, Field, Hull, Mesh, Piece, Placement, Scratch, Shape,
};

const NAMES: [&str; 7] = [
    "ball", "capsule", "box", "cylinder", "triangle", "hull 8", "hull 40",
];

/// A prism of `sides`, as a closed mesh: a hull with a many-sided face at each end.
fn prism(sides: u16) -> Hull {
    let ring = |y: f32| {
        (0..sides).map(move |i| {
            let t = f32::from(i) / f32::from(sides) * std::f32::consts::TAU;
            Vec3::new(0.5 * det::sin(t), y, 0.5 * det::cos(t))
        })
    };
    let vertices: Vec<Vec3> = ring(0.5).chain(ring(-0.5)).collect();
    let mut triangles = Vec::new();
    for i in 0..sides {
        let j = (i + 1) % sides;
        triangles.push([i, sides + i, sides + j]);
        triangles.push([i, sides + j, j]);
        if i > 1 {
            triangles.push([0, i - 1, i]);
            triangles.push([sides, sides + i, sides + i - 1]);
        }
    }
    Hull::new(&vertices, &triangles).unwrap()
}

fn shapes<'a>(small: &'a Hull, large: &'a Hull) -> [Convex<'a>; 7] {
    [
        Convex::Sphere { radius: 0.5 },
        Convex::Capsule {
            half_height: 0.5,
            radius: 0.3,
        },
        Convex::Box {
            half_extents: Vec3::new(0.5, 0.5, 0.5),
        },
        Convex::Cylinder {
            half_height: 0.5,
            radius: 0.5,
        },
        Convex::Triangle([
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, -1.0),
        ]),
        Convex::Hull(small),
        Convex::Hull(large),
    ]
}

/// Ground 16 metres square in cells of half a metre, level or with a bump at every other corner, as the
/// triangles of a mesh, a height field and flush boxes.
struct Grounds {
    meshes: [Mesh; 2],
    fields: [Field; 2],
    tiles: Compound,
}

const CELLS: u32 = 32;

fn grounds() -> Grounds {
    let side = CELLS + 1;
    let at = |i: u32| i as f32 * 0.5 - 8.0;
    let corners = || (0..side * side).map(move |i| (i / side, i % side));
    let bump =
        |bumps: usize, (r, c): (u32, u32)| (bumps as u32 * (r * 7 + c * 5) % 4) as f32 * -0.05;
    let field = |bumps| {
        let heights = corners().map(|rc| bump(bumps, rc)).collect();
        Field::new(side, side, heights, Vec3::new(16.0, 1.0, 16.0), None).unwrap()
    };
    let mesh = |bumps| {
        let place = |(r, c)| Vec3::new(at(c), bump(bumps, (r, c)), at(r));
        let vertices: Vec<Vec3> = corners().map(place).collect();
        let inner = corners().filter(|(r, c)| *r < CELLS && *c < CELLS);
        let cells = inner.flat_map(|(r, c)| {
            let i = r * side + c;
            [[i, i + side, i + 1], [i + side, i + side + 1, i + 1]]
        });
        Mesh::new(&vertices, &cells.collect::<Vec<_>>()).unwrap()
    };
    let half_extents = Vec3::new(0.25, 0.25, 0.25);
    let tile = |(r, c)| {
        let position = Vec3::new(at(c) + 0.25, -0.25, at(r) + 0.25);
        let rotation = Quat::IDENTITY;
        (
            Placement { position, rotation },
            Piece::Box { half_extents },
        )
    };
    let inner = corners().filter(|(r, c)| *r < CELLS && *c < CELLS);
    Grounds {
        meshes: [0, 1].map(mesh),
        fields: [0, 1].map(field),
        tiles: Compound::new(inner.map(tile).collect()).unwrap(),
    }
}

impl Grounds {
    fn named(&self) -> [(&'static str, Shape<'_>); 5] {
        [
            ("level mesh", Shape::Mesh(&self.meshes[0])),
            ("rough mesh", Shape::Mesh(&self.meshes[1])),
            ("level field", Shape::Field(&self.fields[0])),
            ("rough field", Shape::Field(&self.fields[1])),
            ("tiles", Shape::Compound(&self.tiles)),
        ]
    }
}

/// Places near each other: resting flat, resting turned, and any way round.
fn places(count: usize) -> Vec<(Placement, Placement)> {
    let mut rng = Rng::stream(1, StreamId(0));
    (0..count)
        .map(|i| {
            let mut c = || rng.f32() * 2.0 - 1.0;
            let mut turn = Quat {
                x: c(),
                y: c(),
                z: c(),
                w: c(),
            };
            let there = match i % 3 {
                0 => {
                    turn = Quat::IDENTITY;
                    Vec3::new(c() * 0.3, 0.99, c() * 0.3)
                }
                1 => {
                    (turn.x, turn.z) = (0.0, 0.0);
                    Vec3::new(c() * 0.3, 0.995, c() * 0.3)
                }
                _ => Vec3::new(c(), c(), c()),
            };
            let at = |position, rotation| Placement { position, rotation };
            (at(Vec3::ZERO, Quat::IDENTITY), at(there, turn))
        })
        .collect()
}

/// A run of contacts of one pair of kinds, which says how many touched.
pub type Run<'a> = &'a mut dyn FnMut() -> usize;

/// Calls `each` for every pair of kinds with their names and two runs of contacts, one of shapes
/// resting on each other and one of shapes lying any way round. A run does `count` contacts. Returns
/// how many overlap searches ended with a push not proven the least, and the widest any was off.
pub fn every_pair(count: usize, each: &mut dyn FnMut(&str, &str, [Run<'_>; 2])) -> (u64, f64) {
    let (small, large) = (prism(4), prism(20));
    let shapes = shapes(&small, &large);
    let places = places(3 * count);
    let half = |any: bool| -> Vec<(Placement, Placement)> {
        let kept = places
            .iter()
            .enumerate()
            .filter(|(i, _)| (i % 3 == 2) == any);
        kept.map(|(_, p)| *p).take(count).collect()
    };
    let (resting, any) = (half(false), half(true));
    let (mut one, mut two) = (Scratch::new(), Scratch::new());
    let run = |a: &Convex<'_>, b: &Convex<'_>, at: &[(Placement, Placement)], s: &mut Scratch| {
        at.iter()
            .filter_map(|(pa, pb)| black_box(contact(a, pa, b, pb, 0.02, s)))
            .filter(|c| !c.points().is_empty())
            .count()
    };
    for (kb, b) in shapes.iter().enumerate() {
        for (ka, a) in shapes.iter().enumerate() {
            each(
                NAMES[ka],
                NAMES[kb],
                [&mut || run(a, b, &resting, &mut one), &mut || {
                    run(a, b, &any, &mut two)
                }],
            );
        }
    }
    let (one, two) = (one.unproven(), two.unproven());
    (one.count + two.count, one.worst.max(two.worst))
}

/// As [`every_pair`], for grounds of many parts under each convex shape, a small mesh and a compound.
/// The first run of a pair makes its memory; those after allocate nothing.
pub fn every_composite(count: usize, each: &mut dyn FnMut(&str, &str, [Run<'_>; 2])) {
    let (small, large) = (prism(4), prism(20));
    let grounds = grounds();
    let below = grounds.named();
    let ring: Vec<Vec3> = (0..8)
        .map(|i| {
            Vec3::new(
                (i & 1) as f32 - 0.5,
                (i >> 1 & 1) as f32 - 0.5,
                (i >> 2) as f32 - 0.5,
            )
        })
        .collect();
    let faces = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let halves: Vec<[u32; 3]> = faces
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    let crate_mesh = Mesh::new(&ring, &halves).unwrap();
    // A leg of each kind.
    let top = Vec3::new(0.1, 0.4, 0.1);
    let kinds = [
        Piece::Box { half_extents: top },
        Piece::Cylinder {
            half_height: 0.4,
            radius: 0.1,
        },
        Piece::Capsule {
            half_height: 0.3,
            radius: 0.1,
        },
        Piece::Sphere { radius: 0.4 },
        Piece::Hull(Arc::new(prism(4))),
    ];
    let legs = kinds.into_iter().zip(0..).map(|(piece, i)| {
        let position = Vec3::new((i % 3) as f32 * 0.4 - 0.4, -0.1, (i / 3) as f32 * 0.8 - 0.4);
        let rotation = Quat::IDENTITY;
        (Placement { position, rotation }, piece)
    });
    let table = Compound::new(legs.collect()).unwrap();
    let mut above: Vec<(&str, Shape<'_>)> = NAMES
        .into_iter()
        .zip(shapes(&small, &large).map(Shape::Convex))
        .collect();
    above.extend([
        ("mesh", Shape::Mesh(&crate_mesh)),
        ("table", Shape::Compound(&table)),
    ]);
    let mut resting = Vec::new();
    let mut any = Vec::new();
    for (i, (_, mut b)) in places(3 * count).into_iter().enumerate() {
        // Half a metre up, and anywhere on the ground.
        b.position += Vec3::new((i % 13) as f32 - 6.3, -0.5, (i % 11) as f32 - 5.2);
        let list = if i % 3 == 2 { &mut any } else { &mut resting };
        if list.len() < count {
            list.push(b);
        }
    }
    let here = Placement {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };
    let mut scratch = [Scratch::new(), Scratch::new()];
    let run = |a: &Shape<'_>, b: &Shape<'_>, at: &[Placement], s: &mut Scratch| {
        at.iter()
            .filter(|p| {
                let patches = black_box(contacts(a, &here, b, p, 0.02, &[], s));
                patches.iter().any(|p| !p.points().is_empty())
            })
            .count()
    };
    for (kb, b) in &below {
        for (ka, a) in &above {
            let [one, two] = &mut scratch;
            each(
                ka,
                kb,
                [&mut || run(b, a, &resting, one), &mut || {
                    run(b, a, &any, two)
                }],
            );
        }
    }
}

/// The widths, in metres, of the bodies [`every_wide_body`] lays down.
pub const WIDTHS: [u8; 4] = [2, 5, 10, 15];

/// Calls `each` for a flat box of each of [`WIDTHS`] lying on each ground, with the ground's name, the
/// width, whether it is warm (last tick's patches are given back) and a run of one contact. A box 15 metres wide is over some 1,900 triangles.
pub fn every_wide_body(each: &mut dyn FnMut(&str, u8, bool, Run<'_>)) {
    let grounds = grounds();
    let here = |position| Placement {
        position,
        rotation: Quat::IDENTITY,
    };
    let mut scratch = Scratch::new();
    for (name, ground) in &grounds.named() {
        for width in WIDTHS {
            let half = f32::from(width) * 0.5;
            let half_extents = Vec3::new(half, 0.5, half);
            let slab = Shape::Convex(Convex::Box { half_extents });
            let (below, above) = (here(Vec3::ZERO), here(Vec3::new(0.13, 0.49, -0.07)));
            let cold = contacts(ground, &below, &slab, &above, 0.02, &[], &mut scratch).to_vec();
            for (warm, last) in [(false, &[][..]), (true, &cold)] {
                each(name, width, warm, &mut || {
                    let s = &mut scratch;
                    black_box(contacts(ground, &below, &slab, &above, 0.02, last, s)).len()
                });
            }
        }
    }
}

/// Twenty round bodies, each inside a cylinder and near its axis, hulls of 32 sides among them: the
/// overlaps with almost the same way out all round. `each` gets a step number and a run of that step's
/// twenty contacts, in which every body has moved a little since the step before.
pub fn nested_bodies(steps: usize, each: &mut dyn FnMut(usize, Run<'_>)) -> (u64, f64) {
    let (wide, large) = (prism(16), prism(32));
    let outer = Convex::Cylinder {
        half_height: 1.5,
        radius: 1.0,
    };
    let inner = [
        Convex::Hull(&wide),
        Convex::Hull(&large),
        Convex::Cylinder {
            half_height: 0.5,
            radius: 0.5,
        },
        Convex::Capsule {
            half_height: 0.5,
            radius: 0.3,
        },
        Convex::Hull(&large),
    ];
    let mut rng = Rng::stream(2, StreamId(0));
    let mut c = || rng.f32() * 2.0 - 1.0;
    let bodies: Vec<_> = (0..20)
        .map(|i| {
            let size = 0.02 * 0.1f32.powi(i / 5);
            let from = Vec3::new(c(), c(), c()) * size;
            // Half a metre a second, and as fast a turn.
            let way = Vec3::new(c(), c(), c()) * 0.008;
            let lean = Vec3::new(c(), c(), c());
            (inner[i as usize % 5], from, way, lean, c() * 0.1)
        })
        .collect();
    let mut scratch = Scratch::new();
    // What each body touched with, in the step before and in this one.
    let [mut last, mut now] = [(); 2].map(|()| {
        let none = |_| Vec::<super::Patch>::with_capacity(1);
        bodies.iter().map(none).collect::<Vec<_>>()
    });
    let outer = Shape::Convex(outer);
    for step in 0..steps {
        each(step, &mut || {
            let t = step as f32;
            let kept = bodies.iter().zip(last.iter().zip(&mut now));
            let touching = kept.map(|((shape, from, way, lean, tilt), (last, now))| {
                let at = Placement {
                    position: *from + *way * t * 0.1,
                    rotation: Quat::from_axis_angle(*lean, *tilt + 0.001 * t),
                };
                let here = Placement {
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                };
                let (shape, s) = (Shape::Convex(*shape), &mut scratch);
                now.clear();
                now.extend_from_slice(contacts(&outer, &here, &shape, &at, 0.002, last, s));
                black_box(!now.is_empty())
            });
            touching.filter(|is| *is).count()
        });
        std::mem::swap(&mut last, &mut now);
    }
    let unproven = scratch.unproven();
    (unproven.count, unproven.worst)
}
