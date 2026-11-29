//! Graph modules inside [`ScriptHost`]: load, tick, hot reload, faults and stats.

use std::collections::BTreeSet;
use std::sync::Arc;

use euc_ecs::Entity;

use crate::api::{ApiVersion, HostBindings};
use crate::compiled::EMIT_VERSION;
use crate::debug::BreakpointHit;
use crate::graph::{NodeId, PinType, Value};
use crate::interp::{
    delay_targets, resolve, Counters, Frame, GraphState, RawHit, Scratch, ScriptEvent, SlotState,
    TickEnv,
};
use crate::ir::{BlockId, CapabilitySet, EntryEvent, GraphProgram};
use crate::{FaultPolicy, GraphBackend, MigrationPolicy, ScriptError, ScriptHost};

/// Id of a loaded script module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptModuleId(pub u64);

/// Where a module's code comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    Native,
    Wasm,
    Graph,
}

/// Whether a module runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleStatus {
    Loaded,
    Running,
    Disabled { reason: String },
}

/// What the host knows about one module.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleInfo {
    pub id: ScriptModuleId,
    pub name: String,
    pub kind: ModuleKind,
    /// Starts at 1 and goes up on every reload.
    pub version: u32,
    pub api: ApiVersion,
    pub capabilities: CapabilitySet,
    pub deterministic: bool,
    pub status: ModuleStatus,
}

/// Counters for one module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModuleStats {
    pub ticks: u64,
    pub ops_last_tick: u64,
    pub ops_total: u64,
    pub host_calls: u64,
    pub cpu_us_last_tick: u64,
    pub cpu_us_max: u64,
    /// Ticks that cost more than `script.graph.warn_ms`.
    pub slow_ticks: u64,
    pub faults: u64,
    pub last_fault: Option<String>,
}

/// What a graph hot reload kept, converted, reset and dropped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphReloadReport {
    /// Variables whose value carried over unchanged.
    pub kept: Vec<String>,
    /// Variables whose value was converted, such as int to float.
    pub migrated: Vec<String>,
    /// Variables whose type changed with no conversion, reset to their defaults.
    pub reset: Vec<String>,
    /// New variables, at their defaults.
    pub added: Vec<String>,
    /// Variables the new graph no longer has.
    pub dropped: Vec<String>,
    /// Gate, do-once and delay states carried over by node id.
    pub node_states_kept: u32,
    pub swap_us: u64,
}

/// What one [`ScriptHost::tick`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TickReport {
    pub events_dispatched: u32,
    pub faults: Vec<(ScriptModuleId, String)>,
    /// The debugger has the host paused, so this tick ran nothing: hold the tick number.
    pub paused: bool,
    /// The first breakpoint this tick hit. The tick ran to its end and the host is now paused.
    pub breakpoint: Option<BreakpointHit>,
}

pub(crate) struct GraphModule {
    pub(crate) info: ModuleInfo,
    pub(crate) program: Arc<GraphProgram>,
    pub(crate) state: GraphState,
    scratch: Scratch,
    delays: Vec<Option<BlockId>>,
    last_good: Option<(Arc<GraphProgram>, GraphState)>,
    resolved: Vec<usize>,
    /// The bindings `resolved` and `compiled` were resolved against, and whether compiled code
    /// was asked for.
    resolved_for: Option<(u64, bool)>,
    /// [`GraphProgram::fingerprint`] of `program`.
    fingerprint: u64,
    /// The index of the program's compiled code in the bindings' `compiled_graphs`, when the
    /// back end asks for compiled graphs and the bindings hold code for this program (SCRIPT-06).
    compiled: Option<usize>,
    stats: ModuleStats,
    enabled: bool,
    skip: bool,
    budget: u64,
    counters: Counters,
    cpu_us: u64,
    clean_ticks: u64,
    pub(crate) breakpoints: BTreeSet<NodeId>,
    /// `breakpoints` as a flag per block of `program`, empty when there are none.
    breaks: Vec<bool>,
    hit: Option<RawHit>,
}

