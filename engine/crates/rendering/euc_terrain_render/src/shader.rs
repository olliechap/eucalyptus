//! The terrain shader: the stage `euc_materials`' terrain domain draws with (MAT-10). Group
//! 0 is the view, group 1 the terrain's tiles, group 2 the world's layers (their table and
//! maps) and group 3 the terrain material's instance.
//!
//! [`TERRAIN_WGSL`] follows a compiled Terrain material in one module. The vertex entry and
//! the depth-only fragment need nothing of the material; [`TERRAIN_DEPTH_WGSL`] puts the same
//! vertex text behind the renderer's view prelude for the shadow pipeline. The G-buffer
//! fragment finds the tile and its weights, has the material shade each layer that has
//! weight there (`mat_terrain_layer`), and blends them by the material's shares
//! (`blend_ground` in [`TERRAIN_LAYERS_WGSL`], which the virtual texture's compose stages call
//! too, TERR-06).
//!
//! A patch is drawn without a vertex buffer: vertex `n` of an instance is corner `n % 6` of
//! quad `n / 6` of the 16 × 16 grid, and the instance's entry in `patches` places the grid.
//! `terrain_vertex` is [`crate::morphed_vertex`] in WGSL; keep the two the same.

/// Vertices of one patch: 16 × 16 quads of two triangles.
pub const PATCH_VERTICES: u32 = 16 * 16 * 6;

/// Rows of the layer table a world layer has.
pub const LAYER_ROWS: usize = 3;

/// What the vertex entry and the depth-only fragment need: the tiles at group 1.
pub const TERRAIN_GEOMETRY_WGSL: &str = r#"
struct TerrainParams {
    // xyz: the window's anchor corner relative to the scene origin; w: metres per sample.
    anchor: vec4<f32>,
    // xyz: the eye levels of detail are measured from, relative to the anchor; w: the
    // fraction of each level's band spent blending.
    eye: vec4<f32>,
    ranges: array<vec4<f32>, 2>,
    // x: levels; y: window cells per side; z: debug view (1 levels, 2 weights); w: 1 where
    // the ground is read from the virtual textures (TERR-06).
    info: vec4<u32>,
    // xy: where the window's anchor is on the ground, in metres, wrapped every
    // GROUND_WRAP_M so it stays exact far from the world's origin.
    ground: vec4<f32>,
    // The virtual textures (TERR-06): xy the window's anchor in their texture coordinates,
    // z one over their side in metres. Read only where `info.w` is 1.
    vt: vec4<f32>,
};
@group(1) @binding(0) var<uniform> u_terrain: TerrainParams;
// x, z: the patch's first sample in the window; y: its level.
@group(1) @binding(1) var<storage, read> patches: array<vec4<i32>>;
// Pool slot of each window cell, row by row, or NO_TILE.
@group(1) @binding(2) var<storage, read> tile_table: array<u32>;
// x: height of quantised 0 relative to the scene origin; y: metres per height step; z and
// w: as bits, the world layer of each of the tile's eight layer slots, a byte each, 255
// for none.
@group(1) @binding(3) var<storage, read> slot_params: array<vec4<f32>>;
@group(1) @binding(4) var tile_heights: texture_2d_array<u32>;
@group(1) @binding(5) var tile_normals: texture_2d_array<f32>;
@group(1) @binding(6) var tile_quads: texture_2d_array<f32>;
// Layer weights: slots 0 to 3, then slots 4 to 7.
@group(1) @binding(7) var tile_weights_a: texture_2d_array<f32>;
@group(1) @binding(8) var tile_weights_b: texture_2d_array<f32>;

const NO_TILE: u32 = 0xffffffffu;
const TILE_QUADS: i32 = 128;
const MORPH_END: f32 = 0.999;

fn slot_of(cx: i32, cz: i32) -> u32 {
    let cells = i32(u_terrain.info.y);
    if (cx < 0 || cz < 0 || cx >= cells || cz >= cells) {
        return NO_TILE;
    }
    return tile_table[u32(cz * cells + cx)];
}

