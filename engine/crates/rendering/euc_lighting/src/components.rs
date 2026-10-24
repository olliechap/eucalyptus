//! Light components and the resolved [`LightDesc`] the feature uploads.
//!
//! An entity is a light when it has [`PointLight`], [`SpotLight`] or [`DirectionalLight`] and a
//! `euc_physics::WorldTransform`; [`LightCommon`] is optional. A light points along its
//! entity's local −Z, like a camera: spot lights shine that way and the sun's light travels
//! that way. [`SkyLight`] on any entity sets the ambient sky.

use euc_ecs::Component;
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::{Reflect, ReflectError, Value};

use crate::units;

/// How often a light changes. Only a hint until static shadow caching arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightMobility {
    Static,
    Stationary,
    #[default]
    Movable,
}

/// How much a light matters when shadow maps are handed out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LightImportance {
    Low,
    #[default]
    Normal,
    High,
    Hero,
}

impl LightImportance {
    /// Multiplies the light's score when shadow maps are handed out.
    pub fn weight(self) -> f32 {
        match self {
            LightImportance::Low => 0.25,
            LightImportance::Normal => 1.0,
            LightImportance::High => 4.0,
            LightImportance::Hero => 1.0e6,
        }
    }
}

/// Which celestial body a directional light stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CelestialBody {
    #[default]
    Sun,
    Moon,
}

/// Receiver-side shadow bias, in shadow-map texels at the receiver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowBias {
    /// Moves the receiver towards the light.
    pub constant: f32,
    /// Moves the receiver along its normal.
    pub normal: f32,
}

impl Default for ShadowBias {
    fn default() -> Self {
        Self {
            constant: 1.0,
            normal: 1.5,
        }
    }
}

/// Fields every light kind shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightCommon {
    /// Linear Rec. 709 colour; its luminance does not change the light's power.
    pub color: [f32; 3],
    /// When set, replaces `color` with a black body at this temperature.
    pub temperature_k: Option<f32>,
    pub mobility: LightMobility,
    pub casts_shadows: bool,
    /// Short screen-space rays add the contact shadows a shadow map misses. Only acts on a light
    /// that casts shadows (and, for point and spot lights, got a shadow map this view).
    pub contact_shadows: bool,
    pub shadow_bias: ShadowBias,
    pub importance: LightImportance,
}

impl Default for LightCommon {
    fn default() -> Self {
        Self {
            color: [1.0; 3],
            temperature_k: None,
            mobility: LightMobility::Movable,
            casts_shadows: true,
            contact_shadows: true,
            shadow_bias: ShadowBias::default(),
            importance: LightImportance::Normal,
        }
    }
}

impl LightCommon {
    /// The linear colour, scaled to luminance 1 so intensity alone sets brightness.
    pub fn linear_color(&self) -> [f32; 3] {
        match self.temperature_k {
            Some(k) => units::kelvin_to_rgb(k),
            None => {
                let l = units::luminance(self.color);
                if l <= 1e-6 {
                    [0.0; 3]
                } else {
                    self.color.map(|c| c.max(0.0) / l)
                }
            }
        }
    }
}

/// An isotropic point light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    /// Luminous power in lumens.
    pub intensity_lm: f32,
    /// Distance at which the light fades to nothing.
    pub radius_m: f32,
    /// Size of the emitter. Stored for area-light shading, which is not built yet.
    pub source_radius_m: f32,
}

impl Default for PointLight {
    fn default() -> Self {
        Self {
            intensity_lm: 800.0,
            radius_m: 10.0,
            source_radius_m: 0.02,
        }
    }
}

/// A cone light along the entity's −Z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotLight {
    /// Luminous power in lumens, all of it inside the outer cone.
    pub intensity_lm: f32,
    pub range_m: f32,
    /// Half-angle of full brightness.
    pub inner_angle_rad: f32,
    /// Half-angle where the light reaches zero.
    pub outer_angle_rad: f32,
    pub source_radius_m: f32,
}

impl Default for SpotLight {
    fn default() -> Self {
        Self {
            intensity_lm: 800.0,
            range_m: 15.0,
            inner_angle_rad: 0.3,
            outer_angle_rad: 0.5,
            source_radius_m: 0.02,
        }
    }
}

