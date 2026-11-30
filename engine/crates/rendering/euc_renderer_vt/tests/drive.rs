//! The drive test (REND-04): a car at 300 km/h over a 4 km ground plane textured at 8 texels a
//! metre, its feedback made by a CPU twin of the feedback pass (a ray per feedback pixel, the
//! level of detail from the footprint of a full-resolution pixel) and read back 2 frames late,
//! against a page source that models the `console_baseline` storage device in frames. It
//! checks the two VT budget rows it can measure without a GPU: `vt.page_latency_frames` p95 for
//! near mips and `vt.fallback_frames`, each against its hard limit, and prints both with the
//! target. The run on the real renderer and reference hardware is REND-43.
//!
//! REND-39 moved feedback into the visibility buffer's resolve: one full-resolution pixel of
//! each 16 × 16 block, at a phase that moves each frame (`resolve_feedback_phase`). The drive
//! runs with a CPU twin of that too, `drive_300_with_resolve_feedback`.

use std::collections::{BTreeMap, VecDeque};

use euc_io::{IoPriority, SimulatedDevice};
use euc_memory::PressureLevel;
use euc_renderer_vt::twin::footprint;
use euc_renderer_vt::{
    pack_feedback, resolve_feedback_phase, PageArrival, PageKey, PageSource, VirtualTextureId,
    VirtualTextureSystem, VtAddress, VtHeader, VtIndex, VtLayout, VtPageFormat, VtPrefetch,
    VtRegion, VtSettings, VtStats, VT_BORDER,
};

const FRAME_US: u64 = 16_667;
const WORLD_M: f32 = 4096.0;
const TEXELS: u32 = 32_768; // 8 texels a metre
const FEEDBACK: (u32, u32) = (120, 68); // 1080p / 16
const FULL: (u32, u32) = (1920, 1080);
const FEEDBACK_1440: (u32, u32) = (160, 90); // 1440p / 16
const FULL_1440: (u32, u32) = (2560, 1440);
const FOV_X: f32 = 1.2; // radians, about 69 degrees
const EYE_M: f32 = 1.4;
const SPEED_MS: f32 = 300.0 / 3.6;
const READBACK_FRAMES: usize = 2;

/// Pages that arrive when a modelled device would have finished reading them.
struct DeviceSource {
    device: SimulatedDevice,
    page_bytes: usize,
    channels: Vec<u64>,
    pending: BTreeMap<PageKey, u64>,
    now_us: u64,
}

impl DeviceSource {
    fn new(device: SimulatedDevice, page_bytes: usize) -> Self {
        Self {
            device,
            page_bytes,
            channels: vec![0; device.queue_depth.max(1) as usize],
            pending: BTreeMap::new(),
            now_us: 0,
        }
    }
}

impl PageSource for DeviceSource {
    fn request(&mut self, key: PageKey, _priority: IoPriority, _deadline_frames: u32) {
        let channel = self.channels.iter_mut().min().expect("a channel");
        let start = (*channel).max(self.now_us);
        *channel = start + self.device.service_us(self.page_bytes as u64);
        self.pending.insert(key, *channel);
    }

    fn cancel(&mut self, key: PageKey) {
        self.pending.remove(&key);
    }

    fn poll(&mut self, out: &mut Vec<PageArrival>) {
        let now = self.now_us;
        let due: Vec<PageKey> = self
            .pending
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(k, _)| *k)
            .collect();
        for key in due {
            self.pending.remove(&key);
            out.push(PageArrival {
                key,
                bytes: Ok(vec![0; self.page_bytes]),
            });
        }
    }
}

/// The camera at time `t`: position on the ground and heading. The road weaves through
/// bends of about 600 m radius.
fn camera(t: f32) -> ([f32; 2], f32) {
    let s = t * SPEED_MS;
    let x = 400.0 + s;
    let y = 2048.0 + 300.0 * (s / 600.0).sin();
    let heading = (300.0 / 600.0 * (s / 600.0).cos()).atan();
    ([x, y], heading)
}

