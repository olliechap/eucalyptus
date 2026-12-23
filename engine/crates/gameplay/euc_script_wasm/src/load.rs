//! Every check a module passes before any of its code runs (ruling point 5), in order, and the
//! instance it runs in.

use std::any::Any;
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use euc_script::wit::{CapabilityGroup, RUN_SYSTEM, WIT_PACKAGE};
use euc_script::ApiVersion;
use wasmi::errors::{ErrorKind, InstantiationError};
use wasmi::{
    CompilationMode, Config, EnforcedLimits, Engine, ExternType, FuncType, Linker, Module, Store,
    StoreLimitsBuilder, TypedFunc, ValType,
};
use wasmparser::{BinaryReader, Parser, Payload, Validator, WasmFeatures};

use crate::abi::FlatSignature;
use crate::bindings::{GuestState, HostFunction};
use crate::error::{panic_text, short};
use crate::manifest::parse_version;
use crate::{
    CapabilityGrant, ModManifest, WasmBindings, WasmError, WasmSettings, MAX_MODULE_BYTES,
    MAX_RECURSION, MAX_TABLE_ELEMENTS, MAX_VALUE_STACK_BYTES,
};

const MEMORY: &str = "memory";
const REALLOC: &str = "cabi_realloc";
const INITIALIZE: &str = "_initialize";
const PAGE_BYTES: u64 = 64 << 10;

/// The WebAssembly a module may use: 1.0 and the finished additions every compiler emits by
/// default. Anything else (SIMD, threads, tail calls, 64-bit or several memories, exceptions,
/// GC) is refused before the interpreter sees it.
const FEATURES: WasmFeatures = WasmFeatures::WASM1
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::REFERENCE_TYPES);

/// The interpreter as every module runs on it. Each choice is fixed, because changing one
/// changes fuel totals and trap points.
///
/// Each loaded version gets an engine of its own: `wasmi` keeps every module it compiled until the
/// engine drops, so one engine for the host would keep each refused, replaced and unloaded module.
/// The version's module, linker and stores hold it.
fn engine() -> Engine {
    let mut config = Config::default();
    config
        .consume_fuel(true)
        // Lazy translation would be charged to the guest's fuel.
        .compilation_mode(CompilationMode::Eager)
        .enforced_limits(EnforcedLimits::strict())
        .allow_start_fn(false);
    config.set_max_recursion_depth(MAX_RECURSION);
    config.set_max_stack_height(MAX_VALUE_STACK_BYTES);
    Engine::new(&config)
}

/// A checked and linked module: what an instance is made from.
pub(crate) struct Program<C> {
    pub name: String,
    pub api: ApiVersion,
    pub systems: u32,
    /// The groups in both the manifest and the grant.
    pub groups: BTreeSet<CapabilityGroup>,
    module: Module,
    linker: Linker<GuestState<C>>,
    memory_cap: usize,
}

/// One instance. After a fault it is dropped, never entered again.
pub(crate) struct Guest<C> {
    pub store: Store<GuestState<C>>,
    pub run: TypedFunc<(i32, i64, f64), ()>,
    /// The module's `_initialize`, until the first tick takes it.
    pub init: Option<TypedFunc<(), ()>>,
}

/// Checks `bytes`, links them, and makes the first instance. Runs no guest code.
pub(crate) fn load<C: Any>(
    settings: &WasmSettings,
    bytes: &[u8],
    manifest: &ModManifest,
    grant: &CapabilityGrant,
    bindings: &WasmBindings<C>,
) -> Result<(Program<C>, Guest<C>), WasmError> {
    if bytes.len() > MAX_MODULE_BYTES {
        return Err(WasmError::TooLarge {
            bytes: bytes.len(),
            max: MAX_MODULE_BYTES,
        });
    }
    let api = manifest.check()?;
    if !bindings.version().supports(api) {
        return Err(WasmError::ApiVersion {
            wanted: api,
            host: bindings.version(),
        });
    }
    let memory_mb = manifest.memory_mb.unwrap_or(settings.max_memory_mb);
    if memory_mb > settings.max_memory_mb {
        return Err(WasmError::Limit(format!(
            "the manifest asks for {memory_mb} MiB of memory, more than the {} allowed",
            settings.max_memory_mb
        )));
    }
    let memory_cap = u64::from(memory_mb) << 20;
    catch_unwind(AssertUnwindSafe(|| {
        check_bytes(bytes)?;
        let engine = engine();
        let module = Module::new(&engine, bytes).map_err(invalid)?;
        let groups = manifest
            .capabilities
            .intersection(&grant.0)
            .copied()
            .collect();
        let (linker, gives_text) = link(&engine, &module, manifest, api, &groups, bindings)?;
        check_exports(&module, gives_text, memory_cap)?;
        let program = Program {
            name: manifest.name.clone(),
            api,
            // At most `MAX_SYSTEMS`.
            systems: manifest.systems.len() as u32,
            groups,
            module,
            linker,
            memory_cap: usize::try_from(memory_cap).unwrap_or(usize::MAX),
        };
        let guest = program.instantiate()?;
        Ok((program, guest))
    }))
    .unwrap_or_else(|payload| Err(WasmError::Panicked(panic_text(payload))))
}

