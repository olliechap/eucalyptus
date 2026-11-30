//! The register interpreter that runs a [`GraphProgram`] on the fixed tick.

use std::collections::VecDeque;

use euc_ecs::Entity;
use euc_math::{DVec3, Quat, Transform, Vec2, Vec3, Vec4, WorldPos};
use euc_weather::WindField;

use crate::api::{Binding, HostBindings};
use crate::compiled::rt;
use crate::events::Queued;
use crate::graph::{NodeId, PinType, Value};
#[cfg(feature = "interpreter")]
use crate::ir::{BinaryOp, Compound, IrLoc, IrOp, TernaryOp, UnaryOp};
use crate::ir::{BlockId, GateAction, GraphProgram, IrTerm, NodeStateKind, Reg};

/// What the host passes to one fixed tick.
#[derive(Clone, Copy, Debug)]
pub struct TickEnv<'a> {
    /// The fixed tick number.
    pub tick: u64,
    /// Fixed tick length in seconds.
    pub dt: f64,
    /// Game time in seconds, used for wind samples.
    pub game_seconds: f64,
    /// The world's wind. `None` reads as calm air.
    pub wind: Option<&'a WindField>,
}

impl<'a> TickEnv<'a> {
    /// Tick `tick` of a clock running at `dt` seconds per tick, without wind.
    pub fn fixed(tick: u64, dt: f64) -> Self {
        Self {
            tick,
            dt,
            game_seconds: tick as f64 * dt,
            wind: None,
        }
    }

    pub fn with_wind(mut self, wind: &'a WindField) -> Self {
        self.wind = Some(wind);
        self
    }
}

/// An event raised by the host or by a graph, run on the next [`crate::ScriptHost::tick`].
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptEvent {
    TriggerEnter {
        trigger: String,
        other: Option<Entity>,
    },
    TriggerExit {
        trigger: String,
        other: Option<Entity>,
    },
    Custom(String),
}

/// Runtime state of one stateful node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Gate {
        open: bool,
    },
    DoOnce {
        done: bool,
    },
    /// The tick the delay fires on, if it is waiting.
    Delay {
        due: Option<u64>,
    },
}

impl SlotState {
    fn initial(kind: NodeStateKind) -> Self {
        match kind {
            NodeStateKind::Gate { start_open } => SlotState::Gate { open: start_open },
            NodeStateKind::DoOnce { start_closed } => SlotState::DoOnce { done: start_closed },
            NodeStateKind::Delay => SlotState::Delay { due: None },
        }
    }

    pub(crate) fn same_kind(self, kind: NodeStateKind) -> bool {
        matches!(
            (self, kind),
            (SlotState::Gate { .. }, NodeStateKind::Gate { .. })
                | (SlotState::DoOnce { .. }, NodeStateKind::DoOnce { .. })
                | (SlotState::Delay { .. }, NodeStateKind::Delay)
        )
    }
}

/// The state of one running graph: registers, variables and node slots.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphState {
    pub(crate) registers: Vec<Value>,
    pub(crate) variables: Vec<Value>,
    pub(crate) slots: Vec<SlotState>,
    pub(crate) begun: bool,
}

impl GraphState {
    pub fn new(program: &GraphProgram) -> Self {
        Self {
            registers: program.registers.clone(),
            variables: program
                .state_layout
                .variables
                .iter()
                .map(|v| v.default)
                .collect(),
            slots: program
                .state_layout
                .nodes
                .iter()
                .map(|s| SlotState::initial(s.kind))
                .collect(),
            begun: false,
        }
    }

    pub fn variables(&self) -> &[Value] {
        &self.variables
    }

    /// The register file, which both back ends leave the same (SCRIPT-06).
    pub fn registers(&self) -> &[Value] {
        &self.registers
    }

    pub fn slots(&self) -> &[SlotState] {
        &self.slots
    }

    /// Whether begin-play has run.
    pub fn begun(&self) -> bool {
        self.begun
    }
}

/// Reusable buffers for one module, so a tick does not allocate.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    pub stack: Vec<Option<BlockId>>,
    /// The interpreter's host call arguments; compiled code passes its own.
    #[cfg(feature = "interpreter")]
    pub args: Vec<Value>,
    /// Each host item's reflected-call arguments (SCRIPT-18) and result slot (REFL-19), by
    /// [`GraphProgram::host_items`] index. One pair per item, not one shared, so two functions
    /// with differently shaped math arguments or results (a `Quat` and a `Transform`, say) each
    /// keep their shapes and neither call allocates once warm (SCRIPT-20).
    pub reflected: Vec<ReflectSlots>,
}

/// One reflected call site's reused values.
#[derive(Debug)]
pub(crate) struct ReflectSlots {
    pub args: Vec<euc_reflect::Value>,
    pub ret: euc_reflect::Value,
}

impl Default for ReflectSlots {
    fn default() -> Self {
        Self {
            args: Vec::new(),
            ret: euc_reflect::Value::Unit,
        }
    }
}

