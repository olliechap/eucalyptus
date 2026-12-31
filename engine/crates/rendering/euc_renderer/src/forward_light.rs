//! The forward-lighting contract (REND-07 v1, LGT-14 v2): what forward passes (translucent
//! surfaces, lit particles) are lit by, at group 2 bindings 2..=9 of their pipelines. The
//! renderer defines the names, layouts and WGSL ([`crate::shaders::FORWARD_LIGHT_WGSL`]); a
//! lighting feature publishes into them per view by importing graph resources under the names
//! below; anything not published is bound from the GPU scene's fallbacks
//! ([`crate::GpuScene::forward_bindings`]), which shade as v1 does. No feature names another.
//!
//! The fog part (ENV-19) sits at bindings 10..=12, beside the lighting part and separate from
//! it: an environment feature publishes its integrated fog volume under [`FORWARD_FOG_VOLUME`]
//! and [`FORWARD_FOG`], and a forward pass that declares [`ForwardFogReads`] and calls
//! `fwd_fog_apply` ([`crate::shaders::FORWARD_FOG_WGSL`]) takes the fog between the eye and its
//! surface. The fog's own light pass reads the lighting part only.
//!
//! The volume part (LGT-16) sits at bindings 13..=15, after the fog part: a lighting feature
//! publishes a coarse lighting volume under [`FORWARD_VOLUME`] and [`FORWARD_LIGHTING_VOLUME`],
//! and a forward pass that declares [`ForwardVolumeReads`] and calls `fwd_volume_irradiance`
//! ([`crate::shaders::FORWARD_VOLUME_WGSL`]) is lit in O(1) a point, whatever the number of
//! lights.
//!
//! The captures part (LGT-17) sits at bindings 17..=19 of the lighting part: a lighting feature
//! publishes a view's reflection captures under [`FORWARD_CAPTURES`] and
//! [`FORWARD_CAPTURE_CUBES`], and `fwd_specular_radiance` reads them before the probes or the
//! sky. Unpublished, it binds a block with no captures and reads as before.

use euc_math::{Mat4, Vec3};
use euc_rhi::{
    AddressMode, BindGroupEntry, BindGroupLayoutEntry, BindingResource, BindingType, Buffer,
    BufferDesc, BufferUsage, CompareFunction, Device, FilterMode, Format, SampleKind, Sampler,
    SamplerDesc, SamplerKind, ShaderStages, Texture, TextureDesc, TextureDimension, TextureRegion,
    TextureUsage, TextureView, TextureViewDesc, ViewDimension,
};

use crate::captures::{CaptureBlock, FORWARD_CAPTURES, FORWARD_CAPTURE_CUBES};
use crate::graph::{BufferRead, GraphBuffer, GraphTexture, PassBuilder, PassContext, TextureRead};
use crate::RenderError;

/// Most directional lights a forward pass shades.
pub const MAX_FORWARD_DIRECTIONAL: usize = 4;

/// One directional light for forward passes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForwardDirectional {
    /// The direction the light travels in (normalised when packed).
    pub direction: Vec3,
    /// Linear colour times illuminance, in the units `scene.hdr` is lit in.
    pub color: [f32; 3],
}

/// What forward passes (translucent surfaces; later lit particles) are lit by this frame: the
/// directional lights and the sky's two hemisphere radiances, as the lighting feature lights
/// the opaque scene. Set in `prepare`; the renderer uploads it after every feature's `prepare`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForwardLight {
    /// In priority order; packing keeps the first [`MAX_FORWARD_DIRECTIONAL`] with a non-zero
    /// direction.
    pub directional: Vec<ForwardDirectional>,
    /// Radiance of the upper (y ≥ 0) and lower hemisphere.
    pub sky_up: [f32; 3],
    pub sky_down: [f32; 3],
}

impl ForwardLight {
    pub const BYTES: u64 = 176;

    /// The lights the shader sees: the first four with a direction, normalised.
    pub fn packed(&self) -> Vec<ForwardDirectional> {
        self.packed_lights().collect()
    }

    /// [`Self::packed`] without the list (REND-56).
    fn packed_lights(&self) -> impl Iterator<Item = ForwardDirectional> + '_ {
        self.directional
            .iter()
            .filter(|d| d.direction.length() >= 1e-6)
            .take(MAX_FORWARD_DIRECTIONAL)
            .map(|d| ForwardDirectional {
                direction: d.direction.normalize_or_zero(),
                color: d.color,
            })
    }

    /// The uniform block `FORWARD_LIGHT_WGSL` reads: counts, the two sky radiances, then four
    /// `(direction, colour)` pairs, each a `vec4`.
    pub fn to_bytes(&self) -> [u8; 176] {
        let mut words = [0u32; 44];
        let mut put = |at: usize, v: [f32; 3]| {
            for (i, c) in v.into_iter().enumerate() {
                words[at + i] = c.to_bits();
            }
        };
        put(4, self.sky_up);
        put(8, self.sky_down);
        let mut count = 0;
        for (i, d) in self.packed_lights().enumerate() {
            put(12 + 8 * i, [d.direction.x, d.direction.y, d.direction.z]);
            put(16 + 8 * i, d.color);
            count += 1;
        }
        words[0] = count;
        let mut out = [0u8; 176];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

/// Graph names a lighting feature imports per view (one publisher per view).
/// Uniform, [`ForwardViewLight::BYTES`].
pub const FORWARD_VIEW_LIGHT: &str = "forward.view_light";
/// Storage: [`ForwardLocalLight`] records, indexed by the froxel light list.
pub const FORWARD_LIGHTS: &str = "forward.lights";
/// Storage: per froxel `(first index, count)` into [`FORWARD_FROXEL_LIGHTS`], two u32s.
pub const FORWARD_FROXEL_GRID: &str = "forward.froxel_grid";
/// Storage: light slots per froxel, u32, packed.
pub const FORWARD_FROXEL_LIGHTS: &str = "forward.froxel_lights";
/// Storage: 9 `vec4<f32>` per probe, x fastest (`(z·dy + y)·dx + x`): L2 SH radiance rgb;
/// coefficient 0's `w` is 1 for a valid probe; coefficients 1 to 4's `w` hold the probe's
/// static shadow channels where the volume has them (LGT-23), and while
/// [`FORWARD_FLAG_PROBE_SUN_SHADOW`] is set coefficient 1's is the share of directional light 0
/// that reaches the probe past the static casters the cascades leave out; every other `w` is 0.
///
/// While [`FORWARD_FLAG_PROBES_PAGED`] is set (LGT-37) the buffer holds many volumes, one a
/// streamed cell: its first `probe_dims.w` entries are a table over the ground plane, cell
/// `(x, z)` of [`ForwardProbeGrid`] at `z·dims.x + x`, whose `x` is the bits of the entry index
/// of that cell's page ([`PROBE_NO_PAGE`] for none). A page is a [`PROBE_PAGE_HEADER`]-entry
/// header, then its probes as above: entry 0 is the volume's probe (0, 0, 0) relative to the
/// table's origin and its spacing; entry 1 the bits of its dims, then [`PROBE_PAGE_SEAMS`] and from
/// bit [`PROBE_PAGE_PLACE_SHIFT`] on the number of the page's place ([`place_number`]); entry
/// 2 the bits of what each shadow channel holds (lighting's codes: 0 none, `u32::MAX` the
/// shadowed directional light, slot + 1 a local light, with [`PROBE_CHANNEL_UNMAPPED`] one that
/// counts only where it has no shadow map).
///
/// Rooms may have pages of their own (LGT-67). A table cell's `y` is then the bits of the entry
/// index of its list of rooms and its `z` how many there are, at most [`PROBE_ROOMS_PER_CELL`]; a
/// cell can have rooms and no page. A room in a list is two entries: the low corner of its box
/// relative to the table's origin and the bits of its page's entry index, then the high corner.
/// The first room that holds a point is read, with [`ROOM_INSET_M`] and [`ROOM_FRONT_M`], instead
/// of the cell's page, and a room's page has no [`PROBE_PAGE_SEAMS`].
///
/// The high corner's `w` is the bits of the entry index of the room's openings (LGT-69), 0 for none:
/// one entry with how many are open in `x`, at most [`PROBE_OPENINGS_PER_ROOM`], then
/// [`PROBE_OPENING_ENTRIES`] each: the centre on the box's edge and the bits of the other room's page
/// ([`PROBE_NO_PAGE`]: the leaf cell's page at the point that is read); the normal into the room and
/// half the width; the unit axis of the width and half the height; how far it is open and the share
/// of the light that the other side gives at the edge. A point in the room blends in the other page,
/// less the farther it is from the opening ([`ROOM_BLEND_M`], [`OPENING_SPREAD`]).
pub const FORWARD_PROBES: &str = "forward.probes";
/// Entries before a page's probes (LGT-37).
pub const PROBE_PAGE_HEADER: u32 = 3;
/// A table cell without a page.
pub const PROBE_NO_PAGE: u32 = u32::MAX;
/// Page flag: a point within half a spacing of the page's grid on the ground plane blends in the
/// neighbouring page, so cells meet without a seam.
pub const PROBE_PAGE_SEAMS: u32 = 1;
/// Where the number of a page's place ([`place_number`]) begins in the word of its flags.
pub const PROBE_PAGE_PLACE_SHIFT: u32 = 8;

/// A place as a number from 1 to below 2^24, which a page's flags and a packed light's `f32` both
/// hold: 1 outside, else a mix of the room's key, which two rooms seldom share. 0 is left for a
/// place that is not known.
pub fn place_number(room: Option<u64>) -> u32 {
    const ROOMS: u64 = (1 << 24) - 2;
    match room {
        None => 1,
        Some(key) => {
            let mut h = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            h = (h ^ (h >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
            2 + ((h ^ (h >> 32)) % ROOMS) as u32
        }
    }
}
/// The most rooms in a table cell's list (LGT-67).
pub const PROBE_ROOMS_PER_CELL: u32 = 16;
/// A point is in a room if it is in its box drawn in by this much on each side...
pub const ROOM_INSET_M: f32 = 0.05;
/// ...or if the point this far along its surface's normal is in the box: a wall's face may lie in
/// the box's side, and the normal says which side of the wall it is.
pub const ROOM_FRONT_M: f32 = 0.1;
/// How far outside its grid a probe volume or page is read, in spacings (LGT-70): half of one, which
/// its probes' cells cover, and a little more. The bake puts the lowest probes half a spacing over
/// flat ground, so the ground lies on that limit to the bit, and positions read back from a depth
/// buffer fall on both sides of it.
pub const PROBE_REACH: f32 = 0.55;
/// The most openings of a room that light goes through without a step (LGT-69).
pub const PROBE_OPENINGS_PER_ROOM: u32 = 4;
/// Entries of an opening.
pub const PROBE_OPENING_ENTRIES: u32 = 4;
/// How far into a room, from an opening, the other side's probes are blended in.
pub const ROOM_BLEND_M: f32 = 1.0;
/// How much wider an opening's blend is, on each side, for each metre into the room.
pub const OPENING_SPREAD: f32 = 0.5;
/// A shadow channel's code for the shadowed directional light.
pub const PROBE_CHANNEL_SUN: u32 = u32::MAX;
/// With a local light's slot plus one, a shadow channel's code for a light that counts only in a
/// view where it has no shadow map (LGT-73). [`PROBE_CHANNEL_SUN`] has the bit too: ask for that
/// first.
pub const PROBE_CHANNEL_UNMAPPED: u32 = 1 << 31;
/// Depth32Float 2D texture, reverse-Z, one layer per cascade of directional light 0 and at
/// least two layers, so its default view is a 2D array.
pub const FORWARD_CASCADES: &str = "forward.cascades";
/// `R32Float` 2D texture (ENV-26): how much of directional light 0 gets through occluders the
/// cascades do not hold, such as clouds, laid out as [`ForwardSunOcclusion`] says. Lighting
/// imports it from its `SunOcclusion`; `fwd_direct` multiplies light 0 by it.
pub const FORWARD_SUN_OCCLUSION: &str = "forward.sun_occlusion";

/// `ForwardViewLight.counts.y` bits.
pub const FORWARD_FLAG_LOCAL_LIGHTS: u32 = 1;
pub const FORWARD_FLAG_SUN_SHADOW: u32 = 2;
pub const FORWARD_FLAG_PROBES: u32 = 4;
pub const FORWARD_FLAG_SUN_OCCLUSION: u32 = 8;
/// Directional light 0's static casters are left out of the cascades (lighting's
/// `r.shadow.method = baked`, LGT-23) and coefficient 1's `w` of [`FORWARD_PROBES`] holds its
/// visibility past them: `fwd_direct` multiplies light 0 by the probes' blend of it.
pub const FORWARD_FLAG_PROBE_SUN_SHADOW: u32 = 16;
/// [`FORWARD_PROBES`] is paged (LGT-37): [`ForwardProbeGrid`] is the page table.
pub const FORWARD_FLAG_PROBES_PAGED: u32 = 32;
/// `ForwardLocalLight.dir_kind.w` codes and the area flag in `color.w`; a publisher's light
/// record uses the same.
pub const FORWARD_KIND_POINT: u32 = 0;
pub const FORWARD_KIND_SPOT: u32 = 1;
pub const FORWARD_KIND_QUAD: u32 = 2;
pub const FORWARD_KIND_DISC: u32 = 3;
pub const FORWARD_KIND_TRIANGLE: u32 = 4;
pub const FORWARD_AREA_TWO_SIDED: u32 = 1;
/// Most cascades packed.
pub const MAX_FORWARD_CASCADES: usize = 4;

/// Graph names an environment feature imports per view for the fog part (ENV-19; one
/// publisher per view). Uniform, [`ForwardFog::BYTES`].
pub const FORWARD_FOG: &str = "forward.fog";
/// 3D `Rgba16Float`, one texel a froxel of [`ForwardFog`]'s grid: the in-scattered light (rgb)
/// and the transmittance (a) from the eye to the far side of the froxel's slice. Sampled with
/// a linear filter.
pub const FORWARD_FOG_VOLUME: &str = "forward.fog_volume";

/// The grid of a view's integrated fog volume: `dims[0]` × `dims[1]` tiles of `tile_px`
/// render pixels, `dims[2]` slices spaced on the square of the view depth to `far_m` (slice
/// coordinate `s = dims[2]·√(depth / far_m)`). `Default` (all zero) is no fog.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForwardFog {
    pub dims: [u32; 3],
    pub tile_px: u32,
    pub far_m: f32,
}

impl ForwardFog {
    pub const BYTES: u64 = 32;

    /// The uniform block `FORWARD_FOG_WGSL` reads: `grid` (the dims, the tile size), then
    /// `params` (the far distance). Zero when any dimension, the tile or the distance is.
    pub fn to_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let live = self.dims.iter().all(|d| *d > 0) && self.tile_px > 0 && self.far_m > 0.0;
        if !live {
            return out;
        }
        let words = [
            self.dims[0],
            self.dims[1],
            self.dims[2],
            self.tile_px,
            self.far_m.to_bits(),
        ];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

/// Graph names a lighting feature imports per view for the volume part (LGT-16; one publisher
/// per view). Uniform, [`ForwardVolume::BYTES`].
pub const FORWARD_VOLUME: &str = "forward.volume";
/// `Rgba16Float` 2D array, one layer a slice of cells (at least two layers, so its default view
/// is an array), [`FORWARD_VOLUME_BLOCKS`] blocks of `dims[0]` texels along x, one a
/// coefficient of the light arriving at the cell's centre: block 0 is L0 (rgb) and the share of
/// directional light 0 that reaches the centre (a); blocks 1, 2 and 3 are the L1 coefficients
/// of y, z and x (rgb). Radiance SH in the probes' basis ([`FORWARD_PROBES`]); directional
/// lights are not in it. Sampled with a linear filter.
pub const FORWARD_LIGHTING_VOLUME: &str = "forward.lighting_volume";
pub const FORWARD_VOLUME_BLOCKS: u32 = 4;

/// The cell grid of a view's lighting volume: cell `(x, y, z)` covers render pixels
/// `[x, x + 1) × cell_px` and slice coordinates `[z, z + 1)`, where a view distance `d` is at
/// `ln(d / near_m) × slice_scale` (perspective) or `(d − near_m) × slice_scale`
/// (orthographic). `Default` (all zero) is no volume.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForwardVolume {
    pub dims: [u32; 3],
    pub near_m: f32,
    pub slice_scale: f32,
    pub cell_px: f32,
}

impl ForwardVolume {
    pub const BYTES: u64 = 32;

    /// Every dimension, the cell size and the near distance are positive.
    pub fn is_live(&self) -> bool {
        self.dims.iter().all(|d| *d > 0)
            && self.cell_px > 0.0
            && self.near_m > 0.0
            && self.slice_scale > 0.0
    }

    /// The uniform block `FORWARD_VOLUME_WGSL` reads: `grid` (the dims, 0), then `params` (near,
    /// slice scale, cell size, 0). Zero when the grid is not live.
    pub fn to_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        if !self.is_live() {
            return out;
        }
        let words = [
            self.dims[0],
            self.dims[1],
            self.dims[2],
            0,
            self.near_m.to_bits(),
            self.slice_scale.to_bits(),
            self.cell_px.to_bits(),
            0,
        ];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// The texture's size: `(BLOCKS × dims[0], dims[1])` texels and `max(dims[2], 2)` layers.
    pub fn texture_size(&self) -> (u32, u32, u32) {
        (
            FORWARD_VOLUME_BLOCKS * self.dims[0].max(1),
            self.dims[1].max(1),
            self.dims[2].max(2),
        )
    }
}

/// One local light as forward passes read it, 64 bytes. Positions are relative to the GPU
/// scene origin; a range of 0 lights nothing.
///
/// ```text
/// kind          pos_range        color                dir_kind        cone
/// point (0)     position, range  rgb × cd, any        any, 0          -1, 0, 1, any
/// spot (1)      position, range  rgb × cd, any        axis, 1         cos(outer), scale, offset, any
/// quad (2)      centre, range    rgb × nits, flags    half_v, 2       half_u, any
/// disc (3)      centre, range    rgb × nits, flags    unit normal, 3  radius, 0, 0, any
/// triangle (4)  vertex a, range  rgb × nits, flags    edge1, 4        edge2, any
/// ```
///
/// The spot axis is the way the light travels; a quad faces half_u × half_v, a triangle
/// edge1 × edge2. `flags` is [`FORWARD_AREA_TWO_SIDED`] (and other bits forward passes ignore),
/// as a float.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForwardLocalLight {
    pub pos_range: [f32; 4],
    pub color: [f32; 4],
    pub dir_kind: [f32; 4],
    pub cone: [f32; 4],
}

impl ForwardLocalLight {
    pub const BYTES: u64 = 64;

    /// The four `vec4`s in field order, little-endian `f32`.
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        let words = self
            .pos_range
            .iter()
            .chain(&self.color)
            .chain(&self.dir_kind)
            .chain(&self.cone);
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    pub fn kind(&self) -> u32 {
        (self.dir_kind[3] + 0.5) as u32
    }
}

/// The froxel grid of a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardFroxels {
    pub dims: [u32; 3],
    /// Most lights one froxel's list is read for.
    pub max_per_froxel: u32,
    /// Slice near and far (view distance, m).
    pub near_m: f32,
    pub far_m: f32,
    /// Slices per unit of ln(d / near) (perspective) or per metre (orthographic).
    pub slice_scale: f32,
    /// Tile size in render pixels.
    pub tile_px: u32,
}