impl GraphModule {
    fn new(id: ScriptModuleId, name: String, program: GraphProgram) -> Self {
        let state = GraphState::new(&program);
        let scratch = Scratch::for_program(&program);
        let delays = delay_targets(&program);
        let fingerprint = program.fingerprint();
        Self {
            info: ModuleInfo {
                id,
                name,
                kind: ModuleKind::Graph,
                version: 1,
                api: program.api,
                capabilities: program.capabilities.clone(),
                deterministic: true,
                status: ModuleStatus::Loaded,
            },
            program: Arc::new(program),
            state,
            scratch,
            delays,
            last_good: None,
            resolved: Vec::new(),
            resolved_for: None,
            fingerprint,
            compiled: None,
            stats: ModuleStats::default(),
            enabled: true,
            skip: false,
            budget: 0,
            counters: Counters::default(),
            cpu_us: 0,
            clean_ticks: 0,
            breakpoints: BTreeSet::new(),
            breaks: Vec::new(),
            hit: None,
        }
    }

    /// Marks the blocks of every node with a breakpoint. A node the program no longer has
    /// keeps its breakpoint without a block.
    pub(crate) fn mark_breaks(&mut self) {
        self.breaks.clear();
        if self.breakpoints.is_empty() {
            return;
        }
        self.breaks = self
            .program
            .blocks
            .iter()
            .map(|b| self.breakpoints.contains(&b.node))
            .collect();
    }

    /// The first breakpoint the module hit since the last call.
    pub(crate) fn take_hit(&mut self) -> Option<RawHit> {
        self.hit.take()
    }

    fn runnable(&self) -> bool {
        self.enabled && !self.skip && !matches!(self.info.status, ModuleStatus::Disabled { .. })
    }

    fn swap(&mut self, program: Arc<GraphProgram>, state: GraphState) {
        self.scratch = Scratch::for_program(&program);
        self.delays = delay_targets(&program);
        self.info.api = program.api;
        self.info.capabilities = program.capabilities.clone();
        self.info.version = self.info.version.saturating_add(1);
        self.fingerprint = program.fingerprint();
        self.compiled = None;
        self.program = program;
        self.state = state;
        self.resolved_for = None;
        self.clean_ticks = 0;
        self.mark_breaks();
    }

    /// Runs every entry `matches` accepts, writing `payload` into the entry's outputs first.
    fn run_entries<C>(
        &mut self,
        matches: &dyn Fn(&EntryEvent) -> bool,
        payload: &dyn Fn(&EntryEvent, usize) -> Option<Value>,
        ctx: &mut C,
        bindings: &mut HostBindings<C>,
        env: &TickEnv,
        queue: &mut std::collections::VecDeque<ScriptEvent>,
    ) -> Result<(), String> {
        let started = euc_kernel::Stopwatch::start();
        let program = Arc::clone(&self.program);
        let mut result = Ok(());
        for entry in &program.entries {
            if !matches(&entry.event) {
                continue;
            }
            for (index, reg) in entry.outputs.iter().enumerate() {
                if let (Some(value), Some(slot)) = (
                    payload(&entry.event, index),
                    self.state.registers.get_mut(reg.0 as usize),
                ) {
                    *slot = value;
                }
            }
            result = self.run_block(entry.block, &program, ctx, bindings, env, queue);
            if result.is_err() {
                break;
            }
        }
        self.cpu_us += started.elapsed().as_micros() as u64;
        result
    }

    fn run_block<C>(
        &mut self,
        start: Option<BlockId>,
        program: &GraphProgram,
        ctx: &mut C,
        bindings: &mut HostBindings<C>,
        env: &TickEnv,
        queue: &mut std::collections::VecDeque<ScriptEvent>,
    ) -> Result<(), String> {
        if start.is_none() {
            return Ok(());
        }
        let code = self
            .compiled
            .and_then(|index| bindings.compiled_graphs().get(index))
            .map(|code| code.run());
        let mut frame = Frame {
            program,
            state: &mut self.state,
            scratch: &mut self.scratch,
            resolved: &self.resolved,
            bindings,
            ctx,
            env,
            queue,
            budget: &mut self.budget,
            counters: &mut self.counters,
            breaks: &self.breaks,
            hit: &mut self.hit,
        };
        match code {
            Some(run) => frame.run_with(start, run),
            None => frame.run(start),
        }
    }

