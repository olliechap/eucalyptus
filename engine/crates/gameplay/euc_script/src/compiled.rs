//! The runtime that graphs compiled to Rust run on (SCRIPT-06).
//!
//! [`crate::GraphCompiler::emit_rust`] turns a [`GraphProgram`](crate::GraphProgram) into a Rust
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

use crate::ir::BlockId;

pub use crate::interp::Frame;

/// The version of the code [`crate::GraphCompiler::emit_rust`] writes. Generated code records
/// the version it was written at, and the host runs only code of this version, so code emitted
/// by an older back end is interpreted until it is emitted again.
pub const EMIT_VERSION: u32 = 1;

/// What one block of a compiled graph returns: the block to continue at, or `None` when this
/// path ends; `Err` faults the module with the message.
pub type Step = Result<Option<BlockId>, String>;

/// A compiled graph's entry: runs block `block` against the frame.
pub type BlockFn<C> = fn(&mut Frame<'_, C>, BlockId) -> Step;

/// One graph compiled to Rust for host context type `C`: its name, the fingerprint of the
/// program it was emitted from, the back end version that emitted it, and its block function.
pub struct CompiledGraph<C> {
    name: &'static str,
    fingerprint: u64,
    version: u32,
    run: BlockFn<C>,
}

impl<C> CompiledGraph<C> {
    /// What generated code writes as its `GRAPH` constant.
    pub const fn new(name: &'static str, fingerprint: u64, version: u32, run: BlockFn<C>) -> Self {
        Self {
            name,
            fingerprint,
            version,
            run,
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

    pub(crate) fn run(&self) -> BlockFn<C> {
        self.run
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
    use euc_math::{Quat, Vec3};

    use crate::ir::BlockId;
    use crate::rotation;

    use super::Lend;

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

    pub use super::{rt, CompiledGraph, Frame, Step};
    pub use crate::graph::Value;
    pub use crate::ir::{BlockId, GateAction, Reg};
}