fn invalid(err: wasmi::Error) -> WasmError {
    WasmError::Invalid(short(&err.to_string()))
}

/// The validator runs before the interpreter's own: it is stricter, and `wasmi` 2.0.6 panics on
/// some bytes that it refuses.
fn check_bytes(bytes: &[u8]) -> Result<(), WasmError> {
    if Parser::is_component(bytes) {
        return Err(WasmError::Component);
    }
    check_counts(bytes)?;
    Validator::new_with_features(FEATURES)
        .validate_all(bytes)
        .map(drop)
        .map_err(|err| WasmError::Invalid(short(&err.to_string())))
}

/// Refuses a count larger than the bytes behind it. The validator makes room for as many items as
/// a section or a group of types says it holds before it reads the first, so a module of 40 bytes
/// could ask for tens of megabytes; after this, what it asks for is in proportion to the module.
fn check_counts(bytes: &[u8]) -> Result<(), WasmError> {
    for payload in Parser::new(0).parse_all(bytes) {
        // What does not parse is the validator's to report.
        let Ok(payload) = payload else { break };
        let (count, range) = match &payload {
            Payload::TypeSection(section) => (section.count(), section.range()),
            Payload::ImportSection(section) => (section.count(), section.range()),
            Payload::FunctionSection(section) => (section.count(), section.range()),
            Payload::TableSection(section) => (section.count(), section.range()),
            Payload::MemorySection(section) => (section.count(), section.range()),
            Payload::TagSection(section) => (section.count(), section.range()),
            Payload::GlobalSection(section) => (section.count(), section.range()),
            Payload::ExportSection(section) => (section.count(), section.range()),
            Payload::ElementSection(section) => (section.count(), section.range()),
            Payload::DataSection(section) => (section.count(), section.range()),
            // The parser refuses a code section with another count than the function section's.
            _ => continue,
        };
        let size = range.end - range.start;
        if u64::from(count) > size {
            return Err(WasmError::Invalid(format!(
                "a section of {size} bytes says it holds {count} items"
            )));
        }
        if let Payload::TypeSection(section) = &payload {
            let start = usize::try_from(section.range().start).unwrap_or(usize::MAX);
            let end = usize::try_from(section.range().end).unwrap_or(usize::MAX);
            check_types(bytes.get(start..end).unwrap_or_default())?;
        }
    }
    Ok(())
}

/// Refuses a group of types, which belongs to a feature that is off: it has a count of its own,
/// that [`check_counts`] does not see. The validator refuses the other kinds but a function's, and
/// stops there.
fn check_types(section: &[u8]) -> Result<(), WasmError> {
    const GROUP: u8 = 0x4e;
    const FUNCTION: u8 = 0x60;
    let mut reader = BinaryReader::new(section, 0);
    let count = reader.read_var_u32().unwrap_or(0);
    for _ in 0..count {
        match reader.read_u8() {
            Ok(GROUP) => {
                return Err(WasmError::Invalid(
                    "a group of types needs the gc proposal".into(),
                ))
            }
            Ok(FUNCTION) if reader.read::<wasmparser::FuncType>().is_ok() => {}
            _ => break,
        }
    }
    Ok(())
}

/// Links each function the module imports, and nothing else. Also whether one of them returns
/// text.
fn link<C: Any>(
    engine: &Engine,
    module: &Module,
    manifest: &ModManifest,
    api: ApiVersion,
    groups: &BTreeSet<CapabilityGroup>,
    bindings: &WasmBindings<C>,
) -> Result<(Linker<GuestState<C>>, bool), WasmError> {
    let mut linker = Linker::new(engine);
    let mut linked = BTreeSet::new();
    let mut gives_text = false;
    for import in module.imports() {
        let (from, name) = (import.module(), import.name());
        let unknown = || WasmError::UnknownImport {
            module: short(from),
            name: short(name),
        };
        let ExternType::Func(ty) = import.ty() else {
            return Err(unknown());
        };
        let (group, version) = interface(from).ok_or_else(unknown)?;
        if !manifest.capabilities.contains(&group) {
            return Err(WasmError::CapabilityUndeclared {
                group,
                function: short(name),
            });
        }
        if !groups.contains(&group) {
            return Err(WasmError::CapabilityDenied {
                group,
                function: short(name),
            });
        }
        if version != api {
            return Err(WasmError::ApiVersion {
                wanted: version,
                host: api,
            });
        }
        let function = bindings.function(group, name).ok_or_else(unknown)?;
        let want = func_type(&function.signature);
        if *ty != want {
            return Err(WasmError::Signature {
                name: short(name),
                want: describe(&want),
                found: describe(ty),
            });
        }
        gives_text |= function.returns_text();
        // A module may import one function twice.
        if linked.insert((group, name)) {
            let function: Arc<HostFunction<C>> = Arc::clone(function);
            linker
                .func_new(from, name, want, move |caller, args, results| {
                    function.enter(caller, args, results)
                })
                .map_err(|err| WasmError::Invalid(err.to_string()))?;
        }
    }
    Ok((linker, gives_text))
}

