//! Components by type name: what a level actor can hold, with defaults and inspector schemas.
//!
//! A component is stored as a [`Value`] under its type name, so transactions patch it field by
//! field and actor files list it by name. The [`ComponentRegistry`] knows the types a P2 level
//! needs (transform, static mesh, material tint, collider, light, tags, marker); a game
//! registers its own types the same way with [`ComponentRegistry::register`]. A component the
//! registry does not know is kept as it was read and written back unchanged.
//!
//! The typed structs here ([`Transform`], [`StaticMesh`], ...) read and write those values for
//! code that needs the fields.

use std::collections::BTreeMap;

use euc_editor_core::inspect::{ChoiceOption, FieldKind, FieldSchema};
use euc_reflect::Value;

use crate::math::{Quatd, Vec3d, Xform};

pub const TRANSFORM: &str = "Transform";
pub const STATIC_MESH: &str = "StaticMesh";
pub const MATERIAL_TINT: &str = "MaterialTint";
pub const COLLIDER: &str = "Collider";
pub const LIGHT: &str = "Light";
pub const TAGS: &str = "Tags";
pub const MARKER: &str = "Marker";

/// One component type.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentType {
    /// The type name in files and transaction targets: `Transform`.
    pub name: String,
    /// What a person reads: "Transform".
    pub label: String,
    pub help: String,
    /// The value a new component starts with. Its number kinds are the ones loads keep.
    pub default: Value,
    /// The inspector's fields.
    pub schema: FieldSchema,
}

/// Every component type the editor knows, by name.
#[derive(Clone, Debug)]
pub struct ComponentRegistry {
    types: BTreeMap<String, ComponentType>,
}

impl Default for ComponentRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ComponentRegistry {
    /// No types at all.
    pub fn empty() -> Self {
        Self {
            types: BTreeMap::new(),
        }
    }

    /// The P2 types: transform, static mesh, material tint, collider, light, tags and marker.
    pub fn with_builtins() -> Self {
        let mut registry = Self::empty();
        for ty in builtins() {
            registry.register(ty);
        }
        registry
    }

    /// Adds or replaces a type. Games register theirs here.
    pub fn register(&mut self, ty: ComponentType) {
        self.types.insert(ty.name.clone(), ty);
    }

    pub fn get(&self, name: &str) -> Option<&ComponentType> {
        self.types.get(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.types.keys().map(String::as_str)
    }

    pub fn types(&self) -> impl Iterator<Item = &ComponentType> {
        self.types.values()
    }

    /// `value` with the number kinds of the type's default, for a known type; unchanged for an
    /// unknown one.
    pub fn conform(&self, name: &str, value: Value) -> Value {
        match self.get(name) {
            Some(ty) => conform(value, &ty.default),
            None => value,
        }
    }
}

/// `value` with the number kinds of `like`: a whole number where `like` has a float becomes a
/// float, and `F64` becomes `F32` where `like` has `F32`. Struct fields match by name; list
/// items follow `like`'s first item. Fields `like` does not have are kept as they are.
pub fn conform(value: Value, like: &Value) -> Value {
    match (value, like) {
        (Value::F64(v), Value::F32(_)) => Value::F32(v as f32),
        (Value::I64(v), Value::F32(_)) => Value::F32(v as f32),
        (Value::I64(v), Value::F64(_)) => Value::F64(v as f64),
        (Value::I64(v), Value::I32(_)) => match i32::try_from(v) {
            Ok(v) => Value::I32(v),
            Err(_) => Value::I64(v),
        },
        (Value::List(items), Value::List(like_items)) => match like_items.first() {
            Some(first) => Value::List(items.into_iter().map(|v| conform(v, first)).collect()),
            None => Value::List(items),
        },
        (
            Value::Struct { name, fields },
            Value::Struct {
                fields: like_fields,
                ..
            },
        ) => Value::Struct {
            name,
            fields: fields
                .into_iter()
                .map(|(field, v)| {
                    let v = match like_fields.iter().find(|(f, _)| *f == field) {
                        Some((_, like)) => conform(v, like),
                        None => v,
                    };
                    (field, v)
                })
                .collect(),
        },
        (
            Value::Enum { variant, payload },
            Value::Enum {
                variant: like_variant,
                payload: like_payload,
            },
        ) if variant == *like_variant => Value::Enum {
            variant,
            payload: Box::new(conform(*payload, like_payload)),
        },
        (value, _) => value,
    }
}

// ----------------------------------------------------------------------------- value helpers

pub(crate) fn structv(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: name.into(),
        fields: fields
            .into_iter()
            .map(|(n, v)| (n.to_string(), v))
            .collect(),
    }
}

