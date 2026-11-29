//! Distance LODs: a height field made coarser in square blocks of pixels, each block one column
//! at its dominant height with its pixels' average colour, and the renderer geometry that draws
//! the finest mesh near and the coarse ones far.
//!
//! A coarse field's pixel stands for `block` by `block` pixels of the fine one, so its mesh is
//! made with `block` times the voxel size and covers the same ground. Its texels are a new small
//! image ([`VoxelLod::image`]); pack it into the fine mesh's atlas ([`crate::Atlas`]) so every
//! LOD of a geometry draws with one material.

use euc_renderer::{GeometryId, MeshData, MeshHandle, Renderer, MAX_LODS};

use crate::mesh::heightfield_mesh;
use crate::{render_err, HeightField, PixelImage, UvMap, VoxelError, VoxelParams};

/// One coarse level of a height field.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelLod {
    /// Fine pixels a side per coarse pixel.
    pub block: u32,
    pub field: HeightField,
    /// The coarse field's texels, RGBA8, one per coarse pixel.
    pub rgba: Vec<u8>,
}

impl VoxelLod {
    /// `field` in `block` by `block` blocks: each block takes its most common height, holes
    /// counted, with ties going to the higher column so thin walls survive; its colour is the
    /// average of the pixels under its columns, read from `image` where `uv` places the field.
    /// The field's sides must be multiples of `block`.
    pub fn build(
        field: &HeightField,
        image: &PixelImage<'_>,
        uv: &UvMap,
        block: u32,
    ) -> Result<Self, VoxelError> {
        if block < 2 {
            return Err(VoxelError::Params(format!(
                "a LOD block is 2 or more pixels a side, not {block}"
            )));
        }
        let (w, h) = (field.width(), field.height());
        if w % block != 0 || h % block != 0 {
            return Err(VoxelError::Params(format!(
                "a {w}x{h} field does not divide into {block}x{block} blocks"
            )));
        }
        if [image.width, image.height] != uv.texture
            || !contains(image, [uv.origin[0], uv.origin[1], w, h])
        {
            return Err(VoxelError::Image(format!(
                "the {}x{} image does not hold the field at {:?}",
                image.width, image.height, uv.origin
            )));
        }
        let (cw, ch) = (w / block, h / block);
        let mut rgba = Vec::with_capacity(cw as usize * ch as usize * 4);
        let mut heights = Vec::with_capacity(cw as usize * ch as usize);
        let mut counts: Vec<(Option<u16>, u32)> = Vec::new();
        for by in 0..ch {
            for bx in 0..cw {
                counts.clear();
                let mut sum = [0u32; 4];
                let mut columns = 0;
                for y in by * block..(by + 1) * block {
                    for x in bx * block..(bx + 1) * block {
                        let height = field.get(i64::from(x), i64::from(y));
                        match counts.iter_mut().find(|(v, _)| *v == height) {
                            Some((_, n)) => *n += 1,
                            None => counts.push((height, 1)),
                        }
                        if height.is_some() {
                            let texel = image.pixel(uv.origin[0] + x, uv.origin[1] + y);
                            for (s, c) in sum.iter_mut().zip(texel) {
                                *s += u32::from(c);
                            }
                            columns += 1;
                        }
                    }
                }
                // `None` sorts below every height, so a tie goes to the higher column.
                let dominant = counts
                    .iter()
                    .max_by_key(|(height, n)| (*n, *height))
                    .and_then(|(height, _)| *height);
                heights.push(dominant);
                let texel = if columns == 0 {
                    [0; 4]
                } else {
                    sum.map(|s| ((s + columns / 2) / columns) as u8)
                };
                rgba.extend(texel);
            }
        }
        let mut coarse = HeightField::new(cw, ch);
        for (i, height) in heights.into_iter().enumerate() {
            coarse.set(i as u32 % cw, i as u32 / cw, height);
        }
        Ok(Self {
            block,
            field: coarse,
            rgba,
        })
    }

