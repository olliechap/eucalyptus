//! The host's API: what a module may be loaded with, hot reload, turning modules on and off,
//! what the host reports, and how values cross.

mod common;

use common::*;
use euc_reflect::settings::SettingValue;
use euc_reflect::{fn_info, script_api, TypeRegistry};
use euc_script::{lend_self, ApiVersion, FaultPolicy, ModuleStatus, ScriptModuleId};
use euc_script_wasm::abi::FlatType;
use euc_script_wasm::{CapabilityGroup, WasmBindings, WasmError, WasmHost, WasmSettings};

#[test]
fn bindings_list_what_no_guest_can_call() {
    let bindings = bindings();
    let refused: Vec<(&str, &str)> = bindings
        .refused()
        .iter()
        .map(|(path, why)| (path.as_str(), why.as_str()))
        .collect();
    assert_eq!(refused.len(), 3, "{refused:?}");
    assert_eq!(refused[0].0, "fixture::room::not_callable");
    assert!(refused[0].1.contains("#[script_api(call)]"));
    assert_eq!(refused[1].0, "fixture::room::say");
    assert!(refused[1].1.contains("SCRIPT-34"), "{}", refused[1].1);
    assert_eq!(refused[2].0, "fixture::room::ungrouped");
    assert!(refused[2].1.contains("no capability group"));
}

#[test]
fn a_second_registry_with_a_bound_function_changes_nothing() {
    let mut bindings = bindings();
    let before = format!("{bindings:?}");
    let err = bindings
        .add_registry(&registry(), lend_self::<euc_ecs::World>)
        .unwrap_err();
    assert!(matches!(err, WasmError::Binding(_)), "{err}");
    assert_eq!(format!("{bindings:?}"), before);
}

/// Bound by the test below only, so its pins are that test's.
#[script_api(call, path = "fixture::pins::poke", attr(capability = "log"))]
pub fn poke() {}

#[test]
fn a_loaded_module_keeps_its_functions_pinned() {
    let pins = || {
        euc_kernel::code_pin::any()
            .iter()
            .filter(|name| name.contains("fixture::pins::poke"))
            .count()
    };
    let mut registry = TypeRegistry::new();
    registry.register_fn(fn_info!(poke)).unwrap();
    let mut bindings = WasmBindings::new(API);
    bindings
        .add_registry(&registry, lend_self::<euc_ecs::World>)
        .unwrap();
    let mut host = WasmHost::new(settings(), new_world());
    let guest = guest_with(
        "import_only",
        &[
            ("MODULE", "euc:game/log@0.1.0"),
            ("NAME", "fixture-pins-poke"),
        ],
    );
    let id = host
        .load(&guest, &manifest("test"), &everything(), &bindings)
        .unwrap();
    // The thunk, its description and the lender. The module holds them without the bindings.
    assert_eq!(pins(), 3);
    drop(bindings);
    assert_eq!(pins(), 3);
    host.unload(id).unwrap();
    assert_eq!(pins(), 0);
}

#[test]
fn signatures_are_flat() {
    use FlatType::{F32, I32, I64};
    let bindings = bindings();
    let of = |group, name| {
        let signature = bindings.signature(group, name).unwrap();
        (signature.params.clone(), signature.results.clone())
    };
    // `result<f32, string>` through a return pointer.
    assert_eq!(
        of(CapabilityGroup::EcsRead, "fixture-room-level"),
        (vec![I64, I32], vec![])
    );
    assert_eq!(
        of(CapabilityGroup::EcsWrite, "fixture-room-set-level"),
        (vec![I64, F32], vec![I32])
    );
    assert_eq!(
        of(CapabilityGroup::Ui, "fixture-room-across"),
        (vec![I32, I32, I64], vec![I32])
    );
    assert!(bindings
        .signature(CapabilityGroup::EcsWrite, "fixture-room-level")
        .is_none());
}

#[test]
fn a_module_needs_its_exports() {
    let load = |replace: &[(&str, &str)], name: &str| {
        refused(&guest_with(name, replace), &manifest("test"), &everything())
    };
    assert_eq!(
        load(&[("(export \"memory\")", "")], "idle"),
        WasmError::MissingExport("memory")
    );
    assert_eq!(
        load(&[("run-system", "run")], "idle"),
        WasmError::MissingExport("run-system")
    );
    // The error text of `swap_level` has nowhere to go.
    assert_eq!(
        load(
            &[("cabi_realloc", "alloc"), ("POINTER", "16")],
            "return_pointer"
        ),
        WasmError::MissingExport("cabi_realloc")
    );
    for (find, with, name) in [
        ("(param i32 i64 f64)", "(param i32 i64)", "run-system"),
        (
            "(func (export \"run-system\")",
            "(func (export \"_initialize\") (param i32))\n(func (export \"run-system\")",
            "_initialize",
        ),
    ] {
        let err = load(&[(find, with)], "idle");
        assert!(
            matches!(&err, WasmError::Signature { name: found, .. } if found == name),
            "{err}"
        );
    }
}

