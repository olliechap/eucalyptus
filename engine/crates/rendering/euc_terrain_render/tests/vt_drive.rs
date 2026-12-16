//! The terrain virtual texture's drive (TERR-06): a car at 300 km/h for 90 s over flat ground,
//! with REND-04's CPU twin of the feedback (REND-39's resolve: one pixel of each 16 × 16 block
//! at a phase that moves each frame, read back 2 frames late) asking for pages of a texture laid
//! out as terrain's are, wrapping over the area that follows the eye. Composition completes in
//! the frame a page is handed out, up to `terrain.vt_pages_per_frame`. It measures
//! `terrain.vt_miss_ratio`: the share of the screen's virtual texture pixels whose wanted mip
//! has been missing, or stale after the area moved, for more than 3 frames, against the 1% row
//! and the 3% limit. The real GPU's figure is REND-43's run.

use std::collections::{BTreeMap, VecDeque};

use euc_renderer::RenderGraph;
use euc_renderer_vt::twin::footprint;
use euc_renderer_vt::{
    pack_feedback, resolve_feedback_phase, PageArrival, PageKey, PageSource, VirtualTextureDesc,
    VirtualTextureId, VirtualTextureSystem, VtAddress, VtCompose, VtComposeContext, VtLayout,
    VtPageFormat, VtPageProducer, VtPageRequest, VtRegion, VtSettings,
};
use euc_terrain_render::{VtArea, VT_EDGE, VT_TEXELS};

const FULL: (u32, u32) = (1920, 1080);
const FEEDBACK: (u32, u32) = (120, 68);
const FOV_X: f32 = 1.2;
const EYE_M: f64 = 1.4;
const SPEED_MS: f64 = 300.0 / 3.6;
const READBACK_FRAMES: usize = 2;
const TEXELS_PER_M: u32 = 128;
const PAGES_PER_FRAME: u32 = 64;
const LATE_FRAMES: u64 = 3;

/// Runtime textures read nothing.
struct NoPages;

impl PageSource for NoPages {
    fn request(&mut self, _: PageKey, _: euc_io::IoPriority, _: u32) {}
    fn cancel(&mut self, _: PageKey) {}
    fn poll(&mut self, _: &mut Vec<PageArrival>) {}
}

/// Composition is the GPU's: here it completes when the page is handed out.
struct Composer;

impl VtPageProducer for Composer {
    fn compose_pages(
        &mut self,
        _: &[VtPageRequest],
        _: &mut RenderGraph,
        _: &VtComposeContext<'_>,
    ) {
    }
}

/// The car at time `t`: position on the ground (x, z) and heading. A road weaving through bends
/// of about 600 m radius, from 2 km west of the origin.
fn camera(t: f64) -> ([f64; 2], f64) {
    let s = t * SPEED_MS;
    let x = -2000.0 + s;
    let z = 300.0 * (s / 600.0).sin();
    let heading = (300.0 / 600.0 * (s / 600.0).cos()).atan();
    ([x, z], heading)
}

/// Where the ray through full-resolution pixel `(px, py)` meets the ground, in metres.
fn ground(pos: [f64; 2], heading: f64, px: f64, py: f64) -> Option<[f64; 2]> {
    let tan_x = f64::from(FOV_X / 2.0).tan();
    let aspect = f64::from(FULL.1) / f64::from(FULL.0);
    let sx = (2.0 * px / f64::from(FULL.0) - 1.0) * tan_x;
    let sy = (1.0 - 2.0 * py / f64::from(FULL.1)) * tan_x * aspect;
    let pitch = -0.14f64;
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
    let dir: [f64; 3] = std::array::from_fn(|i| forward[i] + right[i] * sx + up[i] * sy);
    if dir[2] >= -1e-4 {
        return None;
    }
    let t = EYE_M / -dir[2];
    (t <= 3000.0).then(|| [pos[0] + dir[0] * t, pos[1] + dir[1] * t])
}

/// The page pixel `(px, py)` wants, when the texture shades it: inside the area, off its edge
/// band.
fn wanted(
    layout: &VtLayout,
    id: VirtualTextureId,
    area: &VtArea,
    pos: [f64; 2],
    heading: f64,
    px: f64,
    py: f64,
) -> Option<PageKey> {
    let (g, gx, gy) = (
        ground(pos, heading, px, py)?,
        ground(pos, heading, px + 1.0, py)?,
        ground(pos, heading, px, py + 1.0)?,
    );
    let rel = [0, 1].map(|a| (g[a] - area.min[a]) / area.side_m);
    if rel.iter().any(|r| *r <= VT_EDGE || *r >= 1.0 - VT_EDGE) {
        return None;
    }
    let side = area.side_m;
    let ddx = [
        ((gx[0] - g[0]) / side) as f32,
        ((gx[1] - g[1]) / side) as f32,
    ];
    let ddy = [
        ((gy[0] - g[0]) / side) as f32,
        ((gy[1] - g[1]) / side) as f32,
    ];
    let uv = [area.texture_coord(g[0]), area.texture_coord(g[1])];
    let lod = footprint(layout, ddx, ddy, 0.0, 1).lod;
    let mip = lod.clamp(0.0, f32::from(layout.top_mip())).floor() as u8;
    let (mw, mh) = layout.mip_size(mip);
    let (pw, ph) = layout.pages(mip);
    let x = ((uv[0] * f64::from(mw) / f64::from(layout.page_texels)) as u32).min(pw - 1);
    let y = ((uv[1] * f64::from(mh) / f64::from(layout.page_texels)) as u32).min(ph - 1);
    Some(PageKey::new(id, mip, x, y))
}

