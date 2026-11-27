//! `#[script_api]` and function reflection (REFL-07), over generic fixtures.

use euc_reflect::{
    fn_info, script_api, Attr, Deprecation, FnId, FnRegisterError, LocKey, NameError, Pass,
    Receiver, Reflect, ScriptMethods, Stability, TypeRegistry,
};

#[derive(Reflect, Clone, Debug, PartialEq)]
pub struct Meter {
    pub value: f32,
    pub limit: f32,
}

#[derive(Reflect, Clone, Debug, PartialEq)]
pub enum Mode {
    Idle,
    Busy { load: u32 },
}

#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::Counter")]
pub struct Counter {
    pub count: i64,
    pub mode: Mode,
}

pub mod math {
    /// Adds two numbers.
    ///
    /// Wraps on overflow.
    #[euc_reflect::script_api(stability = "stable", since = "0.4", attr(group = "math"))]
    pub fn add(a: i64, b: i64) -> i64 {
        a.wrapping_add(b)
    }

    #[euc_reflect::script_api]
    pub fn reset(meter: &mut super::Meter) {
        meter.value = 0.0;
    }

    #[euc_reflect::script_api(path = "fixture::text::shout", stability = "internal")]
    pub fn shout(text: &str, times: u32) -> String {
        text.to_uppercase().repeat(times as usize)
    }

    #[deprecated(since = "0.5.0", note = "use add")]
    #[euc_reflect::script_api(since = "0.2")]
    pub fn plus(a: i64, b: i64) -> i64 {
        a + b
    }

    #[deprecated]
    #[euc_reflect::script_api]
    pub fn old() {}

    #[euc_reflect::script_api]
    pub fn r#loop(times: u32) -> Vec<u32> {
        (0..times).collect()
    }
}

#[script_api]
pub fn meter_at(value: f32) -> Option<Meter> {
    (value >= 0.0).then_some(Meter { value, limit: 1.0 })
}

#[script_api(stability = "stable", since = "1.0", attr(group = "counter"))]
impl Counter {
    /// A counter at zero.
    pub fn zero() -> Self {
        Counter {
            count: 0,
            mode: Mode::Idle,
        }
    }

    pub fn count(&self) -> i64 {
        self.count
    }

    #[script_api(stability = "experimental", attr(group = "write"))]
    pub fn bump(&mut self, by: i64) {
        self.count += by;
    }

    pub fn into_mode(self) -> Mode {
        self.mode
    }

    #[script_api(path = "fixture::counters::merge")]
    pub fn merge(&mut self, other: &Counter) {
        self.count += other.count;
    }

    #[script_api(skip)]
    pub fn debug_only(&self) -> i64 {
        -1
    }

    fn private_helper(&self) -> i64 {
        self.count * 2
    }
}

#[script_api]
impl Meter {
    pub fn fill(&mut self) {
        self.value = self.limit;
    }
}

fn fixture_registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register_fn(fn_info!(meter_at)).unwrap();
    registry.register_fn(fn_info!(math::r#loop)).unwrap();
    registry.register_methods::<Counter>().unwrap();
    registry.register_fn(fn_info!(math::shout)).unwrap();
    registry.register_fn(fn_info!(math::add)).unwrap();
    registry.register_methods::<Meter>().unwrap();
    registry.register_fn(fn_info!(math::reset)).unwrap();
    registry
}

const MODULE: &str = module_path!();

#[test]
fn an_annotated_function_is_listed_with_its_attrs() {
    let registry = fixture_registry();
    let path = format!("{MODULE}::math::add");
    let add = registry.function(&path).expect("listed");
    assert!(registry.functions().any(|f| f.path() == path));
    assert_eq!(add.name, "add");
    assert_eq!(
        add.attrs,
        [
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
                value: Some("math"),
            },
        ]
    );
    assert_eq!(add.stability(), Stability::Stable);
    assert_eq!(add.since(), Some("0.4"));
    assert_eq!(add.attr("group"), Some(Some("math")));
    assert_eq!(add.doc, "Adds two numbers. Wraps on overflow.");
    assert_eq!(add.receiver, Receiver::None);
    assert!(add.owner.is_none());
    // Without `stability` a function is experimental, and has no `since`.
    let reset = registry
        .function(&format!("{MODULE}::math::reset"))
        .unwrap();
    assert_eq!(reset.stability(), Stability::Experimental);
    assert_eq!(reset.since(), None);
}