pub(crate) fn unit_enum(variant: &str) -> Value {
    Value::Enum {
        variant: variant.into(),
        payload: Box::new(Value::Unit),
    }
}

pub(crate) fn vec3v(v: [f64; 3]) -> Value {
    Value::List(v.iter().map(|x| Value::F64(*x)).collect())
}

pub(crate) fn f64_of(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

pub(crate) fn vec3_of(value: Option<&Value>) -> Option<[f64; 3]> {
    let Some(Value::List(items)) = value else {
        return None;
    };
    if items.len() != 3 {
        return None;
    }
    Some([items[0].as_f64()?, items[1].as_f64()?, items[2].as_f64()?])
}

pub(crate) fn str_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Str(text)) => Some(text),
        _ => None,
    }
}

pub(crate) fn bool_of(value: Option<&Value>) -> Option<bool> {
    match value {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// An enum variant without data, or text, as a lower-case name.
pub(crate) fn choice_of(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Enum { variant, .. }) => Some(variant.to_lowercase()),
        Some(Value::Str(text)) => Some(text.to_lowercase()),
        _ => None,
    }
}

fn options(items: &[(&str, &str)]) -> Vec<ChoiceOption> {
    items
        .iter()
        .map(|(value, label)| ChoiceOption {
            value: value.to_string(),
            label: label.to_string(),
            disabled: None,
        })
        .collect()
}

fn float(min: Option<f64>, max: Option<f64>, unit: Option<&str>) -> FieldKind {
    FieldKind::Float {
        min,
        max,
        unit: unit.map(str::to_string),
    }
}

fn vec3_kind(unit: Option<&str>) -> FieldKind {
    FieldKind::Vec3 {
        unit: unit.map(str::to_string),
    }
}

// ----------------------------------------------------------------------------- typed components

/// Where an actor is, relative to its parent: metres, Euler degrees and scale, all `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub position: [f64; 3],
    /// Degrees about X, Y and Z, applied as yaw (Y), pitch (X), then roll (Z).
    pub rotation_deg: [f64; 3],
    pub scale: [f64; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation_deg: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

impl Transform {
    pub fn at(position: [f64; 3]) -> Self {
        Self {
            position,
            ..Self::default()
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            TRANSFORM,
            vec![
                ("position", vec3v(self.position)),
                ("rotation", vec3v(self.rotation_deg)),
                ("scale", vec3v(self.scale)),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            position: vec3_of(value.field("position"))?,
            rotation_deg: vec3_of(value.field("rotation")).unwrap_or([0.0; 3]),
            scale: vec3_of(value.field("scale")).unwrap_or([1.0; 3]),
        })
    }

    pub fn xform(&self) -> Xform {
        Xform {
            position: Vec3d::from_array(self.position),
            rotation: Quatd::from_euler_deg(self.rotation_deg),
            scale: Vec3d::from_array(self.scale),
        }
    }

    /// From a transform, keeping `hint`'s Euler angles when the rotation did not change, so a
    /// move never rewrites `rotation` with an equivalent set of angles.
    pub fn from_xform(xf: &Xform, hint: Option<&Transform>) -> Self {
        let rotation_deg = match hint {
            Some(hint)
                if Quatd::from_euler_deg(hint.rotation_deg).angle_to(xf.rotation) < 1e-12 =>
            {
                hint.rotation_deg
            }
            _ => clean_angles(xf.rotation.to_euler_deg()),
        };
        Self {
            position: xf.position.to_array(),
            rotation_deg,
            scale: xf.scale.to_array(),
        }
    }

    pub fn is_finite(&self) -> bool {
        self.position
            .iter()
            .chain(&self.rotation_deg)
            .chain(&self.scale)
            .all(|v| v.is_finite())
    }
}

/// Euler angles with values a hair from a whole degree set to it, so snapped rotations write
/// `90.0` rather than `89.99999999999999`.
fn clean_angles(deg: [f64; 3]) -> [f64; 3] {
    deg.map(|d| {
        let round = d.round();
        let d = if (d - round).abs() < 1e-9 { round } else { d };
        if d == -0.0 {
            0.0
        } else {
            d
        }
    })
}

/// A primitive shape, or a mesh asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MeshShape {
    Box,
    Capsule,
    Cylinder,
    Plane,
    Sphere,
    /// The mesh in `asset`, at its authored size.
    Asset,
}