// Height at a window sample relative to the scene origin, and whether a tile holds it. A
// sample on a tile edge belongs to any resident tile it touches.
fn sample_height(x: i32, z: i32) -> vec2<f32> {
    let cx = x >> 7u;
    let cz = z >> 7u;
    let lx = x & 127;
    let lz = z & 127;
    for (var dz = 0; dz < 2; dz = dz + 1) {
        if (dz == 1 && lz != 0) {
            break;
        }
        for (var dx = 0; dx < 2; dx = dx + 1) {
            if (dx == 1 && lx != 0) {
                break;
            }
            let slot = slot_of(cx - dx, cz - dz);
            if (slot != NO_TILE) {
                let texel = vec2<i32>(lx + dx * TILE_QUADS, lz + dz * TILE_QUADS);
                let q = textureLoad(tile_heights, texel, i32(slot), 0).x;
                let p = slot_params[slot];
                return vec2<f32>(p.x + f32(q) * p.y, 1.0);
            }
        }
    }
    return vec2<f32>(0.0, 0.0);
}

fn lod_range(level: i32) -> f32 {
    let l = min(level, i32(u_terrain.info.x) - 1);
    return u_terrain.ranges[l / 4][l % 4];
}

fn morph_amount(level: i32, distance: f32) -> f32 {
    let end = lod_range(level);
    var previous = 0.0;
    if (level > 0) {
        previous = lod_range(level - 1);
    }
    let start = end - (end - previous) * u_terrain.eye.w;
    return clamp((distance - start) / max(end * MORPH_END - start, 1e-6), 0.0, 1.0);
}

// Where the vertex at window sample (x, z) of a patch of `level` goes, in metres from the
// anchor (y from the scene origin), and whether it is on a tile.
fn terrain_vertex(level: i32, x0: i32, z0: i32) -> vec4<f32> {
    let spacing = u_terrain.anchor.w;
    var x = x0;
    var z = z0;
    let first = sample_height(x, z);
    if (first.y == 0.0) {
        return vec4<f32>(f32(x) * spacing, 0.0, f32(z) * spacing, 0.0);
    }
    var pos = vec3<f32>(f32(x) * spacing, first.x, f32(z) * spacing);
    let levels = i32(u_terrain.info.x);
    for (var l = level; l < levels - 1; l = l + 1) {
        let k = morph_amount(l, distance(pos, u_terrain.eye.xyz));
        if (k <= 0.0) {
            break;
        }
        let mask = ~((2 << u32(l)) - 1);
        let cx = x & mask;
        let cz = z & mask;
        let coarse_height = sample_height(cx, cz);
        if (coarse_height.y == 0.0) {
            break;
        }
        let coarse = vec3<f32>(f32(cx) * spacing, coarse_height.x, f32(cz) * spacing);
        if (k < 1.0) {
            pos = pos + (coarse - pos) * k;
            break;
        }
        x = cx;
        z = cz;
        pos = coarse;
    }
    return vec4<f32>(pos, 1.0);
}

struct TerrainVsOut {
    @builtin(position) clip: vec4<f32>,
    // Where the fragment is, in window samples.
    @location(0) sample_pos: vec2<f32>,
    @location(1) cur_clip: vec4<f32>,
    @location(2) prev_clip: vec4<f32>,
    @location(3) @interpolate(flat) level: u32,
    // Relative to the scene origin.
    @location(4) world: vec3<f32>,
};

