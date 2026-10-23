//! Material graph to WGSL.
//!
//! The spec's front end is Slang; on the `wgpu` v1 backend this compiler emits WGSL directly,
//! which `naga` validates when the RHI creates the shader module.
//!
//! Steps: check the structure (ids, edges, one output, parameters, switches), walk back from
//! the output node so unreachable nodes are dropped, type-check every input (a `Float` splats,
//! a wider vector truncates), fold constants, reuse identical expressions (so two samples of
//! the same texture and UV become one), and emit `evaluate_material` plus the fragment entry of
//! the requested permutation. Output is deterministic: nodes are named by id, and the walk
//! order follows edges, not the node list. A [`SourceMap`] maps each line back to a node or an
//! include line, so a WGSL error can be reported where it came from.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_rhi::ContentHash;

use crate::graph::{
    InputPin, MaterialDomain, MaterialGraph, MaterialNode, NodeId, NodeOp, PinDefault, PinKind,
    ShadingModelId, ValueType,
};
use crate::params::{ParamSlot, ParamType, ParameterLayout};
use crate::shader::MATERIAL_TEMPLATE_WGSL;

/// WGSL includes by name, for [`NodeOp::Custom`] nodes. Editing one and recompiling is the
/// WGSL side of hot reload.
pub type ShaderIncludes = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

/// A problem in a graph or in WGSL, located by node and pin, or by line.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShaderDiagnostic {
    pub severity: Severity,
    pub node: Option<NodeId>,
    pub pin: Option<String>,
    /// The include the line is in, when it is not the generated module.
    pub include: Option<String>,
    /// 1-based line in the include, or in the generated module.
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
}

impl ShaderDiagnostic {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            node: None,
            pin: None,
            include: None,
            line: None,
            column: None,
            message: message.into(),
        }
    }

    fn at(node: NodeId, pin: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            node: Some(node),
            pin: pin.map(str::to_string),
            ..Self::error(message)
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl std::fmt::Display for ShaderDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(node) = self.node {
            write!(f, "node {}", node.0)?;
            if let Some(pin) = &self.pin {
                write!(f, " pin {pin}")?;
            }
            write!(f, ": ")?;
        }
        if let Some(line) = self.line {
            match &self.include {
                Some(include) => write!(f, "{include}:{line}")?,
                None => write!(f, "line {line}")?,
            }
            if let Some(column) = self.column {
                write!(f, ":{column}")?;
            }
            write!(f, ": ")?;
        }
        write!(f, "{}", self.message)
    }
}

/// Estimated cost of a compiled material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderCost {
    pub texture_samples: u32,
    /// Arithmetic operations, counted per vector component.
    pub alu: u32,
}

/// Cost limits a deferred material must stay under (`mat.cost_samples_max`, `mat.cost_alu_max`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostLimits {
    pub texture_samples: u32,
    pub alu: u32,
}

impl Default for CostLimits {
    fn default() -> Self {
        Self {
            texture_samples: 16,
            alu: 256,
        }
    }
}

/// Where a line of a generated module came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineOrigin {
    /// The template or other generated code.
    Generated,
    Node(NodeId),
    Include {
        name: String,
        line: u32,
    },
}

/// Line origins of a generated module, index 0 for line 1.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceMap {
    pub lines: Vec<LineOrigin>,
}

impl SourceMap {
    pub fn origin(&self, line: u32) -> Option<&LineOrigin> {
        self.lines.get((line as usize).checked_sub(1)?)
    }

    /// Locates a backend error message (`naga` reports `wgsl:LINE:COLUMN`) in the graph.
    pub fn locate(&self, message: &str) -> ShaderDiagnostic {
        let mut diagnostic = ShaderDiagnostic::error(message.trim());
        let Some((line, column)) = wgsl_location(message) else {
            return diagnostic;
        };
        diagnostic.column = Some(column);
        match self.origin(line) {
            Some(LineOrigin::Node(node)) => {
                diagnostic.node = Some(*node);
                diagnostic.line = Some(line);
            }
            Some(LineOrigin::Include { name, line }) => {
                diagnostic.include = Some(name.clone());
                diagnostic.line = Some(*line);
            }
            _ => diagnostic.line = Some(line),
        }
        diagnostic
    }
}

/// The first `:LINE:COLUMN` after `wgsl` in a backend message.
pub fn wgsl_location(message: &str) -> Option<(u32, u32)> {
    let start = message.find("wgsl:")? + "wgsl:".len();
    let mut parts = message[start..].split(':');
    let line = parts.next()?.trim().parse().ok()?;
    let column: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some((line, column.parse().ok()?))
}

/// What to compile a graph for.
#[derive(Clone, Debug, Default)]
pub struct CompileOptions {
    /// Static switch values; a missing switch takes its default.
    pub switches: BTreeMap<String, bool>,
    pub includes: ShaderIncludes,
    /// Checked for deferred domains when set.
    pub limits: Option<CostLimits>,
}

/// A graph compiled for one static-switch permutation.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledGraph {
    /// The whole module: renderer preludes, the material template, the generated function and
    /// the fragment entry.
    pub wgsl: String,
    /// `ContentHash` of `wgsl`; pipelines name the shader by it.
    pub hash: ContentHash,
    pub domain: MaterialDomain,
    pub layout: ParameterLayout,
    pub cost: ShaderCost,
    pub source_map: SourceMap,
    /// The output's `normal` pin is connected (the shader builds a tangent frame).
    pub uses_normal: bool,
    /// The switch values this permutation was built with.
    pub switches: BTreeMap<String, bool>,
    pub warnings: Vec<ShaderDiagnostic>,
}