impl MeshShape {
    pub const ALL: [MeshShape; 6] = [
        MeshShape::Box,
        MeshShape::Capsule,
        MeshShape::Cylinder,
        MeshShape::Plane,
        MeshShape::Sphere,
        MeshShape::Asset,
    ];

    pub fn key(self) -> &'static str {
        match self {
            MeshShape::Box => "box",
            MeshShape::Capsule => "capsule",
            MeshShape::Cylinder => "cylinder",
            MeshShape::Plane => "plane",
            MeshShape::Sphere => "sphere",
            MeshShape::Asset => "asset",
        }
    }

    pub fn variant(self) -> &'static str {
        match self {
            MeshShape::Box => "Box",
            MeshShape::Capsule => "Capsule",
            MeshShape::Cylinder => "Cylinder",
            MeshShape::Plane => "Plane",
            MeshShape::Sphere => "Sphere",
            MeshShape::Asset => "Asset",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.to_lowercase();
        Self::ALL.into_iter().find(|s| s.key() == lower)
    }
}

/// What an actor draws: a primitive `size` metres across, or a mesh asset.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticMesh {
    pub shape: MeshShape,
    /// Width, height and depth in metres. A capsule or cylinder is `size.x` across and
    /// `size.y` tall; a plane is flat in Y.
    pub size: [f64; 3],
    /// A mesh file relative to the project root, for [`MeshShape::Asset`].
    pub asset: String,
}

impl Default for StaticMesh {
    fn default() -> Self {
        Self {
            shape: MeshShape::Box,
            size: [1.0; 3],
            asset: String::new(),
        }
    }
}

impl StaticMesh {
    pub fn primitive(shape: MeshShape, size: [f64; 3]) -> Self {
        Self {
            shape,
            size,
            asset: String::new(),
        }
    }

    pub fn asset(path: impl Into<String>) -> Self {
        Self {
            shape: MeshShape::Asset,
            size: [1.0; 3],
            asset: path.into(),
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            STATIC_MESH,
            vec![
                ("shape", unit_enum(self.shape.variant())),
                ("size", vec3v(self.size)),
                ("asset", Value::Str(self.asset.clone())),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            shape: MeshShape::parse(&choice_of(value.field("shape"))?)?,
            size: vec3_of(value.field("size")).unwrap_or([1.0; 3]),
            asset: str_of(value.field("asset")).unwrap_or("").to_string(),
        })
    }
}

/// The default material's colour and finish for one actor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialTint {
    /// Linear RGB.
    pub color: [f64; 3],
    pub roughness: f64,
    pub metallic: f64,
    /// Linear emitted radiance.
    pub emissive: [f64; 3],
}

impl Default for MaterialTint {
    fn default() -> Self {
        Self {
            color: [0.8, 0.8, 0.8],
            roughness: 0.6,
            metallic: 0.0,
            emissive: [0.0; 3],
        }
    }
}

impl MaterialTint {
    pub fn color(color: [f64; 3]) -> Self {
        Self {
            color,
            ..Self::default()
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            MATERIAL_TINT,
            vec![
                ("color", vec3v(self.color)),
                ("roughness", Value::F64(self.roughness)),
                ("metallic", Value::F64(self.metallic)),
                ("emissive", vec3v(self.emissive)),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let d = Self::default();
        Some(Self {
            color: vec3_of(value.field("color"))?,
            roughness: f64_of(value.field("roughness")).unwrap_or(d.roughness),
            metallic: f64_of(value.field("metallic")).unwrap_or(d.metallic),
            emissive: vec3_of(value.field("emissive")).unwrap_or(d.emissive),
        })
    }
}

/// A collision shape for physics queries and the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColliderShape {
    Box,
    Sphere,
    Capsule,
    Cylinder,
}

impl ColliderShape {
    pub const ALL: [ColliderShape; 4] = [
        ColliderShape::Box,
        ColliderShape::Sphere,
        ColliderShape::Capsule,
        ColliderShape::Cylinder,
    ];

