//! Extruded sprite figures: a sprite frame stood upright and pushed a few voxels deep.

use std::collections::HashMap;

use euc_reflect::settings::SettingValue;
use euc_renderer::{GeometryId, MeshData, Renderer};

use crate::mesh::heightfield_mesh;
use crate::{upload, HeightField, PixelImage, UvMap, VoxelError, VoxelGeometry, VoxelParams};

/// How a sprite frame becomes a figure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureParams {
    /// Metres across one pixel; voxels are cubes.
    pub voxel_size: f32,
    /// Voxels deep, front to back.
    pub depth: u16,
    /// Mirrors the figure left to right (a sprite drawn flipped).
    pub flip_x: bool,
}

/// `voxel.figure_depth`: see [`FigureParams::depth`].
pub const FIGURE_DEPTH: &str = "voxel.figure_depth";

impl Default for FigureParams {
    /// One-metre voxels, the `voxel.figure_depth` default of 3 deep.
    fn default() -> Self {
        Self {
            voxel_size: 1.0,
            depth: 3,
            flip_x: false,
        }
    }
}

impl FigureParams {
    /// Applies `voxel.figure_depth` (1 to 16). True when the key is it and the value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match (key, value) {
            (FIGURE_DEPTH, SettingValue::Int(depth)) if (1..=16).contains(depth) => {
                self.depth = *depth as u16;
                true
            }
            _ => false,
        }
    }
}

/// The figure of `region` (x, y, width, height) of `image`: its pixels at least half opaque,
/// `depth` voxels deep. The frame's bottom edge is on y = 0 and its centre on x = 0 and z = 0,
/// with the frame as drawn
/// on its front, facing +Z; the back shows it mirrored and the sides repeat its edge pixels.
/// UVs address `image`, so it draws with that image as its texture. A clear frame gives an
/// empty mesh.
pub fn sprite_mesh(
    image: &PixelImage<'_>,
    region: [u32; 4],
    params: &FigureParams,
) -> Result<MeshData, VoxelError> {
    let field = HeightField::from_alpha(image, region, params.depth.max(1))?;
    let s = params.voxel_size;
    let mut mesh = heightfield_mesh(
        &field,
        &UvMap {
            texture: [image.width, image.height],
            origin: [region[0], region[1]],
        },
        &VoxelParams {
            voxel_size: s,
            step: s,
            bottom: true,
            ..VoxelParams::default()
        },
    )?;
    // Stand it up: the field's +Y (towards the viewer) becomes +Z, and its rows run down -Y.
    // (x, y, z) -> (x, -z, y) is a rotation, so the winding stays outward.
    let (w, h) = (region[2] as f32 * s, region[3] as f32 * s);
    let d = f32::from(params.depth.max(1)) * s;
    for p in &mut mesh.positions {
        *p = [p[0] - w * 0.5, h - p[2], p[1] - d * 0.5];
    }
    for n in &mut mesh.normals {
        *n = [n[0], -n[2], n[1]];
    }
    if params.flip_x {
        for p in &mut mesh.positions {
            p[0] = -p[0];
        }
        for n in &mut mesh.normals {
            n[0] = -n[0];
        }
        // A mirror turns the winding inside out; swap each triangle's last two corners.
        for t in mesh.indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
    }
    Ok(mesh)
}

/// Every frame of a sprite sheet as uploaded figures, as drawn and mirrored. Frames are
/// `frame` (width, height) cells of the sheet, row by row. A game spawns one instance per
/// figure and swaps its geometry to animate it.
pub struct SpriteFrames {
    frames: HashMap<(u32, bool), VoxelGeometry>,
    count: u32,
    vertices: usize,
}