    /// The coarse texels as an image, to pack beside the fine one.
    pub fn image(&self) -> PixelImage<'_> {
        PixelImage {
            width: self.field.width(),
            height: self.field.height(),
            rgba: &self.rgba,
        }
    }

    /// The coarse mesh, `block` times `params.voxel_size` a pixel, sampling this LOD's image
    /// where `uv` places it.
    pub fn mesh(&self, uv: &UvMap, params: &VoxelParams) -> Result<MeshData, VoxelError> {
        heightfield_mesh(
            &self.field,
            uv,
            &VoxelParams {
                voxel_size: params.voxel_size * self.block as f32,
                ..*params
            },
        )
    }

    /// The geometric error the renderer picks this LOD by: half a coarse pixel, in metres.
    pub fn error(&self, voxel_size: f32) -> f32 {
        voxel_size * self.block as f32 * 0.5
    }
}

/// Meshes uploaded as one geometry with LODs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoxelLodGeometry {
    /// Finest first.
    pub meshes: Vec<MeshHandle>,
    pub geometry: GeometryId,
}

impl VoxelLodGeometry {
    /// Frees the meshes and the geometry. Despawn the instances that draw it first.
    pub fn remove(self, renderer: &mut Renderer) {
        let meshes = renderer.scene_mut().meshes_mut();
        meshes.remove_geometry(self.geometry);
        for mesh in self.meshes {
            meshes.remove(mesh);
        }
    }
}

/// Uploads `fine` and its `lods` (coarser in turn, each with its mesh) as one geometry: the
/// fine mesh at error 0 and each LOD at [`VoxelLod::error`].
pub fn upload_lods(
    renderer: &mut Renderer,
    fine: &MeshData,
    lods: &[(&VoxelLod, &MeshData)],
    voxel_size: f32,
) -> Result<VoxelLodGeometry, VoxelError> {
    if lods.len() + 1 > MAX_LODS {
        return Err(VoxelError::Params(format!(
            "a geometry holds {MAX_LODS} LODs; got {}",
            lods.len() + 1
        )));
    }
    if lods.windows(2).any(|w| w[0].0.block >= w[1].0.block) {
        return Err(VoxelError::Params("LODs go from fine to coarse".into()));
    }
    let levels: Vec<(&MeshData, f32)> = std::iter::once((fine, 0.0))
        .chain(
            lods.iter()
                .map(|(lod, mesh)| (*mesh, lod.error(voxel_size))),
        )
        .collect();
    upload_levels(renderer, &levels)
}

/// Uploads `levels` (each mesh with its geometric error, finest first) as one geometry. On an
/// error nothing stays in the pool.
pub(crate) fn upload_levels(
    renderer: &mut Renderer,
    levels: &[(&MeshData, f32)],
) -> Result<VoxelLodGeometry, VoxelError> {
    if levels.is_empty() || levels.len() > MAX_LODS {
        return Err(VoxelError::Params(format!(
            "a geometry holds 1 to {MAX_LODS} LODs; got {}",
            levels.len()
        )));
    }
    let device = renderer.device().clone();
    let meshes = renderer.scene_mut().meshes_mut();
    let mut uploaded: Vec<(MeshHandle, f32)> = Vec::with_capacity(levels.len());
    for &(mesh, error) in levels {
        match meshes.upload(&device, mesh) {
            Ok(handle) => uploaded.push((handle, error)),
            Err(err) => {
                for (handle, _) in uploaded {
                    meshes.remove(handle);
                }
                return Err(render_err(err));
            }
        }
    }
    match meshes.add_geometry(&uploaded) {
        Ok(geometry) => Ok(VoxelLodGeometry {
            meshes: uploaded.into_iter().map(|(h, _)| h).collect(),
            geometry,
        }),
        Err(err) => {
            for (handle, _) in uploaded {
                meshes.remove(handle);
            }
            Err(render_err(err))
        }
    }
}

