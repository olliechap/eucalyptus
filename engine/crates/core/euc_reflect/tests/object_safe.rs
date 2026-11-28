//! `Reflect` is object safe (REFL-11): a `&dyn Reflect` of a live value reports its `TypeInfo`
//! and `Value`, and downcasts back to the concrete type.

use euc_reflect::{to_binary, FromReflect, Reflect, TypeKind, Value};

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Health {
    current: f32,
    max: f32,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
enum Shape {
    Point,
    Circle { radius: f32 },
}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Holder<T> {
    item: T,
}

/// What a tool sees of a value it holds only as `&dyn Reflect`.
fn describe(value: &dyn Reflect) -> (&'static str, TypeKind, Value) {
    (
        value.type_name(),
        value.reflect_type().kind,
        value.to_value(),
    )
}

#[test]
fn a_derived_struct_behind_dyn_reports_its_type_and_value() {
    let health = Health {
        current: 7.0,
        max: 10.0,
    };
    let reflected: &dyn Reflect = &health;
    let (name, kind, value) = describe(reflected);
    assert_eq!(name, "Health");
    assert_eq!(kind, TypeKind::Struct);
    assert!(std::ptr::eq(reflected.reflect_type(), Health::type_info()));
    assert_eq!(value, health.to_value());
    assert_eq!(value.field("max"), Some(&Value::F32(10.0)));

    assert!(reflected.is::<Health>());
    assert!(!reflected.is::<Shape>());
    assert_eq!(reflected.downcast_ref::<Health>(), Some(&health));
    assert_eq!(reflected.downcast_ref::<f32>(), None);
}

#[test]
fn a_derived_enum_behind_dyn_reports_its_type_and_value() {
    let shape = Shape::Circle { radius: 2.5 };
    let reflected: &dyn Reflect = &shape;
    let (name, kind, value) = describe(reflected);
    assert_eq!(name, "Shape");
    assert_eq!(kind, TypeKind::Enum);
    assert_eq!(
        reflected
            .reflect_type()
            .variants
            .iter()
            .map(|v| v.name)
            .collect::<Vec<_>>(),
        ["Point", "Circle"]
    );
    assert_eq!(Shape::from_value(&value).unwrap(), shape);
    assert_eq!(reflected.downcast_ref::<Shape>(), Some(&shape));
}

#[test]
fn a_primitive_and_a_container_behind_dyn_report_their_type_and_value() {
    let gain = 0.5_f32;
    let (name, kind, value) = describe(&gain);
    assert_eq!(
        (name, kind, value),
        ("f32", TypeKind::Primitive, Value::F32(0.5))
    );
    assert_eq!((&gain as &dyn Reflect).downcast_ref::<f32>(), Some(&0.5));

    let ids: Vec<u16> = vec![3, 4];
    let reflected: &dyn Reflect = &ids;
    assert_eq!(reflected.reflect_type().kind, TypeKind::List);
    let element = reflected
        .reflect_type()
        .element_type()
        .expect("a list names its element");
    assert_eq!(element.name, "u16");
    assert_eq!(
        reflected.to_value(),
        Value::List(vec![Value::I64(3), Value::I64(4)])
    );
}

#[test]
fn a_value_downcasts_mutably_and_the_change_is_seen_through_dyn() {
    let mut health = Health {
        current: 1.0,
        max: 10.0,
    };
    let reflected: &mut dyn Reflect = &mut health;
    reflected.downcast_mut::<Health>().unwrap().current = 9.0;
    assert_eq!(
        reflected.to_value().field("current"),
        Some(&Value::F32(9.0))
    );
    assert!(reflected.downcast_mut::<Shape>().is_none());
    assert_eq!(health.current, 9.0);
}

#[test]
fn boxed_values_of_different_types_live_in_one_list() {
    let values: Vec<Box<dyn Reflect>> = vec![
        Box::new(Health {
            current: 1.0,
            max: 2.0,
        }),
        Box::new(Shape::Point),
        Box::new(7_i32),
        Box::new(Holder { item: true }),
        Box::new(String::from("door")),
    ];
    let names: Vec<_> = values.iter().map(|value| value.type_name()).collect();
    assert_eq!(names, ["Health", "Shape", "i32", "Holder", "String"]);
    assert_eq!(values[2].downcast_ref::<i32>(), Some(&7));
    assert_eq!(
        values[3].downcast_ref::<Holder<bool>>(),
        Some(&Holder { item: true })
    );
    // A tool can hand the value to anything that reads `Any`.
    assert!(values[1].as_any().is::<Shape>());
    // `Debug` of a `dyn Reflect` names the type and its value.
    assert_eq!(format!("{:?}", values[2]), "i32(I32(7))");
}

#[test]
fn bytes_through_dyn_are_the_bytes_of_the_concrete_value() {
    let health = Health {
        current: 3.0,
        max: 4.0,
    };
    let generic = |value: &dyn Reflect| to_binary(&value.to_value());
    assert_eq!(generic(&health), to_binary(&health.to_value()));
    // A generic caller turns its `T` into the object without knowing the type.
    fn erase<T: Reflect>(value: &T) -> &dyn Reflect {
        value.as_reflect()
    }
    assert_eq!(erase(&health).type_name(), "Health");
}

#[test]
fn reflected_values_cross_threads() {
    let value: Box<dyn Reflect> = Box::new(Shape::Circle { radius: 1.0 });
    let name = std::thread::spawn(move || value.type_name())
        .join()
        .unwrap();
    assert_eq!(name, "Shape");
}
