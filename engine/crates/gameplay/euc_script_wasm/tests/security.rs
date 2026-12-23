//! What a hostile guest can try, one test per attack (ruling point 11). Each test runs beside a
//! well-behaved module and an unrelated component (`common::Rig`): the host returns, the other
//! module still runs that tick, and nothing the guest was not given changes. Each fails when the
//! check it names is removed.

mod common;

use common::*;
use euc_ecs::World;
use euc_script::{ApiVersion, FaultPolicy, TickEnv};
use euc_script_wasm::{
    CapabilityGroup, WasmError, WasmFault, WasmSettings, HOST_CALL_FUEL, MAX_MODULE_BYTES,
    MAX_RECURSION, MAX_TABLE_ELEMENTS,
};

/// A guest that imports function `name` of `module`.
fn importing(module: &str, name: &str) -> Vec<u8> {
    guest_with("import_only", &[("MODULE", module), ("NAME", name)])
}

fn unknown(module: &str, name: &str) -> WasmError {
    WasmError::UnknownImport {
        module: module.into(),
        name: name.into(),
    }
}

// Capabilities.

#[test]
fn an_ungranted_write_does_not_link() {
    let err = refused(
        &guest("writer"),
        &manifest("test"),
        &grant(&[CapabilityGroup::EcsRead]),
    );
    assert_eq!(
        err,
        WasmError::CapabilityDenied {
            group: CapabilityGroup::EcsWrite,
            function: "fixture-room-set-level".into(),
        }
    );
}

#[test]
fn an_undeclared_group_does_not_link() {
    let mut quiet = manifest("test");
    quiet.capabilities.remove(&CapabilityGroup::EcsWrite);
    let err = refused(&guest("writer"), &quiet, &everything());
    assert_eq!(
        err,
        WasmError::CapabilityUndeclared {
            group: CapabilityGroup::EcsWrite,
            function: "fixture-room-set-level".into(),
        }
    );
}

#[test]
fn a_granted_group_links_only_its_own_functions() {
    // `ecs-read` is granted, and the write is asked for through it.
    let module = "euc:game/ecs-read@0.1.0";
    for name in ["fixture-room-set-level", "fixture-room-explode"] {
        let err = refused(
            &importing(module, name),
            &manifest("test"),
            &grant(&[CapabilityGroup::EcsRead]),
        );
        assert_eq!(err, unknown(module, name));
    }
    // What the host lists as refused is not there either, in the group it names.
    let module = "euc:game/log@0.1.0";
    for name in ["fixture-room-say", "fixture-room-not-callable"] {
        let err = refused(&importing(module, name), &manifest("test"), &everything());
        assert_eq!(err, unknown(module, name));
    }
}

#[test]
fn wasi_and_unknown_imports_do_not_link() {
    for (module, name) in [
        ("wasi_snapshot_preview1", "fd_write"),
        ("wasi:cli/environment@0.2.0", "get-environment"),
        ("env", "abort"),
        ("euc:game/filesystem@0.1.0", "open"),
        ("euc:game/ecs-read", "fixture-room-count"),
        ("euc:game/ecs-read@0.1", "fixture-room-count"),
        ("euc:game/ecs-read@0.1.1", "fixture-room-count"),
        ("euc:game/ecs-read@0.1.0", "no-such-function"),
        ("evil:game/ecs-read@0.1.0", "fixture-room-count"),
    ] {
        let err = refused(&importing(module, name), &manifest("test"), &everything());
        assert_eq!(err, unknown(module, name));
    }
    // Only functions are imported, whatever they are called.
    for import in [
        r#"(memory 1)"#,
        r#"(global i32)"#,
        r#"(global (mut i32))"#,
        r#"(table 1 funcref)"#,
    ] {
        let err = refused(
            &guest_with(
                "import_only",
                &[
                    ("(func))", &format!("{import})")),
                    ("MODULE", "euc:game/ecs-read@0.1.0"),
                    ("NAME", "fixture-room-count"),
                ],
            ),
            &manifest("test"),
            &everything(),
        );
        assert!(
            matches!(err, WasmError::UnknownImport { .. } | WasmError::Invalid(_)),
            "{import}: {err}"
        );
    }
}

