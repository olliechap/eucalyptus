//! TILE-11 and TILE-12: draw-in, ragged edges, chunk windows and streamed regions.

use euc_math::Vec2;

use crate::{EdgeNoise, ExploreMark, ExploreMask, StreamChanges, StreamedGrid};

#[test]
fn draw_in_rises_toward_the_target_at_its_rate() {
    let mut mask = ExploreMask::new(1.0, 8).unwrap();
    mask.set_draw_in(Some(255.0));
    let mark = mask.mark();
    assert!(mask.reveal_circle(Vec2::new(4.5, 4.5), 2.0, 0.0));
    // Nothing shows yet, but the target is set.
    assert_eq!(mask.value((4, 4)), 0);
    assert_eq!(mask.target((4, 4)), 255);
    let mark = {
        let _ = mark;
        mask.mark()
    };
    // 255 a second over 1/60 s ticks: 4.25 a tick, carried, so 60 ticks fill it exactly.
    let mut ticks = 0;
    while mask.value((4, 4)) < 255 {
        assert!(mask.advance(1.0 / 60.0));
        ticks += 1;
        assert!(ticks <= 61);
    }
    assert!((59..=61).contains(&ticks), "{ticks}");
    assert_eq!(mask.changed_since(mark).collect::<Vec<_>>(), vec![(0, 0)]);
    // Settled: advancing changes nothing more.
    assert!(!mask.advance(1.0 / 60.0));
    // Half a second shows half.
    let mut half = ExploreMask::new(1.0, 8).unwrap();
    half.set_draw_in(Some(255.0));
    half.reveal_circle(Vec2::new(4.5, 4.5), 2.0, 0.0);
    for _ in 0..30 {
        half.advance(1.0 / 60.0);
    }
    assert!(
        (126..=128).contains(&half.value((4, 4))),
        "{}",
        half.value((4, 4))
    );
    // Bad steps change nothing; with draw-in off, advance does nothing.
    assert!(!half.advance(f32::NAN));
    assert!(!half.advance(-1.0));
    let mut plain = ExploreMask::new(1.0, 8).unwrap();
    plain.reveal_circle(Vec2::new(4.5, 4.5), 2.0, 0.0);
    assert_eq!(plain.value((4, 4)), 255);
    assert!(!plain.advance(1.0));
}

#[test]
fn turning_draw_in_off_shows_every_target_and_snapshots_save_targets() {
    let mut mask = ExploreMask::new(1.0, 8).unwrap();
    mask.set_draw_in(Some(10.0));
    mask.reveal_circle(Vec2::new(4.5, 4.5), 2.0, 0.0);
    mask.advance(1.0);
    assert_eq!(mask.value((4, 4)), 10);
    let snap = mask.snapshot();
    let restored = ExploreMask::restore(&snap).unwrap();
    assert_eq!(restored.value((4, 4)), 255);
    mask.set_draw_in(None);
    assert_eq!(mask.value((4, 4)), 255);
    assert_eq!(mask.draw_in(), None);
    // A bad rate is off.
    mask.set_draw_in(Some(f32::INFINITY));
    assert_eq!(mask.draw_in(), None);
}

#[test]
fn edge_noise_makes_a_ragged_but_repeatable_rim() {
    let ring = |noise: Option<EdgeNoise>| {
        let mut mask = ExploreMask::new(0.25, 64).unwrap();
        mask.set_edge_noise(noise);
        mask.reveal_circle(Vec2::new(8.0, 8.0), 5.0, 1.0);
        let mut rim = Vec::new();
        for i in 0..64 {
            rim.push(mask.value((i, 32)));
        }
        rim
    };
    let clean = ring(None);
    let noise = EdgeNoise {
        amplitude: 0.75,
        scale: 1.5,
        seed: 7,
    };
    let ragged = ring(Some(noise));
    assert_ne!(clean, ragged);
    assert_eq!(ragged, ring(Some(noise)));
    // The middle stays fully seen; far ground stays unseen.
    assert_eq!(ragged[32], 255);
    assert_eq!(ragged[0], 0);
    // An amplitude that is not positive clears the noise.
    assert_eq!(
        ring(Some(EdgeNoise {
            amplitude: 0.0,
            ..noise
        })),
        clean
    );
}

#[test]
fn chunks_leave_and_come_back_without_losing_reveals() {
    let mut mask = ExploreMask::new(1.0, 4).unwrap();
    mask.reveal_circle(Vec2::new(1.5, 1.5), 1.0, 0.0);
    let saved = mask.take_chunk((0, 0)).unwrap();
    assert_eq!(mask.value((1, 1)), 0);
    assert!(mask.take_chunk((0, 0)).is_none());
    // A reveal elsewhere in the chunk while it was away is kept when it comes back.
    mask.reveal_circle(Vec2::new(3.5, 3.5), 0.5, 0.0);
    let mark = ExploreMark::START;
    mask.insert_chunk((0, 0), &saved).unwrap();
    assert_eq!(mask.value((1, 1)), 255);
    assert_eq!(mask.value((3, 3)), 255);
    assert_eq!(mask.changed_since(mark).collect::<Vec<_>>(), vec![(0, 0)]);
    assert!(mask.insert_chunk((5, 5), &[0; 3]).is_err());
}

#[test]
fn streamed_regions_load_nearest_first_and_unload_past_the_gap() {
    let mut grid = StreamedGrid::new(16.0, 20.0, 40.0).unwrap();
    let mut changes = StreamChanges::default();
    grid.update(Vec2::new(8.0, 8.0), &mut changes);
    // The home region first, then the ring by distance, ties in key order.
    assert_eq!(changes.load[0], (0, 0));
    assert_eq!(&changes.load[1..5], &[(-1, 0), (0, -1), (0, 1), (1, 0)]);
    assert!(changes.unload.is_empty());
    let first = changes.load.len();
    assert!(changes.load.iter().all(|&k| grid.is_loaded(k)));
    // The same centre again changes nothing.
    grid.update(Vec2::new(8.0, 8.0), &mut changes);
    assert!(changes.is_empty());
    // A short step inside the gap loads new regions ahead but unloads nothing behind.
    grid.update(Vec2::new(30.0, 8.0), &mut changes);
    assert!(!changes.load.is_empty());
    assert!(changes.unload.is_empty());
    let before = grid.loaded().count();
    assert!(before > first);
    // Far away: everything old goes, in key order.
    grid.update(Vec2::new(500.0, 8.0), &mut changes);
    assert_eq!(changes.unload.len(), before);
    let mut sorted = changes.unload.clone();
    sorted.sort();
    assert_eq!(sorted, changes.unload);
    assert!(changes.unload.iter().all(|&k| !grid.is_loaded(k)));
    // Forgetting a region lists it to load again.
    assert!(grid.forget(grid.region_at(Vec2::new(500.0, 8.0))));
    grid.update(Vec2::new(500.0, 8.0), &mut changes);
    assert_eq!(changes.load, vec![(31, 0)]);
    // A centre that is not finite changes nothing.
    grid.update(Vec2::new(f32::NAN, 0.0), &mut changes);
    assert!(changes.is_empty());
}

#[test]
fn streamed_grid_rejects_bad_layouts() {
    assert!(StreamedGrid::new(0.0, 1.0, 2.0).is_err());
    assert!(StreamedGrid::new(16.0, 20.0, 10.0).is_err());
    assert!(StreamedGrid::new(16.0, f32::NAN, 10.0).is_err());
    assert!(StreamedGrid::new(1.0, 1.0, 1e9).is_err());
}
