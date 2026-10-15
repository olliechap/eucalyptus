//! Analytic sky colour, height fog, and a wind vector.
//! Clouds, water, and hero shots are not authored here.

#![forbid(unsafe_code)]

use mer_math::Vec2;

pub fn sky_rgb(sun_elevation: f32) -> [f32; 3] {
    let t = sun_elevation.clamp(-1.0, 1.0) * 0.5 + 0.5;
    [0.15 + 0.55 * t, 0.2 + 0.5 * t, 0.35 + 0.5 * t]
}

#[derive(Clone, Copy, Debug)]
pub struct HeightFog {
    pub density: f32,
    pub height: f32,
}

pub fn fog_amount(fog: HeightFog, eye_y: f32, distance: f32) -> f32 {
    let height = (eye_y - fog.height).abs();
    let density = fog.density.max(0.0) * (1.0 / (1.0 + height));
    1.0 - (-density * distance.max(0.0)).exp()
}

#[derive(Clone, Copy, Debug)]
pub struct Wind {
    pub speed: f32,
    pub direction: Vec2,
}

impl Wind {
    pub fn vector(self) -> Vec2 {
        self.direction.normalize_or_zero() * self.speed.max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_fog_and_wind() {
        let day = sky_rgb(1.0);
        let night = sky_rgb(-1.0);
        assert!(day[2] > night[2]);
        let fog = fog_amount(
            HeightFog {
                density: 0.5,
                height: 0.0,
            },
            0.0,
            2.0,
        );
        assert!(fog > 0.0 && fog < 1.0);
        let wind = Wind {
            speed: 2.0,
            direction: Vec2::new(1.0, 0.0),
        }
        .vector();
        assert!((wind.x - 2.0).abs() < 1e-4);
    }
}
