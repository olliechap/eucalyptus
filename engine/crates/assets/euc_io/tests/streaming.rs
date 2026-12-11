//! Level streaming by distance, screen size and the renderer's feedback (IO-06). Every test
//! runs on an inline IO service over memory mounts, so a read is served on this thread when
//! the streamer asks for it and nothing depends on timing.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_io::streaming::{levels_for, texel_sizes};
use euc_io::{
    Io, IoConfig, IoError, LevelEvent, LevelStreamer, MemoryMount, MountSource, ResidencyManager,
    StreamCategory, StreamSettings, StreamSource, StreamView, StreamedAsset, Vfs,
};
use euc_memory::PressureLevel;

/// One metre covers 1000 / d pixels: a 1000-pixel target with tan(fov / 2) = 0.5.
fn view() -> StreamView {
    StreamView {
        height_px: 1000.0,
        fov_y: 2.0 * 0.5f32.atan(),
    }
}

/// A texel of 1, 0.5, 0.25 and 0.125 m: one level at 1000 m and beyond, two from 500 m,
/// three from 250 m, four inside 125 m.
const DETAIL: [f32; 4] = [1.0, 0.5, 0.25, 0.125];
const SIZES: [usize; 4] = [100, 400, 1600, 6400];

fn level_bytes(id: AssetId, level: usize) -> Vec<u8> {
    (0..SIZES[level])
        .map(|i| (i as u128 * 31 + id.0 * 7 + level as u128) as u8)
        .collect()
}

fn mount(ids: &[AssetId]) -> MemoryMount {
    let mount = MemoryMount::new("levels");
    for id in ids {
        for level in 0..4 {
            mount.insert_asset(*id, level as u8, level_bytes(*id, level));
        }
    }
    mount
}

fn io_over(source: impl MountSource + 'static, texture_budget: u64) -> Io {
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(source), euc_io::priority::BASE);
    let mut budgets = [1 << 30; 7];
    budgets[StreamCategory::Textures as usize] = texture_budget;
    Io::inline(
        vfs,
        Arc::new(ResidencyManager::new(budgets)),
        IoConfig::default(),
    )
}

fn asset(id: AssetId, x: f64) -> StreamedAsset {
    StreamedAsset {
        id,
        category: StreamCategory::Textures,
        center: [x, 0.0, 0.0],
        radius: 0.0,
        detail_m: DETAIL.to_vec(),
    }
}

fn streamer() -> LevelStreamer {
    let mut streamer = LevelStreamer::new(StreamSettings {
        lookahead_ms: 0,
        ..StreamSettings::default()
    });
    streamer.set_view(view());
    streamer
}

fn at(streamer: &mut LevelStreamer, x: f64) {
    streamer.set_sources(&[StreamSource::at([x, 0.0, 0.0])]);
}

/// The events of one tick, as `(id, "ready" | "dropped", level)`.
fn step(streamer: &mut LevelStreamer, io: &Io) -> Vec<(u128, &'static str, u8)> {
    streamer.tick(io);
    streamer
        .drain_events()
        .into_iter()
        .map(|event| match event {
            LevelEvent::Ready { id, level, bytes } => {
                assert_eq!(bytes, level_bytes(id, level as usize), "{id} level {level}");
                (id.0, "ready", level)
            }
            LevelEvent::Dropped { id, level } => (id.0, "dropped", level),
            LevelEvent::Failed { id, level, error } => panic!("{id} level {level}: {error}"),
        })
        .collect()
}

fn texture_use(io: &Io) -> u64 {
    io.residency().usage()[StreamCategory::Textures as usize].used
}

fn resident_bytes(levels: u8) -> u64 {
    SIZES[..usize::from(levels)].iter().sum::<usize>() as u64
}

const A: AssetId = AssetId(1);
const B: AssetId = AssetId(2);

