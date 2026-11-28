//! `Reflect` for the math value types (REFL-19).

use euc_math::{DVec3, Quat, Transform, Vec2, Vec3, Vec4, WorldPos};
use euc_reflect::{
    from_binary, patch, script_api, to_binary, CallFrame, FromReflect, Patch, Path, Reflect,
    ReflectError, TypeKind, TypeRegistry, Value,
};

/// Values with no short decimal form, so a lossy step would show.
fn transform() -> Transform {
    Transform {
        translation: Vec3::new(0.1, -2.7182817, 1.0e-7),
        rotation: Quat {
            x: 0.18257418,
            y: 0.36514837,
            z: 0.5477226,
            w: 0.73029673,
        },
        scale: Vec3::new(1.0 / 3.0, 3.0, f32::MIN_POSITIVE),
    }
}

fn round_trip<T: FromReflect + PartialEq + std::fmt::Debug>(value: T) {
    let reflected = value.as_value();
    assert_eq!(T::from_value(&reflected).unwrap(), value);
    let bytes = to_binary(&reflected);
    let decoded = from_binary(&bytes).unwrap();
    assert_eq!(decoded, reflected);
    assert_eq!(T::from_value(&decoded).unwrap(), value);
    // Reflected twice, the same bytes.
    assert_eq!(
        to_binary(&T::from_value(&decoded).unwrap().as_value()),
        bytes
    );
}

#[test]
fn each_math_type_round_trips_through_value() {
    round_trip(Vec2 { x: 0.1, y: -1.0e30 });
    round_trip(Vec3::new(0.1, 0.2, 0.3));
    round_trip(Vec4 {
        x: 0.1,
        y: 0.2,
        z: 0.3,
        w: -0.0,
    });
    round_trip(transform().rotation);
    round_trip(DVec3::new(0.1, 1.0 / 3.0, -1.0e300));
    round_trip(WorldPos(DVec3::new(123_456_789.123_456_78, -0.1, 1.0e-12)));
    round_trip(transform());

    let json = patch::to_json(&Vec3::new(1.0, 2.0, 3.0).as_value());
    assert_eq!(json, serde_json::json!({ "x": 1.0, "y": 2.0, "z": 3.0 }));
    let json = patch::to_json(&transform().rotation.as_value());
    let keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys.len(), 4);
    for key in ["x", "y", "z", "w"] {
        assert!(keys.iter().any(|k| k == key), "{key} in {json}");
    }
}

#[test]
fn math_types_have_stable_paths_and_fields() {
    fn check<T: Reflect>(path: &str, fields: &[(&str, &str)]) {
        let info = T::type_info();
        assert_eq!(info.path, path);
        assert_eq!(info.kind, TypeKind::Struct);
        assert_eq!(info.short_name(), path.rsplit("::").next().unwrap());
        let found: Vec<_> = info
            .fields
            .iter()
            .map(|f| (f.name, f.field_type().map(|t| t.path)))
            .collect();
        let want: Vec<_> = fields.iter().map(|(n, t)| (*n, Some(*t))).collect();
        assert_eq!(found, want, "{path}");
    }
    check::<Vec2>("euc_math::Vec2", &[("x", "f32"), ("y", "f32")]);
    check::<Vec3>(
        "euc_math::Vec3",
        &[("x", "f32"), ("y", "f32"), ("z", "f32")],
    );
    let xyzw = [("x", "f32"), ("y", "f32"), ("z", "f32"), ("w", "f32")];
    check::<Vec4>("euc_math::Vec4", &xyzw);
    check::<Quat>("euc_math::Quat", &xyzw);
    let d = [("x", "f64"), ("y", "f64"), ("z", "f64")];
    check::<DVec3>("euc_math::DVec3", &d);
    check::<WorldPos>("euc_math::WorldPos", &d);
    check::<Transform>(
        "euc_math::Transform",
        &[
            ("translation", "euc_math::Vec3"),
            ("rotation", "euc_math::Quat"),
            ("scale", "euc_math::Vec3"),
        ],
    );
}

#[test]
fn fields_are_read_and_written_by_path() {
    let mut t = transform();
    let path = Path::parse("/rotation/w").unwrap();
    assert_eq!(
        t.get_field(&path).unwrap().as_value(),
        Value::F32(0.73029673)
    );
    t.set_field(&Path::parse("/translation/y").unwrap(), &Value::F32(5.5))
        .unwrap();
    assert_eq!(t.translation.y, 5.5);
    t.set_field(&Path::parse("/scale").unwrap(), &Vec3::ONE.as_value())
        .unwrap();
    assert_eq!(t.scale, Vec3::ONE);

    let mut p = WorldPos(DVec3::new(1.0, 2.0, 3.0));
    p.set_field(&Path::parse("/y").unwrap(), &Value::F64(-0.1))
        .unwrap();
    assert_eq!(p.0.y, -0.1);
    assert!(p.get_field(&Path::parse("/w").unwrap()).is_err());
}

#[test]
fn a_patch_reaches_a_math_field() {
    let before = transform();
    let mut after = before;
    after.translation.x = 9.0;
    let patch = Patch::diff(&before.as_value(), &after.as_value());
    assert_eq!(patch.len(), 1);
    assert_eq!(
        patch.paths().next().unwrap(),
        &Path::parse("/translation/x").unwrap()
    );
    let mut live = before;
    live.apply_patch(&patch).unwrap();
    assert_eq!(live, after);
}

