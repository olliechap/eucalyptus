//! `GraphProgram`: the typed, register-based IR a graph compiles to.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;

use crate::api::ApiVersion;
use crate::graph::{NodeId, PinType, Value};

/// A register in a module's register file. Each has one type for the program's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Reg(pub u32);

/// A basic block: straight-line ops, then one terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u32);

/// Where in the program an op sits. `op == ops.len()` is the block's terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IrLoc {
    pub block: BlockId,
    pub op: u32,
}

/// What a capability-checked program touches. Derived from the nodes it uses.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HostCapability {
    ReadProperty(String),
    WriteProperty(String),
    CallFunction(String),
    EmitEvents,
    ReadWind,
}

/// The capabilities a program needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilitySet(pub BTreeSet<HostCapability>);

/// The event that starts an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryEvent {
    /// Once, on the first tick after the module loads.
    BeginPlay,
    /// Every fixed tick. Outputs `dt` and `tick`.
    Tick,
    /// Something entered a trigger. `None` matches any trigger. Outputs `other`.
    TriggerEnter { trigger: Option<String> },
    /// Something left a trigger. `None` matches any trigger. Outputs `other`.
    TriggerExit { trigger: Option<String> },
    /// A named event raised by the host or by a graph.
    Custom { name: String },
}

/// One event handler: the event, the node it came from, where to start, and the registers the
/// event's outputs are written to.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphEntry {
    pub node: NodeId,
    pub event: EntryEvent,
    pub block: Option<BlockId>,
    pub outputs: Vec<Reg>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    FloatAbs,
    FloatNeg,
    FloatFloor,
    FloatRound,
    Vec3Length,
    BoolNot,
    EntityValid,
    Vec2Length,
    Vec4Length,
    /// The conjugate: the opposite rotation of a unit quaternion.
    QuatInverse,
    /// Euler degrees (pitch, yaw, roll) to a rotation, `yaw * pitch * roll`.
    QuatFromEuler,
    /// A rotation to Euler degrees (pitch, yaw, roll), the inverse of `QuatFromEuler`.
    QuatToEuler,
    TransformInverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    FloatAdd,
    FloatSub,
    FloatMul,
    FloatDiv,
    FloatMin,
    FloatMax,
    IntAdd,
    IntSub,
    IntMul,
    IntDiv,
    IntRem,
    IntMin,
    IntMax,
    Vec3Add,
    Vec3Sub,
    Vec3Scale,
    Vec3Dot,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BoolAnd,
    BoolOr,
    BoolXor,
    EntityEq,
    Vec2Add,
    Vec2Sub,
    Vec2Scale,
    Vec2Dot,
    Vec4Add,
    Vec4Sub,
    Vec4Scale,
    Vec4Dot,
    /// `a * b`: rotate by `b`, then by `a`.
    QuatMul,
    /// A rotation applied to a vector.
    QuatRotate,
    /// An axis (`Vec3`) and an angle in degrees to a rotation.
    QuatFromAxisAngle,
    /// `parent * child`.
    TransformMul,
    /// A transform applied to a point.
    TransformPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TernaryOp {
    FloatClamp,
    FloatLerp,
    /// `Quat::slerp(a, b, t)`.
    QuatSlerp,
}

/// A value built from parts, or broken into them, by [`IrOp::Make`] and [`IrOp::Break`]. The
/// parts are `Float`s, except a transform's: translation (`Vec3`), rotation (`Quat`) and scale
/// (`Vec3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compound {
    Vec2,
    Vec4,
    /// `x, y, z, w`. Made normalised (the identity when it has no length).
    Quat,
    Transform,
}

impl Compound {
    /// How many parts it has.
    pub fn parts(self) -> usize {
        match self {
            Compound::Vec2 => 2,
            Compound::Transform => 3,
            Compound::Vec4 | Compound::Quat => 4,
        }
    }
}