/// One cascade of directional light 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardCascade {
    /// Relative to the scene origin, reverse-Z.
    pub view_proj: Mat4,
    pub texel_m: f32,
    pub depth_m: f32,
    /// The cascade's far split, view distance in metres.
    pub far_m: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardShadowFilter {
    /// Cascade resolution in texels (packed as at least 1).
    pub resolution: u32,
    pub normal_bias_texels: f32,
    pub constant_bias_texels: f32,
    pub radius_texels: f32,
    /// PCF taps (packed as at least 1).
    pub samples: u32,
}

impl Default for ForwardShadowFilter {
    fn default() -> Self {
        Self {
            resolution: 1,
            normal_bias_texels: 0.0,
            constant_bias_texels: 0.0,
            radius_texels: 0.0,
            samples: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardProbeGrid {
    /// Probe (0, 0, 0), relative to the scene origin; paged, the table's corner.
    pub origin: Vec3,
    /// Paged, the side of a table cell.
    pub spacing_m: f32,
    /// Paged, the table's cells along x, 1, along z.
    pub dims: [u32; 3],
    /// The buffer is paged ([`FORWARD_FLAG_PROBES_PAGED`]).
    pub paged: bool,
}

/// Where [`FORWARD_SUN_OCCLUSION`] lies (ENV-26; lighting's `SunOcclusion`): a square map over
/// `extent_m` on the horizontal plane at `centre`'s height, read where the ray toward the light
/// through a point crosses that plane (bilinear, held at the edge), fading to no occlusion over
/// `fade_m` above the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardSunOcclusion {
    /// The map's centre, relative to the scene origin.
    pub centre: Vec3,
    pub extent_m: f32,
    /// Toward the light (unit; its y is held at 1e-3 or more when packed).
    pub to_light: Vec3,
    pub fade_m: f32,
}

/// The per-view half of forward lighting (LGT-14), written by the publisher into
/// [`FORWARD_VIEW_LIGHT`]. `Default` lights nothing beyond [`ForwardLight`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForwardViewLight {
    /// None: no local lights.
    pub froxels: Option<ForwardFroxels>,
    /// Directional light 0's cascades, nearest first. Empty: it is unshadowed.
    pub cascades: Vec<ForwardCascade>,
    pub shadow: ForwardShadowFilter,
    /// None: ambient light is the sky's.
    pub probes: Option<ForwardProbeGrid>,
    /// None: nothing beyond the cascades occludes light 0 (ENV-26).
    pub sun_occlusion: Option<ForwardSunOcclusion>,
    /// The probes' first shadow channel is light 0's static visibility (LGT-23); read only
    /// while the probes are live.
    pub probe_sun_shadow: bool,
}

impl ForwardViewLight {
    pub const BYTES: u64 = 464;

    /// The froxels, when every dimension is non-zero.
    fn live_froxels(&self) -> Option<&ForwardFroxels> {
        self.froxels
            .as_ref()
            .filter(|f| f.dims.iter().all(|d| *d > 0))
    }

    /// The probe grid, when it has probes and a spacing.
    fn live_probes(&self) -> Option<&ForwardProbeGrid> {
        self.probes
            .as_ref()
            .filter(|p| p.dims.iter().product::<u32>() > 0 && p.spacing_m > 0.0)
    }

    /// `counts.y` as packed.
    pub fn flags(&self) -> u32 {
        let mut flags = 0;
        if self.live_froxels().is_some() {
            flags |= FORWARD_FLAG_LOCAL_LIGHTS;
        }
        if !self.cascades.is_empty() {
            flags |= FORWARD_FLAG_SUN_SHADOW;
        }
        if self.live_probes().is_some() {
            flags |= FORWARD_FLAG_PROBES;
        }
        if self.sun_occlusion.is_some() {
            flags |= FORWARD_FLAG_SUN_OCCLUSION;
        }
        if self.probe_sun_shadow && self.live_probes().is_some() {
            flags |= FORWARD_FLAG_PROBE_SUN_SHADOW;
        }
        if self.live_probes().is_some_and(|p| p.paged) {
            flags |= FORWARD_FLAG_PROBES_PAGED;
        }
        flags
    }

    /// The uniform block `FORWARD_LIGHT_WGSL` reads as `ForwardViewLight`.
    pub fn to_bytes(&self) -> [u8; 464] {
        let mut words = [0u32; 116];
        let flags = self.flags();
        if flags == 0 && *self == Self::default() {
            return [0; 464];
        }
        let cascades: Vec<&ForwardCascade> =
            self.cascades.iter().take(MAX_FORWARD_CASCADES).collect();
        let f = |v: f32| v.to_bits();
        words[0] = cascades.len() as u32;
        words[1] = flags;
        words[2] = self.shadow.samples.max(1);
        if let Some(fx) = self.live_froxels() {
            words[4..8].copy_from_slice(&[fx.dims[0], fx.dims[1], fx.dims[2], fx.max_per_froxel]);
            words[8..12].copy_from_slice(&[
                f(fx.near_m),
                f(fx.far_m),
                f(fx.slice_scale),
                f(fx.tile_px as f32),
            ]);
        }
        words[12..16].copy_from_slice(&[
            f(self.shadow.resolution.max(1) as f32),
            f(self.shadow.normal_bias_texels),
            f(self.shadow.constant_bias_texels),
            f(self.shadow.radius_texels),
        ]);
        for (i, c) in cascades.iter().enumerate() {
            words[16 + i] = f(c.far_m);
        }
        if let Some(p) = self.live_probes() {
            words[20..24].copy_from_slice(&[
                f(p.origin.x),
                f(p.origin.y),
                f(p.origin.z),
                f(p.spacing_m),
            ]);
            words[24..28].copy_from_slice(&[
                p.dims[0],
                p.dims[1],
                p.dims[2],
                p.dims.iter().product(),
            ]);
        }
        for (i, c) in cascades.iter().enumerate() {
            let at = 28 + 20 * i;
            for (k, v) in c
                .view_proj
                .to_cols_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                words[at + k] = f(v);
            }
            words[at + 16..at + 20].copy_from_slice(&[f(c.texel_m), f(c.depth_m), f(c.far_m), 0]);
        }
        if let Some(o) = &self.sun_occlusion {
            let (c, l) = (o.centre, o.to_light);
            words[108..112].copy_from_slice(&[f(c.x), f(c.y), f(c.z), f(o.extent_m.max(1e-3))]);
            words[112..116].copy_from_slice(&[
                f(l.x),
                f(l.y.max(1e-3)),
                f(l.z),
                f(o.fade_m.max(1e-3)),
            ]);
        }
        let mut out = [0u8; 464];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

/// The cascade binding's type: a depth 2D array.
const DEPTH_2D_ARRAY: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Depth,
    dimension: ViewDimension::D2Array,
    multisampled: false,
};

/// Group 2 bindings 2..=9 of every forward pipeline, visible to `visibility`:
/// 2 ForwardLight (uniform), 3 ForwardViewLight (uniform), 4 lights, 5 froxel grid,
/// 6 froxel lights, 7 probes (storage, read), 8 cascades (depth, 2D array),
/// 9 shadow sampler (comparison), 16 the sun occlusion map (ENV-26; float, not filterable,
/// 2D, read with `textureLoad`), and the reflection captures (LGT-17): 17 the view's
/// [`CaptureBlock`] (uniform), 18 the capture cubes (float, filterable, cube array), 19 a
/// linear, mip-linear, clamping sampler (the renderer's). Bindings 0 and 1 are the pipeline's
/// own (the translucent list; materials' scene depth); 10..=12 are the fog
/// ([`forward_fog_layout_entries`]), 13..=15 the lighting volume
/// ([`forward_volume_layout_entries`]); 20 and up are reserved (local shadows or VSM).
pub fn forward_light_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry> {
    let entry = |binding, ty| BindGroupLayoutEntry::new(binding, visibility, ty);
    vec![
        entry(2, BindingType::UniformBuffer),
        entry(3, BindingType::UniformBuffer),
        entry(4, BindingType::STORAGE_READ),
        entry(5, BindingType::STORAGE_READ),
        entry(6, BindingType::STORAGE_READ),
        entry(7, BindingType::STORAGE_READ),
        entry(8, DEPTH_2D_ARRAY),
        entry(9, BindingType::Sampler(SamplerKind::Comparison)),
        entry(16, BindingType::TEXTURE_2D_UNFILTERED),
        entry(17, BindingType::UniformBuffer),
        entry(18, FLOAT_CUBE_ARRAY),
        entry(19, BindingType::Sampler(SamplerKind::Filtering)),
    ]
}

/// The capture binding's type: a filterable float cube array.
const FLOAT_CUBE_ARRAY: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::CubeArray,
    multisampled: false,
};

/// The volume binding's type: a filterable float 3D texture.
const FLOAT_3D: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

/// Group 2 bindings 10..=12 of a forward pipeline that takes the fog (ENV-19), visible to
/// `visibility`: 10 ForwardFog (uniform), 11 the integrated volume (3D float), 12 a linear,
/// clamping sampler (the renderer's).
pub fn forward_fog_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry> {
    let entry = |binding, ty| BindGroupLayoutEntry::new(binding, visibility, ty);
    vec![
        entry(10, BindingType::UniformBuffer),
        entry(11, FLOAT_3D),
        entry(12, BindingType::Sampler(SamplerKind::Filtering)),
    ]
}

/// The volume binding's type: a filterable float 2D array.
const FLOAT_2D_ARRAY: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D2Array,
    multisampled: false,
};

/// Group 2 bindings 13..=15 of a forward pipeline that reads the lighting volume (LGT-16),
/// visible to `visibility`: 13 ForwardVolume (uniform), 14 the volume (float, 2D array), 15 the
/// renderer's linear, clamping sampler (the one the fog part binds at 12). It also needs bindings 2..=9
/// ([`forward_light_layout_entries`]): the volume's reader takes the directional lights from
/// them, and their ambient where nothing is published.
pub fn forward_volume_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry> {
    let entry = |binding, ty| BindGroupLayoutEntry::new(binding, visibility, ty);
    vec![
        entry(13, BindingType::UniformBuffer),
        entry(14, FLOAT_2D_ARRAY),
        entry(15, BindingType::Sampler(SamplerKind::Filtering)),
    ]
}

/// What the GPU scene keeps for forward passes: the frame's ForwardLight and a fallback for
/// every input a feature may not publish ([`crate::GpuScene::forward_bindings`]).
#[derive(Clone, Copy, Debug)]
pub struct ForwardBindings {
    /// Binding 2: [`crate::GpuScene::forward_light_buffer`].
    pub light: Buffer,
    /// Fallbacks for 3 to 8: a zero ForwardViewLight (464 bytes), one zero light (64), one
    /// empty froxel (8), one index (4), one invalid probe (144), and a 1×1, one-layer
    /// Depth32Float texture (SAMPLED | DEPTH_STENCIL) as an explicit D2Array view.
    pub view_light: Buffer,
    pub lights: Buffer,
    pub froxel_grid: Buffer,
    pub froxel_lights: Buffer,
    pub probes: Buffer,
    pub cascades: TextureView,
    /// Binding 9, always the renderer's: a linear `GreaterEqual` comparison sampler for
    /// reverse-Z shadow maps.
    pub shadow_sampler: Sampler,
    /// Fallbacks for 10 and 11: a zero ForwardFog (32 bytes; no fog) and a 1³ `Rgba16Float`
    /// volume of (0, 0, 0, 1).
    pub fog: Buffer,
    pub fog_volume: Texture,
    /// Binding 12, always the renderer's: linear, clamped to the edge. The environment's opaque
    /// composite samples its volume with it too.
    pub fog_sampler: Sampler,
    /// Fallbacks for 13 and 14 (LGT-16): a zero ForwardVolume (32 bytes; no volume) and a
    /// 4 × 1, two-layer `Rgba16Float` texture of zeros as an explicit D2Array view. Binding 15
    /// is [`Self::fog_sampler`].
    pub volume: Buffer,
    pub volume_texture: TextureView,
    /// Fallback for 16 (ENV-26): a 1×1 `R32Float` texture of 1 (nothing occluded).
    pub sun_occlusion: Texture,
    /// Fallbacks for 17 and 18 (LGT-17): a [`CaptureBlock`] with no captures and one black
    /// 1×1 `Rgba16Float` cube as an explicit cube-array view.
    pub captures: Buffer,
    pub capture_cubes: TextureView,
    /// Binding 19, always the renderer's: linear, mip-linear, clamped to the edge.
    pub capture_sampler: Sampler,
}

impl ForwardBindings {
    /// Destroys the fallbacks, their samplers and the textures behind their views; not
    /// [`Self::light`], which is the GPU scene's own (REND-52).
    pub(crate) fn destroy(&self, device: &Device) {
        for buffer in [
            self.view_light,
            self.lights,
            self.froxel_grid,
            self.froxel_lights,
            self.probes,
            self.fog,
            self.volume,
            self.captures,
        ] {
            device.destroy_buffer(buffer);
        }
        for view in [self.cascades, self.volume_texture, self.capture_cubes] {
            let texture = device.view_texture(view);
            device.destroy_texture_view(view);
            if let Some(texture) = texture {
                device.destroy_texture(texture);
            }
        }
        for texture in [self.fog_volume, self.sun_occlusion] {
            device.destroy_texture(texture);
        }
        for sampler in [self.shadow_sampler, self.fog_sampler, self.capture_sampler] {
            device.destroy_sampler(sampler);
        }
    }

