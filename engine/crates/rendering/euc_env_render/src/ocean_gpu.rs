//! The sea on the GPU (ENV-07): the queried surface drawn on a projected grid.
//!
//! `env.ocean` draws the grid as a water surface: `water_gpu.rs` has the passes' order and the
//! shading, which the lakes share.
//!
//! [`OCEAN_SURFACE_WGSL`] is `WaterQuery`'s function: height over world `(x, z)` by two Newton
//! steps, the water kernel's sine and cosine, and the same mix of two seas
//! (`ocean::twin` is its CPU copy). The waves come in a uniform buffer, and the grid of short waves
//! a sea may have (ENV-33) in a texture, the table a query reads; the passes add no storage
//! buffer to the four the renderer's forward lighting binds.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

use euc_env_water::{OceanSurface, MAX_WAVES};
use euc_renderer::{BuildContext, PrepareContext, RenderError, RenderGraph, View, ViewId};
use euc_rhi::{
    Buffer, BufferDesc, BufferUsage, Device, Format, PipelineHandle, Texture, TextureDesc,
    TextureRegion, TextureUsage,
};

use crate::ocean::{
    anchor, detail_lanes, drawable, extent, grid, ocean_uniform, tables, OceanLook, SeaView,
    GRID_COLUMNS, GRID_ROWS, OCEAN_UNIFORM_BYTES,
};
use crate::ocean_detail::{Detail, DetailDraw, DetailSea, ANISOTROPY, DETAIL_REACH_M};
use crate::ocean_foam::{fold_wgsl, map_consts, sea_foam_wgsl, Foam, FoamView, FOAM_DRAW_WGSL};
use crate::sea_mask::SEA_KEPT_OUT_WGSL;
use crate::settings::WaterQuality;
use crate::water::Foot;
use crate::water_gpu::{
    surface_wgsl, MirroredSky, SurfaceDraw, SurfaceMesh, SurfacePart, WaterShared,
    WATER_FALLS_WGSL, WATER_FOAM_RUNNING_WGSL, WATER_SIN_COS_WGSL,
};

/// Draws the sea.
pub const OCEAN_PASS: &str = "env.ocean";

const INDEX_COUNT: u32 = 6 * GRID_ROWS * GRID_COLUMNS;

/// The uniform block and the surface over a point.
pub(crate) const OCEAN_SURFACE_WGSL: &str = r#"
struct OceanWave {
    // Wavenumber along world x and z, the phase at the anchor, the wavenumber.
    phase: vec4<f32>,
    // Direction along world x and z, amplitude, chop.
    shape: vec4<f32>,
};
struct OceanView {
    // The anchor on the grid's plane, from the scene origin; the mean square slope of the short
    // waves now.
    place: vec4<f32>,
    // From the plane, the level of the sea now and of the one it turns from; that one's share;
    // the slope of its short waves.
    level: vec4<f32>,
    // Waves now, waves of the sea it turns from, the sky it mirrors (`SKY_FROM_*`),
    // falls into it.
    counts: vec4<u32>,
    // Absorption per metre, the surface's roughness.
    absorption: vec4<f32>,
    // Scattering per metre.
    scattering: vec4<f32>,
    // The grid's corners, homogeneous (x, z, w) from the anchor: near left, near right, far
    // left, far right.
    corners: array<vec4<f32>, 4>,
    // The grids of short waves now and of the sea it turns from: cells a side, 0 for none; the first
    // row in `ocean_short`; where in the grid the anchor is.
    short: array<vec4<f32>, 2>,
    // The layers of the finest waves (ENV-32): where in the tile the anchor is, in tiles, and tiles a
    // metre, 0 for a layer without waves; and 1 to show the layers in place of the sea.
    detail: array<vec4<f32>, 3>,
    // The mean square slope each layer's eight mips have lost.
    detail_lost: array<vec4<f32>, 6>,
    // Where the anchor is on the foam's pattern, and seconds on its clock; the folds' gain, 0 for no
    // foam.
    foam: vec4<f32>,
    // The middle of the first texel of the view's map of foam from the anchor, and its place there.
    foam_map: vec4<f32>,
    // The way the wind blows over the sea now, then over the one it turns from, and where the anchor
    // is on the foam's pattern along and across it.
    streaks: array<vec4<f32>, 2>,
    // The corner of the mask of what the sea stays out of from the anchor, and its texels a metre.
    mask: vec4<f32>,
    // The falls into the sea, `counts.w` of them, as lakes have them.
    falls: array<vec4<f32>, 32>,
    // The sea now, then the one it turns from.
    waves: array<OceanWave, 64>,
};
@group(1) @binding(0) var<uniform> ocean: OceanView;
// The sea's own grids of heights (ENV-33), as `WaterQuery` reads them.
@group(1) @binding(6) var ocean_short: texture_2d<f32>;
// The finest waves, drawn only: height, the slopes, the fold.
@group(1) @binding(7) var ocean_detail: texture_2d_array<f32>;
@group(1) @binding(8) var ocean_repeat: sampler;