/// Vertex entry points of every material module.
pub const VS_STATIC: &str = "vs_material_static";
pub const VS_SKINNED: &str = "vs_material_skinned";
/// The G-buffer fragment entry (opaque and masked domains).
pub const FS_GBUFFER: &str = "fs_material";
/// The forward fragment entry (translucent domain).
pub const FS_FORWARD: &str = "fs_material_forward";
/// The alpha-tested shadow depth fragment entry (masked domain): no outputs, discards where the
/// mask is under the cutoff.
pub const FS_SHADOW: &str = "fs_material_shadow";

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Const(Vec<f32>),
    Code(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Val {
    expr: Expr,
    ty: ValueType,
}

impl Val {
    fn constant(values: Vec<f32>) -> Option<Self> {
        let ty = ValueType::numeric(values.len() as u32)?;
        Some(Self {
            expr: Expr::Const(values),
            ty,
        })
    }

    fn code(code: impl Into<String>, ty: ValueType) -> Self {
        Self {
            expr: Expr::Code(code.into()),
            ty,
        }
    }

    fn n(&self) -> u32 {
        self.ty.components().unwrap_or(0)
    }

    fn wgsl(&self) -> String {
        match &self.expr {
            Expr::Const(values) => literal(values),
            Expr::Code(code) => code.clone(),
        }
    }
}

fn float(v: f32) -> String {
    format!("{v:?}f")
}

fn literal(values: &[f32]) -> String {
    match values {
        [v] => float(*v),
        _ => format!(
            "vec{}<f32>({})",
            values.len(),
            values
                .iter()
                .map(|v| float(*v))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Wraps an expression in parentheses unless it is a plain name.
fn paren(code: &str) -> String {
    if code
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        code.to_string()
    } else {
        format!("({code})")
    }
}

/// Converts to an exact type: a scalar splats, a wider vector truncates.
fn convert(val: Val, to: ValueType) -> Result<Val, String> {
    if val.ty == to {
        return Ok(val);
    }
    let (Some(from_n), Some(to_n)) = (val.ty.components(), to.components()) else {
        return Err(format!("expects {to:?}, got {:?}", val.ty));
    };
    if from_n == 1 {
        return Ok(match val.expr {
            Expr::Const(v) => Val::constant(vec![v[0]; to_n as usize]).ok_or("bad width")?,
            Expr::Code(code) => Val::code(format!("vec{to_n}<f32>({code})"), to),
        });
    }
    if from_n > to_n {
        return Ok(match val.expr {
            Expr::Const(mut v) => {
                v.truncate(to_n as usize);
                Val::constant(v).ok_or("bad width")?
            }
            Expr::Code(code) => {
                Val::code(format!("{}.{}", paren(&code), &"xyzw"[..to_n as usize]), to)
            }
        });
    }
    Err(format!("expects {to:?}, got {:?}", val.ty))
}

/// The common width of numeric values: each is a scalar or the widest width.
fn unify(vals: &[&Val]) -> Result<ValueType, String> {
    let mut width = 1;
    for val in vals {
        let n = val.ty.components().ok_or("expects a number")?;
        if n != 1 && width != 1 && n != width {
            return Err(format!("mixes vec{width} and vec{n}"));
        }
        width = width.max(n);
    }
    ValueType::numeric(width).ok_or_else(|| "bad width".into())
}

fn consts<'a>(vals: &'a [&Val]) -> Option<Vec<&'a [f32]>> {
    vals.iter()
        .map(|v| match &v.expr {
            Expr::Const(c) => Some(c.as_slice()),
            Expr::Code(_) => None,
        })
        .collect()
}

/// Component-wise fold over already-unified constants.
fn fold(args: &[&[f32]], f: impl Fn(&[f32]) -> f32) -> Vec<f32> {
    let n = args.iter().map(|a| a.len()).max().unwrap_or(1);
    (0..n)
        .map(|i| {
            let xs: Vec<f32> = args.iter().map(|a| a[i.min(a.len() - 1)]).collect();
            f(&xs)
        })
        .collect()
}

struct Emitter<'a> {
    graph: &'a MaterialGraph,
    options: &'a CompileOptions,
    layout: &'a ParameterLayout,
    nodes: HashMap<NodeId, &'a MaterialNode>,
    incoming: HashMap<(NodeId, &'a str), (NodeId, &'a str)>,
    done: HashMap<NodeId, Option<Vec<(String, Val)>>>,
    visiting: HashSet<NodeId>,
    cse: HashMap<String, String>,
    lines: Vec<(String, Option<NodeId>)>,
    names: HashSet<String>,
    diagnostics: Vec<ShaderDiagnostic>,
    cost: ShaderCost,
    includes: BTreeSet<String>,
}

impl<'a> Emitter<'a> {
    fn error(&mut self, node: NodeId, pin: Option<&str>, message: impl Into<String>) {
        self.diagnostics
            .push(ShaderDiagnostic::at(node, pin, message));
    }

    /// Binds `rhs` to a new `let`, or reuses an identical earlier one.
    fn bind(&mut self, node: NodeId, rhs: String, ty: ValueType, alu: u32) -> Val {
        if let Some(name) = self.cse.get(&rhs) {
            return Val::code(name.clone(), ty);
        }
        let mut name = format!("n{}", node.0);
        let mut k = 1;
        while self.names.contains(&name) {
            name = format!("n{}_{k}", node.0);
            k += 1;
        }
        self.names.insert(name.clone());
        self.lines
            .push((format!("    let {name} = {rhs};"), Some(node)));
        self.cse.insert(rhs, name.clone());
        self.cost.alu += alu;
        Val::code(name, ty)
    }