impl Scratch {
    pub fn for_program(program: &GraphProgram) -> Self {
        Self {
            stack: Vec::with_capacity(32),
            #[cfg(feature = "interpreter")]
            args: Vec::with_capacity(program.max_args),
            reflected: (0..program.host_items.len())
                .map(|_| ReflectSlots::default())
                .collect(),
        }
    }

    /// The reused values of host item `item`, made on first use when the scratch was not
    /// sized for the program.
    pub(crate) fn reflected(&mut self, item: u32) -> &mut ReflectSlots {
        let item = item as usize;
        if self.reflected.len() <= item {
            self.reflected.resize_with(item + 1, ReflectSlots::default);
        }
        &mut self.reflected[item]
    }
}

/// Per-tick counters. The ops a module ran in a tick are the budget it used (SCRIPT-27), so
/// charging touches only the budget.
#[derive(Debug, Default)]
pub(crate) struct Counters {
    pub host_calls: u64,
}

/// One module's run through one event or delay: the program, its state, the host's bindings
/// and context, and the tick. Both back ends run a block against it: the interpreter walks the
/// block's ops, and code from [`crate::emit_rust`] is the block's ops as Rust (SCRIPT-06). Its
/// methods are what generated code calls, and they are what the interpreter does, so the two
/// back ends read, write, call, charge and fault in one way.
pub struct Frame<'r, C> {
    pub(crate) program: &'r GraphProgram,
    pub(crate) state: &'r mut GraphState,
    pub(crate) scratch: &'r mut Scratch,
    pub(crate) resolved: &'r [usize],
    pub(crate) bindings: &'r mut HostBindings<C>,
    pub(crate) ctx: &'r mut C,
    pub(crate) env: &'r TickEnv<'r>,
    pub(crate) queue: &'r mut VecDeque<Queued>,
    /// The host's name id of each of the program's event names (SCRIPT-28).
    pub(crate) emits: &'r [u32],
    pub(crate) budget: &'r mut u64,
    pub(crate) counters: &'r mut Counters,
    /// Blocks with a breakpoint, by block index; empty when none is set.
    pub(crate) breaks: &'r [bool],
    /// The first breakpoint this module hit this tick.
    pub(crate) hit: &'r mut Option<RawHit>,
}

/// What a module looked like when a block with a breakpoint finished its ops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawHit {
    pub node: NodeId,
    pub registers: Vec<Value>,
    pub variables: Vec<Value>,
}

