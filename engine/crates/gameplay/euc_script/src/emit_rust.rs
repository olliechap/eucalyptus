//! The Rust back end for graphs (SCRIPT-06): [`GraphCompiler::emit_rust`] writes a
//! [`GraphProgram`] as a Rust module that runs on [`crate::compiled`]'s runtime.
//!
//! The module's `run` function runs a path (SCRIPT-28): a loop over a match with an arm per
//! block a run can start at or more than one way leads into; a block that only a goto from one
//! other block leads into is written inline after it. Each op has a `// node <id>` comment naming
//! the graph node it came from, reads its operands (a constant register as a literal with the
//! same bits, a register computed earlier in the run as a typed local, any other through the
//! frame, once per arm and accessor), and computes with the same [`rt`](crate::compiled::rt)
//! rules the interpreter uses. A block ends as the interpreter's does: the breakpoint check,
//! then the terminator, whose next block is the match's value.
//!
//! **Registers across blocks (SCRIPT-28).** A forward pass over the ways one block leads into
//! another within a run (a start block begins with none) finds the registers every way into a
//! block holds in a local; that block reads them from the local, and a register read from a
//! local an arm did not bind is declared once at the top of `run`. A sequence runs on at its
//! first target, so a loop through one stays in the run.
//!
//! **Charges (SCRIPT-27).** `run::<true>` charges the op budget before every op and terminator,
//! as the interpreter does. `run::<false>` charges once per group: a run of quiet ops (no fault,
//! no effect another block, a later tick or the host sees) and the op or terminator after them;
//! a goto to a block written inline after it is quiet, so a group runs on into that block.
//! A budget that runs out inside a group runs out on the interpreter's op, with its op count and
//! the breakpoint checks of the blocks it finished (`Frame::charge_n`, `charge_end`,
//! `charge_over`). Variable and host reads bind typed locals for
//! registers that always hold their own type.
//!
//! **Write-back (SCRIPT-25).** A result is written back to its register only when some block
//! reads that register through the frame: a block it does not reach in a local reads it, or a
//! block reads it before computing it (a value from an earlier run). Every other result stays a
//! Rust local. A usage pass walks the program exactly as emission does and records each read
//! through the frame, so the decision is the emitted code's own and the same for the same
//! program. `run` takes `const ALL: bool`: `run::<true>` writes every result back as the interpreter
//! does ([`WriteBack::All`](crate::compiled::WriteBack), the debug switch), `run::<false>` only
//! the live ones. Either way every value another block or a later tick sees is in the state, so
//! back ends still switch between ticks. The module also carries its layout (`layout`): what
//! the host needs to run it without its program.
//!
//! A host item that [`RustEmit`] has a `&'static FnInfo` for, and that a direct call can reach
//! (a free function marked `call` that `plan` accepts, whose context parameters record their
//! place), is called by its Rust path with `ReflectedFn::call`'s argument checks and messages;
//! its context parameters are lent through [`crate::Lend`]. Every other item is called through
//! the bindings, as the interpreter calls it.
//!
//! The text depends only on the program and the options: emitting twice gives the same bytes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};
use euc_reflect::{FnInfo, Pass, TypeRegistry};

use crate::compile::GraphCompiler;
use crate::compiled::EMIT_VERSION;
use crate::graph::{PinType, Value};
use crate::ir::{
    BinaryOp, BlockId, Compound, EntryEvent, GateAction, GraphProgram, HostCapability, IrBlock,
    IrLoc, IrOp, IrTerm, NodeStateKind, Reg, TernaryOp, UnaryOp,
};
use crate::reflected::{self, Conv};

/// What the Rust back end needs besides the program: the graph's name, the host's context type,
/// and the reflected functions it may call directly.
#[derive(Clone, Debug)]
pub struct RustEmit {
    name: String,
    context: String,
    functions: BTreeMap<String, &'static FnInfo>,
    paths: BTreeMap<String, String>,
    local_crate: Option<String>,
}

impl RustEmit {
    /// Options for graph `name` (its `CompiledGraph::name`) on a host whose context type is
    /// `context`, written as a Rust path from the module the code goes in (`crate::GameCtx`).
    pub fn new(name: &str, context: &str) -> Self {
        Self {
            name: name.to_string(),
            context: context.to_string(),
            functions: BTreeMap::new(),
            paths: BTreeMap::new(),
            local_crate: None,
        }
    }

    /// A reflected function graphs may call directly, keyed by its [`FnInfo::path`]: a graph's
    /// `host.call` item of that name becomes a call of the function's Rust path.
    pub fn with_function(mut self, info: &'static FnInfo) -> Self {
        self.functions.insert(info.path(), info);
        self
    }

    /// [`RustEmit::with_function`] for every function in `registry` marked `call`.
    pub fn with_registry(mut self, registry: &TypeRegistry) -> Self {
        for info in registry.functions() {
            if info.is_callable() {
                self.functions.insert(info.path(), info);
            }
        }
        self
    }

    /// The Rust path to call for host item `item`, where its module path is not public (or the
    /// function is an associated one): `euc_gameplay::revive`.
    pub fn with_rust_path(mut self, item: &str, path: &str) -> Self {
        self.paths.insert(item.to_string(), path.to_string());
        self
    }

    /// The crate the code is compiled into: a function's module path that starts with `name`
    /// starts with `crate` instead.
    pub fn with_local_crate(mut self, name: &str) -> Self {
        self.local_crate = Some(name.to_string());
        self
    }

    /// The graph's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The host context type the code is written for.
    pub fn context(&self) -> &str {
        &self.context
    }

    /// The host items of `program` the code calls directly, by Rust path, in item order.
    pub fn direct_items(&self, program: &GraphProgram) -> Vec<String> {
        program
            .host_items
            .iter()
            .filter(|item| self.direct(item).is_some())
            .cloned()
            .collect()
    }

    /// The registers of `program` its compiled code keeps only in Rust locals under
    /// [`WriteBack::Live`](crate::compiled::WriteBack) (SCRIPT-25): some op computes them into a
    /// local, and no block reads them through the frame. Their values in the module's state are
    /// not observable (they may hold a start value or an older result there); every other
    /// register, every variable and node slot, and every host call, event, fault and op count
    /// is the same on both back ends after every tick.
    pub fn local_registers(&self, program: &GraphProgram) -> Vec<Reg> {
        let (_, usage) = analyse(program, self);
        usage
            .bound
            .difference(&usage.read)
            .map(|r| Reg(*r))
            .collect()
    }

    /// Everything about these options that the text emitted for `program` depends on (SCRIPT-24):
    /// the graph's name, the context type, and for each of the program's host items, in item
    /// order, whether it is called through the bindings or directly, and for a direct call its
    /// Rust path, conversions, parameter names, argument order, context passing and whether it
    /// can fail. A cook step keys on it beside the program's fingerprint, so a binding change
    /// emits again only the graphs that use the item it changes, and a binding the program
    /// does not use changes nothing.
    pub fn binding_key(&self, program: &GraphProgram) -> String {
        let mut out = format!("name {:?}\ncontext {:?}\n", self.name, self.context);
        for item in &program.host_items {
            match self.direct(item) {
                None => out.push_str(&format!("item {item:?} bindings\n")),
                Some(direct) => {
                    let params: Vec<String> = direct
                        .params
                        .iter()
                        .zip(direct.info.params)
                        .map(|(conv, param)| format!("{}:{conv:?}", param.name))
                        .collect();
                    let contexts: Vec<String> = direct
                        .info
                        .context
                        .iter()
                        .map(|c| format!("{:?}", c.pass))
                        .collect();
                    out.push_str(&format!(
                        "item {item:?} direct {:?} params [{}] ret {:?} order {:?} context [{}] \
                         fallible {}\n",
                        direct.path,
                        params.join(", "),
                        direct.ret,
                        direct.order,
                        contexts.join(", "),
                        direct.info.fallible,
                    ));
                }
            }
        }
        out
    }

    /// How to call `item` directly, if it can be.
    fn direct(&self, item: &str) -> Option<Direct> {
        let info = *self.functions.get(item)?;
        let plan = reflected::plan(info).ok()?;
        let path = match self.paths.get(item) {
            Some(path) => path.clone(),
            None if info.owner.is_some() => return None,
            None => {
                let module = match &self.local_crate {
                    Some(local) if info.module == local => "crate".to_string(),
                    Some(local) if info.module.starts_with(&format!("{local}::")) => {
                        format!("crate{}", &info.module[local.len()..])
                    }
                    _ => info.module.to_string(),
                };
                format!("{module}::{}", raw_ident(info.name))
            }
        };
        // Two context parameters with one `&mut` would borrow the context twice; two of one
        // type are refused by `FnInfo::call` (`ContextOverlap`), so the bindings path keeps that
        // fault.
        let contexts = info.context;
        if contexts.len() > 1 && contexts.iter().any(|c| c.pass == Pass::Mut) {
            return None;
        }
        for (i, a) in contexts.iter().enumerate() {
            if contexts[..i].iter().any(|b| (b.type_id)() == (a.type_id)()) {
                return None;
            }
        }
        let total = info.params.len() + info.context.len();
        let mut order = Vec::with_capacity(total);
        let mut script = 0;
        for position in 0..total {
            match info
                .context
                .iter()
                .position(|c| c.position == Some(position))
            {
                Some(index) => order.push(Arg::Context(index)),
                None => {
                    order.push(Arg::Script(script));
                    script += 1;
                }
            }
        }
        if script != info.params.len() {
            return None; // A context parameter without a place, or two at one place.
        }
        Some(Direct {
            info,
            path,
            params: plan.params.to_vec(),
            ret: plan.ret,
            order,
        })
    }
}

