//! The terrain shader. Group 0 is the view; group 1 is the terrain's own data.
//!
//! A patch is drawn without a vertex buffer: vertex `n` of an instance is corner `n % 6` of
//! quad `n / 6` of the 16 × 16 grid, and the instance's entry in `patches` places the grid.
//! `terrain_vertex` is [`crate::morphed_vertex`] in WGSL; keep the two the same.

/// Vertices of one patch: 16 × 16 quads of two triangles.
pub const PATCH_VERTICES: u32 = 16 * 16 * 6;

pub const TERRAIN_WGSL: &str = r#"
struct TerrainParams {
    // xyz: the window's anchor corner relative to the scene origin; w: metres per sample.
    anchor: vec4<f32>,
    // xyz: the eye levels of detail are measured from, relative to the anchor; w: the
    // fraction of each level's band spent blending.
    eye: vec4<f32>,
    ranges: array<vec4<f32>, 2>,
    // x: levels; y: window cells per side; z: debug view (1 levels, 2 weights).
    info: vec4<u32>,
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
// Two rows a world layer: (colour, roughness), then (blend contrast, tiling, -, -).
struct LayerTable {
    rows: array<vec4<f32>, 32>,
};
@group(1) @binding(9) var<uniform> u_layers: LayerTable;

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

const UNPAINTED: vec4<f32> = vec4<f32>(0.35, 0.35, 0.35, 0.9);
const CONTRAST_POWER: f32 = 8.0;

// Adds four layer slots' shares to `sum` (colour times share, roughness times share) and
// returns the shares' total. `ids` holds the slots' world layers, a byte each.
fn add_layers(weights: vec4<f32>, ids: u32, sum: ptr<function, vec4<f32>>) -> f32 {
    var total = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let id = (ids >> (8u * k)) & 255u;
        let weight = weights[k];
        if (id == 255u || weight <= 0.0) {
            continue;
        }
        let surface = u_layers.rows[id * 2u];
        let share = pow(weight, 1.0 + CONTRAST_POWER * u_layers.rows[id * 2u + 1u].x);
        *sum = *sum + surface * share;
        total = total + share;
    }
    return total;
}

// The colour (rgb) and roughness (a) of the tile's layers at the fragment.
fn blend_layers(texel: TileTexel) -> vec4<f32> {
    let params = slot_params[texel.slot];
    let ids_a = bitcast<u32>(params.z);
    let ids_b = bitcast<u32>(params.w);
    var sum = vec4<f32>(0.0);
    var total = add_layers(plane_weights(tile_weights_a, texel), ids_a, &sum);
    // Most tiles have four layers or fewer: the second plane is read only when used.
    if (ids_b != 0xffffffffu) {
        total = total + add_layers(plane_weights(tile_weights_b, texel), ids_b, &sum);
    }
    if (total <= 0.0) {
        return UNPAINTED;
    }
    return sum / total;
}

fn terrain_oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}

// The G-buffer's normal encoding (euc_renderer's `oct_encode`).
fn terrain_oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    return select(terrain_oct_wrap(p), p, n.z >= 0.0);
}

struct TerrainGBuffer {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

fn level_colour(level: u32) -> vec3<f32> {
    var hues = array<vec3<f32>, 8>(
        vec3<f32>(0.9, 0.1, 0.1), vec3<f32>(0.9, 0.5, 0.1), vec3<f32>(0.9, 0.9, 0.1),
        vec3<f32>(0.1, 0.8, 0.1), vec3<f32>(0.1, 0.8, 0.8), vec3<f32>(0.1, 0.3, 0.9),
        vec3<f32>(0.6, 0.1, 0.9), vec3<f32>(0.9, 0.1, 0.7),
    );
    return hues[min(level, 7u)];
}

@fragment
fn fs_terrain(in: TerrainVsOut) -> TerrainGBuffer {
    let texel = tile_under(in.sample_pos);
    if (cut_out(texel)) {
        discard;
    }
    var out: TerrainGBuffer;
    let surface = blend_layers(texel);
    var colour = surface.rgb;
    if (u_terrain.info.z == 1u) {
        colour = level_colour(in.level);
    } else if (u_terrain.info.z == 2u) {
        colour = plane_weights(tile_weights_a, texel).rgb;
    }
    // Alpha is the occlusion.
    out.albedo = vec4<f32>(colour, 1.0);
    // Normal, roughness, metallic.
    out.normal_material = vec4<f32>(terrain_oct_encode(tile_normal(texel)), surface.a, 0.0);
    // No emission; the standard shading model.
    out.emissive = vec4<f32>(0.0, 0.0, 0.0, gb_model_word(0u, 0u));
    let cur = in.cur_clip.xy / in.cur_clip.w;
    let prev = in.prev_clip.xy / in.prev_clip.w;
    out.motion = (cur - prev) * vec2<f32>(0.5, -0.5);
    // Terrain is not an instance of the GPU scene.
    out.ids = 0u;
    return out;
}

// Depth only, for shadow views: the same cut-outs.
@fragment
fn fs_terrain_depth(in: TerrainVsOut) {
    if (cut_out(tile_under(in.sample_pos))) {
        discard;
    }
}
"#;