const OCEAN_SET: u32 = 32u;

struct OceanPoint {
    height: f32,
    normal: vec3<f32>,
    // The mean square slope of the waves too short for the samples.
    lost: f32,
    // How far the finest waves fold the water, and the spread of what of that is lost.
    fold: f32,
    lost_fold: f32,
    // Each layer's slope along x and z together.
    layers: vec3<f32>,
};

// The short waves of grid `which` over `q`: the bicubic Catmull-Rom of the 16 heights about it, its
// slope, and the mean square slope of what is too short for the samples. They fade out together, as
// the shortest of them would.
fn ocean_grid(which: u32, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> vec4<f32> {
    let grid = ocean.short[which];
    let slope_sq = select(ocean.level.w, ocean.place.w, which == 0u);
    let texels = grid.x / 250.0;
    let step = texels * max(length(sa), length(sb));
    let keep = clamp(2.0 / max(step, 1e-6) - 1.0, 0.0, 1.0);
    if (keep <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, slope_sq);
    }
    let at = grid.zw + q * texels;
    let cell = floor(at);
    let t = at - cell;
    let first = vec2<i32>(cell) - 1;
    let mask = i32(grid.x) - 1;
    // Each axis' four weights and their rates.
    let wx = 0.5 * vec4<f32>(((2.0 - t.x) * t.x - 1.0) * t.x, (3.0 * t.x - 5.0) * t.x * t.x + 2.0, ((4.0 - 3.0 * t.x) * t.x + 1.0) * t.x, (t.x - 1.0) * t.x * t.x);
    let wz = 0.5 * vec4<f32>(((2.0 - t.y) * t.y - 1.0) * t.y, (3.0 * t.y - 5.0) * t.y * t.y + 2.0, ((4.0 - 3.0 * t.y) * t.y + 1.0) * t.y, (t.y - 1.0) * t.y * t.y);
    let dx = 0.5 * vec4<f32>((4.0 - 3.0 * t.x) * t.x - 1.0, (9.0 * t.x - 10.0) * t.x, (8.0 - 9.0 * t.x) * t.x + 1.0, (3.0 * t.x - 2.0) * t.x);
    let dz = 0.5 * vec4<f32>((4.0 - 3.0 * t.y) * t.y - 1.0, (9.0 * t.y - 10.0) * t.y, (8.0 - 9.0 * t.y) * t.y + 1.0, (3.0 * t.y - 2.0) * t.y);
    var heights = vec4<f32>(0.0);
    var slopes = vec4<f32>(0.0);
    for (var j = 0; j < 4; j = j + 1) {
        let row = i32(grid.y) + ((first.y + j) & mask);
        var h: vec4<f32>;
        for (var i = 0; i < 4; i = i + 1) {
            h[i] = textureLoad(ocean_short, vec2<i32>((first.x + i) & mask, row), 0).x;
        }
        heights = heights + wz[j] * h;
        slopes = slopes + dz[j] * h;
    }
    return vec4<f32>(keep * vec3<f32>(dot(wx, heights), texels * dot(dx, heights), texels * dot(wx, slopes)), slope_sq * (1.0 - keep * keep));
}

