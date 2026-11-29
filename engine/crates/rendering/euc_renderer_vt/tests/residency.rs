//! Residency (REND-04): misses sample the nearest resident mip with no stall, the page table
//! follows arrivals and evictions, caps hold, and decisions replay for a fixed feedback stream.

mod common;

use common::{ask_mip, cook, reference_mips, unorm, ScriptedSource};
use euc_io::IoPriority;
use euc_renderer_vt::twin::{bilinear_with, decode, sample_lod, sample_mip, CpuAtlas};
use euc_renderer_vt::{
    pack_feedback, PageKey, TableEntry, VirtualTextureId, VirtualTextureSystem, VtHeader,
    VtPageFormat, VtSettings, STALE_FRAMES,
};

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    }
}

fn system_with(cooked: &[u8], settings: VtSettings) -> (VirtualTextureSystem, VirtualTextureId) {
    let header = VtHeader::decode(cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    (system, id)
}

/// A bilinear sample of a reference mip at `uv`, clamped at its edges.
fn reference(mips: &[(u32, u32, Vec<u8>)], uv: [f32; 2], mip: u8) -> [f32; 4] {
    let (w, h, img) = &mips[usize::from(mip)];
    let (w, h) = (*w, *h);
    let uv = [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)];
    bilinear_with(uv[0] * w as f32, uv[1] * h as f32, |x, y| {
        let x = x.clamp(0, i64::from(w) - 1) as u32;
        let y = y.clamp(0, i64::from(h) - 1) as u32;
        decode(
            VtPageFormat::Rgba8Unorm,
            &img[((y * w + x) * 4) as usize..][..4],
        )
    })
}

fn close(a: [f32; 4], b: [f32; 4], tolerance: f32) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
}

/// Sample points spread over the texture, edges included.
fn points() -> Vec<[f32; 2]> {
    let mut out = Vec::new();
    for j in 0..=12 {
        for i in 0..=12 {
            out.push([
                i as f32 / 12.0 * 1.02 - 0.01,
                j as f32 / 12.0 * 0.97 + 0.013,
            ]);
        }
    }
    out
}

#[test]
fn a_missing_page_samples_its_nearest_resident_mip() {
    let cooked = cook(1024, 1024, &unorm());
    let mips = reference_mips(&cooked);
    let (mut system, id) = system_with(&cooked, settings());
    let layout = system.layout(id).unwrap();
    let mut atlas = CpuAtlas::new(system.settings(), VtPageFormat::Rgba8Unorm);
    let mut source = ScriptedSource::new(3).with(0, cooked.clone());
    let fallback = decode(
        VtPageFormat::Rgba8Unorm,
        &system.header(id).unwrap().fallback,
    );
    let mut previous_mips: Vec<u8> = Vec::new();
    for frame in 0..40u64 {
        source.frame = frame;
        // The camera asks for mip 0 everywhere from the start.
        system.submit_feedback(frame, &ask_mip(&layout, 0, 0));
        let update = system.update(frame, &mut source).clone();
        atlas.apply(&update);
        let table = system.table(id).unwrap();
        let mut now_mips = Vec::new();
        for uv in points() {
            let px = ((uv[0].clamp(0.0, 1.0) * 1024.0 / 128.0) as u32).min(7);
            let py = ((uv[1].clamp(0.0, 1.0) * 1024.0 / 128.0) as u32).min(7);
            let got = sample_mip(&system, &atlas, id, uv, 0);
            match table.entry(0, px, py) {
                // Nothing resident yet: the fallback colour, never black.
                None => assert_eq!(got, fallback, "frame {frame}"),
                Some(TableEntry { mip, .. }) => {
                    let want = reference(&mips, uv, mip);
                    assert!(
                        close(got, want, 1e-3),
                        "frame {frame} uv {uv:?}: {got:?} is not mip {mip}'s {want:?}"
                    );
                    now_mips.push(mip);
                }
            }
        }
        // Between frames a point only ever gets finer, never pops coarser.
        if previous_mips.len() == now_mips.len() {
            for (before, after) in previous_mips.iter().zip(&now_mips) {
                assert!(
                    after <= before,
                    "frame {frame} went from mip {before} to {after}"
                );
            }
        }
        previous_mips = now_mips;
    }
    // In the end every point samples mip 0, and trilinear blends mips 0 and 1 exactly.
    assert_eq!(system.stats().worst_fallback(), 0);
    for uv in points() {
        let t = sample_lod(&system, &atlas, id, uv, 0.25);
        let a = reference(&mips, uv, 0);
        let b = reference(&mips, uv, 1);
        let want = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * 0.25);
        assert!(close(t, want, 1e-3), "{uv:?}: {t:?} vs {want:?}");
    }
}

