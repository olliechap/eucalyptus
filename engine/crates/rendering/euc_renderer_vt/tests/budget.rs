//! Residency budgets (REND-42): memory pressure shrinks the atlas without holes (every pixel
//! samples a resident mip, the pinned top mips stay), it grows back once the pressure has
//! eased for `r.vt.pressure_recover_frames`, resizes replay, and the atlas is charged to a
//! `ResidencyManager`'s texture budget.

mod common;

use std::sync::Arc;

use common::{cook, reference_mips, unorm, ScriptedSource};
use euc_asset_db::AssetId;
use euc_io::{IoPriority, ResidencyManager, StreamCategory};
use euc_memory::PressureLevel;
use euc_renderer_vt::twin::{bilinear_with, decode, sample_mip, CpuAtlas};
use euc_renderer_vt::{
    atlas_asset_id, pack_feedback, AtlasCharge, PageKey, VirtualTextureId, VirtualTextureSystem,
    VtHeader, VtPageFormat, VtSettings,
};

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        pressure_recover_frames: 30,
        ..VtSettings::default()
    }
}

/// Feedback asking for a 12 × 12 block of mip 0 pages: 144 pages and their ancestors, most
/// of the atlas's 225 slots.
fn view(id: VirtualTextureId) -> Vec<u32> {
    let mut words = Vec::new();
    for y in 0..12 {
        for x in 0..12 {
            words.extend(pack_feedback(id, 0, x, y));
        }
    }
    words
}

/// Every sample point of the viewed block reads exactly what the reference has at the mip its
/// page table resolves to, and that mip is resident: no hole, no stale slot.
fn assert_no_holes(
    system: &VirtualTextureSystem,
    atlas: &CpuAtlas,
    id: VirtualTextureId,
    mips: &[(u32, u32, Vec<u8>)],
) -> [usize; 6] {
    let table = system.table(id).unwrap();
    let mut by_mip = [0; 6];
    for j in 0..48 {
        for i in 0..48 {
            let uv = [(i as f32 + 0.5) / 128.0, (j as f32 + 0.5) / 128.0];
            let (px, py) = ((uv[0] * 32.0) as u32, (uv[1] * 32.0) as u32);
            let e = table
                .entry(0, px, py)
                .expect("a resident ancestor at least");
            let key = PageKey::new(id, e.mip, px >> e.mip, py >> e.mip);
            assert_eq!(system.slot(key), Some(e.slot), "{key:?}");
            assert!(u32::from(e.slot) < system.slots_per_side().pow(2));
            by_mip[usize::from(e.mip)] += 1;
            let got = sample_mip(system, atlas, id, uv, 0);
            let (w, h, img) = &mips[usize::from(e.mip)];
            let want = bilinear_with(uv[0] * *w as f32, uv[1] * *h as f32, |x, y| {
                let x = x.clamp(0, i64::from(*w) - 1) as u32;
                let y = y.clamp(0, i64::from(*h) - 1) as u32;
                decode(
                    VtPageFormat::Rgba8Unorm,
                    &img[((y * w + x) * 4) as usize..][..4],
                )
            });
            let diff = got
                .iter()
                .zip(&want)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(diff <= 1e-5, "{uv:?} at mip {}: {got:?} {want:?}", e.mip);
        }
    }
    by_mip
}

/// A system, its CPU atlas and its source, run over the same view every frame.
struct Rig {
    system: VirtualTextureSystem,
    atlas: CpuAtlas,
    source: ScriptedSource,
    words: Vec<u32>,
    frame: u64,
}

impl Rig {
    /// Runs `frames` frames; returns the last frame's resize.
    fn run(&mut self, frames: u64) -> Option<euc_renderer_vt::AtlasResize> {
        let mut resize = None;
        for _ in 0..frames {
            self.source.frame = self.frame;
            self.system.submit_feedback(self.frame, &self.words);
            let update = self.system.update(self.frame, &mut self.source);
            self.atlas.apply(update);
            resize = update.resize.clone();
            self.frame += 1;
        }
        resize
    }
}

