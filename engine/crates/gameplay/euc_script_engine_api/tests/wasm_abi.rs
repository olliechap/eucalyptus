//! SCRIPT-07: the WASM host's hand-written canonical ABI against `wit-parser`'s, over the engine
//! API's WIT package and over a fixture with every kind of type the host carries, and the engine
//! API called from a guest.

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{AttributeDef, AttributeSet, AttributeSetDef, DamageTaker, LifeState};
use euc_math::Vec3;
use euc_reflect::{fn_info, script_api, Reflect, TypeRegistry};
use euc_script::{lend_self, TickEnv};
use euc_script_bindgen::{wit_name, Bindgen};
use euc_script_engine_api::{engine_registry, ENGINE_API_VERSION};
use euc_script_wasm::abi::{AbiType, FlatType};
use euc_script_wasm::{
    CapabilityGrant, CapabilityGroup, ModManifest, WasmBindings, WasmFault, WasmHost, WasmSettings,
};
use euc_weather::{WindField, WindProfile, WorldClock};
use wit_parser::abi::{AbiVariant, WasmType};
use wit_parser::{
    LiftLowerAbi, ManglingAndAbi, Resolve, SizeAlign, Type, TypeDefKind, TypeOwner, WorldId,
    WorldItem,
};

/// Every kind of type the host carries, with padding between and after the fields.
#[script_api]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::abi::Mixed")]
pub struct Mixed {
    pub a: u8,
    pub b: Option<f64>,
    pub c: i16,
    pub d: Side,
    pub e: Option<Entity>,
    pub f: bool,
    pub g: Pair,
    pub h: i64,
    pub i: i8,
}

#[script_api]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::abi::Side")]
pub enum Side {
    Left,
    Right,
}

#[script_api]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::abi::Pair")]
pub struct Pair(pub u16, pub Option<u8>);

#[script_api]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::abi::Tag")]
pub struct Tag(pub u32);

#[script_api]
#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::abi::Small")]
pub struct Small {
    pub near: Option<bool>,
    pub tag: Tag,
    pub end: u8,
}

#[script_api(call, path = "fixture::abi::mix", attr(capability = "log"))]
pub fn mix(mixed: Mixed) -> Mixed {
    mixed
}

#[script_api(call, path = "fixture::abi::take_tag", attr(capability = "log"))]
pub fn take_tag(small: Small, x: f64, side: Side) -> Tag {
    let _ = (x, side);
    small.tag
}

#[script_api(call, path = "fixture::abi::other_side", attr(capability = "ui"))]
pub fn other_side(pair: Pair) -> Option<Side> {
    let _ = pair;
    None
}

#[script_api(call, path = "fixture::abi::nothing", attr(capability = "ui"))]
pub fn nothing(at: Option<Vec3>) {
    let _ = at;
}

#[script_api(call, path = "fixture::abi::try_nothing", attr(capability = "ui"))]
pub fn try_nothing() -> Result<(), std::fmt::Error> {
    Ok(())
}

#[script_api(call, path = "fixture::abi::try_wide", attr(capability = "ui"))]
pub fn try_wide(narrow: i8) -> Result<Option<f64>, std::fmt::Error> {
    let _ = narrow;
    Ok(None)
}

fn fixture() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Mixed>().unwrap();
    registry.register_script_type::<Small>().unwrap();
    registry.register_script_type::<Side>().unwrap();
    registry.register_script_type::<Pair>().unwrap();
    registry.register_script_type::<Tag>().unwrap();
    for info in [
        fn_info!(mix),
        fn_info!(take_tag),
        fn_info!(other_side),
        fn_info!(nothing),
        fn_info!(try_nothing),
        fn_info!(try_wide),
    ] {
        registry.register_fn(info).unwrap();
    }
    registry
}

fn bind(registry: &TypeRegistry) -> WasmBindings<World> {
    let mut bindings = WasmBindings::new(ENGINE_API_VERSION);
    bindings.add_registry(registry, lend_self::<World>).unwrap();
    assert_eq!(bindings.refused(), []);
    bindings
}

/// Bindgen's package for `registry`, read by `wit-parser`, and its `mod` world.
fn resolve(registry: &TypeRegistry) -> (Resolve, WorldId) {
    let wit = Bindgen::new(registry, ENGINE_API_VERSION).wit();
    let mut resolve = Resolve::default();
    let package = resolve
        .push_str("script_api.wit", &wit)
        .unwrap_or_else(|err| panic!("{err:#}"));
    let world = resolve.select_world(&[package], Some("mod")).unwrap();
    (resolve, world)
}