/// What generated code reads, writes and calls. Every read gives the type's zero for a
/// register of another type, as the interpreter always has.
impl<C> Frame<'_, C> {
    /// A register's value; `Bool(false)` past the end.
    #[inline]
    pub fn get(&self, reg: Reg) -> Value {
        self.state
            .registers
            .get(reg.0 as usize)
            .copied()
            .unwrap_or(Value::Bool(false))
    }

    /// Writes a register; a register past the end is ignored.
    #[inline]
    pub fn set(&mut self, reg: Reg, value: Value) {
        if let Some(slot) = self.state.registers.get_mut(reg.0 as usize) {
            *slot = value;
        }
    }

    /// A register read in place with one of [`rt`](crate::compiled::rt)'s value readers, which
    /// give the type's zero for a value of another type; `Bool(false)` past the end.
    #[inline]
    fn read<T>(&self, reg: Reg, of: impl Fn(&Value) -> T) -> T {
        of(self
            .state
            .registers
            .get(reg.0 as usize)
            .unwrap_or(&Value::Bool(false)))
    }

    /// A `Float` register, or an `Int` one widened.
    #[inline]
    pub fn float(&self, reg: Reg) -> f64 {
        self.read(reg, rt::float_of)
    }

    #[inline]
    pub fn int(&self, reg: Reg) -> i64 {
        self.read(reg, rt::int_of)
    }

    #[inline]
    pub fn boolean(&self, reg: Reg) -> bool {
        self.read(reg, rt::bool_of)
    }

    #[inline]
    pub fn vec3(&self, reg: Reg) -> Vec3 {
        self.read(reg, rt::vec3_of)
    }

    #[inline]
    pub fn vec2(&self, reg: Reg) -> Vec2 {
        self.read(reg, rt::vec2_of)
    }

    #[inline]
    pub fn vec4(&self, reg: Reg) -> Vec4 {
        self.read(reg, rt::vec4_of)
    }

    #[inline]
    pub fn quat(&self, reg: Reg) -> Quat {
        self.read(reg, rt::quat_of)
    }

    #[inline]
    pub fn transform(&self, reg: Reg) -> Transform {
        self.read(reg, rt::transform_of)
    }

    #[inline]
    pub fn entity(&self, reg: Reg) -> Option<Entity> {
        self.read(reg, rt::entity_of)
    }

    /// A `Float` register as an `f32` part of a vector or quaternion.
    #[cfg(feature = "interpreter")]
    fn part(&self, reg: Reg) -> f32 {
        self.float(reg) as f32
    }

    /// Takes one op from the module's budget for this tick; charged before every op and every
    /// terminator.
    #[inline]
    pub fn charge(&mut self) -> Result<(), String> {
        self.charge_n(1)
    }

    /// Takes `n` ops from the budget at once, for a run of ops of which only the last can have
    /// an effect anyone sees (SCRIPT-27). When fewer than `n` are left, the interpreter would
    /// have run as many ops as are left and faulted charging the next: this takes what is left,
    /// which counts as run, and faults with the same message.
    #[inline]
    pub fn charge_n(&mut self, n: u64) -> Result<(), String> {
        if *self.budget < n {
            return Err(self.overrun());
        }
        *self.budget -= n;
        Ok(())
    }

    /// [`Self::charge_n`] for a run that ends with block `block`'s terminator. When only the
    /// terminator's charge is short, the interpreter would have finished the block's ops and
    /// checked its breakpoint first, so this checks it too before faulting.
    #[inline]
    pub fn charge_end(&mut self, n: u64, block: BlockId) -> Result<(), String> {
        if *self.budget < n {
            if *self.budget + 1 == n {
                self.end_block(block);
            }
            return Err(self.overrun());
        }
        *self.budget -= n;
        Ok(())
    }

    /// [`Self::charge_n`] for a run that goes over the ends of blocks into a block emitted after
    /// them (SCRIPT-28). `ends` gives, for each block whose ops end inside the run, how many of
    /// the run's charges come before its terminator's: when the budget is short, the interpreter
    /// would have checked the breakpoint of every block whose ops it finished, so this checks
    /// those first.
    #[inline]
    pub fn charge_over(&mut self, n: u64, ends: &[(u64, BlockId)]) -> Result<(), String> {
        if *self.budget < n {
            self.short_over(ends);
            return Err(self.overrun());
        }
        *self.budget -= n;
        Ok(())
    }

    #[cold]
    fn short_over(&mut self, ends: &[(u64, BlockId)]) {
        for (before, block) in ends {
            if *self.budget >= *before {
                self.end_block(*block);
            }
        }
    }

    /// Runs the budget out: the ops that were left count as run, and the budget faults.
    #[cold]
    fn overrun(&mut self) -> String {
        *self.budget = 0;
        "ran over its op budget for this tick".into()
    }

    /// Reads graph variable `var` into `dst`.
    pub fn load_var(&mut self, var: u32, dst: Reg) -> Result<(), String> {
        let v = self.var(var)?;
        self.set(dst, v);
        Ok(())
    }

    /// Graph variable `var`'s value, always of its start value's type.
    #[inline]
    pub fn var(&self, var: u32) -> Result<Value, String> {
        self.state
            .variables
            .get(var as usize)
            .copied()
            .ok_or_else(|| "variable is missing".to_string())
    }

    /// Writes graph variable `var`, converted to its type; a value that does not convert
    /// leaves it as it was.
    #[inline]
    pub fn store_var(&mut self, var: u32, value: Value) -> Result<(), String> {
        let Some(slot) = self.state.variables.get_mut(var as usize) else {
            return Err("variable is missing".into());
        };
        // A value of the variable's own type converts to itself.
        if std::mem::discriminant(slot) == std::mem::discriminant(&value) {
            *slot = value;
        } else {
            *slot = value.convert(slot.ty()).unwrap_or(*slot);
        }
        Ok(())
    }

    /// Reads host property `item` (an index into [`GraphProgram::host_items`]) into `dst`,
    /// converted to `dst`'s type.
    pub fn host_get(&mut self, item: u32, dst: Reg) -> Result<(), String> {
        let want = self.get(dst).ty();
        let value = self.host_value(item, want)?;
        self.set(dst, value);
        Ok(())
    }

    /// Host property `item`'s value converted to `want`: what [`Self::host_get`] writes, for
    /// compiled code that keeps it in a typed local (SCRIPT-27).
    pub fn host_value(&mut self, item: u32, want: PinType) -> Result<Value, String> {
        let index = self.resolved_index(item)?;
        self.counters.host_calls += 1;
        let value = match self.bindings.binding_mut(index) {
            Some(Binding::Property { get, .. }) => get(self.ctx),
            _ => return Err(self.item_error(item, "is not a property")),
        };
        value
            .convert(want)
            .ok_or_else(|| self.item_error(item, "returned the wrong type"))
    }

    /// Writes host property `item`.
    pub fn host_set(&mut self, item: u32, value: Value) -> Result<(), String> {
        let index = self.resolved_index(item)?;
        self.counters.host_calls += 1;
        match self.bindings.binding_mut(index) {
            Some(Binding::Property { set: Some(set), .. }) => set(self.ctx, value),
            _ => return Err(self.item_error(item, "is not a writable property")),
        }
        Ok(())
    }

    /// Calls host function `item` through the bindings (a closure, or a reflected function
    /// through `FnInfo::call`), writing its result into `dst` converted to `dst`'s type.
    pub fn host_call(&mut self, item: u32, args: &[Value], dst: Option<Reg>) -> Result<(), String> {
        match dst {
            Some(dst) => {
                let want = self.get(dst).ty();
                let value = self.host_call_value(item, args, want)?;
                self.set(dst, value);
                Ok(())
            }
            None => self.call_item(item, args).map(|_| ()),
        }
    }

    /// Calls host function `item` through the bindings and gives its result converted to
    /// `want`: what [`Self::host_call`] writes, for compiled code that keeps it in a typed local
    /// (SCRIPT-27).
    pub fn host_call_value(
        &mut self,
        item: u32,
        args: &[Value],
        want: PinType,
    ) -> Result<Value, String> {
        self.call_item(item, args)?
            .and_then(|v| v.convert(want))
            .ok_or_else(|| self.item_error(item, "returned the wrong type"))
    }

    fn call_item(&mut self, item: u32, args: &[Value]) -> Result<Option<Value>, String> {
        let index = self.resolved_index(item)?;
        self.counters.host_calls += 1;
        let scratch = &mut *self.scratch;
        let result = match self.bindings.binding_mut(index) {
            Some(Binding::Function(call)) => call(self.ctx, args),
            Some(Binding::Reflected(call)) => {
                let slots = scratch.reflected(item);
                call.call(self.ctx, args, &mut slots.args, &mut slots.ret)
            }
            _ => return Err(self.item_error(item, "is not a function")),
        };
        result.map_err(|msg| self.item_error(item, &format!("failed: {msg}")))
    }

    /// Counts a host call that generated code makes itself, by the function's Rust path, and
    /// lends it the host context.
    pub fn direct_call(&mut self) -> &mut C {
        self.counters.host_calls += 1;
        self.ctx
    }

    /// Samples the wind at `position` and `altitude` at the tick's game time: velocity, speed
    /// and gust. Calm air without a wind field.
    pub fn wind(&self, position: Vec3, altitude: f32) -> (Vec3, f64, f64) {
        let sample = self.env.wind.map(|wind| {
            wind.sample(
                WorldPos(DVec3::new(
                    f64::from(position.x),
                    f64::from(position.y),
                    f64::from(position.z),
                )),
                altitude,
                self.env.game_seconds,
            )
        });
        let (v, g) = sample
            .map(|s| (s.velocity_m_s, s.gust))
            .unwrap_or((Vec3::ZERO, 0.0));
        (v, f64::from(v.length()), f64::from(g))
    }

    /// The tick's game time in seconds.
    pub fn game_seconds(&self) -> f64 {
        self.env.game_seconds
    }

    /// Graph variable `var` read in place with one of [`rt`](crate::compiled::rt)'s value
    /// readers (SCRIPT-28): [`Self::var`] without copying the value.
    #[inline]
    pub fn var_as<T>(&self, var: u32, of: fn(&Value) -> T) -> Result<T, String> {
        match self.state.variables.get(var as usize) {
            Some(value) => Ok(of(value)),
            None => Err("variable is missing".to_string()),
        }
    }

    /// The fixed tick number.
    pub fn tick(&self) -> i64 {
        self.env.tick as i64
    }

    /// Raises the custom event at index `event` of [`GraphProgram::event_names`].
    pub fn emit(&mut self, event: u32) -> Result<(), String> {
        let id = self
            .emits
            .get(event as usize)
            .ok_or("event name is missing")?;
        self.queue.push_back(Queued::custom(*id));
        Ok(())
    }

    /// A block finished its ops: records the module's first breakpoint hit of the tick when the
    /// block's node has one.
    #[inline]
    pub fn end_block(&mut self, block: BlockId) {
        if self.breaks.is_empty() {
            return;
        }
        self.end_block_slow(block);
    }

    #[cold]
    fn end_block_slow(&mut self, block: BlockId) {
        if self.hit.is_none() && self.breaks.get(block.0 as usize) == Some(&true) {
            let node = self
                .program
                .blocks
                .get(block.0 as usize)
                .map_or(NodeId(0), |b| b.node);
            *self.hit = Some(RawHit {
                node,
                registers: self.state.registers.clone(),
                variables: self.state.variables.clone(),
            });
        }
    }

    /// `flow.sequence`: runs each path to its end, in order, after this one.
    pub fn sequence(&mut self, targets: &[Option<BlockId>]) -> Option<BlockId> {
        for target in targets.iter().rev() {
            self.scratch.stack.push(*target);
        }
        None
    }

    /// [`Self::sequence`] for code that runs on at the first target (SCRIPT-28): queues the
    /// others and gives the first, so the targets run in the same order.
    #[inline]
    pub fn sequence_first(&mut self, targets: &[Option<BlockId>]) -> Option<BlockId> {
        let (first, rest) = targets.split_first()?;
        for target in rest.iter().rev() {
            self.scratch.stack.push(*target);
        }
        *first
    }

    /// `flow.gate`, entered on `action`'s pin.
    pub fn gate(
        &mut self,
        slot: u32,
        action: GateAction,
        exit: Option<BlockId>,
    ) -> Result<Option<BlockId>, String> {
        let Some(SlotState::Gate { open }) = self.state.slots.get_mut(slot as usize) else {
            return Err("gate state is missing".into());
        };
        Ok(match action {
            GateAction::Enter => {
                if *open {
                    exit
                } else {
                    None
                }
            }
            GateAction::Open => {
                *open = true;
                None
            }
            GateAction::Close => {
                *open = false;
                None
            }
            GateAction::Toggle => {
                *open = !*open;
                None
            }
        })
    }

    /// `flow.do_once`, entered on `in`, or on `reset` when `reset`.
    pub fn do_once(
        &mut self,
        slot: u32,
        reset: bool,
        completed: Option<BlockId>,
    ) -> Result<Option<BlockId>, String> {
        let Some(SlotState::DoOnce { done }) = self.state.slots.get_mut(slot as usize) else {
            return Err("do-once state is missing".into());
        };
        Ok(if reset {
            *done = false;
            None
        } else if *done {
            None
        } else {
            *done = true;
            completed
        })
    }

    /// `flow.delay`: continues at `completed` after `ticks` fixed ticks; ignored while waiting.
    pub fn delay(
        &mut self,
        slot: u32,
        ticks: i64,
        completed: Option<BlockId>,
    ) -> Result<Option<BlockId>, String> {
        let now = self.env.tick;
        let Some(SlotState::Delay { due }) = self.state.slots.get_mut(slot as usize) else {
            return Err("delay state is missing".into());
        };
        Ok(if due.is_some() {
            None
        } else if ticks <= 0 {
            completed
        } else {
            *due = Some(now.saturating_add(ticks as u64));
            None
        })
    }

    fn resolved_index(&self, item: u32) -> Result<usize, String> {
        self.resolved
            .get(item as usize)
            .copied()
            .ok_or_else(|| self.item_error(item, "is not registered"))
    }

    fn item_error(&self, item: u32, what: &str) -> String {
        let name = self
            .program
            .host_items
            .get(item as usize)
            .map(String::as_str)
            .unwrap_or("?");
        format!("host item {name} {what}")
    }
}

