//! Light components and the resolved [`LightDesc`] the feature uploads.
//!
//! An entity is a light when it has [`PointLight`], [`SpotLight`], [`AreaLight`] or
//! [`DirectionalLight`] and a `euc_physics::WorldTransform`; [`LightCommon`] is optional. A light
//! is drawn at its drawn pose (`euc_physics::drawn_transform`, with netcode's smoothing, NETC-15). A
//! light points along its entity's local −Z, like a camera: spot and area lights shine that way
//! and the sun's light travels that way. [`SkyLight`] on any entity sets the ambient sky.
//! [`EmissiveMeshLight`] makes a drawn GPU-scene instance a light.

use euc_ecs::Component;
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::{FromReflect, Reflect, ReflectError, Value};
use euc_renderer::InstanceId;

use crate::emitters::EmitterId;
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

/// The shape of an [`AreaLight`] in its entity's local XY plane, centred on the entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaShape {
    /// `width` along local X, `height` along local Y.
    Rect {
        width: f32,
        height: f32,
    },
    Disc {
        radius: f32,
    },
}

/// A flat emitter that shines along its entity's local −Z, like a spot light.
///
/// It has no geometry of its own, so nothing draws it and screen-space GI cannot tell its light
/// apart from what it lights. A game that draws a panel for a floodlight registers the panel as
/// an [`EmissiveMeshLight`] instead of adding an `AreaLight`, so its light is not counted twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaLight {
    pub shape: AreaShape,
    /// Luminance of the emitting face in nits (cd/m²): what an emissive surface of the same
    /// brightness shows. `units::area_luminance_nits` converts from lumens.
    pub luminance_nits: f32,
    /// Distance from the emitter at which its light fades to nothing.
    pub range_m: f32,
    /// Both faces emit (each at `luminance_nits`); otherwise only the −Z face.
    pub two_sided: bool,
}

impl Default for AreaLight {
    fn default() -> Self {
        Self {
            shape: AreaShape::Rect {
                width: 1.0,
                height: 1.0,
            },
            luminance_nits: 500.0,
            range_m: 15.0,
            two_sided: false,
        }
    }
}

/// Makes a GPU-scene instance with an emissive material a light. Its emitter's parts are posed
/// by the instance's transform and shine with the instance's emission (material plus
/// override) times `scale`. Not `Reflect`: it holds runtime handles, like `SkinnedCharacter`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmissiveMeshLight {
    pub emitter: EmitterId,
    pub instance: InstanceId,
    /// Multiplies the instance's emission, for example by the mean of an emissive map.
    pub scale: [f32; 3],
    pub range_m: f32,
}

impl EmissiveMeshLight {
    /// A light of the instance's own emission (scale 1) that fades out at `range_m`.
    pub fn new(emitter: EmitterId, instance: InstanceId, range_m: f32) -> Self {
        Self {
            emitter,
            instance,
            scale: [1.0; 3],
            range_m,
        }
    }
}

impl Component for LightCommon {}
impl Component for AreaLight {}
impl Component for EmissiveMeshLight {}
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
    /// A parallelogram centred on `position`: corners at ±half_u ±half_v. It faces
    /// half_u × half_v.
    Quad {
        half_u: Vec3,
        half_v: Vec3,
    },
    /// A disc of `radius` centred on `position`, facing `direction`.
    Disc {
        radius: f32,
    },
    /// The triangle position, position + edge1, position + edge2. It faces edge1 × edge2.
    Triangle {
        edge1: Vec3,
        edge2: Vec3,
    },
}

/// One light in world space, ready to upload. Built from components by extraction, or directly
/// through [`crate::LightingHandle::set_light`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightDesc {
    pub kind: LightKind,
    pub position: WorldPos,
    /// Unit direction the light travels: the spot axis, or the sun's rays. The unit face
    /// normal for quad, disc and triangle lights.
    pub direction: Vec3,
    /// Linear colour at luminance 1.
    pub color: [f32; 3],
    /// Candela for point and spot lights, lux for directional lights, nits for quad, disc and
    /// triangle lights.
    pub intensity: f32,
    pub range_m: f32,
    pub source_radius_m: f32,
    pub casts_shadows: bool,
    /// Contact shadows for this light when it casts shadows ([`LightCommon::contact_shadows`]).
    pub contact_shadows: bool,
    pub shadow_bias: ShadowBias,
    pub importance: LightImportance,
    /// Area kinds only: both faces emit.
    pub two_sided: bool,
    /// Area kinds only: the emitter is drawn (an emissive-mesh part), so GI, reflections and
    /// bakes leave its emission out and do not count its light twice.
    pub emitter_drawn: bool,
    /// Where a point light hangs (LGT-73).
    pub place: LightPlace,
}

