//! [`WasmHost`]: the loaded modules, the tick, and what happens after a fault.

use std::any::Any;
use std::collections::{BTreeSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};

use euc_kernel::Stopwatch;
use euc_script::wit::CapabilityGroup;
use euc_script::{ApiVersion, FaultPolicy, ModuleStatus, ScriptModuleId, TickEnv};
use wasmi::{Engine, Store};

use crate::abi::canonical_f64;
use crate::bindings::GuestState;
use crate::error::panic_text;
use crate::load::{self, Guest, Program};
use crate::{CapabilityGrant, ModManifest, WasmBindings, WasmError, WasmFault, WasmSettings};

/// The first id: above any a `ScriptHost` gives, so the two hosts' ids never match.
const FIRST_ID: u64 = 1 << 32;

/// What the host knows about one module.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmModuleInfo {
    pub id: ScriptModuleId,
    /// The manifest's name.
    pub name: String,
    /// Starts at 1 and goes up each time other code takes over: a reload or a rollback.
    pub version: u32,
    pub api: ApiVersion,
    /// The groups the module is linked with: those in both its manifest and its grant.
    pub groups: BTreeSet<CapabilityGroup>,
    /// The module bytes' hash, if the caller gave one with [`WasmHost::set_content_hash`].
    pub content_hash: Option<[u8; 32]>,
    pub status: ModuleStatus,
}

/// Counters for one module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WasmStats {
    /// Ticks the module finished without a fault.
    pub ticks: u64,
    pub fuel_last_tick: u64,
    pub fuel_total: u64,
    pub host_calls: u64,
    /// The guest's memory after its last tick; 0 when that tick faulted.
    pub memory_bytes: u64,
    pub faults: u64,
    pub last_fault: Option<WasmFault>,
    /// Wall time, for reports only: nothing the host does depends on it.
    pub cpu_us_last_tick: u64,
    pub cpu_us_max: u64,
}

/// What one [`WasmHost::tick`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WasmTickReport {
    /// Each module that faulted, in load order.
    pub faults: Vec<(ScriptModuleId, WasmFault)>,
}

/// One build of a module's code.
struct Version<C> {
    program: Program<C>,
    /// `None` after a fault, until the next tick makes a fresh one.
    guest: Option<Guest<C>>,
    /// It finished a tick without a fault, so `reload_last_good` may go back to it.
    clean: bool,
    content_hash: Option<[u8; 32]>,
}

struct WasmModule<C> {
    /// The manifest's `id`, which a reload must keep.
    mod_id: String,
    info: WasmModuleInfo,
    stats: WasmStats,
    current: Version<C>,
    /// A reload that takes over on the next tick, with its grant.
    pending: Option<(Version<C>, CapabilityGrant)>,
    last_good: Option<Version<C>>,
    /// The ticks of recent faults, for `disable_module`'s window.
    recent_faults: VecDeque<u64>,
}

/// Runs WASM modules on the fixed tick, in load order, on the calling thread. `C` is the
/// caller's context, which the bindings' lenders take the functions' arguments from.
pub struct WasmHost<C> {
    engine: Engine,
    settings: WasmSettings,
    /// Always present between calls; see [`enter`].
    spare: Option<C>,
    modules: Vec<WasmModule<C>>,
    next_id: u64,
}

impl<C: Any> WasmHost<C> {
    /// A host with no modules. While a guest runs, the caller's context is moved into the guest's
    /// store and `spare` stands in its place, so any `C` will do: no function ever sees it.
    pub fn new(settings: WasmSettings, spare: C) -> Self {
        Self {
            engine: load::engine(),
            settings,
            spare: Some(spare),
            modules: Vec::new(),
            next_id: FIRST_ID,
        }
    }