impl<C> Frame<'_, C> {
    /// Runs from `start` until every path ends, a block at a time through `step`: the
    /// interpreter's `Frame::block` or a compiled graph's block function.
    pub(crate) fn run_with(
        &mut self,
        start: Option<BlockId>,
        step: impl Fn(&mut Self, BlockId) -> Result<Option<BlockId>, String>,
    ) -> Result<(), String> {
        self.scratch.stack.clear();
        self.scratch.stack.push(start);
        while let Some(next) = self.scratch.stack.pop() {
            let mut cursor = next;
            while let Some(block_id) = cursor {
                cursor = step(self, block_id)?;
            }
        }
        Ok(())
    }
}

/// The interpreter: development builds only (`euc_script`'s `interpreter` feature, SCRIPT-25).
/// A build without it runs graphs only as compiled code.
#[cfg(feature = "interpreter")]
impl<C> Frame<'_, C> {
    /// Runs from `start` on the interpreter.
    pub(crate) fn run(&mut self, start: Option<BlockId>) -> Result<(), String> {
        self.run_with(start, Self::block)
    }

    fn make(&self, what: Compound, p: [Reg; 4]) -> Value {
        match what {
            Compound::Vec2 => Value::Vec2(Vec2::new(self.part(p[0]), self.part(p[1]))),
            Compound::Vec4 => Value::Vec4(Vec4::new(
                self.part(p[0]),
                self.part(p[1]),
                self.part(p[2]),
                self.part(p[3]),
            )),
            Compound::Quat => Value::Quat(rt::quat_make(
                self.part(p[0]),
                self.part(p[1]),
                self.part(p[2]),
                self.part(p[3]),
            )),
            Compound::Transform => Value::Transform(Transform {
                translation: self.vec3(p[0]),
                rotation: self.quat(p[1]),
                scale: self.vec3(p[2]),
            }),
        }
    }

    fn break_into(&mut self, what: Compound, src: Reg, p: [Reg; 4]) {
        let floats = |v: [f32; 4]| v.map(|x| Value::Float(f64::from(x)));
        let parts = match what {
            Compound::Vec2 => {
                let v = self.vec2(src);
                floats([v.x, v.y, 0.0, 0.0])
            }
            Compound::Vec4 => floats(self.vec4(src).to_array()),
            Compound::Quat => {
                let q = self.quat(src);
                floats([q.x, q.y, q.z, q.w])
            }
            Compound::Transform => {
                let t = self.transform(src);
                [
                    Value::Vec3(t.translation),
                    Value::Quat(t.rotation),
                    Value::Vec3(t.scale),
                    Value::Float(0.0),
                ]
            }
        };
        for (reg, value) in p.into_iter().zip(parts).take(what.parts()) {
            self.set(reg, value);
        }
    }

    fn block(&mut self, id: BlockId) -> Result<Option<BlockId>, String> {
        let program = self.program;
        let Some(block) = program.blocks.get(id.0 as usize) else {
            return Err(rt::missing_block(id));
        };
        for (index, op) in block.ops.iter().enumerate() {
            self.charge()?;
            if let Err(message) = self.op(op) {
                return Err(self.at_op(id, index, message));
            }
        }
        self.end_block(id);
        self.charge()?;
        match &block.term {
            IrTerm::Goto(next) => Ok(*next),
            IrTerm::Branch {
                cond,
                on_true,
                on_false,
            } => Ok(if self.boolean(*cond) {
                *on_true
            } else {
                *on_false
            }),
            IrTerm::Sequence(targets) => Ok(self.sequence(targets)),
            IrTerm::Gate { slot, action, exit } => self.gate(*slot, *action, *exit),
            IrTerm::DoOnce {
                slot,
                reset,
                completed,
            } => self.do_once(*slot, *reset, *completed),
            IrTerm::Delay {
                slot,
                ticks,
                completed,
            } => {
                let ticks = self.int(*ticks);
                self.delay(*slot, ticks, *completed)
            }
        }
    }

    fn op(&mut self, op: &IrOp) -> Result<(), String> {
        match op {
            IrOp::Unary { op, dst, a } => {
                let v = match op {
                    UnaryOp::FloatAbs => Value::Float(self.float(*a).abs()),
                    UnaryOp::FloatNeg => Value::Float(-self.float(*a)),
                    UnaryOp::FloatFloor => Value::Int(rt::floor_to_int(self.float(*a))),
                    UnaryOp::FloatRound => Value::Int(rt::round_to_int(self.float(*a))),
                    UnaryOp::Vec3Length => Value::Float(f64::from(self.vec3(*a).length())),
                    UnaryOp::BoolNot => Value::Bool(!self.boolean(*a)),
                    UnaryOp::EntityValid => {
                        Value::Bool(matches!(self.get(*a), Value::Entity(Some(_))))
                    }
                    UnaryOp::Vec2Length => Value::Float(f64::from(self.vec2(*a).length())),
                    UnaryOp::Vec4Length => Value::Float(f64::from(self.vec4(*a).length())),
                    UnaryOp::QuatInverse => Value::Quat(self.quat(*a).inverse()),
                    UnaryOp::QuatFromEuler => Value::Quat(rt::quat_from_euler(self.vec3(*a))),
                    UnaryOp::QuatToEuler => Value::Vec3(rt::quat_to_euler(self.quat(*a))),
                    UnaryOp::TransformInverse => Value::Transform(self.transform(*a).inverse()),
                };
                self.set(*dst, v);
            }
            IrOp::Binary { op, dst, a, b } => {
                let v = self.binary(*op, *a, *b);
                self.set(*dst, v);
            }
            IrOp::Ternary { op, dst, a, b, c } => {
                let v = self.ternary(*op, *a, *b, *c);
                self.set(*dst, v);
            }
            IrOp::MakeVec3 { dst, x, y, z } => {
                let v = Vec3::new(self.part(*x), self.part(*y), self.part(*z));
                self.set(*dst, Value::Vec3(v));
            }
            IrOp::BreakVec3 { src, x, y, z } => {
                let v = self.vec3(*src);
                self.set(*x, Value::Float(f64::from(v.x)));
                self.set(*y, Value::Float(f64::from(v.y)));
                self.set(*z, Value::Float(f64::from(v.z)));
            }
            IrOp::Make { what, dst, parts } => {
                let v = self.make(*what, *parts);
                self.set(*dst, v);
            }
            IrOp::Break { what, src, parts } => self.break_into(*what, *src, *parts),
            IrOp::Widen { dst, src } => {
                let v = self.float(*src);
                self.set(*dst, Value::Float(v));
            }
            IrOp::Copy { dst, src } => {
                let v = self.get(*src);
                self.set(*dst, v);
            }
            IrOp::LoadVar { dst, var } => self.load_var(*var, *dst)?,
            IrOp::StoreVar { var, src } => {
                let v = self.get(*src);
                self.store_var(*var, v)?;
            }
            IrOp::HostGet { dst, item } => self.host_get(*item, *dst)?,
            IrOp::HostSet { item, src } => {
                let value = self.get(*src);
                self.host_set(*item, value)?;
            }
            IrOp::HostCall { item, args, dst } => {
                let mut values = std::mem::take(&mut self.scratch.args);
                values.clear();
                values.extend(args.iter().map(|reg| self.get(*reg)));
                let result = self.host_call(*item, &values, *dst);
                self.scratch.args = values;
                result?;
            }
            IrOp::Wind {
                position,
                altitude,
                velocity,
                speed,
                gust,
            } => {
                let (v, s, g) = self.wind(self.vec3(*position), self.part(*altitude));
                self.set(*velocity, Value::Vec3(v));
                self.set(*speed, Value::Float(s));
                self.set(*gust, Value::Float(g));
            }
            IrOp::Time { seconds, tick } => {
                self.set(*seconds, Value::Float(self.game_seconds()));
                self.set(*tick, Value::Int(self.tick()));
            }
            IrOp::Emit { event } => self.emit(*event)?,
        }
        Ok(())
    }

    fn ternary(&self, op: TernaryOp, a: Reg, b: Reg, c: Reg) -> Value {
        let (fa, fb, fc) = (self.float(a), self.float(b), self.float(c));
        match op {
            TernaryOp::FloatClamp => Value::Float(rt::float_clamp(fa, fb, fc)),
            TernaryOp::FloatLerp => Value::Float(rt::float_lerp(fa, fb, fc)),
            TernaryOp::QuatSlerp => Value::Quat(self.quat(a).slerp(self.quat(b), self.part(c))),
        }
    }

    fn binary(&self, op: BinaryOp, a: Reg, b: Reg) -> Value {
        let ff = |f: fn(f64, f64) -> f64| Value::Float(f(self.float(a), self.float(b)));
        let ii = |f: fn(i64, i64) -> i64| Value::Int(f(self.int(a), self.int(b)));
        let cmp = |f: fn(f64, f64) -> bool| Value::Bool(f(self.float(a), self.float(b)));
        let bb = |f: fn(bool, bool) -> bool| Value::Bool(f(self.boolean(a), self.boolean(b)));
        match op {
            BinaryOp::FloatAdd => ff(rt::float_add),
            BinaryOp::FloatSub => ff(rt::float_sub),
            BinaryOp::FloatMul => ff(rt::float_mul),
            BinaryOp::FloatDiv => ff(rt::float_div),
            BinaryOp::FloatMin => ff(rt::float_min),
            BinaryOp::FloatMax => ff(rt::float_max),
            BinaryOp::IntAdd => ii(i64::wrapping_add),
            BinaryOp::IntSub => ii(i64::wrapping_sub),
            BinaryOp::IntMul => ii(i64::wrapping_mul),
            BinaryOp::IntDiv => ii(rt::int_div),
            BinaryOp::IntRem => ii(rt::int_rem),
            BinaryOp::IntMin => ii(i64::min),
            BinaryOp::IntMax => ii(i64::max),
            BinaryOp::Vec3Add => Value::Vec3(self.vec3(a) + self.vec3(b)),
            BinaryOp::Vec3Sub => Value::Vec3(self.vec3(a) - self.vec3(b)),
            BinaryOp::Vec3Scale => Value::Vec3(self.vec3(a) * self.part(b)),
            BinaryOp::Vec3Dot => Value::Float(f64::from(self.vec3(a).dot(self.vec3(b)))),
            BinaryOp::Lt => cmp(|a, b| a < b),
            BinaryOp::Le => cmp(|a, b| a <= b),
            BinaryOp::Gt => cmp(|a, b| a > b),
            BinaryOp::Ge => cmp(|a, b| a >= b),
            BinaryOp::Eq => cmp(|a, b| a == b),
            BinaryOp::Ne => cmp(|a, b| a != b),
            BinaryOp::BoolAnd => bb(|a, b| a && b),
            BinaryOp::BoolOr => bb(|a, b| a || b),
            BinaryOp::BoolXor => bb(|a, b| a ^ b),
            BinaryOp::EntityEq => Value::Bool(self.get(a) == self.get(b)),
            BinaryOp::Vec2Add => Value::Vec2(self.vec2(a) + self.vec2(b)),
            BinaryOp::Vec2Sub => Value::Vec2(self.vec2(a) - self.vec2(b)),
            BinaryOp::Vec2Scale => Value::Vec2(self.vec2(a) * self.part(b)),
            BinaryOp::Vec2Dot => Value::Float(f64::from(self.vec2(a).dot(self.vec2(b)))),
            BinaryOp::Vec4Add => Value::Vec4(self.vec4(a) + self.vec4(b)),
            BinaryOp::Vec4Sub => Value::Vec4(self.vec4(a) - self.vec4(b)),
            BinaryOp::Vec4Scale => Value::Vec4(self.vec4(a) * self.part(b)),
            BinaryOp::Vec4Dot => Value::Float(f64::from(self.vec4(a).dot(self.vec4(b)))),
            BinaryOp::QuatMul => Value::Quat(self.quat(a) * self.quat(b)),
            BinaryOp::QuatRotate => Value::Vec3(self.quat(a).rotate(self.vec3(b))),
            BinaryOp::QuatFromAxisAngle => {
                Value::Quat(rt::quat_from_axis_angle(self.vec3(a), self.part(b)))
            }
            BinaryOp::TransformMul => {
                Value::Transform(self.transform(a).mul_transform(&self.transform(b)))
            }
            BinaryOp::TransformPoint => {
                Value::Vec3(self.transform(a).transform_point(self.vec3(b)))
            }
        }
    }

    /// An op's error, prefixed with the node it came from (`node <id>: `).
    fn at_op(&self, block: BlockId, op: usize, message: String) -> String {
        let loc = IrLoc {
            block,
            op: op as u32,
        };
        match self.program.node_at(loc) {
            Some(node) => rt::at_node(node.0, message),
            None => message,
        }
    }
}