    /// The fallbacks, created with the GPU scene, which frees them when dropped
    /// ([`Self::destroy`]).
    pub(crate) fn new(device: &Device, light: Buffer) -> Result<Self, RenderError> {
        let zeros = |label: &str, size: u64, usage: BufferUsage| -> Result<Buffer, RenderError> {
            let buffer = device.create_buffer(&BufferDesc::new(
                label,
                size,
                usage | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
            ))?;
            device.write_buffer(buffer, 0, &vec![0u8; size as usize])?;
            Ok(buffer)
        };
        let storage = BufferUsage::STORAGE;
        let cascade_texture = device.create_texture(
            &TextureDesc::d2(
                "renderer.forward.cascades",
                1,
                1,
                Format::Depth32Float,
                TextureUsage::SAMPLED | TextureUsage::DEPTH_STENCIL,
            )
            .with_layers(1),
        )?;
        let cascades = device.create_texture_view(
            cascade_texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::D2Array),
                ..TextureViewDesc::default()
            },
        )?;
        let shadow_sampler = device.create_sampler(&SamplerDesc {
            label: "renderer.forward.shadow".into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address: Default::default(),
            anisotropy: 1,
            compare: Some(CompareFunction::GreaterEqual),
        })?;
        let mut volume = TextureDesc::d2(
            "renderer.forward.fog_volume",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
        );
        volume.dimension = TextureDimension::D3;
        let fog_volume = device.create_texture(&volume)?;
        // (0, 0, 0, 1) as halves: no light, all of it through.
        let one = 0x3c00u16.to_le_bytes();
        device.write_texture(
            fog_volume,
            &TextureRegion::full(1, 1),
            &[0, 0, 0, 0, 0, 0, one[0], one[1]],
            None,
        )?;
        let volume_texture = device.create_texture(
            &TextureDesc::d2(
                "renderer.forward.lighting_volume",
                FORWARD_VOLUME_BLOCKS,
                1,
                Format::Rgba16Float,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
            )
            .with_layers(2),
        )?;
        let volume_texture = device.create_texture_view(
            volume_texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::D2Array),
                ..TextureViewDesc::default()
            },
        )?;
        let sun_occlusion = device.create_texture(&TextureDesc::d2(
            "renderer.forward.sun_occlusion",
            1,
            1,
            Format::R32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
        ))?;
        device.write_texture(
            sun_occlusion,
            &TextureRegion::full(1, 1),
            &1.0f32.to_le_bytes(),
            None,
        )?;
        let mut cube = TextureDesc::d2(
            "renderer.forward.capture_cubes",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        cube.dimension = TextureDimension::Cube;
        cube.array_layers = 6;
        let cube = device.create_texture(&cube)?;
        device.write_texture(
            cube,
            &TextureRegion {
                extent: [1, 1, 6],
                ..TextureRegion::full(1, 1)
            },
            &[0u8; 48],
            None,
        )?;
        let capture_cubes = device.create_texture_view(
            cube,
            &TextureViewDesc {
                dimension: Some(ViewDimension::CubeArray),
                ..TextureViewDesc::default()
            },
        )?;
        let capture_sampler = device.create_sampler(&SamplerDesc {
            label: "renderer.forward.captures".into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address: AddressMode::ClampToEdge,
            anisotropy: 1,
            compare: None,
        })?;
        let fog_sampler = device.create_sampler(&SamplerDesc {
            label: "renderer.forward.fog".into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address: AddressMode::ClampToEdge,
            anisotropy: 1,
            compare: None,
        })?;
        Ok(Self {
            light,
            view_light: zeros(
                "renderer.forward.view_light",
                ForwardViewLight::BYTES,
                BufferUsage::UNIFORM,
            )?,
            lights: zeros("renderer.forward.lights", ForwardLocalLight::BYTES, storage)?,
            froxel_grid: zeros("renderer.forward.froxel_grid", 8, storage)?,
            froxel_lights: zeros("renderer.forward.froxel_lights", 4, storage)?,
            probes: zeros("renderer.forward.probes", 144, storage)?,
            cascades,
            shadow_sampler,
            fog: zeros(
                "renderer.forward.fog",
                ForwardFog::BYTES,
                BufferUsage::UNIFORM,
            )?,
            fog_volume,
            fog_sampler,
            volume: zeros(
                "renderer.forward.volume",
                ForwardVolume::BYTES,
                BufferUsage::UNIFORM,
            )?,
            volume_texture,
            sun_occlusion,
            captures: zeros(
                "renderer.forward.captures",
                CaptureBlock::BYTES,
                BufferUsage::UNIFORM,
            )?,
            capture_cubes,
            capture_sampler,
        })
    }
}

/// A forward pass's reads of its view's published forward lighting. Declared in setup,
/// resolved in the executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct ForwardLightReads {
    view_light: Option<GraphBuffer>,
    lights: Option<GraphBuffer>,
    froxel_grid: Option<GraphBuffer>,
    froxel_lights: Option<GraphBuffer>,
    probes: Option<GraphBuffer>,
    cascades: Option<GraphTexture>,
    sun_occlusion: Option<GraphTexture>,
    captures: Option<GraphBuffer>,
    capture_cubes: Option<GraphTexture>,
}

impl ForwardLightReads {
    /// Declares a read of each `forward.*` resource the pass's view has: the view light as
    /// `BufferRead::Uniform`, the four buffers as `BufferRead::Storage`, the cascades as
    /// `TextureRead::Sampled`. Absent ones stay unread.
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self {
        let mut buffer =
            |name: &str, usage: BufferRead| pass.buffer(name).map(|b| pass.read_buffer(b, usage));
        let view_light = buffer(FORWARD_VIEW_LIGHT, BufferRead::Uniform);
        let lights = buffer(FORWARD_LIGHTS, BufferRead::Storage);
        let froxel_grid = buffer(FORWARD_FROXEL_GRID, BufferRead::Storage);
        let froxel_lights = buffer(FORWARD_FROXEL_LIGHTS, BufferRead::Storage);
        let probes = buffer(FORWARD_PROBES, BufferRead::Storage);
        let cascades = pass
            .texture(FORWARD_CASCADES)
            .map(|t| pass.read_texture(t, TextureRead::Sampled));
        let sun_occlusion = pass
            .texture(FORWARD_SUN_OCCLUSION)
            .map(|t| pass.read_texture(t, TextureRead::Sampled));
        let captures = pass
            .buffer(FORWARD_CAPTURES)
            .map(|b| pass.read_buffer(b, BufferRead::Uniform));
        let capture_cubes = pass
            .texture(FORWARD_CAPTURE_CUBES)
            .map(|t| pass.read_texture(t, TextureRead::Sampled));
        Self {
            view_light,
            lights,
            froxel_grid,
            froxel_lights,
            probes,
            cascades,
            sun_occlusion,
            captures,
            capture_cubes,
        }
    }

    /// The view has `forward.view_light`: a feature published forward lighting for it.
    pub fn published(&self) -> bool {
        self.view_light.is_some()
    }

    /// Entries for bindings 2..=9 and 16..=19 in binding order: each published resource, else
    /// its fallback. The captures (17, 18) bind together or not at all. A published `forward.cascades` whose texture has fewer than two array layers
    /// binds the fallback.
    pub fn entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> Vec<BindGroupEntry> {
        self.bind_entries(ctx, bindings).into()
    }

    /// [`Self::entries`] without a heap allocation, for [`PassContext::bind`] (REND-30).
    pub fn bind_entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> [BindGroupEntry; 12] {
        let buffer = |read: Option<GraphBuffer>, fallback: Buffer| {
            BindingResource::buffer(read.and_then(|b| ctx.buffer(b)).unwrap_or(fallback))
        };
        let cascades = self
            .cascades
            .and_then(|t| ctx.texture(t))
            .filter(|t| {
                let layers = ctx.device.texture_desc(*t).map_or(0, |d| d.array_layers);
                debug_assert!(
                    layers >= 2,
                    "{FORWARD_CASCADES} needs at least two layers, has {layers}"
                );
                layers >= 2
            })
            .map_or(
                BindingResource::View(bindings.cascades),
                BindingResource::Texture,
            );
        let resources = [
            BindingResource::buffer(bindings.light),
            buffer(self.view_light, bindings.view_light),
            buffer(self.lights, bindings.lights),
            buffer(self.froxel_grid, bindings.froxel_grid),
            buffer(self.froxel_lights, bindings.froxel_lights),
            buffer(self.probes, bindings.probes),
            cascades,
            BindingResource::Sampler(bindings.shadow_sampler),
        ];
        let sun_occlusion = self
            .sun_occlusion
            .and_then(|t| ctx.texture(t))
            .unwrap_or(bindings.sun_occlusion);
        let mut binding = 1;
        let [a, b, c, d, e, f, g, h] = resources.map(|resource| {
            binding += 1;
            BindGroupEntry { binding, resource }
        });
        let sun_occlusion = BindGroupEntry {
            binding: 16,
            resource: BindingResource::Texture(sun_occlusion),
        };
        // Lighting publishes the block and the cubes it lists together.
        let (captures, cubes) = match (
            self.captures.and_then(|b| ctx.buffer(b)),
            self.capture_cubes.and_then(|t| ctx.texture(t)),
        ) {
            (Some(block), Some(cubes)) => (block, BindingResource::Texture(cubes)),
            _ => (
                bindings.captures,
                BindingResource::View(bindings.capture_cubes),
            ),
        };
        let captures = [
            BindGroupEntry {
                binding: 17,
                resource: BindingResource::buffer(captures),
            },
            BindGroupEntry {
                binding: 18,
                resource: cubes,
            },
            BindGroupEntry {
                binding: 19,
                resource: BindingResource::Sampler(bindings.capture_sampler),
            },
        ];
        let [cb, cc, cs] = captures;
        [a, b, c, d, e, f, g, h, sun_occlusion, cb, cc, cs]
    }
}

/// A forward pass's reads of its view's published fog (ENV-19). Declared in setup, resolved
/// in the executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct ForwardFogReads {
    fog: Option<GraphBuffer>,
    volume: Option<GraphTexture>,
}

impl ForwardFogReads {
    /// Declares a read of [`FORWARD_FOG`] (`BufferRead::Uniform`) and [`FORWARD_FOG_VOLUME`]
    /// (`TextureRead::Sampled`) when the pass's view has both; otherwise neither.
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self {
        let (Some(fog), Some(volume)) =
            (pass.buffer(FORWARD_FOG), pass.texture(FORWARD_FOG_VOLUME))
        else {
            return Self::default();
        };
        Self {
            fog: Some(pass.read_buffer(fog, BufferRead::Uniform)),
            volume: Some(pass.read_texture(volume, TextureRead::Sampled)),
        }
    }

    /// The view has fog published for it.
    pub fn published(&self) -> bool {
        self.fog.is_some()
    }

    /// Entries for bindings 10..=12: the published fog, else the fallbacks (no fog).
    pub fn entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> Vec<BindGroupEntry> {
        self.bind_entries(ctx, bindings).into()
    }

    /// [`Self::entries`] without a heap allocation, for [`PassContext::bind`] (REND-30).
    pub fn bind_entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> [BindGroupEntry; 3] {
        let published = self
            .fog
            .and_then(|b| ctx.buffer(b))
            .zip(self.volume.and_then(|t| ctx.texture(t)));
        let (fog, volume) = published.unwrap_or((bindings.fog, bindings.fog_volume));
        [
            BindGroupEntry {
                binding: 10,
                resource: BindingResource::buffer(fog),
            },
            BindGroupEntry {
                binding: 11,
                resource: BindingResource::Texture(volume),
            },
            BindGroupEntry {
                binding: 12,
                resource: BindingResource::Sampler(bindings.fog_sampler),
            },
        ]
    }
}

/// A forward pass's reads of its view's published lighting volume (LGT-16). Declared in setup,
/// resolved in the executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct ForwardVolumeReads {
    volume: Option<GraphBuffer>,
    texture: Option<GraphTexture>,
}

impl ForwardVolumeReads {
    /// Declares a read of [`FORWARD_VOLUME`] (`BufferRead::Uniform`) and
    /// [`FORWARD_LIGHTING_VOLUME`] (`TextureRead::Sampled`) when the pass's view has both;
    /// otherwise neither. The read is what keeps the publisher's pass from being culled.
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self {
        let (Some(volume), Some(texture)) = (
            pass.buffer(FORWARD_VOLUME),
            pass.texture(FORWARD_LIGHTING_VOLUME),
        ) else {
            return Self::default();
        };
        Self {
            volume: Some(pass.read_buffer(volume, BufferRead::Uniform)),
            texture: Some(pass.read_texture(texture, TextureRead::Sampled)),
        }
    }

    /// The view has a lighting volume published for it.
    pub fn published(&self) -> bool {
        self.volume.is_some()
    }

    /// Entries for bindings 13..=15: the published volume, else the fallbacks (no volume). A
    /// published texture with fewer than two layers binds the fallbacks.
    pub fn entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> Vec<BindGroupEntry> {
        self.bind_entries(ctx, bindings).into()
    }

    /// [`Self::entries`] without a heap allocation, for [`PassContext::bind`] (REND-30).
    pub fn bind_entries(
        &self,
        ctx: &PassContext<'_>,
        bindings: &ForwardBindings,
    ) -> [BindGroupEntry; 3] {
        let published = self.volume.and_then(|b| ctx.buffer(b)).zip(
            self.texture.and_then(|t| ctx.texture(t)).filter(|t| {
                let layers = ctx.device.texture_desc(*t).map_or(0, |d| d.array_layers);
                debug_assert!(
                    layers >= 2,
                    "{FORWARD_LIGHTING_VOLUME} needs at least two layers, has {layers}"
                );
                layers >= 2
            }),
        );
        let (volume, texture) = match published {
            Some((buffer, texture)) => (buffer, BindingResource::Texture(texture)),
            None => (
                bindings.volume,
                BindingResource::View(bindings.volume_texture),
            ),
        };
        [
            BindGroupEntry {
                binding: 13,
                resource: BindingResource::buffer(volume),
            },
            BindGroupEntry {
                binding: 14,
                resource: texture,
            },
            BindGroupEntry {
                binding: 15,
                resource: BindingResource::Sampler(bindings.fog_sampler),
            },
        ]
    }
}

/// The CPU copy of `FORWARD_LIGHT_WGSL`, term for term: the goldens' reference.
pub mod twin {
    use std::f32::consts::PI;

    use euc_math::Vec3;

    use super::{
        ForwardLight, ForwardLocalLight, ForwardProbeGrid, ForwardViewLight, ForwardVolume,
        FORWARD_AREA_TWO_SIDED, FORWARD_KIND_QUAD, FORWARD_KIND_SPOT, FORWARD_KIND_TRIANGLE,
        FORWARD_VOLUME_BLOCKS, MAX_FORWARD_CASCADES,
    };

