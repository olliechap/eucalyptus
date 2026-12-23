//! The host functions a guest can be linked to, and one call through the boundary.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use euc_kernel::code_pin::CodePin;
use euc_reflect::{
    CallError, CallFrame, FnInfo, Pass, Receiver, ReflectError, TypeRegistry, Value,
};
use euc_script::wit::{capability_group, wit_name, CapabilityGroup};
use euc_script::{ApiVersion, LendContext};
use wasmi::{AsContextMut, Caller, Memory, StoreLimits, TypedFunc, Val};

use crate::abi::{guest_range, AbiType, Bad, FlatSignature, ReturnShape, MAX_FLAT_PARAMS};
use crate::error::{cut, panic_text};
use crate::{WasmError, WasmFault, HOST_CALL_FUEL, MAX_ERROR_TEXT_BYTES};

/// What one instance's store holds beside the guest.
pub(crate) struct GuestState<C> {
    /// The caller's context, only while the guest runs.
    pub ctx: Option<C>,
    pub limits: StoreLimits,
    /// The guest's exported memory and `cabi_realloc`, set once it is instantiated.
    pub memory: Option<Memory>,
    pub realloc: Option<TypedFunc<(i32, i32, i32, i32), i32>>,
    /// `cabi_realloc` is running for the host, so no import may be called.
    pub in_realloc: bool,
    pub host_calls: u64,
}

/// One reflected function as a guest's import.
pub(crate) struct HostFunction<C> {
    pub path: String,
    pub name: String,
    pub group: CapabilityGroup,
    pub signature: FlatSignature,
    params: Vec<(String, AbiType)>,
    ret: ReturnShape,
    info: &'static FnInfo,
    lend: LendContext<C>,
    /// The function's thunk, its description and the lender may be a plugin library's.
    _pins: [CodePin; 3],
}

impl<C: Any> HostFunction<C> {
    fn new(info: &'static FnInfo, lend: LendContext<C>) -> Result<Self, String> {
        let path = info.path();
        let Some(call) = info.call else {
            return Err("it is not marked `#[script_api(call)]`, so no host can link it".into());
        };
        if info.receiver != Receiver::None {
            return Err("it is a method, and a guest has no receiver to pass".into());
        }
        let group = capability_group(info)?;
        let name = wit_name(&path).ok_or("its path has no WIT name")?;
        let mut params = Vec::with_capacity(info.params.len());
        for param in info.params {
            if param.pass == Pass::Mut {
                return Err(format!(
                    "parameter `{}` is `&mut`, and a guest passes copies",
                    param.name
                ));
            }
            let ty = AbiType::of(param.param_type())
                .map_err(|why| format!("parameter `{}`: {why}", param.name))?;
            params.push((param.name.to_string(), ty));
        }
        let flat: usize = params.iter().map(|(_, ty)| ty.flat().len()).sum();
        if flat > MAX_FLAT_PARAMS {
            return Err(format!(
                "its parameters are {flat} flat values, more than {MAX_FLAT_PARAMS}"
            ));
        }
        let ok = match &info.ret {
            Some(ret) => {
                Some(AbiType::of(ret.param_type()).map_err(|why| format!("its return: {why}"))?)
            }
            None => None,
        };
        let ret = ReturnShape::new(ok, info.fallible);
        let holder = format!("WASM host function `{path}`");
        Ok(Self {
            signature: ret.signature(&params),
            name,
            group,
            params,
            ret,
            info,
            lend,
            _pins: [
                CodePin::new(holder.clone(), call as usize),
                CodePin::new(holder.clone(), std::ptr::from_ref(info) as usize),
                CodePin::new(holder, lend as usize),
            ],
            path,
        })
    }

    /// Whether its result can hold text, which the host writes where `cabi_realloc` says.
    pub(crate) fn returns_text(&self) -> bool {
        self.ret.fallible
    }

    fn fault(&self, message: impl Into<String>) -> WasmFault {
        WasmFault::HostCall {
            function: self.path.clone(),
            message: message.into(),
        }
    }

    /// The guest called this function. Every error stops the guest.
    ///
    /// A panic stops here and goes on as a [`WasmFault::Panic`]: on x86-64 the interpreter's
    /// handlers have a C ABI, which a panic cannot unwind through, so one that left this
    /// function would abort the process before the host could catch it.
    pub(crate) fn enter(
        &self,
        caller: Caller<'_, GuestState<C>>,
        args: &[Val],
        results: &mut [Val],
    ) -> Result<(), wasmi::Error> {
        catch_unwind(AssertUnwindSafe(|| self.cross(caller, args, results)))
            .unwrap_or_else(|payload| Err(WasmFault::Panic(panic_text(payload)).into()))
    }