    /// Checks and links a module. It first runs on the next tick; no guest code runs here.
    pub fn load(
        &mut self,
        bytes: &[u8],
        manifest: &ModManifest,
        grant: &CapabilityGrant,
        bindings: &WasmBindings<C>,
    ) -> Result<ScriptModuleId, WasmError> {
        let current = self.version(bytes, manifest, grant, bindings)?;
        let id = ScriptModuleId(self.next_id);
        self.next_id += 1;
        self.modules.push(WasmModule {
            mod_id: manifest.id.clone(),
            info: WasmModuleInfo {
                id,
                name: current.program.name.clone(),
                version: 1,
                api: current.program.api,
                groups: current.program.groups.clone(),
                content_hash: None,
                status: ModuleStatus::Loaded,
            },
            stats: WasmStats::default(),
            current,
            pending: None,
            last_good: None,
            recent_faults: VecDeque::new(),
        });
        Ok(id)
    }

    /// Swaps on the next tick with fresh guest memory, and enables a disabled module again. An
    /// error leaves the old module running. The manifest must keep the module's `id`.
    pub fn reload(
        &mut self,
        id: ScriptModuleId,
        bytes: &[u8],
        manifest: &ModManifest,
        grant: &CapabilityGrant,
        bindings: &WasmBindings<C>,
    ) -> Result<(), WasmError> {
        let at = self.index(id)?;
        let old = &self.modules[at].mod_id;
        if *old != manifest.id {
            return Err(WasmError::Manifest(format!(
                "id `{}` is not the running module's `{old}`",
                manifest.id
            )));
        }
        let next = self.version(bytes, manifest, grant, bindings)?;
        self.modules[at].pending = Some((next, grant.clone()));
        Ok(())
    }

    pub fn unload(&mut self, id: ScriptModuleId) -> Result<(), WasmError> {
        let at = self.index(id)?;
        self.modules.remove(at);
        Ok(())
    }

    /// Turns a module on or off. One turned off keeps its memory; turning a module on forgets
    /// its past faults.
    pub fn set_enabled(&mut self, id: ScriptModuleId, enabled: bool) -> Result<(), WasmError> {
        let at = self.index(id)?;
        let module = &mut self.modules[at];
        let disabled = matches!(module.info.status, ModuleStatus::Disabled { .. });
        if enabled && disabled {
            module.info.status = ModuleStatus::Loaded;
            module.recent_faults.clear();
        } else if !enabled && !disabled {
            module.info.status = ModuleStatus::Disabled {
                reason: "turned off by the host".to_string(),
            };
        }
        Ok(())
    }

    /// Records the hash of the bytes last given to [`WasmHost::load`] or [`WasmHost::reload`]
    /// for this module, for [`WasmModuleInfo::content_hash`]. The host only reports it.
    pub fn set_content_hash(
        &mut self,
        id: ScriptModuleId,
        hash: [u8; 32],
    ) -> Result<(), WasmError> {
        let at = self.index(id)?;
        let module = &mut self.modules[at];
        match &mut module.pending {
            Some((next, _)) => next.content_hash = Some(hash),
            None => {
                module.current.content_hash = Some(hash);
                module.info.content_hash = Some(hash);
            }
        }
        Ok(())
    }

    /// Runs every enabled module's systems for one tick.
    pub fn tick(&mut self, ctx: &mut C, env: &TickEnv<'_>) -> WasmTickReport {
        let mut report = WasmTickReport::default();
        for module in &mut self.modules {
            module.take_over();
            module.stats.fuel_last_tick = 0;
            module.stats.cpu_us_last_tick = 0;
            if matches!(module.info.status, ModuleStatus::Disabled { .. }) {
                continue;
            }
            let watch = Stopwatch::start();
            let fuel = self.settings.fuel_per_call;
            let outcome = module.run(ctx, &mut self.spare, env, fuel);
            let stats = &mut module.stats;
            stats.cpu_us_last_tick = u64::try_from(watch.elapsed().as_micros()).unwrap_or(u64::MAX);
            stats.cpu_us_max = stats.cpu_us_max.max(stats.cpu_us_last_tick);
            stats.fuel_total = stats.fuel_total.saturating_add(stats.fuel_last_tick);
            match outcome {
                Ok(()) => {
                    stats.ticks += 1;
                    module.current.clean = true;
                    module.info.status = ModuleStatus::Running;
                }
                Err(fault) => {
                    report.faults.push((module.info.id, fault.clone()));
                    module.fault(fault, &self.settings, env);
                }
            }
        }
        report
    }