// One sea over the point `q` metres from the anchor. Neighbouring samples are `sa` and `sb`
// away: a wave fades out as they come from 4 a wavelength, along it, to 2.
fn ocean_set(first: u32, count: u32, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> OceanPoint {
    // Each wave's phase at the point, and the share of it kept.
    var at: array<vec2<f32>, 32>;
    for (var i = 0u; i < count; i = i + 1u) {
        let w = ocean.waves[first + i];
        let step = max(abs(dot(w.shape.xy, sa)), abs(dot(w.shape.xy, sb)));
        let keep = clamp(3.14159265 / (w.phase.w * max(step, 1e-6)) - 1.0, 0.0, 1.0);
        at[i] = vec2<f32>(w.phase.z + w.phase.x * q.x + w.phase.y * q.y, keep);
    }
    // Two Newton steps to the undisplaced point whose water stands over `q`.
    var d = vec2<f32>(0.0);
    for (var n = 0; n < 2; n = n + 1) {
        var p = vec2<f32>(0.0);
        var j = vec3<f32>(0.0);
        for (var i = 0u; i < count; i = i + 1u) {
            let w = ocean.waves[first + i];
            let sc = water_sin_cos(at[i].x + w.phase.x * d.x + w.phase.y * d.y);
            let chop = w.shape.w * at[i].y;
            p = p + chop * sc.x * w.shape.xy;
            j = j + (chop * w.phase.w * sc.y) * vec3<f32>(w.shape.x * w.shape.x, w.shape.x * w.shape.y, w.shape.y * w.shape.y);
        }
        let f = d - p;
        let a = 1.0 - j.x;
        let b = -j.y;
        let c = 1.0 - j.z;
        let det = max(a * c - b * b, 1e-4);
        d = d - vec2<f32>(c * f.x - b * f.y, a * f.y - b * f.x) / det;
    }
    var out: OceanPoint;
    var slope = vec2<f32>(0.0);
    var j = vec3<f32>(0.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let w = ocean.waves[first + i];
        let sc = water_sin_cos(at[i].x + w.phase.x * d.x + w.phase.y * d.y);
        let keep = at[i].y;
        let amplitude = w.shape.z * keep;
        out.height = out.height + amplitude * sc.y;
        slope = slope + (amplitude * sc.x) * w.phase.xy;
        j = j + (w.shape.w * keep * w.phase.w * sc.y) * vec3<f32>(w.shape.x * w.shape.x, w.shape.x * w.shape.y, w.shape.y * w.shape.y);
        let steep = w.shape.z * w.phase.w;
        out.lost = out.lost + 0.5 * steep * steep * (1.0 - keep * keep);
    }
    let tx = vec3<f32>(1.0 - j.x, -slope.x, -j.y);
    let tz = vec3<f32>(-j.y, -slope.y, 1.0 - j.z);
    let up = cross(tz, tx);
    let which = select(0u, 1u, first > 0u);
    if (ocean.short[which].x > 0.0) {
        let short = ocean_grid(which, q, sa, sb);
        out.height = out.height + short.x;
        out.lost = out.lost + short.w;
        out.normal = normalize(vec3<f32>(up.x - short.y * up.y, up.y, up.z - short.z * up.y));
    } else {
        out.normal = normalize(up);
    }
    return out;
}

// The sea over `q`: its height over the grid's plane. While a change blends in, the two seas
// are mixed as `WaterQuery` mixes them.
fn ocean_at(q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> OceanPoint {
    var now = ocean_set(0u, min(ocean.counts.x, OCEAN_SET), q, sa, sb);
    now.height = now.height + ocean.level.x;
    let share = ocean.level.z;
    if (share <= 0.0) {
        return now;
    }
    var then = ocean_set(OCEAN_SET, min(ocean.counts.y, OCEAN_SET), q, sa, sb);
    then.height = then.height + ocean.level.y;
    let w = 1.0 - share;
    var out: OceanPoint;
    out.height = then.height + (now.height - then.height) * w;
    out.normal = normalize(then.normal * share + now.normal * w);
    out.lost = then.lost * share + now.lost * w;
    return out;
}
"#;

/// The mean square slope that a layer of the finest waves has lost at a mip.
pub(crate) const OCEAN_LOST_WGSL: &str = r#"
fn ocean_lost(layer: u32, mip: f32) -> f32 {
    let at = clamp(mip, 0.0, 7.0);
    let n = min(u32(at), 6u);
    let a = ocean.detail_lost[2u * layer + n / 4u][n % 4u];
    let b = ocean.detail_lost[2u * layer + (n + 1u) / 4u][(n + 1u) % 4u];
    return mix(a, b, at - f32(n));
}
"#;

/// The finest waves over a point (ENV-32), which no query has.
const OCEAN_DETAIL_WGSL: &str = r#"
// The queried sea at `s` with the finest waves over `q` laid on it. What a pixel is too wide for goes
// to its roughness: along its length by its length, across by its width.
fn ocean_fine(s: OceanPoint, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> OceanPoint {
    let la = length(sa);
    let lb = length(sb);
    let long = max(la, lb);
    let wide = max(min(la, lb), long / DETAIL_ANISOTROPY);
    var sum = vec4<f32>(0.0);
    var lost = 0.0;
    var layers = vec3<f32>(0.0);
    for (var i = 0u; i < 3u; i = i + 1u) {
        let d = ocean.detail[i];
        if (d.z > 0.0) {
            let here = textureSampleGrad(ocean_detail, ocean_repeat, d.xy + q * d.z, i, sa * d.z, sb * d.z);
            sum = sum + here;
            layers[i] = here.y + here.z;
            let mips = log2(max(vec2<f32>(long, wide) * d.z * 256.0, vec2<f32>(1e-6)));
            lost = lost + 0.5 * (ocean_lost(i, mips.x) + ocean_lost(i, mips.y));
        }
    }
    var out = s;
    out.height = s.height + clamp(sum.x, -DETAIL_REACH, DETAIL_REACH);
    out.normal = normalize(vec3<f32>(s.normal.x - sum.y * s.normal.y, s.normal.y, s.normal.z - sum.z * s.normal.y));
    out.lost = s.lost + lost;
    out.fold = sum.w;
    out.lost_fold = lost;
    out.layers = layers;
    return out;
}
"#;

/// The projected grid, and the sea as `water_shade` takes it.
const OCEAN_DRAW_WGSL: &str = r#"
struct OceanVertex {
    @builtin(position) clip: vec4<f32>,
    // From the scene origin.
    @location(0) world: vec3<f32>,
    // From the anchor.
    @location(1) q: vec2<f32>,
    @location(2) cur_clip: vec4<f32>,
    @location(3) prev_clip: vec4<f32>,
};

@vertex
fn vs_ocean(@builtin(vertex_index) index: u32) -> OceanVertex {
    let columns = GRID_COLUMNS + 1u;
    let share = vec2<f32>(f32(index % columns) / f32(GRID_COLUMNS), f32(index / columns) / f32(GRID_ROWS));
    let across = ocean.corners[1].xyz - ocean.corners[0].xyz;
    let along = ocean.corners[2].xyz - ocean.corners[0].xyz;
    let h = ocean.corners[0].xyz + across * share.x + along * share.y;
    let q = h.xy / h.z;
    // How far the next vertices across and along are, on the plane.
    let sa = (across.xy - q * across.z) / (h.z * f32(GRID_COLUMNS));
    let sb = (along.xy - q * along.z) / (h.z * f32(GRID_ROWS));
    let p = ocean_fine(ocean_at(q, sa, sb), q, sa, sb);
    var out: OceanVertex;
    out.world = ocean.place.xyz + vec3<f32>(q.x, p.height, q.y);
    out.q = q;
    out.clip = u_view.view_proj * vec4<f32>(out.world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(out.world, 1.0);
    return out;
}

@fragment
fn fs_ocean(in: OceanVertex, @builtin(front_facing) above: bool) -> WaterOut {
    medium.absorption = ocean.absorption.rgb;
    medium.roughness = ocean.absorption.w;
    medium.scattering = ocean.scattering.rgb;
    medium.underside = ocean.scattering.w;
    medium.sky_share = 1.0;
    medium.sky_from = ocean.counts.z;
    let sa = dpdx(in.q);
    let sb = dpdy(in.q);
    // KEPT_OUT
    let s = ocean_fine(ocean_at(in.q, sa, sb), in.q, sa, sb);
    // At a crest's edge a pixel can fall on the triangle behind it: an eye over the sea sees its top.
    var top = above;
    if (!top) {
        let eye = u_view.camera_pos.xyz - ocean.place.xyz;
        let none = vec2<f32>(0.0);
        top = eye.y > ocean_fine(ocean_at(eye.xz, none, none), eye.xz, none, none).height;
    }
    medium.foam = ocean_white(s, in.q, max(length(sa), length(sb)));
    var out = water_shade(in.world, s.normal, s.lost, top, in.clip, in.cur_clip, in.prev_clip);
    if (ocean.detail[0].w > 0.0) {
        out.color = vec4<f32>(clamp(vec3<f32>(0.5) + 1.5 * s.layers, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }
    return out;
}
"#;

/// The draw shader's source; `masked` for a sea that stays out of the basins of [`SEA_MASK`].
fn draw_wgsl(quality: WaterQuality, masked: bool) -> String {
    // The lakes' text over the sea's own uniform.
    let falls = WATER_FALLS_WGSL
        .replace("still.counts.z", "ocean.counts.w")
        .replace("still.", "ocean.");
    let draw = if masked {
        let kept_out = "if (sea_kept_out(in.q)) {\n        discard;\n    }";
        SEA_KEPT_OUT_WGSL.to_owned() + &OCEAN_DRAW_WGSL.replace("// KEPT_OUT", kept_out)
    } else {
        OCEAN_DRAW_WGSL.to_owned()
    };
    let surface = format!(
        "{WATER_SIN_COS_WGSL}{OCEAN_SURFACE_WGSL}\
         const GRID_COLUMNS: u32 = {GRID_COLUMNS}u;\nconst GRID_ROWS: u32 = {GRID_ROWS}u;\n\
         const DETAIL_ANISOTROPY: f32 = {ANISOTROPY}.0;\nconst DETAIL_REACH: f32 = {DETAIL_REACH_M};\n\
         {OCEAN_LOST_WGSL}{OCEAN_DETAIL_WGSL}{}{}{falls}{WATER_FOAM_RUNNING_WGSL}{}{FOAM_DRAW_WGSL}{draw}",
        map_consts(),
        fold_wgsl(),
        sea_foam_wgsl(),
    );
    surface_wgsl(&surface, quality, false)
}

/// What every view's sea shares.
struct Shared {
    /// The tier `draw` was made for.
    quality: WaterQuality,
    draw: PipelineHandle,
    /// The same for a sea with a mask, once there is a basin.
    masked: Option<PipelineHandle>,
    indices: Buffer,
}

impl Shared {
    fn draw(
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
        masked: bool,
    ) -> Result<PipelineHandle, RenderError> {
        let stages = ["vs_ocean", "fs_ocean"];
        water.pipeline(
            ctx,
            OCEAN_PASS,
            &draw_wgsl(quality, masked),
            stages,
            Vec::new(),
        )
    }

    fn new(
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<Self, RenderError> {
        const _: () = assert!(MAX_WAVES == 32, "OCEAN_SET and OceanView.waves");
        let draw = Self::draw(ctx, water, quality, false)?;
        let words = grid_indices();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let indices = ctx.device.create_buffer(&BufferDesc::new(
            "env.ocean_indices",
            bytes.len() as u64,
            BufferUsage::INDEX | BufferUsage::COPY_DST,
        ))?;
        ctx.device.write_buffer(indices, 0, &bytes)?;
        Ok(Self {
            quality,
            draw,
            masked: None,
            indices,
        })
    }
}

/// Two triangles a cell, counter-clockwise from above, the nearest row first so that a crest is
/// drawn before what it hides.
fn grid_indices() -> Vec<u32> {
    let columns = GRID_COLUMNS + 1;
    let mut out = Vec::with_capacity(INDEX_COUNT as usize);
    for row in 0..GRID_ROWS {
        for column in 0..GRID_COLUMNS {
            let a = row * columns + column;
            let (b, c, d) = (a + 1, a + columns, a + columns + 1);
            out.extend([a, b, c, c, b, d]);
        }
    }
    out
}

/// The feature's sea: what the views share, and a uniform a view.
#[derive(Default)]
pub(crate) struct Ocean {
    shared: Option<Shared>,
    views: HashMap<ViewId, Buffer>,
    /// This frame's sea, when there is one that can be drawn.
    frame: Option<(OceanSurface, OceanLook)>,
    short: Option<Short>,
    detail: Option<Detail>,
    foam: Option<Foam>,
    foams: HashMap<ViewId, FoamView>,
    detail_draw: DetailDraw,
}

/// The frame's grids of short waves as a texture, one under the other.
struct Short {
    texture: Texture,
    size: [u32; 2],
    /// What it holds.
    of: Vec<Arc<[f32]>>,
}

impl Ocean {
    /// Takes the frame's sea; without one, frees every view's uniform.
    pub fn set(&mut self, device: &Device, surface: Option<OceanSurface>, look: OceanLook) {
        self.frame = surface.filter(drawable).map(|s| (s, look));
        if self.frame.is_none() {
            for (_, buffer) in self.views.drain() {
                device.destroy_buffer(buffer);
            }
            for (_, foam) in self.foams.drain() {
                foam.destroy(device);
            }
        }
        self.set_short(device);
    }

    /// Writes the grids of the frame's sea, or frees the texture of a sea that has none. A sea whose
    /// grids cannot be written is not drawn: without them it would stand where no query has it.
    fn set_short(&mut self, device: &Device) {
        let tables: Vec<_> = (self.frame.iter())
            .flat_map(|(surface, _)| tables(surface))
            .collect();
        let size = [
            tables.iter().map(|t| t.res).max().unwrap_or(0),
            tables.iter().map(|t| t.res).sum(),
        ];
        if self.short.as_ref().is_some_and(|s| s.size != size)
            && let Some(short) = self.short.take()
        {
            device.destroy_texture(short.texture);
        }
        if tables.is_empty() {
            return;
        }
        let of: Vec<_> = tables.iter().map(|t| t.heights.clone()).collect();
        let held = |s: &Short| {
            s.of.len() == of.len() && s.of.iter().zip(&of).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        if self.short.as_ref().is_some_and(held) {
            return;
        }
        let texture = match &self.short {
            Some(short) => Ok(short.texture),
            None => device.create_texture(&TextureDesc::d2(
                "env.ocean_short",
                size[0],
                size[1],
                Format::R32Float,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )),
        };
        let Ok(texture) = texture else {
            self.frame = None;
            return;
        };
        let mut row = 0;
        for table in &tables {
            let mut region = TextureRegion::full(table.res, table.res);
            region.origin[1] = row;
            row += table.res;
            let bytes: Vec<u8> = table.heights.iter().flat_map(|h| h.to_le_bytes()).collect();
            if device
                .write_texture(texture, &region, &bytes, None)
                .is_err()
            {
                self.frame = None;
                break;
            }
        }
        self.short = Some(Short { texture, size, of });
    }

    /// Whether the sea shows its layers in place of itself this frame.
    pub fn show_layers(&mut self, show: bool) {
        self.detail_draw.show = show;
    }

    pub fn has_sea(&self) -> bool {
        self.frame.is_some()
    }

    /// Makes the pipeline and the grid, the first time there is a sea, and the pipeline again when
    /// the tier changes; and sums the first `layers` layers of the sea's finest waves.
    /// `masked` is whether it may have to stay out of a basin.
    pub fn make(
        &mut self,
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
        layers: u32,
        masked: bool,
    ) -> Result<(), RenderError> {
        self.detail_draw = DetailDraw::default();
        if let Some((surface, _)) = &self.frame
            && layers > 0
            && DetailSea::any(surface)
        {
            let detail = match &mut self.detail {
                Some(detail) => detail,
                none => none.insert(Detail::new(ctx.device, ctx.shaders)?),
            };
            self.detail_draw = detail.run(ctx.device, surface, layers)?;
            if self.foam.is_none() {
                self.foam = Some(Foam::new(ctx.device, ctx.shaders, water.detail_sampler())?);
            }
        }
        match &mut self.shared {
            None => self.shared = Some(Shared::new(ctx, water, quality)?),
            Some(shared) if shared.quality != quality => {
                shared.draw = Shared::draw(ctx, water, quality, false)?;
                shared.masked = None;
                shared.quality = quality;
            }
            Some(_) => {}
        }
        if let Some(shared) = &mut self.shared
            && masked
            && shared.masked.is_none()
        {
            shared.masked = Some(Shared::draw(ctx, water, quality, true)?);
        }
        Ok(())
    }

    /// `env.ocean` for a perspective view that the sea is in.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        &mut self,
        water: &WaterShared,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        sky: MirroredSky,
        env: (Buffer, Buffer),
        feet: &[Foot],
        mask: Option<[f32; 4]>,
    ) {
        let (Some((surface, look)), Some(_)) = (&self.frame, &self.shared) else {
            return;
        };
        let [low, high] = extent(surface);
        let anchor = anchor(view.position);
        let detail = &self.detail_draw;
        let fine = if detail.on.contains(&true) {
            DETAIL_REACH_M
        } else {
            0.0
        };
        let Some(corners) = grid(view, low - fine, high + fine, anchor) else {
            return;
        };
        let origin = ctx.scene.origin();
        // A sea whose map cannot be made has no foam.
        let map = match (&self.foam, &self.detail) {
            (Some(foam), Some(layers)) if detail.fold_gain > 0.0 && detail.on.contains(&true) => {
                let foams = &mut self.foams;
                if let Entry::Vacant(none) = foams.entry(view.id)
                    && let Ok(new) = FoamView::new(ctx.device)
                {
                    none.insert(new);
                }
                foams.get_mut(&view.id).and_then(|mine| {
                    let lanes = detail_lanes(detail, anchor);
                    let what = (detail, &lanes[..]);
                    let time_s = surface.now.time_s;
                    foam.update(ctx.device, mine, layers.texture, what, anchor, time_s)
                        .ok()
                })
            }
            _ => None,
        };
        let foam_map = self.foams.get(&view.id).and_then(FoamView::map);
        let of_view = SeaView {
            foam: map,
            feet,
            mask,
        };
        let bytes = ocean_uniform(
            surface,
            look,
            &corners,
            anchor,
            origin,
            sky.code(),
            detail,
            of_view,
        );
        let Some(uniform) = self.view_buffer(ctx.device, view.id) else {
            return;
        };
        let Some(shared) = &self.shared else { return };
        let indices = shared.indices;
        let draw = SurfaceDraw {
            pass: OCEAN_PASS,
            sky,
            env,
            short: self.short.as_ref().map(|s| s.texture),
            detail: self.detail.as_ref().map(|d| d.texture),
            foam: foam_map,
            masked: mask.is_some(),
            parts: vec![SurfacePart {
                pipeline: match shared.masked {
                    Some(masked) if mask.is_some() => masked,
                    _ => shared.draw,
                },
                uniform: (uniform, bytes),
                meshes: vec![SurfaceMesh {
                    points: None,
                    indices,
                    count: INDEX_COUNT,
                }],
            }],
        };
        water.add_draw(graph, ctx, draw);
    }

    fn view_buffer(&mut self, device: &Device, view: ViewId) -> Option<Buffer> {
        if let Some(buffer) = self.views.get(&view) {
            return Some(*buffer);
        }
        let buffer = device
            .create_buffer(&BufferDesc::new(
                format!("env.ocean_view{}", view.0),
                OCEAN_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .ok()?;
        self.views.insert(view, buffer);
        Some(buffer)
    }

    pub fn views(&self) -> impl Iterator<Item = &ViewId> {
        self.views.keys()
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(foam) = self.foams.remove(&view) {
            foam.destroy(device);
        }
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees what the views share: handles are not freed on drop.
    pub fn destroy(&mut self, device: &Device) {
        if let Some(short) = self.short.take() {
            device.destroy_texture(short.texture);
        }
        for (_, foam) in self.foams.drain() {
            foam.destroy(device);
        }
        if let Some(detail) = self.detail.take() {
            detail.destroy(device);
        }
        if let Some(shared) = self.shared.take() {
            device.destroy_buffer(shared.indices);
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        OceanCascade, OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterQuery, WaterShape,
        WaterWorld,
    };
    use euc_math::{DVec3, Rng, StreamId, Vec2, WorldPos};

    use super::*;
    use crate::water_gpu::{no_short, probe};

    const PROBE: &str = r#"
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < arrayLength(&probe_in)) {
        let p = ocean_at(probe_in[id.x].xy, vec2<f32>(0.0), vec2<f32>(0.0));
        probe_out[id.x] = vec4<f32>(p.normal, p.height);
    }
}
"#;

    fn sea(level_m: f64, seed: u64, wind: [f32; 2]) -> OceanSettings {
        // The sea takes any length of direction.
        let wind = OceanWind {
            direction: Vec2::new(wind[0], wind[1]),
            speed_mps: wind[0].hypot(wind[1]),
        };
        OceanSettings::wind_sea(level_m, seed, wind)
    }

    /// The shader's height and normal at 10,000 seeded points within 1 km of the anchor, against
    /// `WaterQuery` at the same places. Prints and asserts the greatest differences.
    fn assert_agrees(name: &str, world: &WaterWorld, tick: u64, eye: WorldPos) {
        const N: usize = 10_000;
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let surface = world.ocean_surface(tick, 0.0).expect("a sea");
        let anchor = anchor(eye);
        let uniform = ocean_uniform(
            &surface,
            &OceanLook::default(),
            &Default::default(),
            anchor,
            WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            0,
            &DetailDraw::default(),
            SeaView::default(),
        );
        // Heights come from the grid's plane, `place.y`.
        let plane = f64::from(f32::from_le_bytes(uniform[4..8].try_into().unwrap()));
        let mut rng = Rng::stream(7, StreamId::from_name("env07.points"));
        let points: Vec<[f32; 2]> =
            std::iter::repeat_with(|| [0, 1].map(|_| rng.f32() * 2e3 - 1e3))
                .filter(|q| q[0].hypot(q[1]) <= 1e3)
                .take(N)
                .collect();
        let bytes: Vec<u8> = points
            .iter()
            .flat_map(|q| [q[0], q[1], 0.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();

        let mut ocean = Ocean::default();
        ocean.set(&device, Some(surface.clone()), OceanLook::default());
        let none = (ocean.short.is_none()).then(|| no_short(&device).unwrap());
        let short = ocean.short.as_ref().map(|s| s.texture).or(none);
        let got = probe(
            &device,
            &format!("{WATER_SIN_COS_WGSL}{OCEAN_SURFACE_WGSL}{PROBE}"),
            &uniform,
            short,
            &bytes,
        );

        let [low, high] = extent(&surface);
        let amplitudes = 0.5 * (high - low);
        let bound = 1e-3 * (1.0 + amplitudes);
        let mut worst = [0.0f64; 2];
        for (q, got) in points.iter().zip(&got) {
            let at = DVec3::new(
                anchor[0] + f64::from(q[0]),
                0.0,
                anchor[1] + f64::from(q[1]),
            );
            let want = world.sample(WorldPos(at), tick).unwrap();
            let height = (plane + f64::from(got[3]) - want.surface_height_m).abs();
            let normal = (euc_math::Vec3::new(got[0], got[1], got[2]) - want.normal).length();
            worst = [worst[0].max(height), worst[1].max(f64::from(normal))];
        }
        println!(
            "{name}: height within {:.2e} m of the query (bound {bound:.2e}), normal {:.2e}",
            worst[0], worst[1]
        );
        assert!(worst[0] <= bound && worst[1] <= 2e-3, "{name}: {worst:?}");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    fn world(settings: OceanSettings) -> WaterWorld {
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(settings, 0, 0).unwrap();
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
            .unwrap();
        world
    }

    #[test]
    fn the_shader_sea_is_the_queried_sea() {
        let world = world(sea(2.0, 5, [8.0, 6.0]));
        for eye in [[3.5, -7.25], [90_000.3, -64_000.9]] {
            let eye = WorldPos(DVec3::new(eye[0], 5.0, eye[1]));
            // Three days in at 60 ticks a second: phases are reduced before they are `f32`.
            for tick in [4_321, 15_552_007] {
                assert_agrees("settled", &world, tick, eye);
            }
        }
    }

    #[test]
    fn a_blending_sea_agrees_too() {
        let mut world = world(sea(2.0, 5, [8.0, 6.0]));
        world
            .set_ocean(sea(2.5, 9, [-4.0, 5.0]), 1_000, 600)
            .unwrap();
        let surface = world.ocean_surface(1_300, 0.0).unwrap();
        assert_eq!(surface.from.as_ref().map(|(_, share)| *share), Some(0.5));
        let eye = WorldPos(DVec3::new(40.0, 5.0, -12.0));
        assert_agrees("half way through a change", &world, 1_300, eye);
    }

    /// The sea's grid of short waves is read as the query reads it (ENV-33), at the origin and far
    /// out, and from two grids of different sizes while a sea changes.
    #[test]
    fn the_shader_reads_the_queried_grid() {
        let with = |res: u32, settings: OceanSettings| OceanSettings {
            cascade: Some(OceanCascade { res }),
            ..settings
        };
        let mut world = world(with(64, sea(2.0, 5, [8.0, 6.0])));
        for eye in [[3.5, -7.25], [90_000.3, -64_000.9]] {
            let eye = WorldPos(DVec3::new(eye[0], 5.0, eye[1]));
            for tick in [4_321, 15_552_007] {
                world.prepare(tick);
                assert_agrees("a grid of 64", &world, tick, eye);
            }
        }
        let other = with(256, sea(2.0, 9, [-4.0, 7.0]));
        world.set_ocean(other, 1_000, 600).unwrap();
        world.prepare(1_300);
        let eye = WorldPos(DVec3::new(40.0, 5.0, -12.0));
        assert_agrees("from a grid of 64 to one of 256", &world, 1_300, eye);
    }

    /// Every cell is drawn once: each inner edge is used once each way.
    #[test]
    fn the_grid_is_whole() {
        let indices = grid_indices();
        assert_eq!(indices.len(), INDEX_COUNT as usize);
        assert_eq!(
            indices.iter().max(),
            Some(&((GRID_ROWS + 1) * (GRID_COLUMNS + 1) - 1))
        );
        let mut edges = std::collections::BTreeMap::new();
        for [a, b, c] in indices.as_chunks::<3>().0 {
            for edge in [(a, b), (b, c), (c, a)] {
                *edges.entry(edge).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|n| *n == 1));
        let open = edges.keys().filter(|(a, b)| !edges.contains_key(&(*b, *a)));
        assert_eq!(open.count() as u32, 2 * (GRID_ROWS + GRID_COLUMNS));
    }
}