    /// Counts down waiting delays and runs the ones that fire, in node order.
    fn run_delays<C>(
        &mut self,
        ctx: &mut C,
        bindings: &mut HostBindings<C>,
        env: &TickEnv,
        queue: &mut std::collections::VecDeque<ScriptEvent>,
    ) -> Result<(), String> {
        let started = euc_kernel::Stopwatch::start();
        let program = Arc::clone(&self.program);
        let mut result = Ok(());
        for slot in 0..self.state.slots.len() {
            let fire = matches!(
                self.state.slots[slot],
                SlotState::Delay { due: Some(due) } if due <= env.tick
            );
            if !fire {
                continue;
            }
            self.state.slots[slot] = SlotState::Delay { due: None };
            let target = self.delays.get(slot).copied().flatten();
            result = self.run_block(target, &program, ctx, bindings, env, queue);
            if result.is_err() {
                break;
            }
        }
        self.cpu_us += started.elapsed().as_micros() as u64;
        result
    }
}

/// The index of the code in `bindings` emitted from a program with `fingerprint` by this
/// version of the back end.
fn compiled_index<C>(bindings: &HostBindings<C>, fingerprint: u64) -> Option<usize> {
    bindings
        .compiled_graphs()
        .iter()
        .position(|code| code.fingerprint() == fingerprint && code.version() == EMIT_VERSION)
}

/// Carries variables and node state from a running program to a new one.
fn carry_state(
    old: &GraphProgram,
    old_state: &GraphState,
    new: &GraphProgram,
    policy: MigrationPolicy,
) -> Result<(GraphState, GraphReloadReport), ScriptError> {
    let mut state = GraphState::new(new);
    let mut report = GraphReloadReport::default();
    state.begun = old_state.begun;
    for (index, var) in new.state_layout.variables.iter().enumerate() {
        let Some(old_index) = old
            .state_layout
            .variables
            .iter()
            .position(|v| v.name == var.name)
        else {
            report.added.push(var.name.clone());
            continue;
        };
        let old_var = &old.state_layout.variables[old_index];
        let value = old_state.variables.get(old_index).copied();
        match value.and_then(|v| v.convert(var.ty)) {
            Some(v) if old_var.ty == var.ty => {
                state.variables[index] = v;
                report.kept.push(var.name.clone());
            }
            Some(v) => {
                state.variables[index] = v;
                report.migrated.push(var.name.clone());
            }
            None => match policy {
                MigrationPolicy::Reject => {
                    return Err(ScriptError::MigrationMissing {
                        type_path: format!(
                            "variable {} ({} to {})",
                            var.name,
                            old_var.ty.name(),
                            var.ty.name()
                        ),
                    })
                }
                MigrationPolicy::DefaultInit => report.reset.push(var.name.clone()),
            },
        }
    }
    for var in &old.state_layout.variables {
        if !new
            .state_layout
            .variables
            .iter()
            .any(|v| v.name == var.name)
        {
            report.dropped.push(var.name.clone());
        }
    }
    for (index, slot) in new.state_layout.nodes.iter().enumerate() {
        let carried = old
            .state_layout
            .nodes
            .iter()
            .position(|s| s.node == slot.node)
            .and_then(|i| old_state.slots.get(i).copied())
            .filter(|s| s.same_kind(slot.kind));
        if let Some(value) = carried {
            state.slots[index] = value;
            report.node_states_kept += 1;
        }
    }
    Ok((state, report))
}

impl ScriptHost {
    fn next_module_id(&mut self) -> ScriptModuleId {
        self.next_id += 1;
        ScriptModuleId(self.next_id)
    }

    pub(crate) fn graph(&self, id: ScriptModuleId) -> Result<&GraphModule, ScriptError> {
        self.graphs
            .iter()
            .find(|m| m.info.id == id)
            .ok_or(ScriptError::UnknownModule(id))
    }

    pub(crate) fn graph_mut(
        &mut self,
        id: ScriptModuleId,
    ) -> Result<&mut GraphModule, ScriptError> {
        self.graphs
            .iter_mut()
            .find(|m| m.info.id == id)
            .ok_or(ScriptError::UnknownModule(id))
    }

