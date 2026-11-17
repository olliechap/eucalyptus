//! A layer's maps on their way to the GPU (MAT-10): the three maps a terrain material reads
//! for each world layer, checked, cut to the pool's size and given their smaller levels.

use std::fmt;

/// The three maps of a layer, in the order of the terrain domain's `TERRAIN_MAP_*`.
pub const LAYER_MAPS: usize = 3;

/// A layer's maps as RGBA8 texels, row by row from the north-west corner: `u` runs east and
/// `v` south. Each map given has `size × size` texels. A map left out reads as its neutral
/// value: white, a flat normal, and full occlusion and roughness with no metal at the middle
/// height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainLayerMaps<'a> {
    /// Texels per side: a power of two, at least the feature's `layer_map_size`. A larger
    /// map is stored at the level of that size.
    pub size: u32,
    /// Colour, sRGB.
    pub base_color: Option<&'a [u8]>,
    /// A tangent-space normal: x in red, y in green, z in blue, each from -1 to 1 over 0 to
    /// 255. +y points north (to world -Z).
    pub normal: Option<&'a [u8]>,
    /// Occlusion in red, roughness in green, metallic in blue, blend height in alpha.
    pub surface: Option<&'a [u8]>,
}

/// Why a layer's maps were refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainMapError {
    /// The size is not a power of two, or is under the pool's.
    BadSize { size: u32, pool: u32 },
    /// A map does not have `size × size × 4` bytes.
    BadLength { map: &'static str, bytes: usize },
    /// Every array layer of the pool holds another layer's maps.
    PoolFull,
}

impl fmt::Display for TerrainMapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TerrainMapError::BadSize { size, pool } => write!(
                f,
                "a layer map of {size} texels a side is not a power of two of at least {pool}"
            ),
            TerrainMapError::BadLength { map, bytes } => {
                write!(
                    f,
                    "the {map} map has {bytes} bytes, not its size squared times four"
                )
            }
            TerrainMapError::PoolFull => write!(f, "every layer of the map pool is in use"),
        }
    }
}

impl std::error::Error for TerrainMapError {}

impl TerrainLayerMaps<'_> {
    /// The maps in pool order with their names.
    pub(crate) fn each(&self) -> [(&'static str, Option<&[u8]>); LAYER_MAPS] {
        [
            ("base colour", self.base_color),
            ("normal", self.normal),
            ("surface", self.surface),
        ]
    }

    /// Checks the size against the pool's and each map's length.
    pub(crate) fn check(&self, pool: u32) -> Result<(), TerrainMapError> {
        if !self.size.is_power_of_two() || self.size < pool {
            return Err(TerrainMapError::BadSize {
                size: self.size,
                pool,
            });
        }
        let want = self.size as usize * self.size as usize * 4;
        for (map, texels) in self.each() {
            if let Some(texels) = texels
                && texels.len() != want
            {
                return Err(TerrainMapError::BadLength {
                    map,
                    bytes: texels.len(),
                });
            }
        }
        Ok(())
    }
}

fn srgb_to_linear(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// The next level down: each texel the mean of the four above it. Colour of an sRGB map is
/// averaged as light (its alpha as it is), so a checker of black and white does not darken.
fn halve(texels: &[u8], side: usize, srgb: bool) -> Vec<u8> {
    let half = side / 2;
    let mut out = Vec::with_capacity(half * half * 4);
    for y in 0..half {
        for x in 0..half {
            for channel in 0..4 {
                let four = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(dx, dy)| texels[((2 * y + dy) * side + 2 * x + dx) * 4 + channel]);
                out.push(if srgb && channel < 3 {
                    linear_to_srgb(four.iter().map(|v| srgb_to_linear(*v)).sum::<f32>() / 4.0)
                } else {
                    ((four.iter().map(|v| u32::from(*v)).sum::<u32>() + 2) / 4) as u8
                });
            }
        }
    }
    out
}