/// Where a light hangs. A point light that casts shadows, whose place is known and that has no shadow
/// map in a view lights only its own place there, but for what the baked probes know of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightPlace {
    #[default]
    Unknown,
    Outside,
    /// In a room, by the key of [`crate::LightingHandle::set_probe_room`].
    Room(u64),
}

impl LightDesc {
    /// The light hangs in this place ([`LightPlace`]).
    pub fn with_place(mut self, place: LightPlace) -> Self {
        self.place = place;
        self
    }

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
            two_sided: false,
            emitter_drawn: false,
            place: LightPlace::Unknown,
        }
    }

    /// A white one-sided rectangle `width` × `height` of `nits`, centred at `position`, facing
    /// `normal`, its width along `tangent` (orthogonalised against `normal`).
    pub fn rect(
        position: WorldPos,
        normal: Vec3,
        tangent: Vec3,
        width: f32,
        height: f32,
        nits: f32,
        range_m: f32,
    ) -> Self {
        let n = normal.normalize_or_zero();
        let mut t = (tangent - n * n.dot(tangent)).normalize_or_zero();
        if t.length() < 0.5 {
            t = basis(n).0;
        }
        Self::quad(
            position,
            t * (width * 0.5),
            n.cross(t) * (height * 0.5),
            nits,
            range_m,
        )
    }

    /// A white one-sided disc of `radius` and `nits`, centred at `position`, facing `normal`.
    pub fn disc(position: WorldPos, normal: Vec3, radius: f32, nits: f32, range_m: f32) -> Self {
        Self {
            kind: LightKind::Disc {
                radius: radius.max(0.0),
            },
            direction: normal.normalize_or_zero(),
            intensity: nits,
            ..Self::point(position, 0.0, range_m)
        }
    }

    /// A white one-sided parallelogram of `nits` centred at `position`, with corners at
    /// ±half_u ±half_v; it faces half_u × half_v.
    pub fn quad(position: WorldPos, half_u: Vec3, half_v: Vec3, nits: f32, range_m: f32) -> Self {
        Self {
            kind: LightKind::Quad { half_u, half_v },
            direction: half_u.cross(half_v).normalize_or_zero(),
            intensity: nits,
            ..Self::point(position, 0.0, range_m)
        }
    }

    /// A white one-sided triangle of `nits` with corners `position`, `position + edge1` and
    /// `position + edge2`; it faces edge1 × edge2.
    pub fn triangle(position: WorldPos, edge1: Vec3, edge2: Vec3, nits: f32, range_m: f32) -> Self {
        Self {
            kind: LightKind::Triangle { edge1, edge2 },
            direction: edge1.cross(edge2).normalize_or_zero(),
            intensity: nits,
            ..Self::point(position, 0.0, range_m)
        }
    }

    /// Whether both faces of an area light emit.
    pub fn with_two_sided(mut self, on: bool) -> Self {
        self.two_sided = on;
        self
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

    /// Quad, disc and triangle lights.
    pub fn is_area(&self) -> bool {
        matches!(
            self.kind,
            LightKind::Quad { .. } | LightKind::Disc { .. } | LightKind::Triangle { .. }
        )
    }

    /// One face's area in m², 0 for point, spot and directional lights.
    pub fn area_m2(&self) -> f32 {
        match self.kind {
            LightKind::Quad { half_u, half_v } => 4.0 * half_u.cross(half_v).length(),
            LightKind::Disc { radius } => std::f32::consts::PI * radius * radius,
            LightKind::Triangle { edge1, edge2 } => 0.5 * edge1.cross(edge2).length(),
            _ => 0.0,
        }
    }

    /// Candela for point and spot lights; L·A (the on-axis intensity of a flat emitter) for
    /// area kinds; the intensity field for directional lights.
    pub fn peak_intensity_cd(&self) -> f32 {
        if self.is_area() {
            self.intensity * self.area_m2()
        } else {
            self.intensity
        }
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

    /// An area light component at `position`, turned by `rotation`: a rectangle's width along
    /// local X and height along local Y, facing local −Z.
    pub fn from_area(
        light: &AreaLight,
        common: &LightCommon,
        position: WorldPos,
        rotation: Quat,
    ) -> Self {
        let nits = light.luminance_nits.max(0.0);
        let desc = match light.shape {
            AreaShape::Rect { width, height } => Self::quad(
                position,
                rotation.rotate(Vec3::X) * (width.max(0.0) * 0.5),
                rotation.rotate(Vec3::Y * -1.0) * (height.max(0.0) * 0.5),
                nits,
                light.range_m,
            ),
            AreaShape::Disc { radius } => Self::disc(
                position,
                rotation.rotate(Vec3::FORWARD),
                radius,
                nits,
                light.range_m,
            ),
        };
        desc.with_two_sided(light.two_sided).with_common(common)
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

/// Two unit vectors at right angles to unit `n` and each other.
pub(crate) fn basis(n: Vec3) -> (Vec3, Vec3) {
    let a = if n.x.abs() > 0.9 { Vec3::Y } else { Vec3::X };
    let t = a.cross(n).normalize_or_zero();
    (t, n.cross(t))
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
        <f32 as FromReflect>::from_value(value)
    }
}

impl Field for bool {
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        <bool as FromReflect>::from_value(value)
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

impl Field for AreaShape {
    fn to_value(&self) -> Value {
        let (name, fields) = match self {
            AreaShape::Rect { width, height } => (
                "Rect",
                vec![
                    ("width".to_string(), Value::F32(*width)),
                    ("height".to_string(), Value::F32(*height)),
                ],
            ),
            AreaShape::Disc { radius } => {
                ("Disc", vec![("radius".to_string(), Value::F32(*radius))])
            }
        };
        Value::Struct {
            name: name.to_string(),
            fields,
        }
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let Value::Struct { name, fields } = value else {
            return Err(bad("AreaShape"));
        };
        let find = |field: &str| {
            fields
                .iter()
                .find(|(n, _)| n == field)
                .map(|(_, v)| v)
                .ok_or_else(|| ReflectError::Missing { name: field.into() })
        };
        match name.as_str() {
            "Rect" => Ok(AreaShape::Rect {
                width: Field::from_value(find("width")?)?,
                height: Field::from_value(find("height")?)?,
            }),
            "Disc" => Ok(AreaShape::Disc {
                radius: Field::from_value(find("radius")?)?,
            }),
            _ => Err(bad("AreaShape")),
        }
    }
}

macro_rules! reflect_struct {
    ($ty:ident { $($field:ident),+ $(,)? }) => {
        impl Field for $ty {
            fn to_value(&self) -> Value {
                Reflect::to_value(self)
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                <$ty as FromReflect>::from_value(value)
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

        }

        impl FromReflect for $ty {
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
reflect_struct!(AreaLight {
    shape,
    luminance_nits,
    range_m,
    two_sided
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
        let back = <LightCommon as FromReflect>::from_value(&Reflect::to_value(&common)).unwrap();
        assert_eq!(back, common);
        let spot = SpotLight::default();
        assert_eq!(
            <SpotLight as FromReflect>::from_value(&Reflect::to_value(&spot)).unwrap(),
            spot
        );
        let sun = DirectionalLight {
            body: CelestialBody::Moon,
            ..DirectionalLight::default()
        };
        assert_eq!(
            <DirectionalLight as FromReflect>::from_value(&Reflect::to_value(&sun)).unwrap(),
            sun
        );
        let bytes = euc_reflect::to_binary(&Reflect::to_value(&PointLight::default()));
        let value = euc_reflect::from_binary(&bytes).unwrap();
        assert_eq!(
            <PointLight as FromReflect>::from_value(&value).unwrap(),
            PointLight::default()
        );
        assert!(<PointLight as FromReflect>::from_value(&Value::Unit).is_err());
        for area in [
            AreaLight::default(),
            AreaLight {
                shape: AreaShape::Disc { radius: 0.4 },
                luminance_nits: 2000.0,
                range_m: 8.0,
                two_sided: true,
            },
        ] {
            let bytes = euc_reflect::to_binary(&Reflect::to_value(&area));
            let value = euc_reflect::from_binary(&bytes).unwrap();
            assert_eq!(
                <AreaLight as FromReflect>::from_value(&value).unwrap(),
                area
            );
        }
        let bad_shape = Value::Struct {
            name: "AreaLight".into(),
            fields: vec![
                (
                    "shape".into(),
                    Value::Struct {
                        name: "Tube".into(),
                        fields: Vec::new(),
                    },
                ),
                ("luminance_nits".into(), Value::F32(1.0)),
                ("range_m".into(), Value::F32(1.0)),
                ("two_sided".into(), Value::Bool(false)),
            ],
        };
        assert!(<AreaLight as FromReflect>::from_value(&bad_shape).is_err());
    }

    #[test]
    fn area_descriptors_face_local_minus_z() {
        let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
        let common = LightCommon {
            color: [1.0, 0.5, 0.25],
            ..LightCommon::default()
        };
        let rect = AreaLight {
            shape: AreaShape::Rect {
                width: 2.0,
                height: 1.0,
            },
            luminance_nits: 100.0,
            ..AreaLight::default()
        };
        let desc = LightDesc::from_area(&rect, &common, WorldPos::ORIGIN, Quat::IDENTITY);
        let LightKind::Quad { half_u, half_v } = desc.kind else {
            panic!("{:?}", desc.kind);
        };
        assert!(
            close(half_u, Vec3::new(1.0, 0.0, 0.0)),
            "width along local X"
        );
        assert!(close(half_v, Vec3::new(0.0, -0.5, 0.0)));
        assert!(close(desc.direction, Vec3::FORWARD), "faces local -Z");
        assert!((desc.area_m2() - 2.0).abs() < 1e-5);
        assert!((desc.peak_intensity_cd() - 200.0).abs() < 1e-3);
        assert_eq!(desc.color, common.linear_color());
        assert!(desc.is_area() && !desc.two_sided && !desc.emitter_drawn);
        // Turned -90° about X, local -Z points down.
        let rotation = Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2);
        let down = LightDesc::from_area(&rect, &common, WorldPos::ORIGIN, rotation);
        assert!(
            close(down.direction, Vec3::new(0.0, -1.0, 0.0)),
            "{:?}",
            down.direction
        );
        let disc = AreaLight {
            shape: AreaShape::Disc { radius: 0.5 },
            two_sided: true,
            ..AreaLight::default()
        };
        let d = LightDesc::from_area(&disc, &common, WorldPos::ORIGIN, rotation);
        assert!(close(d.direction, Vec3::new(0.0, -1.0, 0.0)) && d.two_sided);
        assert!((d.area_m2() - std::f32::consts::PI * 0.25).abs() < 1e-5);
        // `rect` orthogonalises its tangent and faces its normal.
        let r = LightDesc::rect(
            WorldPos::ORIGIN,
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(1.0, 0.5, 0.0),
            2.0,
            1.0,
            10.0,
            5.0,
        );
        let LightKind::Quad { half_u, half_v } = r.kind else {
            panic!();
        };
        assert!(close(half_u, Vec3::new(1.0, 0.0, 0.0)));
        assert!(close(half_u.cross(half_v).normalize_or_zero(), r.direction));
        assert!(close(r.direction, Vec3::new(0.0, -1.0, 0.0)));
        let tri = LightDesc::triangle(WorldPos::ORIGIN, Vec3::X, Vec3::Y, 1.0, 1.0);
        assert!((tri.area_m2() - 0.5).abs() < 1e-6 && close(tri.direction, Vec3::Z));
        assert_eq!(LightDesc::point(WorldPos::ORIGIN, 1.0, 1.0).area_m2(), 0.0);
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