#[test]
fn a_wrong_signature_does_not_link() {
    let err = refused(&guest("wrong_signature"), &manifest("test"), &everything());
    assert_eq!(
        err,
        WasmError::Signature {
            name: "fixture-room-set-level".into(),
            want: "(i64, f32) -> (i32)".into(),
            found: "(i64, f64) -> (i32)".into(),
        }
    );
}

#[test]
fn a_wrong_api_version_does_not_link() {
    // The manifest asks for an API this host does not have.
    for (api, wanted) in [
        ("euc:game@0.2", ApiVersion::new(0, 2)),
        ("euc:game@1.1", ApiVersion::new(1, 1)),
    ] {
        let mut newer = manifest("test");
        newer.api = api.into();
        assert_eq!(
            refused(&guest("writer"), &newer, &everything()),
            WasmError::ApiVersion { wanted, host: API }
        );
    }
    // The manifest names this host's, and the module imports another.
    let err = refused(
        &importing("euc:game/ecs-read@0.2.0", "fixture-room-count"),
        &manifest("test"),
        &everything(),
    );
    assert_eq!(
        err,
        WasmError::ApiVersion {
            wanted: ApiVersion::new(0, 2),
            host: API,
        }
    );
}

// Memory.

/// The write whose result goes to `pointer` is refused before it changes the world.
fn bad_return_pointer(pointer: &str) {
    let (fault, rig, _) = faulted(
        settings(),
        &guest_with("return_pointer", &[("POINTER", pointer)]),
    );
    assert_eq!(
        fault,
        WasmFault::GuestMemory {
            what: "the return pointer"
        }
    );
    assert_eq!(rig.level(), 1.0);
}

#[test]
fn a_return_pointer_out_of_bounds_traps() {
    // The result is 12 bytes and the memory 65,536.
    for pointer in ["65528", "65536", "1000000"] {
        bad_return_pointer(pointer);
    }
    // The last place it fits.
    let bytes = guest_with("return_pointer", &[("POINTER", "65524")]);
    let (mut rig, _) = Rig::with_guest(settings(), &bytes);
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 9.0);
}

#[test]
fn a_return_pointer_that_wraps_traps() {
    for pointer in ["-4", "-12", "0x7ffffffc", "0x80000000"] {
        bad_return_pointer(pointer);
    }
}

#[test]
fn a_misaligned_return_pointer_traps() {
    for pointer in ["1", "2", "18"] {
        bad_return_pointer(pointer);
    }
}

#[test]
fn a_lying_realloc_traps() {
    // The text is "no lamp on 100v1", 16 bytes.
    for pointer in ["65521", "65536", "-1", "-16", "0x80000000"] {
        let (fault, ..) = faulted(
            settings(),
            &guest_with("realloc_lies", &[("POINTER", pointer)]),
        );
        assert_eq!(
            fault,
            WasmFault::GuestMemory {
                what: "what `cabi_realloc` returned"
            },
            "{pointer}"
        );
    }
}

#[test]
fn a_realloc_that_calls_an_import_traps() {
    let (fault, rig, _) = faulted(settings(), &guest("realloc_calls"));
    assert_eq!(
        fault,
        WasmFault::HostCall {
            function: "fixture::room::set_level".into(),
            message: "called while `cabi_realloc` was running".into(),
        }
    );
    assert_eq!(rig.level(), 1.0);
}

#[test]
fn a_realloc_that_grows_memory_is_safe() {
    let (mut rig, _) = Rig::with_guest(settings(), &guest("realloc_grows"));
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 16.0);
}

#[test]
fn guest_loads_out_of_bounds_trap() {
    for access in [
        "(drop (i32.load (i32.const 65533)))",
        "(drop (i64.load (i32.const -8)))",
        "(drop (i32.load8_u offset=4294967295 (i32.const -1)))",
        "(i32.store (i32.const 65536) (i32.const 1))",
        "(memory.fill (i32.const 65535) (i32.const 1) (i32.const 2))",
        "(memory.copy (i32.const 0) (i32.const 65535) (i32.const 2))",
    ] {
        let (fault, rig, _) = faulted(
            settings(),
            &guest_with("load_out_of_bounds", &[("ACCESS", access)]),
        );
        assert!(matches!(fault, WasmFault::Trap(_)), "{access}: {fault}");
        assert_eq!(rig.level(), 1.0);
    }
}

