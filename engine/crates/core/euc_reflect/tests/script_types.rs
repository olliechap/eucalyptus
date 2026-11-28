//! `#[script_api]` on types, resources and events (REFL-16), over generic fixtures.

use euc_reflect::{
    script_api, Attr, Deprecation, FromReflect, NameError, Reflect, ScriptType, ScriptTypeError,
    ScriptTypeId, ScriptTypeInfo, ScriptTypeKind, Stability, TypeKind, TypeRegistry, Value,
};

/// A level between two bounds.
///
/// Clamped by its owner.
#[script_api(stability = "stable", since = "0.4", attr(group = "meters"))]
#[derive(Reflect, Clone, Debug, PartialEq)]
pub struct Meter {
    pub value: f32,
    pub limit: f32,
}

/// The attribute below the derive.
#[derive(Reflect, Clone, Debug, PartialEq)]
#[script_api(stability = "stable", since = "0.4", attr(group = "meters"))]
pub struct MeterBelow {
    pub value: f32,
    pub limit: f32,
}

#[derive(Reflect, Clone, Debug, PartialEq)]
#[script_api(resource)]
#[reflect(path = "fixture::Clock")]
pub struct Clock {
    pub ticks: u32,
}

#[script_api(event, stability = "internal")]
#[derive(Reflect, Clone, Debug, PartialEq)]
pub enum Signal {
    Started,
    Stopped { code: i32 },
}

#[derive(Reflect, Clone, Debug, PartialEq)]
#[script_api(component)]
pub struct Tag(pub u32);

#[derive(Reflect, Clone, Debug, PartialEq)]
pub struct Inner {
    pub weight: f32,
}

#[derive(Reflect, Clone, Debug, PartialEq)]
#[script_api]
pub struct Holder {
    pub inner: Inner,
    pub extra: Option<Vec<Inner>>,
}

#[deprecated(since = "0.5.0", note = "use Meter")]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[script_api(since = "0.2")]
pub struct OldMeter {
    pub value: f32,
}

pub mod a {
    #[derive(euc_reflect::Reflect)]
    #[euc_reflect::script_api]
    pub struct Twin;
}

pub mod b {
    #[derive(euc_reflect::Reflect)]
    #[euc_reflect::script_api]
    pub struct Twin;
}

fn path_of<T: Reflect>() -> &'static str {
    T::type_info().path
}

#[test]
fn a_marked_type_is_listed_with_its_attrs() {
    let mut registry = TypeRegistry::new();
    let id = registry.register_script_type::<Meter>().unwrap();
    let info = registry.script_types().next().expect("listed");
    assert_eq!(info.path(), path_of::<Meter>());
    assert_eq!(info.id(), id);
    assert_eq!(info.kind, ScriptTypeKind::Value);
    assert_eq!(info.stability(), Stability::Stable);
    assert_eq!(info.since(), Some("0.4"));
    assert_eq!(
        info.attrs,
        &[
            Attr {
                key: "stability",
                value: Some("stable"),
            },
            Attr {
                key: "since",
                value: Some("0.4"),
            },
            Attr {
                key: "group",
                value: Some("meters"),
            },
        ]
    );
    assert_eq!(info.attr("group"), Some(Some("meters")));
    assert_eq!(info.reflected(), Meter::type_info());
    assert_eq!(info, Meter::SCRIPT_TYPE);
}

#[test]
fn the_attribute_works_above_or_below_the_derive() {
    let (above, below) = (Meter::SCRIPT_TYPE, MeterBelow::SCRIPT_TYPE);
    assert_eq!(above.kind, below.kind);
    assert_eq!(above.attrs, below.attrs);
    assert_eq!(below.path(), path_of::<MeterBelow>());
    // The derive's output is the same either way: same fields, no attrs of the script API.
    assert_eq!(Meter::type_info().fields, MeterBelow::type_info().fields);
    assert!(Meter::type_info().attrs.is_empty());
    assert!(MeterBelow::type_info().attrs.is_empty());
    // And so is the kind on the other fixtures, whichever side the attribute is on.
    assert_eq!(Signal::SCRIPT_TYPE.kind, ScriptTypeKind::Event);
    assert_eq!(Clock::SCRIPT_TYPE.kind, ScriptTypeKind::Resource);
}

