//! The runtime that graphs compiled to Rust run on (SCRIPT-06).
//!
//! [`crate::GraphCompiler::emit_rust`] turns a [`GraphProgram`] into a Rust
//! module: one function per block, each op as typed Rust, against a [`Frame`], the same run
//! state the interpreter uses. The module's [`CompiledGraph`] goes into the game's
//! [`HostBindings`](crate::HostBindings) with `add_compiled`, and [`crate::ScriptHost`] runs it in
//! place of the interpreter when the back end asks for compiled graphs and the code's
//! fingerprint is the running program's.
//!
//! The rules that make an op's result (a NaN float result reads as 0, division by 0 gives 0,
//! wrapping `Int` maths, degrees in rotations) are in [`rt`], which the interpreter calls too,
//! and every read, write, host access, budget charge and terminator is a [`Frame`] method both
//! back ends call. So the two back ends cannot disagree on a rule; the graph equivalence corpus
//! (`euc_script_bindgen/tests/graph_equivalence.rs`) checks that they agree on everything else.

use euc_asset_db::AssetId;

use crate::api::ApiVersion;
use crate::graph::{NodeId, PinType, Value};
use crate::ir::{
    BlockId, CapabilitySet, EntryEvent, GraphEntry, GraphProgram, HostCapability, IrBlock, IrTerm,
    NodeStateKind, NodeStateSlot, Reg, StateLayout, StateVar,
};

pub use crate::interp::Frame;

/// The version of the code [`crate::GraphCompiler::emit_rust`] writes. Generated code records
/// the version it was written at, and the host runs only code of this version, so code emitted
/// by an older back end is interpreted until it is emitted again. Version 2 (SCRIPT-25) keeps
/// registers no other block reads in locals, and carries the graph's layout. Version 3
/// (SCRIPT-27) charges the op budget once per run of quiet ops, keeps variable and host reads in
/// typed locals, reads each register through the frame once per block, and runs a path's
/// blocks in one call.
pub const EMIT_VERSION: u32 = 4;

/// What one block of a compiled graph returns: the block to continue at, or `None` when this
/// path ends; `Err` faults the module with the message.
pub type Step = Result<Option<BlockId>, String>;

/// A compiled graph's entry: runs from block `block` against the frame. Code at back end
/// version 3 runs the path's blocks in turn and returns `None` when it ends (SCRIPT-27); the
/// host continues at any block it returns.
pub type BlockFn<C> = fn(&mut Frame<'_, C>, BlockId) -> Step;

/// Which registers compiled code writes back to the module's [`crate::GraphState`]
/// (SCRIPT-25).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteBack {
    /// Only the registers some block reads through the frame: one another block computed, or
    /// one an entry's event fills. A register only the block that computes it reads stays a
    /// Rust local and keeps its start value in the state. What shipping builds run.
    #[default]
    Live,
    /// Every result, as the interpreter writes it, so the whole state matches the interpreter's
    /// after every tick and the debugger's pin values read every register. Development builds
    /// only (`euc_script`'s `interpreter` feature).
    All,
}

/// One graph compiled to Rust for host context type `C`: its name, the fingerprint of the
/// program it was emitted from, the back end version that emitted it, its layout (the state and
/// names the host runs it with, so it needs no program, SCRIPT-25), and its block function.
/// Development builds also keep a block function that writes every register back.
pub struct CompiledGraph<C> {
    name: &'static str,
    fingerprint: u64,
    version: u32,
    layout: fn() -> GraphLayout,
    run: BlockFn<C>,
    #[cfg(feature = "interpreter")]
    run_all: BlockFn<C>,
}