fn flat(types: &[WasmType]) -> Vec<FlatType> {
    types
        .iter()
        .map(|ty| match ty {
            WasmType::I32 | WasmType::Pointer | WasmType::Length => FlatType::I32,
            WasmType::I64 | WasmType::PointerOrI64 => FlatType::I64,
            WasmType::F32 => FlatType::F32,
            WasmType::F64 => FlatType::F64,
        })
        .collect()
}

#[test]
fn signatures_match_wit_parser() {
    for registry in [engine_registry(), fixture()] {
        let bindings = bind(&registry);
        let (resolve, world) = resolve(&registry);
        let mut seen = 0;
        for item in resolve.worlds[world].imports.values() {
            let WorldItem::Interface { id, .. } = item else {
                continue;
            };
            let interface = &resolve.interfaces[*id];
            for (name, function) in &interface.functions {
                let group = CapabilityGroup::parse(interface.name.as_deref().unwrap()).unwrap();
                let want = resolve.wasm_signature(world, AbiVariant::GuestImport, function);
                let have = bindings
                    .signature(group, name)
                    .unwrap_or_else(|| panic!("{name} is not bound"));
                assert!(!want.indirect_params, "{name}");
                assert_eq!(have.params, flat(&want.params), "{name}");
                assert_eq!(have.results, flat(&want.results), "{name}");
                seen += 1;
            }
        }
        assert_eq!(seen, registry.functions().count());
    }
}

#[test]
fn layouts_match_wit_parser() {
    for registry in [engine_registry(), fixture()] {
        let (resolve, world) = resolve(&registry);
        let mut sizes = SizeAlign::default();
        sizes.fill(&resolve, world).unwrap();
        // The package's own named types, by name.
        let types: BTreeMap<&str, Type> = resolve
            .types
            .iter()
            .filter(|(_, def)| {
                matches!(def.owner, TypeOwner::Interface(id)
                    if resolve.interfaces[id].name.as_deref() == Some("types"))
            })
            .filter_map(|(id, def)| Some((def.name.as_deref()?, Type::Id(id))))
            .collect();
        let mut checked = BTreeSet::new();
        for info in registry.script_types().map(|script| (script.type_info)()) {
            // A type the host cannot carry is refused where a function takes it.
            let Ok(have) = AbiType::of(info) else {
                continue;
            };
            let name = wit_name(info.path).unwrap();
            let want = types[name.as_str()];
            compare(&resolve, &sizes, &want, &have, &name);
            checked.insert(name);
        }
        assert!(!checked.is_empty());
        if registry
            .script_types()
            .any(|s| (s.type_info)().path == "fixture::abi::Mixed")
        {
            assert_eq!(checked.len(), 5);
        }
    }
    // `result`'s layout, where a return pointer points, is read by the guest in
    // `the_engine_api_runs_in_a_guest`; its parts by the same rules, here.
}

/// Size, alignment and offsets, and the same of every part.
fn compare(resolve: &Resolve, sizes: &SizeAlign, want: &Type, have: &AbiType, at: &str) {
    assert_eq!(have.size(), sizes.size(want).size_wasm32(), "size of {at}");
    assert_eq!(
        have.align(),
        sizes.align(want).align_wasm32(),
        "align of {at}"
    );
    let Type::Id(id) = want else {
        assert!(have.offsets().is_empty(), "{at}");
        return;
    };
    match (&resolve.types[*id].kind, have) {
        (TypeDefKind::Type(inner), AbiType::Record { fields, .. }) if fields.len() == 1 => {
            // A newtype is an alias.
            compare(resolve, sizes, inner, &fields[0].1, at);
        }
        (TypeDefKind::Type(inner), _) => compare(resolve, sizes, inner, have, at),
        (TypeDefKind::Record(record), AbiType::Record { fields, .. }) => {
            let types: Vec<&Type> = record.fields.iter().map(|field| &field.ty).collect();
            compare_parts(resolve, sizes, &types, have, fields, at);
        }
        (TypeDefKind::Tuple(tuple), AbiType::Record { fields, .. }) => {
            let types: Vec<&Type> = tuple.types.iter().collect();
            compare_parts(resolve, sizes, &types, have, fields, at);
        }
        (TypeDefKind::Enum(cases), AbiType::Enum { variants, .. }) => {
            assert_eq!(cases.cases.len(), variants.len(), "{at}");
        }
        (TypeDefKind::Option(inner), AbiType::Option(part)) => {
            let offset = sizes
                .payload_offset(wit_parser::Int::U8, [None, Some(inner)])
                .size_wasm32();
            assert_eq!(have.offsets(), [offset], "{at}");
            compare(resolve, sizes, inner, part, &format!("{at}?"));
        }
        (kind, have) => panic!("{at}: {} is not {have:?}", kind.as_str()),
    }
}