impl SpriteFrames {
    /// Extrudes and uploads every frame of `image`, both ways round. Clear frames are left out.
    pub fn build(
        renderer: &mut Renderer,
        image: &PixelImage<'_>,
        frame: [u32; 2],
        params: &FigureParams,
    ) -> Result<Self, VoxelError> {
        let [fw, fh] = frame;
        if fw == 0 || fh == 0 || fw > image.width || fh > image.height {
            return Err(VoxelError::Params(format!(
                "frames of {fw}x{fh} do not fit a {}x{} sheet",
                image.width, image.height
            )));
        }
        let columns = image.width / fw;
        let count = columns * (image.height / fh);
        let mut out = Self {
            frames: HashMap::new(),
            count,
            vertices: 0,
        };
        for index in 0..count {
            let region = [(index % columns) * fw, (index / columns) * fh, fw, fh];
            for flip_x in [false, true] {
                let mesh = sprite_mesh(image, region, &FigureParams { flip_x, ..*params })?;
                if mesh.indices.is_empty() {
                    continue;
                }
                out.vertices += mesh.positions.len();
                match upload(renderer, &mesh) {
                    Ok(geometry) => {
                        out.frames.insert((index, flip_x), geometry);
                    }
                    Err(e) => {
                        out.remove(renderer);
                        return Err(e);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Frame `index`, mirrored or not.
    pub fn get(&self, index: u32, flip_x: bool) -> Option<GeometryId> {
        self.frames.get(&(index, flip_x)).map(|g| g.geometry)
    }

    /// Frames in the sheet, clear ones included.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Vertices across every uploaded frame.
    pub fn vertices(&self) -> usize {
        self.vertices
    }

    /// Frees every frame. Despawn the instances that draw them first.
    pub fn remove(&mut self, renderer: &mut Renderer) {
        for (_, geometry) in self.frames.drain() {
            geometry.remove(renderer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4x4 sheet: an L of opaque pixels in a clear frame.
    fn sheet() -> Vec<u8> {
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for (x, y) in [(1, 0), (1, 1), (1, 2), (2, 2)] {
            let i = (y * 4 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[200, 100, 50, 255]);
        }
        rgba
    }

    #[test]
    fn figure_depth_setting_sets_the_depth() {
        let mut params = FigureParams::default();
        assert_eq!(params.depth, 3, "the voxel.figure_depth default");
        assert!(params.apply_setting(FIGURE_DEPTH, &SettingValue::Int(5)));
        assert_eq!(params.depth, 5);
        assert!(!params.apply_setting(FIGURE_DEPTH, &SettingValue::Int(17)));
        assert!(!params.apply_setting(FIGURE_DEPTH, &SettingValue::Bool(true)));
        assert_eq!(params.depth, 5);
        let rgba = sheet();
        let image = PixelImage::new(4, 4, &rgba).unwrap();
        let mesh = sprite_mesh(&image, [0, 0, 4, 4], &params).unwrap();
        let max_z = mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!((max_z - 2.5).abs() < 1e-6, "five voxels deep, centred");
    }

    #[test]
    fn a_figure_stands_on_the_ground_facing_south_and_mirrors() {
        let rgba = sheet();
        let image = PixelImage::new(4, 4, &rgba).unwrap();
        let params = FigureParams {
            voxel_size: 0.5,
            depth: 2,
            flip_x: false,
        };
        let mesh = sprite_mesh(&image, [0, 0, 4, 4], &params).unwrap();
        mesh.validate().unwrap();
        let min_y = mesh.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let max_y = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        // The L's lowest pixels are on row 2 of 4: half a voxel's row above the ground.
        assert!((min_y - 0.5).abs() < 1e-6);
        assert!((max_y - 2.0).abs() < 1e-6);
        let max_z = mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!((max_z - 0.5).abs() < 1e-6);
        // The front faces +Z: its quads (top faces of the field) number the merged pixels.
        let front = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| mesh.normals[t[0] as usize] == [0.0, 0.0, 1.0])
            .count()
            / 2;
        assert_eq!(front, 2);
        // Front UVs stay inside the frame's opaque pixels.
        for (n, uv) in mesh.normals.iter().zip(&mesh.uvs) {
            if *n == [0.0, 0.0, 1.0] {
                assert!((0.25..=0.75).contains(&uv[0]) && uv[1] <= 0.75, "{uv:?}");
            }
        }
        let mirrored = sprite_mesh(
            &image,
            [0, 0, 4, 4],
            &FigureParams {
                flip_x: true,
                ..params
            },
        )
        .unwrap();
        for (a, b) in mesh.positions.iter().zip(&mirrored.positions) {
            assert_eq!(a[0], -b[0]);
        }
        // Mirrored triangles still wind outward.
        for t in mirrored.indices.as_chunks::<3>().0 {
            let p = |i: u32| mirrored.positions[i as usize];
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let stored = mirrored.normals[t[0] as usize];
            assert!(n[0] * stored[0] + n[1] * stored[1] + n[2] * stored[2] > 0.0);
        }
    }

    #[test]
    fn regions_outside_the_image_are_errors() {
        let rgba = sheet();
        let image = PixelImage::new(4, 4, &rgba).unwrap();
        assert!(sprite_mesh(&image, [2, 2, 4, 4], &FigureParams::default()).is_err());
        assert!(PixelImage::new(4, 4, &rgba[..10]).is_err());
    }
}
