//! Canvas lighting: an ambient colour and point lights in a light buffer at canvas resolution.

/// A point light on the canvas. A light whose `at`, `radius`, `colour` or `falloff` is not
/// finite, or whose radius is not above 0, is skipped. Colours add in linear RGB in an `f16`
/// buffer: a sum past about 65,000 saturates (and still lights fully), and negative colours
/// subtract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasLight {
    /// Centre in canvas pixels; it is snapped to the centre of the pixel it falls in.
    pub at: [f32; 2],
    /// In pixels: no light at or beyond it.
    pub radius: f32,
    /// Linear RGB, intensity folded in.
    pub colour: [f32; 3],
    /// The exponent of `1 - d / radius`: 1 is linear, 2 (the default) is softer.
    pub falloff: f32,
    /// Steps the falloff into this many bands, for a posterised look; 0 is smooth.
    pub bands: u32,
}

impl CanvasLight {
    pub fn new(at: [f32; 2], radius: f32, colour: [f32; 3]) -> Self {
        Self {
            at,
            radius,
            colour,
            falloff: 2.0,
            bands: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLighting {
    /// The light everywhere, in linear RGB; `[1; 3]` is fully lit. A component that is not
    /// finite counts as 0.
    pub ambient: [f32; 3],
    pub lights: Vec<CanvasLight>,
}

/// The centre of the pixel `at` falls in.
pub(super) fn snapped_centre(at: [f32; 2]) -> [f32; 2] {
    [at[0].floor() + 0.5, at[1].floor() + 0.5]
}

/// The ambient with non-finite components as 0, as the light pass clears to it.
pub(super) fn ambient(lighting: &CanvasLighting) -> [f32; 3] {
    lighting
        .ambient
        .map(|c| if c.is_finite() { c } else { 0.0 })
}

/// Whether a light is drawn: every input finite and the radius above 0.
pub(super) fn drawn(light: &CanvasLight) -> bool {
    light.at.iter().chain(&light.colour).all(|v| v.is_finite())
        && light.radius.is_finite()
        && light.radius > 0.0
        && light.falloff.is_finite()
}

/// One light's share at a distance over its radius.
fn falloff(light: &CanvasLight, d: f32) -> f32 {
    let mut t = (1.0 - d).clamp(0.0, 1.0);
    if light.bands > 0 {
        let bands = light.bands as f32;
        t = (t * bands).ceil() / bands;
    }
    t.powf(light.falloff.max(1e-3))
}

/// The CPU reference: the light buffer's value at canvas pixel `pixel`, before emissive masks,
/// clamped to [0, 1] per channel.
pub fn light_at(lighting: &CanvasLighting, pixel: [u32; 2]) -> [f32; 3] {
    let p = [pixel[0] as f32 + 0.5, pixel[1] as f32 + 0.5];
    let mut sum = ambient(lighting);
    for light in lighting.lights.iter().filter(|l| drawn(l)) {
        let [cx, cy] = snapped_centre(light.at);
        let d = ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt() / light.radius;
        let t = falloff(light, d);
        for (s, c) in sum.iter_mut().zip(light.colour) {
            *s += c * t;
        }
    }
    sum.map(|s| s.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark(lights: Vec<CanvasLight>) -> CanvasLighting {
        CanvasLighting {
            ambient: [0.0; 3],
            lights,
        }
    }

    #[test]
    fn light_at_falls_off_and_bands() {
        let mut light = CanvasLight::new([10.5, 10.5], 8.0, [1.0, 0.5, 0.0]);
        light.falloff = 1.0;
        let l = dark(vec![light]);
        // The centre pixel is fully lit; half the radius away is half; the edge is dark.
        assert_eq!(light_at(&l, [10, 10]), [1.0, 0.5, 0.0]);
        assert_eq!(light_at(&l, [14, 10]), [0.5, 0.25, 0.0]);
        assert_eq!(light_at(&l, [18, 10]), [0.0; 3]);
        assert_eq!(light_at(&l, [30, 30]), [0.0; 3]);
        // The default falloff squares it.
        let l = dark(vec![CanvasLight::new([10.5, 10.5], 8.0, [1.0; 3])]);
        assert_eq!(light_at(&l, [14, 10]), [0.25; 3]);
        // Four bands: t = 0.625 rounds up to 0.75.
        let mut banded = CanvasLight::new([10.5, 10.5], 8.0, [1.0; 3]);
        banded.falloff = 1.0;
        banded.bands = 4;
        assert_eq!(light_at(&dark(vec![banded]), [13, 10]), [0.75; 3]);
        // Ambient adds, and the sum clamps at 1.
        let l = CanvasLighting {
            ambient: [0.2, 0.2, 0.9],
            lights: vec![light],
        };
        assert_eq!(light_at(&l, [10, 10]), [1.0, 0.7, 0.9]);
        assert_eq!(light_at(&l, [30, 30]), [0.2, 0.2, 0.9]);
    }

    #[test]
    fn lights_snap_to_pixel_centres() {
        let a = dark(vec![CanvasLight::new([3.2, 7.9], 5.0, [1.0; 3])]);
        let b = dark(vec![CanvasLight::new([3.9, 7.1], 5.0, [1.0; 3])]);
        for y in 0..16 {
            for x in 0..16 {
                assert_eq!(light_at(&a, [x, y]), light_at(&b, [x, y]), "({x}, {y})");
            }
        }
        assert_eq!(light_at(&a, [3, 7]), [1.0; 3]);
    }
}