#[test]
fn functions_list_in_path_order_whatever_the_registration_order() {
    let forward = fixture_registry();
    let mut backward = TypeRegistry::new();
    backward.register_methods::<Meter>().unwrap();
    backward.register_fn(fn_info!(math::reset)).unwrap();
    backward.register_fn(fn_info!(math::add)).unwrap();
    backward.register_fn(fn_info!(math::shout)).unwrap();
    backward.register_methods::<Counter>().unwrap();
    backward.register_fn(fn_info!(math::r#loop)).unwrap();
    backward.register_fn(fn_info!(meter_at)).unwrap();
    let paths: Vec<String> = forward.functions().map(|f| f.path()).collect();
    let back: Vec<String> = backward.functions().map(|f| f.path()).collect();
    assert_eq!(paths, back);
    let mut sorted = paths.clone();
    sorted.sort();
    assert_eq!(paths, sorted);
    assert_eq!(forward.function_count(), 11);
}

#[test]
fn registering_a_function_twice_keeps_one_entry() {
    let mut registry = TypeRegistry::new();
    let first = registry.register_fn(fn_info!(math::add)).unwrap();
    let second = registry.register_fn(fn_info!(math::add)).unwrap();
    assert_eq!(first, second);
    registry.register_methods::<Meter>().unwrap();
    registry.register_methods::<Meter>().unwrap();
    assert_eq!(registry.function_count(), 2);
}

pub mod clash {
    // Pinned to the same path as `math::shout`, but a different function.
    #[euc_reflect::script_api(path = "fixture::text::shout")]
    pub fn shout(text: &str) -> String {
        text.to_uppercase()
    }
}

#[test]
fn two_functions_with_one_path_are_refused() {
    let mut registry = TypeRegistry::new();
    registry.register_fn(fn_info!(math::shout)).unwrap();
    assert_eq!(
        registry.register_fn(fn_info!(clash::shout)),
        Err(FnRegisterError::DuplicatePath {
            path: "fixture::text::shout".into(),
        })
    );
    assert_eq!(registry.function_count(), 1);
    assert_eq!(
        registry
            .function("fixture::text::shout")
            .unwrap()
            .params
            .len(),
        2
    );
}

#[test]
fn a_pinned_path_names_the_function() {
    let shout = fn_info!(math::shout);
    assert_eq!(shout.path(), "fixture::text::shout");
    assert_eq!(shout.module, format!("{MODULE}::math"));
    assert_eq!(shout.id(), FnId::of_path("fixture::text::shout"));
    assert_eq!(shout.stability(), Stability::Internal);
}

#[test]
fn method_paths_follow_the_owner_types_path_and_pin() {
    let paths: Vec<String> = Counter::SCRIPT_METHODS.iter().map(|f| f.path()).collect();
    assert_eq!(
        paths,
        [
            "fixture::Counter::zero",
            "fixture::Counter::count",
            "fixture::Counter::bump",
            "fixture::Counter::into_mode",
            "fixture::counters::merge",
        ]
    );
    let fill = &Meter::SCRIPT_METHODS[0];
    assert_eq!(fill.path(), format!("{MODULE}::Meter::fill"));
    assert_eq!(fill.owner_type().unwrap().path, format!("{MODULE}::Meter"));
}

#[test]
fn parameters_record_name_pass_and_type() {
    let reset = fn_info!(math::reset);
    assert_eq!(reset.params.len(), 1);
    let meter = &reset.params[0];
    assert_eq!(
        (meter.name, meter.type_name, meter.pass),
        ("meter", "super::Meter", Pass::Mut)
    );
    assert_eq!(meter.param_type().path, format!("{MODULE}::Meter"));

    let merge = &Counter::SCRIPT_METHODS[4];
    assert_eq!(merge.receiver, Receiver::Mut);
    assert_eq!(
        (merge.params[0].name, merge.params[0].pass),
        ("other", Pass::Ref)
    );
    let receivers: Vec<Receiver> = Counter::SCRIPT_METHODS.iter().map(|f| f.receiver).collect();
    assert_eq!(
        receivers,
        [
            Receiver::None,
            Receiver::Ref,
            Receiver::Mut,
            Receiver::Value,
            Receiver::Mut,
        ]
    );
    // `Self` is written as the block's type, and is reflected as it.
    let zero = &Counter::SCRIPT_METHODS[0];
    let ret = zero.ret.unwrap();
    assert_eq!(ret.type_name, "Counter");
    assert_eq!(ret.param_type().path, "fixture::Counter");
    // A raw identifier is recorded without `r#`.
    let looped = fn_info!(math::r#loop);
    assert_eq!(looped.name, "loop");
    assert_eq!(looped.ret.unwrap().type_name, "Vec<u32>");
}

#[test]
fn str_is_recorded_as_string_by_ref() {
    let text = fn_info!(math::shout).params[0];
    assert_eq!(
        (text.name, text.type_name, text.pass),
        ("text", "str", Pass::Ref)
    );
    assert_eq!(text.param_type().path, "String");
}

#[test]
fn a_unit_return_records_none() {
    assert!(fn_info!(math::reset).ret.is_none());
    assert!(fn_info!(math::old).ret.is_none());
    assert!(Counter::SCRIPT_METHODS[2].ret.is_none());
}

#[test]
fn an_impl_block_exposes_its_public_methods_only() {
    let names: Vec<&str> = Counter::SCRIPT_METHODS.iter().map(|f| f.name).collect();
    assert!(!names.contains(&"private_helper"));
    assert!(!names.contains(&"debug_only"));
    assert_eq!(names.len(), 5);
}

#[test]
fn a_method_overrides_the_blocks_stability_and_skip_leaves_it_out() {
    let [zero, count, bump, ..] = Counter::SCRIPT_METHODS else {
        panic!("five methods");
    };
    assert_eq!(zero.stability(), Stability::Stable);
    assert_eq!(zero.doc, "A counter at zero.");
    assert_eq!(count.attr("group"), Some(Some("counter")));
    assert_eq!(bump.stability(), Stability::Experimental);
    assert_eq!(bump.since(), Some("1.0"));
    assert_eq!(bump.attr("group"), Some(Some("write")));
    assert_eq!(bump.attrs.len(), 3);
}

#[test]
fn deprecation_and_docs_are_read() {
    assert_eq!(
        fn_info!(math::plus).deprecated,
        Some(Deprecation {
            since: Some("0.5.0"),
            note: Some("use add"),
        })
    );
    assert_eq!(
        fn_info!(math::old).deprecated,
        Some(Deprecation {
            since: None,
            note: None,
        })
    );
    assert_eq!(fn_info!(math::add).deprecated, None);
    assert_eq!(fn_info!(math::old).doc, "");
}

#[test]
fn ids_are_fnv1a_of_the_path_and_pinned_by_goldens() {
    // The hash contract is `LocKey`'s: these values never change.
    assert_eq!(
        FnId::of_path("fixture::text::shout"),
        FnId(LocKey::from_id("fixture::text::shout").0)
    );
    assert_eq!(fn_info!(math::shout).id(), FnId(0x0162_c6df_a846_4fa2));
    assert_eq!(
        Counter::SCRIPT_METHODS[0].id(),
        FnId(LocKey::from_id("fixture::Counter::zero").0)
    );
    let registry = fixture_registry();
    for function in registry.functions() {
        assert_eq!(registry.function_by_id(function.id()), Some(function));
    }
    assert!(registry.function_by_id(FnId(1)).is_none());
}

#[test]
fn registering_a_function_registers_the_types_it_names() {
    let mut registry = TypeRegistry::new();
    registry.register_methods::<Counter>().unwrap();
    // The owner, and `Mode` through the owner's field and `into_mode`'s return.
    assert!(registry.get("fixture::Counter").is_some());
    assert!(registry.get(&format!("{MODULE}::Mode")).is_some());
    // `Option<Meter>`: the option is followed, `Meter` added, and no primitive.
    registry.register_fn(fn_info!(meter_at)).unwrap();
    assert!(registry.get(&format!("{MODULE}::Meter")).is_some());
    assert!(registry.get("f32").is_none() && registry.get("Option").is_none());
    assert_eq!(registry.len(), 3);
}

#[test]
fn resolve_function_takes_a_path_or_a_unique_short_name() {
    let mut registry = fixture_registry();
    assert_eq!(registry.resolve_function("add").unwrap().name, "add");
    assert_eq!(
        registry
            .resolve_function("fixture::counters::merge")
            .unwrap()
            .name,
        "merge"
    );
    assert_eq!(
        registry.resolve_function("nothing"),
        Err(NameError::Unknown("nothing".into()))
    );
    registry.register_fn(fn_info!(clash_two::add)).unwrap();
    assert!(matches!(
        registry.resolve_function("add"),
        Err(NameError::Ambiguous { .. })
    ));
}

pub mod clash_two {
    #[euc_reflect::script_api]
    pub fn add(a: f32, b: f32) -> f32 {
        a + b
    }
}

#[test]
fn signatures_are_canonical() {
    assert_eq!(
        fn_info!(math::add).signature(),
        format!("{MODULE}::math::add(a: i64, b: i64) -> i64")
    );
    assert_eq!(
        fn_info!(math::shout).signature(),
        "fixture::text::shout(text: &String, times: u32) -> String"
    );
    assert_eq!(
        Counter::SCRIPT_METHODS[4].signature(),
        "fixture::counters::merge(&mut self, other: &fixture::Counter)"
    );
    assert_eq!(
        Counter::SCRIPT_METHODS[3].signature(),
        format!("fixture::Counter::into_mode(self) -> {MODULE}::Mode")
    );
    assert_eq!(
        fn_info!(math::r#loop).signature(),
        format!("{MODULE}::math::loop(times: u32) -> Vec<u32>")
    );
    assert_eq!(
        fn_info!(math::reset).signature(),
        format!("{MODULE}::math::reset(meter: &mut {MODULE}::Meter)")
    );
    assert_eq!(
        fn_info!(meter_at).signature(),
        format!("{MODULE}::meter_at(value: f32) -> Option<{MODULE}::Meter>")
    );
}

#[test]
#[allow(deprecated)]
fn the_function_still_runs_as_written() {
    assert_eq!(math::add(i64::MAX, 1), i64::MIN);
    assert_eq!(math::plus(2, 3), 5);
    assert_eq!(math::shout("hi", 2), "HIHI");
    assert_eq!(math::r#loop(3), [0, 1, 2]);
    let mut counter = Counter::zero();
    counter.bump(2);
    let other = Counter::zero();
    counter.merge(&other);
    assert_eq!(counter.count(), 2);
    assert_eq!(counter.debug_only(), -1);
    assert_eq!(counter.private_helper(), 4);
    assert_eq!(counter.into_mode(), Mode::Idle);
    let mut meter = meter_at(0.5).unwrap();
    meter.fill();
    assert_eq!(meter.value, 1.0);
    math::reset(&mut meter);
    assert_eq!(meter.value, 0.0);
    math::old();
    let _ = Mode::Busy { load: 1 };
}