#[test]
fn pressure_shrinks_the_atlas_without_holes_and_grows_back_after_it_eases() {
    let cooked = cook(4096, 4096, &unorm());
    let mips = reference_mips(&cooked);
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut rig = Rig {
        system,
        atlas: CpuAtlas::new(&settings(), header.format),
        source: ScriptedSource::new(1).with(0, cooked),
        words: view(id),
        frame: 0,
    };
    rig.run(20);
    assert_eq!(rig.system.slots_per_side(), 15);
    let before = assert_no_holes(&rig.system, &rig.atlas, id, &mips);
    assert_eq!(before[0], 48 * 48, "all at mip 0: {before:?}");
    let full_bytes = rig.system.atlas_bytes();
    assert_eq!(full_bytes, 2048 * 2048 * 4);

    // Hard pressure: half the slots, 10 a side. The next update evicts the least recently
    // used pages, moves the rest into the smaller square and keeps the top mip.
    rig.system.on_memory_pressure(PressureLevel::Hard);
    let resize = rig.run(1).expect("the atlas shrank");
    assert_eq!(resize.slots_per_side, 10);
    assert_eq!(resize.side, 10 * 136);
    let stats = rig.system.stats().clone();
    assert!(stats.resident <= 100);
    assert!(resize.moves.len() <= stats.resident);
    assert!(stats.shrink_evicted_total > 0);
    assert!(
        rig.system.slot(PageKey::new(id, 5, 0, 0)).is_some(),
        "the top mip stays"
    );
    assert_eq!(rig.system.atlas_bytes(), 1360 * 1360 * 4);
    let squeezed = assert_no_holes(&rig.system, &rig.atlas, id, &mips);
    println!("before {before:?}, under hard pressure {squeezed:?} (pixels by resolved mip)");
    assert!(squeezed[0] > 0 && squeezed[0] < before[0], "{squeezed:?}");
    // Every pixel falls back at most a mip: the ancestors were kept over the finest pages.
    assert_eq!(squeezed[2..].iter().sum::<usize>(), 0, "{squeezed:?}");

    // Streaming carries on within the smaller atlas, still without holes.
    rig.run(10);
    assert_no_holes(&rig.system, &rig.atlas, id, &mips);
    assert_eq!(rig.system.stats().slots, 100);

    // Critical, then eased to soft for less than the recovery frames: no growth until the
    // eased level has held for 30 frames.
    rig.system.on_memory_pressure(PressureLevel::Critical);
    rig.run(1);
    assert_eq!(rig.system.slots_per_side(), 7);
    assert_no_holes(&rig.system, &rig.atlas, id, &mips);
    rig.system.on_memory_pressure(PressureLevel::Ok);
    rig.run(20);
    rig.system.on_memory_pressure(PressureLevel::Soft);
    rig.run(30);
    assert_eq!(rig.system.slots_per_side(), 7, "too soon to grow");
    rig.run(1);
    // 75% of 225 is 168: 12 a side.
    assert_eq!(rig.system.slots_per_side(), 12);
    rig.system.on_memory_pressure(PressureLevel::Ok);
    rig.run(31);
    assert_eq!(rig.system.slots_per_side(), 15);
    assert_eq!(rig.system.atlas_bytes(), full_bytes);
    rig.run(10);
    let after = assert_no_holes(&rig.system, &rig.atlas, id, &mips);
    assert_eq!(after, before, "back to every pixel at mip 0");
    assert_eq!(rig.system.stats().resizes_total, 4);
}

fn shrink_replay(reverse: bool) -> Vec<u64> {
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut source = ScriptedSource::new(2).with(0, cooked);
    source.reverse = reverse;
    let mut hashes = Vec::new();
    for frame in 0..100u64 {
        source.frame = frame;
        let level = match frame {
            30..=44 => PressureLevel::Hard,
            45..=59 => PressureLevel::Critical,
            _ => PressureLevel::Ok,
        };
        system.on_memory_pressure(level);
        let mut words = Vec::new();
        let x0 = (frame / 5) as u32 % 20;
        for y in 0..10 {
            for x in x0..x0 + 10 {
                words.extend(pack_feedback(id, 0, x, y));
            }
        }
        system.submit_feedback(frame, &words);
        system.update(frame, &mut source);
        hashes.push(system.residency_hash());
    }
    hashes
}

#[test]
fn resizes_replay_the_same_for_a_fixed_feedback_and_pressure_stream() {
    let a = shrink_replay(false);
    assert_eq!(a, shrink_replay(false));
    assert_eq!(a, shrink_replay(true));
}

#[test]
fn the_atlas_is_charged_to_the_residency_manager_texture_budget() {
    let cooked = cook(2048, 2048, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    // A texture budget of 8 MB: the atlas may take half, 4 MB, which is 56 slots of 73,984
    // bytes: 7 a side, 952 texels.
    let mut budgets = [64 << 20; 7];
    budgets[0] = 8 << 20;
    let manager = Arc::new(ResidencyManager::new(budgets));
    let t = StreamCategory::Textures;
    manager.admit(AssetId(1), t, 0, 3 << 20, IoPriority::Near);
    manager.admit(AssetId(2), t, 0, 2 << 20, IoPriority::Near);
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut charge = AtlasCharge::new(manager.clone(), header.format);
    let mut source = ScriptedSource::new(0).with(0, cooked);
    for frame in 0..3 {
        source.frame = frame;
        charge.before_update(&mut system);
        system.submit_feedback(frame, &view(id));
        system.update(frame, &mut source);
        charge.after_update(&system);
    }
    assert_eq!(system.budget_bytes(), Some(4 << 20));
    assert_eq!(system.slots_per_side(), 7);
    let bytes = 952 * 952 * 4;
    assert_eq!(system.atlas_bytes(), bytes);
    let entry = atlas_asset_id(header.format);
    // The atlas's entry is resident and held; the other textures were evicted to fit it.
    assert!(manager.is_resident(entry));
    let usage = &manager.usage()[0];
    // Equal scores: the lower id goes first.
    assert_eq!(usage.used, bytes + (2 << 20), "{usage:?}");
    assert!(
        !manager.is_resident(AssetId(1)),
        "a streamed texture went to fit the atlas"
    );
    // The manager's own pressure never evicts the atlas: the atlas follows pressure itself.
    manager.on_memory_pressure(PressureLevel::Hard);
    assert!(manager.is_resident(entry));
    assert!(!manager.is_resident(AssetId(2)));
    // A larger texture budget grows the atlas at the next update.
    manager.set_budget(t, 64 << 20);
    charge.before_update(&mut system);
    system.update(3, &mut source);
    charge.after_update(&system);
    assert_eq!(system.slots_per_side(), 15);
    assert_eq!(manager.usage()[0].used, 2048 * 2048 * 4);
    charge.detach(&mut system);
    assert!(!manager.is_resident(entry));
    assert_eq!(system.budget_bytes(), None);
}