    /// Loads a compiled graph. It starts on the next tick with begin-play.
    pub fn load_graph(&mut self, program: &GraphProgram) -> Result<ScriptModuleId, ScriptError> {
        let name = format!("graph {:032x}", program.source.0);
        self.load_graph_named(&name, program)
    }

    /// Loads a compiled graph under a display name.
    pub fn load_graph_named(
        &mut self,
        name: &str,
        program: &GraphProgram,
    ) -> Result<ScriptModuleId, ScriptError> {
        let id = self.next_module_id();
        self.graphs
            .push(GraphModule::new(id, name.to_string(), program.clone()));
        Ok(id)
    }

    /// Swaps a running graph for a new compile of it, keeping variables whose names and types
    /// match and gate, do-once and delay state by node id. With `script.migration_policy` set to
    /// reject, a variable whose type changed with no conversion refuses the reload and the old
    /// graph keeps running.
    pub fn reload_graph(
        &mut self,
        id: ScriptModuleId,
        program: &GraphProgram,
    ) -> Result<GraphReloadReport, ScriptError> {
        if !self.settings.hot_reload {
            return Err(ScriptError::HotReloadOff);
        }
        let policy = self.settings.migration_policy;
        let module = self.graph_mut(id)?;
        let started = euc_kernel::Stopwatch::start();
        let (state, mut report) = carry_state(&module.program, &module.state, program, policy)?;
        if module.clean_ticks > 0 {
            module.last_good = Some((Arc::clone(&module.program), module.state.clone()));
        }
        module.swap(Arc::new(program.clone()), state);
        if matches!(module.info.status, ModuleStatus::Disabled { .. }) {
            module.info.status = ModuleStatus::Loaded;
        }
        report.swap_us = started.elapsed().as_micros() as u64;
        Ok(report)
    }

    /// Removes a module. The running game plugin's module is refused with
    /// [`ScriptError::PluginNeedsWorld`]: unloading it rebuilds the world, so it goes through
    /// [`ScriptHost::unload_plugin`] (SCRIPT-14).
    pub fn unload(&mut self, id: ScriptModuleId) -> Result<(), ScriptError> {
        let before = self.graphs.len();
        self.graphs.retain(|m| m.info.id != id);
        if self.graphs.len() == before {
            if self.native.as_ref().is_some_and(|n| n.id == id) {
                if self.plugin.is_some() {
                    return Err(ScriptError::PluginNeedsWorld(id));
                }
                self.native = None;
                self.loaded = None;
                self.loaded_version = None;
                return Ok(());
            }
            return Err(ScriptError::UnknownModule(id));
        }
        Ok(())
    }

    /// Every loaded module, the native game library first, then graphs in load order.
    pub fn modules(&self) -> impl Iterator<Item = &ModuleInfo> {
        self.native
            .iter()
            .chain(self.graphs.iter().map(|m| &m.info))
    }

    /// Turns a graph module on or off. Re-enabling clears a fault.
    pub fn set_enabled(&mut self, id: ScriptModuleId, enabled: bool) {
        if let Ok(module) = self.graph_mut(id) {
            module.enabled = enabled;
            if enabled && matches!(module.info.status, ModuleStatus::Disabled { .. }) {
                module.info.status = ModuleStatus::Loaded;
            }
        }
    }

    /// The back end a graph module ran its last tick on: compiled code when the back end asks
    /// for it and the bindings hold code emitted from the module's program, else the
    /// interpreter. `None` for an id that is not a graph module.
    pub fn module_backend(&self, id: ScriptModuleId) -> Option<GraphBackend> {
        self.graph(id).ok().map(|m| match m.compiled {
            Some(_) => GraphBackend::Compiled,
            None => GraphBackend::Interpreter,
        })
    }

    /// Whether every graph module runs compiled code; false with none loaded.
    pub(crate) fn all_graphs_compiled(&self) -> bool {
        !self.graphs.is_empty() && self.graphs.iter().all(|m| m.compiled.is_some())
    }

    /// Counters for a module. Unknown ids give zeros.
    pub fn stats(&self, id: ScriptModuleId) -> ModuleStats {
        self.graph(id).map(|m| m.stats.clone()).unwrap_or_default()
    }