/// Where the ray through full-resolution pixel `(px, py)` meets the ground, as a texture
/// coordinate; `None` above the horizon or off the plane.
fn ground_uv(full: (u32, u32), pos: [f32; 2], heading: f32, px: f32, py: f32) -> Option<[f32; 2]> {
    let tan_x = (FOV_X / 2.0).tan();
    let aspect = full.1 as f32 / full.0 as f32;
    let sx = (2.0 * px / full.0 as f32 - 1.0) * tan_x;
    let sy = (1.0 - 2.0 * py / full.1 as f32) * tan_x * aspect;
    // Camera looks along the heading, tilted 8 degrees down.
    let pitch = -0.14f32;
    let forward = [
        heading.cos() * pitch.cos(),
        heading.sin() * pitch.cos(),
        pitch.sin(),
    ];
    let right = [heading.sin(), -heading.cos(), 0.0];
    let up = [
        -heading.cos() * pitch.sin(),
        -heading.sin() * pitch.sin(),
        pitch.cos(),
    ];
    let dir: [f32; 3] = std::array::from_fn(|i| forward[i] + right[i] * sx + up[i] * sy);
    if dir[2] >= -1e-4 {
        return None;
    }
    let t = EYE_M / -dir[2];
    let x = pos[0] + dir[0] * t;
    let y = pos[1] + dir[1] * t;
    if !(0.0..WORLD_M).contains(&x) || !(0.0..WORLD_M).contains(&y) || t > 3000.0 {
        return None;
    }
    Some([x / WORLD_M, y / WORLD_M])
}

/// Where each feedback pixel samples the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sampling {
    /// REND-04's feedback pass, unjittered: the centre of each block.
    BlockCentre,
    /// REND-39's resolve in `frame`: the centre of the block's pixel at the frame's phase.
    Resolve { frame: u64 },
}

/// One frame of feedback from the CPU twin: `size` feedback pixels over a `full` view.
fn feedback(
    layout: &VtLayout,
    id: VirtualTextureId,
    t: f32,
    size: (u32, u32),
    full: (u32, u32),
) -> Vec<u32> {
    feedback_at(layout, id, t, size, full, Sampling::BlockCentre, 1)
}

/// One frame of feedback, asking for the level of the footprint under `anisotropy`
/// (REND-41; 1 is trilinear's level, the major axis's).
fn feedback_at(
    layout: &VtLayout,
    id: VirtualTextureId,
    t: f32,
    size: (u32, u32),
    full: (u32, u32),
    sampling: Sampling,
    anisotropy: u32,
) -> Vec<u32> {
    let (pos, heading) = camera(t);
    let block = full.0 / size.0;
    let scale = full.0 as f32 / size.0 as f32;
    let mut words = Vec::with_capacity((size.0 * size.1 * 2) as usize);
    for fy in 0..size.1 {
        for fx in 0..size.0 {
            let (px, py) = match sampling {
                Sampling::BlockCentre => ((fx as f32 + 0.5) * scale, (fy as f32 + 0.5) * scale),
                Sampling::Resolve { frame } => {
                    let [ox, oy] = resolve_feedback_phase(frame, block);
                    (
                        (fx * block + ox) as f32 + 0.5,
                        (fy * block + oy) as f32 + 0.5,
                    )
                }
            };
            let (Some(uv), Some(ux), Some(uy)) = (
                ground_uv(full, pos, heading, px, py),
                ground_uv(full, pos, heading, px + 1.0, py),
                ground_uv(full, pos, heading, px, py + 1.0),
            ) else {
                words.extend([0, 0]);
                continue;
            };
            let ddx = [ux[0] - uv[0], ux[1] - uv[1]];
            let ddy = [uy[0] - uv[0], uy[1] - uv[1]];
            let lod = footprint(layout, ddx, ddy, 0.0, anisotropy).lod;
            let mip = lod.clamp(0.0, f32::from(layout.top_mip())).floor() as u8;
            let (mw, mh) = layout.mip_size(mip);
            let (pw, ph) = layout.pages(mip);
            let x = ((uv[0] * mw as f32 / layout.page_texels as f32) as u32).min(pw - 1);
            let y = ((uv[1] * mh as f32 / layout.page_texels as f32) as u32).min(ph - 1);
            words.extend(pack_feedback(id, mip, x, y));
        }
    }
    words
}

struct DriveReport {
    near_p95: Option<u32>,
    fallback_frames: u64,
    frames: u64,
    worst: u8,
    stats: VtStats,
}

