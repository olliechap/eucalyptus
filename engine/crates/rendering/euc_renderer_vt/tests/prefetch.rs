//! Gameplay hints and priority weights (REND-42): a hint makes a destination resident before
//! its deadline without starving feedback, hints can be replaced and cancelled, residency
//! replays for a fixed feedback and hint stream, and weights shift what stays resident.

mod common;

use common::{ask_mip, cook, unorm, ScriptedSource};
use euc_io::IoPriority;
use euc_renderer_vt::{
    pack_feedback, PageKey, PrefetchStatus, VirtualTextureId, VirtualTextureSystem, VtHeader,
    VtPrefetch, VtRegion, VtSettings,
};

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    }
}

/// Feedback asking for a `n` × `n` block of mip 0 pages from `(x0, y0)`.
fn block(id: VirtualTextureId, x0: u32, y0: u32, n: u32) -> Vec<u32> {
    let mut words = Vec::new();
    for y in y0..y0 + n {
        for x in x0..x0 + n {
            words.extend(pack_feedback(id, 0, x, y));
        }
    }
    words
}

/// The destination: a square of about 4 × 4 mip 0 pages near the far corner of a 4096
/// texture (32 × 32 pages), far from where feedback looks.
fn destination(id: VirtualTextureId, due_frame: u64) -> VtPrefetch {
    VtPrefetch {
        vt: id,
        region: VtRegion::around([0.8, 0.8], 0.05),
        mip: 0,
        due_frame,
    }
}

#[test]
fn prefetch_makes_a_destination_resident_before_its_deadline() {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut source = ScriptedSource::new(3).with(0, cooked);
    // Parked over the top-left corner for a while.
    for frame in 0..10 {
        source.frame = frame;
        system.submit_feedback(frame, &block(id, 0, 0, 8));
        system.update(frame, &mut source);
    }
    // Fast travel in 12 frames: the hint goes in now.
    let hint = system.prefetch(destination(id, 22)).unwrap();
    let pages = system.prefetch_status(hint).unwrap().pages;
    // 0.75..0.85 of 32 pages is pages 24 to 27 a side at mip 0, then every coarser mip.
    assert_eq!(pages, 16 + 4 + 1 + 1 + 1 + 1);
    let mut ready_at = None;
    for frame in 10..=22 {
        source.frame = frame;
        system.submit_feedback(frame, &block(id, 0, 0, 8));
        system.update(frame, &mut source);
        let status = system.prefetch_status(hint).unwrap();
        if status.ready() && ready_at.is_none() {
            ready_at = Some(frame);
        }
    }
    let ready_at = ready_at.expect("the destination became resident");
    println!("the destination was resident at frame {ready_at}, due 22");
    assert!(ready_at <= 22);
    // Hint reads were asked at prefetch priority with the deadline left to the due frame.
    let hinted: Vec<_> = source
        .asked
        .iter()
        .filter(|(_, p, _)| *p == IoPriority::Prefetch)
        .collect();
    // All but the top mip, which every texture asks for when it is added.
    assert_eq!(hinted.len() as u32, pages - 1);
    assert_eq!(hinted[0].2, 12);
    assert!(hinted
        .iter()
        .all(|(_, _, deadline)| (1..=12).contains(deadline)));
    // The camera arrives: feedback now asks for the destination, and nothing falls back.
    source.frame = 23;
    system.submit_feedback(23, &block(id, 24, 24, 4));
    system.update(23, &mut source);
    assert_eq!(system.stats().worst_fallback(), 0);
    assert_eq!(system.stats().prefetch_late_total, 0);
    // It holds until `r.vt.prefetch_hold_frames` past its due frame, then ends.
    let hold = u64::from(settings().prefetch_hold_frames);
    for frame in 24..=22 + hold + 1 {
        source.frame = frame;
        system.update(frame, &mut source);
    }
    assert_eq!(system.prefetch_status(hint), None);
    assert_eq!(system.stats().prefetch_hints, 0);
}

/// A camera panning across the texture, a new column of pages every few frames, with or
/// without a hint for the whole texture at mip 0: what the feedback's pixels sample each
/// frame, as (pixels by how many mips they fall back, worst fallback).
fn panning(hint: bool, settings: VtSettings) -> (Vec<([u64; 16], u8)>, VirtualTextureSystem) {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut source = ScriptedSource::new(2).with(0, cooked);
    if hint {
        // As large as a hint can be: the whole texture at mip 0, due at once.
        system
            .prefetch(VtPrefetch {
                vt: id,
                region: VtRegion::WHOLE,
                mip: 0,
                due_frame: 0,
            })
            .unwrap();
    }
    let mut frames = Vec::new();
    for frame in 0..90u64 {
        source.frame = frame;
        let x0 = (frame / 3) as u32 % 24;
        system.submit_feedback(frame, &block(id, x0, 4, 8));
        system.update(frame, &mut source);
        let s = system.stats();
        frames.push((s.fallback, s.worst_fallback()));
    }
    (frames, system)
}