    /// A graph variable's current value.
    pub fn variable(&self, id: ScriptModuleId, name: &str) -> Option<Value> {
        let module = self.graph(id).ok()?;
        let index = module
            .program
            .state_layout
            .variables
            .iter()
            .position(|v| v.name == name)?;
        module.state.variables.get(index).copied()
    }

    /// Sets a graph variable from the host. The value must fit the variable's type.
    pub fn set_variable(
        &mut self,
        id: ScriptModuleId,
        name: &str,
        value: Value,
    ) -> Result<(), ScriptError> {
        let module = self.graph_mut(id)?;
        let index = module
            .program
            .state_layout
            .variables
            .iter()
            .position(|v| v.name == name)
            .ok_or_else(|| ScriptError::UnknownVariable(name.to_string()))?;
        let ty = module.program.state_layout.variables[index].ty;
        let value = value.convert(ty).ok_or_else(|| ScriptError::WrongType {
            name: name.to_string(),
            want: ty.name(),
            found: value.ty().name(),
        })?;
        module.state.variables[index] = value;
        Ok(())
    }

    /// A running graph's state, for inspection.
    pub fn graph_state(&self, id: ScriptModuleId) -> Option<&GraphState> {
        self.graph(id).ok().map(|m| &m.state)
    }

    /// The program a module runs now.
    pub fn graph_program(&self, id: ScriptModuleId) -> Option<&GraphProgram> {
        self.graph(id).ok().map(|m| m.program.as_ref())
    }

    /// Queues an event for the next tick.
    pub fn raise(&mut self, event: ScriptEvent) {
        self.queue.push_back(event);
    }

    /// Queues a trigger-enter event.
    pub fn trigger_enter(&mut self, trigger: &str, other: Option<Entity>) {
        self.raise(ScriptEvent::TriggerEnter {
            trigger: trigger.to_string(),
            other,
        });
    }

    /// Queues a trigger-exit event.
    pub fn trigger_exit(&mut self, trigger: &str, other: Option<Entity>) {
        self.raise(ScriptEvent::TriggerExit {
            trigger: trigger.to_string(),
            other,
        });
    }

    /// Queues a named custom event.
    pub fn raise_custom(&mut self, name: &str) {
        self.raise(ScriptEvent::Custom(name.to_string()));
    }