/// The sun or the moon: parallel light travelling along the entity's −Z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalLight {
    /// Illuminance on a surface facing the light, in lux.
    pub illuminance_lux: f32,
    /// Apparent size of the disc; the sky draws it, shadows will soften with it.
    pub angular_diameter_rad: f32,
    pub body: CelestialBody,
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            illuminance_lux: 100_000.0,
            angular_diameter_rad: 0.0093,
            body: CelestialBody::Sun,
        }
    }
}

/// Ambient light from the sky: two hemispheres of uniform radiance (nits). Environment rendering
/// will replace the hemispheres with real sky radiance; probes replace it where they exist.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyLight {
    pub intensity_scale: f32,
    pub upper_hemisphere_color: [f32; 3],
    pub lower_hemisphere_color: [f32; 3],
}

impl SkyLight {
    /// Radiance above and below the horizon, scaled.
    pub fn radiance(&self) -> ([f32; 3], [f32; 3]) {
        let s = self.intensity_scale.max(0.0);
        (
            self.upper_hemisphere_color.map(|c| c.max(0.0) * s),
            self.lower_hemisphere_color.map(|c| c.max(0.0) * s),
        )
    }
}

impl Component for LightCommon {}
impl Component for PointLight {}
impl Component for SpotLight {}
impl Component for DirectionalLight {}
impl Component for SkyLight {}

/// What kind of light a [`LightDesc`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Point,
    /// Cone half-angles in radians.
    Spot {
        inner: f32,
        outer: f32,
    },
    Directional {
        angular_diameter: f32,
    },
}

/// One light in world space, ready to upload. Built from components by extraction, or directly
/// through [`crate::LightingHandle::set_light`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightDesc {
    pub kind: LightKind,
    pub position: WorldPos,
    /// Unit direction the light travels: the spot axis, or the sun's rays.
    pub direction: Vec3,
    /// Linear colour at luminance 1.
    pub color: [f32; 3],
    /// Candela for point and spot lights, lux for directional lights.
    pub intensity: f32,
    pub range_m: f32,
    pub source_radius_m: f32,
    pub casts_shadows: bool,
    /// Contact shadows for this light when it casts shadows ([`LightCommon::contact_shadows`]).
    pub contact_shadows: bool,
    pub shadow_bias: ShadowBias,
    pub importance: LightImportance,
}

impl LightDesc {
    /// A white point light of `lumens` that fades out at `range_m`.
    pub fn point(position: WorldPos, lumens: f32, range_m: f32) -> Self {
        Self {
            kind: LightKind::Point,
            position,
            direction: Vec3::FORWARD,
            color: [1.0; 3],
            intensity: units::point_intensity_cd(lumens),
            range_m,
            source_radius_m: 0.02,
            casts_shadows: false,
            contact_shadows: true,
            shadow_bias: ShadowBias::default(),
            importance: LightImportance::Normal,
        }
    }

    /// A white spot light of `lumens` shining along `direction`.
    pub fn spot(
        position: WorldPos,
        direction: Vec3,
        lumens: f32,
        range_m: f32,
        inner_angle_rad: f32,
        outer_angle_rad: f32,
    ) -> Self {
        let outer = outer_angle_rad.clamp(0.01, 1.5);
        Self {
            kind: LightKind::Spot {
                inner: inner_angle_rad.clamp(0.0, outer),
                outer,
            },
            direction: direction.normalize_or_zero(),
            intensity: units::spot_intensity_cd(lumens, outer),
            ..Self::point(position, 0.0, range_m)
        }
    }

    /// A white sun of `lux` whose light travels along `direction`.
    pub fn directional(direction: Vec3, lux: f32) -> Self {
        Self {
            kind: LightKind::Directional {
                angular_diameter: 0.0093,
            },
            direction: direction.normalize_or_zero(),
            intensity: lux,
            range_m: 0.0,
            casts_shadows: true,
            ..Self::point(WorldPos::ORIGIN, 0.0, 0.0)
        }
    }

    pub fn with_color(mut self, color: [f32; 3]) -> Self {
        self.color = LightCommon {
            color,
            ..LightCommon::default()
        }
        .linear_color();
        self
    }

    pub fn with_shadows(mut self, casts: bool) -> Self {
        self.casts_shadows = casts;
        self
    }

    /// Whether the light casts contact shadows when it casts shadows.
    pub fn with_contact_shadows(mut self, on: bool) -> Self {
        self.contact_shadows = on;
        self
    }

