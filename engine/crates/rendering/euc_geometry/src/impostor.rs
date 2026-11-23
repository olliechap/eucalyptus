//! Impostor rendering (GEOM-16): cooked impostors (`MIMP`, GEOM-05) drawn into the G-buffer.
//!
//! A registered [`Impostor`] is three atlases of an object seen from a grid of directions
//! ([`euc_geometry_format::impostor`]). Each placement of one is drawn as one quad facing the
//! camera. Per pixel the quad casts the view ray into the object's own space and, for each of
//! the three frames around the direction to the camera ([`frames_around`], whose WGSL port is
//! [`IMPOSTOR_FRAMES_WGSL`]), meets the ray with the frame's plane, steps once to the surface
//! the frame's depth gives (depth parallax), and reads the frame there. The three are blended
//! by their weights and coverage: base colour, the normal turned back into world space,
//! roughness and metallic, and the surface's depth, so the object is lit and depth-tested like
//! a mesh. Coverage below a half drops the pixel.
//!
//! Placements come in groups keyed by the caller ([`Impostors::set_group`]): a world
//! partition HLOD proxy's impostors are one group, keyed by its cell, faded as a whole with
//! [`Impostors::set_opacity`] (a screen-door fade). Every main view culls the placements
//! against its frustum on the CPU and draws the rest, one instanced draw per impostor.
//! `geo.imposters` turns the feature on and off.
//!
//! Shadows (GEOM-22): every shadow view culls the placements against its own frustum and draws
//! their depth into `SHADOW_DEPTH` with a depth-only stage of the same shader, so the same
//! frames, parallax, coverage test and screen-door fade decide what casts. The light's side is
//! the orthographic view's axis, the level is the one whose texels are about a shadow texel,
//! and the depth moves away from the light by a bias in shadow texels
//! ([`IMPOSTOR_SHADOW_CONSTANT_TEXELS`] plus the slope term of a mesh caster's raster bias),
//! because a fragment that writes its depth gets no raster bias. `geo.imposter_shadows` turns
//! the shadows off alone.
//!
//! Ranges and scopes (TERR-18): a group can have a draw distance range ([`ImpostorRange`],
//! [`Impostors::set_range`]), tested per placement by the same CPU cull, so a GPU scene
//! instance drawn to a distance and its impostor drawn from it hand over at one distance; and
//! callers that share a table key their groups in scopes of their own ([`Impostors::scoped`]).
//!
//! Not here yet: GPU culling of placements at volume (GEOM-23) and switching a GPU scene
//! instance to its impostor past an impostor distance on the GPU, with a cross-fade (GEOM-24).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_geometry_format::impostor::{frames_around, FrameWeight, Impostor, PlaneFormat};
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{gbuffer_uses, ready_pipeline};
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    BuildContext, InsertionPoint, Mat4Ext, PassKind, PrepareContext, Projection, RenderError,
    RenderFeature, RenderGraph, ResourceUse, UseKind, View, ViewKind, GBUFFER_ALBEDO,
    GBUFFER_COLORS, GBUFFER_DEPTH, SHADOW_DEPTH, SHADOW_SLOPE_BIAS,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, CullMode, DepthState, Device,
    Format, GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, RasterState, RhiError,
    Sampler, SamplerDesc, SamplerKind, ShaderStages, StoreOp, Texture, TextureDesc, TextureUsage,
};

/// The setting that turns impostor drawing on (live).
pub const IMPOSTERS: &str = "geo.imposters";
/// The setting that turns impostor shadows on (live). Off, shadow views draw no impostor.
pub const IMPOSTER_SHADOWS: &str = "geo.imposter_shadows";
/// The impostor pass's name in the frame graph.
pub const IMPOSTOR_PASS: &str = "geometry.impostors";
/// The impostor pass of a shadow view.
pub const IMPOSTOR_SHADOW_PASS: &str = "geometry.impostors.shadow";
/// The constant part of an impostor's shadow bias, in shadow texels. A mesh caster needs none
/// (`SHADOW_CONSTANT_BIAS` is 0) because its depth is exact; an impostor's depth is the blend
/// of three frames' one-step parallax, good to about a texel.
pub const IMPOSTOR_SHADOW_CONSTANT_TEXELS: f32 = 1.5;
/// Bytes of one drawn placement: centre and radius, rotation, scale and opacity.
const INSTANCE_STRIDE: u64 = 48;
/// Bytes of an impostor's parameters: frames, layout, frame texels, levels; the bounds.
const PARAMS_BYTES: u64 = 32;

/// An impostor registered with [`Impostors`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImpostorId(pub u32);

