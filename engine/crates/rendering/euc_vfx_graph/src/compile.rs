//! The graph compiler (VFX-04): each module emits WGSL for its stage, and the compiler fuses an
//! effect's modules into one kernel, an init and an update function per emitter with every
//! module input folded in as a constant.
//!
//! [`compile_kernel`] checks the graph as lowering does, resolves each node's inputs (given, a
//! user parameter's default, or the module's default), and asks each module to emit through a
//! [`GpuEmitContext`]. Spawn modules feed the CPU spawn schedule and Render modules the draw's
//! parameter block, so neither emits simulation code. Init modules fill the new particle's
//! slots (position, velocity, life, size), in that order, so velocity may read the position.
//! Update modules add forces, which run in a fixed order (gravity before drag, as the shared
//! kernel applies them), then the step moves the particle, then constraints (depth collision)
//! run on the moved particle.
//!
//! The kernel is a WGSL module that the runtime prepends its simulation code to
//! ([`KERNEL_CONTRACT`]): it defines `vfx_init` and `vfx_update`, each switching on the job's
//! emitter index. Particles keep the runtime's packed 48-byte layout ([`PARTICLE_LAYOUT`]): every
//! built-in module's attributes fit it, and the draw path reads it.
//!
//! Compile errors name the emitter, the module and the input. Floats are written as the
//! shortest decimal that parses back to the same `f32`, so a fused kernel computes with the same
//! values as the shared kernel's parameter block.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::graph::{
    GraphEmitter, Input, ParamType, ParamValue, SimTarget, Stage, VfxGraph, VfxGraphError,
};
use crate::modules::ModuleRegistry;

/// What the runtime's simulation code provides before a kernel, and what the kernel defines.
///
/// Provided: `struct Job` (`c.w` is the emitter index), `struct VfxInit { pos: vec3<f32>, vel:
/// vec3<f32>, life: f32, size: f32 }`, `rand(key, serial, channel) -> f32`, `unit(key, serial,
/// channel) -> vec3<f32>`, `collide(x, v, bounce, friction, dt)`, `collide_scene(x, v, bounce,
/// friction, kill, dt)` (the scene field, VFX-20; it does nothing without one), the `sim_step` uniform
/// (`counts.w` is non-zero when the view has depth to collide with), `vfx_wind(x) -> vec3<f32>`
/// (the wind in m/s at a position, VFX-12), `vfx_gust_wind(x, share) -> vec3<f32>` (that wind
/// times one and `share` of its gust, VFX-23), and the instance's user
/// block (VFX-18): `vfx_user_base(job) -> u32` and `vfx_user(base, slot) -> vec4<f32>`, the
/// value of run-time user parameter `slot` ([`FusedKernel::user_params`]).
///
/// Defined: `vfx_init(job: Job, key: vec2<u32>, serial: u32) -> VfxInit` and
/// `vfx_update(job: Job, x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, dt: f32)`.
/// Emitter functions take the user base as `ub`, and the update the effect's origin as `o`.
pub const KERNEL_CONTRACT: &str =
    "vfx_init(job, key, serial) -> VfxInit; vfx_update(job, x, v, dt)";

/// The particle layout kernels read and write: three `vec4<f32>`, 48 bytes. `serial` is the
/// spawn number as an `f32` (exact to 2^24), which the spawn writes and ribbons order by.
pub const PARTICLE_LAYOUT: &[(&str, u32)] = &[
    ("position", 0),
    ("age", 12),
    ("velocity", 16),
    ("life", 28),
    ("size", 32),
    ("seed", 36),
    ("serial", 40),
];

/// Errors from compiling a graph. Each names where it is.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum VfxCompileError {
    #[error(transparent)]
    Graph(#[from] VfxGraphError),
    #[error(
        "emitter {emitter}: {module} has no GPU code, so the graph compiler cannot compile it"
    )]
    NoGpuCode { emitter: String, module: String },
    #[error("emitter {emitter}: {module}.{input} {reason}")]
    BadInput {
        emitter: String,
        module: String,
        input: String,
        reason: String,
    },
    #[error("emitter {emitter}: {module} sets the particle's {slot}, which {other} already set")]
    SlotTaken {
        emitter: String,
        module: String,
        slot: &'static str,
        other: String,
    },
    #[error("emitter {emitter}: the CPU simulation target is not built yet")]
    CpuTarget { emitter: String },
}

