//! The light components and the reflection captures as a cell's `static_lighting` payload holds
//! them ([`euc_world::StaticLighting`], `MSLG`), which names no lighting type.

use euc_lighting::captures::{CaptureBox, CaptureDesc};
use euc_lighting::components::{AreaLight, AreaShape, LightCommon, PointLight};
use euc_math::{Quat, WorldPos};
use euc_world::{StaticCapture, StaticLight, StaticLightShape};

/// A point light entity's light.
pub fn point_light(position: WorldPos, common: &LightCommon, light: &PointLight) -> StaticLight {
    StaticLight {
        position,
        rotation: Quat::IDENTITY,
        color: common.linear_color(),
        intensity: light.intensity_lm,
        shape: StaticLightShape::Point,
        two_sided: false,
    }
}

/// An area light entity's light.
pub fn area_light(
    position: WorldPos,
    rotation: Quat,
    common: &LightCommon,
    light: &AreaLight,
) -> StaticLight {
    StaticLight {
        position,
        rotation,
        color: common.linear_color(),
        intensity: light.luminance_nits,
        shape: match light.shape {
            AreaShape::Rect { width, height } => StaticLightShape::Rect { width, height },
            AreaShape::Disc { radius } => StaticLightShape::Disc { radius },
        },
        two_sided: light.two_sided,
    }
}

/// A payload's capture as lighting describes one.
pub fn capture_desc(capture: &StaticCapture) -> CaptureDesc {
    CaptureDesc {
        position: capture.position,
        bounds: CaptureBox {
            centre: capture.centre,
            half_extents: capture.half_extents,
            rotation: capture.rotation,
        },
        blend_m: capture.blend_m,
        face_size: capture.face_size,
    }
}

/// [`capture_desc`] the other way.
pub fn static_capture(desc: &CaptureDesc) -> StaticCapture {
    StaticCapture {
        position: desc.position,
        centre: desc.bounds.centre,
        half_extents: desc.bounds.half_extents,
        rotation: desc.bounds.rotation,
        blend_m: desc.blend_m,
        face_size: desc.face_size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_lighting::units;
    use euc_math::{DVec3, Vec3};
    use euc_world::StaticLighting;

    /// The world's format holds copies of three of lighting's rules: a colour's scale, an area
    /// light's lumens and what a capture may be.
    #[test]
    fn the_worlds_lights_are_lightings() {
        let common = |color| LightCommon {
            color,
            ..LightCommon::default()
        };
        for color in [
            [1.0, 1.0, 1.0],
            [1.0, 0.8, 0.55],
            [0.02, 0.9, 0.0],
            [0.0, 0.0, 7.0],
            [0.5, -0.1, 0.2],
            [1e-7, 1e-7, 1e-7],
            [0.0; 3],
        ] {
            assert_eq!(
                StaticLight::unit_color(color),
                common(color).linear_color(),
                "{color:?}"
            );
        }
        for shape in [
            AreaShape::Rect {
                width: 1.2,
                height: 0.3,
            },
            AreaShape::Disc { radius: 0.17 },
        ] {
            for two_sided in [false, true] {
                let light = AreaLight {
                    shape,
                    luminance_nits: 3000.7,
                    two_sided,
                    ..AreaLight::default()
                };
                let at = WorldPos::ORIGIN;
                let placed = area_light(at, Quat::IDENTITY, &common([1.0; 3]), &light);
                let want = units::area_lumens(3000.7, placed.area_m2(), two_sided);
                assert_eq!(placed.lumens().to_bits(), want.to_bits());
            }
        }

        let good = StaticCapture {
            position: WorldPos(DVec3::new(1.0, 2.0, 3.0)),
            centre: WorldPos(DVec3::new(1.0, 2.5, 3.0)),
            half_extents: Vec3::new(3.0, 1.5, 2.0),
            rotation: Quat::IDENTITY,
            blend_m: 0.5,
            face_size: 128,
        };
        let mut refused = 0;
        for edit in [
            (|_| ()) as fn(&mut StaticCapture),
            |c| c.blend_m = 0.0,
            |c| c.blend_m = -0.1,
            |c| c.blend_m = f32::NAN,
            |c| c.face_size = 4,
            |c| c.face_size = 8,
            |c| c.face_size = 100,
            |c| c.face_size = 1024,
            |c| c.face_size = 2048,
            |c| c.half_extents.y = 0.0,
            |c| c.half_extents.z = f32::INFINITY,
            |c| c.position.0.x = f64::NAN,
            |c| c.centre.0.y = f64::INFINITY,
            |c| c.rotation.w = 1.000_03,
            |c| c.rotation.w = 1.001,
            |c| c.rotation.w = f32::NAN,
        ] {
            let mut capture = good;
            edit(&mut capture);
            let ok = capture.check().is_ok();
            assert_eq!(ok, capture_desc(&capture).check().is_ok(), "{capture:?}");
            let payload = StaticLighting::new(Vec::new(), vec![capture]);
            assert_eq!(ok, payload.encode().is_ok());
            refused += usize::from(!ok);
        }
        assert_eq!(refused, 11);
        assert_eq!(static_capture(&capture_desc(&good)), good);
    }
}