#[test]
fn script_types_list_in_path_order_whatever_the_registration_order() {
    let mut forward = TypeRegistry::new();
    forward.register_script_type::<Signal>().unwrap();
    forward.register_script_type::<b::Twin>().unwrap();
    forward.register_script_type::<Clock>().unwrap();
    forward.register_script_type::<a::Twin>().unwrap();
    forward.register_script_type::<Meter>().unwrap();
    let mut backward = TypeRegistry::new();
    backward.register_script_type::<Meter>().unwrap();
    backward.register_script_type::<a::Twin>().unwrap();
    backward.register_script_type::<Clock>().unwrap();
    backward.register_script_type::<b::Twin>().unwrap();
    backward.register_script_type::<Signal>().unwrap();
    let paths = |r: &TypeRegistry| r.script_types().map(|i| i.path()).collect::<Vec<_>>();
    let mut sorted = paths(&forward);
    sorted.sort_unstable();
    assert_eq!(paths(&forward), sorted);
    assert_eq!(paths(&forward), paths(&backward));
    assert_eq!(forward.script_type_count(), 5);
}

#[test]
fn resources_events_and_components_say_which_they_are() {
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Clock>().unwrap();
    registry.register_script_type::<Signal>().unwrap();
    registry.register_script_type::<Tag>().unwrap();
    registry.register_script_type::<Meter>().unwrap();
    let of = |kind| {
        registry
            .script_types_of(kind)
            .map(|i| i.path())
            .collect::<Vec<_>>()
    };
    assert_eq!(of(ScriptTypeKind::Resource), ["fixture::Clock"]);
    assert_eq!(of(ScriptTypeKind::Event), [path_of::<Signal>()]);
    assert_eq!(of(ScriptTypeKind::Component), [path_of::<Tag>()]);
    assert_eq!(of(ScriptTypeKind::Value), [path_of::<Meter>()]);
    assert_eq!(Signal::SCRIPT_TYPE.stability(), Stability::Internal);
    assert_eq!(ScriptTypeKind::Resource.as_str(), "resource");
}

#[test]
fn an_unmarked_kind_is_a_value() {
    assert_eq!(Holder::SCRIPT_TYPE.kind, ScriptTypeKind::Value);
    assert_eq!(Holder::SCRIPT_TYPE.stability(), Stability::Experimental);
    assert_eq!(Holder::SCRIPT_TYPE.since(), None);
    assert_eq!(
        Holder::SCRIPT_TYPE.attrs,
        &[Attr {
            key: "stability",
            value: Some("experimental"),
        }]
    );
}

#[test]
fn registering_a_type_twice_keeps_one_entry() {
    let mut registry = TypeRegistry::new();
    let first = registry.register_script_type::<Clock>().unwrap();
    let second = registry.register_script_type::<Clock>().unwrap();
    assert_eq!(first, second);
    // An equal info built elsewhere is the same entry too.
    static SAME: ScriptTypeInfo = ScriptTypeInfo::new(<Clock as Reflect>::type_info)
        .with_kind(ScriptTypeKind::Resource)
        .with_attrs(&[Attr {
            key: "stability",
            value: Some("experimental"),
        }]);
    assert_eq!(registry.register_script_info(&SAME), Ok(first));
    assert_eq!(registry.script_type_count(), 1);
}

#[test]
fn a_different_info_at_a_registered_path_is_refused() {
    static OTHER: ScriptTypeInfo =
        ScriptTypeInfo::new(<Clock as Reflect>::type_info).with_kind(ScriptTypeKind::Event);
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Clock>().unwrap();
    assert_eq!(
        registry.register_script_info(&OTHER),
        Err(ScriptTypeError::DuplicatePath {
            path: "fixture::Clock".into(),
        })
    );
    assert_eq!(
        registry.script_type("fixture::Clock").unwrap().kind,
        ScriptTypeKind::Resource
    );
    assert_eq!(
        ScriptTypeError::DuplicatePath {
            path: "fixture::Clock".into()
        }
        .to_string(),
        "a different script type is already registered as `fixture::Clock`"
    );
}