// Exhaustion.

#[test]
fn an_endless_loop_runs_out_of_fuel() {
    let (fault, rig, id) = faulted(settings(), &guest("endless_loop"));
    assert_eq!(fault, WasmFault::OutOfFuel);
    assert!(rig.host.stats(id).unwrap().fuel_last_tick > FUEL - 100);
}

#[test]
fn an_endless_loop_in_initialize_runs_out_of_fuel() {
    // Loading runs no guest code, so it returns; the first tick gives `_initialize` its fuel.
    let (fault, ..) = faulted(settings(), &guest("endless_initialize"));
    assert_eq!(fault, WasmFault::OutOfFuel);
}

#[test]
fn endless_host_calls_run_out_of_fuel() {
    let (fault, rig, id) = faulted(settings(), &guest("endless_host_calls"));
    assert_eq!(fault, WasmFault::OutOfFuel);
    let calls = rig.host.stats(id).unwrap().host_calls;
    assert!(calls > 100 && calls <= FUEL / HOST_CALL_FUEL + 1, "{calls}");
}

#[test]
fn deep_recursion_traps() {
    let (fault, rig, _) = faulted(settings(), &guest("recursion"));
    assert_eq!(fault, WasmFault::StackOverflow);
    assert!(rig.level() >= 900.0 && rig.level() <= MAX_RECURSION as f32);
}

#[test]
fn a_memory_bomb_stops_at_the_cap() {
    // 4 MiB, 64 pages: growing is charged by the byte, and 8 MiB is more than the fuel here buys.
    // `memory.grow` says no and the guest goes on.
    let four = WasmSettings {
        max_memory_mb: 4,
        ..settings()
    };
    let (mut rig, id) = Rig::with_guest(four, &guest("memory_bomb"));
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 64.0);
    assert_eq!(rig.host.stats(id).unwrap().memory_bytes, 4 << 20);
    // A manifest may ask for less.
    let mut small = manifest("test");
    small.memory_mb = Some(1);
    let mut rig = Rig::new(settings());
    rig.load(&guest("memory_bomb"), &small, &everything())
        .unwrap();
    rig.load_good();
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 16.0);
}

#[test]
fn a_start_memory_over_the_cap_is_refused() {
    for pages in ["129", "65536"] {
        let err = refused(
            &guest_with("start_memory", &[("PAGES", pages)]),
            &manifest("test"),
            &everything(),
        );
        assert!(
            matches!(&err, WasmError::Limit(why) if why.contains("starts with")),
            "{err}"
        );
    }
    // A manifest cannot raise its own limit.
    let mut greedy = manifest("test");
    greedy.memory_mb = Some(9);
    let err = refused(&guest("idle"), &greedy, &everything());
    assert!(
        matches!(&err, WasmError::Limit(why) if why.contains("9 MiB")),
        "{err}"
    );
}

#[test]
fn bulk_fill_is_charged() {
    let (fault, rig, _) = faulted(settings(), &guest("bulk_fill"));
    assert_eq!(fault, WasmFault::OutOfFuel);
    assert_eq!(rig.level(), 1.0);
}

#[test]
fn a_table_bomb_is_refused() {
    let over = (MAX_TABLE_ELEMENTS + 1).to_string();
    let err = refused(
        &guest_with("table_bomb", &[("ELEMENTS", &over)]),
        &manifest("test"),
        &everything(),
    );
    assert!(matches!(err, WasmError::Limit(_)), "{err}");
    // Growing one stops at the limit too.
    let bytes = guest_with("table_bomb", &[("ELEMENTS", "1")]);
    let (mut rig, _) = Rig::with_guest(settings(), &bytes);
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 9001.0);
}

#[test]
fn an_oversized_module_is_refused() {
    // A valid module, made too big by one custom section.
    let mut bytes = guest("idle");
    let body = MAX_MODULE_BYTES as u32;
    bytes.push(0);
    let mut left = body + 2;
    while left >= 0x80 {
        bytes.push(left as u8 | 0x80);
        left >>= 7;
    }
    bytes.push(left as u8);
    bytes.extend([1, b'x']);
    bytes.resize(bytes.len() + body as usize, 0);
    let err = refused(&bytes, &manifest("test"), &everything());
    assert_eq!(
        err,
        WasmError::TooLarge {
            bytes: bytes.len(),
            max: MAX_MODULE_BYTES,
        }
    );
}