/// Maps a program's host item names to binding indices.
pub(crate) fn resolve<C>(
    program: &GraphProgram,
    bindings: &HostBindings<C>,
) -> Result<Vec<usize>, String> {
    program
        .host_items
        .iter()
        .map(|name| {
            bindings
                .index_of(name)
                .ok_or_else(|| format!("host item {name} is not registered"))
        })
        .collect()
}

/// For each node slot, where its delay continues, if it is a delay.
pub(crate) fn delay_targets(program: &GraphProgram) -> Vec<Option<BlockId>> {
    let mut targets = vec![None; program.state_layout.nodes.len()];
    for block in &program.blocks {
        if let IrTerm::Delay {
            slot, completed, ..
        } = &block.term
            && let Some(target) = targets.get_mut(*slot as usize)
        {
            *target = *completed;
        }
    }
    targets
}

#[cfg(test)]
mod charge_tests {
    use super::*;
    use crate::api::ApiVersion;
    use crate::compiled::GraphLayout;

    /// Runs `body` on a frame over a one-block program from node 5, with `budget` ops left and
    /// a breakpoint on the block when `brk`. Gives the budget left, the result and the hit.
    fn on_frame(
        budget: u64,
        brk: bool,
        body: impl FnOnce(&mut Frame<'_, ()>) -> Result<(), String>,
    ) -> (u64, Result<(), String>, Option<RawHit>) {
        let program = GraphLayout::new(0, 1, 0)
            .registers(&[Value::Int(7)])
            .block(5)
            .into_program();
        let mut state = GraphState::new(&program);
        let mut scratch = Scratch::for_program(&program);
        let mut bindings = HostBindings::<()>::new(ApiVersion::new(1, 0));
        let env = TickEnv::fixed(0, 1.0 / 30.0);
        let mut queue = VecDeque::new();
        let (mut left, mut counters, mut hit) = (budget, Counters::default(), None);
        let breaks = if brk { vec![true] } else { Vec::new() };
        let result = body(&mut Frame {
            program: &program,
            state: &mut state,
            scratch: &mut scratch,
            resolved: &[],
            bindings: &mut bindings,
            ctx: &mut (),
            env: &env,
            queue: &mut queue,
            emits: &[],
            budget: &mut left,
            counters: &mut counters,
            breaks: &breaks,
            hit: &mut hit,
        });
        (left, result, hit)
    }

    const OVERRUN: &str = "ran over its op budget for this tick";

    #[test]
    fn charge_n_takes_a_group_or_runs_the_budget_out() {
        let (left, result, _) = on_frame(10, false, |f| f.charge_n(4));
        assert_eq!((left, result), (6, Ok(())));
        // Short: what is left counts as run (the interpreter would have run that many quiet
        // ops), and the fault is the one charging per op gives.
        let (left, result, _) = on_frame(3, false, |f| f.charge_n(4));
        assert_eq!((left, result), (0, Err(OVERRUN.to_string())));
        let (left, result, _) = on_frame(0, false, |f| f.charge());
        assert_eq!((left, result), (0, Err(OVERRUN.to_string())));
    }

    #[test]
    fn charge_end_hits_a_breakpoint_only_when_the_terminator_is_short() {
        // Every op but the terminator's charge fits: the block's ops ran, so it hits.
        let (left, result, hit) = on_frame(3, true, |f| f.charge_end(4, BlockId(0)));
        assert_eq!((left, result), (0, Err(OVERRUN.to_string())));
        let hit = hit.expect("the breakpoint hits");
        assert_eq!((hit.node, hit.registers), (NodeId(5), vec![Value::Int(7)]));
        // Short sooner: an op inside the block faults first, so it does not.
        let (_, result, hit) = on_frame(2, true, |f| f.charge_end(4, BlockId(0)));
        assert!(result.is_err() && hit.is_none());
        // Enough: the charge records nothing; the block's own `end_block` does.
        let (left, result, hit) = on_frame(4, true, |f| f.charge_end(4, BlockId(0)));
        assert_eq!((left, result), (0, Ok(())));
        assert!(hit.is_none());
    }

    #[test]
    fn charge_over_hits_the_breakpoints_of_blocks_a_short_budget_finishes() {
        // Block 0's ops are the run's first 2 charges, its terminator the third, and 3 more
        // charges follow in the next block. With 2 or more left, block 0's ops all ran.
        let ends = [(2, BlockId(0))];
        let (left, result, hit) = on_frame(4, true, |f| f.charge_over(6, &ends));
        assert_eq!((left, result), (0, Err(OVERRUN.to_string())));
        assert_eq!(hit.expect("the breakpoint hits").node, NodeId(5));
        let (_, result, hit) = on_frame(2, true, |f| f.charge_over(6, &ends));
        assert!(result.is_err() && hit.is_some());
        let (_, result, hit) = on_frame(1, true, |f| f.charge_over(6, &ends));
        assert!(result.is_err() && hit.is_none());
        let (left, result, hit) = on_frame(6, true, |f| f.charge_over(6, &ends));
        assert_eq!((left, result), (0, Ok(())));
        assert!(hit.is_none());
    }
}