#[test]
fn registering_a_script_type_registers_what_it_reaches() {
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Holder>().unwrap();
    assert!(registry.get(path_of::<Holder>()).is_some());
    assert_eq!(
        registry.get(path_of::<Inner>()).map(|t| t.kind),
        Some(TypeKind::Struct)
    );
    // Reached types are reflected types, not script types.
    assert_eq!(registry.script_type_count(), 1);
    assert!(registry.script_type(path_of::<Inner>()).is_none());
}

#[test]
fn a_pinned_path_names_the_script_type() {
    assert_eq!(Clock::SCRIPT_TYPE.path(), "fixture::Clock");
    assert_eq!(
        Clock::SCRIPT_TYPE.id(),
        ScriptTypeId::of_path("fixture::Clock")
    );
}

#[test]
fn ids_are_fnv1a_of_the_path_and_pinned_by_a_golden() {
    // FNV-1a 64 of "fixture::Clock" with LocKey's constants. A change here changes every id
    // a saved graph or a binding holds.
    assert_eq!(
        ScriptTypeId::of_path("fixture::Clock"),
        ScriptTypeId(0xd9cd_9a30_7084_a878)
    );
    let mut registry = TypeRegistry::new();
    let id = registry.register_script_type::<Clock>().unwrap();
    assert_eq!(
        registry.script_type_by_id(id).map(|i| i.path()),
        Some("fixture::Clock")
    );
    assert!(registry.script_type_by_id(ScriptTypeId(1)).is_none());
}

#[test]
fn deprecation_and_docs_are_read() {
    assert_eq!(
        Meter::SCRIPT_TYPE.doc,
        "A level between two bounds. Clamped by its owner."
    );
    assert_eq!(
        MeterBelow::SCRIPT_TYPE.doc,
        "The attribute below the derive."
    );
    assert_eq!(Clock::SCRIPT_TYPE.doc, "");
    #[allow(deprecated)]
    let old = OldMeter::SCRIPT_TYPE;
    assert_eq!(
        old.deprecated,
        Some(Deprecation {
            since: Some("0.5.0"),
            note: Some("use Meter"),
        })
    );
    assert_eq!(old.since(), Some("0.2"));
    assert_eq!(Meter::SCRIPT_TYPE.deprecated, None);
}

#[test]
fn resolve_script_type_takes_a_path_or_a_unique_short_name() {
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Clock>().unwrap();
    registry.register_script_type::<a::Twin>().unwrap();
    registry.register_script_type::<b::Twin>().unwrap();
    assert_eq!(
        registry.resolve_script_type("Clock").unwrap().path(),
        "fixture::Clock"
    );
    assert_eq!(
        registry
            .resolve_script_type(path_of::<a::Twin>())
            .unwrap()
            .path(),
        path_of::<a::Twin>()
    );
    assert_eq!(
        registry.resolve_script_type("Twin"),
        Err(NameError::Ambiguous {
            name: "Twin".into(),
            candidates: vec![path_of::<a::Twin>().into(), path_of::<b::Twin>().into()],
        })
    );
    assert_eq!(
        registry.resolve_script_type("Meter"),
        Err(NameError::Unknown("Meter".into()))
    );
}

#[test]
fn an_enum_and_a_tuple_struct_can_be_marked() {
    assert_eq!(Signal::SCRIPT_TYPE.reflected().kind, TypeKind::Enum);
    assert_eq!(Tag::SCRIPT_TYPE.reflected().kind, TypeKind::TupleStruct);
}

#[test]
fn the_type_still_reflects_as_written() {
    let signal = Signal::Stopped { code: 3 };
    let value = signal.to_value();
    assert!(matches!(value, Value::Enum { .. }));
    assert_eq!(Signal::from_value(&value).unwrap(), signal);
    let clock = Clock { ticks: 9 };
    assert_eq!(Clock::from_value(&clock.to_value()).unwrap(), clock);
}
