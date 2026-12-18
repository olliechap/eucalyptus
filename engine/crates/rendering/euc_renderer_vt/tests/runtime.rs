//! Runtime virtual textures and the stamp queue (REND-44), on the CPU: missing pages get slots
//! and go to their producer in the frame they are wanted, at most the per-frame cap; an
//! invalidated region is composed again in its own slots; stamps reach the producers whose
//! area they land on, and only a producer that takes them has pages go stale; pages a frame
//! never drew are taken back; and the decisions replay.

mod common;

use std::sync::{Arc, Mutex};

use common::{cook, unorm, ScriptedSource};
use euc_asset_db::AssetId;
use euc_io::IoPriority;
use euc_math::{DVec3, Vec2, Vec3, WorldPos};
use euc_renderer::RenderGraph;
use euc_renderer_vt::{
    pack_feedback, PageArrival, PageKey, PageSource, VirtualTextureDesc, VirtualTextureId,
    VirtualTextureSystem, VtCompose, VtComposeContext, VtHeader, VtPageFormat, VtPageProducer,
    VtPageRequest, VtPrefetch, VtRegion, VtSettings, VtStamp, VtWorldArea,
};

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    }
}

/// A page source with nothing in it: runtime textures never ask one.
#[derive(Default)]
struct NoSource {
    requested: Vec<PageKey>,
}

impl PageSource for NoSource {
    fn request(&mut self, key: PageKey, _: IoPriority, _: u32) {
        self.requested.push(key);
    }
    fn cancel(&mut self, _: PageKey) {}
    fn poll(&mut self, _: &mut Vec<PageArrival>) {}
}

/// What a producer was handed.
#[derive(Default)]
struct Log {
    stamps: Vec<VtStamp>,
}

/// A producer that takes stamps when `takes` is set and records them.
struct Recorder {
    log: Arc<Mutex<Log>>,
    takes: bool,
}

impl VtPageProducer for Recorder {
    fn compose_pages(&mut self, _: &[VtPageRequest], _: &mut RenderGraph, _: &VtComposeContext) {}

    fn accept_stamps(&mut self, stamps: &[VtStamp]) -> bool {
        if self.takes {
            self.log.lock().unwrap().stamps.extend_from_slice(stamps);
        }
        self.takes
    }
}

fn recorder(takes: bool) -> (Box<Recorder>, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    (
        Box::new(Recorder {
            log: log.clone(),
            takes,
        }),
        log,
    )
}

/// 1024 texels at 128 a page: mips 0 to 3, 64 + 16 + 4 + 1 pages.
fn desc() -> VirtualTextureDesc {
    VirtualTextureDesc::new(1024, 1024, VtPageFormat::Rgba8Unorm)
}

/// Feedback asking for every page of `mip`.
fn ask_all(id: VirtualTextureId, mip: u8) -> Vec<u32> {
    let pages = (1024 / 128) >> mip;
    let mut words = Vec::new();
    for y in 0..pages {
        for x in 0..pages {
            words.extend(pack_feedback(id, mip, x, y));
        }
    }
    words
}

/// A frame of the system with the producer's pages taken, as the feature does.
fn frame(system: &mut VirtualTextureSystem, frame: u64, words: &[u32]) -> Vec<VtPageRequest> {
    if !words.is_empty() {
        system.submit_feedback(frame, words);
    }
    let composed = system
        .update(frame, &mut NoSource::default())
        .composed
        .clone();
    // What `compose` does with a graph: the pages count as drawn.
    system.mark_composed();
    composed
}

#[test]
fn the_top_mip_is_composed_at_once_and_stays() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    assert!(system.is_runtime(id));
    let mut source = NoSource::default();
    let first = system.update(0, &mut source).composed.clone();
    assert_eq!(first.len(), 1);
    let top = first[0];
    assert_eq!(top.key, PageKey::new(id, 3, 0, 0));
    assert_eq!(top.why, VtCompose::Missing);
    // The table points at the slot in the same frame: the passes run before any material.
    let table = system.table(id).unwrap();
    assert_eq!(table.resolved_mip(3, 0, 0), 3);
    assert_eq!(system.slot(top.key), Some(top.slot));
    assert!(
        source.requested.is_empty(),
        "nothing is read for a runtime texture"
    );
    system.mark_composed();
    for f in 1..5 {
        assert!(frame(&mut system, f, &[]).is_empty());
    }
    assert_eq!(system.stats().composed_total, 1);
}