/// One placement of an impostor: where the object stands, as its mesh would be placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorPlacement {
    pub impostor: ImpostorId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl ImpostorPlacement {
    pub fn new(impostor: ImpostorId, position: WorldPos) -> Self {
        Self {
            impostor,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }

    /// A placement from a position in metres from `origin`, a rotation as x, y, z, w and a
    /// scale: the fields of world partition's `HlodImpostor`, whose positions are from its
    /// cell's HLOD origin.
    pub fn from_parts(
        impostor: ImpostorId,
        origin: WorldPos,
        position: [f32; 3],
        rotation: [f32; 4],
        scale: [f32; 3],
    ) -> Self {
        let [x, y, z, w] = rotation;
        let length = (x * x + y * y + z * z + w * w).sqrt();
        let rotation = if length > 0.0 && length.is_finite() {
            Quat {
                x: x / length,
                y: y / length,
                z: z / length,
                w: w / length,
            }
        } else {
            Quat::IDENTITY
        };
        Self {
            impostor,
            position: origin.offset(Vec3::new(position[0], position[1], position[2])),
            rotation,
            scale: Vec3::new(scale[0], scale[1], scale[2]),
        }
    }

    /// The sphere the placement covers in world space, about `origin`: the impostor's bounds
    /// moved, turned and scaled by its largest axis.
    fn sphere(&self, impostor: &Impostor, origin: WorldPos) -> (Vec3, f32) {
        let b = impostor.bounds;
        let local = mul(Vec3::new(b.center[0], b.center[1], b.center[2]), self.scale);
        let offset = self.position.relative_to(origin);
        let scale = self
            .scale
            .x
            .abs()
            .max(self.scale.y.abs())
            .max(self.scale.z.abs());
        (offset + self.rotation.rotate(local), b.radius * scale)
    }
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// A group's draw distance range ([`Impostors::set_range`]): the GPU scene instance cull's
/// distance test ([`crate::InstanceCullData`]) seen from the other side, so an instance drawn
/// to `max_distance` and its impostor drawn from `min_distance` on, with the two equal, hand
/// over at one distance with no gap and no overlap. Distances are from the placement's bounds'
/// centre, as the instance cull's are from the instance's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorRange {
    /// Drawn in a main perspective view from this distance on, in metres.
    pub min_distance: f32,
    /// Not drawn from this distance on, in metres; 0 is no limit.
    pub max_distance: f32,
    /// Whether shadow views draw the group. They test no distance, as the instance cull's do
    /// not; a group standing in for meshes that cast at every distance leaves it off.
    pub shadows: bool,
}

impl ImpostorRange {
    /// Every distance, shadows too: what a group has until its range is set.
    pub const ALL: Self = Self {
        min_distance: 0.0,
        max_distance: 0.0,
        shadows: true,
    };

    /// Whether a main perspective view `distance` metres from a placement's bounds' centre
    /// draws it: the complement of [`crate::InstanceCullData::in_range`] for an instance drawn
    /// to `min_distance`.
    pub fn in_range(&self, distance: f32) -> bool {
        distance >= self.min_distance && (self.max_distance <= 0.0 || distance < self.max_distance)
    }

    /// Whether the range limits distance at all.
    fn limited(&self) -> bool {
        self.min_distance > 0.0 || self.max_distance > 0.0
    }

    fn check(&self) -> Result<(), String> {
        let ok = self.min_distance.is_finite()
            && self.max_distance.is_finite()
            && self.min_distance >= 0.0
            && self.max_distance >= 0.0;
        if !ok {
            return Err(format!("an impostor range is not valid: {self:?}"));
        }
        Ok(())
    }
}

struct Group {
    placements: Vec<ImpostorPlacement>,
    opacity: f32,
    range: ImpostorRange,
}

#[derive(Default)]
struct Table {
    next: u32,
    impostors: BTreeMap<ImpostorId, Arc<Impostor>>,
    /// Keyed by scope ([`Impostors::scoped`]) and the caller's key.
    groups: BTreeMap<(u32, u64), Group>,
    /// Impostors added or removed since the feature last uploaded.
    dirty: bool,
}

/// The impostors and their placements. Cloning shares the table; give it to
/// [`ImpostorFeature::new`]. Group keys belong to a scope ([`Impostors::scoped`]): two callers
/// of one table that each key groups their own way take a scope each.
#[derive(Clone, Default)]
pub struct Impostors {
    table: Arc<Mutex<Table>>,
    scope: u32,
}

impl Impostors {
    /// An empty table; this handle's groups are in scope 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// A handle on the same table whose group keys are in `scope`: its `set_group`,
    /// `set_opacity`, `set_range` and `remove_group` never touch another scope's groups, and
    /// the same key in two scopes is two groups. Impostors are shared by every scope.
    pub fn scoped(&self, scope: u32) -> Impostors {
        Impostors {
            table: self.table.clone(),
            scope,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers a cooked impostor to place. It must be valid ([`Impostor::validate`]); the
    /// feature uploads its atlases before the next frame.
    pub fn register(&self, impostor: Impostor) -> Result<ImpostorId, String> {
        impostor.validate().map_err(|e| e.to_string())?;
        let mut table = self.lock();
        let id = ImpostorId(table.next);
        table.next += 1;
        table.impostors.insert(id, Arc::new(impostor));
        table.dirty = true;
        Ok(id)
    }

    /// Forgets `impostor` and every placement of it.
    pub fn remove(&self, impostor: ImpostorId) {
        let mut table = self.lock();
        if table.impostors.remove(&impostor).is_some() {
            for group in table.groups.values_mut() {
                group.placements.retain(|p| p.impostor != impostor);
            }
            table.dirty = true;
        }
    }

    /// Sets group `key`'s placements, drawn at full opacity; replaces any earlier ones. Every
    /// placement must name a registered impostor and have a finite position and scale.
    pub fn set_group(&self, key: u64, placements: Vec<ImpostorPlacement>) -> Result<(), String> {
        let mut table = self.lock();
        for (i, p) in placements.iter().enumerate() {
            if !table.impostors.contains_key(&p.impostor) {
                return Err(format!("placement {i} names no registered impostor"));
            }
            let (s, r, q) = (p.scale, p.rotation, p.position.0);
            let ok = finite(&[s.x, s.y, s.z, r.x, r.y, r.z, r.w])
                && [q.x, q.y, q.z].iter().all(|v| v.is_finite());
            if !ok || s.x.min(s.y).min(s.z) <= 0.0 {
                return Err(format!("placement {i} is not valid: {p:?}"));
            }
        }
        let key = (self.scope, key);
        let (opacity, range) = table
            .groups
            .get(&key)
            .map_or((1.0, ImpostorRange::ALL), |g| (g.opacity, g.range));
        table.groups.insert(
            key,
            Group {
                placements,
                opacity,
                range,
            },
        );
        Ok(())
    }

    /// Limits group `key` to `range`: in a main perspective view a placement is drawn only
    /// where its bounds' centre is in range, an orthographic main view draws none of it (the
    /// instance cull tests no distance there), and shadow views draw it only with
    /// `range.shadows`. [`ImpostorRange::ALL`] lifts the limit. An error for a range that is
    /// not finite or is negative, or for a group that is not set.
    pub fn set_range(&self, key: u64, range: ImpostorRange) -> Result<(), String> {
        range.check()?;
        let mut table = self.lock();
        let group = table
            .groups
            .get_mut(&(self.scope, key))
            .ok_or_else(|| format!("no impostor group {key} in scope {}", self.scope))?;
        group.range = range;
        Ok(())
    }

    /// Fades group `key`: 1 draws it whole, 0 not at all, and between them a screen-door share
    /// of its pixels. No effect on a group that is not set.
    pub fn set_opacity(&self, key: u64, opacity: f32) {
        if let Some(group) = self.lock().groups.get_mut(&(self.scope, key)) {
            group.opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
    }

    pub fn remove_group(&self, key: u64) {
        self.lock().groups.remove(&(self.scope, key));
    }

    /// Groups in this handle's scope.
    pub fn group_count(&self) -> usize {
        let scope = self.scope;
        self.lock()
            .groups
            .keys()
            .filter(|(s, _)| *s == scope)
            .count()
    }

    /// Placements over the groups of every scope that are drawn at all (opacity above 0).
    pub fn drawn_placement_count(&self) -> usize {
        self.lock()
            .groups
            .values()
            .filter(|g| g.opacity > 0.0)
            .map(|g| g.placements.len())
            .sum()
    }

    /// Placements over every group of every scope.
    pub fn placement_count(&self) -> usize {
        self.lock()
            .groups
            .values()
            .map(|g| g.placements.len())
            .sum()
    }
}

/// The three frames a placement at `position` with `rotation`, `scale` shows to a camera at
/// `camera`: [`frames_around`] the direction from the impostor's bounds centre to the camera
/// in the object's own space. The CPU twin of the vertex shader's choice.
pub fn placement_frames(
    impostor: &Impostor,
    placement: &ImpostorPlacement,
    camera: WorldPos,
) -> [FrameWeight; 3] {
    let to_camera = camera.relative_to(placement.position);
    let turned = placement.rotation.inverse().rotate(to_camera);
    let s = placement.scale;
    let local = Vec3::new(turned.x / s.x, turned.y / s.y, turned.z / s.z);
    let b = impostor.bounds;
    // From the bounds' centre: the placement's position is the object's origin.
    let d = local - Vec3::new(b.center[0], b.center[1], b.center[2]);
    frames_around(impostor.layout, impostor.frames, [d.x, d.y, d.z])
}

/// The WGSL port of `euc_geometry_format::impostor::direction_to_grid` and
/// [`frames_around`]: `impostor_frames(kind, frames, direction)` gives three
/// `vec3(x, y, weight)`. Self-contained.
pub const IMPOSTOR_FRAMES_WGSL: &str = r#"
fn imp_sign(v: f32) -> f32 {
    return select(1.0, -1.0, v < 0.0);
}

// Where `direction` falls on the grid, each coordinate 0 to 1. Layout 0 is the sphere, 1 the
// hemisphere.
fn imp_direction_to_grid(kind: u32, direction: vec3<f32>) -> vec2<f32> {
    var d = direction;
    if (kind == 1u && d.y < 0.0) {
        d.y = 0.0;
    }
    let sum = abs(d.x) + abs(d.y) + abs(d.z);
    if (sum <= 0.0) {
        d = vec3<f32>(0.0, 1.0, 0.0);
    } else {
        d = d / sum;
    }
    var s: vec2<f32>;
    if (kind == 0u) {
        if (d.y < 0.0) {
            s = vec2<f32>((1.0 - abs(d.z)) * imp_sign(d.x), (1.0 - abs(d.x)) * imp_sign(d.z));
        } else {
            s = vec2<f32>(d.x, d.z);
        }
    } else {
        s = vec2<f32>(d.x + d.z, d.x - d.z);
    }
    return clamp(s * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
}

// The three frames nearest `direction` and their weights: the corners of its grid triangle.
fn impostor_frames(kind: u32, frames: u32, direction: vec3<f32>) -> array<vec3<f32>, 3> {
    let n = max(frames, 2u);
    let last = f32(n - 1u);
    let g = imp_direction_to_grid(kind, direction) * last;
    let cx = min(u32(max(floor(g.x), 0.0)), n - 2u);
    let cy = min(u32(max(floor(g.y), 0.0)), n - 2u);
    let fx = clamp(g.x - f32(cx), 0.0, 1.0);
    let fy = clamp(g.y - f32(cy), 0.0, 1.0);
    let c = vec2<f32>(f32(cx), f32(cy));
    var out: array<vec3<f32>, 3>;
    if (fx > fy) {
        out[0] = vec3<f32>(c, 1.0 - fx);
        out[1] = vec3<f32>(c + vec2<f32>(1.0, 0.0), fx - fy);
        out[2] = vec3<f32>(c + vec2<f32>(1.0, 1.0), fy);
    } else {
        out[0] = vec3<f32>(c, 1.0 - fy);
        out[1] = vec3<f32>(c + vec2<f32>(0.0, 1.0), fy - fx);
        out[2] = vec3<f32>(c + vec2<f32>(1.0, 1.0), fx);
    }
    return out;
}

// The direction of frame `f` (the grid point f / (frames - 1)), as `grid_direction`.
fn impostor_frame_direction(kind: u32, frames: u32, f: vec2<f32>) -> vec3<f32> {
    let s = clamp(f / f32(max(frames, 2u) - 1u), vec2<f32>(0.0), vec2<f32>(1.0)) * 2.0 - 1.0;
    var v: vec3<f32>;
    if (kind == 0u) {
        v = vec3<f32>(s.x, 1.0 - abs(s.x) - abs(s.y), s.y);
        if (v.y < 0.0) {
            let t = -v.y;
            v.x = v.x - imp_sign(v.x) * t;
            v.z = v.z - imp_sign(v.z) * t;
        }
    } else {
        let p = vec2<f32>((s.x + s.y) * 0.5, (s.x - s.y) * 0.5);
        v = vec3<f32>(p.x, 1.0 - abs(p.x) - abs(p.y), p.y);
    }
    return normalize(v);
}

// `[right, up, forward]` of a frame seen along `direction`, as `frame_basis`.
fn impostor_frame_basis(direction: vec3<f32>) -> mat3x3<f32> {
    let forward = normalize(direction);
    var reference = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(forward.y) > 0.999) {
        reference = vec3<f32>(0.0, 0.0, -1.0);
    }
    let right = normalize(cross(reference, forward));
    let up = cross(forward, right);
    return mat3x3<f32>(right, up, forward);
}
"#;

/// The draw: group 2 holds the impostor's parameters, atlases and sampler, and the placements.
const IMPOSTOR_WGSL: &str = r#"
struct ImpostorParams {
    // frames, layout, frame texels, levels
    info: vec4<u32>,
    // bounds centre and radius, object space
    bounds: vec4<f32>,
};
@group(2) @binding(0) var<uniform> imp: ImpostorParams;
@group(2) @binding(1) var albedo_atlas: texture_2d<f32>;
@group(2) @binding(2) var normal_atlas: texture_2d<f32>;
@group(2) @binding(3) var surface_atlas: texture_2d<f32>;
@group(2) @binding(4) var atlas_sampler: sampler;
// Three per placement: [centre (origin-relative), world radius], rotation (x y z w),
// [scale, opacity].
@group(2) @binding(5) var<storage, read> placements: array<vec4<f32>>;

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn quat_inverse_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return quat_rotate(vec4<f32>(-q.xyz, q.w), v);
}

struct ImpOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) placement: u32,
    @location(2) @interpolate(flat) frame0: vec3<f32>,
    @location(3) @interpolate(flat) frame1: vec3<f32>,
    @location(4) @interpolate(flat) frame2: vec3<f32>,
    @location(5) @interpolate(flat) lod: f32,
};

// The object-space point of a world point of placement `p`.
fn to_object(p: u32, world: vec3<f32>) -> vec3<f32> {
    let c = placements[p * 3u];
    let q = placements[p * 3u + 1u];
    let s = placements[p * 3u + 2u].xyz;
    return quat_inverse_rotate(q, world - c.xyz) / s + imp.bounds.xyz;
}

fn to_world(p: u32, local: vec3<f32>) -> vec3<f32> {
    let c = placements[p * 3u];
    let q = placements[p * 3u + 1u];
    let s = placements[p * 3u + 2u].xyz;
    return c.xyz + quat_rotate(q, (local - imp.bounds.xyz) * s);
}

@vertex
fn vs_impostor(@builtin(vertex_index) vertex: u32, @builtin(instance_index) placement: u32) -> ImpOut {
    var out: ImpOut;
    let c = placements[placement * 3u];
    let centre = c.xyz;
    let radius = c.w;
    // A quad through the centre facing the camera, wide enough to hold the sphere's outline.
    var to_cam = u_view.camera_pos.xyz - centre;
    if (u_view.camera_pos.w <= 0.0) {
        to_cam = vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    }
    let dist = max(length(to_cam), 1e-4);
    let forward = to_cam / dist;
    var reference = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(forward.y) > 0.999) {
        reference = vec3<f32>(0.0, 0.0, -1.0);
    }
    let right = normalize(cross(reference, forward));
    let up = cross(forward, right);
    var half = radius * 1.05;
    if (u_view.camera_pos.w > 0.0) {
        half = radius * dist / sqrt(max(dist * dist - radius * radius, 1e-6)) * 1.05;
    }
    let corner = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    )[vertex % 6u];
    let world = centre + (right * corner.x + up * corner.y) * half;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.placement = placement;
    // The frames around the direction to the camera, in the object's space.
    var eye = u_view.camera_pos.xyz;
    if (u_view.camera_pos.w <= 0.0) {
        eye = centre + forward * radius * 4.0;
    }
    let local_eye = to_object(placement, eye);
    let frames = impostor_frames(imp.info.y, imp.info.x, local_eye - imp.bounds.xyz);
    out.frame0 = frames[0];
    out.frame1 = frames[1];
    out.frame2 = frames[2];
    // The level whose texels are about a pixel: the sphere's diameter in pixels against a
    // frame's texels.
    // An orthographic view (a shadow view) has a pixel size of its own, at any distance.
    var px = 2.0 * radius * u_view.jitter.z;
    if (u_view.camera_pos.w > 0.0) {
        px = px / max(dist - radius, 1e-3);
    }
    out.lod = clamp(log2(f32(imp.info.z) / max(px, 1e-3)), 0.0, f32(imp.info.w) - 1.0);
    return out;
}

