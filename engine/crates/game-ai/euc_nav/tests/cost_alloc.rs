//! A warmed `PathCostQuery::run` allocates and frees nothing, whether it finds a cost, stops at
//! a limit or fails, so behaviour's position queries can ask many short questions a tick
//! (NAV-12).

use std::sync::Arc;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::{
    AgentProfile, AreaId, NavLayer, NavMesh, NavPoly, NavTile, NavTileKey, PathCostLimits,
    PathCostQuery, QueryFilter, TileParts,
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
    let no_limit = PathCostLimits {
        max_nodes: usize::MAX,
        max_cost: f32::INFINITY,
    };
    let few_nodes = PathCostLimits {
        max_nodes: 6,
        ..no_limit
    };
    let low_cost = PathCostLimits {
        max_cost: 3.0,
        ..no_limit
    };
    // Around the wall, across the costly band, to a point off the mesh, from a point off the
    // mesh, into the room nothing reaches, and a start on its own goal.
    let questions = [
        (wp(1.5, 1.5), wp(14.5, 1.5), no_limit),
        (wp(14.5, 9.5), wp(0.5, 14.5), no_limit),
        (wp(1.5, 1.5), wp(14.5, 1.5), few_nodes),
        (wp(1.5, 1.5), wp(14.5, 1.5), low_cost),
        (wp(1.5, 1.5), wp(40.0, 40.0), no_limit),
        (wp(-40.0, 1.5), wp(1.5, 1.5), no_limit),
        (wp(1.5, 1.5), wp(14.5, 14.5), no_limit),
        (wp(5.5, 5.5), wp(5.5, 5.5), no_limit),
    ];
    let mut query = PathCostQuery::new();
    let mut outcomes = [0usize; 4];
    let (mut allocs, mut frees) = (0, 0);
    for round in 0..20 {
        // The first rounds are warm-up; the rest are counted.
        let before = GLOBAL.report();
        for (from, to, limits) in questions {
            let got = query.run(&mesh, layer, from, to, extents, &filter, limits);
            let kind = match got.cost {
                Ok(_) => 0,
                Err(euc_nav::PathCostStop::NodeLimit) => 1,
                Err(euc_nav::PathCostStop::CostLimit) => 2,
                Err(euc_nav::PathCostStop::Failed(_)) => 3,
            };
            outcomes[kind] += 1;
        }
        let after = GLOBAL.report();
        if round >= 2 {
            allocs += after.allocations - before.allocations;
            frees += after.frees - before.frees;
        }
    }
    assert_eq!(
        outcomes,
        [60, 20, 20, 60],
        "costs found, node limits, cost limits and failures over 20 rounds"
    );
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "a warmed PathCostQuery::run allocated or freed"
    );
    println!("cost_alloc: ok, 144 warmed queries, no allocations");
}