impl<C> CompiledGraph<C> {
    /// What generated code writes as its `GRAPH` constant. `run` writes back only the registers
    /// another block reads ([`WriteBack::Live`]); `run_all` writes back every one
    /// ([`WriteBack::All`]), and a build without the `interpreter` feature drops it.
    pub const fn new(
        name: &'static str,
        fingerprint: u64,
        version: u32,
        layout: fn() -> GraphLayout,
        run: BlockFn<C>,
        run_all: BlockFn<C>,
    ) -> Self {
        #[cfg(not(feature = "interpreter"))]
        let _ = run_all;
        Self {
            name,
            fingerprint,
            version,
            layout,
            run,
            #[cfg(feature = "interpreter")]
            run_all,
        }
    }

    /// The graph's name, as the game gave it to the emitter.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// [`GraphProgram::fingerprint`](crate::GraphProgram::fingerprint) of the program the code
    /// was emitted from.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// The [`EMIT_VERSION`] the code was emitted at.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The graph's state layout and names, as the code carries them.
    pub fn layout(&self) -> GraphLayout {
        (self.layout)()
    }

    pub(crate) fn run(&self, write_back: WriteBack) -> BlockFn<C> {
        match write_back {
            WriteBack::Live => self.run,
            #[cfg(feature = "interpreter")]
            WriteBack::All => self.run_all,
            #[cfg(not(feature = "interpreter"))]
            WriteBack::All => self.run,
        }
    }
}

impl<C> Clone for CompiledGraph<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C> Copy for CompiledGraph<C> {}

impl<C> std::fmt::Debug for CompiledGraph<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledGraph")
            .field("name", &self.name)
            .field("fingerprint", &format_args!("{:#018x}", self.fingerprint))
            .field("version", &self.version)
            .finish()
    }
}

/// What the host needs to run a compiled graph without its program (SCRIPT-25): the asset id
/// and API version, the start registers, the state layout (variables and node slots), the host
/// item and event names, the entries, each block's node, where each delay continues, and the
/// capabilities. Generated code builds it in its `layout` function; no op, source map or pin
/// table is in it. [`GraphProgram::layout_only`] is the same layout taken from a program.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphLayout {
    program: GraphProgram,
}

impl GraphLayout {
    /// The layout of a graph from asset `source` against API `major.minor`.
    pub fn new(source: u128, major: u16, minor: u16) -> Self {
        Self {
            program: GraphProgram {
                source: AssetId(source),
                api: ApiVersion { major, minor },
                entries: Vec::new(),
                blocks: Vec::new(),
                state_layout: StateLayout::default(),
                source_map: Vec::new(),
                capabilities: CapabilitySet::default(),
                registers: Vec::new(),
                host_items: Vec::new(),
                event_names: Vec::new(),
                max_args: 0,
                pin_registers: Vec::new(),
            },
        }
    }

    /// The register file's start values.
    pub fn registers(mut self, values: &[Value]) -> Self {
        self.program.registers = values.to_vec();
        self
    }

    /// A graph variable.
    pub fn variable(mut self, name: &str, ty: PinType, default: Value) -> Self {
        self.program.state_layout.variables.push(StateVar {
            name: name.to_string(),
            ty,
            default,
        });
        self
    }

    fn slot(mut self, node: u64, kind: NodeStateKind) -> Self {
        self.program.state_layout.nodes.push(NodeStateSlot {
            node: NodeId(node),
            kind,
        });
        self
    }

    /// A gate's state slot.
    pub fn gate(self, node: u64, start_open: bool) -> Self {
        self.slot(node, NodeStateKind::Gate { start_open })
    }

    /// A do-once's state slot.
    pub fn do_once(self, node: u64, start_closed: bool) -> Self {
        self.slot(node, NodeStateKind::DoOnce { start_closed })
    }

    /// A delay's state slot.
    pub fn delay(self, node: u64) -> Self {
        self.slot(node, NodeStateKind::Delay)
    }

    /// The host items the code names by index.
    pub fn host_items(mut self, names: &[&str]) -> Self {
        self.program.host_items = names.iter().map(|n| n.to_string()).collect();
        self
    }