#[test]
fn a_reload_swaps_on_the_next_tick_and_an_error_keeps_the_old_module() {
    let (mut rig, id) = Rig::with_guest(settings(), &guest("writer"));
    rig.host.set_content_hash(id, [1; 32]).unwrap();
    rig.step();
    let info = rig.host.modules().next().unwrap();
    assert_eq!((info.version, info.content_hash), (1, Some([1; 32])));

    // Refused bytes, a refused manifest and another module's manifest change nothing.
    let mut other = manifest("test");
    for (bytes, manifest) in [
        (b"junk".to_vec(), manifest("test")),
        (guest("idle"), manifest("someone-else")),
        (guest("idle"), {
            other.api = "euc:game@9.0".into();
            other
        }),
    ] {
        rig.host
            .reload(id, &bytes, &manifest, &everything(), &rig.bindings)
            .unwrap_err();
    }
    rig.world.insert(lamp(), Lamp { level: 1.0 }).unwrap();
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 5.0);

    rig.host
        .reload(
            id,
            &guest("idle"),
            &manifest("test"),
            &everything(),
            &rig.bindings,
        )
        .unwrap();
    rig.host.set_content_hash(id, [2; 32]).unwrap();
    let info = rig.host.modules().next().unwrap();
    assert_eq!((info.version, info.content_hash), (1, Some([1; 32])));
    rig.world.insert(lamp(), Lamp { level: 1.0 }).unwrap();
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 1.0);
    let info = rig.host.modules().next().unwrap();
    assert_eq!((info.version, info.content_hash), (2, Some([2; 32])));
}

#[test]
fn modules_are_turned_off_and_on_and_unloaded() {
    let (mut rig, id) = Rig::with_guest(settings(), &guest("writer"));
    assert!(id.0 >= 1 << 32);
    assert_eq!(rig.status(id), &ModuleStatus::Loaded);
    rig.host.set_enabled(id, false).unwrap();
    rig.step();
    assert_eq!(rig.level(), 1.0);
    assert!(rig.disabled(id));
    rig.host.set_enabled(id, true).unwrap();
    rig.step();
    assert_eq!(rig.level(), 5.0);
    assert_eq!(rig.status(id), &ModuleStatus::Running);
    assert_eq!(rig.host.stats(id).unwrap().ticks, 1);

    rig.host.unload(id).unwrap();
    let gone = WasmError::UnknownModule(id);
    assert_eq!(rig.host.unload(id), Err(gone.clone()));
    assert_eq!(rig.host.set_enabled(id, true), Err(gone.clone()));
    assert_eq!(rig.host.set_content_hash(id, [0; 32]), Err(gone.clone()));
    assert_eq!(
        rig.host.reload(
            id,
            &guest("idle"),
            &manifest("test"),
            &everything(),
            &rig.bindings
        ),
        Err(gone)
    );
    assert!(rig.host.stats(id).is_none());
    rig.step();
    assert!(rig.host.stats(ScriptModuleId(0)).is_none());
}

#[test]
fn turning_a_faulted_module_on_forgets_its_faults() {
    let limits = WasmSettings {
        trap_limit: 2,
        ..settings()
    };
    let (mut rig, id) = Rig::with_guest(limits, &guest("endless_loop"));
    for _ in 0..2 {
        rig.step();
        assert!(!rig.disabled(id));
        rig.step();
        assert!(rig.disabled(id));
        rig.host.set_enabled(id, true).unwrap();
    }
}

#[test]
fn only_groups_in_both_the_manifest_and_the_grant_are_reported() {
    let mut rig = Rig::new(settings());
    let mut asks = manifest("test");
    asks.capabilities = [CapabilityGroup::EcsWrite, CapabilityGroup::Log].into();
    rig.load(
        &guest("writer"),
        &asks,
        &grant(&[CapabilityGroup::EcsWrite, CapabilityGroup::EcsRead]),
    )
    .unwrap();
    let info = rig.host.modules().next().unwrap();
    assert_eq!(info.groups, [CapabilityGroup::EcsWrite].into());
    assert_eq!(info.api, ApiVersion::new(0, 1));
}

#[test]
fn a_host_that_supports_an_older_api_links_it() {
    let mut rig = Rig::new(settings());
    let mut newer = WasmBindings::new(ApiVersion::new(0, 3));
    newer
        .add_registry(&registry(), lend_self::<euc_ecs::World>)
        .unwrap();
    rig.host
        .load(&guest("writer"), &manifest("test"), &everything(), &newer)
        .unwrap();
}

#[test]
fn error_text_is_cut_at_a_character_and_charged() {
    let (mut rig, id) = Rig::with_guest(settings(), &guest("long_error"));
    assert_eq!(rig.step().faults, []);
    // 2,001 bytes; byte 1,024 is inside a character.
    assert_eq!(rig.level(), 1023.0);
    let stats = rig.host.stats(id).unwrap();
    assert!(stats.fuel_last_tick > 1000 + 1023, "{stats:?}");
}

#[test]
fn settings_out_of_range_keep_their_defaults() {
    assert_eq!(
        WasmSettings::from_settings(|_| None),
        WasmSettings::default()
    );
    let read = |value: i64| {
        WasmSettings::from_settings(|key| {
            (key != "script.fault_policy").then_some(SettingValue::Int(value))
        })
    };
    assert_eq!(read(-1), WasmSettings::default());
    assert_eq!(read(i64::MAX), WasmSettings::default());
    let read = WasmSettings::from_settings(|key| {
        Some(match key {
            "script.wasm.max_memory_mb" => SettingValue::Int(32),
            "script.wasm.fuel_per_call" => SettingValue::Int(20_000),
            "script.wasm.trap_limit" => SettingValue::Int(5),
            "script.wasm.trap_window_s" => SettingValue::Int(10),
            "script.fault_policy" => SettingValue::Text("skip_this_tick".into()),
            _ => return None,
        })
    });
    assert_eq!(
        read,
        WasmSettings {
            max_memory_mb: 32,
            fuel_per_call: 20_000,
            trap_limit: 5,
            trap_window_s: 10,
            fault_policy: FaultPolicy::SkipThisTick,
        }
    );
}
