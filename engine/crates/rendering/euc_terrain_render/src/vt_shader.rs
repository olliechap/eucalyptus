//! The terrain virtual texture's shaders (TERR-06): the compose stages that draw a page of
//! the three textures, and the G-buffer fragment that reads them.
//!
//! Both follow a Terrain material's module, [`crate::TERRAIN_GEOMETRY_WGSL`] and
//! [`crate::TERRAIN_LAYERS_WGSL`], and blend a point's layers with the same `blend_ground`
//! the per-pixel fragment calls: a composed texel and a per-pixel fragment at the same ground
//! and footprint are the same blend.
//!
//! A compose stage binds group 1 with the tile pool's own layout, but with the composer's
//! buffers: its `TerrainParams` (below), its table of the cells under the textures' area in
//! place of the window's, and its page records in place of the patches. Its group 2 holds a
//! layer table whose tiling places are taken at the compose table's corner.

/// The share of the area's side, along its edge, that blends per pixel (`VT_EDGE` in
/// [`TERRAIN_VT_SURFACE_WGSL`]).
pub const VT_EDGE: f64 = 0.03125;

/// The compose stages' text. The composer's `u_terrain` reads:
/// - `anchor.w` metres per sample, `anchor.xz` where the textures' area starts, in metres from
///   the compose table's corner;
/// - `eye.x` the area's side in metres;
/// - `info.y` the compose table's cells per side;
/// - `ground.xy` the compose table's corner on the ground, wrapped as the window's is.
///
/// `patches` holds two rows a page: (the slot's first atlas texel, the mip texel it is), then
/// (the mip's size, the mip, 0). One fullscreen triangle a page, scissored to its slot; each
/// fragment is one texel of the slot, border included, clamped at the texture's edge.
pub const TERRAIN_COMPOSE_WGSL: &str = r#"
struct ComposeVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) page: vec4<i32>,
    @location(1) @interpolate(flat) mip: vec4<i32>,
};

@vertex
fn vs_terrain_compose(@builtin(vertex_index) i: u32, @builtin(instance_index) page: u32) -> ComposeVsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: ComposeVsOut;
    out.clip = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.page = patches[page * 2u];
    out.mip = patches[page * 2u + 1u];
    return out;
}

// The blended surface at the centre of the texel a compose fragment draws.
fn compose_surface(in: ComposeVsOut) -> MatTerrainSurface {
    let local = vec2<i32>(floor(in.clip.xy)) - in.page.xy;
    let size = in.mip.xy;
    let t = clamp(in.page.zw + local, vec2<i32>(0), size - vec2<i32>(1));
    let metres = vec2<f32>(u_terrain.eye.x) / vec2<f32>(size);
    var ground: TerrainGround;
    // The textures wrap every side: texel `t` holds the ground whose distance from the area's
    // start, less the start's own place in the texture (`eye.yz`), is `t`, modulo the side.
    let side = u_terrain.eye.x;
    let d = (vec2<f32>(t) + 0.5) * metres - u_terrain.eye.yz;
    ground.at = u_terrain.anchor.xz + d - floor(d / side) * side;
    ground.at_dx = vec2<f32>(metres.x, 0.0);
    ground.at_dy = vec2<f32>(0.0, metres.y);
    let texel = tile_under(ground.at / u_terrain.anchor.w);
    if (texel.slot == NO_TILE) {
        // No tile yet: unpainted ground, drawn again when one arrives.
        var none: MatTerrainBlend;
        return mat_terrain_finish(none);
    }
    let n = tile_normal(texel);
    // A composed page is the same from every view: the material sees the ground from
    // straight above, at time 0, at a position relative to the compose table's corner.
    ground.s.uv = u_terrain.ground.xy + ground.at;
    ground.s.uv1 = ground.s.uv;
    ground.s.world_position = vec3<f32>(ground.at.x, 0.0, ground.at.y);
    ground.s.normal = n;
    ground.s.view_dir = n;
    ground.s.time = 0.0;
    ground.s.uv_dx = ground.at_dx;
    ground.s.uv_dy = ground.at_dy;
    ground.s.uv1_dx = ground.at_dx;
    ground.s.uv1_dy = ground.at_dy;
    ground.s.world_dx = vec3<f32>(ground.at_dx.x, 0.0, ground.at_dx.y);
    ground.s.world_dy = vec3<f32>(ground.at_dy.x, 0.0, ground.at_dy.y);
    ground.s.color = vec4<f32>(1.0);
    ground.s.particle = vec4<f32>(0.0);
    ground.s.frame_size = vec2<f32>(1.0);
    return blend_ground(texel, ground);
}