fn compare_parts(
    resolve: &Resolve,
    sizes: &SizeAlign,
    want: &[&Type],
    have: &AbiType,
    fields: &[(String, AbiType)],
    at: &str,
) {
    let offsets: Vec<usize> = sizes
        .field_offsets(want.iter().copied())
        .into_iter()
        .map(|(offset, _)| offset.size_wasm32())
        .collect();
    assert_eq!(have.offsets(), offsets, "{at}");
    assert_eq!(want.len(), fields.len(), "{at}");
    for (want, (name, have)) in want.iter().zip(fields) {
        compare(resolve, sizes, want, have, &format!("{at}.{name}"));
    }
}

fn manifest() -> ModManifest {
    ModManifest::from_ron(
        r#"(id: "test", name: "Test", version: "1", api: "euc:game@0.1", systems: ["main"],
            capabilities: ["ecs-read", "ecs-write", "spawn", "events", "ui", "audio", "net",
                           "storage", "log"])"#,
    )
    .unwrap()
}

fn everything() -> CapabilityGrant {
    CapabilityGrant(CapabilityGroup::ALL.into())
}

fn new_host() -> WasmHost<World> {
    WasmHost::new(WasmSettings::default(), World::new(WorldDesc::default()))
}

#[test]
fn the_dummy_module_links_with_every_grant() {
    for registry in [engine_registry(), fixture()] {
        let (resolve, world) = resolve(&registry);
        // It imports every function and exports what the world asks for, as a guest tool would.
        let bytes = wit_component::dummy_module(
            &resolve,
            world,
            ManglingAndAbi::Legacy(LiftLowerAbi::Sync),
            wit_component::IndexType::I32,
        );
        let mut host = new_host();
        host.load(&bytes, &manifest(), &everything(), &bind(&registry))
            .unwrap_or_else(|err| panic!("{err}"));
        // Its functions are `unreachable`.
        let mut world = World::new(WorldDesc::default());
        let report = host.tick(&mut world, &TickEnv::fixed(0, 1.0 / 60.0));
        assert!(matches!(&report.faults[..], [(_, WasmFault::Trap(_))]));
    }
}

#[test]
fn the_engine_api_runs_in_a_guest() {
    let mut world = World::new(WorldDesc::default());
    let wind = WindProfile {
        gust_strength: 0.5,
        turbulence_strength: 0.25,
        seed: 11,
        ..WindProfile::default()
    };
    world.insert_resource(WindField::new(wind).unwrap());
    world.insert_resource(WorldClock::new(12_345.678_9, 1.0));
    let taker = world.spawn();
    let body = AttributeSetDef {
        name: "body".into(),
        attributes: vec![AttributeDef {
            name: "health".into(),
            default: 71.25,
            min: Some(0.0),
            max: Some(100.0),
        }],
    };
    world.insert(taker, AttributeSet::new(&body)).unwrap();
    world
        .insert(
            taker,
            DamageTaker {
                state: LifeState::Dead,
                ..DamageTaker::default()
            },
        )
        .unwrap();

    let velocity = euc_weather::wind::velocity(&world, Vec3::new(12.5, 20.0, -3.25), 40.0).unwrap();
    let seconds = euc_weather::time::seconds(&world).unwrap();
    let health_of = |world: &World| {
        world
            .get::<AttributeSet>(taker)
            .and_then(|set| set.current("health"))
            .unwrap()
    };
    let health = health_of(&world);
    assert!(velocity.x != 0.0 && seconds > 0.0 && health > 0.0);
    let mut text = include_str!("guests/engine_api.wat")
        .split_once("(module")
        .map(|(_, module)| format!("(module{module}"))
        .unwrap();
    for (name, bits) in [
        ("WIND_X", u64::from(velocity.x.to_bits())),
        ("WIND_Y", u64::from(velocity.y.to_bits())),
        ("WIND_Z", u64::from(velocity.z.to_bits())),
        ("SECONDS", seconds.to_bits()),
        ("HEALTH", u64::from(health.to_bits())),
        ("TAKER", taker.to_bits()),
    ] {
        text = text.replace(name, &bits.to_string());
    }

    let mut host = new_host();
    host.load(
        &wat::parse_str(&text).unwrap(),
        &manifest(),
        &everything(),
        &bind(&engine_registry()),
    )
    .unwrap();
    let report = host.tick(&mut world, &TickEnv::fixed(0, 1.0 / 60.0));
    assert_eq!(report.faults, []);
    assert_eq!(health_of(&world), 33.5);
    assert_eq!(
        world.get::<DamageTaker>(taker).unwrap().state,
        LifeState::Alive
    );
}