fn ground_texture() -> VtHeader {
    let layout = VtLayout::new(TEXELS, TEXELS, 128, VT_BORDER).unwrap();
    let pages = u64::from(layout.page_count()) * layout.page_bytes() as u64;
    let prefix = VtIndex::HEADER_BYTES as u64 + u64::from(layout.page_count()) * 12;
    VtHeader {
        layout,
        format: VtPageFormat::Rgba8Srgb,
        address: VtAddress::Clamp,
        fallback: [90, 110, 70, 255, 0, 0, 0, 0],
        total_bytes: prefix + pages,
    }
}

fn drive(device: SimulatedDevice, seconds: u32) -> DriveReport {
    drive_with(device, seconds, false)
}

/// The drive with feedback from the pass's twin, or with `resolve` from the resolve's.
fn drive_with(device: SimulatedDevice, seconds: u32, resolve: bool) -> DriveReport {
    drive_hinted(device, seconds, resolve, &mut |_, _, _, _| {})
}

/// The drive, calling `each` with the frame, the drive's time, the system and the texture
/// before every update: for gameplay hints and memory pressure (REND-42).
fn drive_hinted(
    device: SimulatedDevice,
    seconds: u32,
    resolve: bool,
    each: &mut dyn FnMut(u64, f32, &mut VirtualTextureSystem, VirtualTextureId),
) -> DriveReport {
    drive_full(device, seconds, resolve, 1, each)
}

/// The drive, its feedback asking for the footprint's level under `anisotropy` (REND-41).
fn drive_full(
    device: SimulatedDevice,
    seconds: u32,
    resolve: bool,
    anisotropy: u32,
    each: &mut dyn FnMut(u64, f32, &mut VirtualTextureSystem, VirtualTextureId),
) -> DriveReport {
    let header = ground_texture();
    let layout = header.layout;
    let settings = VtSettings::default();
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut source = DeviceSource::new(device, layout.page_bytes());
    let mut readback: VecDeque<(u64, Vec<u32>)> = VecDeque::new();
    // One second parked at the start, as behind a loading screen; then the drive.
    let warm = 60u64;
    let frames = warm + u64::from(seconds) * 60;
    let mut fallback_before = 0;
    let mut worst = 0;
    for frame in 0..frames {
        source.now_us = frame * FRAME_US;
        let t = frame.saturating_sub(warm) as f32 / 60.0;
        let sampling = if resolve {
            Sampling::Resolve { frame }
        } else {
            Sampling::BlockCentre
        };
        readback.push_back((
            frame,
            feedback_at(&layout, id, t, FEEDBACK, FULL, sampling, anisotropy),
        ));
        if readback.len() > READBACK_FRAMES {
            let (fb_frame, words) = readback.pop_front().expect("queued");
            system.submit_feedback(fb_frame, &words);
        }
        each(frame, t, &mut system, id);
        system.update(frame, &mut source);
        // The warm-up's latencies stay in the histogram: they can only make the p95 worse.
        if frame == warm {
            fallback_before = system.stats().fallback_frames;
        }
        if frame > warm {
            worst = worst.max(system.stats().worst_fallback());
        }
    }
    let stats = system.stats().clone();
    DriveReport {
        near_p95: VtStats::percentile(&stats.near_latency, 0.95),
        fallback_frames: stats.fallback_frames - fallback_before,
        frames: frames - warm,
        worst,
        stats,
    }
}

#[test]
fn drive_300_streams_near_mips_in_time() {
    let device = SimulatedDevice::preset("console_baseline").unwrap();
    let report = drive(device, 20);
    let pct = 100.0 * report.fallback_frames as f64 / report.frames as f64;
    println!(
        "drive_300 (console_baseline, {} frames): vt.page_latency_frames p95 {:?} (target 2, \
         hard 4); vt.fallback_frames {} = {pct:.2}% (target 0.1%, hard 1%); worst fallback {} \
         mips; requested {}, uploaded {}, evicted {}, cancelled {}, atlas full {}, resident {}",
        report.frames,
        report.near_p95,
        report.fallback_frames,
        report.worst,
        report.stats.requested_total,
        report.stats.uploaded_total,
        report.stats.evicted_total,
        report.stats.cancelled_total,
        report.stats.atlas_full_total,
        report.stats.resident,
    );
    let p95 = report.near_p95.expect("near pages were streamed");
    assert!(
        p95 <= 4,
        "near page latency p95 {p95} frames past the 4-frame hard limit"
    );
    assert!(
        pct <= 1.0,
        "{pct:.2}% of frames fell back more than 2 mips (hard limit 1%)"
    );
    assert_eq!(report.stats.failed_total, 0);
}

