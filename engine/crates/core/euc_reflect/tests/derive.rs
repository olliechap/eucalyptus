//! `#[derive(Reflect)]` over every shape it takes.

use euc_reflect::{
    from_binary, to_binary, Attr, EditorHint, FromReflect, Reflect, TypeKind, Value,
};

fn round_trip<T: FromReflect + PartialEq + std::fmt::Debug>(value: T) {
    let back = T::from_value(&from_binary(&to_binary(&value.to_value())).unwrap()).unwrap();
    assert_eq!(back, value);
}

#[derive(Debug, PartialEq, Reflect)]
#[reflect(attr(save))]
struct Health {
    #[reflect(attr(range = "0..=1000"), attr(unit = "hp"))]
    current: u32,
    #[reflect(skip)]
    cached: f32,
    /// Hit points back per second,
    /// while out of combat.
    #[reflect(default)]
    regen: f32,
    #[reflect(rename = "max")]
    maximum: u32,
}

#[derive(Debug, PartialEq, Reflect)]
struct Pair(i32, String);

#[derive(Debug, PartialEq, Reflect)]
struct Marker;

#[derive(Debug, PartialEq, Reflect)]
enum Shape {
    Empty,
    Circle(f32),
    Rect {
        w: f32,
        h: f32,
    },
    #[reflect(rename = "Tagged")]
    Labelled(String, #[reflect(skip)] u8),
}

#[derive(Debug, PartialEq, Reflect)]
struct Wrapper<T> {
    inner: T,
    items: Vec<T>,
    spare: Option<T>,
}

fn health() -> Health {
    Health {
        current: 640,
        cached: 0.0,
        regen: 1.5,
        maximum: 1000,
    }
}

#[test]
fn named_struct_round_trip() {
    round_trip(health());
}

#[test]
fn tuple_and_unit_struct_round_trip() {
    round_trip(Pair(-4, "north".into()));
    round_trip(Marker);
    assert_eq!(
        Pair(1, "a".into()).to_value().field("1"),
        Some(&Value::Str("a".into()))
    );
}

#[test]
fn enum_round_trip() {
    for shape in [
        Shape::Empty,
        Shape::Circle(2.0),
        Shape::Rect { w: 3.0, h: 4.0 },
        Shape::Labelled("door".into(), 0),
    ] {
        round_trip(shape);
    }
    assert_eq!(
        Shape::Empty.to_value(),
        Value::Enum {
            variant: "Empty".into(),
            payload: Box::new(Value::Unit)
        }
    );
    let wrong = Value::Enum {
        variant: "Hexagon".into(),
        payload: Box::new(Value::Unit),
    };
    assert!(Shape::from_value(&wrong).is_err());
}

#[test]
fn skip_uses_default() {
    let mut value = health();
    value.cached = 99.0;
    let reflected = value.to_value();
    assert_eq!(reflected.field("cached"), None);
    assert_eq!(Health::from_value(&reflected).unwrap().cached, 0.0);
    let Value::Enum { payload, .. } = Shape::Labelled("x".into(), 7).to_value() else {
        panic!("an enum");
    };
    assert_eq!(payload.field("1"), None);
}

#[test]
fn default_fills_missing() {
    let Value::Struct { name, fields } = health().to_value() else {
        panic!("a struct");
    };
    let without = |key: &str| Value::Struct {
        name: name.clone(),
        fields: fields.iter().filter(|(f, _)| f != key).cloned().collect(),
    };
    assert_eq!(Health::from_value(&without("regen")).unwrap().regen, 0.0);
    assert!(matches!(
        Health::from_value(&without("current")),
        Err(euc_reflect::ReflectError::Missing { name }) if name == "current"
    ));
}

#[test]
fn rename_changes_value_name() {
    let value = health().to_value();
    assert_eq!(value.field("max"), Some(&Value::I64(1000)));
    assert_eq!(value.field("maximum"), None);
    let Value::Enum { variant, .. } = Shape::Labelled("x".into(), 0).to_value() else {
        panic!("an enum");
    };
    assert_eq!(variant, "Tagged");
}

#[test]
fn type_info_lists_fields_and_attrs() {
    let info = Health::type_info();
    assert_eq!(info.name, "Health");
    assert_eq!(info.kind, TypeKind::Struct);
    assert_eq!(
        info.attrs,
        &[Attr {
            key: "save",
            value: None
        }]
    );
    let docs: Vec<&str> = info.fields.iter().map(|f| f.doc).collect();
    assert_eq!(
        docs,
        ["", "Hit points back per second, while out of combat.", ""],
        "doc comments, lines joined"
    );
    let names: Vec<&str> = info.fields.iter().map(|f| f.name).collect();
    assert_eq!(
        names,
        ["current", "regen", "max"],
        "skipped fields are not listed"
    );
    let current = info.field("current").unwrap();
    assert_eq!(current.type_name, "u32");
    assert_eq!(current.attr("range"), Some(Some("0..=1000")));
    assert_eq!(current.attr("unit"), Some(Some("hp")));
    assert_eq!(current.attr("missing"), None);

    assert_eq!(Pair::type_info().kind, TypeKind::TupleStruct);
    let shape = Shape::type_info();
    assert_eq!(shape.kind, TypeKind::Enum);
    let variants: Vec<(&str, usize)> = shape
        .variants
        .iter()
        .map(|v| (v.name, v.fields.len()))
        .collect();
    assert_eq!(
        variants,
        [("Empty", 0), ("Circle", 1), ("Rect", 2), ("Tagged", 1)]
    );
}

#[test]
fn generic_struct_round_trip() {
    round_trip(Wrapper {
        inner: 3u32,
        items: vec![1, 2],
        spare: None,
    });
    round_trip(Wrapper {
        inner: Pair(1, "b".into()),
        items: vec![],
        spare: Some(Pair(2, "c".into())),
    });
    let info = Wrapper::<u32>::type_info();
    assert_eq!(info.field("items").unwrap().type_name, "Vec<T>");
}

#[derive(Debug, PartialEq, Reflect)]
struct Light {
    #[reflect(hint(range(min = 0, max = 100_000), step = 50, unit = "lm"))]
    lumens: f32,
    #[reflect(hint(range(min = -90, max = 90.5), tooltip = "Tilt from level"))]
    pitch: f32,
    #[reflect(hint(hidden, read_only))]
    baked_id: u32,
    plain: bool,
    #[reflect(hint(range(min = 0)))]
    reach: f64,
}

#[test]
fn hints_parsed_from_attributes() {
    let info = Light::type_info();
    let hints = |name: &str| -> Vec<EditorHint> { info.field(name).unwrap().hints().collect() };
    assert_eq!(
        hints("lumens"),
        [
            EditorHint::Range {
                min: 0.0,
                max: 100_000.0
            },
            EditorHint::Step(50.0),
            EditorHint::Unit("lm"),
        ]
    );
    assert_eq!(
        hints("pitch"),
        [
            EditorHint::Range {
                min: -90.0,
                max: 90.5
            },
            EditorHint::Tooltip("Tilt from level"),
        ]
    );
    assert_eq!(
        hints("baked_id"),
        [EditorHint::Hidden, EditorHint::ReadOnly]
    );
    assert!(hints("plain").is_empty());
    assert_eq!(
        hints("reach"),
        [EditorHint::Range {
            min: 0.0,
            max: f64::INFINITY
        }]
    );
}

#[test]
fn json_schema_has_minimum_and_maximum() {
    let schema = Light::type_info().json_schema();
    assert_eq!(schema["title"], "Light");
    let lumens = &schema["properties"]["lumens"];
    assert_eq!(lumens["type"], "number");
    assert_eq!(lumens["minimum"], 0.0);
    assert_eq!(lumens["maximum"], 100_000.0);
    assert_eq!(schema["properties"]["pitch"]["minimum"], -90.0);
    assert_eq!(
        schema["properties"]["pitch"]["description"],
        "Tilt from level"
    );
    assert_eq!(schema["properties"]["baked_id"]["type"], "integer");
    assert_eq!(schema["properties"]["baked_id"]["readOnly"], true);
    assert!(schema["properties"]["plain"].get("minimum").is_none());
    assert_eq!(schema["properties"]["reach"]["minimum"], 0.0);
    assert!(schema["properties"]["reach"].get("maximum").is_none());
}

#[derive(Debug, PartialEq, Reflect)]
struct Placed {
    #[reflect(hint(unit = "m"))]
    position: [f64; 3],
    tint: [f32; 4],
}

#[test]
fn array_fields_derive_and_name_their_length() {
    round_trip(Placed {
        position: [1.0, 2.0, 3.0],
        tint: [1.0, 0.5, 0.25, 1.0],
    });
    let info = Placed::type_info();
    assert_eq!(info.field("position").unwrap().type_name, "[f64;3]");
    assert_eq!(info.field("tint").unwrap().type_name, "[f32;4]");
}

/// The narrow signed integers (VOX-08b) are `Value::I32`s, read back from either integer value
/// in range and refused out of it.
#[test]
fn narrow_signed_integers_round_trip() {
    for v in [i16::MIN, -1, 0, 7, i16::MAX] {
        round_trip(v);
        assert_eq!(v.to_value(), Value::I32(i32::from(v)));
    }
    for v in [i8::MIN, 0, i8::MAX] {
        round_trip(v);
    }
    assert_eq!(i16::from_value(&Value::I64(-300)).unwrap(), -300);
    assert!(i16::from_value(&Value::I32(40_000)).is_err());
    assert!(i8::from_value(&Value::I64(128)).is_err());
    assert!(i16::from_value(&Value::Bool(true)).is_err());
    assert_eq!(<i16 as Reflect>::type_info().kind, TypeKind::Primitive);
}