    pub fn with_bias(mut self, bias: ShadowBias) -> Self {
        self.shadow_bias = bias;
        self
    }

    pub fn with_importance(mut self, importance: LightImportance) -> Self {
        self.importance = importance;
        self
    }

    pub fn is_directional(&self) -> bool {
        matches!(self.kind, LightKind::Directional { .. })
    }

    fn with_common(mut self, common: &LightCommon) -> Self {
        self.color = common.linear_color();
        self.casts_shadows = common.casts_shadows;
        self.contact_shadows = common.contact_shadows;
        self.shadow_bias = common.shadow_bias;
        self.importance = common.importance;
        self
    }

    /// A point light component at `position`.
    pub fn from_point(light: &PointLight, common: &LightCommon, position: WorldPos) -> Self {
        let mut desc = Self::point(position, light.intensity_lm.max(0.0), light.radius_m);
        desc.source_radius_m = light.source_radius_m.max(0.0);
        desc.with_common(common)
    }

    /// A spot light component at `position`, turned by `rotation`.
    pub fn from_spot(
        light: &SpotLight,
        common: &LightCommon,
        position: WorldPos,
        rotation: Quat,
    ) -> Self {
        let mut desc = Self::spot(
            position,
            rotation.rotate(Vec3::FORWARD),
            light.intensity_lm.max(0.0),
            light.range_m,
            light.inner_angle_rad,
            light.outer_angle_rad,
        );
        desc.source_radius_m = light.source_radius_m.max(0.0);
        desc.with_common(common)
    }

    /// A directional light component turned by `rotation`.
    pub fn from_directional(
        light: &DirectionalLight,
        common: &LightCommon,
        rotation: Quat,
    ) -> Self {
        let mut desc = Self::directional(
            rotation.rotate(Vec3::FORWARD),
            light.illuminance_lux.max(0.0),
        );
        desc.kind = LightKind::Directional {
            angular_diameter: light.angular_diameter_rad.max(0.0),
        };
        desc.with_common(common)
    }
}

// ---------- Reflection ----------

/// A field type the light components store.
trait Field: Sized {
    fn to_value(&self) -> Value;
    fn from_value(value: &Value) -> Result<Self, ReflectError>;
}

fn bad(what: &str) -> ReflectError {
    ReflectError::Binary(format!("expected {what}"))
}

impl Field for f32 {
    fn to_value(&self) -> Value {
        Value::F32(*self)
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        <f32 as Reflect>::from_value(value)
    }
}

impl Field for bool {
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        <bool as Reflect>::from_value(value)
    }
}

impl Field for [f32; 3] {
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(|v| Value::F32(*v)).collect())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::List(items) if items.len() == 3 => {
                let mut out = [0.0; 3];
                for (slot, item) in out.iter_mut().zip(items) {
                    *slot = <f32 as Field>::from_value(item)?;
                }
                Ok(out)
            }
            _ => Err(bad("three floats")),
        }
    }
}

impl Field for Option<f32> {
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(|v| Value::F32(*v)).collect())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::List(items) if items.is_empty() => Ok(None),
            Value::List(items) if items.len() == 1 => Ok(Some(Field::from_value(&items[0])?)),
            _ => Err(bad("an optional float")),
        }
    }
}

macro_rules! enum_field {
    ($ty:ident { $($variant:ident),+ $(,)? }) => {
        impl Field for $ty {
            fn to_value(&self) -> Value {
                Value::Str(match self { $($ty::$variant => stringify!($variant)),+ }.to_string())
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                match value {
                    $(Value::Str(s) if s == stringify!($variant) => Ok($ty::$variant),)+
                    _ => Err(bad(stringify!($ty))),
                }
            }
        }
    };
}

enum_field!(LightMobility {
    Static,
    Stationary,
    Movable
});
enum_field!(LightImportance {
    Low,
    Normal,
    High,
    Hero
});
enum_field!(CelestialBody { Sun, Moon });