    /// The call itself, in the order the checks must have.
    fn cross(
        &self,
        mut caller: Caller<'_, GuestState<C>>,
        args: &[Val],
        results: &mut [Val],
    ) -> Result<(), wasmi::Error> {
        if caller.data().in_realloc {
            return Err(self.fault("called while `cabi_realloc` was running").into());
        }
        caller.data_mut().host_calls += 1;
        charge(&mut caller, HOST_CALL_FUEL)?;
        // Checked before the function runs, so a bad pointer changes nothing in the world.
        let area = match self.ret.area {
            None => None,
            Some((size, align)) => {
                let Some(Val::I32(ptr)) = args.last() else {
                    return Err(self.fault("no return pointer").into());
                };
                let ptr = *ptr as u32;
                bytes(&mut caller, ptr, size, align, RETURN_POINTER)?;
                Some((ptr, size, align))
            }
        };
        let outcome = match self.lift(args) {
            Ok(values) => self.call(&mut caller, values)?,
            Err(Bad::Argument(why)) => Err(why),
            Err(Bad::Abi(why)) => return Err(self.fault(why).into()),
        };
        let value = match outcome {
            Ok(value) => value,
            Err(why) if !self.ret.fallible => return Err(self.fault(why).into()),
            Err(why) => {
                // Only a fallible function gets here, and its result is always in memory.
                let (ptr, size, align) = area.ok_or_else(|| self.fault("no return pointer"))?;
                let (at, len) = give_text(&mut caller, cut(&why, MAX_ERROR_TEXT_BYTES))
                    .map_err(|err| err.unwrap_or_else(|| self.fault("no `cabi_realloc`").into()))?;
                let mut out = vec![0; size];
                let payload = self.ret.payload_at();
                out[0] = 1;
                out[payload..payload + 4].copy_from_slice(&at.to_le_bytes());
                out[payload + 4..payload + 8].copy_from_slice(&len.to_le_bytes());
                bytes(&mut caller, ptr, size, align, RETURN_POINTER)?.copy_from_slice(&out);
                return Ok(());
            }
        };
        match (area, &self.ret.ok) {
            (Some((ptr, size, align)), ok) => {
                let mut out = vec![0; size];
                if let Some(ty) = ok {
                    // A plain return's value starts at 0; a `result`'s follows its discriminant.
                    let at = if self.ret.fallible {
                        self.ret.payload_at()
                    } else {
                        0
                    };
                    ty.store(&value, &mut out[at..at + ty.size()])
                        .map_err(|why| self.fault(why))?;
                }
                bytes(&mut caller, ptr, size, align, RETURN_POINTER)?.copy_from_slice(&out);
            }
            (None, Some(ty)) => {
                let slot = results.first_mut().ok_or_else(|| self.fault("no result"))?;
                *slot = ty.lower(&value).map_err(|why| self.fault(why))?;
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn lift(&self, args: &[Val]) -> Result<Vec<Value>, Bad> {
        let mut vals = args.iter();
        self.params
            .iter()
            .map(|(name, ty)| {
                ty.lift(&mut vals).map_err(|bad| match bad {
                    Bad::Abi(why) => Bad::Abi(format!("argument `{name}`: {why}")),
                    Bad::Argument(why) => Bad::Argument(format!("argument `{name}`: {why}")),
                })
            })
            .collect()
    }

    /// Runs the function on the caller's context. The inner error is text for the guest.
    fn call(
        &self,
        caller: &mut Caller<'_, GuestState<C>>,
        mut args: Vec<Value>,
    ) -> Result<Result<Value, String>, WasmFault> {
        let Some(ctx) = caller.data_mut().ctx.as_mut() else {
            return Err(self.fault("the guest ran without the host's context"));
        };
        let mut outcome = None;
        (self.lend)(ctx, &mut |slots| {
            let mut frame = CallFrame::new(&mut args).with_context(slots);
            outcome = Some(self.info.call(&mut frame));
        });
        Ok(match outcome {
            None => Err("the host's context lender did not make the call".into()),
            Some(Ok(value)) => Ok(value),
            Some(Err(ReflectError::Call(CallError::Failed { message, .. }))) => Err(message),
            Some(Err(err)) => Err(err.to_string()),
        })
    }
}

const RETURN_POINTER: &str = "the return pointer";
const REALLOC_RESULT: &str = "what `cabi_realloc` returned";

/// Takes `fuel` from the guest, or stops it.
fn charge<C>(caller: &mut Caller<'_, GuestState<C>>, fuel: u64) -> Result<(), wasmi::Error> {
    let left = caller.get_fuel()?;
    match left.checked_sub(fuel) {
        Some(left) => caller.set_fuel(left),
        None => {
            caller.set_fuel(0)?;
            Err(WasmFault::OutOfFuel.into())
        }
    }
}

/// The checked bytes of guest memory at `ptr`, as the memory is now.
fn bytes<'c, C>(
    caller: &'c mut Caller<'_, GuestState<C>>,
    ptr: u32,
    len: usize,
    align: usize,
    what: &'static str,
) -> Result<&'c mut [u8], WasmFault> {
    let memory = caller
        .data()
        .memory
        .ok_or(WasmFault::GuestMemory { what })?;
    let data = memory.data_mut(caller.as_context_mut());
    let range = guest_range(ptr, len, align, data.len(), what)?;
    data.get_mut(range).ok_or(WasmFault::GuestMemory { what })
}

/// Copies `text` into memory the guest allocates, and returns its pointer and length. The inner
/// `None` is a guest without `cabi_realloc`, which loading refuses.
fn give_text<C>(
    caller: &mut Caller<'_, GuestState<C>>,
    text: &str,
) -> Result<(u32, u32), Option<wasmi::Error>> {
    // At most `MAX_ERROR_TEXT_BYTES`.
    let len = text.len() as u32;
    charge(caller, u64::from(len)).map_err(Some)?;
    let realloc = caller.data().realloc.ok_or(None)?;
    caller.data_mut().in_realloc = true;
    let ptr = realloc.call(caller.as_context_mut(), (0, 0, 1, len as i32));
    caller.data_mut().in_realloc = false;
    let ptr = ptr.map_err(Some)? as u32;
    bytes(caller, ptr, text.len(), 1, REALLOC_RESULT)
        .map_err(|fault| Some(fault.into()))?
        .copy_from_slice(text.as_bytes());
    Ok((ptr, len))
}

/// The host functions guests may be linked to, by capability group, for a host whose context is
/// `C`: the engine's script API, a game's, or both.
///
/// Holds a code pin on every function and lender, so a plugin library whose functions are bound
/// here is not unloaded while a module could call them.
pub struct WasmBindings<C> {
    version: ApiVersion,
    /// By group and WIT name.
    functions: BTreeMap<(CapabilityGroup, String), Arc<HostFunction<C>>>,
    /// Every function given, by path, refused ones too.
    paths: BTreeSet<String>,
    /// The paths each WIT name was given for: a name two functions share is neither's.
    names: BTreeMap<String, Vec<String>>,
    refused: Vec<(String, String)>,
}

impl<C: Any> WasmBindings<C> {
    /// No functions yet, for an API of `version`: the one bindgen wrote the WIT package with.
    pub fn new(version: ApiVersion) -> Self {
        Self {
            version,
            functions: BTreeMap::new(),
            paths: BTreeSet::new(),
            names: BTreeMap::new(),
            refused: Vec::new(),
        }
    }