@vertex
fn vs_terrain(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> TerrainVsOut {
    let tile_patch = patches[instance];
    let quad = i32(vertex / 6u);
    let corner = vertex % 6u;
    // Two triangles split along the diagonal from (i + 1, j) to (i, j + 1), front faces
    // anticlockwise seen from above: (0,0) (0,1) (1,0), then (1,0) (0,1) (1,1).
    var di = 0;
    var dj = 0;
    if (corner == 2u || corner == 3u || corner == 5u) {
        di = 1;
    }
    if (corner == 1u || corner == 4u || corner == 5u) {
        dj = 1;
    }
    let step = 1 << u32(tile_patch.y);
    let x = tile_patch.x + (quad % 16 + di) * step;
    let z = tile_patch.z + (quad / 16 + dj) * step;
    let placed = terrain_vertex(tile_patch.y, x, z);
    let world = u_terrain.anchor.xyz + placed.xyz;
    var out: TerrainVsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * vec4<f32>(world, 1.0);
    out.sample_pos = placed.xz / u_terrain.anchor.w;
    out.level = u32(tile_patch.y);
    out.world = world;
    return out;
}

struct TileTexel {
    slot: u32,
    // Position in the tile, in samples, 0 to 128.
    local: vec2<f32>,
};

// The tile under a fragment, or NO_TILE.
fn tile_under(sample_pos: vec2<f32>) -> TileTexel {
    let cell = vec2<i32>(floor(sample_pos / f32(TILE_QUADS)));
    var out: TileTexel;
    out.slot = slot_of(cell.x, cell.y);
    out.local = clamp(sample_pos - vec2<f32>(cell * TILE_QUADS), vec2<f32>(0.0), vec2<f32>(128.0));
    return out;
}

// True where the fragment is off every tile or in a cut-out quad.
fn cut_out(texel: TileTexel) -> bool {
    if (texel.slot == NO_TILE) {
        return true;
    }
    let quad = min(vec2<i32>(texel.local), vec2<i32>(TILE_QUADS - 1));
    let info = u32(round(textureLoad(tile_quads, quad, i32(texel.slot), 0).x * 255.0));
    return (info & 128u) != 0u;
}

// Depth only, for shadow views: the same cut-outs.
@fragment
fn fs_terrain_depth(in: TerrainVsOut) {
    if (cut_out(tile_under(in.sample_pos))) {
        discard;
    }
}
"#;

/// The layers at group 2 and the blend of a tile's layers at a point (`blend_ground`), which
/// the per-pixel fragment and the virtual texture composer (TERR-06) share, so the two cannot
/// drift. It follows a Terrain material's module and [`TERRAIN_GEOMETRY_WGSL`].
pub const TERRAIN_LAYERS_WGSL: &str = r#"
// Three rows a world layer: (colour, roughness); (blend contrast, tiling in metres, the
// window anchor's place in the layer's tiling, in repeats); (as bits: which maps the layer
// has in bits 0 to 2, bit 3 where it refuses water and bit 4 snow, and the maps' array layer in
// bits 8 to 15, -, -, -).
struct LayerTable {
    rows: array<vec4<f32>, 48>,
};
@group(2) @binding(0) var<uniform> u_layers: LayerTable;
// Every layer's maps, an array layer each: colour (sRGB), tangent-space normal, and
// occlusion, roughness, metallic and height.
@group(2) @binding(1) var layer_base_color: texture_2d_array<f32>;
@group(2) @binding(2) var layer_normal: texture_2d_array<f32>;
@group(2) @binding(3) var layer_surface: texture_2d_array<f32>;
@group(2) @binding(4) var layer_sampler: sampler;

// The terrain domain's contract: map `map` of the world's layer `layer` at `uv`, or the
// map's neutral value for a layer without it.
fn terrain_layer_texel(map: u32, layer: u32, uv: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>) -> vec4<f32> {
    let info = bitcast<u32>(u_layers.rows[layer * 3u + 2u].x);
    let slice = i32((info >> 8u) & 255u);
    if (map == TERRAIN_MAP_BASE_COLOR) {
        if ((info & 1u) == 0u) {
            return vec4<f32>(1.0);
        }
        return textureSampleGrad(layer_base_color, layer_sampler, uv, slice, uv_dx, uv_dy);
    }
    if (map == TERRAIN_MAP_NORMAL) {
        if ((info & 2u) == 0u) {
            return vec4<f32>(0.5, 0.5, 1.0, 1.0);
        }
        return textureSampleGrad(layer_normal, layer_sampler, uv, slice, uv_dx, uv_dy);
    }
    if ((info & 4u) == 0u) {
        return vec4<f32>(1.0, 1.0, 0.0, 0.5);
    }
    return textureSampleGrad(layer_surface, layer_sampler, uv, slice, uv_dx, uv_dy);
}

// euc_math's octahedral normal, 8 bits an axis.
fn tile_normal_at(texel: vec2<i32>, slot: u32) -> vec3<f32> {
    let e = textureLoad(tile_normals, texel, i32(slot), 0).xy * 2.0 - 1.0;
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// The cooked normals around the fragment, blended.
fn tile_normal(texel: TileTexel) -> vec3<f32> {
    let base = min(vec2<i32>(texel.local), vec2<i32>(TILE_QUADS - 1));
    let f = texel.local - vec2<f32>(base);
    let n00 = tile_normal_at(base, texel.slot);
    let n10 = tile_normal_at(base + vec2<i32>(1, 0), texel.slot);
    let n01 = tile_normal_at(base + vec2<i32>(0, 1), texel.slot);
    let n11 = tile_normal_at(base + vec2<i32>(1, 1), texel.slot);
    return normalize(mix(mix(n00, n10, f.x), mix(n01, n11, f.x), f.y));
}

// One weight plane around the fragment, blended like the normals.
fn plane_weights(plane: texture_2d_array<f32>, texel: TileTexel) -> vec4<f32> {
    let base = min(vec2<i32>(texel.local), vec2<i32>(TILE_QUADS - 1));
    let f = texel.local - vec2<f32>(base);
    let slot = i32(texel.slot);
    let w00 = textureLoad(plane, base, slot, 0);
    let w10 = textureLoad(plane, base + vec2<i32>(1, 0), slot, 0);
    let w01 = textureLoad(plane, base + vec2<i32>(0, 1), slot, 0);
    let w11 = textureLoad(plane, base + vec2<i32>(1, 1), slot, 0);
    return mix(mix(w00, w10, f.x), mix(w01, w11, f.x), f.y);
}

fn level_colour(level: u32) -> vec3<f32> {
    var hues = array<vec3<f32>, 8>(
        vec3<f32>(0.9, 0.1, 0.1), vec3<f32>(0.9, 0.5, 0.1), vec3<f32>(0.9, 0.9, 0.1),
        vec3<f32>(0.1, 0.8, 0.1), vec3<f32>(0.1, 0.8, 0.8), vec3<f32>(0.1, 0.3, 0.9),
        vec3<f32>(0.6, 0.1, 0.9), vec3<f32>(0.9, 0.1, 0.7),
    );
    return hues[min(level, 7u)];
}

// What the fragment hands the material for every layer.
struct TerrainGround {
    s: SurfaceContext,
    // Metres from the window's anchor, and their one-pixel differences.
    at: vec2<f32>,
    at_dx: vec2<f32>,
    at_dy: vec2<f32>,
};

// The shares gathered by `shade_layers`: the layers that refuse water, those that refuse snow,
// and all of them (ENV-35).
var<private> terrain_refused: vec3<f32>;

// The shares of water and snow the last blended ground takes, 0 to 1. Exactly 1 where no layer
// refuses any, and on unpainted ground.
fn ground_takes() -> vec2<f32> {
    return 1.0 - terrain_refused.xy / max(terrain_refused.z, 1e-6);
}

// The standard model's word for ground that takes these shares: what it refuses, in sevenths
// (euc_renderer's `refusal_param`).
fn ground_word(takes: vec2<f32>) -> f32 {
    let r = vec2<u32>(round((1.0 - clamp(takes, vec2<f32>(0.0), vec2<f32>(1.0))) * 7.0));
    return gb_model_word(0u, r.x | (r.y << 3u));
}

// Shades four layer slots and adds them to `blend`. `ids` holds the slots' world layers, a
// byte each, 255 for none.
fn shade_layers(weights: vec4<f32>, ids: u32, ground: TerrainGround, blend: ptr<function, MatTerrainBlend>) {
    for (var k = 0u; k < 4u; k = k + 1u) {
        let id = (ids >> (8u * k)) & 255u;
        let weight = weights[k];
        if (id == 255u || weight <= 0.0) {
            continue;
        }
        let surface = u_layers.rows[id * 3u];
        let placing = u_layers.rows[id * 3u + 1u];
        let per_metre = 1.0 / placing.y;
        var layer: MatTerrainLayer;
        layer.index = id;
        layer.weight = weight;
        layer.color = surface.rgb;
        layer.roughness = surface.a;
        layer.uv = placing.zw + ground.at * per_metre;
        layer.uv_dx = ground.at_dx * per_metre;
        layer.uv_dy = ground.at_dy * per_metre;
        let shaded = mat_terrain_layer(ground.s, layer);
        let share = mat_terrain_share(weight, placing.x, shaded.height);
        mat_terrain_add(blend, shaded, share);
        let info = bitcast<u32>(u_layers.rows[id * 3u + 2u].x);
        terrain_refused = terrain_refused + share * vec3<f32>(f32((info >> 3u) & 1u), f32((info >> 4u) & 1u), 1.0);
    }
}

// The layers of the tile under `texel` blended at `ground`: every layer with weight there
// shaded by the material and averaged by its share.
fn blend_ground(texel: TileTexel, ground: TerrainGround) -> MatTerrainSurface {
    let params = slot_params[texel.slot];
    let ids_a = bitcast<u32>(params.z);
    let ids_b = bitcast<u32>(params.w);
    var blend: MatTerrainBlend;
    terrain_refused = vec3<f32>(0.0);
    shade_layers(plane_weights(tile_weights_a, texel), ids_a, ground, &blend);
    // Most tiles have four layers or fewer: the second plane is read only when used.
    if (ids_b != 0xffffffffu) {
        shade_layers(plane_weights(tile_weights_b, texel), ids_b, ground, &blend);
    }
    return mat_terrain_finish(blend);
}
"#;

/// The per-pixel G-buffer fragment, `fs_terrain`. It follows [`TERRAIN_LAYERS_WGSL`].
pub const TERRAIN_SURFACE_WGSL: &str = r#"
@fragment
fn fs_terrain(in: TerrainVsOut) -> MatTerrainOut {
    // Screen differences first: they may not be taken after a branch.
    var ground: TerrainGround;
    ground.at = in.sample_pos * u_terrain.anchor.w;
    ground.at_dx = dpdx(ground.at);
    ground.at_dy = dpdy(ground.at);
    let world_dx = dpdx(in.world);
    let world_dy = dpdy(in.world);
    let texel = tile_under(in.sample_pos);
    if (cut_out(texel)) {
        discard;
    }
    let n = tile_normal(texel);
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

    var surface = blend_ground(texel, ground);
    if (u_terrain.info.z == 1u) {
        surface.base_color = level_colour(in.level);
    } else if (u_terrain.info.z == 2u) {
        surface.base_color = plane_weights(tile_weights_a, texel).rgb;
    }
    var out = mat_terrain_gbuffer(surface, mat_terrain_normal(n, surface.normal), in.cur_clip, in.prev_clip);
    out.emissive.a = ground_word(ground_takes());
    return out;
}
"#;

/// The stage's text after a Terrain material's module: the tiles, the layers, then the
/// per-pixel surface.
pub fn terrain_wgsl() -> String {
    format!("{TERRAIN_GEOMETRY_WGSL}{TERRAIN_LAYERS_WGSL}{TERRAIN_SURFACE_WGSL}")
}