struct FrameHit {
    // rgb albedo, coverage
    albedo: vec4<f32>,
    normal: vec3<f32>,
    surface: vec3<f32>,
    // The surface point, object space.
    point: vec3<f32>,
};

// Frame `f` of the atlas at `uv` within the frame, at the vertex's level.
fn atlas_uv(f: vec2<f32>, uv: vec2<f32>, lod: f32) -> vec2<f32> {
    let px = max(f32(imp.info.z >> u32(lod)), 4.0);
    let inset = clamp(uv, vec2<f32>(0.5 / px), vec2<f32>(1.0 - 0.5 / px));
    return (f + inset) / f32(imp.info.x);
}

// Where the ray `o + t r` (object space) meets frame `f`'s view of the surface: on the frame's
// plane, then once more on the plane at the depth the frame holds there.
fn read_frame(f: vec2<f32>, o: vec3<f32>, r: vec3<f32>, lod: f32) -> FrameHit {
    let basis = impostor_frame_basis(impostor_frame_direction(imp.info.y, imp.info.x, f));
    let centre = imp.bounds.xyz;
    let radius = imp.bounds.w;
    let along = dot(r, basis[2]);
    let denom = select(along, -1e-4, abs(along) < 1e-4);
    var t = dot(centre - o, basis[2]) / denom;
    var p = o + r * t;
    var uv = vec2<f32>(dot(p - centre, basis[0]), -dot(p - centre, basis[1])) / radius * 0.5 + 0.5;
    let first = textureSampleLevel(surface_atlas, atlas_sampler, atlas_uv(f, uv, lod), lod);
    let z = (first.r - 0.5) * 2.0 * radius;
    t = (dot(centre - o, basis[2]) + z) / denom;
    p = o + r * t;
    uv = vec2<f32>(dot(p - centre, basis[0]), -dot(p - centre, basis[1])) / radius * 0.5 + 0.5;
    let at = atlas_uv(f, uv, lod);
    var hit: FrameHit;
    hit.albedo = textureSampleLevel(albedo_atlas, atlas_sampler, at, lod);
    let outside = any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0));
    if (outside) {
        hit.albedo.a = 0.0;
    }
    let nm = textureSampleLevel(normal_atlas, atlas_sampler, at, lod).xy * 2.0 - 1.0;
    let nz = sqrt(max(1.0 - dot(nm, nm), 0.0));
    hit.normal = basis * vec3<f32>(nm, nz);
    hit.surface = textureSampleLevel(surface_atlas, atlas_sampler, at, lod).rgb;
    hit.point = centre + basis[0] * dot(p - centre, basis[0]) + basis[1] * dot(p - centre, basis[1])
        + basis[2] * (hit.surface.r - 0.5) * 2.0 * radius;
    return hit;
}