#[test]
fn levels_follow_screen_size() {
    let ppm = |d: f32| view().pixels_per_metre(d);
    assert_eq!(levels_for(&DETAIL, ppm(2000.0), 1.0), 1);
    assert_eq!(levels_for(&DETAIL, ppm(1000.0), 1.0), 1);
    assert_eq!(levels_for(&DETAIL, ppm(999.0), 1.0), 2);
    assert_eq!(levels_for(&DETAIL, ppm(300.0), 1.0), 3);
    assert_eq!(levels_for(&DETAIL, ppm(100.0), 1.0), 4);
    assert_eq!(levels_for(&DETAIL, ppm(0.0), 1.0), 4, "inside the bounds");
    // Half a pixel a texel loads one level sooner; four pixels, two levels later.
    assert_eq!(levels_for(&DETAIL, ppm(300.0), 0.5), 4);
    assert_eq!(levels_for(&DETAIL, ppm(300.0), 4.0), 1);
    assert_eq!(texel_sizes(64.0, &[128, 256, 512]), [0.5, 0.25, 0.125]);
}

#[test]
fn levels_stream_in_coarse_first_and_out_by_distance() {
    let io = io_over(mount(&[A]), 1 << 30);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    // Far away: the mip tail alone.
    at(&mut streamer, 2000.0);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 0)]);
    assert_eq!(texture_use(&io), resident_bytes(1));
    // Closer: the next two levels, in order.
    at(&mut streamer, 300.0);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 1), (1, "ready", 2)]);
    at(&mut streamer, 50.0);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 3)]);
    assert_eq!(texture_use(&io), resident_bytes(4));
    let state = streamer.level_state(A).unwrap();
    assert_eq!((state.levels, state.resident, state.wanted), (4, 4, 4));
    // Leaving: everything above the tail goes at once, and residency forgets it.
    at(&mut streamer, 5000.0);
    assert_eq!(step(&mut streamer, &io), [(1, "dropped", 1)]);
    assert_eq!(texture_use(&io), resident_bytes(1));
    assert_eq!(step(&mut streamer, &io), []);
    // Removing the asset drops the tail too.
    assert!(streamer.remove(&io, A));
    assert_eq!(
        streamer.drain_events(),
        [LevelEvent::Dropped { id: A, level: 0 }]
    );
    assert_eq!(texture_use(&io), 0);
    let stats = streamer.stats();
    assert_eq!((stats.ready, stats.dropped, stats.assets), (4, 2, 0));
}

#[test]
fn hysteresis_keeps_a_level_at_its_edge() {
    let io = io_over(mount(&[A]), 1 << 30);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    // Level 2 is needed inside 500 m.
    at(&mut streamer, 450.0);
    assert_eq!(
        step(&mut streamer, &io),
        [(1, "ready", 0), (1, "ready", 1), (1, "ready", 2)]
    );
    // Just past the edge it is not needed, but 25% of slack keeps it until 625 m.
    at(&mut streamer, 520.0);
    assert_eq!(step(&mut streamer, &io), []);
    assert_eq!(streamer.level_state(A).unwrap().wanted, 2);
    at(&mut streamer, 600.0);
    assert_eq!(step(&mut streamer, &io), []);
    at(&mut streamer, 700.0);
    assert_eq!(step(&mut streamer, &io), [(1, "dropped", 2)]);
    // No slack: it goes as soon as it is not needed.
    streamer.set_settings(StreamSettings {
        hysteresis_pct: 0,
        lookahead_ms: 0,
        ..StreamSettings::default()
    });
    at(&mut streamer, 450.0);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 2)]);
    at(&mut streamer, 520.0);
    assert_eq!(step(&mut streamer, &io), [(1, "dropped", 2)]);
}

#[test]
fn renderer_feedback_holds_levels_for_its_frames() {
    let io = io_over(mount(&[A]), 1 << 30);
    let mut streamer = LevelStreamer::new(StreamSettings {
        feedback_frames: 2,
        lookahead_ms: 0,
        ..StreamSettings::default()
    });
    streamer.set_view(view());
    streamer.add(&io, asset(A, 0.0)).unwrap();
    // No source at all: only level 0, until the renderer says it drew level 2.
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 0)]);
    streamer.report_feedback(A, 2);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 1), (1, "ready", 2)]);
    // A level past the last is the finest.
    streamer.report_feedback(A, 200);
    assert_eq!(step(&mut streamer, &io), [(1, "ready", 3)]);
    // The report holds for two more ticks, then the levels go.
    assert_eq!(step(&mut streamer, &io), []);
    assert_eq!(step(&mut streamer, &io), []);
    assert_eq!(step(&mut streamer, &io), [(1, "dropped", 1)]);
}