/// Whether `region` (x, y, width, height) lies inside `image`.
fn contains(image: &PixelImage<'_>, region: [u32; 4]) -> bool {
    let [x, y, w, h] = region.map(u64::from);
    w > 0 && h > 0 && x + w <= u64::from(image.width) && y + h <= u64::from(image.height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::volume;

    /// Ground with a height per pixel from a hash, holes in a ditch, and colour by height.
    fn noisy(w: u32, h: u32) -> (HeightField, Vec<u8>) {
        let field = HeightField::from_fn(w, h, |x, y| {
            let n = x
                .wrapping_mul(374_761_393)
                .wrapping_add(y.wrapping_mul(668_265_263));
            let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
            (x % 16 != 5).then_some(((n ^ (n >> 16)) % 4) as u16)
        });
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let level = field.get(i64::from(x), i64::from(y)).unwrap_or(0) as u8;
                rgba.extend([level * 60, 100, x as u8, 255]);
            }
        }
        (field, rgba)
    }

    fn closed() -> VoxelParams {
        VoxelParams {
            bottom: true,
            ..VoxelParams::default()
        }
    }

    #[test]
    fn lod_mesh_is_watertight() {
        let (field, rgba) = noisy(32, 16);
        let image = PixelImage::new(32, 16, &rgba).unwrap();
        for block in [2, 4] {
            let lod = VoxelLod::build(&field, &image, &UvMap::whole(32, 16), block).unwrap();
            assert_eq!(
                [lod.field.width(), lod.field.height()],
                [32 / block, 16 / block]
            );
            let params = VoxelParams {
                voxel_size: 0.5,
                step: 0.25,
                ..closed()
            };
            let uv = UvMap::whole(32 / block, 16 / block);
            let mesh = lod.mesh(&uv, &params).unwrap();
            mesh.validate().unwrap();
            // Closed: the volume it encloses is its columns' volume.
            let cell = 0.5 * block as f32;
            let mut expected = 0.0;
            for y in 0..lod.field.height() {
                for x in 0..lod.field.width() {
                    if let Some(h) = lod.field.get(i64::from(x), i64::from(y)) {
                        expected += f32::from(h) * 0.25 * cell * cell;
                    }
                }
            }
            assert!((volume(&mesh) - expected).abs() < 1e-3, "block {block}");
            // It covers the fine field's ground: 16 m by 8 m.
            let max_x = mesh.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
            let max_z = mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
            assert_eq!((max_x, max_z), (16.0, 8.0), "block {block}");
        }
    }

    #[test]
    fn lod_vertex_ratio() {
        let (field, rgba) = noisy(64, 64);
        let image = PixelImage::new(64, 64, &rgba).unwrap();
        let uv = UvMap::whole(64, 64);
        let fine = heightfield_mesh(&field, &uv, &closed()).unwrap();
        // About a quarter of the vertices per level on per-pixel ground (29,744, 7,244, 1,936).
        let mut last = fine.positions.len();
        for block in [2, 4] {
            let lod = VoxelLod::build(&field, &image, &uv, block).unwrap();
            let mesh = lod
                .mesh(&UvMap::whole(64 / block, 64 / block), &closed())
                .unwrap();
            let verts = mesh.positions.len();
            assert!(
                verts * 2 <= last,
                "block {block}: {verts} vertices against {last}"
            );
            last = verts;
        }
    }

    #[test]
    fn blocks_take_the_dominant_height_and_the_average_colour() {
        // One 2x2 block: three columns at 1, one at 3, colours 0, 40, 80 and 200 in red.
        let field = HeightField::from_fn(2, 2, |x, y| Some(if (x, y) == (1, 1) { 3 } else { 1 }));
        let rgba: Vec<u8> = [0u8, 40, 80, 200]
            .iter()
            .flat_map(|&r| [r, 0, 0, 255])
            .collect();
        let image = PixelImage::new(2, 2, &rgba).unwrap();
        let lod = VoxelLod::build(&field, &image, &UvMap::whole(2, 2), 2).unwrap();
        assert_eq!(lod.field.get(0, 0), Some(1));
        assert_eq!(lod.rgba, vec![80, 0, 0, 255]);
        // Two holes and two columns: the tie goes to the column.
        let half = HeightField::from_fn(2, 2, |x, _| (x == 0).then_some(2));
        let lod = VoxelLod::build(&half, &image, &UvMap::whole(2, 2), 2).unwrap();
        assert_eq!(lod.field.get(0, 0), Some(2));
        assert_eq!(
            lod.rgba,
            vec![40, 0, 0, 255],
            "only pixels under columns count"
        );
        assert_eq!(lod.error(1.0), 1.0);
        assert!(VoxelLod::build(&HeightField::new(3, 2), &image, &UvMap::whole(2, 2), 2).is_err());
        assert!(VoxelLod::build(&field, &image, &UvMap::whole(2, 2), 1).is_err());
    }
}