// Albedo (linear; the target is sRGB) with the blend's height in alpha.
@fragment
fn fs_terrain_vt_albedo(in: ComposeVsOut) -> @location(0) vec4<f32> {
    let s = compose_surface(in);
    return vec4<f32>(s.base_color, s.height);
}

// The blend's tangent-space normal, before normalising, at 0.5 + 0.5 v, and the share of the
// water the ground takes in alpha (ENV-35).
@fragment
fn fs_terrain_vt_normal(in: ComposeVsOut) -> @location(0) vec4<f32> {
    let s = compose_surface(in);
    return vec4<f32>(clamp(s.normal * 0.5 + 0.5, vec3<f32>(0.0), vec3<f32>(1.0)), ground_takes().x);
}

// Occlusion, roughness and metallic, and the share of the snow the ground takes in alpha.
@fragment
fn fs_terrain_vt_orm(in: ComposeVsOut) -> @location(0) vec4<f32> {
    let s = compose_surface(in);
    return vec4<f32>(s.occlusion, s.roughness, s.metallic, ground_takes().y);
}
"#;

/// The G-buffer fragment that reads the virtual textures, `fs_terrain_vt`, with their
/// bindings in group 1 after the tiles'. It follows [`crate::TERRAIN_LAYERS_WGSL`],
/// `euc_renderer_vt`'s `VT_WGSL` and `VT_FEEDBACK_WGSL`. Where `info.w` is 0 (no virtual
/// textures bound yet), outside the textures' area, and in a band of [`VT_EDGE`] of its side
/// along its edge, it blends per pixel, as `fs_terrain` does.
///
/// Feedback: each frame one of the three textures writes, frame by frame in turn, as a
/// material with several virtual textures does; the three are the same size, so each asks for
/// the same pages.
pub const TERRAIN_VT_SURFACE_WGSL: &str = r#"
// The band along the area's edge, as a share of its side, that blends per pixel: there the
// textures' wrap puts the far side's ground beside the near side's.
const VT_EDGE: f32 = 0.03125;

@group(1) @binding(9) var vt_samp: sampler;
@group(1) @binding(10) var<storage, read_write> vt_feedback_buf: VtFeedbackBuffer;
@group(1) @binding(11) var<uniform> vt_albedo_p: VtParams;
@group(1) @binding(12) var<uniform> vt_normal_p: VtParams;
@group(1) @binding(13) var<uniform> vt_orm_p: VtParams;
@group(1) @binding(14) var vt_albedo_table: texture_2d<u32>;
@group(1) @binding(15) var vt_normal_table: texture_2d<u32>;
@group(1) @binding(16) var vt_orm_table: texture_2d<u32>;
// The sRGB atlas (albedo), then the linear one, which the normal and ORM textures share.
@group(1) @binding(17) var vt_atlas_srgb: texture_2d<f32>;
@group(1) @binding(18) var vt_atlas_linear: texture_2d<f32>;

// What the ground takes of water and snow, as `vt_surface` read it.
var<private> vt_takes: vec2<f32>;