#[test]
fn lookahead_prefetches_where_the_source_is_heading() {
    let io = io_over(mount(&[A]), 1 << 30);
    let mut streamer = LevelStreamer::new(StreamSettings {
        lookahead_ms: 1000,
        ..StreamSettings::default()
    });
    streamer.set_view(view());
    streamer.add(&io, asset(A, 0.0)).unwrap();
    // 2 km out, closing at 1.7 km/s: in a second it will be 300 m away.
    streamer.set_sources(&[StreamSource {
        position: [2000.0, 0.0, 0.0],
        velocity: [-1700.0, 0.0, 0.0],
    }]);
    assert_eq!(
        step(&mut streamer, &io),
        [(1, "ready", 0), (1, "ready", 1), (1, "ready", 2)]
    );
    // Moving away instead: only the tail is needed.
    streamer.set_sources(&[StreamSource {
        position: [2000.0, 0.0, 0.0],
        velocity: [1700.0, 0.0, 0.0],
    }]);
    assert_eq!(step(&mut streamer, &io), [(1, "dropped", 1)]);
}

#[test]
fn a_full_budget_takes_the_farthest_assets_finest_levels() {
    // Room for both tails and one asset's full chain, not two.
    let budget = (2 * SIZES[0] + SIZES[1] + SIZES[2] + SIZES[3]) as u64;
    let io = io_over(mount(&[A, B]), budget);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    streamer.add(&io, asset(B, 10_000.0)).unwrap();
    // Beside B: it loads every level, A only its tail.
    at(&mut streamer, 10_050.0);
    let events = step(&mut streamer, &io);
    assert_eq!(
        events,
        [
            (1, "ready", 0),
            (2, "ready", 0),
            (2, "ready", 1),
            (2, "ready", 2),
            (2, "ready", 3)
        ]
    );
    assert!(texture_use(&io) <= budget);
    // Beside A now: B, farther, gives up its finest levels for A's. B would drop them anyway
    // by distance, so walk A's way in steps that keep B's levels wanted.
    at(&mut streamer, 5000.0);
    assert_eq!(step(&mut streamer, &io), [(2, "dropped", 1)]);
    streamer.add(&io, asset(B, 400.0)).unwrap();
    assert_eq!(
        step(&mut streamer, &io),
        [(2, "dropped", 0), (2, "ready", 0)]
    );
    at(&mut streamer, 290.0);
    // B (110 m) and A (290 m) both want three levels; B is nearer and loads first, A gets what
    // is left.
    let events = step(&mut streamer, &io);
    assert_eq!(events[..2], [(2, "ready", 1), (2, "ready", 2)]);
    assert!(texture_use(&io) <= budget, "{events:?}");
    // At A: A wants all four, B (400 m) keeps two with slack; A takes B's level 1 and loads.
    at(&mut streamer, 0.0);
    let events = step(&mut streamer, &io);
    assert!(events.contains(&(1, "ready", 3)), "{events:?}");
    assert!(events.contains(&(2, "dropped", 1)), "{events:?}");
    assert!(texture_use(&io) <= budget);
    assert!(streamer.stats().displaced >= 1);
    // Nothing ever takes a tail.
    assert_eq!(streamer.level_state(B).unwrap().resident, 1);
}

#[test]
fn memory_pressure_keeps_every_tail() {
    let io = io_over(mount(&[A, B]), 1 << 30);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    streamer.add(&io, asset(B, 100.0)).unwrap();
    at(&mut streamer, 50.0);
    assert_eq!(step(&mut streamer, &io).len(), 8);
    let freed = io.residency().on_memory_pressure(PressureLevel::Hard);
    assert_eq!(freed, 2 * (resident_bytes(4) - resident_bytes(1)));
    // The streamer hears of it and the consumer frees the levels; the tails stay.
    let mut events = step(&mut streamer, &io);
    events.sort();
    let dropped: Vec<_> = events
        .iter()
        .filter(|(_, what, _)| *what == "dropped")
        .collect();
    assert!(dropped.contains(&&(1, "dropped", 1)), "{events:?}");
    assert!(dropped.contains(&&(2, "dropped", 1)), "{events:?}");
    assert!(streamer.level_state(A).unwrap().resident >= 1);
    assert!(io.residency().is_resident(A) && io.residency().is_resident(B));
}

