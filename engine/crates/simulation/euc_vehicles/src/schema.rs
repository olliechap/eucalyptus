//! The schema export: every type a [`VehicleDesc`] is made of, for editors, agents and the
//! asset pipeline (vehicles spec, Task slicing step 1).

use euc_reflect::{EditorHint, FieldInfo, Reflect, TypeInfo, TypeKind, TypeRegistry};
use serde_json::{json, Map, Value as Json};

use crate::{
    AeroDesc, AssistDesc, AssistMask, AxleDesc, BoxSlot, BumpStopDamageDesc, BuoyancyPoint,
    ChassisDesc, ControlAxis, CurvePoint, DamageComponentDesc, DamageDesc, DamagePart, DiffDesc,
    DiffKind, DiffLocation, EngineDesc, Fidelity, GearRequest, GearboxDesc, HullDesc, LeanDesc,
    LodDesc, MagicFormulaParams, PursuitGoal, PursuitTuning, RotorDesc, SeatDesc, SeatRole,
    SurfaceGrip, SuspensionDesc, TyreModelKind, TyreParams, Vehicle, VehicleClass, VehicleDesc,
    VehicleInput, WheelDesc, WingSurfaceDesc,
};

/// The version of the schema document [`schema_json`] writes: its own layout, not the
/// description's.
pub const SCHEMA_FORMAT: u32 = 1;

/// How many reflected types this crate declares: what [`register_types`] adds.
pub const SCHEMA_TYPES: usize = 39;

/// Registers every reflected type of this crate, so tools can find them by path.
pub fn register_types(registry: &mut TypeRegistry) {
    registry.register::<VehicleDesc>();
    registry.register::<VehicleClass>();
    registry.register::<ChassisDesc>();
    registry.register::<AxleDesc>();
    registry.register::<WheelDesc>();
    registry.register::<SuspensionDesc>();
    registry.register::<TyreParams>();
    registry.register::<MagicFormulaParams>();
    registry.register::<EngineDesc>();
    registry.register::<GearboxDesc>();
    registry.register::<DiffDesc>();
    registry.register::<DiffKind>();
    registry.register::<DiffLocation>();
    registry.register::<AeroDesc>();
    registry.register::<CurvePoint>();
    registry.register::<HullDesc>();
    registry.register::<BuoyancyPoint>();
    registry.register::<RotorDesc>();
    registry.register::<WingSurfaceDesc>();
    registry.register::<ControlAxis>();
    registry.register::<AssistDesc>();
    registry.register::<LeanDesc>();
    registry.register::<DamageDesc>();
    registry.register::<BumpStopDamageDesc>();
    registry.register::<DamageComponentDesc>();
    registry.register::<DamagePart>();
    registry.register::<SeatDesc>();
    registry.register::<SeatRole>();
    registry.register::<LodDesc>();
    registry.register::<Vehicle>();
    registry.register::<VehicleInput>();
    registry.register::<GearRequest>();
    registry.register::<AssistMask>();
    registry.register::<Fidelity>();
    registry.register::<SurfaceGrip>();
    registry.register::<TyreModelKind>();
    registry.register::<PursuitGoal>();
    registry.register::<BoxSlot>();
    registry.register::<PursuitTuning>();
}

fn field_json(field: &FieldInfo) -> Json {
    let mut out = Map::new();
    out.insert("name".into(), field.name.into());
    out.insert("type".into(), field.type_name.into());
    if !field.doc.is_empty() {
        out.insert("doc".into(), field.doc.into());
    }
    if field.optional {
        out.insert("optional".into(), true.into());
    }
    for hint in field.hints() {
        match hint {
            EditorHint::Range { min, max } => {
                if min.is_finite() {
                    out.insert("min".into(), min.into());
                }
                if max.is_finite() {
                    out.insert("max".into(), max.into());
                }
            }
            EditorHint::Step(step) => {
                out.insert("step".into(), step.into());
            }
            EditorHint::Unit(unit) => {
                out.insert("unit".into(), unit.into());
            }
            EditorHint::Tooltip(text) => {
                out.insert("tooltip".into(), text.into());
            }
            EditorHint::Hidden => {
                out.insert("hidden".into(), true.into());
            }
            EditorHint::ReadOnly => {
                out.insert("read_only".into(), true.into());
            }
        }
    }
    Json::Object(out)
}

fn type_json(info: &TypeInfo) -> Json {
    let fields = |fields: &[FieldInfo]| -> Vec<Json> { fields.iter().map(field_json).collect() };
    match info.kind {
        TypeKind::Enum => json!({
            "name": info.name,
            "kind": "enum",
            "variants": info
                .variants
                .iter()
                .map(|variant| json!({ "name": variant.name, "fields": fields(variant.fields) }))
                .collect::<Vec<_>>(),
        }),
        _ => json!({
            "name": info.name,
            "kind": "struct",
            "fields": fields(info.fields),
        }),
    }
}

/// The schema of every reflected type of this crate as one JSON document: the root type's
/// path, and each type by path with its fields (name, type as written, doc, unit and range) or
/// its variants. The document depends only on the types: the same build writes the same text.
///
/// `schema/vehicles.schema.json` in this crate is this document, checked in; a test compares
/// them, so a change to the description's shape shows up in review as a change to that file.
pub fn schema_json() -> Json {
    let mut registry = TypeRegistry::new();
    register_types(&mut registry);
    let types: Map<String, Json> = registry
        .iter()
        .map(|info| (info.path.to_string(), type_json(info)))
        .collect();
    json!({
        "format": SCHEMA_FORMAT,
        "root": VehicleDesc::type_info().path,
        "types": types,
    })
}