    pub fn version(&self) -> ApiVersion {
        self.version
    }

    /// Adds every function in `registry`, lending `lend`'s values to their context parameters.
    /// One a guest cannot call is left out and listed in [`WasmBindings::refused`]. A function
    /// already added, from this registry or another, is an error and adds nothing, since a
    /// second lender for it would be ambiguous.
    ///
    /// A function bound for guests does small, bounded work, never work that grows with the world or
    /// with an argument: every call costs the same fuel, so a costly one would escape the limit.
    pub fn add_registry(
        &mut self,
        registry: &TypeRegistry,
        lend: LendContext<C>,
    ) -> Result<(), WasmError> {
        if let Some(info) = registry
            .functions()
            .find(|info| self.paths.contains(&info.path()))
        {
            return Err(WasmError::Binding(format!(
                "`{}` is already added",
                info.path()
            )));
        }
        for info in registry.functions() {
            let path = info.path();
            self.paths.insert(path.clone());
            match HostFunction::new(info, lend) {
                Ok(function) => {
                    let sharing = self.names.entry(function.name.clone()).or_default();
                    sharing.push(path);
                    self.functions
                        .insert((function.group, function.name.clone()), Arc::new(function));
                }
                Err(why) => self.refused.push((path, why)),
            }
        }
        for (name, paths) in self.names.iter().filter(|(_, paths)| paths.len() > 1) {
            self.functions.retain(|(_, bound), _| bound != name);
            for path in paths {
                if !self.refused.iter().any(|(refused, _)| refused == path) {
                    let why = format!("another function's WIT name is also `{name}`");
                    self.refused.push((path.clone(), why));
                }
            }
        }
        self.refused.sort();
        Ok(())
    }

    /// Every function no guest can be linked to: its path and the reason, in path order.
    pub fn refused(&self) -> &[(String, String)] {
        &self.refused
    }

    /// The core signature a guest must import a function with, by group and WIT name.
    pub fn signature(&self, group: CapabilityGroup, name: &str) -> Option<&FlatSignature> {
        self.function(group, name).map(|f| &f.signature)
    }

    pub(crate) fn function(
        &self,
        group: CapabilityGroup,
        name: &str,
    ) -> Option<&Arc<HostFunction<C>>> {
        self.functions.get(&(group, name.to_string()))
    }
}

impl<C> std::fmt::Debug for WasmBindings<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmBindings")
            .field("version", &self.version)
            .field("functions", &self.functions.keys())
            .field("refused", &self.refused)
            .finish()
    }
}