#[test]
fn block_formats_and_foreign_formats_are_refused() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Bc7Srgb);
    let (p, _) = recorder(false);
    let bc7 = VirtualTextureDesc::new(1024, 1024, VtPageFormat::Bc7Srgb);
    assert!(system.create_runtime(&bc7, p).is_err());
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Srgb);
    let (p, _) = recorder(false);
    assert!(
        system.create_runtime(&desc(), p).is_err(),
        "Rgba8Unorm in an sRGB atlas"
    );
}

#[test]
fn missing_pages_compose_coarse_first_up_to_the_cap() {
    let mut system = VirtualTextureSystem::new(
        VtSettings {
            max_composed_per_frame: 10,
            ..settings()
        },
        VtPageFormat::Rgba8Unorm,
    );
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    frame(&mut system, 0, &[]);
    // Every mip 0 page asked: 64 of them and their 20 missing ancestors.
    let words = ask_all(id, 0);
    let mut seen = Vec::new();
    for f in 1..20 {
        let composed = frame(&mut system, f, &words);
        assert!(composed.len() <= 10);
        // Coarse first: within a frame, mips never get finer then coarser again.
        assert!(composed.windows(2).all(|w| w[0].key.mip >= w[1].key.mip));
        seen.extend(composed);
        if seen.len() == 84 {
            break;
        }
    }
    assert_eq!(seen.len(), 84);
    assert!(seen.iter().all(|r| r.why == VtCompose::Missing));
    let mut keys: Vec<PageKey> = seen.iter().map(|r| r.key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 84, "each page composed once");
    // Every page sits where its request said, and the table points there.
    for r in &seen {
        assert_eq!(system.slot(r.key), Some(r.slot));
        let t = system.table(id).unwrap();
        assert_eq!(
            t.resolved_mip(r.key.mip, r.key.x.into(), r.key.y.into()),
            r.key.mip
        );
    }
    assert_eq!(
        system.stats().fallback[0],
        64,
        "every asked pixel samples its own mip"
    );
    assert!(frame(&mut system, 30, &words).is_empty());
}

#[test]
fn a_textures_own_cap_holds_below_the_renderers() {
    let mut system = VirtualTextureSystem::new(
        VtSettings {
            max_composed_per_frame: 10,
            ..settings()
        },
        VtPageFormat::Rgba8Unorm,
    );
    let (low, _) = recorder(false);
    let (high, _) = recorder(false);
    let low = system
        .create_runtime(&desc().with_compose_cap(3), low)
        .unwrap();
    let high = system
        .create_runtime(&desc().with_compose_cap(500), high)
        .unwrap();
    frame(&mut system, 0, &[]);
    let mut words = ask_all(low, 0);
    words.extend(ask_all(high, 0));
    let composed = frame(&mut system, 1, &words);
    let count = |id| composed.iter().filter(|r| r.key.vt == id).count();
    assert_eq!(count(low), 3, "its own cap");
    assert_eq!(count(high), 10, "the renderer's cap still applies");
}

#[test]
fn invalidate_composes_a_region_again_in_its_own_slots() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    let words = ask_all(id, 0);
    for f in 0..4 {
        frame(&mut system, f, &words);
    }
    assert_eq!(system.stats().resident, 85);
    let before: Vec<(PageKey, u16)> = (0..4u8)
        .flat_map(|mip| {
            let n = 8 >> mip;
            (0..n * n).map(move |i| PageKey::new(id, mip, i % n, i / n))
        })
        .map(|k| (k, system.slot(k).unwrap()))
        .collect();
    // The top-left quarter: 16 mip 0 pages, 4 of mip 1, 1 of mip 2 and the top.
    system.invalidate(id, VtRegion::new([0.0, 0.0], [0.49, 0.49]));
    let again = frame(&mut system, 4, &words);
    assert_eq!(again.len(), 16 + 4 + 1 + 1);
    assert!(again.iter().all(|r| r.why == VtCompose::Stale));
    // Coarse first.
    assert_eq!(again[0].key.mip, 3);
    for r in &again {
        let was = before.iter().find(|(k, _)| *k == r.key).unwrap().1;
        assert_eq!(r.slot, was, "a stale page is drawn in the slot it has");
    }
    // Nothing was evicted, nothing moved, and nothing more is stale.
    assert!(system.last_frame().evicted.is_empty());
    for (k, slot) in &before {
        assert_eq!(system.slot(*k), Some(*slot));
    }
    assert!(frame(&mut system, 5, &words).is_empty());
    assert_eq!(system.stats().recomposed_total, 22);
    // A cooked texture is not touched by invalidate.
    let cooked = cook(1024, 1024, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let cooked_id = system.add(&header).unwrap();
    system.invalidate(cooked_id, VtRegion::WHOLE);
    assert_eq!(system.stats().stale, 0);
}