/// One argument of a direct call, in the function's parameter order.
#[derive(Clone, Copy, Debug)]
enum Arg {
    Script(usize),
    Context(usize),
}

/// A host item called by its Rust path.
struct Direct {
    info: &'static FnInfo,
    path: String,
    params: Vec<Conv>,
    ret: Option<Conv>,
    order: Vec<Arg>,
}

impl GraphCompiler {
    /// Writes `program` as a Rust module for a host whose context is `options.context()`. The
    /// module's `GRAPH` constant goes to `HostBindings::add_compiled`; with it the host runs the
    /// code in place of the interpreter, with the same results (SCRIPT-06). The same program and
    /// options give the same text.
    pub fn emit_rust(program: &GraphProgram, options: &RustEmit) -> String {
        let (seeds, usage) = analyse(program, options);
        let plan = Plan {
            seeds,
            live: Some(usage.read),
            hoisted: usage.hoist,
            looping: usage.continues,
        };
        Emitter::new(program, options, plan).run()
    }
}

/// How an op reads a register: which frame accessor the interpreter uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Bool,
    Int,
    Float,
    /// A `Float` as an `f32` part of a vector or rotation.
    Part,
    Vec2,
    Vec3,
    Vec4,
    Quat,
    Transform,
    Entity,
    /// The value itself.
    Raw,
}

impl Want {
    fn of(ty: PinType) -> Want {
        match ty {
            PinType::Exec | PinType::Bool => Want::Bool,
            PinType::Int => Want::Int,
            PinType::Float => Want::Float,
            PinType::Vec2 => Want::Vec2,
            PinType::Vec3 => Want::Vec3,
            PinType::Vec4 => Want::Vec4,
            PinType::Quat => Want::Quat,
            PinType::Transform => Want::Transform,
            PinType::Entity => Want::Entity,
        }
    }
}

/// The Rust type a register of `ty` is held in as a local.
fn rust_type(ty: PinType) -> &'static str {
    match ty {
        PinType::Exec | PinType::Bool => "bool",
        PinType::Int => "i64",
        PinType::Float => "f64",
        PinType::Vec2 => "Vec2",
        PinType::Vec3 => "Vec3",
        PinType::Vec4 => "Vec4",
        PinType::Quat => "Quat",
        PinType::Transform => "Transform",
        PinType::Entity => "Option<Entity>",
    }
}

/// The `Value` variant of `ty`.
fn variant(ty: PinType) -> &'static str {
    match ty {
        PinType::Exec | PinType::Bool => "Bool",
        PinType::Int => "Int",
        PinType::Float => "Float",
        PinType::Vec2 => "Vec2",
        PinType::Vec3 => "Vec3",
        PinType::Vec4 => "Vec4",
        PinType::Quat => "Quat",
        PinType::Transform => "Transform",
        PinType::Entity => "Entity",
    }
}

/// What a pass over the program found: the registers some block reads through the frame, the
/// registers some op computes into a local, each block's locals for the analysis across blocks,
/// and the registers some block reads from a local it did not bind, which `run` declares once.
#[derive(Default)]
struct Usage {
    read: BTreeSet<u32>,
    bound: BTreeSet<u32>,
    /// Per block: the registers it leaves in a local it bound (SCRIPT-28).
    binds: Vec<BTreeSet<u32>>,
    /// Per block: the registers it writes through the frame and does not bind again after.
    kills: Vec<BTreeSet<u32>>,
    hoist: BTreeSet<u32>,
    /// Whether some arm's last terminator continues at another block.
    continues: bool,
}

/// What a pass emits with: each block's registers held in a local on every way into it, the
/// registers written back under `Live` (`None`: the usage pass, which finds them), and the
/// registers `run` declares once.
#[derive(Default)]
struct Plan {
    seeds: Vec<BTreeSet<u32>>,
    live: Option<BTreeSet<u32>>,
    hoisted: BTreeSet<u32>,
    /// `run` loops over its arms; with no arm that continues it is a plain match.
    looping: bool,
}

/// The blocks of a program as paths (SCRIPT-28): which blocks a run of `run` can start at, the
/// ways into each block within a run, and the block each one is emitted inline after.
struct Paths {
    starts: Vec<bool>,
    preds: Vec<Vec<usize>>,
    /// The one block that reaches this one, by a goto, when nothing else does and it is not a
    /// start: it is emitted inline after that block.
    inline_after: Vec<Option<usize>>,
}