    pub(crate) fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    pub(crate) fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
    }

    pub(crate) fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
        [a[0] * s, a[1] * s, a[2] * s]
    }

    pub(crate) fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
        [
            a[0] * (1.0 - t) + b[0] * t,
            a[1] * (1.0 - t) + b[1] * t,
            a[2] * (1.0 - t) + b[2] * t,
        ]
    }

    fn v3(a: [f32; 4]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }

    /// `fwd_brdf`: Lambert plus GGX (the deferred resolve's BRDF) split into (diffuse, specular),
    /// each times n·l.
    pub fn brdf(
        n: Vec3,
        v: Vec3,
        l: Vec3,
        base: [f32; 3],
        roughness: f32,
        metallic: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let nl = n.dot(l).max(0.0);
        if nl <= 0.0 {
            return ([0.0; 3], [0.0; 3]);
        }
        let nv = n.dot(v).abs().max(1e-4);
        let h = (v + l).normalize_or_zero();
        let nh = n.dot(h).clamp(0.0, 1.0);
        let vh = v.dot(h).clamp(0.0, 1.0);
        let roughness = roughness.clamp(0.045, 1.0);
        let a = roughness * roughness;
        let a2 = a * a;
        let f = (nh * a2 - nh) * nh + 1.0;
        let d = a2 / (PI * f * f);
        let gv = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
        let gl = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
        let vis = 0.5 / (gv + gl).max(1e-5);
        let f0 = mix([0.04; 3], base, metallic);
        let w = (1.0 - vh).powf(5.0);
        let fresnel = add(f0, scale([1.0 - f0[0], 1.0 - f0[1], 1.0 - f0[2]], w));
        (
            scale(base, (1.0 - metallic) / PI * nl),
            scale(fresnel, d * vis * nl),
        )
    }

    /// `fwd_env_brdf`: Karis' analytic fit.
    pub fn env_brdf(f0: [f32; 3], roughness: f32, nv: f32) -> [f32; 3] {
        let c0 = [-1.0, -0.0275, -0.572, 0.022];
        let c1 = [1.0, 0.0425, 1.04, -0.04];
        let r: [f32; 4] = std::array::from_fn(|i| roughness * c0[i] + c1[i]);
        let a004 = (r[0] * r[0]).min((-9.28 * nv).exp2()) * r[0] + r[1];
        let ab = [-1.04 * a004 + r[2], 1.04 * a004 + r[3]];
        [
            f0[0] * ab[0] + ab[1],
            f0[1] * ab[0] + ab[1],
            f0[2] * ab[0] + ab[1],
        ]
    }

    /// `fwd_fog_apply`: a premultiplied colour `(c, a)` with the fog `(S, T)` (`fwd_fog_at`'s
    /// in-scatter and transmittance) in front of it, `(T·c + a·S, a)`.
    pub fn fog_apply(color: [f32; 4], fog: [f32; 4]) -> [f32; 4] {
        let [c0, c1, c2, a] = color;
        [
            c0 * fog[3] + fog[0] * a,
            c1 * fog[3] + fog[1] * a,
            c2 * fog[3] + fog[2] * a,
            a,
        ]
    }

    pub fn sky_radiance(light: &ForwardLight, d: Vec3) -> [f32; 3] {
        if d.y >= 0.0 {
            light.sky_up
        } else {
            light.sky_down
        }
    }

    pub fn sky_irradiance(light: &ForwardLight, n: Vec3) -> [f32; 3] {
        let t = 0.5 + 0.5 * n.y.clamp(-1.0, 1.0);
        scale(
            add(scale(light.sky_up, t), scale(light.sky_down, 1.0 - t)),
            PI,
        )
    }

    /// `fwd_area_normal`.
    fn area_normal(light: &ForwardLocalLight, kind: u32) -> Vec3 {
        let (dir, cone) = (v3(light.dir_kind), v3(light.cone));
        if kind == FORWARD_KIND_QUAD {
            return cone.cross(dir).normalize_or_zero();
        }
        if kind == FORWARD_KIND_TRIANGLE {
            return dir.cross(cone).normalize_or_zero();
        }
        dir.normalize_or_zero()
    }

    /// `fwd_area_center_extent`: the centre (a triangle's centroid) and the largest distance
    /// from it to the emitter's edge.
    fn area_center_extent(light: &ForwardLocalLight, kind: u32) -> (Vec3, f32) {
        let p = v3(light.pos_range);
        let (dir, cone) = (v3(light.dir_kind), v3(light.cone));
        if kind == FORWARD_KIND_QUAD {
            return (p, (cone + dir).length().max((cone - dir).length()));
        }
        if kind == FORWARD_KIND_TRIANGLE {
            let g = p + (dir + cone) * (1.0 / 3.0);
            let e = (p - g)
                .length()
                .max((p + dir - g).length())
                .max((p + cone - g).length());
            return (g, e);
        }
        (p, light.cone[0].max(0.0))
    }

    /// `fwd_area_size`: one face's area.
    fn area_size(light: &ForwardLocalLight, kind: u32) -> f32 {
        let (dir, cone) = (v3(light.dir_kind), v3(light.cone));
        if kind == FORWARD_KIND_QUAD {
            return 4.0 * cone.cross(dir).length();
        }
        if kind == FORWARD_KIND_TRIANGLE {
            return 0.5 * dir.cross(cone).length();
        }
        PI * light.cone[0] * light.cone[0]
    }

    /// `fwd_local`: one local light at `p`, unshadowed; (diffuse, specular).
    pub fn local(
        light: &ForwardLocalLight,
        p: Vec3,
        n: Vec3,
        v: Vec3,
        base: [f32; 3],
        roughness: f32,
        metallic: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let zero = ([0.0; 3], [0.0; 3]);
        let kind = light.kind();
        let range = light.pos_range[3];
        let color = [light.color[0], light.color[1], light.color[2]];
        if kind >= FORWARD_KIND_QUAD {
            let two_sided = ((light.color[3] + 0.5) as u32 & FORWARD_AREA_TWO_SIDED) != 0;
            let normal = area_normal(light, kind);
            if !two_sided && normal.dot(p - v3(light.pos_range)) <= 0.0 {
                return zero;
            }
            let (centre, extent) = area_center_extent(light, kind);
            let d = ((p - centre).length() - extent).max(0.0);
            let ratio = d * d / (range * range).max(1e-8);
            let w = (1.0 - ratio * ratio).clamp(0.0, 1.0);
            let window = w * w;
            if window <= 0.0 {
                return zero;
            }
            let to = centre - p;
            let d2 = to.dot(to).max(1e-8);
            let l = to * (1.0 / d2.sqrt());
            let cos_l = -normal.dot(l);
            let cos_l = if two_sided {
                cos_l.abs()
            } else {
                cos_l.max(0.0)
            };
            let (bd, bs) = brdf(n, v, l, base, roughness, metallic);
            let s = scale(color, area_size(light, kind) * cos_l / d2 * window);
            return (mul(bd, s), mul(bs, s));
        }
        let to_light = v3(light.pos_range) - p;
        let dist2 = to_light.dot(to_light);
        if dist2 >= range * range {
            return zero;
        }
        let dist = dist2.sqrt();
        let l = to_light * (1.0 / dist.max(1e-5));
        let ratio = dist2 / (range * range);
        let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
        let mut attenuation = window * window / dist2.max(1e-4);
        if kind == FORWARD_KIND_SPOT {
            let a = ((l * -1.0).dot(v3(light.dir_kind)) * light.cone[1] + light.cone[2])
                .clamp(0.0, 1.0);
            attenuation *= a * a;
        }
        if attenuation <= 0.0 {
            return zero;
        }
        let (bd, bs) = brdf(n, v, l, base, roughness, metallic);
        (
            scale(mul(bd, color), attenuation),
            scale(mul(bs, color), attenuation),
        )
    }

    /// `fwd_froxel`; None when the view has no froxels (LOCAL_LIGHTS clear).
    pub fn froxel(
        view: &ForwardViewLight,
        pixel: [f32; 2],
        view_depth: f32,
        perspective: bool,
    ) -> Option<u32> {
        let fx = view.live_froxels()?;
        let g = fx.dims.map(|d| d.max(1));
        let tile_px = (fx.tile_px as f32).max(1.0);
        let tile = pixel.map(|p| (p.max(0.0) / tile_px) as u32);
        let near = fx.near_m.max(1e-6);
        let k = if perspective {
            (view_depth.max(1e-6) / near).ln() * fx.slice_scale
        } else {
            (view_depth - near) * fx.slice_scale
        };
        let slice = (k.floor().max(0.0) as u32).min(g[2] - 1);
        Some((slice * g[1] + tile[1].min(g[1] - 1)) * g[0] + tile[0].min(g[0] - 1))
    }

    /// `fwd_sun_occlusion` (ENV-26): the map of `size`² texels `texels` (x fastest) under
    /// `view`'s occlusion frame, read at `p` (relative to the scene origin) as lighting's
    /// `SunOcclusion::at` reads it. 1 when the view has no frame or the texels are short.
    /// `fwd_direct` multiplies light 0's cascade visibility by it: pass the product as
    /// [`ForwardInputs::sun_visibility`].
    pub fn sun_occlusion(view: &ForwardViewLight, size: u32, texels: &[f32], p: Vec3) -> f32 {
        let Some(o) = &view.sun_occlusion else {
            return 1.0;
        };
        let n = size.max(1) as i32;
        if texels.len() < (n * n) as usize {
            return 1.0;
        }
        let (m, extent, fade) = (o.centre, o.extent_m.max(1e-3), o.fade_m.max(1e-3));
        let l = Vec3::new(o.to_light.x, o.to_light.y.max(1e-3), o.to_light.z);
        let t = (m.y - p.y) / l.y;
        let qx = (p.x - m.x) + l.x * t;
        let qz = (p.z - m.z) + l.z * t;
        let top = (n - 1) as f32;
        let fx = (qx * (n as f32 / extent) + (0.5 * n as f32 - 0.5)).clamp(0.0, top);
        let fz = (qz * (n as f32 / extent) + (0.5 * n as f32 - 0.5)).clamp(0.0, top);
        let (x0, z0) = (fx.floor(), fz.floor());
        let (wx, wz) = (fx - x0, fz - z0);
        let (x0, z0) = (x0 as i32, z0 as i32);
        let (x1, z1) = ((x0 + 1).min(n - 1), (z0 + 1).min(n - 1));
        let at = |x: i32, z: i32| texels[(z * n + x) as usize];
        let top_row = at(x0, z0) + (at(x1, z0) - at(x0, z0)) * wx;
        let v = top_row + ((at(x0, z1) + (at(x1, z1) - at(x0, z1)) * wx) - top_row) * wz;
        let above = ((p.y - m.y) / fade).clamp(0.0, 1.0);
        v + (1.0 - v) * above
    }

    /// `fwd_probe_sun` (LGT-23): directional light 0's static visibility at `p`, coefficient
    /// 1's `w` blended as [`probe_sh`] blends the probes, a point up to half a spacing outside
    /// the grid taking the nearest probes; 1 when `FORWARD_FLAG_PROBE_SUN_SHADOW` is clear
    /// or no valid probe covers `p`. `fwd_direct`
    /// multiplies light 0 by it: pass the product as [`ForwardInputs::sun_visibility`].
    pub fn probe_sun(view: &ForwardViewLight, probes: &[[f32; 4]], p: Vec3) -> f32 {
        probe_sun_at(view, probes, p, Vec3::ZERO)
    }

    /// [`probe_sun`] on a surface with this normal, which says on which side of a room's wall it is
    /// (LGT-67); zero for none.
    pub fn probe_sun_at(
        view: &ForwardViewLight,
        probes: &[[f32; 4]],
        p: Vec3,
        normal: Vec3,
    ) -> f32 {
        if view.flags() & super::FORWARD_FLAG_PROBE_SUN_SHADOW == 0 {
            return 1.0;
        }
        let Some(grid) = view.live_probes() else {
            return 1.0;
        };
        if grid.paged {
            return paged_visibility_at(grid, probes, p, super::PROBE_CHANNEL_SUN, normal);
        }
        let dims = grid.dims;
        let g = (p - grid.origin) * (1.0 / grid.spacing_m);
        let g = [g.x, g.y, g.z];
        let hi = |i: usize| dims[i] as f32 - 1.0;
        if (0..3).any(|i| g[i] < -super::PROBE_REACH || g[i] > hi(i) + super::PROBE_REACH) {
            return 1.0;
        }
        let g: [f32; 3] = std::array::from_fn(|i| g[i].clamp(0.0, hi(i)));
        let base: [u32; 3] = std::array::from_fn(|i| (g[i].floor() as u32).min(dims[i].max(2) - 2));
        let t: [f32; 3] = std::array::from_fn(|i| (g[i] - base[i] as f32).clamp(0.0, 1.0));
        let (mut sum, mut weight) = (0.0f32, 0.0f32);
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let c: [u32; 3] = std::array::from_fn(|i| (base[i] + o[i]).min(dims[i] - 1));
            let index = ((c[2] * dims[1] + c[1]) * dims[0] + c[0]) as usize;
            if (index + 1) * 9 > probes.len() || probes[index * 9][3] < 0.5 {
                continue;
            }
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            if w <= 0.0 {
                continue;
            }
            sum += probes[index * 9 + 1][3] * w;
            weight += w;
        }
        if weight <= 1e-6 {
            1.0
        } else {
            sum / weight
        }
    }

    /// `fwd_cascade_index` over the packed cascades.
    pub fn cascade_index(view: &ForwardViewLight, view_depth: f32) -> usize {
        let count = view.cascades.len().min(MAX_FORWARD_CASCADES);
        view.cascades[..count]
            .iter()
            .position(|c| view_depth < c.far_m)
            .unwrap_or(count)
    }

    /// `fwd_probe_sh`: the blended coefficients, or None where it gives weight 0 (or PROBES
    /// clear). `probes` is the buffer, 9 entries per probe.
    pub fn probe_sh(
        view: &ForwardViewLight,
        probes: &[[f32; 4]],
        p: Vec3,
    ) -> Option<[[f32; 3]; 9]> {
        probe_sh_at(view, probes, p, Vec3::ZERO)
    }

    /// [`probe_sh`] on a surface with this normal, which says on which side of a room's wall it is
    /// (LGT-67); zero for none.
    pub fn probe_sh_at(
        view: &ForwardViewLight,
        probes: &[[f32; 4]],
        p: Vec3,
        normal: Vec3,
    ) -> Option<[[f32; 3]; 9]> {
        let grid = view.live_probes()?;
        if grid.paged {
            return paged_sh(grid, probes, p, normal);
        }
        let dims = grid.dims;
        let g = (p - grid.origin) * (1.0 / grid.spacing_m);
        let g = [g.x, g.y, g.z];
        if (0..3).any(|i| g[i] < 0.0 || g[i] > dims[i] as f32 - 1.0) {
            return None;
        }
        let base: [u32; 3] = std::array::from_fn(|i| (g[i].floor() as u32).min(dims[i].max(2) - 2));
        let t: [f32; 3] = std::array::from_fn(|i| (g[i] - base[i] as f32).clamp(0.0, 1.0));
        let mut out = [[0.0f32; 3]; 9];
        let mut weight = 0.0;
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let c: [u32; 3] = std::array::from_fn(|i| (base[i] + o[i]).min(dims[i] - 1));
            let index = ((c[2] * dims[1] + c[1]) * dims[0] + c[0]) as usize;
            if (index + 1) * 9 > probes.len() {
                continue;
            }
            if probes[index * 9][3] < 0.5 {
                continue;
            }
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            if w <= 0.0 {
                continue;
            }
            for (k, coefficient) in out.iter_mut().enumerate() {
                let c = probes[index * 9 + k];
                *coefficient = add(*coefficient, [c[0] * w, c[1] * w, c[2] * w]);
            }
            weight += w;
        }
        if weight <= 1e-6 {
            return None;
        }
        Some(out.map(|c| scale(c, 1.0 / weight)))
    }

    /// `fwd_page_at`: the entry index of the page holding `q` (relative to the table's corner).
    fn page_at(grid: &ForwardProbeGrid, probes: &[[f32; 4]], q: Vec3) -> Option<usize> {
        let page = table_entry(grid, probes, q)?[0];
        (page != super::PROBE_NO_PAGE).then_some(page as usize)
    }

    /// The bits of the table's entry for `q`.
    fn table_entry(grid: &ForwardProbeGrid, probes: &[[f32; 4]], q: Vec3) -> Option<[u32; 4]> {
        let tx = (q.x / grid.spacing_m).floor();
        let tz = (q.z / grid.spacing_m).floor();
        if tx < 0.0 || tz < 0.0 || tx >= grid.dims[0] as f32 || tz >= grid.dims[2] as f32 {
            return None;
        }
        let i = tz as usize * grid.dims[0] as usize + tx as usize;
        Some(probes.get(i)?.map(f32::to_bits))
    }

    /// The page a read begins with, and the one across the opening it is in, with its share.
    #[derive(Clone, Copy, Default)]
    struct OwnPage {
        page: Option<usize>,
        other: Option<usize>,
        w: f32,
    }

    fn has_page(page: u32) -> Option<usize> {
        (page != super::PROBE_NO_PAGE).then_some(page as usize)
    }

    /// `fwd_opening_weight` (LGT-69): the share of the other side's light at `q`, for the opening
    /// whose entries these are.
    fn opening_weight(opening: &[[f32; 4]], q: Vec3) -> f32 {
        let (n, u) = (v3(opening[1]), v3(opening[2]));
        let (half_width, half_height) = (opening[1][3], opening[2][3]);
        let r = q - v3(opening[0]);
        let d = r.dot(n).max(0.0);
        let beside = (r.dot(u).abs() - half_width)
            .max(r.dot(n.cross(u)).abs() - half_height)
            .max(0.0);
        let within = if d > 0.0 {
            (1.0 - beside / (super::OPENING_SPREAD * d)).max(0.0)
        } else if beside > 0.0 {
            0.0
        } else {
            1.0
        };
        let [open, share, ..] = opening[3];
        open * share * (1.0 - d / super::ROOM_BLEND_M).max(0.0) * within
    }

    /// `fwd_own_page` (LGT-67): the page of the first room that holds `q`, with what comes through
    /// its openings (LGT-69), else its cell's.
    fn own_page(grid: &ForwardProbeGrid, probes: &[[f32; 4]], q: Vec3, normal: Vec3) -> OwnPage {
        let Some([page, list, rooms, _]) = table_entry(grid, probes, q) else {
            return OwnPage::default();
        };
        let front = q + normal * super::ROOM_FRONT_M;
        let within = |p: Vec3, lo: Vec3, hi: Vec3| {
            (lo.x..=hi.x).contains(&p.x)
                && (lo.y..=hi.y).contains(&p.y)
                && (lo.z..=hi.z).contains(&p.z)
        };
        for k in 0..rooms.min(super::PROBE_ROOMS_PER_CELL) as usize {
            let at = list as usize + 2 * k;
            let (Some(lo), Some(hi)) = (probes.get(at), probes.get(at + 1)) else {
                break;
            };
            let (room, openings) = (lo[3].to_bits(), hi[3].to_bits() as usize);
            let [lo, hi] = [lo, hi].map(|c| v3(*c));
            let m = super::ROOM_INSET_M;
            let inset = Vec3::new(m, m, m);
            if within(q, lo + inset, hi - inset) || normal != Vec3::ZERO && within(front, lo, hi) {
                let mut own = OwnPage {
                    page: Some(room as usize),
                    ..OwnPage::default()
                };
                if openings == 0 {
                    return own;
                }
                let size = super::PROBE_OPENING_ENTRIES as usize;
                let open = probes.get(openings).map_or(0, |e| e[0].to_bits());
                for i in 0..open.min(super::PROBE_OPENINGS_PER_ROOM) as usize {
                    let first = openings + 1 + size * i;
                    let Some(opening) = probes.get(first..first + size) else {
                        break;
                    };
                    let w = opening_weight(opening, q);
                    if w > own.w {
                        own.w = w;
                        own.other = has_page(opening[0][3].to_bits()).or(has_page(page));
                    }
                }
                return own;
            }
        }
        OwnPage {
            page: has_page(page),
            ..OwnPage::default()
        }
    }

    fn page_dims(probes: &[[f32; 4]], page: usize) -> [u32; 3] {
        let h = probes.get(page + 1).copied().unwrap_or([0.0; 4]);
        [h[0].to_bits(), h[1].to_bits(), h[2].to_bits()]
    }

    /// `fwd_page_coord`: `q`'s grid coordinate in a page, unclamped.
    fn page_coord(probes: &[[f32; 4]], page: usize, q: Vec3) -> [f32; 3] {
        let h = probes.get(page).copied().unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let s = 1.0 / h[3];
        [(q.x - h[0]) * s, (q.y - h[1]) * s, (q.z - h[2]) * s]
    }

    /// The trilinear corners of a page's grid around `g`, clamped to the grid: each probe's
    /// first entry and weight, over valid probes only; none beyond [`super::PROBE_REACH`]
    /// above or below.
    fn page_corners(probes: &[[f32; 4]], page: usize, g: [f32; 3]) -> Vec<(usize, f32)> {
        let dims = page_dims(probes, page);
        if dims.contains(&0) {
            return Vec::new();
        }
        let hi = |i: usize| dims[i] as f32 - 1.0;
        if g[1] < -super::PROBE_REACH || g[1] > hi(1) + super::PROBE_REACH {
            return Vec::new();
        }
        let g: [f32; 3] = std::array::from_fn(|i| g[i].clamp(0.0, hi(i)));
        let base: [u32; 3] = std::array::from_fn(|i| (g[i].floor() as u32).min(dims[i].max(2) - 2));
        let t: [f32; 3] = std::array::from_fn(|i| (g[i] - base[i] as f32).clamp(0.0, 1.0));
        let first = page + super::PROBE_PAGE_HEADER as usize;
        let mut out = Vec::with_capacity(8);
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let c: [u32; 3] = std::array::from_fn(|i| (base[i] + o[i]).min(dims[i] - 1));
            let entry = first + ((c[2] * dims[1] + c[1]) * dims[0] + c[0]) as usize * 9;
            if entry + 9 > probes.len() || probes[entry][3] < 0.5 {
                continue;
            }
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            if w > 0.0 {
                out.push((entry, w));
            }
        }
        out
    }

    /// The pages a point reads that begins with `own`, and their weights: that one, and with
    /// [`super::PROBE_PAGE_SEAMS`] the neighbours across the borders it is within half a
    /// spacing of, weighted by its distance from them.
    fn pages_around(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        q: Vec3,
        own: Option<usize>,
    ) -> Vec<(usize, f32)> {
        let Some(own) = own else {
            return Vec::new();
        };
        let dims = page_dims(probes, own);
        let seams = probes
            .get(own + 1)
            .is_some_and(|h| h[3].to_bits() & super::PROBE_PAGE_SEAMS != 0);
        let g = page_coord(probes, own, q);
        let band = |g: f32, hi: f32| -> (f32, f32) {
            if g < 0.0 {
                ((-g).min(0.5), -1.0)
            } else if g > hi {
                ((g - hi).min(0.5), 1.0)
            } else {
                (0.0, 0.0)
            }
        };
        let ((fx, dx), (fz, dz)) = if seams {
            (
                band(g[0], dims[0] as f32 - 1.0),
                band(g[2], dims[2] as f32 - 1.0),
            )
        } else {
            ((0.0, 0.0), (0.0, 0.0))
        };
        let mut out = Vec::with_capacity(4);
        for k in 0..4u32 {
            let (sx, sz) = (k & 1, k >> 1);
            let w = if sx == 1 { fx } else { 1.0 - fx } * if sz == 1 { fz } else { 1.0 - fz };
            if w <= 0.0 {
                continue;
            }
            let page = if k == 0 {
                Some(own)
            } else {
                let step = Vec3::new(
                    dx * sx as f32 * grid.spacing_m,
                    0.0,
                    dz * sz as f32 * grid.spacing_m,
                );
                page_at(grid, probes, q + step)
            };
            if let Some(page) = page {
                out.push((page, w));
            }
        }
        out
    }

    /// `fwd_probe_sh` over a paged buffer.
    fn paged_sh(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        p: Vec3,
        normal: Vec3,
    ) -> Option<[[f32; 3]; 9]> {
        let q = p - grid.origin;
        let own = own_page(grid, probes, q, normal);
        let near = pages_sh(grid, probes, q, own.page);
        if own.w <= 0.0 {
            return near;
        }
        match (near, pages_sh(grid, probes, q, own.other)) {
            (Some(near), Some(far)) => Some(std::array::from_fn(|k| mix(near[k], far[k], own.w))),
            (near, far) => near.or(far),
        }
    }

    /// `fwd_pages_sh`: the light read from the page `own` and those it blends with at a border.
    fn pages_sh(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        q: Vec3,
        own: Option<usize>,
    ) -> Option<[[f32; 3]; 9]> {
        let mut total = [[0.0f32; 3]; 9];
        let mut weight = 0.0;
        for (page, w) in pages_around(grid, probes, q, own) {
            let corners = page_corners(probes, page, page_coord(probes, page, q));
            let mut sh = [[0.0f32; 3]; 9];
            let mut sum = 0.0;
            for (entry, cw) in corners {
                for (k, coefficient) in sh.iter_mut().enumerate() {
                    let c = probes[entry + k];
                    *coefficient = add(*coefficient, [c[0] * cw, c[1] * cw, c[2] * cw]);
                }
                sum += cw;
            }
            if sum <= 1e-6 {
                continue;
            }
            for (t, c) in total.iter_mut().zip(sh) {
                *t = add(*t, scale(c, w / sum));
            }
            weight += w;
        }
        if weight <= 1e-6 {
            return None;
        }
        Some(total.map(|c| scale(c, 1.0 / weight)))
    }

    /// The probes' static visibility of the light whose shadow-channel code is `code` at `p`
    /// over a paged buffer (`fwd_probe_sun`'s paged branch, and lighting's `probe_shadow` per
    /// channel): each page read by its weight, 1 from a page without a channel for the light or
    /// without a valid probe near `p`; 1 where no page covers `p`.
    pub fn paged_visibility(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        p: Vec3,
        code: u32,
    ) -> f32 {
        paged_visibility_at(grid, probes, p, code, Vec3::ZERO)
    }

    /// [`paged_visibility`] on a surface with this normal, which says on which side of a room's
    /// wall it is (LGT-67); zero for none.
    pub fn paged_visibility_at(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        p: Vec3,
        code: u32,
        normal: Vec3,
    ) -> f32 {
        placed_visibility(grid, probes, p, (code, 0), normal)
    }

    /// [`paged_visibility_at`] of a light's code and place ([`super::place_number`]).
    fn placed_visibility(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        p: Vec3,
        light: (u32, u32),
        normal: Vec3,
    ) -> f32 {
        let q = p - grid.origin;
        let own = own_page(grid, probes, q, normal);
        if own.w <= 0.0 {
            return pages_visibility(grid, probes, q, own.page, light, false).unwrap_or(1.0);
        }
        let near = pages_visibility(grid, probes, q, own.page, light, true);
        match (
            near,
            pages_visibility(grid, probes, q, own.other, light, true),
        ) {
            (Some(near), Some(far)) => near * (1.0 - own.w) + far * own.w,
            (near, far) => near.or(far).unwrap_or(1.0),
        }
    }

    /// The place a page's probes belong to ([`super::place_number`]), from its header.
    fn page_place(probes: &[[f32; 4]], page: usize) -> u32 {
        probes
            .get(page + 1)
            .map_or(0, |h| h[3].to_bits() >> super::PROBE_PAGE_PLACE_SHIFT)
    }

    /// The share of a local light that a shadowed point of the opaque scene sees past the scene's
    /// static casters, as lighting's resolve has it (`static_visibility`, LGT-73). `code` is the
    /// light's slot plus one, `place` where it hangs ([`super::place_number`], 0 for not known),
    /// and `mapped` whether it has a shadow map in the view.
    pub fn local_visibility(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        p: Vec3,
        normal: Vec3,
        (code, place, mapped): (u32, u32, bool),
    ) -> f32 {
        let own = own_page(grid, probes, p - grid.origin, normal);
        let Some(page) = own.page else {
            return 1.0;
        };
        let lights = probes.get(page + 2).copied().unwrap_or([0.0; 4]);
        let holds = |code: u32| lights.iter().any(|c| c.to_bits() == code);
        if holds(code) {
            return placed_visibility(grid, probes, p, (code, 0), normal);
        }
        let unmapped = code | super::PROBE_CHANNEL_UNMAPPED;
        if mapped {
            return 1.0;
        }
        if holds(unmapped) {
            return placed_visibility(grid, probes, p, (unmapped, place), normal);
        }
        if place == 0 {
            return 1.0;
        }
        let of = |page: usize| f32::from(page_place(probes, page) == place);
        match own.other {
            Some(other) if own.w > 0.0 => of(page) * (1.0 - own.w) + of(other) * own.w,
            _ => of(page),
        }
    }

    /// `fwd_pages_visibility`: read from the page `own` and those it blends with at a border.
    /// `known` leaves out a page that has the light and no valid probe near `q`, in place of 1:
    /// beside a page that knows better it must not count.
    fn pages_visibility(
        grid: &ForwardProbeGrid,
        probes: &[[f32; 4]],
        q: Vec3,
        own: Option<usize>,
        (code, place): (u32, u32),
        known: bool,
    ) -> Option<f32> {
        let (mut total, mut weight) = (0.0f32, 0.0f32);
        let unmapped =
            code != super::PROBE_CHANNEL_SUN && code & super::PROBE_CHANNEL_UNMAPPED != 0;
        for (page, w) in pages_around(grid, probes, q, own) {
            let lights = probes
                .get(page + 2)
                .copied()
                .unwrap_or([0.0; 4])
                .map(f32::to_bits);
            // `channel_missing`: only the resolve asks for such a code.
            let elsewhere = unmapped && place != 0 && page_place(probes, page) != place;
            let mut v = if elsewhere { 0.0 } else { 1.0 };
            if let Some(channel) = lights.iter().position(|c| *c == code && code != 0) {
                let corners = page_corners(probes, page, page_coord(probes, page, q));
                let (mut sum, mut cw_sum) = (0.0, 0.0);
                for (entry, cw) in corners {
                    sum += probes[entry + 1 + channel][3] * cw;
                    cw_sum += cw;
                }
                if cw_sum > 1e-6 {
                    v = sum / cw_sum;
                } else if known {
                    continue;
                }
            }
            total += v * w;
            weight += w;
        }
        (weight > 1e-6).then(|| total / weight)
    }

    fn sh_basis(d: Vec3) -> [f32; 9] {
        [
            0.282095,
            0.488603 * d.y,
            0.488603 * d.z,
            0.488603 * d.x,
            1.092548 * d.x * d.y,
            1.092548 * d.y * d.z,
            0.315392 * (3.0 * d.z * d.z - 1.0),
            1.092548 * d.x * d.z,
            0.546274 * (d.x * d.x - d.y * d.y),
        ]
    }

    /// `fwd_sh_radiance`: clamped at 0, as the WGSL.
    pub fn sh_radiance(sh: &[[f32; 3]; 9], d: Vec3) -> [f32; 3] {
        let b = sh_basis(d);
        let out = (0..9).fold([0.0; 3], |acc, k| add(acc, scale(sh[k], b[k])));
        out.map(|c| c.max(0.0))
    }

    pub fn sh_irradiance(sh: &[[f32; 3]; 9], n: Vec3) -> [f32; 3] {
        let b = sh_basis(n);
        let out = (0..9).fold([0.0; 3], |acc, k| {
            let a = match k {
                0 => PI,
                1..=3 => 2.0 * PI / 3.0,
                _ => PI / 4.0,
            };
            add(acc, scale(sh[k], b[k] * a))
        });
        out.map(|c| c.max(0.0))
    }

    /// L0's and L1's basis constants, as `fwd_sh_basis`.
    const SH_Y0: f32 = 0.282095;
    const SH_Y1: f32 = 0.488603;

    /// `fwd_volume_coord`: the continuous cell coordinates of a point at render pixel `pixel`
    /// and view distance `view_depth`. Cell `(x, y, z)` spans `[x, x + 1)` and so on; its centre
    /// is at `x + 0.5`.
    pub fn volume_coord(
        volume: &ForwardVolume,
        pixel: [f32; 2],
        view_depth: f32,
        perspective: bool,
    ) -> [f32; 3] {
        let near = volume.near_m.max(1e-6);
        let k = if perspective {
            (view_depth.max(1e-6) / near).ln() * volume.slice_scale
        } else {
            (view_depth - near) * volume.slice_scale
        };
        let cell = volume.cell_px.max(1e-6);
        [pixel[0].max(0.0) / cell, pixel[1].max(0.0) / cell, k]
    }

    /// `fwd_volume_at` with exact weights: each block bilinear within the block (clamped half
    /// a texel inside it) and linear between the two nearest layers. `texels` is the texture
    /// as read back, layer by layer, row by row, `BLOCKS × dims[0]` texels a row.
    pub fn volume_sample(
        volume: &ForwardVolume,
        texels: &[[f32; 4]],
        coord: [f32; 3],
    ) -> [[f32; 4]; 4] {
        let (width, height, layers) = volume.texture_size();
        let [dx, dy, dz] = volume.dims.map(|d| d.max(1));
        let at = |x: u32, y: u32, layer: u32| {
            texels
                .get(((layer * height + y) * width + x) as usize)
                .copied()
                .unwrap_or([0.0; 4])
        };
        let axis = |c: f32, n: u32| {
            let f = c.clamp(0.5, n as f32 - 0.5) - 0.5;
            let i0 = f.floor() as u32;
            (i0.min(n - 1), (i0 + 1).min(n - 1), f - f.floor())
        };
        let (x0, x1, tx) = axis(coord[0], dx);
        let (y0, y1, ty) = axis(coord[1], dy);
        let z = (coord[2] - 0.5).clamp(0.0, (dz - 1) as f32);
        let (z0, tz) = (z.floor() as u32, z - z.floor());
        let z1 = (z0 + 1).min(dz - 1).min(layers - 1);
        let lerp = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
        };
        std::array::from_fn(|block| {
            let base = block as u32 * dx;
            let layer = |l: u32| {
                let top = lerp(at(base + x0, y0, l), at(base + x1, y0, l), tx);
                let bottom = lerp(at(base + x0, y1, l), at(base + x1, y1, l), tx);
                lerp(top, bottom, ty)
            };
            lerp(layer(z0), layer(z1), tz)
        })
    }

    /// The SH part of `fwd_volume_irradiance`: L0 and L1 of `cell` convolved with the cosine
    /// lobe for normal `n`, clamped at 0.
    pub fn volume_sh_irradiance(cell: &[[f32; 4]; 4], n: Vec3) -> [f32; 3] {
        let l1 = 2.0 * PI / 3.0 * SH_Y1;
        std::array::from_fn(|c| {
            (PI * SH_Y0 * cell[0][c]
                + l1 * (cell[1][c] * n.y + cell[2][c] * n.z + cell[3][c] * n.x))
                .max(0.0)
        })
    }

    /// `fwd_volume_irradiance` given the volume's coefficients at the point: each directional
    /// light by `max(n·l, 0)` (light 0 times the visibility in `cell[0][3]`), plus the SH's.
    pub fn volume_irradiance(light: &ForwardLight, cell: &[[f32; 4]; 4], n: Vec3) -> [f32; 3] {
        let mut out = volume_sh_irradiance(cell, n);
        for (i, d) in light.packed().iter().enumerate() {
            let visibility = if i == 0 { cell[0][3] } else { 1.0 };
            let nl = n.dot(d.direction * -1.0).max(0.0);
            out = add(out, scale(d.color, nl * visibility));
        }
        out
    }

    /// `fwd_volume_isotropic`: the mean radiance over the sphere at the point, for scatterers
    /// that send light every way alike (smoke, dust): L0 and each directional light over 4π.
    pub fn volume_isotropic(light: &ForwardLight, cell: &[[f32; 4]; 4]) -> [f32; 3] {
        let mut out: [f32; 3] = std::array::from_fn(|c| (SH_Y0 * cell[0][c]).max(0.0));
        for (i, d) in light.packed().iter().enumerate() {
            let visibility = if i == 0 { cell[0][3] } else { 1.0 };
            out = add(out, scale(d.color, visibility / (4.0 * PI)));
        }
        out
    }

    /// `fwd_volume_irradiance` where no volume is published: the directional lights unshadowed
    /// and the forward ambient (`probe` as `probe_sh` gives it).
    pub fn volume_irradiance_unpublished(
        light: &ForwardLight,
        probe: Option<&[[f32; 3]; 9]>,
        n: Vec3,
    ) -> [f32; 3] {
        let mut out = irradiance_from(light, probe, n);
        for d in light.packed() {
            out = add(out, scale(d.color, n.dot(d.direction * -1.0).max(0.0)));
        }
        out
    }

    /// `fwd_volume_isotropic` where no volume is published: the probes' or the sky's mean and
    /// the directional lights over 4π, unshadowed.
    pub fn volume_isotropic_unpublished(
        light: &ForwardLight,
        probe: Option<&[[f32; 3]; 9]>,
    ) -> [f32; 3] {
        let mut out = match probe {
            Some(sh) => sh[0].map(|c| (SH_Y0 * c).max(0.0)),
            None => scale(add(light.sky_up, light.sky_down), 0.5),
        };
        for d in light.packed() {
            out = add(out, scale(d.color, 1.0 / (4.0 * PI)));
        }
        out
    }

    const _: () = assert!(FORWARD_VOLUME_BLOCKS == 4);

    /// What one fragment's forward lighting sees beyond ForwardLight, already looked up.
    #[derive(Clone, Copy, Debug)]
    pub struct ForwardInputs<'a> {
        /// World position relative to the scene origin.
        pub position: Vec3,
        /// The local lights its froxel lists, in list order.
        pub locals: &'a [ForwardLocalLight],
        /// Directional light 0's visibility: the cascades' times [`sun_occlusion`] (1
        /// unshadowed).
        pub sun_visibility: f32,
        /// probe_sh at `position`, or None for the sky.
        pub probe: Option<[[f32; 3]; 9]>,
    }

    impl ForwardInputs<'static> {
        /// No local lights, unshadowed, the sky: what a fragment sees with nothing published.
        pub fn none() -> Self {
            Self {
                position: Vec3::new(0.0, 0.0, 0.0),
                locals: &[],
                sun_visibility: 1.0,
                probe: None,
            }
        }
    }

    /// `fwd_direct` given the inputs: directional lights in packed order, light 0 times
    /// `sun_visibility`, then each local in order.
    pub fn direct(
        light: &ForwardLight,
        inputs: &ForwardInputs<'_>,
        n: Vec3,
        v: Vec3,
        base: [f32; 3],
        roughness: f32,
        metallic: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let mut diffuse = [0.0; 3];
        let mut specular = [0.0; 3];
        for (i, d) in light.packed().iter().enumerate() {
            let l = d.direction * -1.0;
            let (bd, bs) = brdf(n, v, l, base, roughness, metallic);
            let shadow = if i == 0 { inputs.sun_visibility } else { 1.0 };
            diffuse = add(diffuse, scale(mul(bd, d.color), shadow));
            specular = add(specular, scale(mul(bs, d.color), shadow));
        }
        for local_light in inputs.locals {
            let (bd, bs) = local(
                local_light,
                inputs.position,
                n,
                v,
                base,
                roughness,
                metallic,
            );
            diffuse = add(diffuse, bd);
            specular = add(specular, bs);
        }
        (diffuse, specular)
    }

    /// `fwd_irradiance_from`: the probes where they cover the point, else the sky.
    pub fn irradiance_from(
        light: &ForwardLight,
        probe: Option<&[[f32; 3]; 9]>,
        n: Vec3,
    ) -> [f32; 3] {
        match probe {
            Some(sh) => sh_irradiance(sh, n),
            None => sky_irradiance(light, n),
        }
    }

    /// `fwd_radiance_from`.
    pub fn radiance_from(light: &ForwardLight, probe: Option<&[[f32; 3]; 9]>, d: Vec3) -> [f32; 3] {
        match probe {
            Some(sh) => sh_radiance(sh, d),
            None => sky_radiance(light, d),
        }
    }

    /// `fwd_reflection_from`: [`radiance_from`] for a surface of `roughness`, the sky as its
    /// lobe sees it ([`crate::captures::sky_share`]).
    pub fn reflection_from(
        light: &ForwardLight,
        probe: Option<&[[f32; 3]; 9]>,
        d: Vec3,
        roughness: f32,
    ) -> [f32; 3] {
        match probe {
            Some(sh) => sh_radiance(sh, d),
            None => mix(
                light.sky_down,
                light.sky_up,
                crate::captures::sky_share(d.y, roughness),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::twin::{self, ForwardInputs};
    use super::*;

    fn word(bytes: &[u8], i: usize) -> u32 {
        u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap())
    }

    fn float(bytes: &[u8], i: usize) -> f32 {
        f32::from_bits(word(bytes, i))
    }

    #[test]
    fn forward_fog_packs_its_grid_and_nothing_without_one() {
        let fog = ForwardFog {
            dims: [160, 90, 64],
            tile_px: 16,
            far_m: 2_000.0,
        };
        let bytes = fog.to_bytes();
        assert_eq!(bytes.len() as u64, ForwardFog::BYTES);
        assert_eq!(
            (0..4).map(|i| word(&bytes, i)).collect::<Vec<_>>(),
            [160, 90, 64, 16]
        );
        assert_eq!(float(&bytes, 4), 2_000.0);
        assert!(bytes[20..].iter().all(|&b| b == 0));
        for empty in [
            ForwardFog::default(),
            ForwardFog {
                dims: [160, 90, 0],
                ..fog
            },
            ForwardFog { tile_px: 0, ..fog },
            ForwardFog { far_m: 0.0, ..fog },
        ] {
            assert_eq!(empty.to_bytes(), [0; 32], "{empty:?}");
        }
    }

    #[test]
    fn fog_apply_puts_the_fog_in_front_of_any_blend() {
        let fog = [0.2, 0.4, 0.6, 0.25];
        // Alpha: T c + a S, the alpha kept.
        assert_eq!(
            twin::fog_apply([0.4, 0.8, 1.2, 0.5], fog),
            [0.4 * 0.25 + 0.1, 0.8 * 0.25 + 0.2, 1.2 * 0.25 + 0.3, 0.5]
        );
        // Additive (a = 0): only dimmed, the fog's light is not added twice.
        assert_eq!(
            twin::fog_apply([1.0, 2.0, 4.0, 0.0], fog),
            [0.25, 0.5, 1.0, 0.0]
        );
        // No fog: the identity.
        let c = [0.3, 0.6, 0.9, 0.7];
        assert_eq!(twin::fog_apply(c, [0.0, 0.0, 0.0, 1.0]), c);
        // An opaque surface (a = 1) is what the opaque composite gives: S + T c.
        let opaque = twin::fog_apply([1.0, 1.0, 1.0, 1.0], fog);
        assert_eq!(opaque, [0.45, 0.65, 0.85, 1.0]);
    }

    fn cascade(far_m: f32) -> ForwardCascade {
        ForwardCascade {
            view_proj: Mat4::from_cols_array(std::array::from_fn(|c| {
                std::array::from_fn(|r| (c * 4 + r) as f32 + far_m)
            })),
            texel_m: far_m * 0.01,
            depth_m: far_m * 2.0,
            far_m,
        }
    }

    fn froxels(dims: [u32; 3]) -> ForwardFroxels {
        ForwardFroxels {
            dims,
            max_per_froxel: 32,
            near_m: 0.1,
            far_m: 500.0,
            slice_scale: 2.5,
            tile_px: 64,
        }
    }

    #[test]
    fn forward_view_light_packs_like_the_wgsl() {
        assert_eq!(ForwardViewLight::default().to_bytes(), [0u8; 464]);
        assert_eq!(ForwardViewLight::default().flags(), 0);
        let view = ForwardViewLight {
            froxels: Some(froxels([16, 9, 24])),
            cascades: (1..=5).map(|i| cascade(i as f32 * 10.0)).collect(),
            shadow: ForwardShadowFilter {
                resolution: 0,
                normal_bias_texels: 1.5,
                constant_bias_texels: 0.5,
                radius_texels: 2.0,
                samples: 0,
            },
            probes: Some(ForwardProbeGrid {
                origin: Vec3::new(-1.0, 2.0, -3.0),
                spacing_m: 4.0,
                dims: [2, 3, 4],
                paged: false,
            }),
            sun_occlusion: Some(ForwardSunOcclusion {
                centre: Vec3::new(5.0, 1_500.0, -7.0),
                extent_m: 0.0,
                to_light: Vec3::new(0.6, 0.0, 0.8),
                fade_m: 300.0,
            }),
            probe_sun_shadow: true,
        };
        let b = view.to_bytes();
        assert_eq!(b.len() as u64, ForwardViewLight::BYTES);
        let all = FORWARD_FLAG_LOCAL_LIGHTS
            | FORWARD_FLAG_SUN_SHADOW
            | FORWARD_FLAG_PROBES
            | FORWARD_FLAG_SUN_OCCLUSION
            | FORWARD_FLAG_PROBE_SUN_SHADOW;
        // counts: four of five cascades, the flags, samples 0 packs as 1.
        assert_eq!(
            [word(&b, 0), word(&b, 1), word(&b, 2), word(&b, 3)],
            [4, all, 1, 0]
        );
        // grid at 16, cluster at 32.
        assert_eq!(
            [word(&b, 4), word(&b, 5), word(&b, 6), word(&b, 7)],
            [16, 9, 24, 32]
        );
        assert_eq!(
            [float(&b, 8), float(&b, 9), float(&b, 10), float(&b, 11)],
            [0.1, 500.0, 2.5, 64.0]
        );
        // shadow at 48: resolution 0 packs as 1.
        assert_eq!(
            [float(&b, 12), float(&b, 13), float(&b, 14), float(&b, 15)],
            [1.0, 1.5, 0.5, 2.0]
        );
        // splits at 64: each cascade's far split.
        assert_eq!(
            [float(&b, 16), float(&b, 17), float(&b, 18), float(&b, 19)],
            [10.0, 20.0, 30.0, 40.0]
        );
        // probes at 80 and 96.
        assert_eq!(
            [float(&b, 20), float(&b, 21), float(&b, 22), float(&b, 23)],
            [-1.0, 2.0, -3.0, 4.0]
        );
        assert_eq!(
            [word(&b, 24), word(&b, 25), word(&b, 26), word(&b, 27)],
            [2, 3, 4, 24]
        );
        // cascades[i] at 112 + 80 i: the matrix column-major, then the params.
        for i in 0..4 {
            let at = 28 + 20 * i;
            let c = cascade((i + 1) as f32 * 10.0);
            let cols: Vec<f32> = c.view_proj.to_cols_array().into_iter().flatten().collect();
            for (k, v) in cols.iter().enumerate() {
                assert_eq!(float(&b, at + k), *v);
            }
            assert_eq!(
                [
                    float(&b, at + 16),
                    float(&b, at + 17),
                    float(&b, at + 18),
                    float(&b, at + 19)
                ],
                [c.texel_m, c.depth_m, c.far_m, 0.0]
            );
        }
        // The sun occlusion frame at 432 and 448 (ENV-26): extent and light y held off zero.
        assert_eq!(
            (108..116).map(|i| float(&b, i)).collect::<Vec<_>>(),
            [5.0, 1_500.0, -7.0, 1e-3, 0.6, 1e-3, 0.8, 300.0]
        );
        // A zero dimension turns local lights off; spacing 0 turns probes off.
        let mut off = view.clone();
        off.froxels = Some(froxels([16, 0, 24]));
        off.probes.as_mut().unwrap().spacing_m = 0.0;
        off.cascades.clear();
        off.sun_occlusion = None;
        assert_eq!(off.flags(), 0);
        let b = off.to_bytes();
        assert_eq!(word(&b, 0), 0);
        assert!((4..12)
            .chain(16..28)
            .chain(108..116)
            .all(|i| word(&b, i) == 0));
    }

    #[test]
    fn forward_local_light_is_64_bytes_in_field_order() {
        let light = ForwardLocalLight {
            pos_range: [1.0, 2.0, 3.0, 4.0],
            color: [5.0, 6.0, 7.0, 8.0],
            dir_kind: [9.0, 10.0, 11.0, 2.0],
            cone: [13.0, 14.0, 15.0, 16.0],
        };
        let b = light.to_bytes();
        assert_eq!(b.len() as u64, ForwardLocalLight::BYTES);
        let expected = [
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 2.0, 13.0, 14.0, 15.0, 16.0,
        ];
        for (i, e) in expected.iter().enumerate() {
            assert_eq!(float(&b, i), *e);
        }
        assert_eq!(light.kind(), FORWARD_KIND_QUAD);
    }

    /// A buffer of 8 m cells and rooms whose pages are one probe each, of one value: a cell's is
    /// its number and a room's 10 and its number. `None` for a cell without a page. The lists hold
    /// the rooms in the order given.
    fn one_value_pages(
        cells: &[Option<f32>],
        rooms: &[([f32; 3], [f32; 3])],
    ) -> (ForwardViewLight, Vec<[f32; 4]>) {
        let n = cells.len();
        let lists: usize = n * 2 * rooms.len();
        let mut entries = vec![[0.0; 4]; n + lists];
        let mut page = |value: f32| {
            let at = entries.len() as u32;
            entries.push([0.0, 0.0, 0.0, 64.0]);
            entries.push([1, 1, 1, 0].map(f32::from_bits));
            entries.push([0.0; 4]);
            assert_eq!(entries.len() as u32 - at, PROBE_PAGE_HEADER);
            entries.push([value, 0.0, 0.0, 1.0]);
            entries.extend([[0.0; 4]; 8]);
            at
        };
        let own: Vec<u32> = cells
            .iter()
            .map(|c| c.map_or(PROBE_NO_PAGE, &mut page))
            .collect();
        let pages: Vec<u32> = (0..rooms.len()).map(|i| page(10.0 + i as f32)).collect();
        for (i, own) in own.iter().enumerate() {
            let list = n + i * 2 * rooms.len();
            entries[i] = [*own, list as u32, rooms.len() as u32, 0].map(f32::from_bits);
            for (k, ((lo, hi), page)) in rooms.iter().zip(&pages).enumerate() {
                entries[list + 2 * k] = [lo[0], lo[1], lo[2], f32::from_bits(*page)];
                entries[list + 2 * k + 1] = [hi[0], hi[1], hi[2], 0.0];
            }
        }
        let view = ForwardViewLight {
            probes: Some(ForwardProbeGrid {
                origin: Vec3::ZERO,
                spacing_m: 8.0,
                dims: [n as u32, 1, 1],
                paged: true,
            }),
            ..Default::default()
        };
        (view, entries)
    }

    fn read(lit: &(ForwardViewLight, Vec<[f32; 4]>), p: [f32; 3], n: [f32; 3]) -> Option<f32> {
        let [p, n] = [p, n].map(|v| Vec3::new(v[0], v[1], v[2]));
        twin::probe_sh_at(&lit.0, &lit.1, p, n).map(|sh| sh[0][0])
    }

    /// LGT-67: in a room its page is read and outside of rooms the cell's; the first of the list
    /// wins, and a cell may have rooms and no page.
    #[test]
    fn a_room_is_read_before_its_cell() {
        let none = [0.0; 3];
        // A small room in a large one that is over both cells, and one that touches the large one.
        let lit = one_value_pages(
            &[Some(1.0), Some(2.0), None],
            &[
                ([5.0, 0.0, 2.0], [7.0, 3.0, 4.0]),
                ([4.0, 0.0, 1.0], [12.0, 4.0, 6.0]),
                ([12.0, 0.0, 1.0], [20.0, 4.0, 6.0]),
            ],
        );
        for (p, want) in [
            ([1.0, 1.0, 3.0], Some(1.0)),
            ([6.0, 5.0, 3.0], Some(1.0)),
            ([6.0, 1.0, 3.0], Some(10.0)),
            ([7.5, 1.0, 3.0], Some(11.0)),
            ([9.0, 1.0, 3.0], Some(11.0)),
            ([9.0, 1.0, 7.0], Some(2.0)),
            ([11.9, 1.0, 3.0], Some(11.0)),
            ([12.1, 1.0, 3.0], Some(12.0)),
            ([18.0, 1.0, 3.0], Some(12.0)),
            ([22.0, 1.0, 3.0], None),
        ] {
            assert_eq!(read(&lit, p, none), want, "{p:?}");
        }
    }

    /// LGT-67: a point on a wall is in the room only if the wall faces into it, whether the box
    /// ends at the wall's outer face or at its inner one.
    #[test]
    fn a_wall_has_two_sides() {
        let (inwards, outwards) = ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        let lit = one_value_pages(&[Some(1.0)], &[([2.0, 0.0, 1.0], [7.0, 4.0, 7.0])]);
        for d in [-0.001, 0.0, 0.001] {
            let on_the_face = [2.0 + d, 2.0, 4.0];
            assert_eq!(read(&lit, on_the_face, inwards), Some(10.0), "{d}");
            assert_eq!(read(&lit, on_the_face, outwards), Some(1.0), "{d}");
            // Without a normal it is not in the room.
            assert_eq!(read(&lit, on_the_face, [0.0; 3]), Some(1.0), "{d}");
        }
        // The box ends at the inner face of a wall of 0.25 m: its outside is in no room.
        assert_eq!(read(&lit, [1.75, 2.0, 4.0], outwards), Some(1.0));
        // The box ends at the outer face: the inner one, 0.25 m in, is in the room.
        assert_eq!(read(&lit, [2.25, 2.0, 4.0], inwards), Some(10.0));
    }

    /// An opening's entries: its centre and the other room's page, the normal, the axis of the width
    /// and its share, with half its width and its height.
    fn opening(
        c: [f32; 3],
        page: u32,
        [n, u]: [[f32; 3]; 2],
        [width, height]: [f32; 2],
        [open, share]: [f32; 2],
    ) -> [[f32; 4]; 4] {
        [
            [c[0], c[1], c[2], f32::from_bits(page)],
            [n[0], n[1], n[2], width],
            [u[0], u[1], u[2], height],
            [open, share, 0.0, 0.0],
        ]
    }

    /// Gives room `room` of [`one_value_pages`]' first cell these openings.
    fn set_openings(
        lit: &mut (ForwardViewLight, Vec<[f32; 4]>),
        room: usize,
        openings: &[[[f32; 4]; 4]],
    ) {
        let entries = &mut lit.1;
        let at = entries.len() as u32;
        entries.push([openings.len() as u32, 0, 0, 0].map(f32::from_bits));
        entries.extend(openings.iter().flatten());
        let list = entries[0][1].to_bits() as usize;
        entries[list + 2 * room + 1][3] = f32::from_bits(at);
    }

    /// The share of the other side's light, from what is read: 1 of the cell's and 10 of the room's.
    fn share(lit: &(ForwardViewLight, Vec<[f32; 4]>), p: [f32; 3]) -> f32 {
        (10.0 - read(lit, p, [0.0; 3]).unwrap()) / 9.0
    }

    const IN_X: [[f32; 3]; 2] = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];

    /// LGT-69: behind a door 1 m wide and 2 m high the other side's light falls off over 1 m, in the
    /// doorway and half as far beside it as behind it; the wall beside the door has none.
    #[test]
    fn an_opening_blends_only_its_doorway() {
        let room = ([2.0, 0.0, 1.0], [7.0, 4.0, 7.0]);
        let door = |open: f32| {
            let mut lit = one_value_pages(&[Some(1.0)], &[room]);
            let c = [2.0, 1.0, 4.0];
            let to_leaf = opening(c, PROBE_NO_PAGE, IN_X, [0.5, 1.0], [open, 1.0]);
            set_openings(&mut lit, 0, &[to_leaf]);
            lit
        };
        let open = door(1.0);
        // On the box's side a surface that faces along it reads the room and all of the outside.
        let up = [0.0, 1.0, 0.0];
        assert_eq!(read(&open, [2.0, 1.0, 4.0], up), Some(1.0));
        for (p, want) in [
            ([2.06, 1.0, 4.0], 0.94),
            ([2.5, 1.0, 4.0], 0.5),
            ([2.5, 0.1, 4.5], 0.5),
            ([2.9, 1.0, 3.6], 0.1),
            ([3.0, 1.0, 4.0], 0.0),
            ([4.0, 1.0, 4.0], 0.0),
            // Beside the jamb the way in is as wide again as half its depth.
            ([2.5, 1.0, 4.625], 0.25),
            ([2.5, 1.0, 3.375], 0.25),
            ([2.5, 1.0, 4.75], 0.0),
            ([2.5, 2.125, 4.0], 0.25),
            ([2.8, 1.0, 4.7], 0.1),
            // The inner face of a wall of 25 cm, 13 cm and more beside the jamb.
            ([2.25, 1.0, 4.5625], 0.375),
            ([2.25, 1.0, 4.63], 0.0),
            ([2.25, 1.0, 5.5], 0.0),
            // In the wall itself.
            ([2.06, 1.0, 4.6], 0.0),
        ] {
            let got = share(&open, p);
            assert!((got - want).abs() < 1e-4, "{p:?}: {got}, not {want}");
        }
        // Outside of the room nothing changes, half open it is half, and shut it is the room's.
        assert_eq!(read(&open, [1.9, 1.0, 4.0], [0.0; 3]), Some(1.0));
        assert!((share(&door(0.5), [2.5, 1.0, 4.0]) - 0.25).abs() < 1e-4);
        assert_eq!(read(&door(0.0), [2.06, 1.0, 4.0], [0.0; 3]), Some(10.0));
        // Of two that a point is in, the one that gives the most.
        let mut two = one_value_pages(&[Some(1.0)], &[room]);
        let c = [2.0, 1.0, 4.0];
        let each = [[0.2, 1.0], [0.8, 1.0], [0.5, 1.0]]
            .map(|open| opening(c, PROBE_NO_PAGE, IN_X, [0.5, 1.0], open));
        set_openings(&mut two, 0, &each);
        assert!((share(&two, [2.5, 1.0, 4.0]) - 0.4).abs() < 1e-4);
        // Where the cell has no page the room's light is all there is.
        let mut bare = one_value_pages(&[None], &[room]);
        set_openings(&mut bare, 0, &each);
        assert_eq!(read(&bare, [2.06, 1.0, 4.0], [0.0; 3]), Some(10.0));

        // Two rooms that share a door read half of each on both sides of it.
        let rooms = [room, ([7.0, 0.0, 1.0], [8.0, 4.0, 7.0])];
        let mut lit = one_value_pages(&[Some(1.0)], &rooms);
        let list = lit.1[0][1].to_bits() as usize;
        let pages = [lit.1[list][3], lit.1[list + 2][3]].map(f32::to_bits);
        let out_x = [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let c = [7.0, 1.0, 4.0];
        let half = [1.0, 0.5];
        set_openings(
            &mut lit,
            0,
            &[opening(c, pages[1], out_x, [0.5, 1.0], half)],
        );
        set_openings(&mut lit, 1, &[opening(c, pages[0], IN_X, [0.5, 1.0], half)]);
        assert_eq!(read(&lit, c, up), Some(10.5));
        for (x, want) in [(6.5, 10.25), (6.9, 10.45), (7.1, 10.55), (7.5, 10.75)] {
            let got = read(&lit, [x, 1.0, 4.0], [0.0; 3]).unwrap();
            assert!((got - want).abs() < 1e-4, "{x}: {got}");
        }
    }

    /// LGT-69: an opening in a floor, and a door in a wall that is turned 30°.
    #[test]
    fn a_hatch_and_a_slanted_door() {
        let mut lit = one_value_pages(&[Some(1.0)], &[([1.0, 2.0, 1.0], [7.0, 6.0, 7.0])]);
        let up = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
        let hatch = opening([3.0, 2.0, 4.0], PROBE_NO_PAGE, up, [0.5, 0.5], [1.0, 1.0]);
        let (s, c) = (0.5f32, 0.75f32.sqrt());
        let turned = [[c, 0.0, s], [s, 0.0, -c]];
        let door = opening(
            [5.0, 4.0, 4.0],
            PROBE_NO_PAGE,
            turned,
            [0.5, 1.0],
            [1.0, 1.0],
        );
        set_openings(&mut lit, 0, &[hatch, door]);
        // `d` metres behind the door and `u` along its width.
        let behind = |d: f32, u: f32| [5.0 + d * c + u * s, 4.0, 4.0 + d * s - u * c];
        for (p, want) in [
            ([3.0, 2.25, 4.0], 0.75),
            ([3.45, 2.5, 3.55], 0.5),
            ([3.0, 2.5, 4.625], 0.25),
            ([3.8, 2.5, 4.0], 0.0),
            ([3.0, 3.1, 4.0], 0.0),
            (behind(0.25, 0.0), 0.75),
            (behind(0.5, 0.49), 0.5),
            (behind(0.5, -0.625), 0.25),
            (behind(0.5, 0.8), 0.0),
            // Before the door's plane and beside the door; in the doorway.
            (behind(-0.2, 0.6), 0.0),
            (behind(-0.2, 0.2), 1.0),
        ] {
            let got = share(&lit, p);
            assert!((got - want).abs() < 1e-4, "{p:?}: {got}, not {want}");
        }
    }

    #[test]
    fn forward_constants_match_the_wgsl() {
        let constant = |name: &str| -> u32 {
            let prefix = format!("const {name}: u32 = ");
            crate::shaders::FORWARD_LIGHT_WGSL
                .lines()
                .find_map(|l| l.trim().strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{name} is not in FORWARD_LIGHT_WGSL"))
                .trim_end_matches("u;")
                .parse()
                .unwrap()
        };
        assert_eq!(constant("FWD_LOCAL_LIGHTS"), FORWARD_FLAG_LOCAL_LIGHTS);
        assert_eq!(constant("FWD_SUN_SHADOW"), FORWARD_FLAG_SUN_SHADOW);
        assert_eq!(constant("FWD_PROBES"), FORWARD_FLAG_PROBES);
        assert_eq!(constant("FWD_SUN_OCCLUSION"), FORWARD_FLAG_SUN_OCCLUSION);
        assert_eq!(constant("FWD_PROBES_PAGED"), FORWARD_FLAG_PROBES_PAGED);
        assert_eq!(constant("FWD_PAGE_HEADER"), PROBE_PAGE_HEADER);
        assert_eq!(constant("FWD_PAGE_SEAMS"), PROBE_PAGE_SEAMS);
        assert_eq!(constant("FWD_ROOMS_PER_CELL"), PROBE_ROOMS_PER_CELL);
        assert_eq!(constant("FWD_OPENINGS_PER_ROOM"), PROBE_OPENINGS_PER_ROOM);
        assert_eq!(constant("FWD_OPENING_ENTRIES"), PROBE_OPENING_ENTRIES);
        for (name, value) in [
            ("FWD_ROOM_INSET_M", ROOM_INSET_M),
            ("FWD_PROBE_REACH", PROBE_REACH),
            ("FWD_ROOM_FRONT_M", ROOM_FRONT_M),
            ("FWD_ROOM_BLEND_M", ROOM_BLEND_M),
            ("FWD_OPENING_SPREAD", OPENING_SPREAD),
        ] {
            let line = format!("const {name}: f32 = {value:?};");
            assert!(crate::shaders::FORWARD_LIGHT_WGSL.contains(&line), "{line}");
        }
        assert_eq!(constant("FWD_KIND_SPOT"), FORWARD_KIND_SPOT);
        assert_eq!(constant("FWD_KIND_QUAD"), FORWARD_KIND_QUAD);
        assert_eq!(constant("FWD_KIND_DISC"), FORWARD_KIND_DISC);
        assert_eq!(constant("FWD_KIND_TRIANGLE"), FORWARD_KIND_TRIANGLE);
        assert_eq!(constant("FWD_AREA_TWO_SIDED"), FORWARD_AREA_TWO_SIDED);
    }

    #[test]
    fn forward_layout_is_bindings_2_to_9_and_16_to_19_and_the_fog_10_to_12() {
        let entries = forward_light_layout_entries(ShaderStages::FRAGMENT);
        let bindings: Vec<u32> = entries.iter().map(|e| e.binding).collect();
        assert_eq!(bindings, [2, 3, 4, 5, 6, 7, 8, 9, 16, 17, 18, 19]);
        let types: Vec<BindingType> = entries.iter().map(|e| e.ty).collect();
        assert_eq!(
            types,
            [
                BindingType::UniformBuffer,
                BindingType::UniformBuffer,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                DEPTH_2D_ARRAY,
                BindingType::Sampler(SamplerKind::Comparison),
                BindingType::TEXTURE_2D_UNFILTERED,
                BindingType::UniformBuffer,
                FLOAT_CUBE_ARRAY,
                BindingType::Sampler(SamplerKind::Filtering),
            ]
        );
        let desc = crate::translucent_layout_desc();
        let mut bindings: Vec<u32> = desc.entries.iter().map(|e| e.binding).collect();
        bindings.sort_unstable();
        // The fog part (ENV-19) follows at 10..=12; the sun occlusion map (ENV-26) is at 16,
        // the reflection captures (LGT-17) at 17..=19.
        assert_eq!(
            bindings,
            [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 16, 17, 18, 19]
        );
        let fog: Vec<(u32, BindingType)> = forward_fog_layout_entries(ShaderStages::FRAGMENT)
            .iter()
            .map(|e| (e.binding, e.ty))
            .collect();
        assert_eq!(
            fog,
            [
                (10, BindingType::UniformBuffer),
                (11, FLOAT_3D),
                (12, BindingType::Sampler(SamplerKind::Filtering)),
            ]
        );
        let fragment: Vec<BindingType> = desc
            .entries
            .iter()
            .filter(|e| e.visibility.contains(ShaderStages::FRAGMENT))
            .map(|e| e.ty)
            .collect();
        let count = |ty: BindingType| fragment.iter().filter(|t| **t == ty).count();
        assert_eq!(count(BindingType::STORAGE_READ), 4);
        // The captures (LGT-17) add a uniform, a cube array and a filtering sampler.
        assert_eq!(count(BindingType::UniformBuffer), 4);
        assert_eq!(count(DEPTH_2D_ARRAY), 1);
        assert_eq!(count(BindingType::Sampler(SamplerKind::Comparison)), 1);
        assert_eq!(count(FLOAT_3D), 1);
        assert_eq!(count(FLOAT_CUBE_ARRAY), 1);
        assert_eq!(count(BindingType::Sampler(SamplerKind::Filtering)), 2);
    }

    #[test]
    fn twin_sun_occlusion_reads_the_map_along_the_light() {
        // A 4 × 4 map over 40 m at y = 100, its texel (x, z) holding x + 4 z, the light
        // straight down then slanted.
        let texels: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let mut view = ForwardViewLight::default();
        assert_eq!(twin::sun_occlusion(&view, 4, &texels, Vec3::ZERO), 1.0);
        let frame = ForwardSunOcclusion {
            centre: Vec3::new(0.0, 100.0, 0.0),
            extent_m: 40.0,
            to_light: Vec3::new(0.0, 1.0, 0.0),
            fade_m: 50.0,
        };
        view.sun_occlusion = Some(frame);
        // Texel centres are at -15, -5, 5 and 15 m.
        let at = |view: &ForwardViewLight, x: f32, y: f32, z: f32| {
            twin::sun_occlusion(view, 4, &texels, Vec3::new(x, y, z))
        };
        assert_eq!(at(&view, -15.0, 0.0, -15.0), 0.0);
        assert_eq!(at(&view, 5.0, 0.0, -5.0), 6.0);
        // Bilinear between texels, held at the edge.
        assert_eq!(at(&view, 0.0, 0.0, -15.0), 1.5);
        assert_eq!(at(&view, 900.0, 0.0, 900.0), 15.0);
        // Faded above the plane: halfway through the fade, half of the way to 1.
        assert_eq!(at(&view, -15.0, 125.0, -15.0), 0.5);
        // A slanted light reads where its ray crosses the plane: 100 m below, 10 m along x.
        view.sun_occlusion = Some(ForwardSunOcclusion {
            to_light: Vec3::new(0.1, 1.0, 0.0),
            ..frame
        });
        assert!(at(&view, -25.0, 0.0, -15.0).abs() < 1e-5);
        assert!((at(&view, -5.0, 0.0, -15.0) - 2.0).abs() < 1e-5);
        // Too few texels: nothing occluded.
        assert_eq!(
            twin::sun_occlusion(&view, 4, &texels[..15], Vec3::ZERO),
            1.0
        );
    }

    #[test]
    fn twin_froxel_matches_the_resolve_rule() {
        let mut view = ForwardViewLight {
            froxels: Some(ForwardFroxels {
                dims: [4, 3, 8],
                max_per_froxel: 8,
                near_m: 0.5,
                far_m: 128.0,
                slice_scale: 8.0 / (128.0f32 / 0.5).ln(),
                tile_px: 16,
            }),
            ..ForwardViewLight::default()
        };
        // Perspective: slice from ln(d / near); tile from the pixel.
        let k = |d: f32| ((d / 0.5f32).ln() * 8.0 / 256.0f32.ln()).floor() as u32;
        assert_eq!(
            twin::froxel(&view, [20.0, 40.0], 3.0, true),
            Some((k(3.0) * 3 + 2) * 4 + 1)
        );
        // A tile past the grid clamps to the last column and row.
        assert_eq!(
            twin::froxel(&view, [500.0, 500.0], 3.0, true),
            Some((k(3.0) * 3 + 2) * 4 + 3)
        );
        // Before near: slice 0; past far: the last slice.
        assert_eq!(twin::froxel(&view, [0.0, 0.0], 0.1, true), Some(0));
        assert_eq!(twin::froxel(&view, [0.0, 0.0], 1e6, true), Some(7 * 12));
        // Orthographic: slice from metres past near.
        if let Some(f) = view.froxels.as_mut() {
            f.slice_scale = 0.5;
        }
        assert_eq!(twin::froxel(&view, [0.0, 0.0], 6.5, false), Some(3 * 12));
        view.froxels = None;
        assert_eq!(twin::froxel(&view, [0.0, 0.0], 3.0, true), None);
    }

    /// A 2×2×2 grid of probes; probe i's coefficient k is `(i, k, 1)`.
    fn probe_buffer(count: usize, invalid: &[usize]) -> Vec<[f32; 4]> {
        (0..count)
            .flat_map(|i| {
                (0..9).map(move |k| {
                    let w = if k == 0 && !invalid.contains(&i) {
                        1.0
                    } else {
                        0.0
                    };
                    [i as f32, k as f32, 1.0, w]
                })
            })
            .collect()
    }

    #[test]
    fn twin_cascade_index_and_probe_blend() {
        let mut view = ForwardViewLight {
            cascades: vec![cascade(10.0), cascade(30.0), cascade(80.0)],
            probes: Some(ForwardProbeGrid {
                origin: Vec3::new(0.0, 0.0, 0.0),
                spacing_m: 2.0,
                dims: [2, 2, 2],
                paged: false,
            }),
            ..ForwardViewLight::default()
        };
        assert_eq!(twin::cascade_index(&view, 5.0), 0);
        // Equal to a split goes to the next cascade; past the last returns the count.
        assert_eq!(twin::cascade_index(&view, 10.0), 1);
        assert_eq!(twin::cascade_index(&view, 79.9), 2);
        assert_eq!(twin::cascade_index(&view, 80.0), 3);
        // Trilinear inside the volume.
        let probes = probe_buffer(8, &[]);
        let p = Vec3::new(0.5, 1.0, 1.5);
        let t = [0.25f32, 0.5, 0.75];
        let sh = twin::probe_sh(&view, &probes, p).unwrap();
        let mut expected = 0.0;
        for corner in 0..8usize {
            let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let w: f32 = (0..3)
                .map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] })
                .product();
            expected += w * corner as f32;
        }
        assert!((sh[0][0] - expected).abs() < 1e-5, "{sh:?}");
        assert!((sh[4][1] - 4.0).abs() < 1e-5 && (sh[4][2] - 1.0).abs() < 1e-5);
        // An invalid corner is skipped and the weights renormalise: at a corner's own
        // position only that probe has weight, so skipping it leaves its neighbours.
        let without = probe_buffer(8, &[0]);
        let at_zero = twin::probe_sh(&view, &without, Vec3::new(0.0, 0.0, 0.0));
        assert!(at_zero.is_none(), "probe 0 alone has weight there");
        let near_zero = twin::probe_sh(&view, &without, Vec3::new(0.2, 0.0, 0.0)).unwrap();
        assert!(
            (near_zero[0][0] - 1.0).abs() < 1e-5,
            "only probe 1 is left: {near_zero:?}"
        );
        // Outside the volume: None.
        assert!(twin::probe_sh(&view, &probes, Vec3::new(-0.1, 0.0, 0.0)).is_none());
        assert!(twin::probe_sh(&view, &probes, Vec3::new(0.0, 2.1, 0.0)).is_none());
        // A buffer shorter than the volume skips the missing probes.
        let short = probe_buffer(4, &[]);
        let sh = twin::probe_sh(&view, &short, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        assert!((sh[0][0] - 0.0).abs() < 1e-5, "{sh:?}");
        view.probes = None;
        assert!(twin::probe_sh(&view, &probes, p).is_none());
    }

    fn point(at: [f32; 3], range: f32) -> ForwardLocalLight {
        ForwardLocalLight {
            pos_range: [at[0], at[1], at[2], range],
            color: [10.0, 10.0, 10.0, 0.0],
            dir_kind: [0.0, 0.0, 0.0, FORWARD_KIND_POINT as f32],
            cone: [-1.0, 0.0, 1.0, 0.0],
        }
    }

    fn sum((d, s): ([f32; 3], [f32; 3])) -> f32 {
        d.iter().chain(&s).sum()
    }

    #[test]
    fn twin_local_light_kinds() {
        let n = Vec3::new(0.0, 1.0, 0.0);
        let v = Vec3::new(0.0, 0.6, 0.8);
        let shade = |light: &ForwardLocalLight, p: Vec3| {
            sum(twin::local(light, p, n, v, [0.8, 0.5, 0.3], 0.5, 0.0))
        };
        let o = Vec3::new(0.0, 0.0, 0.0);
        // A point light within range lights; beyond it, nothing.
        assert!(shade(&point([0.0, 2.0, 0.0], 3.0), o) > 0.0);
        assert_eq!(shade(&point([0.0, 2.0, 0.0], 1.9), o), 0.0);
        // A spot pointing down lights below it; outside its outer cone, nothing.
        let outer = 30f32.to_radians().cos();
        let inner = 15f32.to_radians().cos();
        let scale = 1.0 / (inner - outer);
        let spot = ForwardLocalLight {
            pos_range: [0.0, 2.0, 0.0, 6.0],
            color: [10.0; 4],
            dir_kind: [0.0, -1.0, 0.0, FORWARD_KIND_SPOT as f32],
            cone: [outer, scale, -outer * scale, 0.0],
        };
        assert!(shade(&spot, o) > 0.0);
        assert_eq!(shade(&spot, Vec3::new(3.0, 0.0, 0.0)), 0.0);
        // A one-sided quad facing down lights below it; from behind (above), nothing.
        let mut quad = ForwardLocalLight {
            pos_range: [0.0, 1.0, 0.0, 6.0],
            color: [20.0, 20.0, 20.0, 0.0],
            dir_kind: [0.0, 0.0, 0.2, FORWARD_KIND_QUAD as f32],
            cone: [0.2, 0.0, 0.0, 0.0],
        };
        // half_u × half_v = x × z = −y: it faces down.
        assert!(shade(&quad, o) > 0.0);
        let above = Vec3::new(0.0, 2.0, 0.0);
        let n_down = Vec3::new(0.0, -1.0, 0.0);
        let from_above = |light: &ForwardLocalLight| {
            sum(twin::local(
                light,
                above,
                n_down,
                Vec3::new(0.0, -0.6, 0.8),
                [0.8; 3],
                0.5,
                0.0,
            ))
        };
        assert_eq!(from_above(&quad), 0.0);
        // Two-sided: mirrored points with mirrored normals see the same light.
        quad.color[3] = FORWARD_AREA_TWO_SIDED as f32;
        let below = sum(twin::local(&quad, o, n, v, [0.8; 3], 0.5, 0.0));
        let mirrored = sum(twin::local(
            &quad,
            above,
            n_down,
            Vec3::new(0.0, -0.6, 0.8),
            [0.8; 3],
            0.5,
            0.0,
        ));
        assert!(
            below > 0.0 && (below - mirrored).abs() <= 1e-5 * below,
            "{below} {mirrored}"
        );
        // A disc facing down lights a point in front of it.
        let disc = ForwardLocalLight {
            pos_range: [0.0, 1.5, 0.0, 5.0],
            color: [25.0, 25.0, 25.0, 0.0],
            dir_kind: [0.0, -1.0, 0.0, FORWARD_KIND_DISC as f32],
            cone: [0.15, 0.0, 0.0, 0.0],
        };
        assert!(shade(&disc, o) > 0.0);
        // The fallback record lights nothing.
        assert_eq!(shade(&ForwardLocalLight::default(), o), 0.0);
        let inputs = ForwardInputs {
            position: o,
            locals: &[ForwardLocalLight::default()],
            ..ForwardInputs::none()
        };
        let none = twin::direct(&ForwardLight::default(), &inputs, n, v, [0.5; 3], 0.5, 0.0);
        assert_eq!(sum(none), 0.0);
    }

    #[test]
    fn forward_volume_packs_and_nothing_without_one() {
        let volume = ForwardVolume {
            dims: [80, 46, 64],
            near_m: 0.1,
            slice_scale: 7.5,
            cell_px: 32.0,
        };
        let bytes = volume.to_bytes();
        assert_eq!(bytes.len() as u64, ForwardVolume::BYTES);
        assert_eq!(
            (0..4).map(|i| word(&bytes, i)).collect::<Vec<_>>(),
            [80, 46, 64, 0]
        );
        assert_eq!(
            [
                float(&bytes, 4),
                float(&bytes, 5),
                float(&bytes, 6),
                float(&bytes, 7)
            ],
            [0.1, 7.5, 32.0, 0.0]
        );
        assert_eq!(volume.texture_size(), (320, 46, 64));
        assert_eq!(
            ForwardVolume {
                dims: [3, 2, 1],
                ..volume
            }
            .texture_size(),
            (12, 2, 2),
            "at least two layers"
        );
        for empty in [
            ForwardVolume::default(),
            ForwardVolume {
                dims: [80, 0, 64],
                ..volume
            },
            ForwardVolume {
                cell_px: 0.0,
                ..volume
            },
            ForwardVolume {
                near_m: 0.0,
                ..volume
            },
            ForwardVolume {
                slice_scale: 0.0,
                ..volume
            },
        ] {
            assert!(!empty.is_live());
            assert_eq!(empty.to_bytes(), [0; 32], "{empty:?}");
        }
    }

    #[test]
    fn forward_volume_layout_is_bindings_13_to_15() {
        let entries: Vec<(u32, BindingType)> = forward_volume_layout_entries(ShaderStages::VERTEX)
            .iter()
            .map(|e| (e.binding, e.ty))
            .collect();
        assert_eq!(
            entries,
            [
                (13, BindingType::UniformBuffer),
                (14, FLOAT_2D_ARRAY),
                (15, BindingType::Sampler(SamplerKind::Filtering)),
            ]
        );
        // Beside the lighting part, never over it, and not in the translucent layout: no
        // existing pipeline changes.
        let light: Vec<u32> = forward_light_layout_entries(ShaderStages::VERTEX)
            .iter()
            .map(|e| e.binding)
            .collect();
        assert!(entries.iter().all(|(b, _)| !light.contains(b)));
        let desc = crate::translucent_layout_desc();
        assert!(desc.entries.iter().all(|e| !(13..=15).contains(&e.binding)));
        let wgsl = crate::shaders::FORWARD_VOLUME_WGSL;
        for (binding, decl) in [
            (13, "var<uniform> fwd_volume: ForwardVolume;"),
            (14, "var fwd_volume_tex: texture_2d_array<f32>;"),
            (15, "var fwd_volume_sampler: sampler;"),
        ] {
            assert!(
                wgsl.contains(&format!("@group(2) @binding({binding}) {decl}")),
                "{binding}"
            );
        }
    }

    #[test]
    fn volume_wgsl_declares_the_twin_functions() {
        let wgsl = crate::shaders::FORWARD_VOLUME_WGSL;
        for name in [
            "fwd_volume_coord",
            "fwd_volume_block",
            "fwd_volume_at",
            "fwd_volume_directional",
            "fwd_volume_irradiance",
            "fwd_volume_isotropic",
        ] {
            assert!(wgsl.contains(&format!("fn {name}(")), "{name}");
        }
        // It builds on the lighting part's functions and declares none of them again.
        for used in [
            "fwd_view_distance",
            "fwd_ambient_irradiance",
            "fwd_probe_sh",
        ] {
            assert!(wgsl.contains(used));
            assert!(!wgsl.contains(&format!("fn {used}(")));
            assert!(crate::shaders::FORWARD_LIGHT_WGSL.contains(&format!("fn {used}(")));
        }
    }

    fn sun_light(direction: Vec3, color: [f32; 3]) -> ForwardLight {
        ForwardLight {
            directional: vec![ForwardDirectional { direction, color }],
            sky_up: [0.0; 3],
            sky_down: [0.0; 3],
        }
    }

    #[test]
    fn volume_twin_is_exact_for_the_sun_and_l1() {
        // The sun alone, half shadowed: max(n.l, 0) times the visibility.
        let light = sun_light(Vec3::new(0.0, -1.0, 0.0), [10.0, 20.0, 30.0]);
        let mut cell = [[0.0f32; 4]; 4];
        cell[0][3] = 0.5;
        let up = twin::volume_irradiance(&light, &cell, Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(up, [5.0, 10.0, 15.0]);
        let side = Vec3::new(1.0, 1.0, 0.0).normalize_or_zero();
        let e = twin::volume_irradiance(&light, &cell, side);
        for (c, want) in e.iter().zip([5.0, 10.0, 15.0]) {
            assert!((c - want * side.y).abs() < 1e-5);
        }
        assert_eq!(
            twin::volume_irradiance(&light, &cell, Vec3::new(0.0, -1.0, 0.0)),
            [0.0; 3]
        );
        let iso = twin::volume_isotropic(&light, &cell);
        for (c, want) in iso.iter().zip([10.0f32, 20.0, 30.0]) {
            assert!((c - want * 0.5 / (4.0 * std::f32::consts::PI)).abs() < 1e-6);
        }

        // A uniform radiance L in L0 (c0 = L·√(4π)): irradiance πL on every normal, mean L.
        let l = 2.0f32;
        let c0 = l * (4.0 * std::f32::consts::PI).sqrt();
        let mut cell = [[0.0f32; 4]; 4];
        cell[0] = [c0, c0, c0, 1.0];
        let none = ForwardLight::default();
        for n in [Vec3::X, Vec3::Y, Vec3::Z * -1.0, side] {
            for c in twin::volume_irradiance(&none, &cell, n) {
                assert!((c - std::f32::consts::PI * l).abs() < 1e-3, "{c}");
            }
        }
        for c in twin::volume_isotropic(&none, &cell) {
            assert!((c - l).abs() < 1e-4);
        }

        // L1 along +x: the linear lobe, clamped at 0 on the far side.
        let mut cell = [[0.0f32; 4]; 4];
        cell[0] = [1.0, 1.0, 1.0, 1.0];
        cell[3] = [1.0, 1.0, 1.0, 0.0];
        let (y0, y1) = (0.282095f32, 0.488603f32);
        let pi = std::f32::consts::PI;
        let e_x = twin::volume_irradiance(&none, &cell, Vec3::X)[0];
        assert!((e_x - (pi * y0 + 2.0 * pi / 3.0 * y1)).abs() < 1e-5);
        let e_minus = twin::volume_irradiance(&none, &cell, Vec3::X * -1.0)[0];
        assert_eq!(e_minus, 0.0, "pi*y0 < 2pi/3*y1, so it clamps");
        let e_y = twin::volume_irradiance(&none, &cell, Vec3::Y)[0];
        assert!((e_y - pi * y0).abs() < 1e-5);

        // Nothing published: the directional lights unshadowed and the forward ambient.
        let mut light = sun_light(Vec3::new(0.0, -1.0, 0.0), [1.0; 3]);
        light.sky_up = [0.25; 3];
        light.sky_down = [0.05; 3];
        let e = twin::volume_irradiance_unpublished(&light, None, Vec3::Y);
        assert!((e[0] - (1.0 + pi * 0.25)).abs() < 1e-5);
        let iso = twin::volume_isotropic_unpublished(&light, None);
        assert!((iso[0] - (0.15 + 1.0 / (4.0 * pi))).abs() < 1e-6);
    }

    #[test]
    fn volume_sample_filters_within_blocks_and_between_layers() {
        let volume = ForwardVolume {
            dims: [2, 1, 2],
            near_m: 0.1,
            slice_scale: 1.0,
            cell_px: 8.0,
        };
        let (w, h, layers) = volume.texture_size();
        assert_eq!((w, h, layers), (8, 1, 2));
        // Texel value: block × 100 + x + layer × 10, in every channel.
        let texels: Vec<[f32; 4]> = (0..layers)
            .flat_map(|layer| {
                (0..w).map(move |x| {
                    let (block, cx) = (x / 2, x % 2);
                    [(block * 100 + cx + layer * 10) as f32; 4]
                })
            })
            .collect();
        // Centre of cell (0, 0, 0): exactly its texels.
        let at = twin::volume_sample(&volume, &texels, [0.5, 0.5, 0.5]);
        assert_eq!(at.map(|c| c[0]), [0.0, 100.0, 200.0, 300.0]);
        // Halfway between the two cells in x and the two layers in z.
        let at = twin::volume_sample(&volume, &texels, [1.0, 0.5, 1.0]);
        assert_eq!(at.map(|c| c[0]), [5.5, 105.5, 205.5, 305.5]);
        // Past the edge: held at the last cell of its own block, never the next block's.
        let at = twin::volume_sample(&volume, &texels, [9.0, -3.0, 9.0]);
        assert_eq!(at.map(|c| c[0]), [11.0, 111.0, 211.0, 311.0]);
        // The coordinate of a view distance is the slice mapping times the cells.
        let c = twin::volume_coord(&volume, [12.0, 4.0], 0.1 * std::f32::consts::E, true);
        assert!((c[0] - 1.5).abs() < 1e-6 && (c[1] - 0.5).abs() < 1e-6);
        assert!((c[2] - 1.0).abs() < 1e-5);
        let c = twin::volume_coord(&volume, [0.0, 0.0], 2.1, false);
        assert!((c[2] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn the_probe_sun_twin_blends_coefficient_one_over_valid_probes() {
        // Two probes along x, 2 m apart: the first sees the sun, the second does not.
        let mut probes = vec![[0.0f32; 4]; 18];
        probes[0][3] = 1.0;
        probes[1][3] = 1.0;
        probes[9][3] = 1.0;
        probes[10][3] = 0.0;
        let mut view = ForwardViewLight {
            probes: Some(ForwardProbeGrid {
                origin: Vec3::new(0.0, 0.0, 0.0),
                spacing_m: 2.0,
                dims: [2, 1, 1],
                paged: false,
            }),
            ..ForwardViewLight::default()
        };
        let p = Vec3::new(0.5, 0.0, 0.0);
        // Flag clear: unshadowed.
        assert_eq!(twin::probe_sun(&view, &probes, p), 1.0);
        view.probe_sun_shadow = true;
        assert_ne!(view.flags() & FORWARD_FLAG_PROBE_SUN_SHADOW, 0);
        assert!((twin::probe_sun(&view, &probes, p) - 0.75).abs() < 1e-6);
        // Half a spacing past the grid takes the nearest probe; farther out, or with only
        // invalid probes around, the sun is not held back.
        assert_eq!(
            twin::probe_sun(&view, &probes, Vec3::new(2.9, 0.0, 0.0)),
            0.0
        );
        // A little more than half is still in: ground half a spacing under the probes, rounded down.
        for (y, want) in [(-1.0, 0.0), (-1.04, 0.0), (-1.2, 1.0)] {
            assert_eq!(
                twin::probe_sun(&view, &probes, Vec3::new(2.0, y, 0.0)),
                want
            );
        }
        probes[0][3] = 0.0;
        assert_eq!(twin::probe_sun(&view, &probes, p), 0.0);
        probes[9][3] = 0.0;
        assert_eq!(twin::probe_sun(&view, &probes, p), 1.0);
        // Without live probes the flag is not packed.
        view.probes = None;
        assert_eq!(view.flags() & FORWARD_FLAG_PROBE_SUN_SHADOW, 0);
    }

    /// A room's number is never that of outside or of a place not known, and a packed light's `f32`
    /// holds it (LGT-73).
    #[test]
    fn a_places_number_fits_a_light() {
        assert_eq!(super::place_number(None), 1);
        let numbers: std::collections::BTreeSet<u32> = (0..10_000)
            .map(|key| super::place_number(Some(key)))
            .collect();
        assert!(numbers.len() > 9_980, "{} apart", numbers.len());
        for n in numbers {
            assert!((2..1 << 24).contains(&n) && n as f32 as u32 == n, "{n}");
        }
    }
}