/// A new particle's attribute that an Init module sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InitSlot {
    /// Writes `pos`, in effect space.
    Position,
    /// Writes `vel`, in effect space; may read `pos`.
    Velocity,
    /// Writes `life`, in seconds.
    Life,
    /// Writes `size`, the diameter in metres.
    Size,
}

impl InitSlot {
    const ALL: [InitSlot; 4] = [
        InitSlot::Position,
        InitSlot::Velocity,
        InitSlot::Life,
        InitSlot::Size,
    ];

    fn name(self) -> &'static str {
        match self {
            InitSlot::Position => "position",
            InitSlot::Velocity => "velocity",
            InitSlot::Life => "life",
            InitSlot::Size => "size",
        }
    }

    /// The code when no module sets the slot: what the shared kernel computes from a default
    /// parameter block (a point, no velocity, 10 cm sprites).
    fn default_code(self) -> &'static str {
        match self {
            InitSlot::Position => "pos = vec3<f32>(0.0);",
            InitSlot::Velocity => "vel = vec3<f32>(0.0);",
            InitSlot::Life => "life = max(mix(0.0f, 0.0f, rand(key, serial, 8u)), 0.001);",
            InitSlot::Size => "size = mix(0.1f, 0.1f, rand(key, serial, 9u));",
        }
    }
}

/// The order forces run in: lower first, then the order modules come in.
pub mod force_order {
    /// Constant accelerations.
    pub const ACCELERATION: u8 = 0;
    /// The pull toward the wind, after the accelerations and before the damping.
    pub const WIND: u8 = 5;
    /// Velocity damping, after every acceleration.
    pub const DAMPING: u8 = 10;
}

/// One emitter's code, as modules emit it.
#[derive(Clone, Debug, Default)]
struct EmitterCode {
    init: BTreeMap<InitSlot, (String, String)>,
    forces: Vec<(u8, String)>,
    constraints: Vec<String>,
    /// Constraints that run after every other one, such as the wrap into the effect's box.
    last: Vec<String>,
}

/// Which user parameters an effect's kernel reads at run time, and which a module folded.
#[derive(Clone, Debug, Default)]
struct UserUse {
    /// Run-time parameters by slot.
    slots: Vec<String>,
    /// Folded parameters, each with the first module that folded it.
    folded: BTreeMap<String, String>,
}

/// What a module sees while it emits: its resolved inputs, and where its code goes.
pub struct GpuEmitContext<'a> {
    emitter: &'a str,
    module: &'a str,
    stage: Stage,
    inputs: &'a BTreeMap<String, ParamValue>,
    /// Inputs bound to a user parameter, with the parameter's name.
    bound: &'a BTreeMap<String, String>,
    user: &'a RefCell<UserUse>,
    code: &'a mut EmitterCode,
}