/// One straight-line instruction.
#[derive(Clone, Debug, PartialEq)]
pub enum IrOp {
    Unary {
        op: UnaryOp,
        dst: Reg,
        a: Reg,
    },
    Binary {
        op: BinaryOp,
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Ternary {
        op: TernaryOp,
        dst: Reg,
        a: Reg,
        b: Reg,
        c: Reg,
    },
    MakeVec3 {
        dst: Reg,
        x: Reg,
        y: Reg,
        z: Reg,
    },
    BreakVec3 {
        src: Reg,
        x: Reg,
        y: Reg,
        z: Reg,
    },
    /// A value from its first [`Compound::parts`] registers of `parts`.
    Make {
        what: Compound,
        dst: Reg,
        parts: [Reg; 4],
    },
    /// A value's parts into the first [`Compound::parts`] registers of `parts`.
    Break {
        what: Compound,
        src: Reg,
        parts: [Reg; 4],
    },
    /// Int to float.
    Widen {
        dst: Reg,
        src: Reg,
    },
    Copy {
        dst: Reg,
        src: Reg,
    },
    LoadVar {
        dst: Reg,
        var: u32,
    },
    StoreVar {
        var: u32,
        src: Reg,
    },
    /// Index into [`GraphProgram::host_items`].
    HostGet {
        dst: Reg,
        item: u32,
    },
    HostSet {
        item: u32,
        src: Reg,
    },
    HostCall {
        item: u32,
        args: Vec<Reg>,
        dst: Option<Reg>,
    },
    /// Samples the wind field at the current game time.
    Wind {
        position: Reg,
        altitude: Reg,
        velocity: Reg,
        speed: Reg,
        gust: Reg,
    },
    Time {
        seconds: Reg,
        tick: Reg,
    },
    /// Raises the custom event at this index of [`GraphProgram::event_names`].
    Emit {
        event: u32,
    },
}

/// Gate inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAction {
    Enter,
    Open,
    Close,
    Toggle,
}

/// How a block ends. `None` targets end the current path.
#[derive(Clone, Debug, PartialEq)]
pub enum IrTerm {
    Goto(Option<BlockId>),
    Branch {
        cond: Reg,
        on_true: Option<BlockId>,
        on_false: Option<BlockId>,
    },
    /// Runs each path to its end, in order.
    Sequence(Vec<Option<BlockId>>),
    Gate {
        slot: u32,
        action: GateAction,
        exit: Option<BlockId>,
    },
    DoOnce {
        slot: u32,
        reset: bool,
        completed: Option<BlockId>,
    },
    /// Continues at `completed` after `ticks` fixed ticks. Ignored while already waiting.
    Delay {
        slot: u32,
        ticks: Reg,
        completed: Option<BlockId>,
    },
}

/// A block of the program, with the node whose exec pin starts it.
#[derive(Clone, Debug, PartialEq)]
pub struct IrBlock {
    pub node: NodeId,
    pub ops: Vec<IrOp>,
    pub term: IrTerm,
}

/// Kind of per-node state a latent or stateful node keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeStateKind {
    Gate { start_open: bool },
    DoOnce { start_closed: bool },
    Delay,
}

/// One slot of per-node state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeStateSlot {
    pub node: NodeId,
    pub kind: NodeStateKind,
}

/// One graph variable in the state layout.
#[derive(Clone, Debug, PartialEq)]
pub struct StateVar {
    pub name: String,
    pub ty: PinType,
    pub default: Value,
}

/// The state a running module keeps between ticks: variables and node slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateLayout {
    pub variables: Vec<StateVar>,
    pub nodes: Vec<NodeStateSlot>,
}

/// Compiled, type-checked program from one graph asset.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphProgram {
    pub source: AssetId,
    pub api: ApiVersion,
    pub entries: Vec<GraphEntry>,
    pub blocks: Vec<IrBlock>,
    pub state_layout: StateLayout,
    pub source_map: Vec<(IrLoc, NodeId)>,
    pub capabilities: CapabilitySet,
    /// Start values of the register file: constants and type defaults.
    pub registers: Vec<Value>,
    /// Names of the host items the program uses, indexed by `HostGet`, `HostSet`, `HostCall`.
    pub host_items: Vec<String>,
    /// Custom event names the program raises, indexed by `Emit`.
    pub event_names: Vec<String>,
    /// Most arguments any host call takes.
    pub max_args: usize,
    /// The register behind each data pin the program reads or writes, by node, inputs first,
    /// for the debugger's pin values.
    pub pin_registers: Vec<PinRegister>,
}

/// Where a data pin's value lives while a program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinRegister {
    pub node: NodeId,
    pub pin: String,
    /// An output pin, or an input: an input reads its link's register or a constant.
    pub output: bool,
    pub reg: Reg,
}

impl GraphProgram {
    /// The node an op came from, for errors and profiling.
    pub fn node_at(&self, loc: IrLoc) -> Option<NodeId> {
        self.source_map
            .binary_search_by(|(at, _)| at.cmp(&loc))
            .ok()
            .map(|index| self.source_map[index].1)
    }

