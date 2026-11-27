//! Replication attributes (REFL-04): `#[net(...)]` on a field reaches `FieldInfo` as opaque
//! attrs keyed `net.<key>`, with canonical text values, for transport and replication to read.
//! Reflection does not interpret them. (`#[replicated]` on types is declared by replication's
//! own derive, so its end-to-end test lives there; the macro crate unit-tests the reading.)

use euc_reflect::{from_binary, to_binary, Attr, FromReflect, Reflect, Value};

fn attr(key: &'static str, value: Option<&'static str>) -> Attr {
    Attr { key, value }
}

#[derive(Debug, PartialEq, Reflect)]
struct Pawn {
    #[net(range = 0..=200)]
    health: u16,
    #[net(range = -512.0..=512.0, precision = 0.01)]
    x: f32,
    #[reflect(attr(unit = "hp"))]
    #[net(bits = 10, delta)]
    #[reflect(attr(save))]
    armour: u16,
    #[net(label = "pawn state")]
    state: u8,
    regen: f32,
}

#[test]
fn net_attrs_reach_field_info() {
    let info = Pawn::type_info();
    let field = |name| info.field(name).unwrap().attrs;
    assert_eq!(field("health"), &[attr("net.range", Some("0..=200"))]);
    assert_eq!(
        field("x"),
        &[
            attr("net.range", Some("-512.0..=512.0")),
            attr("net.precision", Some("0.01")),
        ]
    );
    // One pass in source order: reflect's own attrs keep their place around `#[net]`.
    assert_eq!(
        field("armour"),
        &[
            attr("unit", Some("hp")),
            attr("net.bits", Some("10")),
            attr("net.delta", None),
            attr("save", None),
        ]
    );
    assert_eq!(field("state"), &[attr("net.label", Some("pawn state"))]);
    assert!(field("regen").is_empty());
    assert!(info.attrs.is_empty(), "no type-level attrs");
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Canonical {
    #[net(range = 0 ..= 200)]
    a: u8,
    #[net(bits = 200u16)]
    b: u8,
    #[net(bits = 1_000)]
    c: u8,
    #[net(bits = 0x10)]
    d: u8,
    #[net(range = -1.0f32..=1.0)]
    e: u8,
    #[net(range = ..=10)]
    f: u8,
    #[net(range = 5..)]
    g: u8,
    #[net(profile = a::b)]
    h: u8,
    #[net(on = true)]
    i: u8,
}

#[test]
fn values_are_canonical() {
    let info = Canonical::type_info();
    let values: Vec<(&str, Option<&str>)> = info
        .fields
        .iter()
        .map(|f| (f.attrs[0].key, f.attrs[0].value))
        .collect();
    assert_eq!(
        values,
        [
            ("net.range", Some("0..=200")),
            ("net.bits", Some("200")),
            ("net.bits", Some("1000")),
            ("net.bits", Some("16")),
            ("net.range", Some("-1.0..=1.0")),
            ("net.range", Some("..=10")),
            ("net.range", Some("5..")),
            ("net.profile", Some("a::b")),
            ("net.on", Some("true")),
        ]
    );
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Tight {
    #[net(range = 0..=1000, bits = 16, profile = "pawn")]
    a: u16,
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Loose {
    #[net( range = 0 ..= 1_000 ,bits=0x10u8 , profile = pawn )]
    a: u16,
}

#[test]
fn whitespace_does_not_change_attrs() {
    assert_eq!(
        Tight::type_info().fields[0].attrs,
        Loose::type_info().fields[0].attrs
    );
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Position(#[net(precision = 0.01)] f32, f32);

#[derive(Reflect)]
#[allow(dead_code)]
enum Move {
    Idle,
    Walk {
        #[net(range = 0.0..=8.0)]
        speed: f32,
    },
    Turn(#[net(bits = 9)] i32),
}

#[test]
fn net_on_tuple_and_variant_fields() {
    let position = Position::type_info();
    assert_eq!(
        position.field("0").unwrap().attrs,
        &[attr("net.precision", Some("0.01"))]
    );
    assert!(position.field("1").unwrap().attrs.is_empty());
    let moves = Move::type_info();
    let walk = moves.variants.iter().find(|v| v.name == "Walk").unwrap();
    assert_eq!(
        walk.fields[0].attrs,
        &[attr("net.range", Some("0.0..=8.0"))]
    );
    let turn = moves.variants.iter().find(|v| v.name == "Turn").unwrap();
    assert_eq!(turn.fields[0].attrs, &[attr("net.bits", Some("9"))]);
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Unknown {
    #[net(anything = 1, whatever)]
    a: u8,
}

#[test]
fn reflection_stays_ignorant() {
    assert_eq!(
        Unknown::type_info().fields[0].attrs,
        &[attr("net.anything", Some("1")), attr("net.whatever", None)]
    );
}

#[derive(Reflect)]
#[allow(dead_code)]
struct Ranges {
    #[net(range = 0..=10)]
    only_net: u8,
    #[net(range = 0..=10)]
    #[reflect(attr(range = "0..=100"))]
    both: u8,
}

#[test]
fn no_key_collision() {
    let info = Ranges::type_info();
    let only_net = info.field("only_net").unwrap();
    assert_eq!(only_net.attr("range"), None);
    assert_eq!(only_net.attr("net.range"), Some(Some("0..=10")));
    let both = info.field("both").unwrap();
    assert_eq!(both.attr("range"), Some(Some("0..=100")));
    assert_eq!(both.attr("net.range"), Some(Some("0..=10")));
}

/// `Pawn` without its `#[net]` attributes.
#[derive(Debug, PartialEq, Reflect)]
struct PlainPawn {
    health: u16,
    x: f32,
    #[reflect(attr(unit = "hp"))]
    #[reflect(attr(save))]
    armour: u16,
    state: u8,
    regen: f32,
}

#[test]
fn value_shape_unchanged() {
    let pawn = Pawn {
        health: 150,
        x: -3.5,
        armour: 40,
        state: 2,
        regen: 0.25,
    };
    let plain = PlainPawn {
        health: 150,
        x: -3.5,
        armour: 40,
        state: 2,
        regen: 0.25,
    };
    let fields = |value: Value| match value {
        Value::Struct { fields, .. } => fields,
        other => panic!("not a struct: {other:?}"),
    };
    assert_eq!(fields(pawn.to_value()), fields(plain.to_value()));
    assert_eq!(Pawn::from_value(&pawn.to_value()).unwrap(), pawn);
    let bytes = to_binary(&pawn.to_value());
    // The same bytes as the plain type's fields under `Pawn`'s name.
    let plain_as_pawn = Value::Struct {
        name: "Pawn".into(),
        fields: fields(plain.to_value()),
    };
    assert_eq!(bytes, to_binary(&plain_as_pawn));
    assert_eq!(
        Pawn::from_value(&from_binary(&bytes).unwrap()).unwrap(),
        pawn
    );
    // The whole schema but the title, which names the type.
    let schema = |info: &euc_reflect::TypeInfo| {
        let mut schema = info.json_schema();
        schema.as_object_mut().unwrap().remove("title");
        schema
    };
    assert_eq!(schema(Pawn::type_info()), schema(PlainPawn::type_info()));
}