impl Paths {
    fn of(program: &GraphProgram) -> Self {
        let n = program.blocks.len();
        let mut starts = vec![false; n];
        let mut start = |target: Option<BlockId>| {
            if let Some(s) = target.and_then(|b| starts.get_mut(b.0 as usize)) {
                *s = true;
            }
        };
        for entry in &program.entries {
            start(entry.block);
        }
        for block in &program.blocks {
            match &block.term {
                // The host runs every target of a sequence but the first (which the code runs on
                // at), and a delay's continuation on a later tick, as a run of its own.
                IrTerm::Sequence(targets) => targets.iter().skip(1).copied().for_each(&mut start),
                IrTerm::Delay { completed, .. } => start(*completed),
                _ => {}
            }
        }
        let mut preds = vec![Vec::new(); n];
        for (index, block) in program.blocks.iter().enumerate() {
            for next in successors(&block.term).into_iter().flatten() {
                if let Some(p) = preds.get_mut(next.0 as usize) {
                    p.push(index);
                }
            }
        }
        let inline_after = (0..n)
            .map(|b| match preds[b].as_slice() {
                [only] if !starts[b] && *only != b => match program.blocks[*only].term {
                    IrTerm::Goto(Some(next)) if next.0 as usize == b => Some(*only),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        Self {
            starts,
            preds,
            inline_after,
        }
    }

    /// Each block's registers that every way into it, within a run, holds in a local: none at a
    /// start or an unreachable block; else what every block before it leaves (`binds`, plus what
    /// came in less `kills`), to a fixed point.
    fn seeds(&self, binds: &[BTreeSet<u32>], kills: &[BTreeSet<u32>]) -> Vec<BTreeSet<u32>> {
        let n = self.starts.len();
        let all: BTreeSet<u32> = binds.iter().flatten().copied().collect();
        // Blocks a start reaches; any other never runs, and has no seeds.
        let mut reached = self.starts.clone();
        loop {
            let mut changed = false;
            for b in 0..n {
                if !reached[b] && self.preds[b].iter().any(|p| reached[*p]) {
                    reached[b] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let open = |b: usize| reached[b] && !self.starts[b];
        let mut seeds: Vec<BTreeSet<u32>> = (0..n)
            .map(|b| {
                if open(b) {
                    all.clone()
                } else {
                    BTreeSet::new()
                }
            })
            .collect();
        loop {
            let mut changed = false;
            for b in (0..n).filter(|b| open(*b)) {
                let mut seed: Option<BTreeSet<u32>> = None;
                for p in self.preds[b].iter().filter(|p| reached[**p]) {
                    let out: BTreeSet<u32> = seeds[*p]
                        .difference(&kills[*p])
                        .chain(&binds[*p])
                        .copied()
                        .collect();
                    seed = Some(match seed {
                        None => out,
                        Some(seed) => seed.intersection(&out).copied().collect(),
                    });
                }
                let seed = seed.unwrap_or_default();
                if seed != seeds[b] {
                    seeds[b] = seed;
                    changed = true;
                }
            }
            if !changed {
                return seeds;
            }
        }
    }
}

/// The blocks a terminator continues at within the same run.
fn successors(term: &IrTerm) -> [Option<BlockId>; 2] {
    match term {
        IrTerm::Goto(next) => [*next, None],
        IrTerm::Branch {
            on_true, on_false, ..
        } => [*on_true, *on_false],
        IrTerm::Sequence(targets) => [targets.first().copied().flatten(), None],
        IrTerm::Gate { exit, .. } => [*exit, None],
        IrTerm::DoOnce { completed, .. } | IrTerm::Delay { completed, .. } => [*completed, None],
    }
}

/// The analysis across blocks (SCRIPT-28): a pass with no seeds gives each block's `binds` and
/// `kills` (a seeded pass binds no fewer locals, so the seeds are sound), the seeds follow, and a
/// seeded usage pass finds the reads through the frame and the registers `run` declares.
fn analyse(program: &GraphProgram, options: &RustEmit) -> (Vec<BTreeSet<u32>>, Usage) {
    let first = Emitter::new(program, options, Plan::default()).usage();
    let seeds = Paths::of(program).seeds(&first.binds, &first.kills);
    let plan = Plan {
        seeds: seeds.clone(),
        ..Plan::default()
    };
    (seeds, Emitter::new(program, options, plan).usage())
}

struct Emitter<'a> {
    program: &'a GraphProgram,
    options: &'a RustEmit,
    /// Registers no op writes and no entry fills: constants, written as literals.
    constant: Vec<bool>,
    /// Registers the current block holds in a typed local, `r<n>`.
    locals: BTreeSet<u32>,
    /// The registers some block reads through the frame, which every result is written back
    /// to; `None` on the first pass, which finds them.
    live: Option<BTreeSet<u32>>,
    paths: Paths,
    /// Per block, the registers held in a local on every way into it (SCRIPT-28).
    seeds: Vec<BTreeSet<u32>>,
    /// Registers `run` declares once and every block assigns.
    hoisted: BTreeSet<u32>,
    /// The current arm's seeds it has not bound since.
    seeded: BTreeSet<u32>,
    /// The current block's `binds` and `kills`.
    binds: BTreeSet<u32>,
    kills: BTreeSet<u32>,
    /// Indent added to every line.
    base: usize,
    looping: bool,
    /// The charge group being written: its text, its charges, and the blocks whose ops end in
    /// it (charges before the block's terminator, block).
    pending: String,
    group: u64,
    ends: Vec<(u64, u32)>,
    /// What this pass found.
    usage: RefCell<Usage>,
    /// Registers whose value always has their start value's type, whatever writes them, so a
    /// typed read of the value is the value (SCRIPT-27).
    stable: Vec<bool>,
    /// The current block's reads through the frame, by register and accessor: the local each
    /// was read into.
    reads: RefCell<BTreeMap<(u32, Want), String>>,
    /// Lines an operand needs before the line that uses it: its read through the frame.
    pre: RefCell<Vec<String>>,
    /// Whether the op being emitted can fault or has an effect another block, a later tick or
    /// the host can see under [`WriteBack::Live`](crate::compiled::WriteBack): it ends a charge
    /// group.
    effect: bool,
    out: String,
}

impl<'a> Emitter<'a> {
    fn new(program: &'a GraphProgram, options: &'a RustEmit, plan: Plan) -> Self {
        let mut written = vec![false; program.registers.len()];
        let mut mark = |reg: Reg| {
            if let Some(w) = written.get_mut(reg.0 as usize) {
                *w = true;
            }
        };
        for entry in &program.entries {
            entry.outputs.iter().copied().for_each(&mut mark);
        }
        for block in &program.blocks {
            for op in &block.ops {
                writes(op).into_iter().for_each(&mut mark);
            }
        }
        Self {
            program,
            options,
            constant: written.iter().map(|w| !w).collect(),
            locals: BTreeSet::new(),
            live: plan.live,
            paths: Paths::of(program),
            seeds: plan.seeds,
            hoisted: plan.hoisted,
            seeded: BTreeSet::new(),
            binds: BTreeSet::new(),
            kills: BTreeSet::new(),
            base: 0,
            looping: plan.looping,
            pending: String::new(),
            group: 0,
            ends: Vec::new(),
            usage: RefCell::new(Usage::default()),
            stable: stable_registers(program),
            reads: RefCell::new(BTreeMap::new()),
            pre: RefCell::new(Vec::new()),
            effect: false,
            out: String::new(),
        }
    }

    /// The first pass: emits the program and keeps only what it read and bound.
    fn usage(mut self) -> Usage {
        self.walk();
        self.usage.into_inner()
    }

    fn line(&mut self, indent: usize, text: &str) {
        for pre in std::mem::take(&mut *self.pre.borrow_mut()) {
            for _ in 0..=self.base {
                self.out.push_str("    ");
            }
            self.out.push_str(&pre);
            self.out.push('\n');
        }
        for _ in 0..indent + self.base {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn ty(&self, reg: Reg) -> PinType {
        self.program
            .registers
            .get(reg.0 as usize)
            .map_or(PinType::Bool, Value::ty)
    }

    fn run(mut self) -> String {
        self.walk();
        self.out
    }

    fn walk(&mut self) {
        let p = self.program;
        let fingerprint = p.fingerprint();
        let name = self.options.name.clone();
        let context = self.options.context.clone();
        let header = [
            format!(
                "//! Graph `{}` compiled to Rust by euc_script's graph back end.",
                name
            ),
            "//!".to_string(),
            "//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again."
                .to_string(),
            format!(
                "//! Source asset `{:032x}`, program fingerprint `{fingerprint:#018x}`, back end \
                 version {EMIT_VERSION}.",
                p.source.0
            ),
            "//! Each op names the graph node it came from.".to_string(),
            String::new(),
            "#![forbid(unsafe_code)]".to_string(),
            "#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]"
                .to_string(),
            String::new(),
            "use euc_script::compiled::prelude::*;".to_string(),
            String::new(),
            format!(
                "/// `{name}`, compiled: add it to the host's bindings with \
                 `HostBindings::add_compiled`."
            ),
            format!(
                "pub const GRAPH: CompiledGraph<{context}> = \
                 CompiledGraph::new({name:?}, FINGERPRINT, {EMIT_VERSION}, layout, run::<false>, \
                 run::<true>);"
            ),
            String::new(),
            "/// The fingerprint of the program this code was emitted from.".to_string(),
            format!("pub const FINGERPRINT: u64 = {fingerprint:#018x};"),
            String::new(),
            format!("type F<'r> = Frame<'r, {context}>;"),
            String::new(),
        ];
        for text in header {
            self.line(0, &text);
        }
        self.layout();
        self.line(0, "");
        self.line(
            0,
            "/// Runs from a block to the end of its path; `ALL` writes every result back, as the \
             interpreter does.",
        );
        if p.blocks.is_empty() {
            self.line(
                0,
                "fn run<const ALL: bool>(_f: &mut F<'_>, block: BlockId) -> Step {",
            );
            self.line(1, "Err(rt::missing_block(block))");
            self.line(0, "}");
        } else {
            self.line(
                0,
                "fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {",
            );
            // One function for every block (SCRIPT-28): an arm per block a run starts at or
            // more than one way leads into, the blocks only it leads into inline after it, and
            // the registers an arm reads from a local it did not bind declared here.
            for r in self.hoisted.clone() {
                let ty = self.ty(Reg(r));
                let start = literal_for(Want::of(ty), p.registers[r as usize]);
                self.line(1, &format!("let mut r{r}: {} = {start};", rust_type(ty)));
            }
            // With no arm that continues at another block, every arm returns.
            let arms = if self.looping {
                self.line(1, "let mut block = block;");
                self.line(1, "loop {");
                self.line(2, "block = match block.0 {");
                3
            } else {
                self.line(1, "match block.0 {");
                2
            };
            let mut emitted = vec![false; p.blocks.len()];
            for root in 0..p.blocks.len() {
                if self.paths.inline_after[root].is_none() {
                    self.arm(root, arms, &mut emitted);
                }
            }
            // Blocks inline after each other in a cycle no start reaches.
            for root in 0..p.blocks.len() {
                if !emitted[root] {
                    self.arm(root, arms, &mut emitted);
                }
            }
            if self.looping {
                self.line(3, "_ => return Err(rt::missing_block(block)),");
                self.line(2, "};");
                self.line(1, "}");
            } else {
                self.line(2, "_ => Err(rt::missing_block(block)),");
                self.line(1, "}");
            }
            self.line(0, "}");
        }
    }

    /// One arm of `run`: block `root` and the blocks inline after it, then the last one's
    /// terminator, which gives the next block or returns.
    fn arm(&mut self, root: usize, indent: usize, emitted: &mut [bool]) {
        let p = self.program;
        self.line(indent, &format!("{root} => {{"));
        self.base = indent;
        self.locals = self.seeds.get(root).cloned().unwrap_or_default();
        self.seeded = self.locals.clone();
        self.reads.borrow_mut().clear();
        let mut at = root;
        loop {
            emitted[at] = true;
            let block = &p.blocks[at];
            let inline = match block.term {
                IrTerm::Goto(Some(next)) => {
                    let next = next.0 as usize;
                    (self.paths.inline_after.get(next) == Some(&Some(at)) && !emitted[next])
                        .then_some(next)
                }
                _ => None,
            };
            self.block(BlockId(at as u32), block, inline.is_some());
            if let Some(next) = inline {
                at = next;
                continue;
            }
            let term = self.term(&block.term);
            self.line(1, &term);
            break;
        }
        self.base = 0;
        self.line(indent, "}");
    }

    /// `fn layout() -> GraphLayout`: the state layout and names the host runs the code with when
    /// it is loaded without its program (SCRIPT-25).
    fn layout(&mut self) {
        let p = self.program;
        self.line(
            0,
            "/// The state layout and names the host runs this code with, without its program.",
        );
        self.line(0, "fn layout() -> GraphLayout {");
        self.line(
            1,
            &format!(
                "GraphLayout::new({:#034x}, {}, {})",
                p.source.0, p.api.major, p.api.minor
            ),
        );
        if !p.registers.is_empty() {
            self.line(2, ".registers(&[");
            for value in &p.registers {
                self.line(3, &format!("{},", literal_for(Want::Raw, *value)));
            }
            self.line(2, "])");
        }
        for var in &p.state_layout.variables {
            self.line(
                2,
                &format!(
                    ".variable({:?}, PinType::{:?}, {})",
                    var.name,
                    var.ty,
                    literal_for(Want::Raw, var.default)
                ),
            );
        }
        for slot in &p.state_layout.nodes {
            let text = match slot.kind {
                NodeStateKind::Gate { start_open } => {
                    format!(".gate({}, {start_open})", slot.node.0)
                }
                NodeStateKind::DoOnce { start_closed } => {
                    format!(".do_once({}, {start_closed})", slot.node.0)
                }
                NodeStateKind::Delay => format!(".delay({})", slot.node.0),
            };
            self.line(2, &text);
        }
        if !p.host_items.is_empty() {
            let names: Vec<String> = p.host_items.iter().map(|n| format!("{n:?}")).collect();
            self.line(2, &format!(".host_items(&[{}])", names.join(", ")));
        }
        if !p.event_names.is_empty() {
            let names: Vec<String> = p.event_names.iter().map(|n| format!("{n:?}")).collect();
            self.line(2, &format!(".events(&[{}])", names.join(", ")));
        }
        for entry in &p.entries {
            let event = match &entry.event {
                EntryEvent::BeginPlay => "EntryEvent::BeginPlay".to_string(),
                EntryEvent::Tick => "EntryEvent::Tick".to_string(),
                EntryEvent::TriggerEnter { trigger } => format!(
                    "EntryEvent::TriggerEnter {{ trigger: {} }}",
                    opt_string(trigger.as_deref())
                ),
                EntryEvent::TriggerExit { trigger } => format!(
                    "EntryEvent::TriggerExit {{ trigger: {} }}",
                    opt_string(trigger.as_deref())
                ),
                EntryEvent::Custom { name } => {
                    format!("EntryEvent::Custom {{ name: {name:?}.to_string() }}")
                }
            };
            let outputs: Vec<String> = entry
                .outputs
                .iter()
                .map(|r| format!("Reg({})", r.0))
                .collect();
            self.line(
                2,
                &format!(
                    ".entry({}, {event}, {}, &[{}])",
                    entry.node.0,
                    Self::block_ref(entry.block),
                    outputs.join(", ")
                ),
            );
        }
        for block in &p.blocks {
            let text = match &block.term {
                IrTerm::Delay {
                    slot, completed, ..
                } => format!(
                    ".delay_block({}, {slot}, {})",
                    block.node.0,
                    Self::block_ref(*completed)
                ),
                _ => format!(".block({})", block.node.0),
            };
            self.line(2, &text);
        }
        for capability in &p.capabilities.0 {
            let text = match capability {
                HostCapability::ReadProperty(name) => {
                    format!("HostCapability::ReadProperty({name:?}.to_string())")
                }
                HostCapability::WriteProperty(name) => {
                    format!("HostCapability::WriteProperty({name:?}.to_string())")
                }
                HostCapability::CallFunction(name) => {
                    format!("HostCapability::CallFunction({name:?}.to_string())")
                }
                HostCapability::EmitEvents => "HostCapability::EmitEvents".to_string(),
                HostCapability::ReadWind => "HostCapability::ReadWind".to_string(),
            };
            self.line(2, &format!(".capability({text})"));
        }
        self.line(0, "}");
    }

    /// A block: its ops, the breakpoint check and the terminator. `run::<true>` charges the
    /// budget before every op and the terminator, as the interpreter does. `run::<false>`
    /// charges once per group: a run of quiet ops (no fault, no effect anyone sees under
    /// `Live`) and the op or terminator after them (SCRIPT-27). A budget that runs out part way
    /// through a group runs out on the same op as the interpreter's, since the quiet ops it
    /// would have run first change nothing anyone sees, and `charge_n` counts them.
    fn block(&mut self, id: BlockId, block: &IrBlock, inline_next: bool) {
        self.binds.clear();
        self.kills.clear();
        let start = self.out.len();
        self.line(
            1,
            &format!("// Block {}, from node {}.", id.0, block.node.0),
        );
        let comment = self.out.split_off(start);
        self.pending.push_str(&comment);
        for (index, op) in block.ops.iter().enumerate() {
            let node = self
                .program
                .node_at(IrLoc {
                    block: id,
                    op: index as u32,
                })
                .map(|n| n.0);
            let start = self.out.len();
            self.effect = false;
            self.op(op, node);
            let text = self.out.split_off(start);
            self.pending.push_str(&text);
            self.group += 1;
            if self.effect {
                self.flush();
            }
        }
        // The breakpoint check, then the terminator: one more charge in the group, after the
        // block's ops (SCRIPT-28: a goto to a block emitted inline after this one is quiet, so
        // the group runs on into that block).
        let start = self.out.len();
        self.line(1, &format!("f.end_block(BlockId({}));", id.0));
        self.line(1, "if ALL { f.charge()?; }");
        let text = self.out.split_off(start);
        self.pending.push_str(&text);
        self.ends.push((self.group, id.0));
        self.group += 1;
        if !inline_next {
            self.flush();
        }
        let index = id.0 as usize;
        let usage = self.usage.get_mut();
        if usage.binds.len() <= index {
            usage.binds.resize(index + 1, BTreeSet::new());
            usage.kills.resize(index + 1, BTreeSet::new());
        }
        usage.binds[index] = std::mem::take(&mut self.binds);
        usage.kills[index] = std::mem::take(&mut self.kills);
    }

    /// Writes the current charge group: `run::<false>`'s charge for it, then its text. A group
    /// of one charges alike either way; one that ends at a terminator is `charge_end`, and one
    /// that runs over the end of a block into the next is `charge_over`, which checks the
    /// breakpoint of each block whose ops a short budget still finishes, as the interpreter does.
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.pending);
        let ends = std::mem::take(&mut self.ends);
        let n = std::mem::take(&mut self.group);
        match (n, ends.as_slice()) {
            (0, _) => {}
            (1, _) => {
                let pad = "    ".repeat(self.base + 1);
                let all = format!("{pad}if ALL {{ f.charge()?; }}\n");
                let text = text.replacen(&all, &format!("{pad}f.charge()?;\n"), 1);
                self.out.push_str(&text);
                return;
            }
            (n, []) => self.line(1, &format!("if !ALL {{ f.charge_n({n})?; }}")),
            (n, [(k, block)]) if k + 1 == n => self.line(
                1,
                &format!("if !ALL {{ f.charge_end({n}, BlockId({block}))?; }}"),
            ),
            (n, ends) => {
                let ends: Vec<String> = ends
                    .iter()
                    .map(|(k, b)| format!("({k}, BlockId({b}))"))
                    .collect();
                self.line(
                    1,
                    &format!("if !ALL {{ f.charge_over({n}, &[{}])?; }}", ends.join(", ")),
                );
            }
        }
        self.out.push_str(&text);
    }

    /// An op's charge under `run::<true>`; `block` adds `run::<false>`'s group charges.
    fn charge(&mut self) {
        self.line(1, "if ALL { f.charge()?; }");
    }

    /// The `.map_err` that prefixes an op's fault with its node, as the interpreter does.
    fn at(node: Option<u64>) -> String {
        match node {
            Some(n) => format!(".map_err(|e| rt::at_node({n}, e))"),
            None => String::new(),
        }
    }

    fn block_ref(target: Option<BlockId>) -> String {
        match target {
            Some(b) => format!("Some(BlockId({}))", b.0),
            None => "None".to_string(),
        }
    }

    /// Where a run goes after a block: `BlockId(n)` for `run`'s loop, or a return.
    fn target(&mut self, target: Option<BlockId>) -> String {
        match target {
            Some(b) => {
                self.usage.get_mut().continues = true;
                format!("BlockId({})", b.0)
            }
            None => "return Ok(None)".to_string(),
        }
    }

    /// A terminator as the value of `run`'s match: the next block, or a return.
    fn term(&mut self, term: &IrTerm) -> String {
        let next = |call: String| {
            format!("match {call}? {{ Some(next) => next, None => return Ok(None) }}")
        };
        if matches!(
            term,
            IrTerm::Gate { .. } | IrTerm::DoOnce { .. } | IrTerm::Delay { .. }
        ) {
            self.usage.get_mut().continues = true;
        }
        match term {
            IrTerm::Goto(next) => self.target(*next),
            IrTerm::Branch {
                cond,
                on_true,
                on_false,
            } => {
                let cond = self.operand(*cond, Want::Bool);
                let (yes, no) = (self.target(*on_true), self.target(*on_false));
                format!("if {cond} {{ {yes} }} else {{ {no} }}")
            }
            IrTerm::Sequence(targets) => {
                // Runs on at the first target; the host runs the others after (SCRIPT-28).
                let list: Vec<String> = targets.iter().map(|t| Self::block_ref(*t)).collect();
                self.usage.get_mut().continues = true;
                format!(
                    "match f.sequence_first(&[{}]) {{ Some(next) => next, None => return Ok(None) }}",
                    list.join(", ")
                )
            }
            IrTerm::Gate { slot, action, exit } => {
                let action = match action {
                    GateAction::Enter => "Enter",
                    GateAction::Open => "Open",
                    GateAction::Close => "Close",
                    GateAction::Toggle => "Toggle",
                };
                next(format!(
                    "f.gate({slot}, GateAction::{action}, {})",
                    Self::block_ref(*exit)
                ))
            }
            IrTerm::DoOnce {
                slot,
                reset,
                completed,
            } => next(format!(
                "f.do_once({slot}, {reset}, {})",
                Self::block_ref(*completed)
            )),
            IrTerm::Delay {
                slot,
                ticks,
                completed,
            } => {
                let ticks = self.operand(*ticks, Want::Int);
                next(format!(
                    "f.delay({slot}, {ticks}, {})",
                    Self::block_ref(*completed)
                ))
            }
        }
    }

    /// The expression an op reads `reg` with, as `want`'s frame accessor would give it.
    fn operand(&self, reg: Reg, want: Want) -> String {
        let index = reg.0 as usize;
        if self.constant.get(index).copied().unwrap_or(false) {
            let value = self.program.registers[index];
            return literal_for(want, value);
        }
        if self.locals.contains(&reg.0) {
            if self.seeded.contains(&reg.0) {
                // Bound before this arm: `run` declares it (SCRIPT-28).
                self.usage.borrow_mut().hoist.insert(reg.0);
            }
            let name = format!("r{}", reg.0);
            let ty = self.ty(reg);
            return match (want, ty) {
                (Want::Raw, ty) => format!("Value::{}({name})", variant(ty)),
                (Want::Part, PinType::Float) => format!("{name} as f32"),
                (Want::Float, PinType::Int) => format!("rt::widen({name})"),
                (Want::Part, PinType::Int) => format!("rt::widen({name}) as f32"),
                (want, ty) if want == Want::of(ty) => name,
                // Another type reads as the wanted type's zero, as the frame's accessors do.
                (want, _) => literal_for(want, Value::Bool(false)),
            };
        }
        let r = reg.0;
        self.usage.borrow_mut().read.insert(r);
        // Each register is read through the frame once per block and accessor (SCRIPT-27): the
        // first read goes into a local, which later reads use until an op writes the register
        // through the frame. Reads have no effect, so reading at the first use is the same.
        let (key, suffix) = match want {
            Want::Part => (Want::Float, " as f32"),
            want => (want, ""),
        };
        if let Some(name) = self.reads.borrow().get(&(r, key)) {
            return format!("{name}{suffix}");
        }
        let (read, tag) = match key {
            Want::Bool => ("boolean", "b"),
            Want::Int => ("int", "i"),
            Want::Float | Want::Part => ("float", "f"),
            Want::Vec2 => ("vec2", "v2"),
            Want::Vec3 => ("vec3", "v3"),
            Want::Vec4 => ("vec4", "v4"),
            Want::Quat => ("quat", "q"),
            Want::Transform => ("transform", "t"),
            Want::Entity => ("entity", "e"),
            Want::Raw => ("get", "v"),
        };
        let name = format!("f{r}_{tag}");
        self.pre
            .borrow_mut()
            .push(format!("let {name} = f.{read}(Reg({r}));"));
        self.reads.borrow_mut().insert((r, key), name.clone());
        format!("{name}{suffix}")
    }

    /// Whether an op's result in `dst`, read with `dst`'s own accessor, is the value the op
    /// writes: `dst` always holds its start value's type (SCRIPT-27).
    fn typed(&self, dst: Reg) -> bool {
        self.stable.get(dst.0 as usize).copied().unwrap_or(false)
    }

    /// `rt`'s reader for a register of `dst`'s type.
    fn reader(&self, dst: Reg) -> &'static str {
        match self.ty(dst) {
            PinType::Exec | PinType::Bool => "rt::bool_of",
            PinType::Int => "rt::int_of",
            PinType::Float => "rt::float_of",
            PinType::Vec2 => "rt::vec2_of",
            PinType::Vec3 => "rt::vec3_of",
            PinType::Vec4 => "rt::vec4_of",
            PinType::Quat => "rt::quat_of",
            PinType::Transform => "rt::transform_of",
            PinType::Entity => "rt::entity_of",
        }
    }

    /// `let r<dst>: <type> = <expr>;` and the write-back: always when some block reads `dst`
    /// through the frame, else only under `ALL`. The block holds the local from here.
    fn bind(&mut self, dst: Reg, expr: &str) {
        let ty = self.ty(dst);
        let name = format!("r{}", dst.0);
        if self.hoisted.contains(&dst.0) {
            // Declared by `run`, so blocks after this one in the run read it (SCRIPT-28).
            self.line(1, &format!("{name} = {expr};"));
        } else {
            self.line(1, &format!("let {name}: {} = {expr};", rust_type(ty)));
        }
        let set = format!("f.set(Reg({}), Value::{}({name}));", dst.0, variant(ty));
        let live = self.live.as_ref().is_none_or(|live| live.contains(&dst.0));
        if live {
            self.line(1, &set);
            self.effect = true;
        } else {
            self.line(1, "if ALL {");
            self.line(2, &set);
            self.line(1, "}");
        }
        self.usage.borrow_mut().bound.insert(dst.0);
        self.locals.insert(dst.0);
        self.seeded.remove(&dst.0);
        self.binds.insert(dst.0);
        self.kills.remove(&dst.0);
    }

    /// A register written through the frame: the block no longer holds a local for it, nor an
    /// earlier read of it.
    fn forget(&mut self, reg: Reg) {
        self.locals.remove(&reg.0);
        self.seeded.remove(&reg.0);
        self.binds.remove(&reg.0);
        self.kills.insert(reg.0);
        self.reads.borrow_mut().retain(|(r, _), _| *r != reg.0);
        self.effect = true;
    }

    fn comment(&mut self, node: Option<u64>, what: &str) {
        match node {
            Some(n) => self.line(1, &format!("// node {n}: {what}")),
            None => self.line(1, &format!("// {what}")),
        }
    }

    fn op(&mut self, op: &IrOp, node: Option<u64>) {
        let at = Self::at(node);
        match op {
            IrOp::Unary { op, dst, a } => {
                self.comment(node, &format!("{op:?}"));
                self.charge();
                let expr = self.unary(*op, *a);
                self.bind(*dst, &expr);
            }
            IrOp::Binary { op, dst, a, b } => {
                self.comment(node, &format!("{op:?}"));
                self.charge();
                let expr = self.binary(*op, *a, *b);
                self.bind(*dst, &expr);
            }
            IrOp::Ternary { op, dst, a, b, c } => {
                self.comment(node, &format!("{op:?}"));
                self.charge();
                let (fa, fb, fc) = (
                    self.operand(*a, Want::Float),
                    self.operand(*b, Want::Float),
                    self.operand(*c, Want::Float),
                );
                let expr = match op {
                    TernaryOp::FloatClamp => format!("rt::float_clamp({fa}, {fb}, {fc})"),
                    TernaryOp::FloatLerp => format!("rt::float_lerp({fa}, {fb}, {fc})"),
                    TernaryOp::QuatSlerp => format!(
                        "{}.slerp({}, {})",
                        self.operand(*a, Want::Quat),
                        self.operand(*b, Want::Quat),
                        self.operand(*c, Want::Part)
                    ),
                };
                self.bind(*dst, &expr);
            }
            IrOp::MakeVec3 { dst, x, y, z } => {
                self.comment(node, "MakeVec3");
                self.charge();
                let expr = format!(
                    "Vec3::new({}, {}, {})",
                    self.operand(*x, Want::Part),
                    self.operand(*y, Want::Part),
                    self.operand(*z, Want::Part)
                );
                self.bind(*dst, &expr);
            }
            IrOp::BreakVec3 { src, x, y, z } => {
                self.comment(node, "BreakVec3");
                self.charge();
                let v = self.operand(*src, Want::Vec3);
                for (reg, field) in [(*x, "x"), (*y, "y"), (*z, "z")] {
                    self.bind(reg, &format!("f64::from({v}.{field})"));
                }
            }
            IrOp::Make { what, dst, parts } => {
                self.comment(node, &format!("Make {what:?}"));
                self.charge();
                let part = |e: &Self, i: usize| e.operand(parts[i], Want::Part);
                let expr = match what {
                    Compound::Vec2 => format!("Vec2::new({}, {})", part(self, 0), part(self, 1)),
                    Compound::Vec4 => format!(
                        "Vec4::new({}, {}, {}, {})",
                        part(self, 0),
                        part(self, 1),
                        part(self, 2),
                        part(self, 3)
                    ),
                    Compound::Quat => format!(
                        "rt::quat_make({}, {}, {}, {})",
                        part(self, 0),
                        part(self, 1),
                        part(self, 2),
                        part(self, 3)
                    ),
                    Compound::Transform => format!(
                        "Transform {{ translation: {}, rotation: {}, scale: {} }}",
                        self.operand(parts[0], Want::Vec3),
                        self.operand(parts[1], Want::Quat),
                        self.operand(parts[2], Want::Vec3)
                    ),
                };
                self.bind(*dst, &expr);
            }
            IrOp::Break { what, src, parts } => {
                self.comment(node, &format!("Break {what:?}"));
                self.charge();
                match what {
                    Compound::Vec2 | Compound::Vec4 | Compound::Quat => {
                        let (v, fields): (String, &[&str]) = match what {
                            Compound::Vec2 => (self.operand(*src, Want::Vec2), &["x", "y"]),
                            Compound::Vec4 => {
                                (self.operand(*src, Want::Vec4), &["x", "y", "z", "w"])
                            }
                            _ => (self.operand(*src, Want::Quat), &["x", "y", "z", "w"]),
                        };
                        for (reg, field) in parts.iter().zip(fields) {
                            self.bind(*reg, &format!("f64::from({v}.{field})"));
                        }
                    }
                    Compound::Transform => {
                        let t = self.operand(*src, Want::Transform);
                        for (reg, field) in parts.iter().zip(["translation", "rotation", "scale"]) {
                            self.bind(*reg, &format!("{t}.{field}"));
                        }
                    }
                }
            }
            IrOp::Widen { dst, src } => {
                self.comment(node, "Int to Float");
                self.charge();
                let expr = self.operand(*src, Want::Float);
                self.bind(*dst, &expr);
            }
            IrOp::Copy { dst, src } => {
                self.comment(node, "Copy");
                self.charge();
                // A constant, a local, or a register that always holds its own type: its typed
                // read is the value copied.
                if (self.constant.get(src.0 as usize) == Some(&true)
                    || self.locals.contains(&src.0)
                    || self.typed(*src))
                    && self.ty(*src) == self.ty(*dst)
                {
                    let expr = self.operand(*src, Want::of(self.ty(*src)));
                    self.bind(*dst, &expr);
                    return;
                }
                let value = self.operand(*src, Want::Raw);
                self.line(1, &format!("f.set(Reg({}), {value});", dst.0));
                self.forget(*dst);
            }
            IrOp::LoadVar { dst, var } => {
                let name = self
                    .program
                    .state_layout
                    .variables
                    .get(*var as usize)
                    .map_or("?", |v| v.name.as_str());
                self.comment(node, &format!("variable {name:?}"));
                self.charge();
                if self.typed(*dst) {
                    // A variable the layout has is in the state the code runs on, so reading
                    // it cannot fault: the load is quiet unless its result is live.
                    let missing = *var as usize >= self.program.state_layout.variables.len();
                    let read = self.reader(*dst);
                    self.bind(*dst, &format!("f.var_as({var}, {read}){at}?"));
                    self.effect |= missing;
                } else {
                    self.line(1, &format!("f.load_var({var}, Reg({})){at}?;", dst.0));
                    self.forget(*dst);
                }
            }
            IrOp::StoreVar { var, src } => {
                let name = self
                    .program
                    .state_layout
                    .variables
                    .get(*var as usize)
                    .map_or("?", |v| v.name.as_str());
                self.comment(node, &format!("set variable {name:?}"));
                self.charge();
                self.effect = true;
                let value = self.operand(*src, Want::Raw);
                self.line(1, &format!("f.store_var({var}, {value}){at}?;"));
            }
            IrOp::HostGet { dst, item } => {
                self.comment(node, &format!("get {:?}", self.item_name(*item)));
                self.charge();
                self.effect = true;
                if self.typed(*dst) {
                    let read = self.reader(*dst);
                    let ty = self.ty(*dst);
                    self.bind(
                        *dst,
                        &format!("{read}(&f.host_value({item}, PinType::{ty:?}){at}?)"),
                    );
                } else {
                    self.line(1, &format!("f.host_get({item}, Reg({})){at}?;", dst.0));
                    self.forget(*dst);
                }
            }
            IrOp::HostSet { item, src } => {
                self.comment(node, &format!("set {:?}", self.item_name(*item)));
                self.charge();
                self.effect = true;
                let value = self.operand(*src, Want::Raw);
                self.line(1, &format!("f.host_set({item}, {value}){at}?;"));
            }
            IrOp::HostCall { item, args, dst } => {
                let name = self.item_name(*item).to_string();
                match self.options.direct(&name) {
                    Some(direct) if direct.params.len() == args.len() => {
                        self.comment(node, &format!("call {name:?}, directly"));
                        self.charge();
                        self.effect = true;
                        self.direct_call(&direct, &name, args, *dst, node);
                    }
                    _ => {
                        self.comment(node, &format!("call {name:?}"));
                        self.charge();
                        self.effect = true;
                        let values: Vec<String> =
                            args.iter().map(|a| self.operand(*a, Want::Raw)).collect();
                        let values = values.join(", ");
                        match dst {
                            Some(d) if self.typed(*d) => {
                                let read = self.reader(*d);
                                let ty = self.ty(*d);
                                self.bind(
                                    *d,
                                    &format!(
                                        "{read}(&f.host_call_value({item}, &[{values}], \
                                         PinType::{ty:?}){at}?)"
                                    ),
                                );
                            }
                            Some(d) => {
                                self.line(
                                    1,
                                    &format!(
                                        "f.host_call({item}, &[{values}], Some(Reg({}))){at}?;",
                                        d.0
                                    ),
                                );
                                self.forget(*d);
                            }
                            None => {
                                self.line(
                                    1,
                                    &format!("f.host_call({item}, &[{values}], None){at}?;"),
                                );
                            }
                        }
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
                self.comment(node, "wind");
                self.charge();
                let p = self.operand(*position, Want::Vec3);
                let a = self.operand(*altitude, Want::Part);
                self.line(1, &format!("let wind = f.wind({p}, {a});"));
                self.bind(*velocity, "wind.0");
                self.bind(*speed, "wind.1");
                self.bind(*gust, "wind.2");
            }
            IrOp::Time { seconds, tick } => {
                self.comment(node, "time");
                self.charge();
                self.bind(*seconds, "f.game_seconds()");
                self.bind(*tick, "f.tick()");
            }
            IrOp::Emit { event } => {
                let name = self
                    .program
                    .event_names
                    .get(*event as usize)
                    .map_or("?", String::as_str);
                self.comment(node, &format!("emit {name:?}"));
                self.charge();
                self.effect = true;
                self.line(1, &format!("f.emit({event}){at}?;"));
            }
        }
    }

    fn item_name(&self, item: u32) -> &str {
        self.program
            .host_items
            .get(item as usize)
            .map_or("?", String::as_str)
    }

    /// A call of the function's Rust path, with `ReflectedFn::call`'s checks: every argument is
    /// read, the call is counted, every argument is converted (a conversion that fails faults
    /// before the function runs), then the function runs with the context lent.
    fn direct_call(
        &mut self,
        direct: &Direct,
        item: &str,
        args: &[Reg],
        dst: Option<Reg>,
        node: Option<u64>,
    ) {
        let fault = |message: &str| match node {
            Some(n) => format!(".map_err(|e| rt::at_node({n}, {message}))"),
            None => format!(".map_err(|e| {message})"),
        };
        for (index, (reg, conv)) in args.iter().zip(&direct.params).enumerate() {
            let read = self.operand(*reg, conv_want(*conv));
            self.line(1, &format!("let a{index} = {read};"));
        }
        let needs_context = !direct.info.context.is_empty();
        if needs_context {
            self.line(1, "let cx = f.direct_call();");
        } else {
            self.line(1, "f.direct_call();");
        }
        for (index, conv) in direct.params.iter().enumerate() {
            let param = direct.info.params.get(index).map_or("?", |p| p.name);
            let check = match conv {
                Conv::I8 => "rt::arg_i8",
                Conv::I16 => "rt::arg_i16",
                Conv::I32 => "rt::arg_i32",
                Conv::U8 => "rt::arg_u8",
                Conv::U16 => "rt::arg_u16",
                Conv::U32 => "rt::arg_u32",
                Conv::Entity => "rt::arg_entity",
                Conv::F32 => {
                    self.line(1, &format!("let a{index} = a{index} as f32;"));
                    continue;
                }
                _ => continue,
            };
            let message = format!("rt::arg_failed({item:?}, {param:?}, e)");
            self.line(
                1,
                &format!("let a{index} = {check}(a{index}){}?;", fault(&message)),
            );
        }
        let call_args: Vec<String> = direct
            .order
            .iter()
            .map(|arg| match arg {
                Arg::Script(i) => format!("a{i}"),
                Arg::Context(i) => match direct.info.context[*i].pass {
                    Pass::Mut => "rt::lend_mut(cx)".to_string(),
                    _ => "rt::lend(&*cx)".to_string(),
                },
            })
            .collect();
        let mut call = format!("{}({})", direct.path, call_args.join(", "));
        if direct.info.fallible {
            let message = format!("rt::failed({item:?}, e)");
            call = format!("{call}{}?", fault(&message));
        }
        match (dst, direct.ret) {
            (Some(dst), Some(conv)) => {
                let expr = match conv {
                    Conv::I8 | Conv::I16 | Conv::I32 | Conv::U8 | Conv::U16 | Conv::U32 => {
                        format!("i64::from({call})")
                    }
                    Conv::F32 => format!("f64::from({call})"),
                    Conv::Entity => format!("Some({call})"),
                    _ => call,
                };
                self.bind(dst, &expr);
            }
            (dst, _) => {
                self.line(1, &format!("{call};"));
                if let Some(d) = dst {
                    self.forget(d);
                }
            }
        }
    }

    fn unary(&self, op: UnaryOp, a: Reg) -> String {
        let f = |e: &Self| e.operand(a, Want::Float);
        match op {
            UnaryOp::FloatAbs => format!("f64::abs({})", f(self)),
            UnaryOp::FloatNeg => {
                let v = f(self);
                if v.starts_with('-') {
                    format!("std::ops::Neg::neg({v})")
                } else {
                    format!("-{v}")
                }
            }
            UnaryOp::FloatFloor => format!("rt::floor_to_int({})", f(self)),
            UnaryOp::FloatRound => format!("rt::round_to_int({})", f(self)),
            UnaryOp::Vec3Length => format!("f64::from({}.length())", self.operand(a, Want::Vec3)),
            UnaryOp::BoolNot => format!("!{}", self.operand(a, Want::Bool)),
            UnaryOp::EntityValid => {
                format!(
                    "matches!({}, Value::Entity(Some(_)))",
                    self.operand(a, Want::Raw)
                )
            }
            UnaryOp::Vec2Length => format!("f64::from({}.length())", self.operand(a, Want::Vec2)),
            UnaryOp::Vec4Length => format!("f64::from({}.length())", self.operand(a, Want::Vec4)),
            UnaryOp::QuatInverse => format!("{}.inverse()", self.operand(a, Want::Quat)),
            UnaryOp::QuatFromEuler => {
                format!("rt::quat_from_euler({})", self.operand(a, Want::Vec3))
            }
            UnaryOp::QuatToEuler => format!("rt::quat_to_euler({})", self.operand(a, Want::Quat)),
            UnaryOp::TransformInverse => {
                format!("{}.inverse()", self.operand(a, Want::Transform))
            }
        }
    }

    fn binary(&self, op: BinaryOp, a: Reg, b: Reg) -> String {
        let two = |want: Want| (self.operand(a, want), self.operand(b, want));
        let call = |name: &str, want: Want| {
            let (x, y) = (self.operand(a, want), self.operand(b, want));
            format!("{name}({x}, {y})")
        };
        match op {
            BinaryOp::FloatAdd => call("rt::float_add", Want::Float),
            BinaryOp::FloatSub => call("rt::float_sub", Want::Float),
            BinaryOp::FloatMul => call("rt::float_mul", Want::Float),
            BinaryOp::FloatDiv => call("rt::float_div", Want::Float),
            BinaryOp::FloatMin => call("rt::float_min", Want::Float),
            BinaryOp::FloatMax => call("rt::float_max", Want::Float),
            BinaryOp::IntAdd => call("i64::wrapping_add", Want::Int),
            BinaryOp::IntSub => call("i64::wrapping_sub", Want::Int),
            BinaryOp::IntMul => call("i64::wrapping_mul", Want::Int),
            BinaryOp::IntDiv => call("rt::int_div", Want::Int),
            BinaryOp::IntRem => call("rt::int_rem", Want::Int),
            BinaryOp::IntMin => call("i64::min", Want::Int),
            BinaryOp::IntMax => call("i64::max", Want::Int),
            BinaryOp::Vec3Add => {
                let (x, y) = two(Want::Vec3);
                format!("{x} + {y}")
            }
            BinaryOp::Vec3Sub => {
                let (x, y) = two(Want::Vec3);
                format!("{x} - {y}")
            }
            BinaryOp::Vec3Scale => format!(
                "{} * {}",
                self.operand(a, Want::Vec3),
                self.operand(b, Want::Part)
            ),
            BinaryOp::Vec3Dot => format!(
                "f64::from({}.dot({}))",
                self.operand(a, Want::Vec3),
                self.operand(b, Want::Vec3)
            ),
            BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge
            | BinaryOp::Eq
            | BinaryOp::Ne => {
                let sign = match op {
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                    BinaryOp::Eq => "==",
                    _ => "!=",
                };
                let (x, y) = two(Want::Float);
                format!("{x} {sign} {y}")
            }
            BinaryOp::BoolAnd => {
                let (x, y) = two(Want::Bool);
                format!("{x} && {y}")
            }
            BinaryOp::BoolOr => {
                let (x, y) = two(Want::Bool);
                format!("{x} || {y}")
            }
            BinaryOp::BoolXor => {
                let (x, y) = two(Want::Bool);
                format!("{x} ^ {y}")
            }
            BinaryOp::EntityEq => {
                let (x, y) = two(Want::Raw);
                format!("{x} == {y}")
            }
            BinaryOp::Vec2Add => {
                let (x, y) = two(Want::Vec2);
                format!("{x} + {y}")
            }
            BinaryOp::Vec2Sub => {
                let (x, y) = two(Want::Vec2);
                format!("{x} - {y}")
            }
            BinaryOp::Vec2Scale => format!(
                "{} * {}",
                self.operand(a, Want::Vec2),
                self.operand(b, Want::Part)
            ),
            BinaryOp::Vec2Dot => format!(
                "f64::from({}.dot({}))",
                self.operand(a, Want::Vec2),
                self.operand(b, Want::Vec2)
            ),
            BinaryOp::Vec4Add => {
                let (x, y) = two(Want::Vec4);
                format!("{x} + {y}")
            }
            BinaryOp::Vec4Sub => {
                let (x, y) = two(Want::Vec4);
                format!("{x} - {y}")
            }
            BinaryOp::Vec4Scale => format!(
                "{} * {}",
                self.operand(a, Want::Vec4),
                self.operand(b, Want::Part)
            ),
            BinaryOp::Vec4Dot => format!(
                "f64::from({}.dot({}))",
                self.operand(a, Want::Vec4),
                self.operand(b, Want::Vec4)
            ),
            BinaryOp::QuatMul => {
                let (x, y) = two(Want::Quat);
                format!("{x} * {y}")
            }
            BinaryOp::QuatRotate => format!(
                "{}.rotate({})",
                self.operand(a, Want::Quat),
                self.operand(b, Want::Vec3)
            ),
            BinaryOp::QuatFromAxisAngle => format!(
                "rt::quat_from_axis_angle({}, {})",
                self.operand(a, Want::Vec3),
                self.operand(b, Want::Part)
            ),
            BinaryOp::TransformMul => format!(
                "{}.mul_transform(&{})",
                self.operand(a, Want::Transform),
                self.operand(b, Want::Transform)
            ),
            BinaryOp::TransformPoint => format!(
                "{}.transform_point({})",
                self.operand(a, Want::Transform),
                self.operand(b, Want::Vec3)
            ),
        }
    }
}

/// The frame accessor a direct call reads an argument of `conv` with.
fn conv_want(conv: Conv) -> Want {
    match conv {
        Conv::Bool => Want::Bool,
        Conv::I8 | Conv::I16 | Conv::I32 | Conv::I64 | Conv::U8 | Conv::U16 | Conv::U32 => {
            Want::Int
        }
        Conv::F32 | Conv::F64 => Want::Float,
        Conv::Vec2 => Want::Vec2,
        Conv::Vec3 => Want::Vec3,
        Conv::Vec4 => Want::Vec4,
        Conv::Quat => Want::Quat,
        Conv::Transform => Want::Transform,
        Conv::Entity | Conv::OptionEntity => Want::Entity,
    }
}

/// For each register, whether every value it can hold has its start value's type (SCRIPT-27).
/// Ops that compute a result write the result's type, and host reads and calls through the
/// bindings convert to the register's current type, so only a copy from a register of another
/// type (or one that is not stable), a variable of another type and an entry's event output of
/// another type can change it.
fn stable_registers(program: &GraphProgram) -> Vec<bool> {
    let ty = |reg: Reg| program.registers.get(reg.0 as usize).map(Value::ty);
    let mut stable = vec![true; program.registers.len()];
    let unstable = |stable: &mut Vec<bool>, reg: Reg| {
        if let Some(s) = stable.get_mut(reg.0 as usize) {
            *s = false;
        }
    };
    for entry in &program.entries {
        for (index, reg) in entry.outputs.iter().enumerate() {
            // What the host writes: `dt` and the tick for a tick, the other entity otherwise.
            let payload = match entry.event {
                EntryEvent::BeginPlay => None,
                EntryEvent::Tick if index == 0 => Some(PinType::Float),
                EntryEvent::Tick => Some(PinType::Int),
                _ => Some(PinType::Entity),
            };
            if payload.is_some() && payload != ty(*reg) {
                unstable(&mut stable, *reg);
            }
        }
    }
    for block in &program.blocks {
        for op in &block.ops {
            if let IrOp::LoadVar { dst, var } = op {
                // A variable holds values of its type (stores and the host's writes convert to
                // it), and starts with its default.
                let var_ty = program
                    .state_layout
                    .variables
                    .get(*var as usize)
                    .filter(|v| v.default.ty() == v.ty)
                    .map(|v| v.ty);
                if var_ty != ty(*dst) {
                    unstable(&mut stable, *dst);
                }
            }
        }
    }
    loop {
        let mut changed = false;
        for block in &program.blocks {
            for op in &block.ops {
                if let IrOp::Copy { dst, src } = op {
                    let src_ok = ty(*src) == ty(*dst)
                        && stable.get(src.0 as usize).copied().unwrap_or(false);
                    if !src_ok && stable.get(dst.0 as usize) == Some(&true) {
                        unstable(&mut stable, *dst);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return stable;
        }
    }
}

/// The registers `op` writes.
fn writes(op: &IrOp) -> Vec<Reg> {
    match op {
        IrOp::Unary { dst, .. }
        | IrOp::Binary { dst, .. }
        | IrOp::Ternary { dst, .. }
        | IrOp::MakeVec3 { dst, .. }
        | IrOp::Make { dst, .. }
        | IrOp::Widen { dst, .. }
        | IrOp::Copy { dst, .. }
        | IrOp::LoadVar { dst, .. }
        | IrOp::HostGet { dst, .. } => vec![*dst],
        IrOp::BreakVec3 { x, y, z, .. } => vec![*x, *y, *z],
        IrOp::Break { what, parts, .. } => parts[..what.parts()].to_vec(),
        IrOp::HostCall { dst, .. } => dst.iter().copied().collect(),
        IrOp::Wind {
            velocity,
            speed,
            gust,
            ..
        } => vec![*velocity, *speed, *gust],
        IrOp::Time { seconds, tick } => vec![*seconds, *tick],
        IrOp::StoreVar { .. } | IrOp::HostSet { .. } | IrOp::Emit { .. } => Vec::new(),
    }
}

/// An `Option<String>` as a Rust expression.
fn opt_string(text: Option<&str>) -> String {
    match text {
        Some(t) => format!("Some({t:?}.to_string())"),
        None => "None".to_string(),
    }
}

/// A Rust keyword a function may be named with, written as a raw identifier.
fn raw_ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
        "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async",
        "await", "dyn", "abstract", "become", "box", "do", "final", "macro", "override", "priv",
        "typeof", "unsized", "virtual", "yield", "try", "gen",
    ];
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_string()
    }
}

/// `value` read as `want`'s accessor reads it (the wanted type's zero for another type), as a
/// Rust expression with the same bits.
fn literal_for(want: Want, value: Value) -> String {
    match want {
        Want::Bool => value.as_bool().unwrap_or(false).to_string(),
        Want::Int => int_lit(value.as_int().unwrap_or(0)),
        Want::Float => f64_lit(value.as_float().unwrap_or(0.0)),
        Want::Part => f32_lit(value.as_float().unwrap_or(0.0) as f32),
        Want::Vec2 => vec2_lit(value.as_vec2().unwrap_or(Vec2::ZERO)),
        Want::Vec3 => vec3_lit(value.as_vec3().unwrap_or(Vec3::ZERO)),
        Want::Vec4 => vec4_lit(value.as_vec4().unwrap_or(Vec4::ZERO)),
        Want::Quat => quat_lit(value.as_quat().unwrap_or(Quat::IDENTITY)),
        Want::Transform => transform_lit(value.as_transform().unwrap_or(Transform::IDENTITY)),
        Want::Entity => entity_lit(value.as_entity().flatten()),
        Want::Raw => {
            let inner = match value {
                Value::Bool(v) => v.to_string(),
                Value::Int(v) => int_lit(v),
                Value::Float(v) => f64_lit(v),
                Value::Vec2(v) => vec2_lit(v),
                Value::Vec3(v) => vec3_lit(v),
                Value::Vec4(v) => vec4_lit(v),
                Value::Quat(v) => quat_lit(v),
                Value::Transform(v) => transform_lit(v),
                Value::Entity(v) => entity_lit(v),
            };
            format!("Value::{}({inner})", variant(value.ty()))
        }
    }
}

fn int_lit(v: i64) -> String {
    if v == i64::MIN {
        "i64::MIN".to_string()
    } else {
        v.to_string()
    }
}

/// An `f64` as the shortest literal that reads back to the same bits.
pub(crate) fn f64_lit(v: f64) -> String {
    if v.is_finite() {
        format!("{v:?}")
    } else if v == f64::INFINITY {
        "f64::INFINITY".to_string()
    } else if v == f64::NEG_INFINITY {
        "f64::NEG_INFINITY".to_string()
    } else {
        format!("f64::from_bits({:#018x})", v.to_bits())
    }
}

/// An `f32` as the shortest literal that reads back to the same bits.
pub(crate) fn f32_lit(v: f32) -> String {
    if v.is_finite() {
        format!("{v:?}")
    } else if v == f32::INFINITY {
        "f32::INFINITY".to_string()
    } else if v == f32::NEG_INFINITY {
        "f32::NEG_INFINITY".to_string()
    } else {
        format!("f32::from_bits({:#010x})", v.to_bits())
    }
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn vec2_lit(v: Vec2) -> String {
    if same_bits(&[v.x, v.y], &[0.0, 0.0]) {
        return "Vec2::ZERO".to_string();
    }
    format!("Vec2::new({}, {})", f32_lit(v.x), f32_lit(v.y))
}

fn vec3_lit(v: Vec3) -> String {
    if same_bits(&[v.x, v.y, v.z], &[0.0, 0.0, 0.0]) {
        return "Vec3::ZERO".to_string();
    }
    format!(
        "Vec3::new({}, {}, {})",
        f32_lit(v.x),
        f32_lit(v.y),
        f32_lit(v.z)
    )
}

fn vec4_lit(v: Vec4) -> String {
    let a = v.to_array();
    if same_bits(&a, &[0.0; 4]) {
        return "Vec4::ZERO".to_string();
    }
    format!(
        "Vec4::new({}, {}, {}, {})",
        f32_lit(a[0]),
        f32_lit(a[1]),
        f32_lit(a[2]),
        f32_lit(a[3])
    )
}

fn quat_lit(q: Quat) -> String {
    let i = Quat::IDENTITY;
    if same_bits(&[q.x, q.y, q.z, q.w], &[i.x, i.y, i.z, i.w]) {
        return "Quat::IDENTITY".to_string();
    }
    format!(
        "Quat {{ x: {}, y: {}, z: {}, w: {} }}",
        f32_lit(q.x),
        f32_lit(q.y),
        f32_lit(q.z),
        f32_lit(q.w)
    )
}

fn transform_lit(t: Transform) -> String {
    let i = Transform::IDENTITY;
    let parts = |t: &Transform| {
        let (p, r, s) = (t.translation, t.rotation, t.scale);
        [p.x, p.y, p.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z]
    };
    if same_bits(&parts(&t), &parts(&i)) {
        return "Transform::IDENTITY".to_string();
    }
    format!(
        "Transform {{ translation: {}, rotation: {}, scale: {} }}",
        vec3_lit(t.translation),
        quat_lit(t.rotation),
        vec3_lit(t.scale)
    )
}

fn entity_lit(e: Option<Entity>) -> String {
    match e {
        None => "None".to_string(),
        // `from_bits` gives the `Option<Entity>` itself.
        Some(e) => format!("Entity::from_bits({:#018x})", e.to_bits()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads_back_f64(v: f64) {
        let text = f64_lit(v);
        let back = match text.as_str() {
            "f64::INFINITY" => f64::INFINITY,
            "f64::NEG_INFINITY" => f64::NEG_INFINITY,
            t if t.starts_with("f64::from_bits(") => {
                let hex = &t["f64::from_bits(0x".len()..t.len() - 1];
                f64::from_bits(u64::from_str_radix(hex, 16).unwrap())
            }
            t => t.parse::<f64>().unwrap(),
        };
        assert_eq!(back.to_bits(), v.to_bits(), "{v:?} printed as {text}");
    }

    fn reads_back_f32(v: f32) {
        let text = f32_lit(v);
        let back = match text.as_str() {
            "f32::INFINITY" => f32::INFINITY,
            "f32::NEG_INFINITY" => f32::NEG_INFINITY,
            t if t.starts_with("f32::from_bits(") => {
                let hex = &t["f32::from_bits(0x".len()..t.len() - 1];
                f32::from_bits(u32::from_str_radix(hex, 16).unwrap())
            }
            t => t.parse::<f32>().unwrap(),
        };
        assert_eq!(back.to_bits(), v.to_bits(), "{v:?} printed as {text}");
    }

    #[test]
    fn literals_read_back_bit_for_bit() {
        for v in [
            0.0,
            -0.0,
            1.0,
            0.1,
            -2.5,
            1e300,
            1e-300,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::from_bits(0x7ff8_0000_dead_beef),
            std::f64::consts::PI,
        ] {
            reads_back_f64(v);
        }
        for v in [
            0.0f32,
            -0.0,
            0.1,
            3.4e38,
            1e-45,
            f32::from_bits(1),
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            f32::from_bits(0xffc0_1234),
        ] {
            reads_back_f32(v);
        }
        assert_eq!(f64_lit(1.0), "1.0");
        assert_eq!(int_lit(i64::MIN), "i64::MIN");
        assert_eq!(raw_ident("match"), "r#match");
    }
}