#[test]
fn stale_pages_wait_behind_missing_ones_and_the_cap() {
    let mut system = VirtualTextureSystem::new(
        VtSettings {
            max_composed_per_frame: 8,
            ..settings()
        },
        VtPageFormat::Rgba8Unorm,
    );
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    let mip1 = ask_all(id, 1);
    for f in 0..6 {
        frame(&mut system, f, &mip1);
    }
    assert_eq!(system.stats().resident, 21);
    system.invalidate(id, VtRegion::WHOLE);
    // Now mip 0 is asked too: its 64 pages are missing and go before the 21 stale ones.
    let mip0 = ask_all(id, 0);
    let composed = frame(&mut system, 6, &mip0);
    assert_eq!(composed.len(), 8);
    assert!(composed.iter().all(|r| r.why == VtCompose::Missing));
    assert_eq!(system.stats().stale, 21);
    assert!(system.stats().compose_deferred > 0);
    let mut stale_seen = 0;
    for f in 7..40 {
        stale_seen += frame(&mut system, f, &mip0)
            .iter()
            .filter(|r| r.why == VtCompose::Stale)
            .count();
    }
    assert_eq!(stale_seen, 21);
    assert_eq!(system.stats().stale, 0);
}

#[test]
fn hints_compose_runtime_pages_ahead_of_feedback() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    let hint = system
        .prefetch(VtPrefetch {
            vt: id,
            region: VtRegion::WHOLE,
            mip: 0,
            due_frame: 5,
        })
        .unwrap();
    let mut n = 0;
    for f in 0..3 {
        n += frame(&mut system, f, &[]).len();
    }
    assert_eq!(n, 85);
    assert!(system.prefetch_status(hint).unwrap().ready());
}

fn stamp_at(x: f64, z: f64) -> VtStamp {
    VtStamp {
        decal: AssetId::NONE,
        pos: WorldPos(DVec3::new(x, 0.0, z)),
        normal: Vec3::Y,
        rotation: 0.0,
        size_m: Vec2::new(1.0, 2.0),
        seed: 7,
    }
}

#[test]
fn stamps_reach_the_textures_they_land_on_and_stale_their_pages() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    // Two textures side by side, 100 m each, and a third with no area.
    let area = |x: f64| VtWorldArea::new(WorldPos(DVec3::new(x, 0.0, 0.0)), [100.0, 100.0]);
    let (west, west_log) = recorder(true);
    let (east, east_log) = recorder(false);
    let (none, none_log) = recorder(true);
    let w = system
        .create_runtime(&desc().with_area(area(0.0)), west)
        .unwrap();
    let e = system
        .create_runtime(&desc().with_area(area(100.0)), east)
        .unwrap();
    let _ = system.create_runtime(&desc(), none).unwrap();
    let mut words = ask_all(w, 0);
    words.extend(ask_all(e, 0));
    for f in 0..4 {
        frame(&mut system, f, &words);
    }
    // One stamp in the west texture near (25, 25) m: mip 0 page (2, 2).
    system.stamp(stamp_at(25.0, 25.0));
    // One on the border: both textures' areas.
    system.stamp(stamp_at(100.0, 50.0));
    // One on no texture.
    system.stamp(stamp_at(-500.0, 50.0));
    let composed = frame(&mut system, 4, &words);
    assert_eq!(west_log.lock().unwrap().stamps.len(), 2);
    assert!(east_log.lock().unwrap().stamps.is_empty(), "east refuses");
    assert!(
        none_log.lock().unwrap().stamps.is_empty(),
        "no area, no stamps"
    );
    assert_eq!(system.stats().stamps_total, 3);
    assert_eq!(system.stats().stamps_taken_total, 2);
    // Only the west texture's pages went stale: the refusal changes nothing.
    assert!(!composed.is_empty());
    assert!(composed
        .iter()
        .all(|r| r.key.vt == w && r.why == VtCompose::Stale));
    let mip0: Vec<PageKey> = composed
        .iter()
        .filter(|r| r.key.mip == 0)
        .map(|r| r.key)
        .collect();
    assert!(mip0.contains(&PageKey::new(w, 0, 2, 2)));
    assert!(
        mip0.contains(&PageKey::new(w, 0, 7, 4)),
        "the border stamp's page"
    );
    assert!(!mip0.contains(&PageKey::new(w, 0, 5, 5)));
}

