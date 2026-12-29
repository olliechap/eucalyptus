//! A planner that has been used before allocates nothing while it searches, and looking for the
//! nearest lane never does (NAV-27).

use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::{
    ChunkLane, LaneChunk, LaneChunkKey, LaneCost, LaneGraph, LaneId, LaneKey, LaneKind,
    LaneKindMask, LanePlanner, LaneSettings,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Four lanes beside each other, 50 m a chunk.
fn road(chunks: u64) -> LaneGraph {
    let mut g = LaneGraph::new(LaneSettings::default());
    for k in 0..chunks {
        let s_m = k as f32 * 50.0;
        let lane = |lane: u8| ChunkLane {
            key: LaneKey {
                road: 1,
                lane,
                reverse: false,
            },
            kind: LaneKind::Car,
            width_m: 3.5,
            speed_limit_mps: 13.9,
            s_entry_m: s_m,
            s_exit_m: s_m + 50.0,
            points: [0.0, 25.0, 50.0]
                .map(|x| Vec3::new(x, 0.0, f32::from(lane) * 3.5))
                .to_vec(),
            left: lane.checked_sub(1).map(u16::from),
            right: (lane < 3).then_some(u16::from(lane) + 1),
        };
        let chunk = LaneChunk {
            key: LaneChunkKey(k),
            origin: WorldPos(DVec3::new(f64::from(s_m), 0.0, 0.0)),
            lanes: (0..4).map(lane).collect(),
            connectors: Vec::new(),
            junctions: Vec::new(),
        };
        g.insert_chunk(chunk).unwrap();
    }
    g
}

/// What `run` allocates and frees.
fn events(run: impl FnOnce()) -> (u64, u64) {
    let before = GLOBAL.report();
    run();
    let after = GLOBAL.report();
    (
        after.allocations - before.allocations,
        after.frees - before.frees,
    )
}

fn main() {
    let g = road(100);
    let lanes: Vec<LaneId> = g.lanes().map(|(id, _)| id).collect();
    let cost = LaneCost::default();
    let (from, to) = ((lanes[0], 5.0), (lanes[399], 30.0));
    let mut kept = LanePlanner::new();
    let whole = kept.route(&g, from, to, &cost).unwrap();
    // The way back leaves the lists as they are.
    assert!(kept.route(&g, to, from, &cost).is_err());

    let mut parts = 0;
    let mut route = None;
    let searching = events(|| {
        kept.begin(&g, from, to, &cost).unwrap();
        while parts < 100 && route.is_none() {
            route = kept.go_on(&g, &mut { 3 });
            parts += 1;
        }
    });
    assert!(parts == 100 && route.is_none());
    assert_eq!(searching, (0, 0), "a search allocated or freed");
    assert_eq!(kept.go_on(&g, &mut { u32::MAX }), Some(Ok(whole)));

    let mut near = None;
    let looking = events(|| {
        for x in 0..50 {
            let pos = WorldPos(DVec3::new(f64::from(x) * 97.0, 0.0, 4.0));
            near = g.nearest_lane(pos, Vec3::ZERO, LaneKindMask::ALL);
        }
    });
    assert!(near.is_some());
    assert_eq!(looking, (0, 0), "looking for a lane allocated or freed");
    println!("lane_alloc: ok, 100 parts of a search and 50 nearest lanes, no allocations");
}