    /// The value on one input pin: its edge, or the pin's default. `Ok(None)` is an absent
    /// optional pin; `Err` was reported.
    fn input(&mut self, node: &MaterialNode, pin: &InputPin) -> Result<Option<Val>, ()> {
        self.input_named(node.id, pin.name, pin.kind, pin.default)
    }

    fn input_named(
        &mut self,
        node: NodeId,
        name: &'a str,
        kind: PinKind,
        default: PinDefault,
    ) -> Result<Option<Val>, ()> {
        let val = match self.incoming.get(&(node, name)).copied() {
            Some((from, from_pin)) => {
                let outputs = self.outputs(from).ok_or(())?;
                match outputs.iter().find(|(name, _)| name == from_pin) {
                    Some((_, val)) => val.clone(),
                    None => {
                        self.error(
                            node,
                            Some(name),
                            format!("node {} has no output {from_pin}", from.0),
                        );
                        return Err(());
                    }
                }
            }
            None => match default {
                PinDefault::Required => {
                    self.error(node, Some(name), "must be connected");
                    return Err(());
                }
                PinDefault::Value([]) => return Ok(None),
                PinDefault::Value(v) => Val::constant(v.to_vec()).ok_or(())?,
                PinDefault::Surface(name) => {
                    let ty = if name == "uv" || name == "uv1" {
                        ValueType::Vec2
                    } else {
                        ValueType::Vec3
                    };
                    Val::code(format!("s.{name}"), ty)
                }
                PinDefault::DefaultSampler => Val::code("mat_sampler", ValueType::Sampler),
            },
        };
        match kind {
            PinKind::Exact(ty) => match convert(val, ty) {
                Ok(val) => Ok(Some(val)),
                Err(why) => {
                    self.error(node, Some(name), why);
                    Err(())
                }
            },
            PinKind::Numeric if val.ty.components().is_some() => Ok(Some(val)),
            PinKind::Numeric => {
                self.error(
                    node,
                    Some(name),
                    format!("expects a number, got {:?}", val.ty),
                );
                Err(())
            }
        }
    }

    fn inputs(&mut self, node: &MaterialNode) -> Result<Vec<Option<Val>>, ()> {
        let pins = node.op.inputs();
        let mut out = Vec::with_capacity(pins.len());
        let mut failed = false;
        for pin in &pins {
            match self.input(node, pin) {
                Ok(v) => out.push(v),
                Err(()) => {
                    failed = true;
                    out.push(None);
                }
            }
        }
        if failed {
            Err(())
        } else {
            Ok(out)
        }
    }

    /// A node's output values, evaluated once. `None` after an error.
    fn outputs(&mut self, id: NodeId) -> Option<Vec<(String, Val)>> {
        if let Some(done) = self.done.get(&id) {
            return done.clone();
        }
        let node = self.nodes.get(&id).copied()?;
        if !self.visiting.insert(id) {
            self.error(id, None, "is part of a cycle");
            return None;
        }
        let result = self.evaluate(node).ok();
        self.visiting.remove(&id);
        self.done.insert(id, result.clone());
        result
    }

    fn single(val: Val) -> Vec<(String, Val)> {
        vec![("out".to_string(), val)]
    }

