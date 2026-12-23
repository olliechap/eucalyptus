//! What the sandbox's tests share: a small host API over a world of lamps, the guests under
//! `tests/guests/`, and a rig that runs a guest under test beside a well-behaved one.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_reflect::{fn_info, script_api, Reflect, TypeRegistry};
use euc_script::{lend_self, ApiVersion, ModuleStatus, ScriptModuleId, TickEnv};
use euc_script_wasm::{
    CapabilityGrant, CapabilityGroup, ModManifest, WasmBindings, WasmError, WasmFault, WasmHost,
    WasmSettings, WasmTickReport,
};

pub const API: ApiVersion = ApiVersion::new(0, 1);
pub const DT: f64 = 1.0 / 60.0;
/// Enough for every well-behaved guest here, and little enough to burn in a debug build.
pub const FUEL: u64 = 100_000;

#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct Lamp {
    pub level: f32,
}
impl Component for Lamp {}

/// On an entity no guest is told about.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct Bystander {
    pub value: u32,
}
impl Component for Bystander {}

#[script_api]
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(path = "fixture::room::Side")]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug)]
pub struct NoLamp(pub Entity);

impl std::fmt::Display for NoLamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no lamp on {}", self.0.agent_id())
    }
}

/// 2,001 bytes, with a character across byte 1,024.
#[derive(Debug)]
pub struct Long;

impl std::fmt::Display for Long {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a{}", "é".repeat(1000))
    }
}

/// How many lamps there are.
#[script_api(call, path = "fixture::room::count", attr(capability = "ecs-read"))]
pub fn count(#[script_api(context)] world: &World) -> u32 {
    world
        .entities()
        .filter(|e| world.get::<Lamp>(*e).is_some())
        .count() as u32
}

/// The first lamp.
#[script_api(call, path = "fixture::room::first", attr(capability = "ecs-read"))]
pub fn first(#[script_api(context)] world: &World) -> Option<Entity> {
    world.entities().find(|e| world.get::<Lamp>(*e).is_some())
}

#[script_api(call, path = "fixture::room::level", attr(capability = "ecs-read"))]
pub fn level(#[script_api(context)] world: &World, target: Entity) -> Result<f32, NoLamp> {
    world
        .get::<Lamp>(target)
        .map(|lamp| lamp.level)
        .ok_or(NoLamp(target))
}

#[script_api(
    call,
    path = "fixture::room::set_level",
    attr(capability = "ecs-write")
)]
pub fn set_level(#[script_api(context)] world: &mut World, target: Entity, level: f32) -> bool {
    world.get::<Lamp>(target).is_some() && world.insert(target, Lamp { level }).is_ok()
}

/// Sets a lamp and returns what it was: a write whose result goes through a guest's pointer.
#[script_api(
    call,
    path = "fixture::room::swap_level",
    attr(capability = "ecs-write")
)]
pub fn swap_level(
    #[script_api(context)] world: &mut World,
    target: Entity,
    level: f32,
) -> Result<f32, NoLamp> {
    let old = self::level(world, target)?;
    let _ = world.insert(target, Lamp { level });
    Ok(old)
}

/// Turns the first lamp out, then panics.
#[script_api(call, path = "fixture::room::explode", attr(capability = "events"))]
pub fn explode(#[script_api(context)] world: &mut World) {
    if let Some(lamp) = first(world) {
        let _ = world.insert(lamp, Lamp { level: 0.0 });
    }
    panic!("a host function's bug");
}

/// The side across, or the same one when a lamp is named.
#[script_api(call, path = "fixture::room::across", attr(capability = "ui"))]
pub fn across(side: Side, lamp: Option<Entity>) -> Side {
    match (side, lamp) {
        (side, Some(_)) => side,
        (Side::Left, None) => Side::Right,
        (Side::Right, None) => Side::Left,
    }
}

/// NaNs no guest may see as they are.
#[script_api(call, path = "fixture::room::odd_nan", attr(capability = "log"))]
pub fn odd_nan() -> f32 {
    f32::from_bits(0xffc0_1234)
}