/// The drive with REND-39's feedback: one pixel of each 16 × 16 block from the resolve, its
/// spot moving through the block each frame, against REND-04's block centres. Prints both and
/// holds the resolve's to the same hard limits.
#[test]
fn drive_300_with_resolve_feedback() {
    let device = SimulatedDevice::preset("console_baseline").unwrap();
    let report = |r: &DriveReport| {
        let pct = 100.0 * r.fallback_frames as f64 / r.frames as f64;
        (
            r.near_p95,
            r.fallback_frames,
            pct,
            r.worst,
            r.stats.requested_total,
        )
    };
    let pass = drive_with(device, 20, false);
    let resolve = drive_with(device, 20, true);
    let (p95, frames, pct, worst, requested) = report(&resolve);
    let (p95_pass, frames_pass, pct_pass, worst_pass, requested_pass) = report(&pass);
    println!(
        "drive_300 with the resolve's feedback ({} frames): vt.page_latency_frames p95 {p95:?} \
         (target 2, hard 4); vt.fallback_frames {frames} = {pct:.2}% (target 0.1%, hard 1%); \
         worst fallback {worst} mips; requested {requested}. Block centres (REND-04): p95 \
         {p95_pass:?}, {frames_pass} = {pct_pass:.2}%, worst {worst_pass}, requested \
         {requested_pass}",
        resolve.frames
    );
    let p95 = p95.expect("near pages were streamed");
    assert!(p95 <= 4, "near page latency p95 {p95} frames");
    assert!(pct <= 1.0, "{pct:.2}% of frames fell back more than 2 mips");
    assert_eq!(resolve.stats.failed_total, 0);
}

/// REND-41: the drive with the resolve's feedback asking for the anisotropic level (8, the
/// high tier's) against trilinear's. A ground seen from 2 m is grazing almost everywhere, so
/// it asks for finer mips and more pages; it must stay within the hard limits.
#[test]
fn drive_300_with_anisotropy() {
    let device = SimulatedDevice::preset("console_baseline").unwrap();
    let mut rows = Vec::new();
    for anisotropy in [1, 8] {
        let r = drive_full(device, 20, true, anisotropy, &mut |_, _, _, _| {});
        let pct = 100.0 * r.fallback_frames as f64 / r.frames as f64;
        println!(
            "drive_300 at anisotropy {anisotropy} ({} frames): vt.page_latency_frames p95 {:?} \
             (target 2, hard 4); vt.fallback_frames {} = {pct:.2}% (target 0.1%, hard 1%); \
             worst fallback {} mips; requested {}, uploaded {}, evicted {}, atlas full {}, \
             resident {}",
            r.frames,
            r.near_p95,
            r.fallback_frames,
            r.worst,
            r.stats.requested_total,
            r.stats.uploaded_total,
            r.stats.evicted_total,
            r.stats.atlas_full_total,
            r.stats.resident,
        );
        let p95 = r.near_p95.expect("near pages were streamed");
        assert!(
            p95 <= 4,
            "anisotropy {anisotropy}: near page latency p95 {p95}"
        );
        assert!(
            pct <= 1.0,
            "anisotropy {anisotropy}: {pct:.2}% of frames past 2 mips"
        );
        assert_eq!(r.stats.failed_total, 0);
        rows.push(r.stats.requested_total);
    }
    assert!(
        rows[1] > rows[0],
        "the anisotropic level asks for more pages: {rows:?}"
    );
}