    fn evaluate(&mut self, node: &'a MaterialNode) -> Result<Vec<(String, Val)>, ()> {
        let id = node.id;
        let op = &node.op;
        match op {
            NodeOp::Constant { value } => {
                if value.is_empty() || value.len() > 4 || value.iter().any(|v| !v.is_finite()) {
                    self.error(id, None, "a constant has 1 to 4 finite numbers");
                    return Err(());
                }
                Ok(Self::single(Val::constant(value.clone()).ok_or(())?))
            }
            NodeOp::Color { value } => {
                if value.iter().any(|v| !v.is_finite()) {
                    self.error(id, None, "colour components must be finite");
                    return Err(());
                }
                Ok(Self::single(Val::constant(value.to_vec()).ok_or(())?))
            }
            NodeOp::Parameter { name } => {
                let Some(entry) = self.layout.entry(name) else {
                    self.error(id, None, format!("parameter {name} is not declared"));
                    return Err(());
                };
                let val = match (entry.slot, entry.ty) {
                    (ParamSlot::Row { row, component }, ty) => {
                        let n = ty.components().unwrap_or(1);
                        let mask = &"xyzw"[component as usize..(component + n) as usize];
                        let code = if n == 4 {
                            format!("u_mat.rows[{row}]")
                        } else {
                            format!("u_mat.rows[{row}].{mask}")
                        };
                        Val::code(code, ValueType::numeric(n).ok_or(())?)
                    }
                    (ParamSlot::Texture(i), _) => {
                        Val::code(format!("mat_tex_{i}"), ValueType::Texture2D)
                    }
                    (ParamSlot::Sampler(i), _) => {
                        Val::code(format!("mat_samp_{i}"), ValueType::Sampler)
                    }
                };
                Ok(Self::single(val))
            }
            NodeOp::TexCoord => Ok(Self::single(Val::code("s.uv", ValueType::Vec2))),
            NodeOp::TexCoord1 => Ok(Self::single(Val::code("s.uv1", ValueType::Vec2))),
            NodeOp::WorldPosition => {
                Ok(Self::single(Val::code("s.world_position", ValueType::Vec3)))
            }
            NodeOp::VertexNormal => Ok(Self::single(Val::code("s.normal", ValueType::Vec3))),
            NodeOp::ViewDirection => Ok(Self::single(Val::code("s.view_dir", ValueType::Vec3))),
            NodeOp::Time => Ok(Self::single(Val::code("s.time", ValueType::Float))),
            NodeOp::TextureSample => {
                let args = self.inputs(node)?;
                let [Some(texture), Some(sampler), Some(uv)] = [&args[0], &args[1], &args[2]]
                else {
                    return Err(());
                };
                let rhs = format!(
                    "textureSample({}, {}, {})",
                    texture.wgsl(),
                    sampler.wgsl(),
                    uv.wgsl()
                );
                let before = self.cse.len();
                let rgba = self.bind(id, rhs, ValueType::Vec4, 0);
                if self.cse.len() > before {
                    self.cost.texture_samples += 1;
                }
                let name = rgba.wgsl();
                Ok(vec![
                    ("rgba".into(), rgba),
                    (
                        "rgb".into(),
                        Val::code(format!("{name}.rgb"), ValueType::Vec3),
                    ),
                    ("r".into(), Val::code(format!("{name}.r"), ValueType::Float)),
                    ("g".into(), Val::code(format!("{name}.g"), ValueType::Float)),
                    ("b".into(), Val::code(format!("{name}.b"), ValueType::Float)),
                    ("a".into(), Val::code(format!("{name}.a"), ValueType::Float)),
                ])
            }
            NodeOp::Add
            | NodeOp::Subtract
            | NodeOp::Multiply
            | NodeOp::Divide
            | NodeOp::Min
            | NodeOp::Max
            | NodeOp::Power
            | NodeOp::Lerp
            | NodeOp::Clamp
            | NodeOp::Step
            | NodeOp::SmoothStep
            | NodeOp::Dot => self.math(node),
            NodeOp::Saturate
            | NodeOp::OneMinus
            | NodeOp::Abs
            | NodeOp::Floor
            | NodeOp::Fract
            | NodeOp::Sin
            | NodeOp::Cos
            | NodeOp::Sqrt
            | NodeOp::Normalize
            | NodeOp::Length => self.unary(node),
            NodeOp::Swizzle { mask } => {
                let args = self.inputs(node)?;
                let Some(x) = args[0].clone() else {
                    return Err(());
                };
                let rgba = mask.chars().all(|c| "rgba".contains(c));
                let xyzw = mask.chars().all(|c| "xyzw".contains(c));
                let n = x.n();
                let indices: Vec<usize> = mask
                    .chars()
                    .filter_map(|c| "xyzw".find(c).or_else(|| "rgba".find(c)))
                    .collect();
                if mask.is_empty()
                    || mask.len() > 4
                    || !(rgba || xyzw)
                    || indices.iter().any(|i| *i as u32 >= n)
                {
                    self.error(id, None, format!("swizzle {mask:?} does not fit a vec{n}"));
                    return Err(());
                }
                let ty = ValueType::numeric(indices.len() as u32).ok_or(())?;
                let val = match &x.expr {
                    Expr::Const(c) => {
                        Val::constant(indices.iter().map(|i| c[*i]).collect()).ok_or(())?
                    }
                    Expr::Code(code) if n == 1 => {
                        convert(Val::code(code.clone(), ValueType::Float), ty).map_err(|_| ())?
                    }
                    Expr::Code(code) => {
                        let mask: String = indices.iter().map(|i| &"xyzw"[*i..*i + 1]).collect();
                        Val::code(format!("{}.{mask}", paren(code)), ty)
                    }
                };
                Ok(Self::single(val))
            }
            NodeOp::Combine => {
                let args = self.inputs(node)?;
                if args[2].is_none() && args[3].is_some() {
                    self.error(id, Some("w"), "w needs z");
                    return Err(());
                }
                let parts: Vec<Val> = args.into_iter().flatten().collect();
                let ty = ValueType::numeric(parts.len() as u32).ok_or(())?;
                let refs: Vec<&Val> = parts.iter().collect();
                if let Some(c) = consts(&refs) {
                    return Ok(Self::single(
                        Val::constant(c.iter().map(|v| v[0]).collect()).ok_or(())?,
                    ));
                }
                let rhs = format!(
                    "{}({})",
                    ty.wgsl(),
                    parts.iter().map(Val::wgsl).collect::<Vec<_>>().join(", ")
                );
                Ok(Self::single(self.bind(id, rhs, ty, 0)))
            }
            NodeOp::TilingOffset => {
                let args = self.inputs(node)?;
                let [Some(uv), Some(tiling), Some(offset)] = [&args[0], &args[1], &args[2]] else {
                    return Err(());
                };
                let rhs = format!("{} * {} + {}", uv.wgsl(), tiling.wgsl(), offset.wgsl());
                Ok(Self::single(self.bind(id, rhs, ValueType::Vec2, 4)))
            }
            NodeOp::NormalMapUnpack { two_channel } => {
                let args = self.inputs(node)?;
                let [Some(texel), Some(strength)] = [&args[0], &args[1]] else {
                    return Err(());
                };
                let rhs = if *two_channel {
                    format!(
                        "mat_unpack_normal_rg({}.xy, {})",
                        paren(&texel.wgsl()),
                        strength.wgsl()
                    )
                } else {
                    format!("mat_unpack_normal({}, {})", texel.wgsl(), strength.wgsl())
                };
                Ok(Self::single(self.bind(id, rhs, ValueType::Vec3, 8)))
            }
            NodeOp::Fresnel => {
                let args = self.inputs(node)?;
                let [Some(exponent), Some(normal)] = [&args[0], &args[1]] else {
                    return Err(());
                };
                let rhs = format!(
                    "pow(1.0 - saturate(dot(normalize({}), s.view_dir)), {})",
                    normal.wgsl(),
                    exponent.wgsl()
                );
                Ok(Self::single(self.bind(id, rhs, ValueType::Float, 8)))
            }
            NodeOp::StaticSwitch { name } => {
                let Some(decl) = self.graph.static_switches.iter().find(|s| &s.name == name) else {
                    self.error(id, None, format!("static switch {name} is not declared"));
                    return Err(());
                };
                let on = self
                    .options
                    .switches
                    .get(name)
                    .copied()
                    .unwrap_or(decl.default);
                let pins = node.op.inputs();
                let pin = if on { &pins[0] } else { &pins[1] };
                let Some(val) = self.input(node, pin)? else {
                    return Err(());
                };
                Ok(Self::single(val))
            }
            NodeOp::Custom {
                include,
                function,
                inputs,
                output,
            } => {
                if !self.options.includes.contains_key(include) {
                    self.error(id, None, format!("include {include} is not loaded"));
                    return Err(());
                }
                let ident = !function.is_empty()
                    && function
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !function.starts_with(|c: char| c.is_ascii_digit());
                if !ident || output.components().is_none() {
                    self.error(
                        id,
                        None,
                        format!("{function:?} is not a WGSL function returning a number"),
                    );
                    return Err(());
                }
                self.includes.insert(include.clone());
                let mut args = Vec::new();
                let mut failed = false;
                for (name, ty) in inputs {
                    match self.input_named(id, name, PinKind::Exact(*ty), PinDefault::Required) {
                        Ok(Some(v)) => args.push(v.wgsl()),
                        _ => failed = true,
                    }
                }
                if failed {
                    return Err(());
                }
                let rhs = format!("{function}({})", args.join(", "));
                Ok(Self::single(self.bind(id, rhs, *output, 8)))
            }
            NodeOp::Output => {
                self.error(id, None, "the output node has no outputs");
                Err(())
            }
        }
    }