#[script_api(call, path = "fixture::room::odd_nan_wide", attr(capability = "log"))]
pub fn odd_nan_wide() -> f64 {
    f64::from_bits(0xfff8_0000_0000_1234)
}

/// Whether both are the canonical NaN.
#[script_api(call, path = "fixture::room::canonical", attr(capability = "log"))]
pub fn canonical(narrow: f32, wide: f64) -> bool {
    narrow.to_bits() == 0x7fc0_0000 && wide.to_bits() == 0x7ff8_0000_0000_0000
}

#[script_api(call, path = "fixture::room::long_error", attr(capability = "log"))]
pub fn long_error() -> Result<(), Long> {
    Err(Long)
}

#[script_api(call, path = "fixture::room::say", attr(capability = "log"))]
pub fn say(text: String) {
    let _ = text;
}

#[script_api(path = "fixture::room::not_callable", attr(capability = "log"))]
pub fn not_callable() {}

#[script_api(call, path = "fixture::room::ungrouped")]
pub fn ungrouped() {}

pub fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register_script_type::<Side>().unwrap();
    for info in [
        fn_info!(count),
        fn_info!(first),
        fn_info!(level),
        fn_info!(set_level),
        fn_info!(swap_level),
        fn_info!(explode),
        fn_info!(across),
        fn_info!(odd_nan),
        fn_info!(odd_nan_wide),
        fn_info!(canonical),
        fn_info!(long_error),
        fn_info!(say),
        fn_info!(not_callable),
        fn_info!(ungrouped),
    ] {
        registry.register_fn(info).unwrap();
    }
    registry
}

pub fn bindings() -> WasmBindings<World> {
    let mut bindings = WasmBindings::new(API);
    bindings
        .add_registry(&registry(), lend_self::<World>)
        .unwrap();
    bindings
}

fn guests() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/guests")
}

pub fn assemble(text: &str) -> Vec<u8> {
    wat::parse_str(text).unwrap_or_else(|err| panic!("{err}"))
}

/// The bytes of `tests/guests/<name>.wat`.
pub fn guest(name: &str) -> Vec<u8> {
    guest_with(name, &[])
}

/// As [`guest`], with each `(from, to)` replaced in the text first.
pub fn guest_with(name: &str, replace: &[(&str, &str)]) -> Vec<u8> {
    let path = guests().join(format!("{name}.wat"));
    let mut text =
        std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    for (from, to) in replace {
        assert!(text.contains(from), "{name} has no {from}");
        text = text.replace(from, to);
    }
    assemble(&text)
}

/// Every `.wat` under `tests/guests/<dir>`: its name and bytes, in name order.
pub fn guests_in(dir: &str) -> Vec<(String, Vec<u8>)> {
    let mut names: Vec<String> = std::fs::read_dir(guests().join(dir))
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".wat").map(str::to_string))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let bytes = guest(&format!("{dir}/{name}"));
            (name, bytes)
        })
        .collect()
}

pub fn grant(groups: &[CapabilityGroup]) -> CapabilityGrant {
    CapabilityGrant(groups.iter().copied().collect())
}

pub fn everything() -> CapabilityGrant {
    CapabilityGrant(BTreeSet::from(CapabilityGroup::ALL))
}

/// A manifest that asks for every group and has one system.
pub fn manifest(id: &str) -> ModManifest {
    ModManifest {
        id: id.into(),
        name: id.into(),
        version: "1.0.0".into(),
        api: "euc:game@0.1".into(),
        capabilities: BTreeSet::from(CapabilityGroup::ALL),
        systems: vec!["main".into()],
        memory_mb: None,
        deterministic: true,
    }
}

pub fn settings() -> WasmSettings {
    WasmSettings {
        max_memory_mb: 8,
        fuel_per_call: FUEL,
        ..WasmSettings::default()
    }
}

pub fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Lamp>();
    world.register_reflect::<Bystander>();
    world
}

/// The first entity a world spawns, which the guests name by its bits, `4294967296`.
pub fn lamp() -> Entity {
    Entity::from_bits(1 << 32).unwrap()
}

