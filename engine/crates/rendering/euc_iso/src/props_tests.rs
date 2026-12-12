//! ISO-41: props by chunk for a scenery source that grows.

use euc_math::{Vec2, Vec3};

use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{hash, RED};
use crate::tests::STRICT;
use crate::{
    ChunkCache, ChunkKey, ChunkProps, Draw, IsoCamera, IsoFrame, IsoProjection, Paint, Prim,
};

/// A prop: a post at a ground point.
fn post(at: Vec2) -> Draw<'static> {
    Draw::new(
        Prim::Cylinder {
            base: Vec3::new(at.x, at.y, 0.0),
            radius: 0.3,
            height: 1.5,
        },
        Paint::Flat(RED),
    )
}

#[test]
fn props_are_listed_by_chunk_and_leave_with_their_region() {
    let mut props = ChunkProps::new(CHUNK);
    assert!(props.is_empty());
    // Region (0, 0) has a prop drawn just past its edge, in the next chunk east.
    assert_eq!(
        props.add((0, 0), Vec2::new(1.0, 1.0), "a"),
        ChunkKey { x: 0, y: 0 }
    );
    assert_eq!(
        props.add((0, 0), Vec2::new(4.5, 1.0), "past"),
        ChunkKey { x: 1, y: 0 }
    );
    assert_eq!(
        props.add((1, 0), Vec2::new(5.0, 2.0), "b"),
        ChunkKey { x: 1, y: 0 }
    );
    assert_eq!(
        props.add((0, 0), Vec2::new(-0.5, 1.0), "west"),
        ChunkKey { x: -1, y: 0 }
    );
    assert_eq!(props.len(), 4);
    assert_eq!(
        props.take_changed(),
        vec![
            ChunkKey { x: -1, y: 0 },
            ChunkKey { x: 0, y: 0 },
            ChunkKey { x: 1, y: 0 }
        ]
    );
    assert!(props.take_changed().is_empty());
    // A chunk lists its props in the order they came, whichever region owns them.
    let east = ChunkKey { x: 1, y: 0 };
    assert_eq!(
        props.in_chunk(east).copied().collect::<Vec<_>>(),
        ["past", "b"]
    );
    assert_eq!(
        props.in_chunk_with_region(east).collect::<Vec<_>>(),
        [((0, 0), &"past"), ((1, 0), &"b")]
    );
    // Dropping region (0, 0) takes its props from every chunk they were in, and marks them.
    assert_eq!(props.remove_region((0, 0)), 3);
    assert_eq!(props.remove_region((0, 0)), 0);
    assert!(!props.has_region((0, 0)) && props.has_region((1, 0)));
    assert_eq!(props.in_chunk(east).copied().collect::<Vec<_>>(), ["b"]);
    assert_eq!(props.in_chunk(ChunkKey { x: 0, y: 0 }).count(), 0);
    assert_eq!(props.len(), 1);
    assert_eq!(props.take_changed().len(), 3);
    // A bad size counts as 1 m, as the cache counts it.
    assert_eq!(ChunkProps::<()>::new(f32::NAN).chunk_size(), 1.0);
}

#[test]
fn props_added_after_a_bake_are_baked_and_dropped_ones_go() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let iso = IsoProjection::dimetric_2to1(12.0);
    let cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let proj = cam.view_projection();
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    let mut props: ChunkProps<Vec2> = ChunkProps::for_cache(&cache);
    let frame = |cache: &mut ChunkCache, props: &ChunkProps<Vec2>| {
        cache.update(&proj, VIEW, 0, |k, out| {
            out.extend(props.in_chunk(k).map(|&at| post(at)))
        });
        let mut f = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut f, &proj);
        hash(&f)
    };
    let empty = frame(&mut cache, &props);
    // The camera looks at the origin: a region laid out there after the bake.
    let key = props.add((0, 0), Vec2::new(0.5, 0.5), Vec2::new(0.5, 0.5));
    assert!(cache.is_baked(key));
    // Without invalidating, the cache still shows the old bake.
    assert_eq!(frame(&mut cache, &props), empty);
    assert_eq!(props.invalidate_changed(&mut cache), 1);
    assert!(!cache.is_baked(key));
    let with_post = frame(&mut cache, &props);
    assert_ne!(with_post, empty);
    // The same as a fresh cache that saw the prop from the start.
    let mut fresh = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    assert_eq!(frame(&mut fresh, &props), with_post);
    // Dropping the region and invalidating shows the empty ground again.
    props.remove_region((0, 0));
    props.invalidate_changed(&mut cache);
    assert_eq!(frame(&mut cache, &props), empty);
}