    fn unary(&mut self, node: &MaterialNode) -> Result<Vec<(String, Val)>, ()> {
        let args = self.inputs(node)?;
        let Some(x) = args[0].clone() else {
            return Err(());
        };
        let n = x.n();
        let ty = match node.op {
            NodeOp::Length => ValueType::Float,
            NodeOp::Normalize if n < 2 => {
                self.error(node.id, Some("x"), "normalize needs a vector");
                return Err(());
            }
            _ => x.ty,
        };
        let f: fn(f32) -> f32 = match node.op {
            NodeOp::Saturate => |v| v.clamp(0.0, 1.0),
            NodeOp::OneMinus => |v| 1.0 - v,
            NodeOp::Abs => f32::abs,
            NodeOp::Floor => f32::floor,
            NodeOp::Fract => |v| v - v.floor(),
            NodeOp::Sin => f32::sin,
            NodeOp::Cos => f32::cos,
            NodeOp::Sqrt => f32::sqrt,
            _ => |v| v,
        };
        if let Expr::Const(c) = &x.expr {
            let folded = match node.op {
                NodeOp::Length => vec![c.iter().map(|v| v * v).sum::<f32>().sqrt()],
                NodeOp::Normalize => {
                    let len = c.iter().map(|v| v * v).sum::<f32>().sqrt();
                    c.iter()
                        .map(|v| if len > 0.0 { v / len } else { 0.0 })
                        .collect()
                }
                _ => c.iter().map(|v| f(*v)).collect(),
            };
            if folded.iter().all(|v| v.is_finite()) {
                return Ok(Self::single(Val::constant(folded).ok_or(())?));
            }
        }
        let code = x.wgsl();
        let rhs = match node.op {
            NodeOp::Saturate => format!("saturate({code})"),
            NodeOp::OneMinus => format!("1.0 - {}", paren(&code)),
            NodeOp::Abs => format!("abs({code})"),
            NodeOp::Floor => format!("floor({code})"),
            NodeOp::Fract => format!("fract({code})"),
            NodeOp::Sin => format!("sin({code})"),
            NodeOp::Cos => format!("cos({code})"),
            NodeOp::Sqrt => format!("sqrt({code})"),
            NodeOp::Normalize => format!("normalize({code})"),
            _ => format!("length({code})"),
        };
        Ok(Self::single(self.bind(node.id, rhs, ty, n)))
    }