    pub fn variant(self) -> &'static str {
        match self {
            ColliderShape::Box => "Box",
            ColliderShape::Sphere => "Sphere",
            ColliderShape::Capsule => "Capsule",
            ColliderShape::Cylinder => "Cylinder",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.to_lowercase();
        Self::ALL
            .into_iter()
            .find(|s| s.variant().to_lowercase() == lower)
    }
}

/// A collider: a shape `size` metres across, offset from the actor, with a surface tag.
#[derive(Clone, Debug, PartialEq)]
pub struct Collider {
    pub shape: ColliderShape,
    /// Box: width, height, depth. Sphere: `size.x` across. Capsule and cylinder: `size.x`
    /// across and `size.y` tall.
    pub size: [f64; 3],
    pub offset: [f64; 3],
    /// What the surface is, for footsteps, climbing and landing rules: `concrete`, `water`.
    pub surface: String,
    /// A trigger volume: reports overlaps, blocks nothing.
    pub sensor: bool,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: ColliderShape::Box,
            size: [1.0; 3],
            offset: [0.0; 3],
            surface: String::new(),
            sensor: false,
        }
    }
}

impl Collider {
    pub fn boxed(size: [f64; 3], surface: &str) -> Self {
        Self {
            size,
            surface: surface.into(),
            ..Self::default()
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            COLLIDER,
            vec![
                ("shape", unit_enum(self.shape.variant())),
                ("size", vec3v(self.size)),
                ("offset", vec3v(self.offset)),
                ("surface", Value::Str(self.surface.clone())),
                ("sensor", Value::Bool(self.sensor)),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let d = Self::default();
        Some(Self {
            shape: ColliderShape::parse(&choice_of(value.field("shape"))?)?,
            size: vec3_of(value.field("size")).unwrap_or(d.size),
            offset: vec3_of(value.field("offset")).unwrap_or(d.offset),
            surface: str_of(value.field("surface")).unwrap_or("").to_string(),
            sensor: bool_of(value.field("sensor")).unwrap_or(false),
        })
    }
}

/// What kind of light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LightKind {
    /// Like the sun: parallel rays along the actor's forward (−Z).
    Directional,
    Point,
    /// A cone along the actor's forward (−Z).
    Spot,
}

impl LightKind {
    pub fn variant(self) -> &'static str {
        match self {
            LightKind::Directional => "Directional",
            LightKind::Point => "Point",
            LightKind::Spot => "Spot",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.to_lowercase().as_str() {
            "directional" => Some(LightKind::Directional),
            "point" => Some(LightKind::Point),
            "spot" => Some(LightKind::Spot),
            _ => None,
        }
    }
}

/// A light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    /// Linear RGB.
    pub color: [f64; 3],
    /// Lux for a directional light; candela for point and spot lights.
    pub intensity: f64,
    /// Metres the light reaches (point and spot).
    pub range: f64,
    /// Full cone angle in degrees (spot).
    pub cone_deg: f64,
    pub shadows: bool,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            kind: LightKind::Point,
            color: [1.0, 0.95, 0.85],
            intensity: 800.0,
            range: 10.0,
            cone_deg: 45.0,
            shadows: false,
        }
    }
}