#[test]
fn the_page_table_points_at_ancestors_until_pages_arrive() {
    let cooked = cook(512, 512, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(1).with(0, cooked);
    // Frame 0 asks for the top page; it lands in frame 1.
    system.update(0, &mut source);
    assert_eq!(system.table(id).unwrap().entry(0, 3, 3), None);
    assert_eq!(
        source.asked,
        vec![(PageKey::new(id, 2, 0, 0), IoPriority::Critical, 8)]
    );
    source.frame = 1;
    system.submit_feedback(1, &pack_feedback(id, 0, 3, 3));
    system.update(1, &mut source);
    let top = system.slot(PageKey::new(id, 2, 0, 0)).unwrap();
    assert_eq!(
        system.table(id).unwrap().entry(0, 3, 3),
        Some(TableEntry { slot: top, mip: 2 })
    );
    // The chain is asked for, coarse first: the parent, then the page; both are near mips.
    let asked: Vec<PageKey> = source.asked[1..].iter().map(|a| a.0).collect();
    assert_eq!(
        asked,
        vec![PageKey::new(id, 1, 1, 1), PageKey::new(id, 0, 3, 3)]
    );
    assert_eq!(source.asked[1].1, IoPriority::Visible);
    assert_eq!(source.asked[2].1, IoPriority::Visible);
    assert_eq!(source.asked[2].2, 2);
    source.frame = 2;
    system.update(2, &mut source);
    let own = system.slot(PageKey::new(id, 0, 3, 3)).unwrap();
    let table = system.table(id).unwrap();
    assert_eq!(table.entry(0, 3, 3), Some(TableEntry { slot: own, mip: 0 }));
    let parent = system.slot(PageKey::new(id, 1, 1, 1)).unwrap();
    assert_eq!(
        table.entry(0, 2, 2),
        Some(TableEntry {
            slot: parent,
            mip: 1
        })
    );
    assert_eq!(table.entry(0, 0, 0), Some(TableEntry { slot: top, mip: 2 }));
    assert_eq!(layout.mips(), 3);
    // Uploads carry the table rows that changed.
    assert!(!system.last_frame().tables.is_empty());
}

#[test]
fn lru_evicts_the_oldest_page_no_frame_used() {
    // An atlas of 2048 holds 15 x 15 = 225 slots; a 4096 texture has 1024 mip 0 pages.
    let cooked = cook(4096, 4096, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    assert_eq!(system.settings().slots(), 225);
    let mut source = ScriptedSource::new(0).with(0, cooked);
    let ask = |x0: u32| -> Vec<u32> {
        let mut words = Vec::new();
        for y in 0..10 {
            for x in x0..x0 + 10 {
                words.extend(pack_feedback(id, 0, x, y));
            }
        }
        words
    };
    let mut frame = 0;
    // Fill with a 10x10 block, then move the block across; old pages go first.
    for x0 in [0, 10, 20] {
        for _ in 0..8 {
            source.frame = frame;
            system.submit_feedback(frame, &ask(x0));
            system.update(frame, &mut source);
            frame += 1;
        }
    }
    let stats = system.stats();
    assert!(stats.evicted_total > 0, "{stats:?}");
    assert_eq!(stats.atlas_full_total, 0);
    // The block now asked for is resident; the first block's pages were evicted, the top
    // mip was not.
    for y in 0..10 {
        for x in 20..30 {
            assert!(system.slot(PageKey::new(id, 0, x, y)).is_some());
        }
    }
    let first_left = (0..10)
        .flat_map(|y| (0..10).map(move |x| (x, y)))
        .filter(|&(x, y)| system.slot(PageKey::new(id, 0, x, y)).is_some())
        .count();
    assert!(
        first_left < 100,
        "{first_left} of the first block are still resident"
    );
    assert!(system.slot(PageKey::new(id, 5, 0, 0)).is_some());
    // Every evicted page's table entry points at an ancestor.
    let table = system.table(id).unwrap();
    for key in &system.last_frame().evicted {
        let e = table.entry(key.mip, key.x.into(), key.y.into()).unwrap();
        assert!(e.mip > key.mip);
    }
}

#[test]
fn when_every_slot_is_in_use_this_frame_arrivals_wait() {
    let cooked = cook(4096, 4096, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let mut source = ScriptedSource::new(0).with(0, cooked);
    // Ask for 1024 pages at once, every frame: only 225 slots, all touched each frame.
    let layout = system.layout(id).unwrap();
    for frame in 0..80 {
        source.frame = frame;
        system.submit_feedback(frame, &ask_mip(&layout, 0, 0));
        system.update(frame, &mut source);
    }
    let stats = system.stats();
    assert!(stats.atlas_full_total > 0, "{stats:?}");
    assert!(stats.resident <= 225);
    // The pinned top mip is never the one to go.
    assert!(system.slot(PageKey::new(id, 5, 0, 0)).is_some());
}

#[test]
fn uploads_per_frame_are_capped() {
    let cooked = cook(2048, 2048, &unorm());
    let settings = VtSettings {
        max_uploads_per_frame: 5,
        max_requests_in_flight: 200,
        ..settings()
    };
    let (mut system, id) = system_with(&cooked, settings);
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(0).with(0, cooked);
    for frame in 0..6 {
        source.frame = frame;
        system.submit_feedback(frame, &ask_mip(&layout, 0, 0));
        let update = system.update(frame, &mut source);
        assert!(update.uploads.len() <= 5);
    }
    assert!(system.stats().waiting > 0);
    assert_eq!(system.stats().uploaded_total, 30);
}

#[test]
fn requests_in_flight_are_capped_and_stale_ones_cancelled() {
    let cooked = cook(2048, 2048, &unorm());
    let settings = VtSettings {
        max_requests_in_flight: 10,
        ..settings()
    };
    let (mut system, id) = system_with(&cooked, settings);
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(1000).with(0, cooked);
    source.frame = 0;
    system.submit_feedback(0, &ask_mip(&layout, 0, 0));
    system.update(0, &mut source);
    assert_eq!(system.stats().in_flight, 10);
    // Nothing asks again; past the stale limit every read but the top mip's is cancelled.
    for frame in 1..=STALE_FRAMES + 1 {
        source.frame = frame;
        system.update(frame, &mut source);
    }
    // Coarse first: the top page, the 4 of mip 3 and 5 of mip 2 were asked for.
    assert_eq!(source.cancelled.len(), 9);
    assert!(source.cancelled.iter().all(|k| k.mip == 3 || k.mip == 2));
    assert_eq!(system.stats().in_flight, 1);
}

#[test]
fn a_failed_read_is_asked_for_again_later() {
    let cooked = cook(512, 512, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let mut source = ScriptedSource::new(0).with(0, cooked);
    let key = PageKey::new(id, 0, 1, 1);
    source.fail.push(key);
    for frame in 0..5 {
        source.frame = frame;
        system.submit_feedback(frame, &pack_feedback(id, 0, 1, 1));
        system.update(frame, &mut source);
    }
    assert_eq!(system.stats().failed_total, 1);
    assert_eq!(source.asked.iter().filter(|a| a.0 == key).count(), 1);
    source.fail.clear();
    for frame in 5..70 {
        source.frame = frame;
        system.submit_feedback(frame, &pack_feedback(id, 0, 1, 1));
        system.update(frame, &mut source);
    }
    assert_eq!(source.asked.iter().filter(|a| a.0 == key).count(), 2);
    assert!(system.slot(key).is_some());
}

#[test]
fn nothing_blocks_when_no_page_arrives() {
    let cooked = cook(1024, 1024, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(0).with(0, cooked);
    source.hold = true;
    for frame in 0..100 {
        source.frame = frame;
        system.submit_feedback(frame, &ask_mip(&layout, 0, 0));
        let update = system.update(frame, &mut source);
        assert!(update.uploads.is_empty());
    }
    // Every pixel shows the fallback: counted as all four mips of fallback each frame.
    assert_eq!(system.stats().worst_fallback(), 4);
    assert_eq!(system.stats().fallback_frames, 100);
    // Feedback naming a texture or page that does not exist is dropped, not fatal.
    system.submit_feedback(100, &pack_feedback(VirtualTextureId(9), 0, 0, 0));
    system.submit_feedback(100, &pack_feedback(id, 0, 99, 0));
    system.update(100, &mut source);
    assert_eq!(system.stats().dropped_total, 2);
}

/// A run of `frames` frames over a fixed feedback stream: the hash after each.
fn replay(reverse: bool) -> Vec<u64> {
    let cooked = cook(4096, 2048, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(2).with(0, cooked);
    source.reverse = reverse;
    let mut hashes = Vec::new();
    for frame in 0..120u64 {
        source.frame = frame;
        // A window of pages that slides and changes mip, so pages come and go.
        let mip = (frame / 30) as u8 % 3;
        let (px, py) = layout.pages(mip);
        let mut words = Vec::new();
        for y in 0..py.min(6) {
            for x in 0..8 {
                words.extend(pack_feedback(id, mip, (x + frame as u32 / 4) % px, y));
            }
        }
        system.submit_feedback(frame, &words);
        system.update(frame, &mut source);
        hashes.push(system.residency_hash());
    }
    hashes
}

#[test]
fn residency_replays_the_same_for_a_fixed_feedback_stream() {
    let a = replay(false);
    assert_eq!(a, replay(false));
    // The source handing over the same arrivals in another order changes nothing.
    assert_eq!(a, replay(true));
}

#[test]
fn a_texture_of_another_format_or_page_size_is_refused() {
    let cooked = cook(512, 512, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut srgb = VirtualTextureSystem::new(settings(), VtPageFormat::Rgba8Srgb);
    assert!(srgb.add(&header).is_err());
    let mut small = VirtualTextureSystem::new(
        VtSettings {
            page_size: 64,
            ..settings()
        },
        VtPageFormat::Rgba8Unorm,
    );
    assert!(small.add(&header).is_err());
}

#[test]
fn removing_a_texture_frees_its_slots_and_cancels_its_reads() {
    let cooked = cook(1024, 1024, &unorm());
    let (mut system, id) = system_with(&cooked, settings());
    let layout = system.layout(id).unwrap();
    let mut source = ScriptedSource::new(0).with(0, cooked);
    for frame in 0..3 {
        source.frame = frame;
        system.submit_feedback(frame, &ask_mip(&layout, 0, 1));
        system.update(frame, &mut source);
    }
    assert!(system.stats().resident > 0);
    source.latency = 100;
    source.frame = 3;
    system.submit_feedback(3, &ask_mip(&layout, 0, 0));
    system.update(3, &mut source);
    assert!(system.stats().in_flight > 0);
    system.remove(id);
    source.frame = 4;
    system.update(4, &mut source);
    assert_eq!(system.stats().resident, 0);
    assert_eq!(system.stats().in_flight, 0);
    assert!(!source.cancelled.is_empty());
    assert!(system.table(id).is_none());
}