// A screen-door threshold in 0..1 for the pixel.
fn door(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

struct ImpGBuffer {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
    @builtin(frag_depth) depth: f32,
};

// The blended surface a pixel of a placement shows: what the G-buffer and the shadow pass
// both draw. `covered` is false where the frames hold less than half coverage.
struct ImpSurface {
    covered: bool,
    albedo: vec3<f32>,
    // World space.
    normal: vec3<f32>,
    surface: vec3<f32>,
    // World space, from the scene origin.
    world: vec3<f32>,
};

fn impostor_surface(in: ImpOut) -> ImpSurface {
    let p = in.placement;
    var out: ImpSurface;
    // The view ray through the pixel, in the object's space.
    var origin = u_view.camera_pos.xyz;
    var dir = normalize(in.world - u_view.camera_pos.xyz);
    if (u_view.camera_pos.w <= 0.0) {
        dir = -vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
        origin = in.world - dir * placements[p * 3u].w * 4.0;
    }
    let o = to_object(p, origin);
    let r = normalize(to_object(p, origin + dir) - o);
    let frames = array<vec3<f32>, 3>(in.frame0, in.frame1, in.frame2);
    var albedo = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var surface = vec3<f32>(0.0);
    var point = vec3<f32>(0.0);
    var coverage = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < 3u; k = k + 1u) {
        let w = frames[k].z;
        if (w <= 0.0) {
            continue;
        }
        let hit = read_frame(frames[k].xy, o, r, in.lod);
        let a = w * hit.albedo.a;
        coverage = coverage + a;
        weight = weight + w;
        albedo = albedo + hit.albedo.rgb * a;
        normal = normal + hit.normal * a;
        surface = surface + hit.surface * a;
        point = point + hit.point * a;
    }
    coverage = coverage / max(weight, 1e-6);
    out.covered = coverage >= 0.5;
    let total = max(coverage * weight, 1e-6);
    out.albedo = albedo / total;
    out.surface = surface / total;
    // The normal back into world space: the inverse scale, then the rotation.
    let q = placements[p * 3u + 1u];
    let s = placements[p * 3u + 2u].xyz;
    out.normal = normalize(quat_rotate(q, normalize(normal / total) / s));
    out.world = to_world(p, point / total);
    return out;
}