macro_rules! reflect_struct {
    ($ty:ident { $($field:ident),+ $(,)? }) => {
        impl Field for $ty {
            fn to_value(&self) -> Value {
                Reflect::to_value(self)
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                <$ty as Reflect>::from_value(value)
            }
        }

        impl Reflect for $ty {
            fn type_name(&self) -> &'static str {
                stringify!($ty)
            }

            fn to_value(&self) -> Value {
                Value::Struct {
                    name: stringify!($ty).to_string(),
                    fields: vec![$((stringify!($field).to_string(), Field::to_value(&self.$field))),+],
                }
            }

            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let Value::Struct { fields, .. } = value else {
                    return Err(bad("struct"));
                };
                let find = |name: &str| {
                    fields
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, v)| v)
                        .ok_or_else(|| ReflectError::Missing { name: name.into() })
                };
                Ok(Self { $($field: Field::from_value(find(stringify!($field))?)?),+ })
            }
        }
    };
}

reflect_struct!(ShadowBias { constant, normal });
reflect_struct!(LightCommon {
    color,
    temperature_k,
    mobility,
    casts_shadows,
    contact_shadows,
    shadow_bias,
    importance
});
reflect_struct!(PointLight {
    intensity_lm,
    radius_m,
    source_radius_m
});
reflect_struct!(SpotLight {
    intensity_lm,
    range_m,
    inner_angle_rad,
    outer_angle_rad,
    source_radius_m
});
reflect_struct!(DirectionalLight {
    illuminance_lux,
    angular_diameter_rad,
    body
});
reflect_struct!(SkyLight {
    intensity_scale,
    upper_hemisphere_color,
    lower_hemisphere_color
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_reflect_round_trip() {
        let common = LightCommon {
            color: [1.0, 0.5, 0.25],
            temperature_k: Some(3200.0),
            mobility: LightMobility::Static,
            casts_shadows: false,
            contact_shadows: false,
            shadow_bias: ShadowBias {
                constant: 2.0,
                normal: 0.5,
            },
            importance: LightImportance::Hero,
        };
        let back = <LightCommon as Reflect>::from_value(&Reflect::to_value(&common)).unwrap();
        assert_eq!(back, common);
        let spot = SpotLight::default();
        assert_eq!(
            <SpotLight as Reflect>::from_value(&Reflect::to_value(&spot)).unwrap(),
            spot
        );
        let sun = DirectionalLight {
            body: CelestialBody::Moon,
            ..DirectionalLight::default()
        };
        assert_eq!(
            <DirectionalLight as Reflect>::from_value(&Reflect::to_value(&sun)).unwrap(),
            sun
        );
        let bytes = euc_reflect::to_binary(&Reflect::to_value(&PointLight::default()));
        let value = euc_reflect::from_binary(&bytes).unwrap();
        assert_eq!(
            <PointLight as Reflect>::from_value(&value).unwrap(),
            PointLight::default()
        );
        assert!(<PointLight as Reflect>::from_value(&Value::Unit).is_err());
    }

    #[test]
    fn descriptors_use_physical_units_and_entity_axes() {
        let rotation = Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2);
        let spot = LightDesc::from_spot(
            &SpotLight {
                intensity_lm: 1000.0,
                outer_angle_rad: 0.5,
                ..SpotLight::default()
            },
            &LightCommon::default(),
            WorldPos::ORIGIN,
            rotation,
        );
        // Turned -90° about X, local -Z points down.
        assert!((spot.direction.y + 1.0).abs() < 1e-5);
        assert!((spot.intensity - units::spot_intensity_cd(1000.0, 0.5)).abs() < 1e-3);
        let warm = LightCommon {
            temperature_k: Some(2700.0),
            ..LightCommon::default()
        };
        let lamp = LightDesc::from_point(&PointLight::default(), &warm, WorldPos::ORIGIN);
        assert!(lamp.color[0] > lamp.color[2]);
        assert!((units::luminance(lamp.color) - 1.0).abs() < 1e-4);
        let red = LightDesc::point(WorldPos::ORIGIN, 1.0, 1.0).with_color([2.0, 0.0, 0.0]);
        assert!((units::luminance(red.color) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn descriptors_carry_contact_shadows() {
        let lamp = LightDesc::point(WorldPos::ORIGIN, 100.0, 5.0);
        assert!(lamp.contact_shadows, "on by default");
        assert!(!lamp.with_contact_shadows(false).contact_shadows);
        assert!(LightDesc::directional(Vec3::new(0.0, -1.0, 0.0), 1.0).contact_shadows);
        let common = LightCommon {
            contact_shadows: false,
            ..LightCommon::default()
        };
        let from = LightDesc::from_point(&PointLight::default(), &common, WorldPos::ORIGIN);
        assert!(!from.contact_shadows);
    }
}