    /// Every loaded module, in load order.
    pub fn modules(&self) -> impl Iterator<Item = &WasmModuleInfo> {
        self.modules.iter().map(|module| &module.info)
    }

    pub fn stats(&self, id: ScriptModuleId) -> Option<&WasmStats> {
        self.index(id).ok().map(|at| &self.modules[at].stats)
    }

    fn index(&self, id: ScriptModuleId) -> Result<usize, WasmError> {
        self.modules
            .iter()
            .position(|module| module.info.id == id)
            .ok_or(WasmError::UnknownModule(id))
    }

    fn version(
        &self,
        bytes: &[u8],
        manifest: &ModManifest,
        grant: &CapabilityGrant,
        bindings: &WasmBindings<C>,
    ) -> Result<Version<C>, WasmError> {
        let (program, guest) = load::load(
            &self.engine,
            &self.settings,
            bytes,
            manifest,
            grant,
            bindings,
        )?;
        Ok(Version {
            program,
            guest: Some(guest),
            clean: false,
            content_hash: None,
        })
    }
}

impl<C> std::fmt::Debug for WasmHost<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let modules: Vec<_> = self.modules.iter().map(|module| &module.info).collect();
        f.debug_struct("WasmHost")
            .field("settings", &self.settings)
            .field("modules", &modules)
            .finish_non_exhaustive()
    }
}

impl<C: Any> WasmModule<C> {
    /// Puts a pending reload in place of the running code.
    fn take_over(&mut self) {
        let Some((next, grant)) = self.pending.take() else {
            return;
        };
        let old = self.replace(next);
        if old.clean {
            self.last_good = Some(old);
        }
        // Going back must not give back a capability the new grant took away.
        if let Some(good) = &self.last_good
            && !good.program.groups.is_subset(&grant.0)
        {
            self.last_good = None;
        }
        self.recent_faults.clear();
        if matches!(self.info.status, ModuleStatus::Disabled { .. }) {
            self.info.status = ModuleStatus::Loaded;
        }
    }

    /// Runs `next` from now on, and returns what ran before, without its instance.
    fn replace(&mut self, next: Version<C>) -> Version<C> {
        let mut old = std::mem::replace(&mut self.current, next);
        old.guest = None;
        let program = &self.current.program;
        self.info.name = program.name.clone();
        self.info.api = program.api;
        self.info.groups = program.groups.clone();
        self.info.content_hash = self.current.content_hash;
        self.info.version = self.info.version.saturating_add(1);
        old
    }

    /// Calls the guest for one tick. After an error the instance is gone.
    fn run(
        &mut self,
        ctx: &mut C,
        spare: &mut Option<C>,
        env: &TickEnv<'_>,
        fuel: u64,
    ) -> Result<(), WasmFault> {
        let mut guest = match self.current.guest.take() {
            Some(guest) => guest,
            None => {
                let program = &self.current.program;
                match catch_unwind(AssertUnwindSafe(|| program.instantiate())) {
                    Ok(guest) => guest.map_err(|err| WasmFault::Trap(err.to_string()))?,
                    Err(payload) => return Err(WasmFault::Panic(panic_text(payload))),
                }
            }
        };
        // The instance goes back only at the end: any `?` drops it.
        let stats = &mut self.stats;
        stats.memory_bytes = 0;
        if let Some(init) = guest.init.take() {
            enter(&mut guest.store, ctx, spare, fuel, stats, |store| {
                init.call(store, ())
            })?;
        }
        let (tick, dt) = (env.tick as i64, canonical_f64(env.dt));
        for system in 0..self.current.program.systems {
            let run = guest.run;
            enter(&mut guest.store, ctx, spare, fuel, stats, |store| {
                run.call(store, (system as i32, tick, dt))
            })?;
        }
        if let Some(memory) = guest.store.data().memory {
            stats.memory_bytes = memory.data_size(&guest.store) as u64;
        }
        self.current.guest = Some(guest);
        Ok(())
    }

