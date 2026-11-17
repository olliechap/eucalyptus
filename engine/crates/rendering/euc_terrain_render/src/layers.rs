//! How a tile's weighted layers become one surface (TERR-05). The blend is the terrain
//! material domain's (`euc_materials::terrain::twin`, the CPU twin of its shader);
//! [`blend_layers`] is that blend for layers without maps under `standard.terrain`.

use euc_materials::terrain::twin;
use euc_terrain::TerrainLayer;

/// What the ground is where no layer has any weight: the plain grey of unpainted terrain.
pub const UNPAINTED_COLOUR: [f32; 3] = twin::UNPAINTED_COLOR;
pub const UNPAINTED_ROUGHNESS: f32 = twin::UNPAINTED_ROUGHNESS;
/// How much a layer's blend contrast steepens its weight: the exponent is one plus this
/// times the contrast.
pub const CONTRAST_POWER: f32 = twin::CONTRAST_POWER;

/// The colour (linear RGB) and roughness of a point where the tile's eight layer slots have
/// `weights` (each 0 to 1) and `layers` (a slot with no layer, or with a layer the world's
/// table lacks, is `None`), for layers without maps drawn with `standard.terrain`.
///
/// Each layer counts with its weight raised to `1 + 8 × contrast`: a layer with no contrast
/// blends by its weight alone, and one with contrast holds back until its weight is high.
/// The surface is the average of the layers by those shares. A layer with a height map also
/// counts by its height (`twin::share`); a layer without one stands at the middle height,
/// which leaves the share to the weight.
pub fn blend_layers(weights: [f32; 8], layers: [Option<&TerrainLayer>; 8]) -> ([f32; 3], f32) {
    let surface = twin::blend(
        weights
            .into_iter()
            .zip(layers)
            .filter_map(|(weight, layer)| {
                let layer = layer?;
                let flat = twin::Surface::flat(layer.base_color, layer.roughness);
                Some((
                    flat,
                    twin::share(weight, layer.height_blend_contrast, flat.height),
                ))
            }),
    );
    (surface.base_color, surface.roughness)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_terrain::TerrainLayerId;

    fn layer(colour: [f32; 3], roughness: f32, contrast: f32) -> TerrainLayer {
        TerrainLayer {
            roughness,
            height_blend_contrast: contrast,
            ..TerrainLayer::new(TerrainLayerId(0), "test", colour)
        }
    }

    #[test]
    fn layers_without_contrast_blend_by_their_weights() {
        let red = layer([1.0, 0.0, 0.0], 0.2, 0.0);
        let blue = layer([0.0, 0.0, 1.0], 1.0, 0.0);
        let mut layers = [None; 8];
        layers[0] = Some(&red);
        layers[5] = Some(&blue);
        let mut weights = [0.0; 8];
        (weights[0], weights[5]) = (0.75, 0.25);
        let (colour, roughness) = blend_layers(weights, layers);
        assert_eq!(colour, [0.75, 0.0, 0.25]);
        assert!((roughness - 0.4).abs() < 1e-6);
        // Weights need not sum to one: the result is their average.
        (weights[0], weights[5]) = (0.3, 0.1);
        let (colour, _) = blend_layers(weights, layers);
        assert!((colour[0] - 0.75).abs() < 1e-6 && (colour[2] - 0.25).abs() < 1e-6);
        // One layer alone is itself.
        weights[5] = 0.0;
        assert_eq!(blend_layers(weights, layers), ([1.0, 0.0, 0.0], 0.2));
    }

    #[test]
    fn contrast_holds_a_layer_back_until_its_weight_is_high() {
        let soft = layer([1.0, 1.0, 1.0], 0.5, 0.0);
        let sharp = layer([0.0, 0.0, 0.0], 0.5, 1.0);
        let layers = [
            Some(&soft),
            Some(&sharp),
            None,
            None,
            None,
            None,
            None,
            None,
        ];
        let share_of_sharp = |w: f32| {
            let mut weights = [0.0; 8];
            (weights[0], weights[1]) = (1.0 - w, w);
            1.0 - blend_layers(weights, layers).0[0]
        };
        // At an even weight the sharp layer has 0.5^9 against 0.5: under half a percent.
        assert!((share_of_sharp(0.5) - 0.5f32.powi(9) / (0.5 + 0.5f32.powi(9))).abs() < 1e-6);
        assert!(share_of_sharp(0.5) < 0.005);
        assert!(share_of_sharp(0.9) > 0.75);
        assert_eq!(share_of_sharp(1.0), 1.0);
        assert_eq!(share_of_sharp(0.0), 0.0);
        let mut last = 0.0;
        for step in 0..=20 {
            let share = share_of_sharp(step as f32 / 20.0);
            assert!(share >= last);
            last = share;
        }
    }

    #[test]
    fn unpainted_ground_and_layers_the_world_lacks_are_grey() {
        assert_eq!(
            blend_layers([0.0; 8], [None; 8]),
            (UNPAINTED_COLOUR, UNPAINTED_ROUGHNESS)
        );
        // Weight on a slot with no layer counts for nothing.
        let red = layer([1.0, 0.0, 0.0], 0.2, 0.0);
        let mut layers = [None; 8];
        layers[1] = Some(&red);
        let mut weights = [0.0; 8];
        weights[0] = 1.0;
        assert_eq!(
            blend_layers(weights, layers),
            (UNPAINTED_COLOUR, UNPAINTED_ROUGHNESS)
        );
        weights[1] = 0.01;
        assert_eq!(blend_layers(weights, layers).0, [1.0, 0.0, 0.0]);
    }
}