#[test]
fn a_prefetch_never_starves_feedback() {
    // Few feedback reads in flight and few uploads a frame, so any taken by hints would show.
    // The atlas holds the pan's pages and the hint's share both: a hint does take room from
    // pages feedback has stopped asking for (at most half the atlas), which a pan that comes
    // back to them would read again.
    let tight = VtSettings {
        max_requests_in_flight: 8,
        max_uploads_per_frame: 6,
        atlas_size: 4096,
        ..settings()
    };
    let (plain, _) = panning(false, tight);
    let (hinted, system) = panning(true, tight);
    let s = system.stats();
    let cost = |f: &[u64; 16]| f.iter().enumerate().map(|(m, n)| m as u64 * n).sum::<u64>();
    let total = |run: &[([u64; 16], u8)]| run.iter().map(|(f, _)| cost(f)).sum::<u64>();
    println!(
        "fallback (pixel mips) over the pan: {} without the hint, {} with it; the hint asked {} pages and placed {}",
        total(&plain),
        total(&hinted),
        s.prefetch_requested_total,
        s.prefetch_uploaded_total
    );
    assert!(s.prefetch_uploaded_total > 0, "the hint made progress");
    // In no frame does any pixel fall back further, or more pixels fall back, with the hint.
    for (frame, (a, b)) in plain.iter().zip(&hinted).enumerate() {
        assert!(
            b.1 <= a.1,
            "frame {frame}: worst fallback {} against {}",
            b.1,
            a.1
        );
        assert!(
            cost(&b.0) <= cost(&a.0),
            "frame {frame}: {:?} against {:?}",
            b.0,
            a.0
        );
    }
    assert_eq!(s.atlas_full_total, 0);
    // Hints hold at most half the atlas: the hint's 1,365 pages stop at 450.
    assert!(s.prefetch_uploaded_total <= 450, "{s:?}");
}

#[test]
fn hints_can_be_replaced_and_cancelled() {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    // Reads take 5 frames, so the first hint's are still in flight when it changes.
    let mut source = ScriptedSource::new(5).with(0, cooked);
    let hint = system.prefetch(destination(id, 20)).unwrap();
    for frame in 0..2 {
        source.frame = frame;
        system.update(frame, &mut source);
    }
    let first: Vec<PageKey> = source
        .asked
        .iter()
        .filter(|(k, p, _)| *p == IoPriority::Prefetch && k.mip == 0)
        .map(|(k, _, _)| *k)
        .collect();
    assert!(!first.is_empty());
    // The camera path changed: the other corner, due later.
    let moved = VtPrefetch {
        region: VtRegion::around([0.2, 0.8], 0.05),
        due_frame: 30,
        ..destination(id, 30)
    };
    assert!(system.replace_prefetch(hint, moved).unwrap());
    source.frame = 2;
    system.update(2, &mut source);
    // The old destination's mip 0 reads are cancelled; the shared coarse mips are kept.
    for key in &first {
        assert!(source.cancelled.contains(key), "{key:?} was not cancelled");
    }
    for frame in 3..30 {
        source.frame = frame;
        system.update(frame, &mut source);
    }
    let status = system.prefetch_status(hint).unwrap();
    assert!(status.ready(), "{status:?}");
    assert_eq!(status.due_frame, 30);
    // Pages at the new destination are resident; none at the old one's mip 0.
    assert!(system.slot(PageKey::new(id, 0, 6, 25)).is_some());
    assert!(first.iter().all(|k| system.slot(*k).is_none()));
    // Cancelled: its handle ends, and a third hint's reads go when it is cancelled.
    assert!(system.cancel_prefetch(hint));
    assert!(!system.cancel_prefetch(hint));
    assert_eq!(system.prefetch_status(hint), None::<PrefetchStatus>);
    let third = system.prefetch(destination(id, 40)).unwrap();
    source.frame = 30;
    system.update(30, &mut source);
    assert!(system.stats().prefetch_in_flight > 0);
    system.cancel_prefetch(third);
    source.frame = 31;
    system.update(31, &mut source);
    assert_eq!(system.stats().prefetch_in_flight, 0);
    assert!(!system.replace_prefetch(third, moved).unwrap());
    // A hint on a texture that is not there, or over nothing, is refused.
    let mut bad = destination(VirtualTextureId(7), 40);
    assert!(system.prefetch(bad).is_err());
    bad.vt = id;
    bad.region = VtRegion::new([0.5, 0.5], [0.4, 0.4]);
    assert!(system.prefetch(bad).is_err());
}

