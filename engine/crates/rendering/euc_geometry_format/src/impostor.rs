//! The cooked impostor (`Impostor`, `MIMP`): an object drawn from a grid of directions into
//! three atlases, so that far away one quad stands in for it (GEOM-05). The impostor baker
//! (`euc_geometry_build`) writes it; the runtime reads it. This module has no cook code.
//!
//! # The grid of directions
//!
//! The atlas is `frames` x `frames` frames of `frame_px` texels each. Frame `(x, y)` is the
//! object seen from [`frame_direction`]: the grid point `(x, y) / (frames - 1)` mapped onto the
//! sphere ([`ImpostorLayout::Sphere`], an octahedron unfolded onto the square) or onto its
//! upper half ([`ImpostorLayout::Hemisphere`], half an octahedron, for things that stand on the
//! ground and are never seen from below). `+Y` is up. A direction points from the object's
//! centre towards the viewer.
//!
//! Each frame is an orthographic view of the bounding sphere [`Impostor::bounds`], which
//! fills the frame edge to edge, along the axes of [`frame_basis`]: `right`, `up` and the
//! direction itself.
//!
//! To draw the object from any direction, [`frames_around`] gives the three frames nearest to
//! it and their weights: the corners of the grid triangle the direction falls in.
//!
//! # The three planes
//!
//! - `albedo`: base colour in sRGB, and in alpha the share of the texel the object covers.
//! - `normal`: the surface normal in the frame's own basis. It always faces the viewer, so `x`
//!   and `y` are enough and `z` is `sqrt(1 - x² - y²)`. [`PlaneFormat::Rgba8`] stores
//!   `x, y, z` as `v * 0.5 + 0.5` in red, green and blue; [`PlaneFormat::Bc5`] stores `x` and
//!   `y`.
//! - `surface`: red is depth, `0.5 + z / (2 * radius)` with `z` the distance from the plane
//!   through the sphere's centre towards the viewer; green is roughness; blue is metallic.
//!
//! Texels the object does not cover have alpha 0 and carry the values of the covered texels
//! nearest to them, so filtering at a silhouette blends like with like.
//!
//! Every plane has the same levels. Level `l` has frames of `frame_px >> l` texels, each
//! filtered from its own frame alone, so no level mixes two directions.

use crate::Sphere;

pub const IMPOSTOR_MAGIC: &[u8; 4] = b"MIMP";
pub const IMPOSTOR_VERSION: u16 = 1;

/// Fewest and most frames a side.
pub const MIN_FRAMES: u16 = 2;
pub const MAX_FRAMES: u16 = 64;
/// The largest frame, in texels a side.
pub const MAX_FRAME_PX: u16 = 1024;
/// The largest atlas, in texels a side.
pub const MAX_ATLAS_PX: u32 = 16384;
/// The most levels a plane has.
pub const MAX_LEVELS: u8 = 6;

const HEADER_BYTES: usize = 32;

/// A malformed or oversized impostor.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImpostorFormatError {
    #[error("impostor: {0}")]
    Malformed(String),
}

fn bad<T>(what: impl Into<String>) -> Result<T, ImpostorFormatError> {
    Err(ImpostorFormatError::Malformed(what.into()))
}

/// Which directions the frames cover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImpostorLayout {
    /// Every direction.
    Sphere = 0,
    /// Directions from the horizon up; one from below is drawn as from the horizon.
    #[default]
    Hemisphere = 1,
}

/// How a plane's texels are stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaneFormat {
    /// Four bytes a texel.
    #[default]
    Rgba8 = 0,
    /// BC7 blocks of 4x4 texels, 16 bytes each.
    Bc7 = 1,
    /// BC5 blocks (two channels) of 4x4 texels, 16 bytes each.
    Bc5 = 2,
    /// ETC2 RGBA8 blocks (EAC alpha, then ETC2 colour) of 4x4 texels, 16 bytes each: the
    /// albedo and surface planes of a `web-client-etc2` cook (APIPE-50c). Values are append
    /// only; an older reader refuses this one as an unknown plane format.
    Etc2Rgba8 = 3,
    /// EAC RG11 blocks (two channels) of 4x4 texels, 16 bytes each: the normal plane of a
    /// `web-client-etc2` cook, as BC5 stores it elsewhere (APIPE-50c).
    EacRg11 = 4,
}