    /// The custom events the code raises by index.
    pub fn events(mut self, names: &[&str]) -> Self {
        self.program.event_names = names.iter().map(|n| n.to_string()).collect();
        self
    }

    /// An event handler: the node it came from, its event, its first block and the registers
    /// the event's outputs go to.
    pub fn entry(
        mut self,
        node: u64,
        event: EntryEvent,
        block: Option<BlockId>,
        outputs: &[Reg],
    ) -> Self {
        self.program.entries.push(GraphEntry {
            node: NodeId(node),
            event,
            block,
            outputs: outputs.to_vec(),
        });
        self
    }

    /// The next block, from `node`.
    pub fn block(mut self, node: u64) -> Self {
        self.program.blocks.push(IrBlock {
            node: NodeId(node),
            ops: Vec::new(),
            term: IrTerm::Goto(None),
        });
        self
    }

    /// The next block, from `node`, ending in the delay of slot `slot` that continues at
    /// `completed`.
    pub fn delay_block(mut self, node: u64, slot: u32, completed: Option<BlockId>) -> Self {
        self.program.blocks.push(IrBlock {
            node: NodeId(node),
            ops: Vec::new(),
            term: IrTerm::Delay {
                slot,
                ticks: Reg(0),
                completed,
            },
        });
        self
    }

    /// A capability the program needs.
    pub fn capability(mut self, capability: HostCapability) -> Self {
        self.program.capabilities.0.insert(capability);
        self
    }

    /// The layout as the program the host keeps for a module loaded from its code: no ops, no
    /// source map, no pin table.
    pub fn into_program(self) -> GraphProgram {
        self.program
    }
}

/// How compiled code reaches a reflected function's host context parameter of type `T` from the
/// host's context: the direct-call counterpart of the [`crate::LendContext`] a host gives
/// `add_reflected_with`. Every type lends itself, which is what [`crate::lend_self`] does; a
/// host whose context holds the parameter implements `Lend<T>` for its context the way its
/// lender lends it.
pub trait Lend<T: ?Sized> {
    fn lend(&self) -> &T;
    fn lend_mut(&mut self) -> &mut T;
}

impl<T> Lend<T> for T {
    fn lend(&self) -> &T {
        self
    }

    fn lend_mut(&mut self) -> &mut T {
        self
    }
}