/// REND-42: the drive with the resolve's feedback while gameplay hints the road ahead (every
/// half second, the camera's position 2 seconds on, down to mip 2, replacing the last hint),
/// and again under soft then hard memory pressure for ten seconds. Hints must not make the
/// drive worse than REND-39's numbers (near-page latency p95 1 frame, no frame past 2 mips);
/// pressure must keep it within the hard limits.
#[test]
fn drive_300_with_hints_and_pressure() {
    let device = SimulatedDevice::preset("console_baseline").unwrap();
    let plain = drive_with(device, 20, true);
    let mut hint = None;
    let mut ahead = |frame: u64, t: f32, system: &mut VirtualTextureSystem, id| {
        if !frame.is_multiple_of(30) {
            return;
        }
        let (pos, _) = camera(t + 2.0);
        let next = VtPrefetch {
            vt: id,
            region: VtRegion::around([pos[0] / WORLD_M, pos[1] / WORLD_M], 60.0 / WORLD_M),
            mip: 2,
            due_frame: frame + 120,
        };
        hint = Some(match hint {
            Some(h) => {
                assert!(system.replace_prefetch(h, next).unwrap());
                h
            }
            None => system.prefetch(next).unwrap(),
        });
    };
    let hinted = drive_hinted(device, 20, true, &mut ahead);
    let mut squeeze = |frame: u64, _t: f32, system: &mut VirtualTextureSystem, _id| {
        system.on_memory_pressure(match frame {
            300..=599 => PressureLevel::Soft,
            600..=899 => PressureLevel::Hard,
            _ => PressureLevel::Ok,
        });
    };
    let pressed = drive_hinted(device, 20, true, &mut squeeze);
    let line = |name: &str, r: &DriveReport| {
        let pct = 100.0 * r.fallback_frames as f64 / r.frames as f64;
        println!(
            "drive_300 {name}: vt.page_latency_frames p95 {:?}; vt.fallback_frames {} = \
             {pct:.2}%; worst {} mips; requested {} (hints {}), evicted {}, resizes {}, \
             slots at the end {}",
            r.near_p95,
            r.fallback_frames,
            r.worst,
            r.stats.requested_total,
            r.stats.prefetch_requested_total,
            r.stats.evicted_total,
            r.stats.resizes_total,
            r.stats.slots,
        );
        pct
    };
    line("with the resolve's feedback", &plain);
    let hinted_pct = line("with hints ahead", &hinted);
    let pressed_pct = line("under soft then hard pressure", &pressed);
    assert!(hinted.stats.prefetch_uploaded_total > 0);
    assert!(hinted.near_p95 <= plain.near_p95, "{:?}", hinted.near_p95);
    assert!(
        hinted.fallback_frames <= plain.fallback_frames,
        "{hinted_pct:.2}%"
    );
    assert!(hinted.worst <= plain.worst.max(1));
    // Pressure shrank the atlas twice and grew it back once it ended.
    assert_eq!(pressed.stats.resizes_total, 3);
    assert_eq!(pressed.stats.slots, pressed.stats.max_slots);
    assert!(pressed.near_p95.expect("streamed") <= 4);
    assert!(pressed_pct <= 1.0, "{pressed_pct:.2}%");
}

/// `bench_vt_feedback_analysis`: the CPU time of one `update` that reads a 1/16 1440p feedback
/// frame (160 x 90), mid-drive, against the 0.2 ms "VT feedback + analysis CPU" row. Run it by
/// hand optimised:
/// `cargo test --release -p euc_renderer_vt --test drive -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_vt_feedback_analysis() {
    let _alone = euc_verify_harness::bench::exclusive();
    let header = ground_texture();
    let layout = header.layout;
    let mut system = VirtualTextureSystem::new(VtSettings::default(), header.format);
    let id = system.add(&header).unwrap();
    let device = SimulatedDevice::preset("console_baseline").unwrap();
    let mut source = DeviceSource::new(device, layout.page_bytes());
    let frames: Vec<Vec<u32>> = (0..400)
        .map(|f| feedback(&layout, id, f as f32 / 60.0, FEEDBACK_1440, FULL_1440))
        .collect();
    let mut samples = Vec::new();
    for (frame, words) in frames.iter().enumerate() {
        let frame = frame as u64;
        source.now_us = frame * FRAME_US;
        let start = std::time::Instant::now();
        system.submit_feedback(frame, words);
        system.update(frame, &mut source);
        if frame >= 100 {
            samples.push(start.elapsed().as_secs_f64() * 1e6);
        }
    }
    samples.sort_by(f64::total_cmp);
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    let p99 = samples[samples.len() * 99 / 100];
    println!(
        "bench_vt_feedback_analysis: {} feedback pixels, {} pages asked a frame; update mean \
         {mean:.1} us, p99 {p99:.1} us (row: 200 us target, 500 us hard)",
        FEEDBACK_1440.0 * FEEDBACK_1440.1,
        system.stats().pages_asked
    );
}