/// The group and version of `euc:game/<group>@MAJOR.MINOR.0`.
fn interface(module: &str) -> Option<(CapabilityGroup, ApiVersion)> {
    let (group, version) = module
        .strip_prefix(WIT_PACKAGE)?
        .strip_prefix('/')?
        .split_once('@')?;
    let version = parse_version(version.strip_suffix(".0")?)?;
    Some((CapabilityGroup::parse(group)?, version))
}

fn check_exports(module: &Module, gives_text: bool, memory_cap: u64) -> Result<(), WasmError> {
    match module.get_export(MEMORY) {
        Some(ExternType::Memory(memory)) => {
            let start = memory.minimum().saturating_mul(PAGE_BYTES);
            if start > memory_cap {
                return Err(WasmError::Limit(format!(
                    "the module starts with {start} bytes of memory, more than the {memory_cap} \
                     allowed"
                )));
            }
        }
        _ => return Err(WasmError::MissingExport(MEMORY)),
    }
    let i32 = ValType::I32;
    let functions = [
        (
            RUN_SYSTEM,
            FuncType::new([i32, ValType::I64, ValType::F64], []),
            true,
        ),
        (REALLOC, FuncType::new([i32; 4], [i32]), gives_text),
        (INITIALIZE, FuncType::new([], []), false),
    ];
    for (name, want, required) in functions {
        match module.get_export(name) {
            None if required => return Err(WasmError::MissingExport(name)),
            None => {}
            Some(ExternType::Func(found)) if found == want => {}
            // Named like the canonical ABI's allocator, but never called.
            Some(_) if name == REALLOC && !gives_text => {}
            Some(found) => {
                return Err(WasmError::Signature {
                    name: name.to_string(),
                    want: describe(&want),
                    found: match &found {
                        ExternType::Func(ty) => describe(ty),
                        _ => "not a function".to_string(),
                    },
                })
            }
        }
    }
    Ok(())
}

fn func_type(signature: &FlatSignature) -> FuncType {
    FuncType::new(
        signature.params.iter().map(|ty| ty.val_type()),
        signature.results.iter().map(|ty| ty.val_type()),
    )
}

fn describe(ty: &FuncType) -> String {
    let list = |types: &[ValType]| {
        let names: Vec<String> = types
            .iter()
            .map(|ty| format!("{ty:?}").to_ascii_lowercase())
            .collect();
        names.join(", ")
    };
    format!("({}) -> ({})", list(ty.params()), list(ty.results()))
}

impl<C: Any> Program<C> {
    /// A fresh instance with empty memory. Runs no guest code: a start function was refused.
    pub(crate) fn instantiate(&self) -> Result<Guest<C>, WasmError> {
        let limits = StoreLimitsBuilder::new()
            .instances(1)
            .memories(1)
            .tables(1)
            .table_elements(MAX_TABLE_ELEMENTS)
            .memory_size(self.memory_cap)
            .build();
        let state = GuestState {
            ctx: None,
            limits,
            memory: None,
            realloc: None,
            in_realloc: false,
            host_calls: 0,
        };
        let mut store = Store::new(self.linker.engine(), state);
        store.limiter(|state| &mut state.limits);
        let instance = self
            .linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|err| match err.kind() {
                ErrorKind::Instantiation(
                    InstantiationError::TooManyInstances
                    | InstantiationError::TooManyTables
                    | InstantiationError::TooManyMemories
                    | InstantiationError::FailedToInstantiateMemory(_)
                    | InstantiationError::FailedToInstantiateTable(_),
                ) => WasmError::Limit(err.to_string()),
                _ => invalid(err),
            })?;
        let run = instance
            .get_typed_func(&store, RUN_SYSTEM)
            .map_err(invalid)?;
        // Both were type checked, so an error here is an allocator nothing linked needs.
        let init = instance.get_typed_func(&store, INITIALIZE).ok();
        let realloc = instance.get_typed_func(&store, REALLOC).ok();
        let memory = instance.get_memory(&store, MEMORY);
        let state = store.data_mut();
        state.realloc = realloc;
        state.memory = memory;
        Ok(Guest { store, run, init })
    }
}