impl GpuEmitContext<'_> {
    pub fn emitter(&self) -> &str {
        self.emitter
    }

    pub fn module(&self) -> &str {
        self.module
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// An input's resolved value: a user-bound input gives its parameter's default, and the
    /// parameter is marked folded for this effect (it can no longer be set on a running
    /// instance). The expression accessors keep a user-bound input live.
    pub fn input(&self, name: &str) -> Result<&ParamValue, VfxCompileError> {
        let value = self
            .inputs
            .get(name)
            .ok_or_else(|| self.bad_input(name, "is not an input of this module"))?;
        if let Some(param) = self.bound.get(name) {
            self.user
                .borrow_mut()
                .folded
                .entry(param.clone())
                .or_insert_with(|| self.module.to_string());
        }
        Ok(value)
    }

    /// A WGSL `f32` expression for a float input: a literal when it is a constant, a read of
    /// the instance's user block when it is bound to a user parameter.
    pub fn float_expr(&self, name: &str) -> Result<String, VfxCompileError> {
        match self.user_slot(name, ParamType::Float)? {
            Some(slot) => Ok(format!("vfx_user(ub, {slot}u).x")),
            None => Ok(lit(self.float(name)?)),
        }
    }

    /// A WGSL `vec3<f32>` expression for a vec3 input, as [`Self::float_expr`].
    pub fn vec3_expr(&self, name: &str) -> Result<String, VfxCompileError> {
        match self.user_slot(name, ParamType::Vec3)? {
            Some(slot) => Ok(format!("vfx_user(ub, {slot}u).xyz")),
            None => Ok(lit3(self.vec3(name)?)),
        }
    }

    /// A WGSL `vec4<f32>` expression for a colour input, as [`Self::float_expr`].
    pub fn color_expr(&self, name: &str) -> Result<String, VfxCompileError> {
        match self.user_slot(name, ParamType::Color)? {
            Some(slot) => Ok(format!("vfx_user(ub, {slot}u)")),
            None => match self.input(name)? {
                ParamValue::Color((r, g, b, a)) if [r, g, b, a].iter().all(|v| v.is_finite()) => {
                    Ok(format!(
                        "vec4<f32>({}, {}, {}, {})",
                        lit(*r),
                        lit(*g),
                        lit(*b),
                        lit(*a)
                    ))
                }
                ParamValue::Color(_) => Err(self.bad_input(name, "is not a finite colour")),
                _ => Err(self.bad_input(name, "is not a colour")),
            },
        }
    }

    /// The user-block slot of a user-bound input of type `ty`, given one on first use; `None`
    /// for a constant input.
    fn user_slot(&self, name: &str, ty: ParamType) -> Result<Option<usize>, VfxCompileError> {
        let value = self
            .inputs
            .get(name)
            .ok_or_else(|| self.bad_input(name, "is not an input of this module"))?;
        if value.ty() != ty {
            return Err(self.bad_input(name, &format!("is not a {ty:?}")));
        }
        let Some(param) = self.bound.get(name) else {
            return Ok(None);
        };
        let mut user = self.user.borrow_mut();
        Ok(Some(match user.slots.iter().position(|p| p == param) {
            Some(slot) => slot,
            None => {
                user.slots.push(param.clone());
                user.slots.len() - 1
            }
        }))
    }

    /// A float input, refused unless finite.
    pub fn float(&self, name: &str) -> Result<f32, VfxCompileError> {
        match self.input(name)? {
            ParamValue::Float(v) if v.is_finite() => Ok(*v),
            ParamValue::Float(_) => Err(self.bad_input(name, "is not a finite number")),
            _ => Err(self.bad_input(name, "is not a float")),
        }
    }

    /// A bool input.
    pub fn bool(&self, name: &str) -> Result<bool, VfxCompileError> {
        match self.input(name)? {
            ParamValue::Bool(v) => Ok(*v),
            _ => Err(self.bad_input(name, "is not a bool")),
        }
    }

    /// A vec3 input, refused unless finite.
    pub fn vec3(&self, name: &str) -> Result<[f32; 3], VfxCompileError> {
        match self.input(name)? {
            ParamValue::Vec3((x, y, z)) if [x, y, z].iter().all(|v| v.is_finite()) => {
                Ok([*x, *y, *z])
            }
            ParamValue::Vec3(_) => Err(self.bad_input(name, "is not a finite vector")),
            _ => Err(self.bad_input(name, "is not a vec3")),
        }
    }

    /// The error for an input, naming the emitter, module and input.
    pub fn bad_input(&self, input: &str, reason: &str) -> VfxCompileError {
        VfxCompileError::BadInput {
            emitter: self.emitter.to_string(),
            module: self.module.to_string(),
            input: input.to_string(),
            reason: reason.to_string(),
        }
    }

    /// The error for a module with no GPU code.
    pub fn no_gpu_code(&self) -> VfxCompileError {
        VfxCompileError::NoGpuCode {
            emitter: self.emitter.to_string(),
            module: self.module.to_string(),
        }
    }

    /// Sets an Init slot. `code` assigns the slot's variable (`pos`, `vel`, `life`, `size`) and
    /// may read `key`, `serial`, and `pos` for later slots.
    pub fn set_init(&mut self, slot: InitSlot, code: String) -> Result<(), VfxCompileError> {
        if let Some((other, _)) = self.code.init.get(&slot) {
            return Err(VfxCompileError::SlotTaken {
                emitter: self.emitter.to_string(),
                module: self.module.to_string(),
                slot: slot.name(),
                other: other.clone(),
            });
        }
        self.code.init.insert(slot, (self.module.to_string(), code));
        Ok(())
    }

    /// Adds a force: `code` changes `*v` before the step moves the particle; it may read `*x`
    /// and `dt`. Forces run by `order` ([`force_order`]), then in module order.
    pub fn force(&mut self, order: u8, code: String) {
        self.code.forces.push((order, code));
    }

    /// Adds a constraint: `code` changes `*x` and `*v` after the step moved the particle.
    pub fn constraint(&mut self, code: String) {
        self.code.constraints.push(code);
    }

    /// Adds a constraint that runs after every [`Self::constraint`], whatever the module
    /// order: `code` may also read `o`, the effect's origin.
    pub fn constraint_last(&mut self, code: String) {
        self.code.last.push(code);
    }
}