    fn math(&mut self, node: &MaterialNode) -> Result<Vec<(String, Val)>, ()> {
        let args: Vec<Val> = self.inputs(node)?.into_iter().flatten().collect();
        let refs: Vec<&Val> = args.iter().collect();
        let ty = match unify(&refs) {
            Ok(ty) => ty,
            Err(why) => {
                self.error(node.id, None, why);
                return Err(());
            }
        };
        let n = ty.components().unwrap_or(1);
        let out_ty = if node.op == NodeOp::Dot {
            ValueType::Float
        } else {
            ty
        };
        if let Some(c) = consts(&refs) {
            let folded = match node.op {
                NodeOp::Dot => {
                    let products = fold(&c, |x| x[0] * x[1]);
                    vec![products.iter().sum()]
                }
                NodeOp::Add => fold(&c, |x| x[0] + x[1]),
                NodeOp::Subtract => fold(&c, |x| x[0] - x[1]),
                NodeOp::Multiply => fold(&c, |x| x[0] * x[1]),
                NodeOp::Divide => fold(&c, |x| x[0] / x[1]),
                NodeOp::Min => fold(&c, |x| x[0].min(x[1])),
                NodeOp::Max => fold(&c, |x| x[0].max(x[1])),
                NodeOp::Power => fold(&c, |x| x[0].powf(x[1])),
                NodeOp::Lerp => fold(&c, |x| x[0] + (x[1] - x[0]) * x[2]),
                NodeOp::Clamp => fold(&c, |x| x[0].max(x[1]).min(x[2])),
                NodeOp::Step => fold(&c, |x| if x[1] < x[0] { 0.0 } else { 1.0 }),
                _ => fold(&c, |x| {
                    let t = ((x[2] - x[0]) / (x[1] - x[0])).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                }),
            };
            if folded.iter().all(|v| v.is_finite()) {
                return Ok(Self::single(Val::constant(folded).ok_or(())?));
            }
        }
        // Builtins need matching types, so scalars are splatted explicitly.
        let mut code = Vec::new();
        for arg in args {
            match convert(arg, ty) {
                Ok(v) => code.push(v.wgsl()),
                Err(why) => {
                    self.error(node.id, None, why);
                    return Err(());
                }
            }
        }
        let rhs = match node.op {
            NodeOp::Add => format!("{} + {}", paren(&code[0]), paren(&code[1])),
            NodeOp::Subtract => format!("{} - {}", paren(&code[0]), paren(&code[1])),
            NodeOp::Multiply => format!("{} * {}", paren(&code[0]), paren(&code[1])),
            NodeOp::Divide => format!("{} / {}", paren(&code[0]), paren(&code[1])),
            NodeOp::Min => format!("min({}, {})", code[0], code[1]),
            NodeOp::Max => format!("max({}, {})", code[0], code[1]),
            NodeOp::Power => format!("pow({}, {})", code[0], code[1]),
            NodeOp::Dot => format!("dot({}, {})", code[0], code[1]),
            NodeOp::Lerp => format!("mix({}, {}, {})", code[0], code[1], code[2]),
            NodeOp::Clamp => format!("clamp({}, {}, {})", code[0], code[1], code[2]),
            NodeOp::Step => format!("step({}, {})", code[0], code[1]),
            _ => format!("smoothstep({}, {}, {})", code[0], code[1], code[2]),
        };
        let alu = n * if node.op == NodeOp::SmoothStep { 4 } else { 1 };
        Ok(Self::single(self.bind(node.id, rhs, out_ty, alu)))
    }
}

/// Which surface outputs a domain reads.
fn domain_reads(domain: MaterialDomain, pin: &str) -> bool {
    match pin {
        "opacity" => domain == MaterialDomain::Translucent,
        "opacity_mask" | "alpha_cutoff" => domain == MaterialDomain::Masked,
        "occlusion" => domain != MaterialDomain::Translucent,
        _ => true,
    }
}

/// Checks the graph's structure: ids, edges, outputs, parameters, switches.
fn check_structure(graph: &MaterialGraph, diagnostics: &mut Vec<ShaderDiagnostic>) {
    if !graph.domain.is_built() {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "the {} domain is not built in v1 (surface, masked and translucent are)",
            graph.domain.name()
        )));
    }
    if graph.shading_model != ShadingModelId::STANDARD {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "shading model {} is not registered; v1 has only the standard model (0)",
            graph.shading_model.0
        )));
    }
    let mut ids = HashSet::new();
    for node in &graph.nodes {
        if !ids.insert(node.id) {
            diagnostics.push(ShaderDiagnostic::at(node.id, None, "duplicate node id"));
        }
    }
    let outputs = graph
        .nodes
        .iter()
        .filter(|n| n.op == NodeOp::Output)
        .count();
    if outputs != 1 {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "a graph needs exactly one output node, found {outputs}"
        )));
    }
    let mut targets = HashSet::new();
    for edge in &graph.edges {
        let from = graph.node(edge.from.node);
        let to = graph.node(edge.to.node);
        match from {
            None => diagnostics.push(ShaderDiagnostic::at(
                edge.from.node,
                Some(&edge.from.pin),
                "edge from a node that does not exist",
            )),
            Some(node) if !node.op.output_names().contains(&edge.from.pin.as_str()) => diagnostics
                .push(ShaderDiagnostic::at(
                    node.id,
                    Some(&edge.from.pin),
                    format!("{} has no output {}", node.op.kind(), edge.from.pin),
                )),
            _ => {}
        }
        match to {
            None => diagnostics.push(ShaderDiagnostic::at(
                edge.to.node,
                Some(&edge.to.pin),
                "edge into a node that does not exist",
            )),
            Some(node) => {
                let custom_pin = match &node.op {
                    NodeOp::Custom { inputs, .. } => inputs.iter().any(|(n, _)| *n == edge.to.pin),
                    _ => false,
                };
                if !custom_pin && !node.op.inputs().iter().any(|p| p.name == edge.to.pin) {
                    diagnostics.push(ShaderDiagnostic::at(
                        node.id,
                        Some(&edge.to.pin),
                        format!("{} has no input {}", node.op.kind(), edge.to.pin),
                    ));
                }
            }
        }
        if !targets.insert(&edge.to) {
            diagnostics.push(ShaderDiagnostic::at(
                edge.to.node,
                Some(&edge.to.pin),
                "input has more than one edge",
            ));
        }
    }
    let mut switches = HashSet::new();
    for switch in &graph.static_switches {
        if !switches.insert(&switch.name) {
            diagnostics.push(ShaderDiagnostic::error(format!(
                "static switch {} is declared twice",
                switch.name
            )));
        }
    }
    for decl in &graph.parameters {
        if !decl.default.fits(decl.ty) {
            diagnostics.push(ShaderDiagnostic::error(format!(
                "parameter {} has a default that is not a {:?}",
                decl.name, decl.ty
            )));
        }
    }
}