#[test]
fn pages_no_frame_drew_are_taken_back() {
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    let (producer, _) = recorder(false);
    let id = system.create_runtime(&desc(), producer).unwrap();
    let mut source = NoSource::default();
    // The top is handed out, but no view built the frame.
    let first = system.update(0, &mut source).composed.clone();
    assert_eq!(first.len(), 1);
    assert_eq!(system.pending_compose(), 1);
    // The next update takes it back and hands it out again: it was never drawn.
    let again = system.update(1, &mut source).composed.clone();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].why, VtCompose::Missing);
    assert_eq!(system.stats().compose_dropped_total, 1);
    system.mark_composed();
    // A stale page not drawn stays stale.
    system.invalidate(id, VtRegion::WHOLE);
    let stale = system.update(2, &mut source).composed.clone();
    assert_eq!(stale[0].why, VtCompose::Stale);
    let stale = system.update(3, &mut source).composed.clone();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].why, VtCompose::Stale);
    assert_eq!(system.slot(stale[0].key), Some(first[0].slot));
}

#[test]
fn runtime_and_cooked_textures_share_the_atlas() {
    let cooked = cook(1024, 1024, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Unorm);
    let cooked_id = system.add(&header).unwrap();
    let (producer, _) = recorder(false);
    let rt = system.create_runtime(&desc(), producer).unwrap();
    let mut source = ScriptedSource::new(1).with(cooked_id.0, cooked);
    let mut words = ask_all(cooked_id, 1);
    words.extend(ask_all(rt, 1));
    for f in 0..8 {
        source.frame = f;
        system.submit_feedback(f, &words);
        system.update(f, &mut source);
        system.mark_composed();
    }
    // The source was only asked for the cooked texture's pages.
    assert!(system.stats().requested_total >= 21);
    assert_eq!(system.stats().composed_total, 21);
    assert_eq!(system.stats().resident, 42);
    let mut slots: Vec<u16> = system
        .textures()
        .flat_map(|vt| {
            (1..4u8).flat_map(move |mip| {
                let n = 8 >> mip;
                (0..n * n).map(move |i| PageKey::new(vt, mip, i % n, i / n))
            })
        })
        .map(|k| system.slot(k).expect("resident"))
        .collect();
    slots.sort_unstable();
    slots.dedup();
    assert_eq!(slots.len(), 42, "no two pages share a slot");
    // Removing the runtime texture frees its slots.
    system.remove(rt);
    assert!(!system.is_runtime(rt));
}

fn run(seed_words: &[Vec<u32>]) -> (u64, Vec<Vec<VtPageRequest>>) {
    let mut system = VirtualTextureSystem::new(
        VtSettings {
            atlas_size: 1100, // 8 × 8 slots: evictions happen
            max_composed_per_frame: 6,
            ..settings()
        },
        VtPageFormat::Rgba8Unorm,
    );
    let (producer, _) = recorder(true);
    let area = VtWorldArea::new(WorldPos::ORIGIN, [64.0, 64.0]);
    let id = system
        .create_runtime(&desc().with_area(area), producer)
        .unwrap();
    let mut out = Vec::new();
    for (f, w) in seed_words.iter().enumerate() {
        let f = f as u64;
        if f % 5 == 3 {
            system.stamp(stamp_at(f as f64 * 3.0 % 64.0, 20.0));
        }
        if f % 7 == 2 {
            system.invalidate(id, VtRegion::around([0.3, 0.6], 0.1));
        }
        out.push(frame(&mut system, f, w));
    }
    (system.residency_hash(), out)
}

#[test]
fn runtime_decisions_replay() {
    let id = VirtualTextureId(0);
    let words: Vec<Vec<u32>> = (0..40u32)
        .map(|f| {
            let mut w = Vec::new();
            for i in 0..12u32 {
                let x = (f + i * 3) % 8;
                let y = (f / 2 + i) % 8;
                w.extend(pack_feedback(id, (i % 3) as u8, x >> (i % 3), y >> (i % 3)));
            }
            w
        })
        .collect();
    let a = run(&words);
    let b = run(&words);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    assert!(a.1.iter().map(Vec::len).sum::<usize>() > 40);
}