struct Report {
    /// Mean over the frames of the share of shaded pixels that missed.
    miss_ratio: f64,
    worst_frame: f64,
    moves: u64,
    composed: u64,
    recomposed: u64,
}

fn drive(seconds: u32) -> Report {
    let side = VtArea::side_for(TEXELS_PER_M);
    let mut system = VirtualTextureSystem::new(VtSettings::default(), VtPageFormat::Rgba8Srgb);
    let (pos0, _) = camera(0.0);
    let mut area = VtArea::around(pos0, side);
    let desc = VirtualTextureDesc::new(VT_TEXELS, VT_TEXELS, VtPageFormat::Rgba8Srgb)
        .with_address(VtAddress::Wrap)
        .with_area(area.world_area())
        .with_compose_cap(PAGES_PER_FRAME);
    let id = system.create_runtime(&desc, Box::new(Composer)).unwrap();
    let layout = system.layout(id).expect("layout");
    let mut readback: VecDeque<(u64, Vec<u32>)> = VecDeque::new();
    // Pages a pixel wants that are not drawn: since when.
    let mut missing: BTreeMap<PageKey, u64> = BTreeMap::new();
    let mut stale: BTreeMap<PageKey, u64> = BTreeMap::new();
    let warm = 60u64;
    let frames = warm + u64::from(seconds) * 60;
    let (mut sum, mut counted, mut worst, mut moves) = (0.0, 0u64, 0.0f64, 0u64);
    let block = FULL.0 / FEEDBACK.0;
    for frame in 0..frames {
        let t = frame.saturating_sub(warm) as f64 / 60.0;
        let (pos, heading) = camera(t);
        // The area follows the eye; the strips that came in are stale.
        let next = VtArea::around(pos, side);
        if next != area {
            moves += 1;
            for region in next.entering(&area) {
                system.invalidate(id, region);
                mark_stale(&system, &layout, id, region, frame, &mut stale);
            }
            area = next;
        }
        // Feedback: one pixel of each block, at this frame's phase.
        let [ox, oy] = resolve_feedback_phase(frame, block);
        let mut words = Vec::with_capacity((FEEDBACK.0 * FEEDBACK.1 * 2) as usize);
        for fy in 0..FEEDBACK.1 {
            for fx in 0..FEEDBACK.0 {
                let (px, py) = (
                    f64::from(fx * block + ox) + 0.5,
                    f64::from(fy * block + oy) + 0.5,
                );
                match wanted(&layout, id, &area, pos, heading, px, py) {
                    Some(k) => words.extend(pack_feedback(id, k.mip, k.x.into(), k.y.into())),
                    None => words.extend([0, 0]),
                }
            }
        }
        readback.push_back((frame, words));
        if readback.len() > READBACK_FRAMES {
            let (at, words) = readback.pop_front().expect("queued");
            system.submit_feedback(at, &words);
        }
        let composed = system.update(frame, &mut NoPages).composed.clone();
        for r in &composed {
            if r.why == VtCompose::Stale {
                stale.remove(&r.key);
            }
        }
        system.mark_composed();
        stale.retain(|k, _| system.slot(*k).is_some());

        // The screen, a pixel of each 16 × 16 block: which shaded pixels miss.
        if frame < warm {
            continue;
        }
        let (mut shaded, mut missed) = (0u64, 0u64);
        for y in (8..FULL.1).step_by(16) {
            for x in (8..FULL.0).step_by(16) {
                let Some(key) =
                    wanted(&layout, id, &area, pos, heading, f64::from(x), f64::from(y))
                else {
                    continue;
                };
                shaded += 1;
                let resident = system.slot(key).is_some();
                let since = if resident {
                    missing.remove(&key);
                    stale.get(&key).copied()
                } else {
                    Some(*missing.entry(key).or_insert(frame))
                };
                if since.is_some_and(|s| frame - s > LATE_FRAMES) {
                    missed += 1;
                }
            }
        }
        if shaded > 0 {
            let ratio = missed as f64 / shaded as f64;
            sum += ratio;
            counted += 1;
            worst = worst.max(ratio);
        }
    }
    let stats = system.stats();
    Report {
        miss_ratio: sum / counted.max(1) as f64,
        worst_frame: worst,
        moves,
        composed: stats.composed_total,
        recomposed: stats.recomposed_total,
    }
}

/// Notes the resident pages of `region`, in every mip, as stale from `frame`.
fn mark_stale(
    system: &VirtualTextureSystem,
    layout: &VtLayout,
    id: VirtualTextureId,
    region: VtRegion,
    frame: u64,
    stale: &mut BTreeMap<PageKey, u64>,
) {
    for mip in 0..layout.mips() {
        let Some((x0, y0, x1, y1)) = region.pages(layout, mip) else {
            continue;
        };
        for y in y0..=y1 {
            for x in x0..=x1 {
                let key = PageKey::new(id, mip, x, y);
                if system.slot(key).is_some() {
                    stale.entry(key).or_insert(frame);
                }
            }
        }
    }
}

#[test]
fn drive_300_miss_ratio_is_under_its_limit() {
    let report = drive(90);
    let pct = 100.0 * report.miss_ratio;
    println!(
        "terrain vt drive_300 (90 s, 1080p, {} pages a frame): terrain.vt_miss_ratio {pct:.3}% \
         (target 1%, limit 3%); worst frame {:.2}%; the area moved {} times; composed {}, \
         composed again {}",
        PAGES_PER_FRAME,
        100.0 * report.worst_frame,
        report.moves,
        report.composed,
        report.recomposed,
    );
    assert!(report.moves > 10, "the drive crosses the area many times");
    assert!(
        pct <= 3.0,
        "terrain.vt_miss_ratio {pct:.3}% is past the 3% limit"
    );
}