// Whether the pixel is dropped by its group's screen-door fade.
fn faded_out(in: ImpOut) -> bool {
    let opacity = placements[in.placement * 3u + 2u].w;
    return opacity < 1.0 && opacity <= door(in.clip.xy);
}

@fragment
fn fs_impostor(in: ImpOut) -> ImpGBuffer {
    if (faded_out(in)) {
        discard;
    }
    let s = impostor_surface(in);
    if (!s.covered) {
        discard;
    }
    let clip = u_view.view_proj * vec4<f32>(s.world, 1.0);
    let prev = u_view.prev_view_proj * vec4<f32>(s.world, 1.0);
    var out: ImpGBuffer;
    out.albedo = vec4<f32>(s.albedo, 1.0);
    out.normal_material = vec4<f32>(oct_encode(s.normal), s.surface.g, s.surface.b);
    // The standard model (word 0), no emission.
    out.emissive = vec4<f32>(0.0);
    out.motion = (clip.xy / clip.w - prev.xy / prev.w) * vec2<f32>(0.5, -0.5);
    // No GPU scene instance: 0, as other feature-drawn surfaces write.
    out.ids = 0u;
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    return out;
}

// A shadow view: the same surface's depth, moved away from the light by a bias in the view's
// texels. A fragment that writes its depth gets no raster bias, so the bias is here: a
// constant part and a part that grows as the surface turns from the light, as a mesh's
// slope-scaled raster bias does.
@fragment
fn fs_impostor_shadow(in: ImpOut) -> @builtin(frag_depth) f32 {
    if (faded_out(in)) {
        discard;
    }
    let s = impostor_surface(in);
    if (!s.covered) {
        discard;
    }
    var travel = -vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    if (u_view.camera_pos.w > 0.0) {
        travel = normalize(s.world - u_view.camera_pos.xyz);
    }
    let texel = 1.0 / max(u_view.jitter.z, 1e-6);
    let facing = clamp(abs(dot(s.normal, travel)), 0.05, 1.0);
    let slope = min(sqrt(max(1.0 - facing * facing, 0.0)) / facing, 10.0);
    let bias = texel * (IMP_SHADOW_CONSTANT_TEXELS + IMP_SHADOW_SLOPE_TEXELS * slope);
    let clip = u_view.view_proj * vec4<f32>(s.world + travel * bias, 1.0);
    return clamp(clip.z / clip.w, 0.0, 1.0);
}
"#;