/// A run over a fixed feedback stream and a fixed hint stream (a cutscene's path, hinted a
/// stretch at a time and replaced as it goes): the residency hash after each frame.
fn replay(reverse: bool) -> Vec<u64> {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    system.set_weight(id, 1.5);
    let mut source = ScriptedSource::new(2).with(0, cooked);
    source.reverse = reverse;
    let mut hint = None;
    let mut hashes = Vec::new();
    for frame in 0..90u64 {
        source.frame = frame;
        if frame.is_multiple_of(15) {
            let t = frame as f32 / 90.0;
            let next = VtPrefetch {
                vt: id,
                region: VtRegion::around([0.1 + 0.8 * t, 0.5], 0.06),
                mip: 0,
                due_frame: frame + 15,
            };
            hint = Some(match hint {
                Some(h) => {
                    system.replace_prefetch(h, next).unwrap();
                    h
                }
                None => system.prefetch(next).unwrap(),
            });
        }
        let x0 = (frame / 4) as u32 % 24;
        system.submit_feedback(frame, &block(id, x0, 10, 6));
        system.update(frame, &mut source);
        hashes.push(system.residency_hash());
    }
    hashes
}

#[test]
fn residency_replays_the_same_for_a_fixed_feedback_and_hint_stream() {
    let a = replay(false);
    assert_eq!(a, replay(false));
    // Arrivals handed over in another order change nothing.
    assert_eq!(a, replay(true));
}

/// Two copies of one texture, both asked for in full at mip 0 every frame by an atlas that
/// holds a fifth of that: the resident pages of each, by mip.
fn contended(weights: [f32; 2]) -> [[usize; 6]; 2] {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let a = system.add(&header).unwrap();
    let b = system.add(&header).unwrap();
    system.set_weight(a, weights[0]);
    system.set_weight(b, weights[1]);
    let mut source = ScriptedSource::new(1)
        .with(0, cooked.clone())
        .with(1, cooked);
    let layout = system.layout(a).unwrap();
    let mut words = ask_mip(&layout, 0, 0);
    words.extend(ask_mip(&layout, 1, 0));
    for frame in 0..120 {
        source.frame = frame;
        system.submit_feedback(frame, &words);
        system.update(frame, &mut source);
    }
    let mut out = [[0; 6]; 2];
    for vt in [a, b] {
        let table = system.table(vt).unwrap();
        for mip in 0..6u8 {
            let (pw, ph) = layout.pages(mip);
            for y in 0..ph {
                for x in 0..pw {
                    if table.entry(mip, x, y).is_some_and(|e| e.mip == mip) {
                        out[vt.0 as usize][usize::from(mip)] += 1;
                    }
                }
            }
        }
    }
    out
}

#[test]
fn weights_shift_residency_as_expected() {
    let even = contended([1.0, 1.0]);
    let heavy_a = contended([4.0, 1.0]);
    let heavy_b = contended([1.0, 4.0]);
    println!("resident pages by mip, weights 1:1 {even:?}, 4:1 {heavy_a:?}, 1:4 {heavy_b:?}");
    let total = |r: [usize; 6]| r.iter().sum::<usize>();
    // Even weights: pages ranked alike go by key, so the first texture wins the ties.
    assert!(total(even[0]) >= total(even[1]), "{even:?}");
    // A weight of 4 (2 mips) keeps finer mips of that texture, and more of its pages.
    assert!(total(heavy_a[0]) > total(heavy_a[1]) + 50, "{heavy_a:?}");
    assert!(heavy_a[0][1] > heavy_a[1][1], "{heavy_a:?}");
    // The weights, not the ids, decide: swapping them swaps the outcome, but for ties between
    // pages ranked alike (a mip of one against two finer of the other), which go by key.
    assert!(
        total(heavy_a[0]).abs_diff(total(heavy_b[1])) <= 8,
        "{heavy_a:?} {heavy_b:?}"
    );
    assert!(total(heavy_b[1]) > total(heavy_b[0]) + 50, "{heavy_b:?}");
    // Both keep their top mips: weights never rank a page ahead of a top mip.
    assert!(heavy_a[1][5] == 1 && heavy_a[0][5] == 1);
    // A weight round-trips in sixteenths of a mip, clamped to 4 mips either way.
    assert_eq!(euc_renderer_vt::weight_bias(4.0), 32);
    assert_eq!(euc_renderer_vt::weight_bias(1.0e9), 64);
    assert_eq!(euc_renderer_vt::weight_bias(f32::NAN), 0);
    assert_eq!(euc_renderer_vt::weight_bias(-1.0), 0);
}