// Bad input.

#[test]
fn disallowed_wasm_features_are_refused() {
    let cases = guests_in("refused");
    let names: Vec<&str> = cases.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "atomics",
            "custom_page_sizes",
            "exceptions",
            "extended_const",
            "function_references",
            "gc",
            "memory64",
            "multi_memory",
            "relaxed_simd",
            "shared_memory",
            "simd",
            "tail_call",
            "wide_arithmetic",
            "wide_table",
        ]
    );
    for (name, bytes) in cases {
        let err = refused(&bytes, &manifest("test"), &everything());
        // The validator's words, with where: the interpreter never saw it.
        assert!(
            matches!(&err, WasmError::Invalid(why) if why.contains("(at offset 0x")),
            "{name}: {err}"
        );
    }
}

#[test]
fn a_start_function_is_refused() {
    let err = refused(&guest("start_function"), &manifest("test"), &everything());
    assert!(
        matches!(&err, WasmError::Invalid(why) if why.contains("start")),
        "{err}"
    );
}

#[test]
fn a_component_is_refused_by_name() {
    let err = refused(&assemble("(component)"), &manifest("test"), &everything());
    assert_eq!(err, WasmError::Component);
    assert!(err.to_string().contains("supply the core module"));
}

#[test]
fn bytes_after_a_function_end_are_refused() {
    // One function whose body is `end nop end`. `wasmi` 2.0.6 panics on it in a build with debug
    // assertions, so the validator must refuse it first.
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend([1, 4, 1, 0x60, 0, 0, 3, 2, 1, 0]);
    bytes.extend([10, 6, 1, 4, 0, 0x0b, 0x01, 0x0b]);
    let err = refused(&bytes, &manifest("test"), &everything());
    assert!(matches!(err, WasmError::Invalid(_)), "{err}");
}

#[test]
fn a_count_larger_than_its_section_is_refused() {
    // Each section with four bytes: a count of a million, and one byte of items. The validator
    // would make room for a million before it found the rest missing.
    for section in [1, 2, 3, 4, 5, 6, 7, 9, 11, 13] {
        let mut bytes = b"\0asm\x01\0\0\0".to_vec();
        bytes.extend([section, 4, 0xc0, 0x84, 0x3d, 0]);
        let err = refused(&bytes, &manifest("test"), &everything());
        assert!(
            matches!(&err, WasmError::Invalid(why) if why.contains("says it holds 1000000 items")),
            "section {section}: {err}"
        );
    }
}

#[test]
fn a_group_of_types_is_refused_before_its_count_is_believed() {
    // One group that says it holds a million types, after a good function type.
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend([1, 8, 2, 0x60, 0, 0, 0x4e, 0xc0, 0x84, 0x3d]);
    let err = refused(&bytes, &manifest("test"), &everything());
    assert!(
        matches!(&err, WasmError::Invalid(why) if why.contains("a group of types")),
        "{err}"
    );
}