/// A WGSL `f32` literal that parses back to exactly `v`.
pub fn lit(v: f32) -> String {
    format!("{v:?}f")
}

/// A WGSL `vec3<f32>` of literals.
pub fn lit3(v: [f32; 3]) -> String {
    format!("vec3<f32>({}, {}, {})", lit(v[0]), lit(v[1]), lit(v[2]))
}

/// One emitter of a fused kernel.
#[derive(Clone, Debug, PartialEq)]
pub struct FusedEmitter {
    pub name: String,
    /// The modules fused into it, in order.
    pub modules: Vec<String>,
    /// Whether it collides with depth.
    pub collides: bool,
}

/// An effect's fused kernel: WGSL that defines `vfx_init` and `vfx_update` per
/// [`KERNEL_CONTRACT`].
#[derive(Clone, Debug, PartialEq)]
pub struct FusedKernel {
    pub name: String,
    pub wgsl: String,
    pub emitters: Vec<FusedEmitter>,
    /// The user parameters the kernel reads at run time, by user-block slot.
    pub user_params: Vec<String>,
    /// User parameters a module folded in as constants, each with the first module that did:
    /// they cannot be set on a running instance.
    pub folded: Vec<(String, String)>,
}

/// Compiles `graph` into one kernel. The graph is checked as [`VfxGraph::lower`] checks it
/// (after the modules emit, so a non-finite input is named by its module's context), and user
/// parameters take their defaults.
pub fn compile_kernel(
    graph: &VfxGraph,
    registry: &ModuleRegistry,
) -> Result<FusedKernel, VfxCompileError> {
    graph.validate(registry)?;
    let params: BTreeMap<&str, &ParamValue> = graph
        .user_params
        .iter()
        .map(|p| (p.name.as_str(), &p.default))
        .collect();
    let mut wgsl = format!(
        "// The fused kernel of `{}`: an init and an update function per emitter (VFX-04).\n",
        graph.name.replace(['\n', '\r'], " ")
    );
    let mut emitters = Vec::with_capacity(graph.emitters.len());
    let user = RefCell::new(UserUse::default());
    for (k, e) in graph.emitters.iter().enumerate() {
        if e.sim == SimTarget::Cpu {
            return Err(VfxCompileError::CpuTarget {
                emitter: e.name.clone(),
            });
        }
        let code = emit_emitter(e, registry, &params, &user)?;
        wgsl.push_str(&emitter_wgsl(k, &code));
        emitters.push(FusedEmitter {
            name: e.name.clone(),
            modules: e.nodes.iter().map(|n| n.module.clone()).collect(),
            collides: !code.constraints.is_empty(),
        });
    }
    wgsl.push_str(&dispatch_wgsl(graph.emitters.len()));
    check_builtin_values(graph, registry)?;
    let user = user.into_inner();
    Ok(FusedKernel {
        name: graph.name.clone(),
        wgsl,
        emitters,
        user_params: user.slots,
        folded: user.folded.into_iter().collect(),
    })
}

/// Runs version 1's value checks on the built-in nodes, which a module's `emit_gpu` relies on:
/// lowering refuses modules it does not know, so a graph with other modules is checked with
/// those left out.
fn check_builtin_values(
    graph: &VfxGraph,
    registry: &ModuleRegistry,
) -> Result<(), VfxCompileError> {
    let builtin = ModuleRegistry::builtin();
    let mut only = graph.clone();
    for e in &mut only.emitters {
        e.nodes.retain(|n| {
            builtin.get(&n.module).is_some() && registry.get(&n.module) == builtin.get(&n.module)
        });
    }
    only.lower(&builtin)?
        .compile()
        .map_err(VfxGraphError::from)?;
    Ok(())
}