/// The rules of the core nodes' arithmetic, and the conversions and messages of a direct call:
/// what both back ends compute with. Generated code calls these by name.
pub mod rt {
    use euc_ecs::Entity;
    use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};

    use crate::graph::Value;
    use crate::ir::BlockId;
    use crate::rotation;

    use super::Lend;

    /// A `Bool` value; `false` for any other type. The frame's reads and compiled code's typed
    /// locals both read values with these, so they agree on every type (SCRIPT-27).
    #[inline]
    pub fn bool_of(v: &Value) -> bool {
        match v {
            Value::Bool(b) => *b,
            _ => false,
        }
    }

    /// An `Int` value; 0 for any other type.
    #[inline]
    pub fn int_of(v: &Value) -> i64 {
        match v {
            Value::Int(n) => *n,
            _ => 0,
        }
    }

    /// A `Float` value, or an `Int` one widened; 0 for any other type.
    #[inline]
    pub fn float_of(v: &Value) -> f64 {
        match v {
            Value::Float(x) => *x,
            Value::Int(n) => *n as f64,
            _ => 0.0,
        }
    }

    /// A `Vec2` value; zero for any other type.
    #[inline]
    pub fn vec2_of(v: &Value) -> Vec2 {
        match v {
            Value::Vec2(x) => *x,
            _ => Vec2::ZERO,
        }
    }

    /// A `Vec3` value; zero for any other type.
    #[inline]
    pub fn vec3_of(v: &Value) -> Vec3 {
        match v {
            Value::Vec3(x) => *x,
            _ => Vec3::ZERO,
        }
    }

    /// A `Vec4` value; zero for any other type.
    #[inline]
    pub fn vec4_of(v: &Value) -> Vec4 {
        match v {
            Value::Vec4(x) => *x,
            _ => Vec4::ZERO,
        }
    }

    /// A `Quat` value; the identity for any other type.
    #[inline]
    pub fn quat_of(v: &Value) -> Quat {
        match v {
            Value::Quat(x) => *x,
            _ => Quat::IDENTITY,
        }
    }

    /// A `Transform` value; the identity for any other type.
    #[inline]
    pub fn transform_of(v: &Value) -> Transform {
        match v {
            Value::Transform(x) => *x,
            _ => Transform::IDENTITY,
        }
    }

    /// An `Entity` value; no entity for any other type.
    #[inline]
    pub fn entity_of(v: &Value) -> Option<Entity> {
        match v {
            Value::Entity(e) => *e,
            _ => None,
        }
    }

    /// A float result that is not a number reads as 0.
    #[inline]
    pub fn nan0(v: f64) -> f64 {
        if v.is_nan() {
            0.0
        } else {
            v
        }
    }

    /// `float.add`.
    #[inline]
    pub fn float_add(a: f64, b: f64) -> f64 {
        nan0(a + b)
    }

    /// `float.sub`.
    #[inline]
    pub fn float_sub(a: f64, b: f64) -> f64 {
        nan0(a - b)
    }

    /// `float.mul`.
    #[inline]
    pub fn float_mul(a: f64, b: f64) -> f64 {
        nan0(a * b)
    }

    /// `float.div`: 0 when `b` is 0.
    #[inline]
    pub fn float_div(a: f64, b: f64) -> f64 {
        nan0(if b == 0.0 { 0.0 } else { a / b })
    }

    /// `float.min`.
    #[inline]
    pub fn float_min(a: f64, b: f64) -> f64 {
        nan0(a.min(b))
    }

    /// `float.max`.
    #[inline]
    pub fn float_max(a: f64, b: f64) -> f64 {
        nan0(a.max(b))
    }

    /// `float.clamp`: `value` within `min..=max`, either way round. A bound that is not a
    /// number leaves `value` unclamped (`f64::clamp` would panic).
    #[inline]
    pub fn float_clamp(value: f64, min: f64, max: f64) -> f64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        nan0(if lo <= hi { value.clamp(lo, hi) } else { value })
    }

    /// `float.lerp`: `a + (b - a) * t`.
    #[inline]
    pub fn float_lerp(a: f64, b: f64, t: f64) -> f64 {
        nan0(a + (b - a) * t)
    }

    /// `float.floor`: the largest `Int` not above `v` (saturating; NaN is 0).
    #[inline]
    pub fn floor_to_int(v: f64) -> i64 {
        v.floor() as i64
    }

    /// `float.round`: the nearest `Int`, half away from zero (saturating; NaN is 0).
    #[inline]
    pub fn round_to_int(v: f64) -> i64 {
        v.round() as i64
    }

    /// `int.div`: 0 when `b` is 0 or the quotient overflows.
    #[inline]
    pub fn int_div(a: i64, b: i64) -> i64 {
        a.checked_div(b).unwrap_or(0)
    }

    /// `int.rem`: 0 when `b` is 0 or the remainder overflows.
    #[inline]
    pub fn int_rem(a: i64, b: i64) -> i64 {
        a.checked_rem(b).unwrap_or(0)
    }

    /// An `Int` read as a `Float`.
    #[inline]
    pub fn widen(v: i64) -> f64 {
        v as f64
    }

    /// `quat.make`: normalised, the identity when it has no length.
    #[inline]
    pub fn quat_make(x: f32, y: f32, z: f32, w: f32) -> Quat {
        Quat { x, y, z, w }.normalize_or_identity()
    }

    /// `quat.from_euler`: Euler degrees (x pitch, y yaw, z roll), `yaw * pitch * roll`.
    #[inline]
    pub fn quat_from_euler(degrees: Vec3) -> Quat {
        rotation::from_euler_degrees(degrees)
    }

    /// `quat.to_euler`: a rotation's Euler degrees, as `quat.from_euler` reads them.
    #[inline]
    pub fn quat_to_euler(rotation: Quat) -> Vec3 {
        rotation::to_euler_degrees(rotation)
    }

    /// `quat.from_axis_angle`: `degrees` about `axis`; the identity for a zero axis.
    #[inline]
    pub fn quat_from_axis_angle(axis: Vec3, degrees: f32) -> Quat {
        rotation::from_axis_degrees(axis, degrees)
    }

    /// An `Int` argument for an `i8` parameter.
    pub fn arg_i8(n: i64) -> Result<i8, String> {
        i8::try_from(n).map_err(|_| does_not_fit(n, "i8"))
    }

    /// An `Int` argument for an `i16` parameter.
    pub fn arg_i16(n: i64) -> Result<i16, String> {
        i16::try_from(n).map_err(|_| does_not_fit(n, "i16"))
    }

    /// An `Int` argument for an `i32` parameter.
    pub fn arg_i32(n: i64) -> Result<i32, String> {
        i32::try_from(n).map_err(|_| does_not_fit(n, "i32"))
    }

    /// An `Int` argument for a `u8` parameter.
    pub fn arg_u8(n: i64) -> Result<u8, String> {
        u8::try_from(n).map_err(|_| does_not_fit(n, "u8"))
    }

    /// An `Int` argument for a `u16` parameter.
    pub fn arg_u16(n: i64) -> Result<u16, String> {
        u16::try_from(n).map_err(|_| does_not_fit(n, "u16"))
    }

    /// An `Int` argument for a `u32` parameter.
    pub fn arg_u32(n: i64) -> Result<u32, String> {
        u32::try_from(n).map_err(|_| does_not_fit(n, "u32"))
    }

    fn does_not_fit(n: i64, ty: &str) -> String {
        format!("{n} does not fit a {ty}")
    }

    /// An `Entity` argument for a parameter that needs one.
    pub fn arg_entity(entity: Option<Entity>) -> Result<Entity, String> {
        entity.ok_or_else(|| "is no entity, and the function needs one".to_string())
    }

    /// An op's fault, with the node it came from: `node <id>: <message>`.
    pub fn at_node(node: u64, message: String) -> String {
        format!("node {node}: {message}")
    }

    /// A direct call's fault: `host item <item> failed: <message>`, as a call through the
    /// bindings reports it.
    pub fn failed(item: &str, message: impl std::fmt::Display) -> String {
        format!("host item {item} failed: {message}")
    }

    /// A direct call's argument fault: `host item <item> failed: argument `<param>` <message>`.
    pub fn arg_failed(item: &str, param: &str, message: String) -> String {
        failed(item, format_args!("argument `{param}` {message}"))
    }

    /// The host context lent as a context parameter's `&T`.
    #[inline]
    pub fn lend<T: ?Sized, C: Lend<T>>(ctx: &C) -> &T {
        ctx.lend()
    }

    /// The host context lent as a context parameter's `&mut T`.
    #[inline]
    pub fn lend_mut<T: ?Sized, C: Lend<T>>(ctx: &mut C) -> &mut T {
        ctx.lend_mut()
    }

    /// A jump to a block the program does not have.
    pub fn missing_block(block: BlockId) -> String {
        format!("jump to missing block {}", block.0)
    }
}

/// What generated code imports: the runtime, the IR ids, values, entities and the math types, so
/// a game's crate needs no other import for its compiled graphs.
pub mod prelude {
    pub use euc_ecs::Entity;
    pub use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};

    pub use super::{rt, CompiledGraph, Frame, GraphLayout, Step};
    pub use crate::graph::{PinType, Value};
    pub use crate::ir::{BlockId, EntryEvent, GateAction, HostCapability, Reg};
}