#[test]
fn a_refusal_repeats_little_of_what_the_module_says() {
    let long = "n".repeat(90_000);
    let twice = assemble(&format!(
        r#"(module (func $f) (export "{long}" (func $f)) (export "{long}" (func $f)))"#
    ));
    let mut systems = manifest("test");
    systems.systems = vec![long.clone(), long.clone()];
    let field = format!(r#"(id: "a", {}: 1)"#, &long[..40_000]);
    for err in [
        refused(&twice, &manifest("test"), &everything()),
        refused(&guest("good"), &systems, &everything()),
        euc_script_wasm::ModManifest::from_ron(&field).unwrap_err(),
    ] {
        assert!(
            err.to_string().len() < 400,
            "{} bytes",
            err.to_string().len()
        );
    }
    // A name cannot start a line of its own in a log, or drive a terminal.
    let err = refused(
        &importing("euc:game/x\\1b[2J\\nERROR forged", "y\\n"),
        &manifest("test"),
        &everything(),
    );
    assert!(!err.to_string().chars().any(char::is_control), "{err:?}");
}

#[test]
fn made_up_entities_are_harmless() {
    // Never spawned; a stale generation of a live index; the bystander, which has no lamp.
    for entity in ["4294967396", "8589934592", "-1", "4294967298"] {
        let bytes = guest_with("made_up_entities", &[("ENTITY", entity)]);
        let (mut rig, _) = Rig::with_guest(settings(), &bytes);
        assert_eq!(rig.step().faults, [], "{entity}");
        assert_eq!(rig.level(), 5.0, "{entity}");
    }
    // Bits that are no entity: an error where there is one to give, a trap where there is not.
    for entity in ["0", "7"] {
        let bytes = guest_with("made_up_entities", &[("ENTITY", entity)]);
        let (fault, rig, _) = faulted(settings(), &bytes);
        assert_eq!(
            fault,
            WasmFault::HostCall {
                function: "fixture::room::set_level".into(),
                message: format!("argument `target`: {entity} is no entity's bits"),
            }
        );
        assert_eq!(rig.level(), 1.0);
    }
    // A case that is not one of an enum's, or an option's, is not a value at all.
    for (side, whether, argument) in [("2", "0", "side"), ("-1", "0", "side"), ("0", "2", "lamp")] {
        let bytes = guest_with("bad_case", &[("SIDE", side), ("WHETHER", whether)]);
        let (fault, rig, _) = faulted(settings(), &bytes);
        assert!(
            matches!(&fault, WasmFault::HostCall { message, .. } if message.contains(argument)),
            "{fault}"
        );
        assert_eq!(rig.level(), 1.0);
    }
    let bytes = guest_with("bad_case", &[("SIDE", "0"), ("WHETHER", "0")]);
    let (mut rig, _) = Rig::with_guest(settings(), &bytes);
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 1.0);
}

// Faults.

/// The `traps` guest, trapping on ticks `from..to`.
fn traps(from: u64, to: u64) -> Vec<u8> {
    guest_with(
        "traps",
        &[("FROM", &from.to_string()), ("TO", &to.to_string())],
    )
}

fn policy(fault_policy: FaultPolicy) -> WasmSettings {
    WasmSettings {
        fault_policy,
        ..settings()
    }
}

/// Loads the `traps` guest with both its systems.
fn trapping(settings: WasmSettings, from: u64, to: u64) -> (Rig, euc_script::ScriptModuleId) {
    let mut rig = Rig::new(settings);
    let id = rig
        .load(&traps(from, to), &two_systems(), &everything())
        .unwrap();
    rig.load_good();
    (rig, id)
}

fn two_systems() -> euc_script_wasm::ModManifest {
    let mut manifest = manifest("test");
    manifest.systems = vec!["first".into(), "second".into()];
    manifest
}

#[test]
fn a_trapped_instance_is_never_reentered() {
    let (mut rig, id) = trapping(policy(FaultPolicy::SkipThisTick), 1, 3);
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 100.0);
    for _ in 0..2 {
        assert_eq!(rig.step().faults.len(), 1);
        // The second system did not run, and what the first wrote stays. On the second fault the
        // globals and memory had started again: the first system had run once in it.
        assert!(rig.level() == 4.0 || rig.level() == 1.0, "{}", rig.level());
        assert_eq!(rig.host.stats(id).unwrap().memory_bytes, 0);
    }
    assert_eq!(rig.level(), 1.0);
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 100.0);
}

#[test]
fn the_module_is_disabled_at_the_trap_limit() {
    let (mut rig, id) = trapping(settings(), 0, 1000);
    for fault in 1..=3 {
        assert!(!rig.disabled(id));
        assert_eq!(rig.step().faults.len(), 1);
        assert_eq!(rig.host.stats(id).unwrap().faults, fault);
    }
    assert!(rig.disabled(id));
    rig.world.insert(lamp(), Lamp { level: 50.0 }).unwrap();
    for _ in 0..5 {
        assert_eq!(rig.step().faults, []);
    }
    assert_eq!(rig.level(), 50.0);
    assert_eq!(rig.host.stats(id).unwrap().faults, 3);
}