/// Compiles one permutation of `graph`.
pub fn compile(
    graph: &MaterialGraph,
    options: &CompileOptions,
) -> Result<CompiledGraph, Vec<ShaderDiagnostic>> {
    let mut diagnostics = Vec::new();
    check_structure(graph, &mut diagnostics);
    let layout = match ParameterLayout::new(&graph.parameters) {
        Ok(layout) => layout,
        Err(err) => {
            diagnostics.push(ShaderDiagnostic::error(err.to_string()));
            ParameterLayout::default()
        }
    };
    if diagnostics.iter().any(ShaderDiagnostic::is_error) {
        return Err(diagnostics);
    }
    let Some(output_id) = graph.output() else {
        return Err(diagnostics);
    };
    let mut emitter = Emitter {
        graph,
        options,
        layout: &layout,
        nodes: graph.nodes.iter().map(|n| (n.id, n)).collect(),
        incoming: graph
            .edges
            .iter()
            .map(|e| {
                (
                    (e.to.node, e.to.pin.as_str()),
                    (e.from.node, e.from.pin.as_str()),
                )
            })
            .collect(),
        done: HashMap::new(),
        visiting: HashSet::new(),
        cse: HashMap::new(),
        lines: Vec::new(),
        names: HashSet::new(),
        diagnostics,
        cost: ShaderCost::default(),
        includes: BTreeSet::new(),
    };
    let output = emitter.nodes[&output_id];
    let mut assigns = Vec::new();
    let mut warnings = Vec::new();
    for pin in crate::graph::SURFACE_OUTPUTS {
        let connected = emitter.incoming.contains_key(&(output_id, pin.name));
        if !domain_reads(graph.domain, pin.name) {
            if connected {
                warnings.push(ShaderDiagnostic {
                    severity: Severity::Warning,
                    ..ShaderDiagnostic::at(
                        output_id,
                        Some(pin.name),
                        format!(
                            "the {} domain does not use {}",
                            graph.domain.name(),
                            pin.name
                        ),
                    )
                });
            }
            continue;
        }
        if let Ok(Some(val)) = emitter.input(output, &pin) {
            assigns.push((pin.name, val.wgsl(), connected));
        }
    }
    let Emitter {
        lines,
        mut diagnostics,
        cost,
        includes: used_includes,
        ..
    } = emitter;
    if graph.domain.is_deferred() {
        if let Some(limits) = options.limits {
            if cost.texture_samples > limits.texture_samples {
                diagnostics.push(ShaderDiagnostic::error(format!(
                    "{} texture samples is over the limit of {} (mat.cost_samples_max)",
                    cost.texture_samples, limits.texture_samples
                )));
            }
            if cost.alu > limits.alu {
                diagnostics.push(ShaderDiagnostic::error(format!(
                    "about {} ALU operations is over the limit of {} (mat.cost_alu_max)",
                    cost.alu, limits.alu
                )));
            }
        }
    }
    if diagnostics.iter().any(ShaderDiagnostic::is_error) {
        diagnostics.sort();
        diagnostics.dedup();
        return Err(diagnostics);
    }
    let uses_normal = assigns
        .iter()
        .any(|(pin, _, connected)| *pin == "normal" && *connected);

    // Assemble the module, recording where each line came from.
    let mut module = Module::default();
    module.push_text(
        &format!(
            "// Generated by euc_materials from a {} material graph. Do not edit.\n",
            graph.domain.name()
        ),
        LineOrigin::Generated,
    );
    module.push_text(VIEW_WGSL, LineOrigin::Generated);
    module.push_text(SCENE_WGSL, LineOrigin::Generated);
    module.push_text(MATERIAL_TEMPLATE_WGSL, LineOrigin::Generated);
    let mut decls = String::new();
    let _ = writeln!(
        decls,
        "\nstruct MaterialParams {{\n    header: vec4<u32>,\n    rows: array<vec4<f32>, {}>,\n}};",
        layout.rows.max(1)
    );
    let _ = writeln!(
        decls,
        "@group(3) @binding(0) var<uniform> u_mat: MaterialParams;"
    );
    let _ = writeln!(decls, "@group(3) @binding(1) var mat_sampler: sampler;");
    for i in 0..layout.textures {
        let _ = writeln!(
            decls,
            "@group(3) @binding({}) var mat_tex_{i}: texture_2d<f32>;",
            2 + i
        );
    }
    for i in 0..layout.samplers {
        let _ = writeln!(
            decls,
            "@group(3) @binding({}) var mat_samp_{i}: sampler;",
            2 + layout.textures + i
        );
    }
    module.push_text(&decls, LineOrigin::Generated);
    for name in &used_includes {
        let source = &options.includes[name];
        module.push_line(&format!("// include {name}"), LineOrigin::Generated);
        for (i, line) in source.lines().enumerate() {
            module.push_line(
                line,
                LineOrigin::Include {
                    name: name.clone(),
                    line: i as u32 + 1,
                },
            );
        }
    }
    module.push_line("", LineOrigin::Generated);
    module.push_line(
        "fn evaluate_material(s: SurfaceContext) -> MaterialOutput {",
        LineOrigin::Generated,
    );
    for (line, node) in &lines {
        module.push_line(line, node.map_or(LineOrigin::Generated, LineOrigin::Node));
    }
    module.push_line("    var out: MaterialOutput;", LineOrigin::Generated);
    for pin in crate::graph::SURFACE_OUTPUTS {
        let value = assigns
            .iter()
            .find(|(name, _, _)| *name == pin.name)
            .map(|(_, code, _)| code.clone())
            .or_else(|| match pin.default {
                PinDefault::Value(v) => Some(literal(v)),
                _ => None,
            })
            .unwrap_or_else(|| "0.0f".into());
        let origin = if assigns
            .iter()
            .any(|(name, _, connected)| *name == pin.name && *connected)
        {
            LineOrigin::Node(output_id)
        } else {
            LineOrigin::Generated
        };
        module.push_line(&format!("    out.{} = {value};", pin.name), origin);
    }
    module.push_line("    return out;\n}", LineOrigin::Generated);
    module.push_text(
        &fragment_entry(graph.domain, uses_normal),
        LineOrigin::Generated,
    );

    let wgsl = module.text;
    Ok(CompiledGraph {
        hash: ContentHash::of(wgsl.as_bytes()),
        wgsl,
        domain: graph.domain,
        layout,
        cost,
        source_map: SourceMap {
            lines: module.lines,
        },
        uses_normal,
        switches: graph
            .static_switches
            .iter()
            .map(|s| {
                let on = options.switches.get(&s.name).copied().unwrap_or(s.default);
                (s.name.clone(), on)
            })
            .collect(),
        warnings,
    })
}