fn emit_emitter(
    e: &GraphEmitter,
    registry: &ModuleRegistry,
    params: &BTreeMap<&str, &ParamValue>,
    user: &RefCell<UserUse>,
) -> Result<EmitterCode, VfxCompileError> {
    let mut code = EmitterCode::default();
    for n in &e.nodes {
        let desc = registry.get(&n.module).expect("validated");
        let bound: BTreeMap<String, String> = n
            .inputs
            .iter()
            .filter_map(|(input, value)| match value {
                Input::User(p) => Some((input.clone(), p.clone())),
                Input::Value(_) => None,
            })
            .collect();
        let inputs: BTreeMap<String, ParamValue> = desc
            .inputs
            .iter()
            .map(|i| {
                let v = match n.inputs.get(i.name) {
                    Some(Input::Value(v)) => v.clone(),
                    Some(Input::User(p)) => params[p.as_str()].clone(),
                    None => i.default.clone(),
                };
                (i.name.to_string(), v)
            })
            .collect();
        let mut ctx = GpuEmitContext {
            emitter: &e.name,
            module: &n.module,
            stage: n.stage,
            inputs: &inputs,
            bound: &bound,
            user,
            code: &mut code,
        };
        match registry.module(&n.module) {
            Some(module) => module.emit_gpu(&mut ctx)?,
            None => return Err(ctx.no_gpu_code()),
        }
    }
    // Stable: forces of one order keep their module order.
    code.forces.sort_by_key(|(order, _)| *order);
    Ok(code)
}

fn emitter_wgsl(k: usize, code: &EmitterCode) -> String {
    let mut out = format!(
        "fn vfx_init_e{k}(key: vec2<u32>, serial: u32, ub: u32) -> VfxInit {{\n    var pos: vec3<f32>;\n    var vel: vec3<f32>;\n    var life: f32;\n    var size: f32;\n"
    );
    for slot in InitSlot::ALL {
        let body = code
            .init
            .get(&slot)
            .map_or(slot.default_code(), |(_, c)| c.as_str());
        out.push_str(&indent(body));
    }
    out.push_str("    return VfxInit(pos, vel, life, size);\n}\n");
    out.push_str(&format!(
        "fn vfx_update_e{k}(x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, dt: f32, ub: u32, o: vec3<f32>) {{\n"
    ));
    for (_, force) in &code.forces {
        out.push_str(&indent(force));
    }
    out.push_str("    *x = *x + *v * dt;\n");
    for constraint in code.constraints.iter().chain(&code.last) {
        out.push_str(&indent(constraint));
    }
    out.push_str("}\n");
    out
}

fn indent(code: &str) -> String {
    code.lines().map(|line| format!("    {line}\n")).collect()
}

fn dispatch_wgsl(emitters: usize) -> String {
    let cases = |call: &str| -> String {
        let mut out = String::from("    let ub = vfx_user_base(job);\n    switch job.c.w {\n");
        for k in 1..emitters {
            out.push_str(&format!(
                "        case {k}u: {{ {} }}\n",
                call.replace("{k}", &k.to_string())
            ));
        }
        out.push_str(&format!(
            "        default: {{ {} }}\n    }}\n",
            call.replace("{k}", "0")
        ));
        out
    };
    format!(
        "fn vfx_init(job: Job, key: vec2<u32>, serial: u32) -> VfxInit {{\n{}}}\n\
         fn vfx_update(job: Job, x: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, dt: f32) {{\n{}}}\n",
        cases("return vfx_init_e{k}(key, serial, ub);"),
        cases("vfx_update_e{k}(x, v, dt, ub, job.origin.xyz);"),
    )
}