#[test]
fn the_trap_window_is_counted_in_ticks() {
    // One second of 1/60 s ticks: 60. The third fault within it disables the module.
    let limits = WasmSettings {
        trap_window_s: 1,
        ..settings()
    };
    let disabled_after = |third: u64| {
        let (mut rig, id) = trapping(limits.clone(), 0, 1 << 40);
        for tick in [0, 30, third] {
            rig.tick = tick;
            assert_eq!(rig.step().faults.len(), 1);
        }
        rig.disabled(id)
    };
    assert!(disabled_after(59));
    assert!(!disabled_after(60));
}

#[test]
fn skip_this_tick_never_disables() {
    let (mut rig, id) = trapping(policy(FaultPolicy::SkipThisTick), 0, 1 << 40);
    for _ in 0..20 {
        assert_eq!(rig.step().faults.len(), 1);
        assert!(!rig.disabled(id));
    }
    assert_eq!(rig.host.stats(id).unwrap().faults, 20);
}

#[test]
fn reload_last_good_rolls_back_once() {
    let mut rig = Rig::new(policy(FaultPolicy::ReloadLastGood));
    let id = rig
        .load(&guest("writer"), &two_systems(), &everything())
        .unwrap();
    rig.load_good();
    rig.step();
    let version = |rig: &Rig| rig.host.modules().next().unwrap().version;
    assert_eq!(version(&rig), 1);
    rig.host
        .reload(
            id,
            &traps(0, 1 << 40),
            &two_systems(),
            &everything(),
            &rig.bindings,
        )
        .unwrap();
    assert_eq!(rig.step().faults.len(), 1);
    assert_eq!(rig.level(), 1.0);
    assert!(!rig.disabled(id));
    // Back on the version from before.
    assert_eq!(rig.step().faults, []);
    assert_eq!(rig.level(), 5.0);
    assert_eq!(version(&rig), 3);

    // With nothing to go back to, a fault disables.
    let (mut rig, id) = trapping(policy(FaultPolicy::ReloadLastGood), 0, 1000);
    assert_eq!(rig.step().faults.len(), 1);
    assert!(rig.disabled(id));

    // Going back does not give back a capability the reload took away.
    let mut rig = Rig::new(policy(FaultPolicy::ReloadLastGood));
    let id = rig
        .load(&guest("writer"), &manifest("test"), &everything())
        .unwrap();
    rig.load_good();
    rig.step();
    let read = grant(&[CapabilityGroup::EcsRead]);
    rig.host
        .reload(
            id,
            &guest("endless_loop"),
            &manifest("test"),
            &read,
            &rig.bindings,
        )
        .unwrap();
    rig.world.insert(lamp(), Lamp { level: 1.0 }).unwrap();
    assert_eq!(rig.step().faults.len(), 1);
    assert!(rig.disabled(id));
    rig.step();
    assert_eq!(rig.level(), 1.0);
}

#[test]
fn a_panicking_host_function_restores_the_world_and_disables() {
    for fault_policy in [
        FaultPolicy::DisableModule,
        FaultPolicy::SkipThisTick,
        FaultPolicy::ReloadLastGood,
    ] {
        let entities = room().entities().count();
        // `step`, inside, checks that the caller has its own world back.
        let (fault, mut rig, id) = faulted(policy(fault_policy), &guest("explode"));
        assert_eq!(fault, WasmFault::Panic("a host function's bug".into()));
        assert_eq!(rig.world.entities().count(), entities);
        assert_eq!(rig.level(), 0.0);
        assert!(rig.disabled(id));
        assert_eq!(rig.step().faults, []);
    }
}

#[test]
fn the_caller_gets_its_own_context_back_every_way_out() {
    // A context the host cannot confuse with its spare.
    let mut host = euc_script_wasm::WasmHost::new(settings(), new_world());
    let mut worlds: Vec<World> = Vec::new();
    for name in ["writer", "endless_loop", "explode"] {
        host.load(&guest(name), &manifest(name), &everything(), &bindings())
            .unwrap();
        worlds.push(room());
    }
    for (tick, world) in worlds.iter_mut().enumerate() {
        host.tick(world, &TickEnv::fixed(tick as u64, DT));
        assert_eq!(world.entities().count(), 3);
    }
}
