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

    /// The data pins of `node` and their registers, inputs first.
    pub fn pins_of(&self, node: NodeId) -> &[PinRegister] {
        let start = self.pin_registers.partition_point(|p| p.node < node);
        let end = self.pin_registers.partition_point(|p| p.node <= node);
        &self.pin_registers[start..end]
    }
}