/// A world with the guest under test's lamp, the well-behaved guest's, and a bystander.
pub fn room() -> World {
    let mut world = new_world();
    for level in [1.0, 0.0] {
        let entity = world.spawn();
        world.insert(entity, Lamp { level }).unwrap();
    }
    let entity = world.spawn();
    world.insert(entity, Bystander { value: 7 }).unwrap();
    assert!(world.get::<Lamp>(lamp()).is_some());
    world
}

/// A host running the guest under test, then a well-behaved one that adds 1 to its own lamp each
/// tick.
pub struct Rig {
    pub host: WasmHost<World>,
    pub world: World,
    pub bindings: WasmBindings<World>,
    pub tick: u64,
    good_runs: u32,
}

impl Rig {
    pub fn new(settings: WasmSettings) -> Self {
        Self {
            host: WasmHost::new(settings, new_world()),
            world: room(),
            bindings: bindings(),
            tick: 0,
            good_runs: 0,
        }
    }

    /// Loads the guest under test with every group granted, then the well-behaved one.
    pub fn with_guest(settings: WasmSettings, bytes: &[u8]) -> (Self, ScriptModuleId) {
        let mut rig = Self::new(settings);
        let id = rig
            .load(bytes, &manifest("test"), &everything())
            .unwrap_or_else(|err| panic!("{err}"));
        rig.load_good();
        (rig, id)
    }

    pub fn load(
        &mut self,
        bytes: &[u8],
        manifest: &ModManifest,
        grant: &CapabilityGrant,
    ) -> Result<ScriptModuleId, WasmError> {
        self.host.load(bytes, manifest, grant, &self.bindings)
    }

    pub fn load_good(&mut self) {
        self.load(&guest("good"), &manifest("good"), &everything())
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// One tick. Whatever the guest under test did, the well-behaved one ran, the bystander is
    /// as it was, and the caller has its own world back.
    pub fn step(&mut self) -> WasmTickReport {
        let report = self
            .host
            .tick(&mut self.world, &TickEnv::fixed(self.tick, DT));
        self.tick += 1;
        self.good_runs += 1;
        self.check_the_rest();
        report
    }

    fn check_the_rest(&self) {
        let second = Entity::from_bits((1 << 32) | 1).unwrap();
        let third = Entity::from_bits((1 << 32) | 2).unwrap();
        assert_eq!(
            self.world.get::<Lamp>(second),
            Some(&Lamp {
                level: self.good_runs as f32
            }),
            "the well-behaved module did not run"
        );
        assert_eq!(
            self.world.get::<Bystander>(third),
            Some(&Bystander { value: 7 })
        );
    }

    /// The guest under test's lamp.
    pub fn level(&self) -> f32 {
        self.world.get::<Lamp>(lamp()).unwrap().level
    }

    pub fn status(&self, id: ScriptModuleId) -> &ModuleStatus {
        &self.host.modules().find(|m| m.id == id).unwrap().status
    }

    pub fn disabled(&self, id: ScriptModuleId) -> bool {
        matches!(self.status(id), ModuleStatus::Disabled { .. })
    }
}

/// Loads a guest that must not load, and returns why. The host still works afterwards.
pub fn refused(bytes: &[u8], manifest: &ModManifest, grant: &CapabilityGrant) -> WasmError {
    let mut rig = Rig::new(settings());
    let err = match rig.load(bytes, manifest, grant) {
        Ok(_) => panic!("it loaded"),
        Err(err) => err,
    };
    assert_eq!(rig.host.modules().count(), 0);
    rig.load_good();
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 1.0);
    err
}

/// Runs a guest for one tick, which must stop it, and returns why with the rig.
pub fn faulted(settings: WasmSettings, bytes: &[u8]) -> (WasmFault, Rig, ScriptModuleId) {
    let (mut rig, id) = Rig::with_guest(settings, bytes);
    let mut faults = rig.step().faults;
    assert_eq!(faults.len(), 1, "{faults:?}");
    let (who, fault) = faults.remove(0);
    assert_eq!(who, id);
    assert_eq!(rig.host.stats(id).unwrap().faults, 1);
    (fault, rig, id)
}