    /// Applies the fault policy. The instance is already dropped.
    fn fault(&mut self, fault: WasmFault, settings: &WasmSettings, env: &TickEnv<'_>) {
        self.stats.faults += 1;
        self.stats.last_fault = Some(fault.clone());
        let disable = match settings.fault_policy {
            // The panic was the host's, so the same call would panic again.
            _ if matches!(fault, WasmFault::Panic(_)) => true,
            FaultPolicy::DisableModule => {
                let window = window_ticks(settings.trap_window_s, env.dt);
                self.recent_faults
                    .retain(|at| env.tick.saturating_sub(*at) < window);
                self.recent_faults.push_back(env.tick);
                self.recent_faults.len() >= settings.trap_limit as usize
            }
            FaultPolicy::SkipThisTick => false,
            FaultPolicy::ReloadLastGood => match self.last_good.take() {
                Some(good) => {
                    self.replace(good);
                    false
                }
                None => true,
            },
        };
        self.info.status = if disable {
            ModuleStatus::Disabled {
                reason: fault.to_string(),
            }
        } else {
            ModuleStatus::Loaded
        };
    }
}

/// `script.wasm.trap_window_s` in ticks of `dt` seconds. A `dt` that is no length of time gives
/// a window that never ends.
fn window_ticks(seconds: u32, dt: f64) -> u64 {
    let ticks = (f64::from(seconds) / dt).round();
    if dt > 0.0 && dt.is_finite() && ticks.is_finite() {
        // A float cast saturates.
        (ticks as u64).max(1)
    } else {
        u64::MAX
    }
}

/// One call into a guest, with fresh fuel. The caller's context is in the store while the guest
/// runs, so host functions reach it without `unsafe`, and is back in `ctx` whatever happened: the
/// one path out of the call, a caught panic's included, swaps it back. (A host function's panic
/// arrives here as an error, from `HostFunction::enter`; this catches the interpreter's own.)
fn enter<C>(
    store: &mut Store<GuestState<C>>,
    ctx: &mut C,
    spare: &mut Option<C>,
    fuel: u64,
    stats: &mut WasmStats,
    call: impl FnOnce(&mut Store<GuestState<C>>) -> Result<(), wasmi::Error>,
) -> Result<(), WasmFault> {
    store.set_fuel(fuel)?;
    store.data_mut().host_calls = 0;
    let Some(stand_in) = spare.take() else {
        return Err(WasmFault::Panic("the host's spare context is gone".into()));
    };
    store.data_mut().ctx = Some(std::mem::replace(ctx, stand_in));
    let outcome = catch_unwind(AssertUnwindSafe(|| call(store)));
    if let Some(real) = store.data_mut().ctx.take() {
        *spare = Some(std::mem::replace(ctx, real));
    }
    let used = fuel.saturating_sub(store.get_fuel().unwrap_or(0));
    stats.fuel_last_tick = stats.fuel_last_tick.saturating_add(used);
    stats.host_calls = stats.host_calls.saturating_add(store.data().host_calls);
    match outcome {
        Ok(result) => result.map_err(WasmFault::from),
        Err(payload) => Err(WasmFault::Panic(panic_text(payload))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_whole_ticks() {
        assert_eq!(window_ticks(60, 1.0 / 60.0), 3600);
        assert_eq!(window_ticks(1, 0.4), 3);
        assert_eq!(window_ticks(1, 5.0), 1);
        for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(window_ticks(60, dt), u64::MAX);
        }
    }
}