/// Every level of a map for a pool of `pool` texels a side, largest first, down to one
/// texel. `texels` is `size × size` RGBA8 with `size` a power of two of at least `pool`.
pub(crate) fn mip_chain(texels: &[u8], size: u32, pool: u32, srgb: bool) -> Vec<Vec<u8>> {
    let mut side = size as usize;
    let mut level = texels.to_vec();
    while side > pool as usize {
        level = halve(&level, side, srgb);
        side /= 2;
    }
    let mut levels = Vec::with_capacity(side.trailing_zeros() as usize + 1);
    while side > 1 {
        let next = halve(&level, side, srgb);
        levels.push(level);
        level = next;
        side /= 2;
    }
    levels.push(level);
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_are_checked_for_size_and_length() {
        let texels = vec![0u8; 8 * 8 * 4];
        let maps = TerrainLayerMaps {
            size: 8,
            base_color: Some(&texels),
            ..TerrainLayerMaps::default()
        };
        assert_eq!(maps.check(8), Ok(()));
        assert_eq!(maps.check(4), Ok(()));
        assert_eq!(
            maps.check(16),
            Err(TerrainMapError::BadSize { size: 8, pool: 16 })
        );
        let odd = TerrainLayerMaps { size: 6, ..maps };
        assert!(matches!(odd.check(4), Err(TerrainMapError::BadSize { .. })));
        let short = TerrainLayerMaps {
            size: 8,
            surface: Some(&texels[..100]),
            ..TerrainLayerMaps::default()
        };
        assert_eq!(
            short.check(8),
            Err(TerrainMapError::BadLength {
                map: "surface",
                bytes: 100
            })
        );
        // No map at all is a layer with none: fine at any allowed size.
        assert_eq!(
            TerrainLayerMaps {
                size: 8,
                ..TerrainLayerMaps::default()
            }
            .check(8),
            Ok(())
        );
        assert!(TerrainMapError::PoolFull.to_string().contains("in use"));
    }

    #[test]
    fn the_levels_go_down_to_one_texel_and_average_what_is_above() {
        // 4 × 4 of plain data: columns 0, 40, 80, 120 in red; alpha 255.
        let mut texels = Vec::new();
        for _y in 0..4 {
            for x in 0..4u8 {
                texels.extend_from_slice(&[x * 40, 10, 200, 255]);
            }
        }
        let levels = mip_chain(&texels, 4, 4, false);
        assert_eq!(levels.len(), 3);
        assert_eq!(levels.iter().map(Vec::len).collect::<Vec<_>>(), [64, 16, 4]);
        assert_eq!(levels[0], texels);
        assert_eq!(&levels[1][..8], &[20, 10, 200, 255, 100, 10, 200, 255]);
        assert_eq!(levels[2], [60, 10, 200, 255]);
        // A map larger than the pool is stored from the pool's level down.
        let cut = mip_chain(&texels, 4, 2, false);
        assert_eq!(cut.len(), 2);
        assert_eq!(cut[0], levels[1]);
        assert_eq!(cut[1], levels[2]);
        // One texel is its own chain.
        assert_eq!(mip_chain(&[1, 2, 3, 4], 1, 1, true), [vec![1, 2, 3, 4]]);
    }

    #[test]
    fn colour_is_averaged_as_light() {
        // A black and white checker: half the light is sRGB 188, not 128. Alpha is plain.
        let texels = [
            [0u8, 0, 0, 0],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 0],
        ]
        .concat();
        assert_eq!(mip_chain(&texels, 2, 2, true)[1], [188, 188, 188, 128]);
        assert_eq!(mip_chain(&texels, 2, 2, false)[1], [128, 128, 128, 128]);
        // One colour stays itself at every level.
        let plain = [90u8, 140, 30, 255].repeat(16);
        for level in mip_chain(&plain, 4, 4, true) {
            assert!(level
                .as_chunks::<4>()
                .0
                .iter()
                .all(|t| *t == [90, 140, 30, 255]));
        }
        for v in [0u8, 1, 12, 128, 200, 255] {
            assert_eq!(linear_to_srgb(srgb_to_linear(v)), v);
        }
    }
}
