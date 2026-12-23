//! A flow field that is refreshed for a moved goal allocates and frees nothing once its buffers
//! have grown, and neither does reading costs from it (NAV-24).

use std::sync::Arc;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::{
    AgentProfile, AreaId, FlowField, FlowFieldQuery, NavLayer, NavMesh, NavPoly, NavTile,
    NavTileKey, PolyRef, QueryFilter, TileParts,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Cells along one side of the tile.
const N: usize = 16;
/// The tile's side, in metres: one metre a cell.
const SIZE: f32 = 16.0;

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A tile of square cells with a wall of holes at `x = 8` that leaves a gap at the far end,
/// and a walled-off room in one corner that no path reaches.
fn tile() -> NavTile {
    let blocked =
        |i: usize, j: usize| (i == 8 && j < 12) || (i == 12 && j >= 13) || (j == 12 && i >= 12);
    let cs = SIZE / N as f32;
    let mut parts = TileParts {
        key: Some(NavTileKey {
            x: 0,
            z: 0,
            layer: NavLayer(0),
        }),
        origin: wp(0.0, 0.0),
        agent: AgentProfile::default(),
        size_m: SIZE,
        ..TileParts::default()
    };
    for j in 0..=N {
        for i in 0..=N {
            parts.verts.push([i as f32 * cs, 0.0, j as f32 * cs]);
        }
    }
    let vid = |i: usize, j: usize| (j * (N + 1) + i) as u16;
    let mut index = vec![None; N * N];
    for j in 0..N {
        for i in 0..N {
            if !blocked(i, j) {
                index[j * N + i] = Some(parts.polys.len() as u16);
                parts.polys.push(NavPoly {
                    verts: [
                        vid(i, j),
                        vid(i, j + 1),
                        vid(i + 1, j + 1),
                        vid(i + 1, j),
                        0,
                        0,
                    ],
                    neis: [0; 6],
                    vert_count: 4,
                    area: AreaId(u8::from(i == 3) * 3),
                });
            }
        }
    }
    for j in 0..N {
        for i in 0..N {
            let Some(p) = index[j * N + i] else { continue };
            let nb = |ii: isize, jj: isize, side: u16| -> u16 {
                if ii < 0 || jj < 0 || ii >= N as isize || jj >= N as isize {
                    return 0x8000 | side;
                }
                index[jj as usize * N + ii as usize].map_or(0, |q| q + 1)
            };
            let (ii, jj) = (i as isize, j as isize);
            parts.polys[usize::from(p)].neis = [
                nb(ii - 1, jj, 0),
                nb(ii, jj + 1, 1),
                nb(ii + 1, jj, 2),
                nb(ii, jj - 1, 3),
                0,
                0,
            ];
        }
    }
    NavTile::from_parts(parts).unwrap()
}

fn main() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile())).unwrap();
    let layer = NavLayer(0);
    let filter = QueryFilter::default().with_area_cost(AreaId(3), 4.0);
    let extents = Vec3::new(0.5, 1.0, 0.5);
    let at = |x, z| {
        let (poly, pos) = mesh
            .nearest_poly(layer, wp(x, z), extents, &filter)
            .unwrap();
        (poly, pos)
    };
    let starts = [at(1.5, 1.5), at(5.5, 14.5), at(14.5, 9.5)];
    let mut polys: Vec<PolyRef> = starts.iter().map(|(p, _)| *p).collect();
    polys.sort_unstable();
    let goals = [wp(14.5, 1.5), wp(0.5, 14.5), wp(6.5, 6.5)];
    let query = |goal| FlowFieldQuery {
        filter,
        extents,
        ..FlowFieldQuery::new(layer, goal)
    };
    let mut field = FlowField::new(&mesh, &query(goals[0])).unwrap();
    let (mut allocs, mut frees) = (0, 0);
    for round in 0..20 {
        // The first rounds are warm-up; the rest are counted.
        let before = GLOBAL.report();
        for goal in goals {
            field.reset(&mesh, &query(goal)).unwrap();
            while !field.has_reached(&polys) {
                assert!(field.reach(&mesh, &polys, 16) > 0);
            }
            for (poly, pos) in starts {
                assert!(field.cost_from(&mesh, poly, pos).unwrap() > 1.0);
            }
            // The room behind the walls is never reached, and off the mesh is refused.
            field.step(&mesh, usize::MAX);
            assert!(field.is_complete());
        }
        assert!(field.reset(&mesh, &query(wp(40.0, 40.0))).is_err());
        let after = GLOBAL.report();
        if round >= 2 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
    }
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "a warmed flow field allocated or freed"
    );
    println!("flow_alloc: ok, 54 warmed refreshes, no allocations");
}
