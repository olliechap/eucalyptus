//! Terrain layers: the materials a world's ground is painted with (TERR-05).

use crate::{TerrainError, TerrainLayerId, TerrainNavArea};

/// Most layers a world can have.
pub const MAX_WORLD_LAYERS: usize = 16;

/// One ground material of a world (grass, rock, asphalt). Tiles blend up to eight of a
/// world's layers by their weight maps.
///
/// The surface is a colour and a roughness for now; the material asset with its textures
/// comes with the terrain material domain. The physics material is found by `surface`
/// (`TerrainColliders::from_layers`, feature `physics`).
#[derive(Clone, PartialEq, Debug)]
pub struct TerrainLayer {
    pub id: TerrainLayerId,
    pub name: String,
    /// Linear RGB, each 0 to 1.
    pub base_color: [f32; 3],
    /// 0 (mirror) to 1 (matt).
    pub roughness: f32,
    /// Metres one repeat of the layer's textures covers.
    pub tiling_m: f32,
    /// 0 blends the layer by its weight alone; towards 1 it holds back until its weight is
    /// high and then takes over quickly, which sharpens its edges.
    pub height_blend_contrast: f32,
    pub accepts_wetness: bool,
    pub accepts_snow: bool,
    /// The layer's surface type for audio, VFX and tyres: the value of physics'
    /// `SurfaceType`, which is the project's to define. 0 is the default surface.
    pub surface: u16,
    /// What the layer is to navigation (TERR-11).
    pub nav_area: TerrainNavArea,
}

impl TerrainLayer {
    /// A matt layer of one colour that blends by weight alone.
    pub fn new(id: TerrainLayerId, name: &str, base_color: [f32; 3]) -> TerrainLayer {
        TerrainLayer {
            id,
            name: name.to_string(),
            base_color,
            roughness: 0.9,
            tiling_m: 4.0,
            height_blend_contrast: 0.0,
            accepts_wetness: true,
            accepts_snow: true,
            surface: 0,
            nav_area: TerrainNavArea::Ground,
        }
    }

    /// Checks the layer's numbers: colour, roughness and contrast from 0 to 1, a positive
    /// tiling, and an id that is not the unused marker.
    pub fn validate(&self) -> Result<(), TerrainError> {
        let bad = TerrainError::BadLayer;
        if self.id == TerrainLayerId::NONE {
            return Err(bad("the id is the unused marker"));
        }
        let unit = |v: f32| (0.0..=1.0).contains(&v);
        if !self.base_color.iter().all(|c| unit(*c)) {
            return Err(bad("a colour channel is not between 0 and 1"));
        }
        if !unit(self.roughness) {
            return Err(bad("the roughness is not between 0 and 1"));
        }
        if !unit(self.height_blend_contrast) {
            return Err(bad("the blend contrast is not between 0 and 1"));
        }
        if !(self.tiling_m.is_finite() && self.tiling_m > 0.0) {
            return Err(bad("the tiling is not positive"));
        }
        Ok(())
    }
}

/// Checks a world's layer table: at most [`MAX_WORLD_LAYERS`] valid layers, no id twice.
pub(crate) fn validate_layers(layers: &[TerrainLayer]) -> Result<(), TerrainError> {
    if layers.len() > MAX_WORLD_LAYERS {
        return Err(TerrainError::BadLayer("more than 16 layers"));
    }
    for (at, layer) in layers.iter().enumerate() {
        layer.validate()?;
        if layers[..at].iter().any(|other| other.id == layer.id) {
            return Err(TerrainError::BadLayer("a layer id is used twice"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grass() -> TerrainLayer {
        TerrainLayer::new(TerrainLayerId(3), "grass", [0.1, 0.4, 0.05])
    }

    #[test]
    fn a_plain_layer_is_valid_and_bad_numbers_are_named() {
        assert_eq!(grass().validate(), Ok(()));
        type Change = fn(&mut TerrainLayer);
        let cases: [Change; 8] = [
            |l| l.id = TerrainLayerId::NONE,
            |l| l.base_color[1] = 1.5,
            |l| l.base_color[2] = f32::NAN,
            |l| l.roughness = -0.1,
            |l| l.height_blend_contrast = 2.0,
            |l| l.tiling_m = 0.0,
            |l| l.tiling_m = f32::INFINITY,
            |l| l.roughness = f32::NAN,
        ];
        for (index, change) in cases.iter().enumerate() {
            let mut layer = grass();
            change(&mut layer);
            assert!(
                matches!(layer.validate(), Err(TerrainError::BadLayer(_))),
                "case {index}"
            );
        }
    }

    #[test]
    fn a_table_holds_sixteen_layers_with_different_ids() {
        let table: Vec<TerrainLayer> = (0..16)
            .map(|id| TerrainLayer::new(TerrainLayerId(id), "layer", [0.5; 3]))
            .collect();
        assert_eq!(validate_layers(&table), Ok(()));
        assert_eq!(validate_layers(&[]), Ok(()));
        let mut too_many = table.clone();
        too_many.push(TerrainLayer::new(TerrainLayerId(99), "extra", [0.5; 3]));
        assert!(validate_layers(&too_many).is_err());
        let mut twice = table;
        twice[5].id = TerrainLayerId(2);
        assert_eq!(
            validate_layers(&twice),
            Err(TerrainError::BadLayer("a layer id is used twice"))
        );
        let mut invalid = vec![grass()];
        invalid[0].roughness = 7.0;
        assert!(validate_layers(&invalid).is_err());
    }
}
