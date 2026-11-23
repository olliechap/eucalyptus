//! The wind volume on the GPU: a 3D texture of [`WindVolume`]'s texels for VFX and foliage.

use euc_rhi::{
    Device, Format, RhiError, Texture, TextureDesc, TextureDimension, TextureRegion, TextureUsage,
};

use crate::WindVolume;

/// A 3D `Rgba32Float` texture with one texel per [`WindVolume`] texel: `[x, y, z, gust]` in
/// m/s, x fastest. Shaders read it with `textureLoad`, since 32-bit float textures are not
/// filterable everywhere.
pub struct WindTexture {
    texture: Texture,
    size: [u32; 3],
    /// Made with [`Self::storage`]: a compute pass may write it.
    storage: bool,
}

impl WindTexture {
    pub const FORMAT: Format = Format::Rgba32Float;

    /// A texture sized for `volume`, holding its texels.
    pub fn new(device: &Device, volume: &WindVolume) -> Result<Self, RhiError> {
        let size = volume.size();
        let mut desc = TextureDesc::d2(
            "env.wind_volume",
            size[0],
            size[1],
            Self::FORMAT,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
        );
        desc.dimension = TextureDimension::D3;
        desc.extent[2] = size[2];
        let texture = device.create_texture(&desc)?;
        let wind = Self {
            texture,
            size,
            storage: false,
        };
        wind.upload(device, volume)?;
        Ok(wind)
    }

    /// An empty texture of `size` texels that a compute pass also writes (ENV-13).
    pub fn storage(device: &Device, size: [u32; 3]) -> Result<Self, RhiError> {
        let size = size.map(|s| s.max(1));
        let mut desc = TextureDesc::d2(
            "env.wind_volume",
            size[0],
            size[1],
            Self::FORMAT,
            TextureUsage::SAMPLED
                | TextureUsage::STORAGE
                | TextureUsage::COPY_DST
                | TextureUsage::COPY_SRC,
        );
        desc.dimension = TextureDimension::D3;
        desc.extent[2] = size[2];
        let texture = device.create_texture(&desc)?;
        Ok(Self {
            texture,
            size,
            storage: true,
        })
    }

    /// Writes `volume`'s texels. A volume of another size is refused; make a new texture.
    pub fn upload(&self, device: &Device, volume: &WindVolume) -> Result<(), RhiError> {
        if volume.size() != self.size {
            return Err(RhiError::Unsupported(
                "a wind volume of another size; make a new WindTexture",
            ));
        }
        let bytes: Vec<u8> = volume
            .texels()
            .iter()
            .flat_map(|texel| texel.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        let mut region = TextureRegion::full(self.size[0], self.size[1]);
        region.extent[2] = self.size[2];
        device.write_texture(self.texture, &region, &bytes, None)
    }

    pub fn texture(&self) -> Texture {
        self.texture
    }

    pub fn size(&self) -> [u32; 3] {
        self.size
    }

    /// Whether a compute pass may write it ([`Self::storage`]).
    pub fn is_storage(&self) -> bool {
        self.storage
    }

    /// Reads every texel back, x fastest, then y, then z. Blocks.
    pub fn read(&self, device: &Device) -> Result<Vec<[f32; 4]>, RhiError> {
        let mut out = Vec::with_capacity(self.size.iter().map(|&s| s as usize).product());
        for z in 0..self.size[2] {
            let slice = device.read_texture(self.texture, 0, z)?;
            out.extend(
                slice
                    .to_f32()
                    .ok_or(RhiError::Unsupported("float readback of this format"))?,
            );
        }
        Ok(out)
    }
}