#[test]
fn farther_assets_score_lower_in_residency() {
    let io = io_over(mount(&[A, B]), 1 << 30);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    streamer.add(&io, asset(B, 3000.0)).unwrap();
    at(&mut streamer, 0.0);
    step(&mut streamer, &io);
    let residents = io.residency().residents(Some(StreamCategory::Textures), 10);
    let score = |id: AssetId| residents.iter().find(|r| r.id == id).unwrap().score;
    assert!(score(B) < score(A), "{residents:?}");
}

/// A mount whose level 2 of every asset cannot be read.
struct BrokenLevel(MemoryMount);

impl MountSource for BrokenLevel {
    fn name(&self) -> &str {
        "broken"
    }
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        self.0.read(path)
    }
    fn contains_asset(&self, id: AssetId) -> bool {
        self.0.contains_asset(id)
    }
    fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
        if level == 2 {
            return Some(Err(IoError::Corrupt {
                package: "broken".into(),
                block: 2,
            }));
        }
        self.0.read_asset(id, level)
    }
    fn asset_levels(&self, id: AssetId) -> Option<Vec<u64>> {
        self.0.asset_levels(id)
    }
}

#[test]
fn a_failed_level_stops_its_asset_there() {
    let io = io_over(BrokenLevel(mount(&[A])), 1 << 30);
    let mut streamer = streamer();
    streamer.add(&io, asset(A, 0.0)).unwrap();
    at(&mut streamer, 0.0);
    streamer.tick(&io);
    let events = streamer.drain_events();
    assert_eq!(events.len(), 3, "{events:?}");
    assert!(matches!(events[0], LevelEvent::Ready { level: 0, .. }));
    assert!(matches!(events[1], LevelEvent::Ready { level: 1, .. }));
    assert!(matches!(
        &events[2],
        LevelEvent::Failed {
            level: 2,
            error: IoError::Corrupt { .. },
            ..
        }
    ));
    // Level 3 was read but never handed over, and is not asked for again.
    assert_eq!(streamer.tick(&io), 0);
    assert_eq!(streamer.level_state(A).unwrap().wanted, 2);
    assert_eq!(texture_use(&io), resident_bytes(2));
    // Adding it again tries again.
    streamer.add(&io, asset(A, 0.0)).unwrap();
    streamer.tick(&io);
    assert_eq!(
        streamer.drain_events().len(),
        4,
        "dropped, then 0, 1 and failed 2"
    );
}

#[test]
fn an_asset_must_match_its_stored_levels() {
    let io = io_over(mount(&[A]), 1 << 30);
    let mut streamer = streamer();
    let mut three = asset(A, 0.0);
    three.detail_m.pop();
    let err = streamer.add(&io, three).unwrap_err().to_string();
    assert!(err.contains("3 levels of detail given, 4 stored"), "{err}");
    let err = streamer.add(&io, asset(B, 0.0)).unwrap_err().to_string();
    assert!(err.contains("no mount knows its levels"), "{err}");
    let mut bad = asset(A, 0.0);
    bad.detail_m[1] = f32::NAN;
    assert!(streamer.add(&io, bad).is_err());
    assert_eq!(streamer.stats().assets, 0);
}

#[test]
fn reads_in_flight_are_capped_most_urgent_first() {
    let ids: Vec<AssetId> = (1..=6).map(AssetId).collect();
    let io = io_over(mount(&ids), 1 << 30);
    let mut streamer = LevelStreamer::new(StreamSettings {
        max_requests: 2,
        lookahead_ms: 0,
        ..StreamSettings::default()
    });
    streamer.set_view(view());
    for (n, id) in ids.iter().enumerate() {
        streamer.add(&io, asset(*id, n as f64 * 1000.0)).unwrap();
    }
    // Paused, reads stay queued: two at a time, nearest first.
    io.pause();
    at(&mut streamer, 10_000.0);
    streamer.tick(&io);
    let in_flight: Vec<u128> = ids
        .iter()
        .filter(|id| streamer.level_state(**id).unwrap().in_flight > 0)
        .map(|id| id.0)
        .collect();
    assert_eq!(in_flight, [5, 6]);
    io.resume();
    let mut ready = 0;
    for _ in 0..4 {
        streamer.tick(&io);
        ready += streamer.drain_events().len();
    }
    assert_eq!(ready, 6, "every tail, two a tick");
}