/// One impostor on the GPU.
struct GpuImpostor {
    textures: [Texture; 3],
    params: Buffer,
}

struct Gpu {
    pipeline: PipelineHandle,
    /// Depth only, for shadow views.
    shadow_pipeline: PipelineHandle,
    layout: BindGroupLayout,
    sampler: Sampler,
    impostors: BTreeMap<ImpostorId, GpuImpostor>,
    /// This frame's placements over every view, grown when a frame needs more.
    instances: Option<(Buffer, u64)>,
}

/// Counts from the frames so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorCounters {
    /// Placements drawn, summed over views and frames.
    pub drawn: u64,
    /// Placements outside a view's frustum, summed over views and frames.
    pub culled: u64,
    /// Impostors whose atlases were uploaded.
    pub uploads: u64,
    /// Placements drawn into shadow views, summed over views and frames.
    pub shadow_drawn: u64,
    /// Placements outside a shadow view's frustum, summed over views and frames.
    pub shadow_culled: u64,
    /// Placements of ranged groups ([`ImpostorRange`]) inside a main view's frustum but out of
    /// their range, summed over views and frames.
    pub distance_culled: u64,
}

/// Draws [`Impostors`]' placements into each main view's G-buffer.
pub struct ImpostorFeature {
    impostors: Impostors,
    enabled: bool,
    shadows: bool,
    gpu: Option<Gpu>,
    /// Placement bytes written this frame, so views share the buffer.
    cursor: u64,
    /// Bytes the frame's views asked for; the buffer grows to it before the next frame.
    wanted: u64,
    counters: ImpostorCounters,
}

impl ImpostorFeature {
    pub const NAME: &'static str = "geometry.impostors";

    pub fn new(impostors: Impostors) -> Self {
        Self {
            impostors,
            enabled: true,
            shadows: true,
            gpu: None,
            cursor: 0,
            wanted: 0,
            counters: ImpostorCounters::default(),
        }
    }

    pub fn counters(&self) -> ImpostorCounters {
        self.counters
    }