/// The code of the built-in modules. Each mirrors the shared kernel's branch for it with the
/// parameter block's values folded in.
pub(crate) fn emit_builtin(
    name: &str,
    ctx: &mut GpuEmitContext<'_>,
) -> Result<(), VfxCompileError> {
    match name {
        // The CPU spawn schedule and the draw's parameter block hold these.
        "SpawnRate" | "SpawnBurst" | "SpawnDuration" | "ColorOverLife" | "SizeOverLife"
        | "Sprite" | "Ribbon" | "Beam" | "Mesh" | "Flipbook" | "FogMedium" => Ok(()),
        // The runtime's own step reads these from the parameter block, for either kernel.
        "RainCover" => Ok(()),
        "RainSurface" => ctx.float("reach_m").map(|_| ()),
        "Lifetime" => {
            let (min, max) = (ctx.float_expr("min_s")?, ctx.float_expr("max_s")?);
            ctx.set_init(
                InitSlot::Life,
                format!("life = max(mix({min}, {max}, rand(key, serial, 8u)), 0.001);"),
            )
        }
        "InitSize" => {
            let (min, max) = (ctx.float_expr("min_m")?, ctx.float_expr("max_m")?);
            ctx.set_init(
                InitSlot::Size,
                format!("size = mix({min}, {max}, rand(key, serial, 9u));"),
            )
        }
        "ShapeSphere" => {
            let radius = ctx.float_expr("radius_m")?;
            ctx.set_init(
                InitSlot::Position,
                format!(
                    "pos = unit(key, serial, 0u) * {radius} * pow(rand(key, serial, 2u), 1.0 / 3.0);"
                ),
            )
        }
        "ShapeBox" => {
            let h = ctx.vec3_expr("half_extents_m")?;
            ctx.set_init(
                InitSlot::Position,
                format!(
                    "{{\n    let u = vec3<f32>(rand(key, serial, 0u), rand(key, serial, 1u), rand(key, serial, 2u));\n    pos = (u * 2.0 - 1.0) * {h};\n}}"
                ),
            )
        }
        "VelocityCone" => {
            // The direction and angle are packed on the CPU (normalised, cosine), so they fold.
            let d = ctx.vec3("direction")?;
            let angle = ctx.float("angle_deg")?;
            let (min, max) = (ctx.float_expr("min_mps")?, ctx.float_expr("max_mps")?);
            // As version 1 packs them, so the values match the shared kernel's bit for bit.
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if len < 1e-6 {
                return Err(ctx.bad_input("direction", "must be a non-zero vector"));
            }
            let dir = [d[0] / len, d[1] / len, d[2] / len];
            let cos = angle.to_radians().cos();
            ctx.set_init(
                InitSlot::Velocity,
                format!(
                    "{{\n    let speed = mix({min}, {max}, rand(key, serial, 3u));\n    let d = {dir};\n    let cos_t = mix({cos}, 1.0, rand(key, serial, 4u));\n    let sin_t = sqrt(max(0.0, 1.0 - cos_t * cos_t));\n    let phi = rand(key, serial, 5u) * 6.2831853;\n    let a = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(d.y) > 0.9);\n    let t = normalize(cross(a, d));\n    let b = cross(d, t);\n    vel = (t * cos(phi) * sin_t + b * sin(phi) * sin_t + d * cos_t) * speed;\n}}",
                    dir = lit3(dir),
                    cos = lit(cos),
                ),
            )
        }
        "VelocityRadial" => {
            let (min, max) = (ctx.float_expr("min_mps")?, ctx.float_expr("max_mps")?);
            ctx.set_init(
                InitSlot::Velocity,
                format!(
                    "{{\n    let speed = mix({min}, {max}, rand(key, serial, 3u));\n    let l = length(pos);\n    let d = select(unit(key, serial, 6u), pos / max(l, 1e-6), l > 1e-5);\n    vel = d * speed;\n}}"
                ),
            )
        }
        "Gravity" => {
            let a = ctx.vec3_expr("acceleration")?;
            ctx.force(force_order::ACCELERATION, format!("*v = *v + {a} * dt;"));
            Ok(())
        }
        "Drag" => {
            let k = ctx.float_expr("per_second")?;
            ctx.force(
                force_order::DAMPING,
                format!("*v = *v * max(0.0, 1.0 - {k} * dt);"),
            );
            Ok(())
        }
        "CollideDepth" => {
            let (bounce, friction) = (ctx.float("bounce")?, ctx.float("friction")?);
            ctx.constraint(format!(
                "if (sim_step.counts.w != 0u) {{\n    collide(x, v, {}, {}, dt);\n}}",
                lit(bounce),
                lit(friction)
            ));
            Ok(())
        }
        "CollideScene" => {
            let (bounce, friction) = (ctx.float("bounce")?, ctx.float("friction")?);
            let kill = ctx.bool("kill")?;
            ctx.constraint(format!(
                "collide_scene(x, v, {}, {}, {kill}, dt);",
                lit(bounce),
                lit(friction)
            ));
            Ok(())
        }
        "Wind" => {
            let k = ctx.float_expr("response_per_s")?;
            let gust = ctx.float("gust")?;
            let wind = if gust == 0.0 {
                "vfx_wind(*x)".to_string()
            } else {
                format!("vfx_gust_wind(*x, {})", lit(gust))
            };
            ctx.force(
                force_order::WIND,
                format!("*v = *v + ({wind} - *v) * (1.0 - exp(-{k} * dt));"),
            );
            Ok(())
        }
        "WrapVolume" => {
            let h = ctx.vec3_expr("half_extents_m")?;
            ctx.constraint_last(format!(
                "{{\n    let h = {h};\n    let d = *x - o;\n    *x = o + d - 2.0 * h * floor((d + h) / (2.0 * h));\n}}"
            ));
            Ok(())
        }
        _ => Err(ctx.no_gpu_code()),
    }
}