// The surface the virtual textures hold at `uv`, and this frame's feedback for pixel `px`.
fn vt_surface(uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>, px: vec2<u32>) -> MatTerrainSurface {
    let f = vt_footprint(vt_albedo_p, ddx, ddy);
    let a = vt_sample_footprint(vt_albedo_p, vt_albedo_table, vt_atlas_srgb, vt_samp, uv, f);
    let nm = vt_sample_footprint(vt_normal_p, vt_normal_table, vt_atlas_linear, vt_samp, uv, f);
    let orm = vt_sample_footprint(vt_orm_p, vt_orm_table, vt_atlas_linear, vt_samp, uv, f);
    let h = vt_feedback_buf.header;
    let i = vt_feedback_slot(h, px);
    if (i >= 0) {
        let k = h.frame % 3u;
        var w = vt_feedback_lod(vt_albedo_p, uv, f.lod);
        w.x = select(select(vt_albedo_p.vt_index, vt_normal_p.vt_index, k == 1u), vt_orm_p.vt_index, k == 2u);
        vt_feedback_buf.words[u32(i)] = w.x;
        vt_feedback_buf.words[u32(i) + 1u] = w.y;
    }
    var out: MatTerrainSurface;
    out.base_color = a.rgb;
    out.height = a.a;
    out.normal = nm.xyz * 2.0 - 1.0;
    out.occlusion = orm.r;
    out.roughness = orm.g;
    out.metallic = orm.b;
    vt_takes = vec2<f32>(nm.a, orm.a);
    return out;
}

@fragment
fn fs_terrain_vt(in: TerrainVsOut) -> MatTerrainOut {
    // Screen differences first: they may not be taken after a branch.
    var ground: TerrainGround;
    ground.at = in.sample_pos * u_terrain.anchor.w;
    ground.at_dx = dpdx(ground.at);
    ground.at_dy = dpdy(ground.at);
    let world_dx = dpdx(in.world);
    let world_dy = dpdy(in.world);
    // Where the fragment is in the area (0 to 1 inside it), then in the wrapped textures.
    let vt_rel = u_terrain.vt.xy + ground.at * u_terrain.vt.z;
    let vt_uv = u_terrain.ground.zw + vt_rel;
    let vt_dx = ground.at_dx * u_terrain.vt.z;
    let vt_dy = ground.at_dy * u_terrain.vt.z;
    let texel = tile_under(in.sample_pos);
    if (cut_out(texel)) {
        discard;
    }
    let n = tile_normal(texel);
    var surface: MatTerrainSurface;
    var takes: vec2<f32>;
    let inside = all(vt_rel > vec2<f32>(VT_EDGE)) && all(vt_rel < vec2<f32>(1.0 - VT_EDGE));
    if (u_terrain.info.w == 1u && inside) {
        surface = vt_surface(vt_uv, vt_dx, vt_dy, vec2<u32>(in.clip.xy));
        takes = vt_takes;
    } else {
        ground.s.uv = u_terrain.ground.xy + ground.at;
        ground.s.uv1 = ground.s.uv;
        ground.s.world_position = in.world;
        ground.s.normal = n;
        ground.s.view_dir = mat_view_dir(in.world);
        ground.s.time = u_view.params.z;
        ground.s.uv_dx = ground.at_dx;
        ground.s.uv_dy = ground.at_dy;
        ground.s.uv1_dx = ground.at_dx;
        ground.s.uv1_dy = ground.at_dy;
        ground.s.world_dx = world_dx;
        ground.s.world_dy = world_dy;
        ground.s.color = vec4<f32>(1.0);
        ground.s.particle = vec4<f32>(0.0);
        ground.s.frame_size = vec2<f32>(1.0);
        surface = blend_ground(texel, ground);
        takes = ground_takes();
    }
    if (u_terrain.info.z == 1u) {
        surface.base_color = level_colour(in.level);
    } else if (u_terrain.info.z == 2u) {
        surface.base_color = plane_weights(tile_weights_a, texel).rgb;
    }
    var out = mat_terrain_gbuffer(surface, mat_terrain_normal(n, surface.normal), in.cur_clip, in.prev_clip);
    out.emissive.a = ground_word(takes);
    return out;
}
"#;