#[test]
fn a_wrong_shape_is_refused_naming_the_type() {
    let err = Vec3::from_value(&Value::F32(1.0)).unwrap_err();
    assert!(err.to_string().contains("Vec3"), "{err}");
    let missing = Value::Struct {
        name: "Vec3".into(),
        fields: vec![("x".into(), Value::F32(1.0)), ("y".into(), Value::F32(2.0))],
    };
    assert!(matches!(
        Vec3::from_value(&missing),
        Err(ReflectError::Missing { name }) if name == "z"
    ));
    // A value that does not fit writes nothing.
    let mut v = Vec3::new(1.0, 2.0, 3.0);
    assert!(v.set_value(&missing).is_err());
    assert_eq!(v, Vec3::new(1.0, 2.0, 3.0));
    let wrong = Value::Struct {
        name: "Quat".into(),
        fields: vec![
            ("x".into(), Value::F32(0.0)),
            ("y".into(), Value::F32(0.0)),
            ("z".into(), Value::F32(0.0)),
            ("w".into(), Value::I32(1)),
        ],
    };
    assert!(Quat::from_value(&wrong).is_err());
}

#[test]
fn world_pos_keeps_full_f64_precision() {
    // 17 significant digits, which f32 cannot hold.
    let p = WorldPos(DVec3::new(
        1_234_567.890_123_456_7,
        0.1 + 0.2,
        -9_007_199_254.740_993,
    ));
    let value = p.as_value();
    let Value::Struct { fields, .. } = &value else {
        panic!("{value:?}");
    };
    assert!(fields.iter().all(|(_, v)| matches!(v, Value::F64(_))));
    let back = WorldPos::from_value(&from_binary(&to_binary(&value)).unwrap()).unwrap();
    assert_eq!(back.0.x.to_bits(), p.0.x.to_bits());
    assert_eq!(back.0.y.to_bits(), p.0.y.to_bits());
    assert_eq!(back.0.z.to_bits(), p.0.z.to_bits());
}

#[test]
fn to_value_in_writes_over_any_value() {
    let t = transform();
    // Over a value of another shape, it is `to_value`.
    let mut out = Value::Str("old".into());
    t.to_value_in(&mut out);
    assert_eq!(out, t.as_value());
    // Over its own shape, the same result.
    let other = Transform::IDENTITY;
    other.to_value_in(&mut out);
    assert_eq!(out, other.as_value());
    let mut out = Value::Unit;
    WorldPos(DVec3::new(1.0, 2.0, 3.0)).to_value_in(&mut out);
    WorldPos(DVec3::new(4.0, 5.0, 6.0)).to_value_in(&mut out);
    assert_eq!(out, WorldPos(DVec3::new(4.0, 5.0, 6.0)).as_value());
}

#[test]
fn a_registry_resolves_math_types_by_short_name() {
    let mut registry = TypeRegistry::new();
    registry.register_nested::<Transform>();
    registry.register::<WorldPos>();
    assert_eq!(
        registry.resolve("Vec3").unwrap().path,
        "euc_math::Vec3",
        "registered through Transform"
    );
    assert_eq!(registry.resolve("Quat").unwrap().path, "euc_math::Quat");
    assert_eq!(
        registry.resolve("euc_math::WorldPos").unwrap().path,
        "euc_math::WorldPos"
    );
}

pub mod fixture {
    use euc_math::{Quat, Vec3};

    use super::script_api;

    /// Moves `at` along `dir` by `by`.
    #[script_api(call, path = "fixture::step")]
    pub fn step(at: Vec3, dir: &Vec3, by: f32) -> Vec3 {
        at + *dir * by
    }

    /// Turns `v` by `q`.
    #[script_api(call, path = "fixture::turn")]
    pub fn turn(q: Quat, v: Vec3) -> Vec3 {
        q.rotate(v)
    }

    #[script_api(call, path = "fixture::nothing")]
    pub fn nothing(_at: Vec3) {}
}

#[test]
fn a_vec3_function_is_called_through_values() {
    let info = euc_reflect::fn_info!(fixture::step);
    assert_eq!(
        info.params[0].param_type().path,
        "euc_math::Vec3",
        "the parameter's type is recorded"
    );
    let mut args = [
        Vec3::new(1.0, 2.0, 3.0).as_value(),
        Vec3::new(0.0, 1.0, 0.0).as_value(),
        Value::F32(2.0),
    ];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(Vec3::from_value(&out).unwrap(), Vec3::new(1.0, 4.0, 3.0));

    let info = euc_reflect::fn_info!(fixture::turn);
    let mut args = [
        Quat::IDENTITY.as_value(),
        Vec3::new(1.0, 0.0, 0.0).as_value(),
    ];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(Vec3::from_value(&out).unwrap(), Vec3::new(1.0, 0.0, 0.0));
}

#[test]
fn a_result_slot_receives_the_return() {
    let info = euc_reflect::fn_info!(fixture::step);
    let mut slot = Value::Unit;
    let mut args = [
        Vec3::new(1.0, 2.0, 3.0).as_value(),
        Vec3::new(1.0, 0.0, 0.0).as_value(),
        Value::F32(1.0),
    ];
    let out = info
        .call(&mut CallFrame::new(&mut args).with_result(&mut slot))
        .unwrap();
    assert_eq!(out, Value::Unit);
    assert_eq!(Vec3::from_value(&slot).unwrap(), Vec3::new(2.0, 2.0, 3.0));
    // Again into the same slot.
    let out = info
        .call(&mut CallFrame::new(&mut args).with_result(&mut slot))
        .unwrap();
    assert_eq!(out, Value::Unit);
    assert_eq!(Vec3::from_value(&slot).unwrap(), Vec3::new(2.0, 2.0, 3.0));
    // A `()` return sets the slot to `Unit`.
    let nothing = euc_reflect::fn_info!(fixture::nothing);
    let mut args = [Vec3::ZERO.as_value()];
    nothing
        .call(&mut CallFrame::new(&mut args).with_result(&mut slot))
        .unwrap();
    assert_eq!(slot, Value::Unit);
}