    /// Total ops and terminators, a rough size.
    pub fn len(&self) -> usize {
        self.blocks.iter().map(|b| b.ops.len() + 1).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// What a module loaded from its compiled code keeps of this program (SCRIPT-25): the same
    /// as the code's [`crate::compiled::GraphLayout`]. Every block keeps its node, and a delay
    /// its slot and where it continues; ops, other terminators, the source map, the pin table
    /// and `max_args` are dropped.
    pub fn layout_only(&self) -> GraphProgram {
        let blocks = self
            .blocks
            .iter()
            .map(|block| IrBlock {
                node: block.node,
                ops: Vec::new(),
                term: match &block.term {
                    IrTerm::Delay {
                        slot, completed, ..
                    } => IrTerm::Delay {
                        slot: *slot,
                        ticks: Reg(0),
                        completed: *completed,
                    },
                    _ => IrTerm::Goto(None),
                },
            })
            .collect();
        GraphProgram {
            source: self.source,
            api: self.api,
            entries: self.entries.clone(),
            blocks,
            state_layout: self.state_layout.clone(),
            source_map: Vec::new(),
            capabilities: self.capabilities.clone(),
            registers: self.registers.clone(),
            host_items: self.host_items.clone(),
            event_names: self.event_names.clone(),
            max_args: 0,
            pin_registers: Vec::new(),
        }
    }

    /// The data pins of `node` and their registers, inputs first.
    pub fn pins_of(&self, node: NodeId) -> &[PinRegister] {
        let start = self.pin_registers.partition_point(|p| p.node < node);
        let end = self.pin_registers.partition_point(|p| p.node <= node);
        &self.pin_registers[start..end]
    }
}

impl GraphProgram {
    /// FNV-1a 64 over a canonical encoding of everything a program's behaviour depends on: its
    /// API version, start registers (their types and bits), blocks with their nodes, ops and
    /// terminators, entries, state layout, host item and event names, and source map. Code the
    /// Rust back end emits records it, and the host runs that code only for a program with the
    /// same fingerprint (SCRIPT-06). The asset id, the capability set, `max_args` and the
    /// debugger's `pin_registers` are left out: they change no result.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv::new();
        h.text("euc.script.program");
        h.u32(u32::from(self.api.major));
        h.u32(u32::from(self.api.minor));
        h.len(self.registers.len());
        for value in &self.registers {
            h.value(value);
        }
        h.len(self.blocks.len());
        for block in &self.blocks {
            h.u64(block.node.0);
            h.len(block.ops.len());
            for op in &block.ops {
                h.op(op);
            }
            h.term(&block.term);
        }
        h.len(self.entries.len());
        for entry in &self.entries {
            h.u64(entry.node.0);
            match &entry.event {
                EntryEvent::BeginPlay => h.u8(0),
                EntryEvent::Tick => h.u8(1),
                EntryEvent::TriggerEnter { trigger } => {
                    h.u8(2);
                    h.opt_text(trigger.as_deref());
                }
                EntryEvent::TriggerExit { trigger } => {
                    h.u8(3);
                    h.opt_text(trigger.as_deref());
                }
                EntryEvent::Custom { name } => {
                    h.u8(4);
                    h.text(name);
                }
            }
            h.block(entry.block);
            h.regs(&entry.outputs);
        }
        h.len(self.state_layout.variables.len());
        for var in &self.state_layout.variables {
            h.text(&var.name);
            h.text(var.ty.name());
            h.value(&var.default);
        }
        h.len(self.state_layout.nodes.len());
        for slot in &self.state_layout.nodes {
            h.u64(slot.node.0);
            match slot.kind {
                NodeStateKind::Gate { start_open } => {
                    h.u8(0);
                    h.u8(u8::from(start_open));
                }
                NodeStateKind::DoOnce { start_closed } => {
                    h.u8(1);
                    h.u8(u8::from(start_closed));
                }
                NodeStateKind::Delay => h.u8(2),
            }
        }
        h.len(self.host_items.len());
        for name in &self.host_items {
            h.text(name);
        }
        h.len(self.event_names.len());
        for name in &self.event_names {
            h.text(name);
        }
        h.len(self.source_map.len());
        for (loc, node) in &self.source_map {
            h.u32(loc.block.0);
            h.u32(loc.op);
            h.u64(node.0);
        }
        h.0
    }
}

