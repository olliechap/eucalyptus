//! The register interpreter that runs a [`GraphProgram`] on the fixed tick.

use std::collections::VecDeque;

use euc_ecs::Entity;
use euc_math::{DVec3, Quat, Transform, Vec2, Vec3, Vec4, WorldPos};
use euc_weather::WindField;

use crate::api::{Binding, HostBindings};
use crate::graph::{NodeId, Value};
use crate::ir::{
    BinaryOp, BlockId, Compound, EntryEvent, GateAction, GraphProgram, IrLoc, IrOp, IrTerm,
    NodeStateKind, Reg, TernaryOp, UnaryOp,
};
use crate::rotation;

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

impl ScriptEvent {
    pub(crate) fn matches(&self, entry: &EntryEvent) -> bool {
        match (self, entry) {
            (
                ScriptEvent::TriggerEnter { trigger, .. },
                EntryEvent::TriggerEnter { trigger: want },
            )
            | (
                ScriptEvent::TriggerExit { trigger, .. },
                EntryEvent::TriggerExit { trigger: want },
            ) => want.as_deref().is_none_or(|w| w == trigger),
            (ScriptEvent::Custom(name), EntryEvent::Custom { name: want }) => name == want,
            _ => false,
        }
    }

    pub(crate) fn other(&self) -> Option<Entity> {
        match self {
            ScriptEvent::TriggerEnter { other, .. } | ScriptEvent::TriggerExit { other, .. } => {
                *other
            }
            ScriptEvent::Custom(_) => None,
        }
    }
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

    pub fn slots(&self) -> &[SlotState] {
        &self.slots
    }

    /// Whether begin-play has run.
    pub fn begun(&self) -> bool {
        self.begun
    }
}

/// Reusable buffers for one module, so a tick does not allocate.
#[derive(Debug)]
pub(crate) struct Scratch {
    pub stack: Vec<Option<BlockId>>,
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

impl Default for Scratch {
    fn default() -> Self {
        Self {
            stack: Vec::new(),
            args: Vec::new(),
            reflected: Vec::new(),
        }
    }
}

impl Scratch {
    pub fn for_program(program: &GraphProgram) -> Self {
        Self {
            stack: Vec::with_capacity(32),
            args: Vec::with_capacity(program.max_args),
            reflected: (0..program.host_items.len())
                .map(|_| ReflectSlots::default())
                .collect(),
        }
    }

    /// The reused values of host item `item`, made on first use when the scratch was not
    /// sized for the program.
    fn reflected(&mut self, item: u32) -> &mut ReflectSlots {
        let item = item as usize;
        if self.reflected.len() <= item {
            self.reflected.resize_with(item + 1, ReflectSlots::default);
        }
        &mut self.reflected[item]
    }
}

/// Per-run counters.
#[derive(Debug, Default)]
pub(crate) struct Counters {
    pub ops: u64,
    pub host_calls: u64,
}

pub(crate) struct Run<'r, C> {
    pub program: &'r GraphProgram,
    pub state: &'r mut GraphState,
    pub scratch: &'r mut Scratch,
    pub resolved: &'r [usize],
    pub bindings: &'r mut HostBindings<C>,
    pub ctx: &'r mut C,
    pub env: &'r TickEnv<'r>,
    pub queue: &'r mut VecDeque<ScriptEvent>,
    pub budget: &'r mut u64,
    pub counters: &'r mut Counters,
    /// Blocks with a breakpoint, by block index; empty when none is set.
    pub breaks: &'r [bool],
    /// The first breakpoint this module hit this tick.
    pub hit: &'r mut Option<RawHit>,
}

/// What a module looked like when a block with a breakpoint finished its ops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawHit {
    pub node: NodeId,
    pub registers: Vec<Value>,
    pub variables: Vec<Value>,
}

