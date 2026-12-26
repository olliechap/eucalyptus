//! The sea on the GPU (ENV-07): the queried surface drawn on a projected grid.
//!
//! `env.ocean` draws the grid as a water surface: `water_gpu.rs` has the passes' order and the
//! shading, which the lakes share.
//!
//! [`OCEAN_SURFACE_WGSL`] is `WaterQuery`'s function: height over world `(x, z)` by two Newton
//! steps, the water kernel's sine and cosine, and the same mix of two seas
//! (`ocean::twin` is its CPU copy). The waves come in a uniform buffer; the passes add no storage
//! buffer to the four the renderer's forward lighting binds.

use std::collections::HashMap;

use euc_env_water::{OceanSurface, MAX_WAVES};
use euc_renderer::{BuildContext, PrepareContext, RenderError, RenderGraph, View, ViewId};
use euc_rhi::{Buffer, BufferDesc, BufferUsage, Device, PipelineHandle};

use crate::ocean::{
    anchor, drawable, extent, grid, ocean_uniform, OceanLook, GRID_COLUMNS, GRID_ROWS,
    OCEAN_UNIFORM_BYTES,
};
use crate::settings::WaterQuality;
use crate::water_gpu::{
    surface_wgsl, MirroredSky, SurfaceDraw, SurfaceMesh, SurfacePart, WaterShared,
    WATER_SIN_COS_WGSL,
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
    // The anchor on the grid's plane, from the scene origin.
    place: vec4<f32>,
    // From the plane, the level of the sea now and of the one it turns from; that one's share.
    level: vec4<f32>,
    // Waves now, waves of the sea it turns from, the sky it mirrors (`SKY_FROM_*`).
    counts: vec4<u32>,
    // Absorption per metre, the surface's roughness.
    absorption: vec4<f32>,
    // Scattering per metre.
    scattering: vec4<f32>,
    // The grid's corners, homogeneous (x, z, w) from the anchor: near left, near right, far
    // left, far right.
    corners: array<vec4<f32>, 4>,
    // The sea now, then the one it turns from.
    waves: array<OceanWave, 64>,
};
@group(1) @binding(0) var<uniform> ocean: OceanView;

const OCEAN_SET: u32 = 32u;

struct OceanPoint {
    height: f32,
    normal: vec3<f32>,
    // The mean square slope of the waves too short for the samples.
    lost: f32,
};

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
    out.normal = normalize(cross(tz, tx));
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
    let p = ocean_at(q, sa, sb);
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
    let s = ocean_at(in.q, dpdx(in.q), dpdy(in.q));
    return water_shade(in.world, s.normal, s.lost, above, in.clip, in.cur_clip, in.prev_clip);
}
"#;

/// The draw shader's source.
fn draw_wgsl(quality: WaterQuality) -> String {
    let surface = format!(
        "{WATER_SIN_COS_WGSL}{OCEAN_SURFACE_WGSL}\
         const GRID_COLUMNS: u32 = {GRID_COLUMNS}u;\nconst GRID_ROWS: u32 = {GRID_ROWS}u;\n\
         {OCEAN_DRAW_WGSL}"
    );
    surface_wgsl(&surface, quality, false)
}

/// What every view's sea shares.
struct Shared {
    /// The tier `draw` was made for.
    quality: WaterQuality,
    draw: PipelineHandle,
    indices: Buffer,
}

impl Shared {
    fn draw(
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<PipelineHandle, RenderError> {
        let stages = ["vs_ocean", "fs_ocean"];
        water.pipeline(ctx, OCEAN_PASS, &draw_wgsl(quality), stages, Vec::new())
    }

    fn new(
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<Self, RenderError> {
        const _: () = assert!(MAX_WAVES == 32, "OCEAN_SET and OceanView.waves");
        let draw = Self::draw(ctx, water, quality)?;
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
}

impl Ocean {
    /// Takes the frame's sea; without one, frees every view's uniform.
    pub fn set(&mut self, device: &Device, surface: Option<OceanSurface>, look: OceanLook) {
        self.frame = surface.filter(drawable).map(|s| (s, look));
        if self.frame.is_none() {
            for (_, buffer) in self.views.drain() {
                device.destroy_buffer(buffer);
            }
        }
    }

    pub fn has_sea(&self) -> bool {
        self.frame.is_some()
    }

    /// Makes the pipeline and the grid, the first time there is a sea, and the pipeline again when
    /// the tier changes.
    pub fn make(
        &mut self,
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<(), RenderError> {
        match &mut self.shared {
            None => self.shared = Some(Shared::new(ctx, water, quality)?),
            Some(shared) if shared.quality != quality => {
                shared.draw = Shared::draw(ctx, water, quality)?;
                shared.quality = quality;
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// `env.ocean` for a perspective view that the sea is in.
    pub fn build(
        &mut self,
        water: &WaterShared,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        sky: MirroredSky,
        env: (Buffer, Buffer),
    ) {
        let (Some((surface, look)), Some(_)) = (&self.frame, &self.shared) else {
            return;
        };
        let [low, high] = extent(surface);
        let anchor = anchor(view.position);
        let Some(corners) = grid(view, low, high, anchor) else {
            return;
        };
        let origin = ctx.scene.origin();
        let bytes = ocean_uniform(surface, look, &corners, anchor, origin, sky.code());
        let Some(uniform) = self.view_buffer(ctx.device, view.id) else {
            return;
        };
        let Some(shared) = &self.shared else { return };
        let indices = shared.indices;
        let draw = SurfaceDraw {
            pass: OCEAN_PASS,
            sky,
            env,
            parts: vec![SurfacePart {
                pipeline: shared.draw,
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
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees what the views share: handles are not freed on drop.
    pub fn destroy(&mut self, device: &Device) {
        if let Some(shared) = self.shared.take() {
            device.destroy_buffer(shared.indices);
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{
        OceanSettings, OceanWind, WaterBody, WaterBodyId, WaterQuery, WaterShape, WaterWorld,
    };
    use euc_math::{DVec3, Rng, StreamId, Vec2, WorldPos};

    use super::*;
    use crate::water_gpu::probe;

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

        let got = probe(
            &device,
            &format!("{WATER_SIN_COS_WGSL}{OCEAN_SURFACE_WGSL}{PROBE}"),
            &uniform,
            &bytes,
        );

        let sum = |waves: &[euc_env_water::GerstnerWave]| -> f64 {
            waves.iter().map(|w| f64::from(w.amplitude_m)).sum()
        };
        let amplitudes = sum(&surface.now.waves).max(
            surface
                .from
                .as_ref()
                .map_or(0.0, |(from, _)| sum(&from.waves)),
        );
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