    /// Runs one fixed tick of every graph module, in load order:
    /// begin-play for new modules, queued events, delays that fire, tick handlers, then events
    /// raised during the tick. Each module has an op budget per tick; a module that faults is
    /// handled by `script.fault_policy` and the others keep running.
    pub fn tick<C>(
        &mut self,
        ctx: &mut C,
        bindings: &mut HostBindings<C>,
        env: &TickEnv,
    ) -> TickReport {
        let mut report = TickReport::default();
        if self.debugger.paused && !self.debugger.step {
            report.paused = true;
            return report;
        }
        let stepping = std::mem::take(&mut self.debugger.step);
        let budget = self.settings.max_ops_per_tick;
        let want_compiled = self.settings.graph_backend(self.in_play) == GraphBackend::Compiled;
        for i in 0..self.graphs.len() {
            let module = &mut self.graphs[i];
            module.skip = false;
            module.budget = budget;
            module.counters = Counters::default();
            module.cpu_us = 0;
            if !module.runnable() {
                continue;
            }
            if module.resolved_for != Some((bindings.id(), want_compiled)) {
                match resolve(&module.program, bindings) {
                    Ok(resolved) => {
                        module.resolved = resolved;
                        module.resolved_for = Some((bindings.id(), want_compiled));
                        module.compiled = if want_compiled {
                            compiled_index(bindings, module.fingerprint)
                        } else {
                            None
                        };
                    }
                    Err(message) => {
                        self.fault(i, message, &mut report);
                        continue;
                    }
                }
            }
            let module = &mut self.graphs[i];
            module.info.status = ModuleStatus::Running;
        }
        // Begin play.
        for i in 0..self.graphs.len() {
            if !self.graphs[i].runnable() || self.graphs[i].state.begun {
                continue;
            }
            self.graphs[i].state.begun = true;
            let result = self.graphs[i].run_entries(
                &|e| *e == EntryEvent::BeginPlay,
                &|_, _| None,
                ctx,
                bindings,
                env,
                &mut self.queue,
            );
            if let Err(message) = result {
                self.fault(i, message, &mut report);
            }
        }
        self.drain(ctx, bindings, env, &mut report);
        // Delays, then tick handlers.
        for i in 0..self.graphs.len() {
            if !self.graphs[i].runnable() {
                continue;
            }
            let result = self.graphs[i].run_delays(ctx, bindings, env, &mut self.queue);
            if let Err(message) = result {
                self.fault(i, message, &mut report);
                continue;
            }
            let (dt, tick) = (env.dt, env.tick as i64);
            let result = self.graphs[i].run_entries(
                &|e| *e == EntryEvent::Tick,
                &|_, index| match index {
                    0 => Some(Value::Float(dt)),
                    _ => Some(Value::Int(tick)),
                },
                ctx,
                bindings,
                env,
                &mut self.queue,
            );
            if let Err(message) = result {
                self.fault(i, message, &mut report);
            }
        }
        self.drain(ctx, bindings, env, &mut report);
        let warn_us = (self.settings.graph_warn_ms * 1000.0) as u64;
        for module in &mut self.graphs {
            if !module.enabled {
                continue;
            }
            let stats = &mut module.stats;
            stats.ticks += 1;
            stats.ops_last_tick = module.counters.ops;
            stats.ops_total += module.counters.ops;
            stats.host_calls += module.counters.host_calls;
            stats.cpu_us_last_tick = module.cpu_us;
            stats.cpu_us_max = stats.cpu_us_max.max(module.cpu_us);
            if module.cpu_us > warn_us {
                stats.slow_ticks += 1;
            }
            if !module.skip && module.runnable() {
                module.clean_ticks += 1;
            }
        }
        for i in 0..self.graphs.len() {
            // Every module's hit is taken, and the first one is kept.
            let hit = self.graphs[i].take_hit();
            if let Some(raw) = hit.filter(|_| report.breakpoint.is_none()) {
                report.breakpoint = Some(self.hit_of(i, raw, env.tick));
            }
        }
        if stepping || report.breakpoint.is_some() {
            self.debugger.paused = true;
            self.debugger.hit = report.breakpoint.clone();
        }
        report
    }

    /// Runs queued events until the queue is empty. Events raised while draining run too.
    fn drain<C>(
        &mut self,
        ctx: &mut C,
        bindings: &mut HostBindings<C>,
        env: &TickEnv,
        report: &mut TickReport,
    ) {
        while let Some(event) = self.queue.pop_front() {
            report.events_dispatched += 1;
            let other = event.other();
            for i in 0..self.graphs.len() {
                if !self.graphs[i].runnable() {
                    continue;
                }
                let result = self.graphs[i].run_entries(
                    &|e| event.matches(e),
                    &|_, _| Some(Value::Entity(other)),
                    ctx,
                    bindings,
                    env,
                    &mut self.queue,
                );
                if let Err(message) = result {
                    self.fault(i, message, report);
                }
            }
        }
    }

    fn fault(&mut self, index: usize, message: String, report: &mut TickReport) {
        let policy = self.settings.fault_policy;
        let module = &mut self.graphs[index];
        module.stats.faults += 1;
        module.stats.last_fault = Some(message.clone());
        report.faults.push((module.info.id, message.clone()));
        module.skip = true;
        match policy {
            FaultPolicy::DisableModule => {
                module.info.status = ModuleStatus::Disabled { reason: message };
            }
            FaultPolicy::SkipThisTick => {}
            FaultPolicy::ReloadLastGood => match module.last_good.take() {
                // Roll back to the version and state from before the reload.
                Some((good, state)) => module.swap(good, state),
                None => {
                    module.info.status = ModuleStatus::Disabled { reason: message };
                }
            },
        }
    }
}

/// The type of a variable, by name, in a program.
pub fn variable_type(program: &GraphProgram, name: &str) -> Option<PinType> {
    program
        .state_layout
        .variables
        .iter()
        .find(|v| v.name == name)
        .map(|v| v.ty)
}