impl<C> Run<'_, C> {
    fn get(&self, reg: Reg) -> Value {
        self.state
            .registers
            .get(reg.0 as usize)
            .copied()
            .unwrap_or(Value::Bool(false))
    }

    fn set(&mut self, reg: Reg, value: Value) {
        if let Some(slot) = self.state.registers.get_mut(reg.0 as usize) {
            *slot = value;
        }
    }

    fn float(&self, reg: Reg) -> f64 {
        self.get(reg).as_float().unwrap_or(0.0)
    }

    fn int(&self, reg: Reg) -> i64 {
        self.get(reg).as_int().unwrap_or(0)
    }

    fn boolean(&self, reg: Reg) -> bool {
        self.get(reg).as_bool().unwrap_or(false)
    }

    fn vec3(&self, reg: Reg) -> Vec3 {
        self.get(reg).as_vec3().unwrap_or(Vec3::ZERO)
    }

    fn vec2(&self, reg: Reg) -> Vec2 {
        self.get(reg).as_vec2().unwrap_or(Vec2::ZERO)
    }

    fn vec4(&self, reg: Reg) -> Vec4 {
        self.get(reg).as_vec4().unwrap_or(Vec4::ZERO)
    }

    fn quat(&self, reg: Reg) -> Quat {
        self.get(reg).as_quat().unwrap_or(Quat::IDENTITY)
    }

    fn transform(&self, reg: Reg) -> Transform {
        self.get(reg).as_transform().unwrap_or(Transform::IDENTITY)
    }

    /// A `Float` register as an `f32` part of a vector or quaternion.
    fn part(&self, reg: Reg) -> f32 {
        self.float(reg) as f32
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
            Compound::Quat => Value::Quat(rotation::normalize(Quat {
                x: self.part(p[0]),
                y: self.part(p[1]),
                z: self.part(p[2]),
                w: self.part(p[3]),
            })),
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

    fn charge(&mut self) -> Result<(), String> {
        if *self.budget == 0 {
            return Err("ran over its op budget for this tick".into());
        }
        *self.budget -= 1;
        self.counters.ops += 1;
        Ok(())
    }

    /// Runs from `start` until every path ends.
    pub fn run(&mut self, start: Option<BlockId>) -> Result<(), String> {
        self.scratch.stack.clear();
        self.scratch.stack.push(start);
        while let Some(next) = self.scratch.stack.pop() {
            let mut cursor = next;
            while let Some(block_id) = cursor {
                cursor = self.block(block_id)?;
            }
        }
        Ok(())
    }

    fn block(&mut self, id: BlockId) -> Result<Option<BlockId>, String> {
        let program = self.program;
        let Some(block) = program.blocks.get(id.0 as usize) else {
            return Err(format!("jump to missing block {}", id.0));
        };
        for (index, op) in block.ops.iter().enumerate() {
            self.charge()?;
            if let Err(message) = self.op(op) {
                return Err(self.at_op(id, index, message));
            }
        }
        if self.hit.is_none() && self.breaks.get(id.0 as usize) == Some(&true) {
            *self.hit = Some(RawHit {
                node: block.node,
                registers: self.state.registers.clone(),
                variables: self.state.variables.clone(),
            });
        }
        self.charge()?;
        Ok(match &block.term {
            IrTerm::Goto(next) => *next,
            IrTerm::Branch {
                cond,
                on_true,
                on_false,
            } => {
                if self.boolean(*cond) {
                    *on_true
                } else {
                    *on_false
                }
            }
            IrTerm::Sequence(targets) => {
                for target in targets.iter().rev() {
                    self.scratch.stack.push(*target);
                }
                None
            }
            IrTerm::Gate { slot, action, exit } => {
                let Some(SlotState::Gate { open }) = self.state.slots.get_mut(*slot as usize)
                else {
                    return Err("gate state is missing".into());
                };
                match action {
                    GateAction::Enter => {
                        if *open {
                            *exit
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
                }
            }
            IrTerm::DoOnce {
                slot,
                reset,
                completed,
            } => {
                let Some(SlotState::DoOnce { done }) = self.state.slots.get_mut(*slot as usize)
                else {
                    return Err("do-once state is missing".into());
                };
                if *reset {
                    *done = false;
                    None
                } else if *done {
                    None
                } else {
                    *done = true;
                    *completed
                }
            }
            IrTerm::Delay {
                slot,
                ticks,
                completed,
            } => {
                let ticks = self.int(*ticks);
                let now = self.env.tick;
                let Some(SlotState::Delay { due }) = self.state.slots.get_mut(*slot as usize)
                else {
                    return Err("delay state is missing".into());
                };
                if due.is_some() {
                    None
                } else if ticks <= 0 {
                    *completed
                } else {
                    *due = Some(now.saturating_add(ticks as u64));
                    None
                }
            }
        })
    }

    fn op(&mut self, op: &IrOp) -> Result<(), String> {
        match op {
            IrOp::Unary { op, dst, a } => {
                let v = match op {
                    UnaryOp::FloatAbs => Value::Float(self.float(*a).abs()),
                    UnaryOp::FloatNeg => Value::Float(-self.float(*a)),
                    UnaryOp::FloatFloor => Value::Int(self.float(*a).floor() as i64),
                    UnaryOp::FloatRound => Value::Int(self.float(*a).round() as i64),
                    UnaryOp::Vec3Length => Value::Float(f64::from(self.vec3(*a).length())),
                    UnaryOp::BoolNot => Value::Bool(!self.boolean(*a)),
                    UnaryOp::EntityValid => {
                        Value::Bool(matches!(self.get(*a), Value::Entity(Some(_))))
                    }
                    UnaryOp::Vec2Length => Value::Float(f64::from(self.vec2(*a).length())),
                    UnaryOp::Vec4Length => Value::Float(f64::from(self.vec4(*a).length())),
                    UnaryOp::QuatInverse => Value::Quat(self.quat(*a).inverse()),
                    UnaryOp::QuatFromEuler => {
                        Value::Quat(rotation::from_euler_degrees(self.vec3(*a)))
                    }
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
                let v = Vec3::new(
                    self.float(*x) as f32,
                    self.float(*y) as f32,
                    self.float(*z) as f32,
                );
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
            IrOp::LoadVar { dst, var } => {
                let v = self
                    .state
                    .variables
                    .get(*var as usize)
                    .copied()
                    .ok_or("variable is missing")?;
                self.set(*dst, v);
            }
            IrOp::StoreVar { var, src } => {
                let v = self.get(*src);
                let slot = self
                    .state
                    .variables
                    .get_mut(*var as usize)
                    .ok_or("variable is missing")?;
                *slot = v.convert(slot.ty()).unwrap_or(*slot);
            }
            IrOp::HostGet { dst, item } => {
                let want = self.get(*dst).ty();
                let index = self.resolved_index(*item)?;
                self.counters.host_calls += 1;
                let value = match self.bindings.binding_mut(index) {
                    Some(Binding::Property { get, .. }) => get(self.ctx),
                    _ => return Err(self.item_error(*item, "is not a property")),
                };
                let value = value
                    .convert(want)
                    .ok_or_else(|| self.item_error(*item, "returned the wrong type"))?;
                self.set(*dst, value);
            }
            IrOp::HostSet { item, src } => {
                let value = self.get(*src);
                let index = self.resolved_index(*item)?;
                self.counters.host_calls += 1;
                match self.bindings.binding_mut(index) {
                    Some(Binding::Property { set: Some(set), .. }) => set(self.ctx, value),
                    _ => return Err(self.item_error(*item, "is not a writable property")),
                }
            }
            IrOp::HostCall { item, args, dst } => {
                let index = self.resolved_index(*item)?;
                self.scratch.args.clear();
                for reg in args {
                    let v = self.get(*reg);
                    self.scratch.args.push(v);
                }
                self.counters.host_calls += 1;
                let scratch = &mut *self.scratch;
                let result = match self.bindings.binding_mut(index) {
                    Some(Binding::Function(call)) => call(self.ctx, &scratch.args),
                    Some(Binding::Reflected(call)) => {
                        let args = std::mem::take(&mut scratch.args);
                        let slots = scratch.reflected(*item);
                        let result = call.call(self.ctx, &args, &mut slots.args, &mut slots.ret);
                        scratch.args = args;
                        result
                    }
                    _ => return Err(self.item_error(*item, "is not a function")),
                };
                let result =
                    result.map_err(|msg| self.item_error(*item, &format!("failed: {msg}")))?;
                if let Some(dst) = dst {
                    let want = self.get(*dst).ty();
                    let value = result
                        .and_then(|v| v.convert(want))
                        .ok_or_else(|| self.item_error(*item, "returned the wrong type"))?;
                    self.set(*dst, value);
                }
            }
            IrOp::Wind {
                position,
                altitude,
                velocity,
                speed,
                gust,
            } => {
                let p = self.vec3(*position);
                let altitude = self.float(*altitude) as f32;
                let sample = self.env.wind.map(|wind| {
                    wind.sample(
                        WorldPos(DVec3::new(f64::from(p.x), f64::from(p.y), f64::from(p.z))),
                        altitude,
                        self.env.game_seconds,
                    )
                });
                let (v, g) = sample
                    .map(|s| (s.velocity_m_s, s.gust))
                    .unwrap_or((Vec3::ZERO, 0.0));
                self.set(*velocity, Value::Vec3(v));
                self.set(*speed, Value::Float(f64::from(v.length())));
                self.set(*gust, Value::Float(f64::from(g)));
            }
            IrOp::Time { seconds, tick } => {
                self.set(*seconds, Value::Float(self.env.game_seconds));
                self.set(*tick, Value::Int(self.env.tick as i64));
            }
            IrOp::Emit { event } => {
                let name = self
                    .program
                    .event_names
                    .get(*event as usize)
                    .ok_or("event name is missing")?;
                self.queue.push_back(ScriptEvent::Custom(name.clone()));
            }
        }
        Ok(())
    }

    fn ternary(&self, op: TernaryOp, a: Reg, b: Reg, c: Reg) -> Value {
        let fff = |f: fn(f64, f64, f64) -> f64| {
            let v = f(self.float(a), self.float(b), self.float(c));
            Value::Float(if v.is_nan() { 0.0 } else { v })
        };
        match op {
            TernaryOp::FloatClamp => {
                fff(|a, b, c| if b <= c { a.clamp(b, c) } else { a.clamp(c, b) })
            }
            TernaryOp::FloatLerp => fff(|a, b, c| a + (b - a) * c),
            TernaryOp::QuatSlerp => Value::Quat(self.quat(a).slerp(self.quat(b), self.part(c))),
        }
    }

    fn binary(&self, op: BinaryOp, a: Reg, b: Reg) -> Value {
        let ff = |f: fn(f64, f64) -> f64| {
            let v = f(self.float(a), self.float(b));
            Value::Float(if v.is_nan() { 0.0 } else { v })
        };
        let ii = |f: fn(i64, i64) -> i64| Value::Int(f(self.int(a), self.int(b)));
        let cmp = |f: fn(f64, f64) -> bool| Value::Bool(f(self.float(a), self.float(b)));
        let bb = |f: fn(bool, bool) -> bool| Value::Bool(f(self.boolean(a), self.boolean(b)));
        match op {
            BinaryOp::FloatAdd => ff(|a, b| a + b),
            BinaryOp::FloatSub => ff(|a, b| a - b),
            BinaryOp::FloatMul => ff(|a, b| a * b),
            BinaryOp::FloatDiv => ff(|a, b| if b == 0.0 { 0.0 } else { a / b }),
            BinaryOp::FloatMin => ff(f64::min),
            BinaryOp::FloatMax => ff(f64::max),
            BinaryOp::IntAdd => ii(i64::wrapping_add),
            BinaryOp::IntSub => ii(i64::wrapping_sub),
            BinaryOp::IntMul => ii(i64::wrapping_mul),
            BinaryOp::IntDiv => ii(|a, b| a.checked_div(b).unwrap_or(0)),
            BinaryOp::IntRem => ii(|a, b| a.checked_rem(b).unwrap_or(0)),
            BinaryOp::IntMin => ii(i64::min),
            BinaryOp::IntMax => ii(i64::max),
            BinaryOp::Vec3Add => Value::Vec3(self.vec3(a) + self.vec3(b)),
            BinaryOp::Vec3Sub => Value::Vec3(self.vec3(a) - self.vec3(b)),
            BinaryOp::Vec3Scale => Value::Vec3(self.vec3(a) * self.float(b) as f32),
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
            BinaryOp::QuatMul => Value::Quat(rotation::mul(self.quat(a), self.quat(b))),
            BinaryOp::QuatRotate => Value::Vec3(self.quat(a).rotate(self.vec3(b))),
            BinaryOp::QuatFromAxisAngle => {
                Value::Quat(rotation::from_axis_degrees(self.vec3(a), self.part(b)))
            }
            BinaryOp::TransformMul => Value::Transform(rotation::transform_mul(
                &self.transform(a),
                &self.transform(b),
            )),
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
            Some(node) => format!("node {}: {message}", node.0),
            None => message,
        }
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