impl PlaneFormat {
    /// The bytes of a square level `px` texels a side; `px` is a multiple of 4.
    pub fn level_bytes(self, px: u32) -> u64 {
        let px = u64::from(px);
        match self {
            PlaneFormat::Rgba8 => px * px * 4,
            PlaneFormat::Bc7 | PlaneFormat::Bc5 | PlaneFormat::Etc2Rgba8 | PlaneFormat::EacRg11 => {
                (px / 4) * (px / 4) * 16
            }
        }
    }

    /// True for the 4x4 block formats.
    pub fn is_block(self) -> bool {
        self != PlaneFormat::Rgba8
    }
}

/// One atlas: its levels, largest first, row by row from the top-left texel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImpostorPlane {
    pub format: PlaneFormat,
    pub levels: Vec<Vec<u8>>,
}

/// A cooked impostor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Impostor {
    pub layout: ImpostorLayout,
    /// Frames a side of the atlas.
    pub frames: u16,
    /// Texels a side of one frame at level 0; a multiple of 16.
    pub frame_px: u16,
    /// The sphere every frame shows, in the object's own space.
    pub bounds: Sphere,
    pub albedo: ImpostorPlane,
    pub normal: ImpostorPlane,
    pub surface: ImpostorPlane,
}

/// One of the frames around a direction and its share of the blend.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameWeight {
    pub x: u16,
    pub y: u16,
    pub weight: f32,
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sign(v: f32) -> f32 {
    if v < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// The direction of the grid point `grid`, each coordinate from 0 to 1 across the atlas.
/// The inverse of [`direction_to_grid`].
pub fn grid_direction(layout: ImpostorLayout, grid: [f32; 2]) -> [f32; 3] {
    let s = [
        grid[0].clamp(0.0, 1.0) * 2.0 - 1.0,
        grid[1].clamp(0.0, 1.0) * 2.0 - 1.0,
    ];
    match layout {
        ImpostorLayout::Sphere => {
            let mut v = [s[0], 1.0 - s[0].abs() - s[1].abs(), s[1]];
            if v[1] < 0.0 {
                // The lower half is the square's four corners folded down.
                let t = -v[1];
                v[0] -= sign(v[0]) * t;
                v[2] -= sign(v[2]) * t;
            }
            normalize(v)
        }
        ImpostorLayout::Hemisphere => {
            let p = [(s[0] + s[1]) * 0.5, (s[0] - s[1]) * 0.5];
            normalize([p[0], 1.0 - p[0].abs() - p[1].abs(), p[1]])
        }
    }
}

/// Where `direction` falls on the grid, each coordinate from 0 to 1. A direction of no length
/// is up; in a hemisphere a direction from below is its projection onto the horizon.
pub fn direction_to_grid(layout: ImpostorLayout, direction: [f32; 3]) -> [f32; 2] {
    let mut d = direction;
    if !d.iter().all(|v| v.is_finite()) {
        d = [0.0, 1.0, 0.0];
    }
    if layout == ImpostorLayout::Hemisphere && d[1] < 0.0 {
        d[1] = 0.0;
    }
    let sum = d[0].abs() + d[1].abs() + d[2].abs();
    if sum <= 0.0 {
        d = [0.0, 1.0, 0.0];
    } else {
        d = [d[0] / sum, d[1] / sum, d[2] / sum];
    }
    let s = match layout {
        ImpostorLayout::Sphere => {
            if d[1] < 0.0 {
                [
                    (1.0 - d[2].abs()) * sign(d[0]),
                    (1.0 - d[0].abs()) * sign(d[2]),
                ]
            } else {
                [d[0], d[2]]
            }
        }
        ImpostorLayout::Hemisphere => [d[0] + d[2], d[0] - d[2]],
    };
    [
        (s[0] * 0.5 + 0.5).clamp(0.0, 1.0),
        (s[1] * 0.5 + 0.5).clamp(0.0, 1.0),
    ]
}

/// The direction frame `(x, y)` is seen from: a unit vector from the object towards the viewer.
pub fn frame_direction(layout: ImpostorLayout, frames: u16, x: u16, y: u16) -> [f32; 3] {
    let last = f32::from(frames.max(2) - 1);
    grid_direction(layout, [f32::from(x) / last, f32::from(y) / last])
}

/// The axes of the view along `direction`: `[right, up, direction]`, orthonormal. A frame's
/// texels run along `right` from left to right and against `up` from top to bottom.
pub fn frame_basis(direction: [f32; 3]) -> [[f32; 3]; 3] {
    let forward = normalize(direction);
    // Looking straight down or up, "up" on the picture is away from +Z.
    let reference = if forward[1].abs() > 0.999 {
        [0.0, 0.0, -1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let right = normalize(cross(reference, forward));
    let up = cross(forward, right);
    [right, up, forward]
}

/// The three frames nearest to `direction` and their weights, which sum to 1: the corners of
/// the grid triangle the direction falls in. The weighted mean of the corners' grid points is
/// the direction's own.
pub fn frames_around(layout: ImpostorLayout, frames: u16, direction: [f32; 3]) -> [FrameWeight; 3] {
    let frames = frames.max(2);
    let last = f32::from(frames - 1);
    let grid = direction_to_grid(layout, direction);
    let g = [grid[0] * last, grid[1] * last];
    let cell = |v: f32| (v.floor().max(0.0) as u16).min(frames - 2);
    let (cx, cy) = (cell(g[0]), cell(g[1]));
    let fx = (g[0] - f32::from(cx)).clamp(0.0, 1.0);
    let fy = (g[1] - f32::from(cy)).clamp(0.0, 1.0);
    let at = |dx: u16, dy: u16, weight: f32| FrameWeight {
        x: cx + dx,
        y: cy + dy,
        weight,
    };
    if fx > fy {
        [at(0, 0, 1.0 - fx), at(1, 0, fx - fy), at(1, 1, fy)]
    } else {
        [at(0, 0, 1.0 - fy), at(0, 1, fy - fx), at(1, 1, fx)]
    }
}

/// The frame size an atlas of at most `atlas_px` a side gives `frames` frames a side: the
/// largest multiple of 16 that fits, at most [`MAX_FRAME_PX`]; 0 when not even 16 fit.
pub fn frame_px_for(atlas_px: u32, frames: u16) -> u16 {
    if frames == 0 {
        return 0;
    }
    let px = (atlas_px / u32::from(frames)) / 16 * 16;
    px.min(u32::from(MAX_FRAME_PX)) as u16
}

/// How many levels a frame of `frame_px` has: each halves the one before for as long as a
/// frame stays whole blocks of 4 texels, up to [`MAX_LEVELS`].
pub fn level_count_for(frame_px: u16) -> u8 {
    if frame_px == 0 || !frame_px.is_multiple_of(4) {
        return 0;
    }
    let halvings = frame_px.trailing_zeros() as u8 - 2;
    (1 + halvings).min(MAX_LEVELS)
}

impl Impostor {
    /// Texels a side of the atlas at `level`.
    pub fn atlas_px(&self, level: usize) -> u32 {
        u32::from(self.frames) * (u32::from(self.frame_px) >> level.min(31))
    }

    /// Levels in each plane.
    pub fn level_count(&self) -> usize {
        self.albedo.levels.len()
    }

    /// The top-left texel of frame `(x, y)` at `level`, and the frame's size there.
    pub fn frame_rect(&self, x: u16, y: u16, level: usize) -> ([u32; 2], u32) {
        let px = u32::from(self.frame_px) >> level.min(31);
        ([u32::from(x) * px, u32::from(y) * px], px)
    }

    fn planes(&self) -> [(&'static str, &ImpostorPlane, [PlaneFormat; 3]); 3] {
        [
            (
                "albedo",
                &self.albedo,
                [PlaneFormat::Rgba8, PlaneFormat::Bc7, PlaneFormat::Etc2Rgba8],
            ),
            (
                "normal",
                &self.normal,
                [PlaneFormat::Rgba8, PlaneFormat::Bc5, PlaneFormat::EacRg11],
            ),
            (
                "surface",
                &self.surface,
                [PlaneFormat::Rgba8, PlaneFormat::Bc7, PlaneFormat::Etc2Rgba8],
            ),
        ]
    }

    /// Checks the grid, the bounds, and that every plane has the levels its header promises.
    pub fn validate(&self) -> Result<(), ImpostorFormatError> {
        check_grid(self.frames, self.frame_px)?;
        let b = &self.bounds;
        if !b.center.iter().all(|v| v.is_finite()) || !b.radius.is_finite() || b.radius <= 0.0 {
            return bad("the bounds are not a finite sphere");
        }
        let levels = self.albedo.levels.len();
        if levels == 0 || levels > usize::from(level_count_for(self.frame_px)) {
            return bad(format!(
                "{levels} levels, and frames of {} texels have 1 to {}",
                self.frame_px,
                level_count_for(self.frame_px)
            ));
        }
        for (name, plane, allowed) in self.planes() {
            if !allowed.contains(&plane.format) {
                return bad(format!("the {name} plane cannot be {:?}", plane.format));
            }
            if plane.levels.len() != levels {
                return bad(format!(
                    "the {name} plane has {} levels and the albedo plane {levels}",
                    plane.levels.len()
                ));
            }
            for (level, bytes) in plane.levels.iter().enumerate() {
                let expected = plane.format.level_bytes(self.atlas_px(level));
                if bytes.len() as u64 != expected {
                    return bad(format!(
                        "level {level} of the {name} plane is {} bytes, not {expected}",
                        bytes.len()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Writes the impostor as `MIMP`. The same impostor always gives the same bytes.
    ///
    /// Header, 32 bytes, little-endian: magic `MIMP`, version `u16`, layout `u8`, level count
    /// `u8`, frames `u16`, frame size `u16`, the bounds' centre and radius (`f32` x 4), the
    /// formats of the albedo, normal and surface planes (`u8` x 3) and a reserved byte. Then
    /// each plane's levels, largest first, in that order; their lengths follow from the header.
    pub fn encode(&self) -> Vec<u8> {
        let body: usize = self
            .planes()
            .iter()
            .flat_map(|(_, plane, _)| plane.levels.iter().map(Vec::len))
            .sum();
        let mut out = Vec::with_capacity(HEADER_BYTES + body);
        out.extend(IMPOSTOR_MAGIC);
        out.extend(IMPOSTOR_VERSION.to_le_bytes());
        out.push(self.layout as u8);
        out.push(self.albedo.levels.len() as u8);
        out.extend(self.frames.to_le_bytes());
        out.extend(self.frame_px.to_le_bytes());
        for v in self.bounds.center {
            out.extend(v.to_le_bytes());
        }
        out.extend(self.bounds.radius.to_le_bytes());
        out.extend([
            self.albedo.format as u8,
            self.normal.format as u8,
            self.surface.format as u8,
            0,
        ]);
        for (_, plane, _) in self.planes() {
            for level in &plane.levels {
                out.extend(level);
            }
        }
        out
    }

    /// Reads a `MIMP` file. Every length is worked out from the header and checked against the
    /// file before anything is allocated, and the result is [`validate`](Self::validate)d, so
    /// hostile bytes give an error and never a panic or a huge allocation.
    pub fn decode(bytes: &[u8]) -> Result<Impostor, ImpostorFormatError> {
        let Some(header) = bytes.get(..HEADER_BYTES) else {
            return bad("the file ends early");
        };
        if &header[..4] != IMPOSTOR_MAGIC {
            return bad("not a MIMP file");
        }
        let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let f32_at = |at: usize| {
            f32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        let version = u16_at(4);
        if version != IMPOSTOR_VERSION {
            return bad(format!(
                "version {version}, and this reader knows {IMPOSTOR_VERSION}"
            ));
        }
        let layout = match header[6] {
            0 => ImpostorLayout::Sphere,
            1 => ImpostorLayout::Hemisphere,
            other => return bad(format!("unknown layout {other}")),
        };
        let levels = usize::from(header[7]);
        let frames = u16_at(8);
        let frame_px = u16_at(10);
        check_grid(frames, frame_px)?;
        if levels == 0 || levels > usize::from(level_count_for(frame_px)) {
            return bad("a level count the frame size does not allow");
        }
        let bounds = Sphere {
            center: [f32_at(12), f32_at(16), f32_at(20)],
            radius: f32_at(24),
        };
        let format = |byte: u8| match byte {
            0 => Ok(PlaneFormat::Rgba8),
            1 => Ok(PlaneFormat::Bc7),
            2 => Ok(PlaneFormat::Bc5),
            3 => Ok(PlaneFormat::Etc2Rgba8),
            4 => Ok(PlaneFormat::EacRg11),
            other => bad(format!("unknown plane format {other}")),
        };
        let formats = [
            format(header[28])?,
            format(header[29])?,
            format(header[30])?,
        ];
        if header[31] != 0 {
            return bad("a reserved byte is set");
        }
        let level_px = |level: usize| u32::from(frames) * (u32::from(frame_px) >> level);
        let expected: u64 = HEADER_BYTES as u64
            + formats
                .iter()
                .map(|f| (0..levels).map(|l| f.level_bytes(level_px(l))).sum::<u64>())
                .sum::<u64>();
        if expected != bytes.len() as u64 {
            return bad("the header's sizes do not match the file's length");
        }
        let mut at = HEADER_BYTES;
        let mut plane = |format: PlaneFormat| {
            let levels = (0..levels)
                .map(|l| {
                    let len = format.level_bytes(level_px(l)) as usize;
                    let level = bytes[at..at + len].to_vec();
                    at += len;
                    level
                })
                .collect();
            ImpostorPlane { format, levels }
        };
        let impostor = Impostor {
            layout,
            frames,
            frame_px,
            bounds,
            albedo: plane(formats[0]),
            normal: plane(formats[1]),
            surface: plane(formats[2]),
        };
        impostor.validate()?;
        Ok(impostor)
    }
}

fn check_grid(frames: u16, frame_px: u16) -> Result<(), ImpostorFormatError> {
    if !(MIN_FRAMES..=MAX_FRAMES).contains(&frames) {
        return bad(format!(
            "{frames} frames a side, outside {MIN_FRAMES} to {MAX_FRAMES}"
        ));
    }
    if frame_px == 0 || !frame_px.is_multiple_of(16) || frame_px > MAX_FRAME_PX {
        return bad(format!(
            "frames of {frame_px} texels, not a multiple of 16 up to {MAX_FRAME_PX}"
        ));
    }
    if u32::from(frames) * u32::from(frame_px) > MAX_ATLAS_PX {
        return bad(format!("an atlas larger than {MAX_ATLAS_PX} texels a side"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUTS: [ImpostorLayout; 2] = [ImpostorLayout::Sphere, ImpostorLayout::Hemisphere];

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// A small impostor whose bytes count up, so a misplaced level shows.
    fn sample(blocks: bool) -> Impostor {
        let (frames, frame_px) = (3u16, 32u16);
        let levels = usize::from(level_count_for(frame_px));
        let mut next = 0u8;
        let mut plane = |format: PlaneFormat| ImpostorPlane {
            format,
            levels: (0..levels)
                .map(|l| {
                    let px = u32::from(frames) * (u32::from(frame_px) >> l);
                    (0..format.level_bytes(px))
                        .map(|_| {
                            next = next.wrapping_mul(31).wrapping_add(7);
                            next
                        })
                        .collect()
                })
                .collect(),
        };
        let pick = |block: PlaneFormat| if blocks { block } else { PlaneFormat::Rgba8 };
        Impostor {
            layout: ImpostorLayout::Hemisphere,
            frames,
            frame_px,
            bounds: Sphere {
                center: [1.0, 2.0, -3.0],
                radius: 4.5,
            },
            albedo: plane(pick(PlaneFormat::Bc7)),
            normal: plane(pick(PlaneFormat::Bc5)),
            surface: plane(pick(PlaneFormat::Bc7)),
        }
    }

    #[test]
    fn a_frame_direction_maps_back_to_its_frame() {
        for layout in LAYOUTS {
            for frames in [2u16, 5, 12, 33] {
                for y in 0..frames {
                    for x in 0..frames {
                        let d = frame_direction(layout, frames, x, y);
                        assert!((dot(d, d) - 1.0).abs() < 1e-5, "{d:?} is not a unit vector");
                        let grid = direction_to_grid(layout, d);
                        let back = grid_direction(layout, grid);
                        // The sphere's border folds onto itself, so compare directions, not
                        // grid points.
                        assert!(
                            dot(d, back) > 1.0 - 1e-5,
                            "{layout:?} {frames} ({x}, {y}): {d:?} came back as {back:?}"
                        );
                        let around = frames_around(layout, frames, d);
                        let heavy = around
                            .iter()
                            .max_by(|a, b| a.weight.total_cmp(&b.weight))
                            .unwrap();
                        let seen = frame_direction(layout, frames, heavy.x, heavy.y);
                        assert!(heavy.weight > 0.99, "{around:?}");
                        assert!(dot(d, seen) > 1.0 - 1e-4, "{d:?} picked {seen:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_three_weights_sum_to_one_and_rebuild_the_direction() {
        // A fixed scatter of directions: a lattice over the cube, pushed onto the sphere.
        for layout in LAYOUTS {
            for frames in [2u16, 7, 12] {
                let mut tried = 0;
                for i in 0..9 {
                    for j in 0..9 {
                        for k in 0..9 {
                            let raw = [
                                i as f32 * 0.25 - 1.0 + 0.013,
                                j as f32 * 0.25 - 1.0 + 0.007,
                                k as f32 * 0.25 - 1.0 - 0.011,
                            ];
                            if layout == ImpostorLayout::Hemisphere && raw[1] < 0.0 {
                                continue;
                            }
                            let d = normalize(raw);
                            let around = frames_around(layout, frames, d);
                            let sum: f32 = around.iter().map(|f| f.weight).sum();
                            assert!((sum - 1.0).abs() < 1e-5, "{around:?}");
                            let last = f32::from(frames - 1);
                            let mut grid = [0.0f32; 2];
                            for f in around {
                                assert!(f.weight >= 0.0 && f.x < frames && f.y < frames);
                                grid[0] += f.weight * f32::from(f.x) / last;
                                grid[1] += f.weight * f32::from(f.y) / last;
                            }
                            let back = grid_direction(layout, grid);
                            assert!(
                                dot(d, back) > 1.0 - 1e-4,
                                "{layout:?} {frames}: {d:?} rebuilt as {back:?}"
                            );
                            tried += 1;
                        }
                    }
                }
                assert!(tried > 300);
            }
        }
    }

    #[test]
    fn a_hemisphere_never_looks_from_below() {
        let layout = ImpostorLayout::Hemisphere;
        for y in 0..12 {
            for x in 0..12 {
                let d = frame_direction(layout, 12, x, y);
                assert!(d[1] >= -1e-6, "frame ({x}, {y}) looks from {d:?}");
            }
        }
        // The middle of the grid is straight up, and the corners are on the horizon.
        assert!(grid_direction(layout, [0.5, 0.5])[1] > 0.999);
        assert!(grid_direction(layout, [0.0, 0.0])[1].abs() < 1e-6);
        // From below, the frames are those of the same heading on the horizon.
        let below = frames_around(layout, 12, [0.6, -0.8, 0.0]);
        let level = frames_around(layout, 12, [1.0, 0.0, 0.0]);
        assert_eq!(below, level);
        // A sphere does look from below.
        assert!(grid_direction(ImpostorLayout::Sphere, [0.0, 0.0])[1] < -0.999);
        // Nonsense in is up out, not a NaN.
        for d in [[0.0; 3], [f32::NAN, 0.0, 1.0], [f32::INFINITY, 1.0, 0.0]] {
            for layout in LAYOUTS {
                let grid = direction_to_grid(layout, d);
                assert!(grid.iter().all(|v| v.is_finite()));
                let sum: f32 = frames_around(layout, 8, d).iter().map(|f| f.weight).sum();
                assert!((sum - 1.0).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn the_frame_basis_is_orthonormal_everywhere() {
        for layout in LAYOUTS {
            for y in 0..9 {
                for x in 0..9 {
                    let d = frame_direction(layout, 9, x, y);
                    let [right, up, forward] = frame_basis(d);
                    for axis in [right, up, forward] {
                        assert!((dot(axis, axis) - 1.0).abs() < 1e-4, "{axis:?}");
                    }
                    assert!(dot(right, up).abs() < 1e-4);
                    assert!(dot(right, forward).abs() < 1e-4);
                    assert!(dot(up, forward).abs() < 1e-4);
                    assert!(dot(forward, d) > 1.0 - 1e-5);
                    // Right-handed: right x up is the direction.
                    assert!(dot(cross(right, up), forward) > 1.0 - 1e-4);
                    // Away from the poles the picture's up is the world's.
                    if d[1].abs() < 0.99 {
                        assert!(up[1] > 0.0);
                    }
                }
            }
        }
        assert_eq!(
            frame_basis([0.0, 0.0, 1.0]),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        );
    }

    #[test]
    fn frame_sizes_are_whole_blocks_at_every_level() {
        assert_eq!(frame_px_for(2048, 12), 160);
        assert_eq!(frame_px_for(1024, 8), 128);
        assert_eq!(frame_px_for(256, 32), 0);
        assert_eq!(frame_px_for(100_000, 2), MAX_FRAME_PX);
        assert_eq!(frame_px_for(2048, 0), 0);
        assert_eq!(level_count_for(160), 4);
        assert_eq!(level_count_for(16), 3);
        assert_eq!(level_count_for(1024), MAX_LEVELS);
        assert_eq!(level_count_for(0), 0);
        assert_eq!(level_count_for(18), 0);
        for px in (16..=1024u16).step_by(16) {
            for level in 0..level_count_for(px) {
                assert_eq!((px >> level) % 4, 0, "{px} at level {level}");
                assert_eq!((px >> level) << level, px);
            }
        }
    }

    #[test]
    fn an_impostor_round_trips_and_the_bytes_are_stable() {
        for blocks in [false, true] {
            let impostor = sample(blocks);
            impostor.validate().unwrap();
            let bytes = impostor.encode();
            assert_eq!(bytes, impostor.encode());
            assert_eq!(Impostor::decode(&bytes).unwrap(), impostor);
            assert_eq!(&bytes[..4], b"MIMP");
            assert_eq!(impostor.atlas_px(0), 96);
            assert_eq!(impostor.atlas_px(2), 24);
            assert_eq!(impostor.level_count(), 4);
            assert_eq!(impostor.frame_rect(2, 1, 1), ([32, 16], 16));
        }
        // The header is pinned: a change to it is a new version.
        let bytes = sample(true).encode();
        assert_eq!(
            &bytes[..12],
            &[b'M', b'I', b'M', b'P', 1, 0, 1, 4, 3, 0, 32, 0]
        );
        assert_eq!(&bytes[28..32], &[1, 2, 1, 0]);
        let levels: u64 = (0..4).map(|l| u64::from(96u32 >> l).pow(2)).sum();
        assert_eq!(bytes.len() as u64, 32 + 3 * levels);
        assert_eq!(sample(false).encode().len() as u64, 32 + 3 * 4 * levels);
    }

    #[test]
    fn hostile_bytes_are_errors_never_panics() {
        let bytes = sample(true).encode();
        for end in 0..bytes.len().min(200) {
            assert!(Impostor::decode(&bytes[..end]).is_err(), "cut at {end}");
        }
        assert!(Impostor::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(Impostor::decode(&longer).is_err());
        // Every single-bit change to the header either still decodes to something valid or is
        // an error; none panics, and none allocates past the file's own length.
        for byte in 0..HEADER_BYTES {
            for bit in 0..8 {
                let mut changed = bytes.clone();
                changed[byte] ^= 1 << bit;
                if let Ok(impostor) = Impostor::decode(&changed) {
                    impostor.validate().unwrap();
                    assert_eq!(impostor.encode(), changed);
                }
            }
        }
        // A future version, and a header that promises the largest atlas with nothing after it.
        let mut future = bytes.clone();
        future[4] = 2;
        assert!(Impostor::decode(&future)
            .unwrap_err()
            .to_string()
            .contains("version 2"));
        let mut huge = bytes[..HEADER_BYTES].to_vec();
        huge[8..10].copy_from_slice(&64u16.to_le_bytes());
        huge[10..12].copy_from_slice(&256u16.to_le_bytes());
        assert!(Impostor::decode(&huge).is_err());
        assert!(Impostor::decode(b"MCLM").is_err());
    }

    #[test]
    fn validate_names_what_is_wrong() {
        let reason = |change: &dyn Fn(&mut Impostor)| {
            let mut impostor = sample(true);
            change(&mut impostor);
            impostor.validate().unwrap_err().to_string()
        };
        assert!(reason(&|i| i.frames = 1).contains("frames a side"));
        assert!(reason(&|i| i.frames = 65).contains("frames a side"));
        assert!(reason(&|i| i.frame_px = 24).contains("multiple of 16"));
        assert!(reason(&|i| i.bounds.radius = 0.0).contains("bounds"));
        assert!(reason(&|i| i.bounds.center[1] = f32::NAN).contains("bounds"));
        assert!(reason(&|i| i.normal.format = PlaneFormat::Bc7).contains("normal plane"));
        assert!(reason(&|i| i.albedo.format = PlaneFormat::Bc5).contains("albedo plane"));
        assert!(reason(&|i| i.albedo.format = PlaneFormat::EacRg11).contains("albedo plane"));
        assert!(reason(&|i| i.normal.format = PlaneFormat::Etc2Rgba8).contains("normal plane"));
        assert!(reason(&|i| {
            i.surface.levels.pop();
        })
        .contains("surface plane has 3 levels"));
        assert!(reason(&|i| {
            i.normal.levels[1].pop();
        })
        .contains("level 1 of the normal plane"));
        assert!(reason(&|i| {
            for plane in [&mut i.albedo, &mut i.normal, &mut i.surface] {
                plane.levels.clear();
            }
        })
        .contains("0 levels"));
        let mut large = sample(true);
        large.frames = 64;
        large.frame_px = 512;
        assert!(large
            .validate()
            .unwrap_err()
            .to_string()
            .contains("atlas larger"));
    }

    /// APIPE-50c: an ETC2 impostor (ETC2 RGBA8 albedo and surface, EAC RG11 normals; the same
    /// sizes as BC7 and BC5) round-trips, and its plane format bytes are 3 and 4.
    #[test]
    fn etc2_planes_round_trip() {
        let mut impostor = sample(true);
        impostor.albedo.format = PlaneFormat::Etc2Rgba8;
        impostor.normal.format = PlaneFormat::EacRg11;
        impostor.surface.format = PlaneFormat::Etc2Rgba8;
        impostor.validate().unwrap();
        let bytes = impostor.encode();
        assert_eq!(Impostor::decode(&bytes).unwrap(), impostor);
        assert_eq!(PlaneFormat::Etc2Rgba8 as u8, 3);
        assert_eq!(PlaneFormat::EacRg11 as u8, 4);
        assert!(PlaneFormat::EacRg11.is_block() && !PlaneFormat::Rgba8.is_block());
    }
}