    fn upload(device: &Device, impostor: &Impostor) -> Result<GpuImpostor, String> {
        let bc = device.caps().texture_compression_bc;
        let format = |plane: PlaneFormat, srgb: bool| match plane {
            PlaneFormat::Rgba8 if srgb => Ok(Format::Rgba8UnormSrgb),
            PlaneFormat::Rgba8 => Ok(Format::Rgba8Unorm),
            PlaneFormat::Bc7 | PlaneFormat::Bc5 if !bc => {
                Err("the adapter has no BC textures; cook the impostor uncompressed".to_string())
            }
            PlaneFormat::Bc7 if srgb => Ok(Format::Bc7RgbaUnormSrgb),
            PlaneFormat::Bc7 => Ok(Format::Bc7RgbaUnorm),
            PlaneFormat::Bc5 => Ok(Format::Bc5RgUnorm),
        };
        let planes = [
            (&impostor.albedo, true, "albedo"),
            (&impostor.normal, false, "normal"),
            (&impostor.surface, false, "surface"),
        ];
        let mut textures = Vec::with_capacity(3);
        for (plane, srgb, name) in planes {
            let px = impostor.atlas_px(0);
            let desc = TextureDesc::d2(
                format!("geometry.impostor.{name}"),
                px,
                px,
                format(plane.format, srgb)?,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_mips(plane.levels.len() as u16);
            let levels: Vec<&[u8]> = plane.levels.iter().map(Vec::as_slice).collect();
            let texture = device
                .create_texture_with_levels(&desc, &levels)
                .map_err(|e| e.to_string())?;
            textures.push(texture);
        }
        let b = impostor.bounds;
        let mut bytes = Vec::with_capacity(PARAMS_BYTES as usize);
        for word in [
            u32::from(impostor.frames),
            impostor.layout as u32,
            u32::from(impostor.frame_px),
            impostor.level_count() as u32,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        for value in [b.center[0], b.center[1], b.center[2], b.radius] {
            bytes.extend(value.to_le_bytes());
        }
        let params = device
            .create_buffer(&BufferDesc::new(
                "geometry.impostor.params",
                PARAMS_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .map_err(|e| e.to_string())?;
        device
            .write_buffer(params, 0, &bytes)
            .map_err(|e| e.to_string())?;
        Ok(GpuImpostor {
            textures: [textures[0], textures[1], textures[2]],
            params,
        })
    }
}

impl RenderFeature for ImpostorFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify);
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SHADOW_DEPTH,
            UseKind::Modify,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let entries = [
            BindingType::UniformBuffer,
            BindingType::TEXTURE_2D,
            BindingType::TEXTURE_2D,
            BindingType::TEXTURE_2D,
            BindingType::Sampler(SamplerKind::Filtering),
            BindingType::STORAGE_READ,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| {
            BindGroupLayoutEntry::new(i as u32, ShaderStages::VERTEX | ShaderStages::FRAGMENT, ty)
        })
        .collect();
        let layout =
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(IMPOSTOR_PASS, entries))?;
        let source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{IMPOSTOR_FRAMES_WGSL}\
             const IMP_SHADOW_CONSTANT_TEXELS: f32 = {IMPOSTOR_SHADOW_CONSTANT_TEXELS:?};\n\
             const IMP_SHADOW_SLOPE_TEXELS: f32 = {SHADOW_SLOPE_BIAS:?};\n\
             {IMPOSTOR_WGSL}"
        );
        let mut shadow = GraphicsPipelineDesc::new(
            IMPOSTOR_SHADOW_PASS,
            ctx.shaders.stage(&source, "vs_impostor"),
        );
        shadow.fragment = Some(ctx.shaders.stage(&source, "fs_impostor_shadow"));
        shadow.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        shadow.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        shadow.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let shadow_pipeline = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(shadow))?;
        let mut desc =
            GraphicsPipelineDesc::new(IMPOSTOR_PASS, ctx.shaders.stage(&source, "vs_impostor"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_impostor"));
        desc.color_targets = vec![
            ColorTarget::new(Format::Rgba8UnormSrgb),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rg16Float),
            ColorTarget::new(Format::R32Uint),
        ];
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        desc.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let pipeline = ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        let sampler = device.create_sampler(&SamplerDesc::linear("geometry.impostor"))?;
        self.gpu = Some(Gpu {
            pipeline,
            shadow_pipeline,
            layout,
            sampler,
            impostors: BTreeMap::new(),
            instances: None,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        // Atlases for new impostors; removed ones let go.
        let mut table = self.impostors.lock();
        if table.dirty {
            gpu.impostors.retain(|id, g| {
                let keep = table.impostors.contains_key(id);
                if !keep {
                    for t in g.textures {
                        device.destroy_texture(t);
                    }
                    device.destroy_buffer(g.params);
                }
                keep
            });
            let mut failed = Vec::new();
            for (id, impostor) in &table.impostors {
                if gpu.impostors.contains_key(id) {
                    continue;
                }
                match Self::upload(device, impostor) {
                    Ok(g) => {
                        gpu.impostors.insert(*id, g);
                        self.counters.uploads += 1;
                    }
                    Err(why) => failed.push(format!("impostor {}: {why}", id.0)),
                }
            }
            table.dirty = false;
            if !failed.is_empty() {
                return Err(RenderError::Rhi(RhiError::Device(failed.join("; "))));
            }
        }
        drop(table);
        // Room for every placement in two views, or what the last frame asked for.
        let wanted = self
            .wanted
            .max(self.impostors.drawn_placement_count() as u64 * INSTANCE_STRIDE * 2)
            .max(INSTANCE_STRIDE);
        if gpu.instances.is_none_or(|(_, size)| size < wanted) {
            if let Some((old, _)) = gpu.instances.take() {
                device.destroy_buffer(old);
            }
            let size = wanted.next_power_of_two();
            let buffer = device.create_buffer(&BufferDesc::new(
                "geometry.impostor.placements",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            gpu.instances = Some((buffer, size));
        }
        self.cursor = 0;
        self.wanted = 0;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let shadow = view.kind == ViewKind::Shadow;
        if !self.enabled || (shadow && !self.shadows) {
            return;
        }
        let Some(gpu) = &self.gpu else {
            return;
        };
        let Some((instances, capacity)) = gpu.instances else {
            return;
        };
        let target = if shadow { SHADOW_DEPTH } else { GBUFFER_ALBEDO };
        if graph.texture(target).is_none() {
            return;
        }
        let origin = ctx.scene.origin();
        let planes = (view.jitter_matrix() * view.view_proj(origin)).frustum_planes();
        // The visible placements, impostor by impostor: one draw each.
        let table = self.impostors.lock();
        let mut by_impostor: BTreeMap<ImpostorId, Vec<u8>> = BTreeMap::new();
        let mut culled = 0u64;
        let mut distance_culled = 0u64;
        // The camera, as the instance cull sees it: main perspective views test distance.
        let perspective = matches!(view.projection, Projection::Perspective { .. });
        let eye = view.position.relative_to(origin);
        for group in table.groups.values() {
            if group.opacity <= 0.0 {
                continue;
            }
            let ranged = group.range.limited();
            if ranged
                && (if shadow {
                    !group.range.shadows
                } else {
                    !perspective
                })
            {
                continue;
            }
            let test_distance = ranged && !shadow;
            for p in &group.placements {
                let Some(impostor) = table.impostors.get(&p.impostor) else {
                    continue;
                };
                let (centre, radius) = p.sphere(impostor, origin);
                let outside = planes
                    .iter()
                    .any(|q| q[0] * centre.x + q[1] * centre.y + q[2] * centre.z + q[3] < -radius);
                if outside {
                    culled += 1;
                    continue;
                }
                if test_distance && !group.range.in_range((centre - eye).length()) {
                    distance_culled += 1;
                    continue;
                }
                let bytes = by_impostor.entry(p.impostor).or_default();
                let r = p.rotation;
                for v in [
                    centre.x,
                    centre.y,
                    centre.z,
                    radius,
                    r.x,
                    r.y,
                    r.z,
                    r.w,
                    p.scale.x,
                    p.scale.y,
                    p.scale.z,
                    group.opacity,
                ] {
                    bytes.extend(v.to_le_bytes());
                }
            }
        }
        drop(table);
        if shadow {
            self.counters.shadow_culled += culled;
        } else {
            self.counters.culled += culled;
            self.counters.distance_culled += distance_culled;
        }
        let total: u64 = by_impostor.values().map(|b| b.len() as u64).sum();
        self.wanted += total;
        if total == 0 || self.cursor + total > capacity {
            return;
        }
        let mut draws = Vec::new();
        for (id, bytes) in by_impostor {
            let Some(g) = gpu.impostors.get(&id) else {
                continue;
            };
            if ctx
                .device
                .write_buffer(instances, self.cursor, &bytes)
                .is_err()
            {
                continue;
            }
            let first = (self.cursor / INSTANCE_STRIDE) as u32;
            let count = (bytes.len() as u64 / INSTANCE_STRIDE) as u32;
            self.cursor += bytes.len() as u64;
            if shadow {
                self.counters.shadow_drawn += u64::from(count);
            } else {
                self.counters.drawn += u64::from(count);
            }
            draws.push((
                vec![
                    BindingResource::buffer(g.params),
                    BindingResource::Texture(g.textures[0]),
                    BindingResource::Texture(g.textures[1]),
                    BindingResource::Texture(g.textures[2]),
                    BindingResource::Sampler(gpu.sampler),
                    BindingResource::buffer(instances),
                ],
                first,
                count,
            ));
        }
        if draws.is_empty() {
            return;
        }
        let (pipeline, layout) = if shadow {
            (gpu.shadow_pipeline, gpu.layout)
        } else {
            (gpu.pipeline, gpu.layout)
        };
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let name = if shadow {
            IMPOSTOR_SHADOW_PASS
        } else {
            IMPOSTOR_PASS
        };
        graph.add_pass(
            name,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                if shadow {
                    if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                } else {
                    for (slot, name) in GBUFFER_COLORS.iter().enumerate() {
                        if let Some(target) = pass.texture(name) {
                            pass.color_target(slot as u8, target, LoadOp::Load, StoreOp::Store);
                        }
                    }
                    if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                }
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "geometry.view",
                            view_layout,
                            vec![BindingResource::buffer(view)],
                        ),
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    for (resources, first, count) in draws {
                        ctx.encoder.bind_transient(
                            2,
                            &BindGroupDesc::sequential(IMPOSTOR_PASS, layout, resources),
                        );
                        ctx.encoder.draw(6, count, 0, first);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[IMPOSTERS, IMPOSTER_SHADOWS]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let Some(on) = value.as_bool() else {
            return false;
        };
        match key {
            IMPOSTERS => self.enabled = on,
            IMPOSTER_SHADOWS => self.shadows = on,
            _ => return false,
        }
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("impostor.drawn", self.counters.drawn),
            ("impostor.culled", self.counters.culled),
            ("impostor.uploads", self.counters.uploads),
            ("impostor.shadow_drawn", self.counters.shadow_drawn),
            ("impostor.shadow_culled", self.counters.shadow_culled),
            ("impostor.distance_culled", self.counters.distance_culled),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InstanceCullData;

    #[test]
    fn ranges_test_distance_like_the_instance_cull() {
        let range = ImpostorRange {
            min_distance: 400.0,
            max_distance: 900.0,
            shadows: false,
        };
        // A mesh drawn to 400 m and its impostor from 400 m: exactly one at every distance.
        let mesh = InstanceCullData::new(0.0, 400.0);
        for d in [0.0, 1.0, 399.99, 400.0, 400.01, 650.0, 899.9] {
            assert!(mesh.in_range(d) != range.in_range(d), "at {d} m");
        }
        assert!(!range.in_range(900.0) && !mesh.in_range(900.0));
        assert!(ImpostorRange::ALL.in_range(0.0) && ImpostorRange::ALL.in_range(1e9));
        assert!(!ImpostorRange::ALL.limited() && range.limited());
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            let r = ImpostorRange {
                min_distance: bad,
                ..range
            };
            assert!(r.check().is_err(), "{bad}");
            let r = ImpostorRange {
                max_distance: bad,
                ..range
            };
            assert!(r.check().is_err(), "{bad}");
        }
    }

    #[test]
    fn scoped_groups_never_meet() {
        let all = Impostors::new();
        let foliage = all.scoped(7);
        all.set_group(1, Vec::new()).unwrap();
        foliage.set_group(1, Vec::new()).unwrap();
        foliage.set_group(2, Vec::new()).unwrap();
        assert_eq!((all.group_count(), foliage.group_count()), (1, 2));
        let range = ImpostorRange {
            min_distance: 10.0,
            max_distance: 0.0,
            shadows: false,
        };
        foliage.set_range(1, range).unwrap();
        assert!(foliage.set_range(3, range).is_err(), "no such group");
        // Each scope's key 1 is its own group: one's range and removal leave the other.
        assert_eq!(all.lock().groups[&(0, 1)].range, ImpostorRange::ALL);
        assert_eq!(all.lock().groups[&(7, 1)].range, range);
        foliage.set_opacity(1, 0.0);
        assert_eq!(all.lock().groups[&(0, 1)].opacity, 1.0);
        foliage.remove_group(1);
        assert_eq!((all.group_count(), foliage.group_count()), (1, 1));
        // A group set again keeps its range and opacity.
        foliage.set_range(2, range).unwrap();
        foliage.set_group(2, Vec::new()).unwrap();
        assert_eq!(all.lock().groups[&(7, 2)].range, range);
        assert!(foliage
            .set_range(
                2,
                ImpostorRange {
                    min_distance: -1.0,
                    ..range
                }
            )
            .is_err());
    }
}