fn fragment_entry(domain: MaterialDomain, uses_normal: bool) -> String {
    let normal = if uses_normal {
        "    let n = mat_perturb_normal(s.normal, s.world_position, s.uv, in.tangent, front, m.normal);"
    } else {
        "    let n = s.normal;"
    };
    match domain {
        MaterialDomain::Translucent => format!(
            "\n@fragment\nfn {FS_FORWARD}(in: MatVsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {{\n    let s = mat_surface(in, front);\n    let m = evaluate_material(s);\n    let a = clamp(m.opacity, 0.0, 1.0);\n    return vec4<f32>(m.base_color * a + m.emissive, a);\n}}\n"
        ),
        _ => {
            let cut = if domain == MaterialDomain::Masked {
                "    if (m.opacity_mask < m.alpha_cutoff) {\n        discard;\n    }\n"
            } else {
                ""
            };
            let mut entry = format!(
                "\n@fragment\nfn {FS_GBUFFER}(in: MatVsOut, @builtin(front_facing) front: bool) -> MatGBufferOut {{\n    let s = mat_surface(in, front);\n    let m = evaluate_material(s);\n{normal}\n{cut}    return mat_gbuffer(in, m, n);\n}}\n"
            );
            if domain == MaterialDomain::Masked {
                entry.push_str(&format!(
                    "\n@fragment\nfn {FS_SHADOW}(in: MatVsOut, @builtin(front_facing) front: bool) {{\n    let s = mat_surface(in, front);\n    let m = evaluate_material(s);\n{cut}}}\n"
                ));
            }
            entry
        }
    }
}

#[derive(Default)]
struct Module {
    text: String,
    lines: Vec<LineOrigin>,
}

impl Module {
    fn push_line(&mut self, line: &str, origin: LineOrigin) {
        for part in line.split('\n') {
            self.text.push_str(part);
            self.text.push('\n');
            self.lines.push(origin.clone());
        }
    }

    fn push_text(&mut self, text: &str, origin: LineOrigin) {
        for line in text.lines() {
            self.push_line(line, origin.clone());
        }
    }
}

/// Every combination of `graph`'s static switches, in a fixed order.
pub fn switch_permutations(graph: &MaterialGraph) -> Vec<BTreeMap<String, bool>> {
    let names: Vec<&str> = graph
        .static_switches
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    let count = 1usize << names.len().min(16);
    (0..count)
        .map(|bits| {
            names
                .iter()
                .enumerate()
                .map(|(i, name)| (name.to_string(), bits & (1 << i) != 0))
                .collect()
        })
        .collect()
}

/// Compiles every static permutation and gathers all diagnostics, errors first.
pub fn validate(graph: &MaterialGraph, includes: &ShaderIncludes) -> Vec<ShaderDiagnostic> {
    let mut all = Vec::new();
    let permutations = if graph.static_switches.len() > 8 {
        all.push(ShaderDiagnostic::error(format!(
            "{} static switches is more than 8",
            graph.static_switches.len()
        )));
        vec![BTreeMap::new()]
    } else {
        switch_permutations(graph)
    };
    for switches in permutations {
        let options = CompileOptions {
            switches,
            includes: includes.clone(),
            limits: None,
        };
        match compile(graph, &options) {
            Ok(compiled) => all.extend(compiled.warnings),
            Err(diagnostics) => all.extend(diagnostics),
        }
    }
    all.sort();
    all.dedup();
    all
}

impl MaterialGraph {
    /// Type-checks every permutation. Empty means the graph compiles.
    pub fn validate(&self, includes: &ShaderIncludes) -> Vec<ShaderDiagnostic> {
        validate(self, includes)
    }

    /// Compiles one permutation.
    pub fn compile(&self, options: &CompileOptions) -> Result<CompiledGraph, crate::MaterialError> {
        compile(self, options).map_err(crate::MaterialError::from_diagnostics)
    }
}

/// The parameter type a value type carries, for agents building graphs.
pub fn param_value_type(ty: ParamType) -> ValueType {
    match ty {
        ParamType::Float => ValueType::Float,
        ParamType::Vec2 => ValueType::Vec2,
        ParamType::Vec3 => ValueType::Vec3,
        ParamType::Vec4 | ParamType::Color => ValueType::Vec4,
        ParamType::Texture2D => ValueType::Texture2D,
        ParamType::Sampler => ValueType::Sampler,
    }
}