impl Light {
    pub fn sun() -> Self {
        Self {
            kind: LightKind::Directional,
            color: [1.0, 0.98, 0.95],
            intensity: 20_000.0,
            range: 0.0,
            cone_deg: 0.0,
            shadows: true,
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            LIGHT,
            vec![
                ("kind", unit_enum(self.kind.variant())),
                ("color", vec3v(self.color)),
                ("intensity", Value::F64(self.intensity)),
                ("range", Value::F64(self.range)),
                ("cone", Value::F64(self.cone_deg)),
                ("shadows", Value::Bool(self.shadows)),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let d = Self::default();
        Some(Self {
            kind: LightKind::parse(&choice_of(value.field("kind"))?)?,
            color: vec3_of(value.field("color")).unwrap_or(d.color),
            intensity: f64_of(value.field("intensity")).unwrap_or(d.intensity),
            range: f64_of(value.field("range")).unwrap_or(d.range),
            cone_deg: f64_of(value.field("cone")).unwrap_or(d.cone_deg),
            shadows: bool_of(value.field("shadows")).unwrap_or(d.shadows),
        })
    }
}

/// Free-form tags for search (`tag:`) and game rules.
pub fn tags_value(tags: &[&str]) -> Value {
    structv(
        TAGS,
        vec![(
            "tags",
            Value::List(tags.iter().map(|t| Value::Str(t.to_string())).collect()),
        )],
    )
}

/// The tags in a `Tags` component.
pub fn tags_of(value: &Value) -> Vec<String> {
    match value.field("tags") {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|v| match v {
                Value::Str(t) => Some(t.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A named point, such as a spawn or a checkpoint.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    /// What the point is for: `spawn`, `checkpoint`. The game decides what kinds mean.
    pub kind: String,
    /// How big the editor draws it, in metres.
    pub radius: f64,
}

impl Default for Marker {
    fn default() -> Self {
        Self {
            kind: "spawn".into(),
            radius: 0.5,
        }
    }
}

impl Marker {
    pub fn new(kind: &str) -> Self {
        Self {
            kind: kind.into(),
            ..Self::default()
        }
    }

    pub fn to_value(&self) -> Value {
        structv(
            MARKER,
            vec![
                ("kind", Value::Str(self.kind.clone())),
                ("radius", Value::F64(self.radius)),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            kind: str_of(value.field("kind"))?.to_string(),
            radius: f64_of(value.field("radius")).unwrap_or(0.5),
        })
    }
}

fn builtins() -> Vec<ComponentType> {
    let metres = Some("m");
    let schema = |name: &str, fields: Vec<FieldSchema>| {
        FieldSchema::new(name, name, FieldKind::Struct(fields))
    };
    vec![
        ComponentType {
            name: TRANSFORM.into(),
            label: "Transform".into(),
            help: "Where the actor is, relative to its parent.".into(),
            default: Transform::default().to_value(),
            schema: schema(
                TRANSFORM,
                vec![
                    FieldSchema::new("position", "Position", vec3_kind(metres)),
                    FieldSchema::new("rotation", "Rotation", vec3_kind(Some("°")))
                        .help("Degrees about X, Y and Z, applied as yaw, pitch, then roll."),
                    FieldSchema::new("scale", "Scale", vec3_kind(None)),
                ],
            ),
        },
        ComponentType {
            name: STATIC_MESH.into(),
            label: "Static mesh".into(),
            help: "What the actor draws: a primitive of a set size, or a mesh file at its authored size.".into(),
            default: StaticMesh::default().to_value(),
            schema: schema(
                STATIC_MESH,
                vec![
                    FieldSchema::new(
                        "shape",
                        "Shape",
                        FieldKind::Choice(options(&[
                            ("Box", "Box"),
                            ("Capsule", "Capsule"),
                            ("Cylinder", "Cylinder"),
                            ("Plane", "Plane"),
                            ("Sphere", "Sphere"),
                            ("Asset", "Mesh file"),
                        ])),
                    ),
                    FieldSchema::new("size", "Size", vec3_kind(metres))
                        .help("Width, height and depth of a primitive. A mesh file keeps its own size."),
                    FieldSchema::new("asset", "Mesh file", FieldKind::Text { multiline: false }),
                ],
            ),
        },
        ComponentType {
            name: MATERIAL_TINT.into(),
            label: "Material tint".into(),
            help: "The default material's colour and finish.".into(),
            default: MaterialTint::default().to_value(),
            schema: schema(
                MATERIAL_TINT,
                vec![
                    FieldSchema::new("color", "Colour", FieldKind::Color { alpha: false }),
                    FieldSchema::new("roughness", "Roughness", float(Some(0.0), Some(1.0), None)),
                    FieldSchema::new("metallic", "Metallic", float(Some(0.0), Some(1.0), None)),
                    FieldSchema::new("emissive", "Glow", FieldKind::Color { alpha: false }),
                ],
            ),
        },
        ComponentType {
            name: COLLIDER.into(),
            label: "Collider".into(),
            help: "A collision shape with a surface tag. Placement and drop to floor land on colliders.".into(),
            default: Collider::default().to_value(),
            schema: schema(
                COLLIDER,
                vec![
                    FieldSchema::new(
                        "shape",
                        "Shape",
                        FieldKind::Choice(options(&[
                            ("Box", "Box"),
                            ("Sphere", "Sphere"),
                            ("Capsule", "Capsule"),
                            ("Cylinder", "Cylinder"),
                        ])),
                    ),
                    FieldSchema::new("size", "Size", vec3_kind(metres)),
                    FieldSchema::new("offset", "Offset", vec3_kind(metres)),
                    FieldSchema::new("surface", "Surface", FieldKind::Text { multiline: false })
                        .help("What the surface is, such as concrete or water. The game reads it."),
                    FieldSchema::new("sensor", "Trigger only", FieldKind::Bool),
                ],
            ),
        },
        ComponentType {
            name: LIGHT.into(),
            label: "Light".into(),
            help: "A directional, point or spot light.".into(),
            default: Light::default().to_value(),
            schema: schema(
                LIGHT,
                vec![
                    FieldSchema::new(
                        "kind",
                        "Kind",
                        FieldKind::Choice(options(&[
                            ("Directional", "Directional"),
                            ("Point", "Point"),
                            ("Spot", "Spot"),
                        ])),
                    ),
                    FieldSchema::new("color", "Colour", FieldKind::Color { alpha: false }),
                    FieldSchema::new("intensity", "Intensity", float(Some(0.0), None, None))
                        .help("Lux for a directional light, candela for point and spot lights."),
                    FieldSchema::new("range", "Range", float(Some(0.0), None, metres)),
                    FieldSchema::new("cone", "Cone", float(Some(1.0), Some(179.0), Some("°"))),
                    FieldSchema::new("shadows", "Shadows", FieldKind::Bool),
                ],
            ),
        },
        ComponentType {
            name: TAGS.into(),
            label: "Tags".into(),
            help: "Words to find the actor by (tag:) and for game rules.".into(),
            default: tags_value(&[]),
            schema: schema(
                TAGS,
                vec![FieldSchema::new(
                    "tags",
                    "Tags",
                    FieldKind::List(Box::new(FieldSchema::new(
                        "tag",
                        "Tag",
                        FieldKind::Text { multiline: false },
                    ))),
                )],
            ),
        },
        ComponentType {
            name: MARKER.into(),
            label: "Marker".into(),
            help: "A named point, such as a spawn or a checkpoint.".into(),
            default: Marker::default().to_value(),
            schema: schema(
                MARKER,
                vec![
                    FieldSchema::new("kind", "Kind", FieldKind::Text { multiline: false })
                        .help("What the point is for, such as spawn or checkpoint."),
                    FieldSchema::new("radius", "Radius", float(Some(0.0), None, metres)),
                ],
            ),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_round_trip_through_values() {
        let t = Transform {
            position: [1.0, 2.0, 3.0],
            rotation_deg: [0.0, 90.0, 0.0],
            scale: [1.0, 2.0, 1.0],
        };
        assert_eq!(Transform::from_value(&t.to_value()), Some(t));
        let m = StaticMesh::primitive(MeshShape::Capsule, [0.5, 1.8, 0.5]);
        assert_eq!(StaticMesh::from_value(&m.to_value()), Some(m));
        let c = Collider::boxed([2.0, 0.2, 2.0], "concrete");
        assert_eq!(Collider::from_value(&c.to_value()), Some(c));
        let l = Light::sun();
        assert_eq!(Light::from_value(&l.to_value()), Some(l));
        assert_eq!(tags_of(&tags_value(&["a", "b"])), vec!["a", "b"]);
        let registry = ComponentRegistry::with_builtins();
        assert_eq!(registry.names().count(), 7);
        // A whole number where the type has a float reads back as a float.
        let loose = structv(
            TRANSFORM,
            vec![("position", Value::List(vec![Value::I64(1); 3]))],
        );
        let fixed = registry.conform(TRANSFORM, loose);
        assert_eq!(vec3_of(fixed.field("position")), Some([1.0; 3]));
        assert!(matches!(
            fixed.field("position"),
            Some(Value::List(items)) if matches!(items[0], Value::F64(_))
        ));
    }

    #[test]
    fn moves_keep_the_written_angles() {
        let t = Transform {
            position: [0.0; 3],
            rotation_deg: [0.0, 180.0, 0.0],
            scale: [1.0; 3],
        };
        let mut xf = t.xform();
        xf.position = Vec3d::new(5.0, 0.0, 0.0);
        let moved = Transform::from_xform(&xf, Some(&t));
        assert_eq!(moved.rotation_deg, [0.0, 180.0, 0.0]);
        let turned = Transform::from_xform(
            &Xform {
                rotation: Quatd::from_euler_deg([0.0, 90.0, 0.0]),
                ..xf
            },
            Some(&t),
        );
        assert_eq!(turned.rotation_deg, [0.0, 90.0, 0.0]);
    }
}