/// FNV-1a 64, fed little-endian integers and length-prefixed text.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }

    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn len(&mut self, n: usize) {
        self.u64(n as u64);
    }

    fn text(&mut self, s: &str) {
        self.len(s.len());
        self.bytes(s.as_bytes());
    }

    fn opt_text(&mut self, s: Option<&str>) {
        match s {
            None => self.u8(0),
            Some(s) => {
                self.u8(1);
                self.text(s);
            }
        }
    }

    fn f32s(&mut self, values: &[f32]) {
        for v in values {
            self.u32(v.to_bits());
        }
    }

    fn value(&mut self, value: &Value) {
        self.text(value.ty().name());
        match value {
            Value::Bool(v) => self.u8(u8::from(*v)),
            Value::Int(v) => self.u64(*v as u64),
            Value::Float(v) => self.u64(v.to_bits()),
            Value::Vec2(v) => self.f32s(&[v.x, v.y]),
            Value::Vec3(v) => self.f32s(&[v.x, v.y, v.z]),
            Value::Vec4(v) => self.f32s(&v.to_array()),
            Value::Quat(q) => self.f32s(&[q.x, q.y, q.z, q.w]),
            Value::Transform(t) => {
                let (p, r, s) = (t.translation, t.rotation, t.scale);
                self.f32s(&[p.x, p.y, p.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z]);
            }
            Value::Entity(None) => self.u8(0),
            Value::Entity(Some(e)) => {
                self.u8(1);
                self.u64(e.to_bits());
            }
        }
    }

    fn reg(&mut self, reg: Reg) {
        self.u32(reg.0);
    }

    fn regs(&mut self, regs: &[Reg]) {
        self.len(regs.len());
        for reg in regs {
            self.reg(*reg);
        }
    }

    fn block(&mut self, block: Option<BlockId>) {
        match block {
            None => self.u8(0),
            Some(b) => {
                self.u8(1);
                self.u32(b.0);
            }
        }
    }

    fn op(&mut self, op: &IrOp) {
        // Each op is its variant name (the `Debug` of a fieldless enum is its name) and its
        // operands in field order.
        match op {
            IrOp::Unary { op, dst, a } => {
                self.text("unary");
                self.text(&format!("{op:?}"));
                self.regs(&[*dst, *a]);
            }
            IrOp::Binary { op, dst, a, b } => {
                self.text("binary");
                self.text(&format!("{op:?}"));
                self.regs(&[*dst, *a, *b]);
            }
            IrOp::Ternary { op, dst, a, b, c } => {
                self.text("ternary");
                self.text(&format!("{op:?}"));
                self.regs(&[*dst, *a, *b, *c]);
            }
            IrOp::MakeVec3 { dst, x, y, z } => {
                self.text("make_vec3");
                self.regs(&[*dst, *x, *y, *z]);
            }
            IrOp::BreakVec3 { src, x, y, z } => {
                self.text("break_vec3");
                self.regs(&[*src, *x, *y, *z]);
            }
            IrOp::Make { what, dst, parts } => {
                self.text("make");
                self.text(&format!("{what:?}"));
                self.reg(*dst);
                self.regs(parts);
            }
            IrOp::Break { what, src, parts } => {
                self.text("break");
                self.text(&format!("{what:?}"));
                self.reg(*src);
                self.regs(parts);
            }
            IrOp::Widen { dst, src } => {
                self.text("widen");
                self.regs(&[*dst, *src]);
            }
            IrOp::Copy { dst, src } => {
                self.text("copy");
                self.regs(&[*dst, *src]);
            }
            IrOp::LoadVar { dst, var } => {
                self.text("load_var");
                self.reg(*dst);
                self.u32(*var);
            }
            IrOp::StoreVar { var, src } => {
                self.text("store_var");
                self.u32(*var);
                self.reg(*src);
            }
            IrOp::HostGet { dst, item } => {
                self.text("host_get");
                self.reg(*dst);
                self.u32(*item);
            }
            IrOp::HostSet { item, src } => {
                self.text("host_set");
                self.u32(*item);
                self.reg(*src);
            }
            IrOp::HostCall { item, args, dst } => {
                self.text("host_call");
                self.u32(*item);
                self.regs(args);
                match dst {
                    None => self.u8(0),
                    Some(d) => {
                        self.u8(1);
                        self.reg(*d);
                    }
                }
            }
            IrOp::Wind {
                position,
                altitude,
                velocity,
                speed,
                gust,
            } => {
                self.text("wind");
                self.regs(&[*position, *altitude, *velocity, *speed, *gust]);
            }
            IrOp::Time { seconds, tick } => {
                self.text("time");
                self.regs(&[*seconds, *tick]);
            }
            IrOp::Emit { event } => {
                self.text("emit");
                self.u32(*event);
            }
        }
    }

    fn term(&mut self, term: &IrTerm) {
        match term {
            IrTerm::Goto(next) => {
                self.text("goto");
                self.block(*next);
            }
            IrTerm::Branch {
                cond,
                on_true,
                on_false,
            } => {
                self.text("branch");
                self.reg(*cond);
                self.block(*on_true);
                self.block(*on_false);
            }
            IrTerm::Sequence(targets) => {
                self.text("sequence");
                self.len(targets.len());
                for t in targets {
                    self.block(*t);
                }
            }
            IrTerm::Gate { slot, action, exit } => {
                self.text("gate");
                self.u32(*slot);
                self.text(&format!("{action:?}"));
                self.block(*exit);
            }
            IrTerm::DoOnce {
                slot,
                reset,
                completed,
            } => {
                self.text("do_once");
                self.u32(*slot);
                self.u8(u8::from(*reset));
                self.block(*completed);
            }
            IrTerm::Delay {
                slot,
                ticks,
                completed,
            } => {
                self.text("delay");
                self.u32(*slot);
                self.reg(*ticks);
                self.block(*completed);
            }
        }
    }
}
