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
//!
//! One walk builds both variants of a module ([`ShaderVariant`], MAT-03). The raster variant
//! samples textures with implicit derivatives. The resolve variant samples with
//! `textureSampleGrad`, its gradients carried through the graph by the chain rule from the
//! surface's analytic one-pixel differences; a uv that changes through a node whose derivative
//! is not derived (a dependent read, custom code) samples with zero gradients and a warning.
//! Everything else, `evaluate_material` included, is the same text in both. Terrain modules
//! (MAT-10) sample the same way: a terrain stage calls `evaluate_material` once per blended
//! layer, inside a loop, where implicit derivatives are not allowed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use euc_renderer::card_capture::CARD_CAPTURE_WGSL;
use euc_renderer::shaders::{
    FORWARD_FOG_WGSL, FORWARD_LIGHT_WGSL, FORWARD_VOLUME_WGSL, SCENE_WGSL, TRANSLUCENT_WGSL,
    VIEW_WGSL, VIS_FETCH_WGSL, VIS_RESOLVE_WGSL,
};
use euc_renderer::{GBUFFER_MODEL_WGSL, PARAM_NO_PUDDLES};
use euc_renderer_vt::{VT_FEEDBACK_WGSL, VT_RESIDENCY_WGSL, VT_WGSL};
use euc_rhi::ContentHash;

use crate::foliage::{FS_FOLIAGE, FS_FOLIAGE_DEPTH};
use crate::graph::{
    InputPin, MaterialDomain, MaterialGraph, MaterialNode, NodeId, NodeOp, PinDefault, PinKind,
    ShadingModelId, ValueType,
};
use crate::material::ParticleLighting;
use crate::params::{ParamSlot, ParamType, ParameterLayout};
use crate::shader::{
    DECAL_TEMPLATE_WGSL, FOLIAGE_TEMPLATE_WGSL, FORWARD_WGSL, MATERIAL_CARD_WGSL,
    MATERIAL_COMMON_WGSL, MATERIAL_FORWARD_WGSL, MATERIAL_GBUFFER_WGSL, MATERIAL_RASTER_WGSL,
    MATERIAL_RESOLVE_WGSL, PARTICLE_PIXEL_VARYING_WGSL, PARTICLE_TEMPLATE_WGSL,
    PARTICLE_VARYING_WGSL, POST_TEMPLATE_WGSL, TERRAIN_TEMPLATE_WGSL, UI_TEMPLATE_WGSL,
    VOLUME_TEMPLATE_WGSL,
};

/// The view prelude of a UI module: the renderer's `ViewUniforms` with `u_view` a private
/// variable instead of group 0's uniform, which a UI pipeline gives to the UI's globals.
fn ui_view_wgsl() -> String {
    let binding = "@group(0) @binding(0) var<uniform> u_view: ViewUniforms;";
    debug_assert!(VIEW_WGSL.contains(binding));
    VIEW_WGSL.replace(binding, "var<private> u_view: ViewUniforms;")
}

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

/// Which module a graph compiles to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShaderVariant {
    /// Vertex entries and the fragment entries of the domain: drawn from the scene's draws.
    #[default]
    Raster,
    /// The visibility-buffer resolve: [`VS_TILE`] over a bin's tiles and [`FS_RESOLVE`], which
    /// rebuilds the surface from `vis.ids` and writes the G-buffer. Surface domain only.
    Resolve,
    /// Lighting's surface-card capture (LGT-43): [`VS_CARD`] draws the mesh along a card and
    /// [`FS_CARD`] writes the graph's outputs as the card's attributes
    /// ([`euc_renderer::card_capture`]). Surface and Masked domains only.
    CardCapture,
}

/// What to compile a graph for.
#[derive(Clone, Debug, Default)]
pub struct CompileOptions {
    /// Static switch values; a missing switch takes its default.
    pub switches: BTreeMap<String, bool>,
    pub includes: ShaderIncludes,
    /// Checked for deferred domains when set.
    pub limits: Option<CostLimits>,
    pub variant: ShaderVariant,
    /// The registered shading models a graph may name besides the standard one
    /// ([`crate::ShadingModelRegistry::ids`]).
    pub shading_models: BTreeSet<ShadingModelId>,
    /// The `vt_residency` debug variant (REND-45): each virtual texture sample also writes its
    /// residency class into the feedback buffer's residency words. Only a graph with a virtual
    /// texture parameter changes; every other module's text, and hash, is the same either way.
    pub vt_residency: bool,
    /// The material's [`crate::ParticleOptions::lighting`]. A Particle graph compiled for
    /// `LitPerPixel` reads the `normal` output and gains [`FS_PARTICLE_LIT`] (VFX-17); every
    /// other value gives the same text, and hash, and other domains ignore it.
    pub particle_lighting: ParticleLighting,
}

impl CompileOptions {
    /// Whether a graph of `domain` compiles with the per-pixel lit particle entry.
    fn pixel_lit(&self, domain: MaterialDomain) -> bool {
        domain == MaterialDomain::Particle
            && self.particle_lighting == ParticleLighting::LitPerPixel
    }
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
    /// A Particle module compiled for `ParticleLighting::LitPerPixel`: it holds
    /// [`FS_PARTICLE_LIT`] beside [`FS_PARTICLE`].
    pub pixel_lit: bool,
    /// The switch values this permutation was built with.
    pub switches: BTreeMap<String, bool>,
    pub warnings: Vec<ShaderDiagnostic>,
    pub variant: ShaderVariant,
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
/// The resolve variant's vertex entry: corner `vertex_index` of tile `instance_index`.
pub const VS_TILE: &str = "vs_material_tile";
/// The resolve variant's fragment entry: the G-buffer from the visibility buffer.
pub const FS_RESOLVE: &str = "fs_material_resolve";
/// The card-capture variant's entries (LGT-43).
pub const VS_CARD: &str = "vs_material_card";
pub const FS_CARD: &str = "fs_material_card";
/// The decal domain's entries (MAT-07): the inside faces of each decal's box, and the fragment
/// that writes the material's channels over the G-buffer.
pub const VS_DECAL: &str = "vs_material_decal";
pub const FS_DECAL: &str = "fs_material_decal";
/// The particle domain's fragment entry (MAT-07); the caller's stage supplies the vertex entry.
pub const FS_PARTICLE: &str = "fs_material_particle";
/// A `ParticleLighting::LitPerPixel` module's second fragment entry (VFX-17): it takes
/// `ParticlePixelVarying` from a stage's pixel part and lights the pixel along the graph's
/// normal.
pub const FS_PARTICLE_LIT: &str = "fs_material_particle_lit";
/// The post-process domain's entries (MAT-17): one triangle over the target, and the fragment
/// that blends the material over the scene.
pub const VS_POST: &str = "vs_material_post";
pub const FS_POST: &str = "fs_material_post";
/// The UI domain's entries (MAT-18): a quad from the UI's instance, and its pixels.
pub const VS_UI: &str = "vs_material_ui";
pub const FS_UI: &str = "fs_material_ui";

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Const(Vec<f32>),
    Code(String),
}

/// A value's one-pixel differences along screen x and y, in the resolve variant.
#[derive(Clone, Debug, PartialEq)]
enum Deriv {
    Zero,
    Known {
        dx: Val,
        dy: Val,
    },
    /// It changes through this node, whose derivative is not derived.
    Unknown(NodeId),
}

impl Deriv {
    fn convert(self, to: ValueType) -> Self {
        match self {
            Deriv::Known { dx, dy } => match (convert(dx, to), convert(dy, to)) {
                (Ok(dx), Ok(dy)) => Deriv::Known { dx, dy },
                _ => Deriv::Zero,
            },
            other => other,
        }
    }

    fn axis(&self, y: bool) -> Option<String> {
        match self {
            Deriv::Known { dx, dy } => Some(if y { dy.wgsl() } else { dx.wgsl() }),
            _ => None,
        }
    }
}

/// The one-pixel differences of a terrain layer's `uv`, which its stage supplies.
fn layer_uv_deriv() -> Deriv {
    Deriv::Known {
        dx: Val::code("layer.uv_dx", ValueType::Vec2),
        dy: Val::code("layer.uv_dy", ValueType::Vec2),
    }
}

fn surface_deriv(name: &str) -> Option<Deriv> {
    let (field, ty) = match name {
        "uv" => ("uv", ValueType::Vec2),
        "uv1" => ("uv1", ValueType::Vec2),
        "world_position" => ("world", ValueType::Vec3),
        _ => return None,
    };
    Some(Deriv::Known {
        dx: Val::code(format!("s.{field}_dx"), ty),
        dy: Val::code(format!("s.{field}_dy"), ty),
    })
}

/// Zero, or `v` splatted, of a numeric type.
fn splat(ty: ValueType, v: &str) -> String {
    match ty.components() {
        Some(1) | None => v.to_string(),
        Some(n) => format!("vec{n}<f32>({v})"),
    }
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
    /// Derivatives by node output, and their own reuse table and names, so the value lines of
    /// both variants stay the same.
    derivs: HashMap<(NodeId, String), Deriv>,
    deriv_cse: HashMap<String, String>,
    deriv_names: HashSet<String>,
    warnings: Vec<ShaderDiagnostic>,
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
                PinDefault::LayerUv => Val::code("layer.uv", ValueType::Vec2),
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
                    (ParamSlot::VirtualTexture(i), _) => {
                        Val::code(format!("{i}"), ValueType::VirtualTexture)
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
            NodeOp::VertexColor => {
                if !matches!(
                    self.graph.domain,
                    MaterialDomain::Particle | MaterialDomain::Ui | MaterialDomain::Foliage
                ) {
                    // White, so it folds away outside particles, UI and foliage.
                    return Ok(vec![
                        ("rgba".into(), Val::constant(vec![1.0; 4]).ok_or(())?),
                        ("rgb".into(), Val::constant(vec![1.0; 3]).ok_or(())?),
                        ("a".into(), Val::constant(vec![1.0]).ok_or(())?),
                    ]);
                }
                Ok(vec![
                    ("rgba".into(), Val::code("s.color", ValueType::Vec4)),
                    ("rgb".into(), Val::code("s.color.rgb", ValueType::Vec3)),
                    ("a".into(), Val::code("s.color.a", ValueType::Float)),
                ])
            }
            NodeOp::ParticleData => {
                if self.graph.domain != MaterialDomain::Particle {
                    self.error(
                        id,
                        None,
                        "material.particle_data is only in the particle domain",
                    );
                    return Err(());
                }
                Ok(vec![
                    ("age".into(), Val::code("s.particle.x", ValueType::Float)),
                    ("random".into(), Val::code("s.particle.y", ValueType::Float)),
                    (
                        "frame_blend".into(),
                        Val::code("s.particle.z", ValueType::Float),
                    ),
                    (
                        "frame_size".into(),
                        Val::code("s.frame_size", ValueType::Vec2),
                    ),
                ])
            }
            NodeOp::TerrainLayer => {
                self.terrain_only(id, "material.terrain_layer")?;
                Ok(vec![
                    ("color".into(), Val::code("layer.color", ValueType::Vec3)),
                    (
                        "roughness".into(),
                        Val::code("layer.roughness", ValueType::Float),
                    ),
                    ("uv".into(), Val::code("layer.uv", ValueType::Vec2)),
                    ("weight".into(), Val::code("layer.weight", ValueType::Float)),
                ])
            }
            NodeOp::SceneDepth => {
                self.post_only(id, "material.scene_depth")?;
                let args = self.inputs(node)?;
                let Some(uv) = &args[0] else {
                    return Err(());
                };
                let before = self.cse.len();
                let raw = self.bind(
                    id,
                    format!("mat_post_raw_depth({})", uv.wgsl()),
                    ValueType::Float,
                    0,
                );
                if self.cse.len() > before {
                    self.cost.texture_samples += 1;
                }
                let linear = self.bind(
                    id,
                    format!("mat_post_view_depth({}, {})", uv.wgsl(), raw.wgsl()),
                    ValueType::Float,
                    8,
                );
                Ok(vec![("linear".into(), linear), ("raw".into(), raw)])
            }
            NodeOp::Screen => {
                self.post_only(id, "material.screen")?;
                Ok(vec![
                    ("size".into(), Val::code("mat_post_size()", ValueType::Vec2)),
                    (
                        "texel".into(),
                        Val::code("(1.0 / mat_post_size())", ValueType::Vec2),
                    ),
                ])
            }
            NodeOp::VirtualTextureSample => {
                if !vt_domain(self.graph.domain) {
                    self.error(
                        id,
                        None,
                        "material.virtual_texture_sample is only in the surface, masked and translucent domains",
                    );
                    return Err(());
                }
                let args = self.inputs(node)?;
                let [Some(texture), Some(uv)] = [&args[0], &args[1]] else {
                    return Err(());
                };
                // A virtual texture samples two mips at explicit levels: the gradients are
                // the uv's own in the raster variant, the chain rule's in the resolve.
                let (gx, gy) = if self.explicit_gradients() {
                    self.sample_gradients(node)
                } else {
                    (
                        format!("dpdx({})", uv.wgsl()),
                        format!("dpdy({})", uv.wgsl()),
                    )
                };
                let rhs = format!(
                    "mat_vt_sample_{}({}, {gx}, {gy})",
                    texture.wgsl(),
                    uv.wgsl()
                );
                let before = self.cse.len();
                let rgba = self.bind(id, rhs, ValueType::Vec4, 8);
                if self.cse.len() > before {
                    // Two bilinear mips, each through a page table read.
                    self.cost.texture_samples += 2;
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
            NodeOp::TextureSample | NodeOp::TerrainLayerTexture { .. } | NodeOp::SceneColor => {
                let rhs = if let NodeOp::SceneColor = op {
                    self.post_only(id, "material.scene_color")?;
                    let args = self.inputs(node)?;
                    let Some(uv) = &args[0] else {
                        return Err(());
                    };
                    format!(
                        "textureSampleLevel(post_color, post_sampler, {}, 0.0)",
                        uv.wgsl()
                    )
                } else if let NodeOp::TerrainLayerTexture { map } = op {
                    self.terrain_only(id, "material.terrain_layer_texture")?;
                    let args = self.inputs(node)?;
                    let Some(uv) = &args[0] else {
                        return Err(());
                    };
                    let (gx, gy) = self.sample_gradients(node);
                    format!(
                        "terrain_layer_texel({}u, layer.index, {}, {gx}, {gy})",
                        map.index(),
                        uv.wgsl()
                    )
                } else {
                    let args = self.inputs(node)?;
                    let [Some(texture), Some(sampler), Some(uv)] = [&args[0], &args[1], &args[2]]
                    else {
                        return Err(());
                    };
                    if self.graph.domain == MaterialDomain::Volume {
                        // A compute stage has no screen: the finest level.
                        format!(
                            "textureSampleLevel({}, {}, {}, 0.0)",
                            texture.wgsl(),
                            sampler.wgsl(),
                            uv.wgsl()
                        )
                    } else if self.explicit_gradients() {
                        let (gx, gy) = self.sample_gradients(node);
                        format!(
                            "textureSampleGrad({}, {}, {}, {gx}, {gy})",
                            texture.wgsl(),
                            sampler.wgsl(),
                            uv.wgsl()
                        )
                    } else {
                        format!(
                            "textureSample({}, {}, {})",
                            texture.wgsl(),
                            sampler.wgsl(),
                            uv.wgsl()
                        )
                    }
                };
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

    /// Reports a terrain node outside the Terrain domain.
    fn terrain_only(&mut self, id: NodeId, kind: &str) -> Result<(), ()> {
        if self.graph.domain == MaterialDomain::Terrain {
            return Ok(());
        }
        self.error(id, None, format!("{kind} is only in the terrain domain"));
        Err(())
    }

    /// Reports a post node outside the PostProcess domain.
    fn post_only(&mut self, id: NodeId, kind: &str) -> Result<(), ()> {
        if self.graph.domain == MaterialDomain::PostProcess {
            return Ok(());
        }
        self.error(
            id,
            None,
            format!("{kind} is only in the post-process domain"),
        );
        Err(())
    }

    // ---------- Derivatives (resolve variant and terrain domain) ----------

    /// Samples take explicit gradients: the resolve variant has no screen derivatives, and a
    /// terrain module is evaluated inside its stage's loop over layers.
    fn explicit_gradients(&self) -> bool {
        self.options.variant == ShaderVariant::Resolve
            || self.graph.domain == MaterialDomain::Terrain
    }

    /// The gradients an explicit sample of `node` passes to `textureSampleGrad`: its uv's
    /// derivative, or zero with a warning when the uv changes through a node whose derivative
    /// is not derived.
    fn sample_gradients(&mut self, node: &'a MaterialNode) -> (String, String) {
        let pins = node.op.inputs();
        let Some(pin) = pins.iter().find(|pin| pin.name == "uv").copied() else {
            let zero = splat(ValueType::Vec2, "0.0");
            return (zero.clone(), zero);
        };
        let (what, who) = if self.graph.domain == MaterialDomain::Terrain {
            ("terrain layer", "the terrain stage")
        } else {
            ("visibility-buffer resolve", "the resolve")
        };
        let zero = splat(ValueType::Vec2, "0.0");
        match self.pin_deriv(node, &pin) {
            Deriv::Known { dx, dy } => (dx.wgsl(), dy.wgsl()),
            Deriv::Zero => (zero.clone(), zero),
            Deriv::Unknown(blocking) => {
                let op = self.nodes.get(&blocking).map_or("unknown", |n| n.op.kind());
                self.warnings.push(ShaderDiagnostic {
                    severity: Severity::Warning,
                    ..ShaderDiagnostic::at(
                        node.id,
                        Some(pin.name),
                        format!(
                            "{what}: this sample's uv changes through node {} ({op}), whose screen derivative is not derived; {who} samples it with zero gradients (the finest mip)",
                            blocking.0
                        ),
                    )
                });
                (zero.clone(), zero)
            }
        }
    }

    /// The derivative of the value on one input pin, converted as the value path converts it.
    fn pin_deriv(&mut self, node: &MaterialNode, pin: &InputPin) -> Deriv {
        let raw = match self.incoming.get(&(node.id, pin.name)).copied() {
            Some((from, from_pin)) => self.deriv(from, from_pin),
            None => match pin.default {
                PinDefault::Surface(name) => surface_deriv(name).unwrap_or(Deriv::Unknown(node.id)),
                PinDefault::LayerUv => layer_uv_deriv(),
                _ => Deriv::Zero,
            },
        };
        match pin.kind {
            PinKind::Exact(ty) => raw.convert(ty),
            PinKind::Numeric => raw,
        }
    }

    /// One input's value and derivative; `None` for an absent optional pin.
    fn arg(&mut self, node: &'a MaterialNode, pin: &InputPin) -> Result<Option<(Val, Deriv)>, ()> {
        let Some(val) = self.input(node, pin)? else {
            return Ok(None);
        };
        let deriv = self.pin_deriv(node, pin);
        Ok(Some((val, deriv)))
    }

    /// Binds a derivative as `n<id>_dx` or `n<id>_dy`, with its own reuse table; plain names
    /// are used as they are.
    fn bind_deriv(&mut self, node: NodeId, axis: &str, rhs: String, ty: ValueType) -> Val {
        if paren(&rhs) == rhs {
            return Val::code(rhs, ty);
        }
        if let Some(name) = self.deriv_cse.get(&rhs) {
            return Val::code(name.clone(), ty);
        }
        let mut name = format!("n{}_{axis}", node.0);
        let mut k = 1;
        while self.deriv_names.contains(&name) {
            name = format!("n{}_{axis}_{k}", node.0);
            k += 1;
        }
        self.deriv_names.insert(name.clone());
        self.lines
            .push((format!("    let {name} = {rhs};"), Some(node)));
        self.deriv_cse.insert(rhs, name.clone());
        Val::code(name, ty)
    }

    /// The derivative of output `pin` of node `id`, derived once.
    fn deriv(&mut self, id: NodeId, pin: &str) -> Deriv {
        let key = (id, pin.to_string());
        if let Some(done) = self.derivs.get(&key) {
            return done.clone();
        }
        let result = self.derive(id, pin).unwrap_or(Deriv::Unknown(id));
        self.derivs.insert(key, result.clone());
        result
    }

    fn derive(&mut self, id: NodeId, pin: &str) -> Result<Deriv, ()> {
        let node = self.nodes.get(&id).copied().ok_or(())?;
        let outputs = self.outputs(id).ok_or(())?;
        let (_, value) = outputs.iter().find(|(name, _)| name == pin).ok_or(())?;
        if matches!(value.expr, Expr::Const(_)) {
            return Ok(Deriv::Zero);
        }
        let out_ty = value.ty;
        let pins = node.op.inputs();
        match &node.op {
            NodeOp::Constant { .. }
            | NodeOp::Color { .. }
            | NodeOp::Parameter { .. }
            | NodeOp::Time
            | NodeOp::Step
            | NodeOp::Floor
            | NodeOp::Screen => Ok(Deriv::Zero),
            NodeOp::TexCoord => Ok(surface_deriv("uv").ok_or(())?),
            NodeOp::TexCoord1 => Ok(surface_deriv("uv1").ok_or(())?),
            NodeOp::WorldPosition => Ok(surface_deriv("world_position").ok_or(())?),
            // The layer's colour and roughness are the same over the whole layer.
            NodeOp::TerrainLayer => Ok(match pin {
                "uv" => layer_uv_deriv(),
                "weight" => Deriv::Unknown(id),
                _ => Deriv::Zero,
            }),
            NodeOp::TerrainLayerTexture { .. }
            | NodeOp::TextureSample
            | NodeOp::VirtualTextureSample
            | NodeOp::Custom { .. }
            | NodeOp::NormalMapUnpack { .. }
            | NodeOp::Fresnel
            | NodeOp::VertexNormal
            | NodeOp::ViewDirection
            | NodeOp::VertexColor
            | NodeOp::ParticleData
            | NodeOp::SceneColor
            | NodeOp::SceneDepth
            | NodeOp::Output => Ok(Deriv::Unknown(id)),
            NodeOp::StaticSwitch { name } => {
                let on = self
                    .graph
                    .static_switches
                    .iter()
                    .find(|s| &s.name == name)
                    .map(|decl| {
                        self.options
                            .switches
                            .get(name)
                            .copied()
                            .unwrap_or(decl.default)
                    });
                let pin = if on.ok_or(())? { &pins[0] } else { &pins[1] };
                Ok(self.pin_deriv(node, pin))
            }
            NodeOp::Fract => {
                let (_, d) = self.arg(node, &pins[0])?.ok_or(())?;
                Ok(d)
            }
            NodeOp::Swizzle { mask } => {
                let (x, d) = self.arg(node, &pins[0])?.ok_or(())?;
                let indices: Vec<usize> = mask
                    .chars()
                    .filter_map(|c| "xyzw".find(c).or_else(|| "rgba".find(c)))
                    .collect();
                let swizzle = |code: String| -> Result<Val, ()> {
                    if x.n() == 1 {
                        return convert(Val::code(code, ValueType::Float), out_ty).map_err(|_| ());
                    }
                    let mask: String = indices.iter().map(|i| &"xyzw"[*i..*i + 1]).collect();
                    Ok(Val::code(format!("{}.{mask}", paren(&code)), out_ty))
                };
                match d {
                    Deriv::Known { dx, dy } => {
                        let (dx, dy) = (swizzle(dx.wgsl())?, swizzle(dy.wgsl())?);
                        let dx = self.bind_deriv(id, "dx", dx.wgsl(), out_ty);
                        let dy = self.bind_deriv(id, "dy", dy.wgsl(), out_ty);
                        Ok(Deriv::Known { dx, dy })
                    }
                    other => Ok(other),
                }
            }
            NodeOp::Combine => {
                let mut parts = Vec::new();
                for pin in &pins {
                    if let Some(arg) = self.arg(node, pin)? {
                        parts.push(arg);
                    }
                }
                self.combine(id, out_ty, &parts, |_, ds| {
                    let comps: Vec<String> = ds
                        .iter()
                        .map(|d| d.clone().unwrap_or_else(|| "0.0".into()))
                        .collect();
                    format!("{}({})", out_ty.wgsl(), comps.join(", "))
                })
            }
            NodeOp::TilingOffset => {
                let mut args = Vec::new();
                for pin in &pins {
                    args.push(self.arg(node, pin)?.ok_or(())?);
                }
                self.combine(id, out_ty, &args, |v, d| {
                    sum(
                        out_ty,
                        [
                            d[0].as_ref()
                                .map(|d| format!("{} * {}", paren(d), paren(&v[1]))),
                            d[1].as_ref()
                                .map(|d| format!("{} * {}", paren(&v[0]), paren(d))),
                            d[2].clone(),
                        ],
                    )
                })
            }
            NodeOp::Saturate
            | NodeOp::OneMinus
            | NodeOp::Abs
            | NodeOp::Sin
            | NodeOp::Cos
            | NodeOp::Sqrt
            | NodeOp::Normalize
            | NodeOp::Length => {
                let arg = self.arg(node, &pins[0])?.ok_or(())?;
                let ty = arg.0.ty;
                let op = node.op.clone();
                self.combine(id, out_ty, &[arg], move |v, d| {
                    let (x, dx) = (&v[0], d[0].clone().unwrap_or_default());
                    let tiny = splat(ty, "1e-20");
                    match op {
                        NodeOp::Saturate => format!(
                            "select({}, {dx}, ({x} > {}) & ({x} < {}))",
                            splat(ty, "0.0"),
                            splat(ty, "0.0"),
                            splat(ty, "1.0")
                        ),
                        NodeOp::OneMinus => format!("-{}", paren(&dx)),
                        NodeOp::Abs => format!("sign({x}) * {}", paren(&dx)),
                        NodeOp::Sin => format!("cos({x}) * {}", paren(&dx)),
                        NodeOp::Cos => format!("-sin({x}) * {}", paren(&dx)),
                        NodeOp::Sqrt => format!("{} * 0.5 / max(sqrt({x}), {tiny})", paren(&dx)),
                        NodeOp::Length if ty == ValueType::Float => {
                            format!("{x} * {} / max(abs({x}), 1e-20)", paren(&dx))
                        }
                        NodeOp::Length => format!("dot({x}, {dx}) / max(length({x}), 1e-20)"),
                        _ => format!(
                            "({dx} - normalize({x}) * dot(normalize({x}), {dx})) / max(length({x}), 1e-20)"
                        ),
                    }
                })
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
            | NodeOp::SmoothStep
            | NodeOp::Dot => {
                let mut args = Vec::new();
                for pin in &pins {
                    if let Some(arg) = self.arg(node, pin)? {
                        args.push(arg);
                    }
                }
                let refs: Vec<&Val> = args.iter().map(|(v, _)| v).collect();
                let ty = unify(&refs).map_err(|_| ())?;
                let mut unified = Vec::with_capacity(args.len());
                for (v, d) in args {
                    unified.push((convert(v, ty).map_err(|_| ())?, d.convert(ty)));
                }
                let op = node.op.clone();
                self.combine(id, out_ty, &unified, move |v, d| math_rule(&op, ty, v, d))
            }
        }
    }

    /// A derivative from the inputs' values and derivatives: `Unknown` when one is, `Zero`
    /// when all are, else `rule(values, derivatives)` per axis, bound once.
    fn combine(
        &mut self,
        id: NodeId,
        ty: ValueType,
        args: &[(Val, Deriv)],
        rule: impl Fn(&[String], &[Option<String>]) -> String,
    ) -> Result<Deriv, ()> {
        if let Some(Deriv::Unknown(blocking)) = args
            .iter()
            .map(|(_, d)| d)
            .find(|d| matches!(d, Deriv::Unknown(_)))
        {
            return Ok(Deriv::Unknown(*blocking));
        }
        if args.iter().all(|(_, d)| *d == Deriv::Zero) {
            return Ok(Deriv::Zero);
        }
        let values: Vec<String> = args.iter().map(|(v, _)| v.wgsl()).collect();
        let mut axes = Vec::with_capacity(2);
        for (axis, y) in [("dx", false), ("dy", true)] {
            let ds: Vec<Option<String>> = args.iter().map(|(_, d)| d.axis(y)).collect();
            let rhs = rule(&values, &ds);
            axes.push(self.bind_deriv(id, axis, rhs, ty));
        }
        let dy = axes.pop().ok_or(())?;
        let dx = axes.pop().ok_or(())?;
        Ok(Deriv::Known { dx, dy })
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

/// `terms` added, the absent ones left out; zero of `ty` when none is present.
fn sum<const N: usize>(ty: ValueType, terms: [Option<String>; N]) -> String {
    let present: Vec<String> = terms.into_iter().flatten().collect();
    if present.is_empty() {
        splat(ty, "0.0")
    } else {
        present.join(" + ")
    }
}

/// The chain rule for the binary and ternary math nodes, on unified values `v` and their
/// derivatives `d` along one axis (`None` is zero).
fn math_rule(op: &NodeOp, ty: ValueType, v: &[String], d: &[Option<String>]) -> String {
    let zero = splat(ty, "0.0");
    let one = splat(ty, "1.0");
    let tiny = splat(ty, "1e-20");
    let full = |i: usize| d[i].clone().unwrap_or_else(|| zero.clone());
    let product = |a: &str, b: &str| format!("{} * {}", paren(a), paren(b));
    let pv = |i: usize| paren(&v[i]);
    match op {
        NodeOp::Add => sum(ty, [d[0].clone(), d[1].clone()]),
        NodeOp::Subtract => match (&d[0], &d[1]) {
            (Some(a), Some(b)) => format!("{a} - {}", paren(b)),
            (Some(a), None) => a.clone(),
            (None, Some(b)) => format!("-{}", paren(b)),
            (None, None) => zero,
        },
        NodeOp::Multiply => sum(
            ty,
            [
                d[0].as_ref().map(|da| product(da, &v[1])),
                d[1].as_ref().map(|db| product(&v[0], db)),
            ],
        ),
        NodeOp::Divide => {
            let numerator = sum(
                ty,
                [
                    d[0].as_ref().map(|da| product(da, &v[1])),
                    d[1].as_ref().map(|db| format!("-({})", product(&v[0], db))),
                ],
            );
            format!("({numerator}) / ({} * {})", pv(1), pv(1))
        }
        NodeOp::Min => format!("select({}, {}, {} <= {})", full(1), full(0), v[0], v[1]),
        NodeOp::Max => format!("select({}, {}, {} >= {})", full(1), full(0), v[0], v[1]),
        NodeOp::Power => sum(
            ty,
            [
                d[0].as_ref().map(|dx| {
                    format!("{} * pow({}, {} - 1.0) * {}", pv(1), v[0], pv(1), paren(dx))
                }),
                d[1].as_ref().map(|dy| {
                    format!(
                        "pow({}, {}) * log(max({}, {tiny})) * {}",
                        v[0],
                        v[1],
                        v[0],
                        paren(dy)
                    )
                }),
            ],
        ),
        NodeOp::Lerp => sum(
            ty,
            [
                d[0].as_ref()
                    .map(|da| format!("{} * (1.0 - {})", paren(da), pv(2))),
                d[1].as_ref().map(|db| product(db, &v[2])),
                d[2].as_ref()
                    .map(|dt| format!("{} * ({} - {})", paren(dt), pv(1), pv(0))),
            ],
        ),
        NodeOp::Clamp => format!(
            "select(select({}, {}, {} > {}), {}, {} < {})",
            full(0),
            full(2),
            v[0],
            v[2],
            full(1),
            v[0],
            v[1]
        ),
        NodeOp::SmoothStep => {
            // low, high, x: u = (x - low) / (high - low), t = saturate(u).
            let (low, high, x) = (pv(0), pv(1), pv(2));
            let u = format!("(({x} - {low}) / ({high} - {low}))");
            let du = format!(
                "(({} - {}) * ({high} - {low}) - ({x} - {low}) * ({} - {})) / (({high} - {low}) * ({high} - {low}))",
                full(2),
                paren(&full(0)),
                full(1),
                paren(&full(0))
            );
            let t = format!("saturate({u})");
            format!(
                "select({zero}, 6.0 * {t} * (1.0 - {t}) * {du}, ({u} > {zero}) & ({u} < {one}))"
            )
        }
        // Dot of scalars is their product.
        NodeOp::Dot if ty == ValueType::Float => sum(
            ty,
            [
                d[0].as_ref().map(|da| product(da, &v[1])),
                d[1].as_ref().map(|db| product(&v[0], db)),
            ],
        ),
        _ => sum(
            ValueType::Float,
            [
                d[0].as_ref().map(|da| format!("dot({da}, {})", v[1])),
                d[1].as_ref().map(|db| format!("dot({}, {db})", v[0])),
            ],
        ),
    }
}

/// Which surface outputs a domain reads. A particle graph also reads `normal` when it is lit at
/// each pixel (`CompileOptions::pixel_lit`).
fn domain_reads(domain: MaterialDomain, pin: &str) -> bool {
    match domain {
        MaterialDomain::Decal => {
            return matches!(
                pin,
                "base_color" | "normal" | "roughness" | "metallic" | "emissive" | "opacity"
            );
        }
        MaterialDomain::Particle => {
            return matches!(pin, "base_color" | "emissive" | "opacity");
        }
        MaterialDomain::Terrain => {
            return matches!(
                pin,
                "base_color" | "normal" | "roughness" | "metallic" | "occlusion" | "height"
            );
        }
        // The new colour and how much of it replaces the scene.
        MaterialDomain::PostProcess => return matches!(pin, "emissive" | "opacity"),
        // Unlit: a colour and its coverage.
        MaterialDomain::Ui => return matches!(pin, "base_color" | "opacity"),
        // A medium: how dense, what it scatters, what it gives off.
        MaterialDomain::Volume => return matches!(pin, "density" | "base_color" | "emissive"),
        // A G-buffer surface cut by its alpha mask, in the G-buffer and in shadows.
        MaterialDomain::Foliage => {
            return matches!(
                pin,
                "base_color"
                    | "normal"
                    | "roughness"
                    | "metallic"
                    | "emissive"
                    | "occlusion"
                    | "opacity_mask"
                    | "alpha_cutoff"
            );
        }
        _ => {}
    }
    match pin {
        "height" | "density" => false,
        "opacity" => domain == MaterialDomain::Translucent,
        "opacity_mask" | "alpha_cutoff" => domain == MaterialDomain::Masked,
        "occlusion" => domain != MaterialDomain::Translucent,
        _ => true,
    }
}

/// Checks the graph's structure: ids, edges, outputs, parameters, switches, and that its
/// shading model is registered.
fn check_structure(
    graph: &MaterialGraph,
    options: &CompileOptions,
    diagnostics: &mut Vec<ShaderDiagnostic>,
) {
    if !graph.domain.is_built() {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "the {} domain is not built yet (surface, masked, translucent, decal, particle, terrain, post-process, ui, volume and foliage are)",
            graph.domain.name()
        )));
    }
    if !vt_domain(graph.domain)
        && graph
            .parameters
            .iter()
            .any(|p| p.ty == ParamType::VirtualTexture)
    {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "virtual texture parameters are only in the surface, masked and translucent domains, not {}",
            graph.domain.name()
        )));
    }
    let model = graph.shading_model;
    if model != ShadingModelId::STANDARD {
        if !options.shading_models.contains(&model) {
            let registered: Vec<String> = std::iter::once(0)
                .chain(options.shading_models.iter().map(|m| m.0))
                .map(|id| id.to_string())
                .collect();
            diagnostics.push(ShaderDiagnostic::error(format!(
                "shading model {} is not registered (registered: {})",
                model.0,
                registered.join(", ")
            )));
        } else if !graph.domain.is_deferred() && graph.domain != MaterialDomain::Foliage {
            diagnostics.push(ShaderDiagnostic::error(format!(
                "shading model {} needs the G-buffer; the {} domain uses the standard model",
                model.0,
                graph.domain.name()
            )));
        }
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

/// The domains a card-capture variant compiles for: the opaque ones lighting's cards hold.
pub fn card_capture_domain(domain: MaterialDomain) -> bool {
    matches!(domain, MaterialDomain::Surface | MaterialDomain::Masked)
}

/// Compiles one permutation of `graph`.
pub fn compile(
    graph: &MaterialGraph,
    options: &CompileOptions,
) -> Result<CompiledGraph, Vec<ShaderDiagnostic>> {
    let mut diagnostics = Vec::new();
    check_structure(graph, options, &mut diagnostics);
    let layout = match ParameterLayout::new(&graph.parameters) {
        Ok(layout) => layout,
        Err(err) => {
            diagnostics.push(ShaderDiagnostic::error(err.to_string()));
            ParameterLayout::default()
        }
    };
    if options.variant == ShaderVariant::Resolve && graph.domain != MaterialDomain::Surface {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "the {} domain has no visibility-buffer resolve (surface only)",
            graph.domain.name()
        )));
    }
    if options.variant == ShaderVariant::CardCapture && !card_capture_domain(graph.domain) {
        diagnostics.push(ShaderDiagnostic::error(format!(
            "the {} domain has no card capture (surface and masked only)",
            graph.domain.name()
        )));
    }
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
        derivs: HashMap::new(),
        deriv_cse: HashMap::new(),
        deriv_names: HashSet::new(),
        warnings: Vec::new(),
    };
    let output = emitter.nodes[&output_id];
    let mut assigns = Vec::new();
    let mut warnings = Vec::new();
    for pin in crate::graph::SURFACE_OUTPUTS {
        let connected = emitter.incoming.contains_key(&(output_id, pin.name));
        let pixel_normal = pin.name == "normal" && options.pixel_lit(graph.domain);
        if !domain_reads(graph.domain, pin.name) && !pixel_normal {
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
        warnings: deriv_warnings,
        ..
    } = emitter;
    warnings.extend(deriv_warnings);
    if graph.domain.is_deferred()
        && let Some(limits) = options.limits
    {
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
    let variant = options.variant;
    module.push_text(
        &format!(
            "// Generated by euc_materials from a {} material graph{}. Do not edit.\n",
            graph.domain.name(),
            match variant {
                ShaderVariant::Raster => "",
                ShaderVariant::Resolve => " (visibility-buffer resolve)",
                ShaderVariant::CardCapture => " (surface-card capture)",
            }
        ),
        LineOrigin::Generated,
    );
    if graph.domain == MaterialDomain::Ui || variant == ShaderVariant::CardCapture {
        // A UI pipeline binds the UI's own groups 0 to 2, and no view: `u_view` is private and
        // zero, so helpers that name it still compile.
        module.push_text(&ui_view_wgsl(), LineOrigin::Generated);
    } else {
        module.push_text(VIEW_WGSL, LineOrigin::Generated);
    }
    // Group 1 of a particle or terrain module belongs to the caller's stage, and a post
    // module's to its inputs.
    // A card capture binds the card's uniform at group 0 and nothing at 1 and 2.
    if !graph.domain.is_caller_drawn() && variant != ShaderVariant::CardCapture {
        module.push_text(SCENE_WGSL, LineOrigin::Generated);
    }
    if variant == ShaderVariant::Resolve {
        module.push_text(VIS_FETCH_WGSL, LineOrigin::Generated);
        module.push_text(VIS_RESOLVE_WGSL, LineOrigin::Generated);
    }
    module.push_text(MATERIAL_COMMON_WGSL, LineOrigin::Generated);
    match graph.domain {
        MaterialDomain::Decal => module.push_text(DECAL_TEMPLATE_WGSL, LineOrigin::Generated),
        MaterialDomain::Particle => {
            // The renderer's forward lighting, for a stage's lit entry (VFX-07); the fragment
            // entry never calls it, so unlit pipelines bind only the scene depth and the fog,
            // which every particle takes in front of it (ENV-19).
            module.push_text(FORWARD_LIGHT_WGSL, LineOrigin::Generated);
            module.push_text(FORWARD_FOG_WGSL, LineOrigin::Generated);
            // The lighting volume, for a stage's volume entries (VFX-27); only their pipelines
            // bind it.
            module.push_text(FORWARD_VOLUME_WGSL, LineOrigin::Generated);
            module.push_text(FORWARD_WGSL, LineOrigin::Generated);
            module.push_text(PARTICLE_VARYING_WGSL, LineOrigin::Generated);
            module.push_text(PARTICLE_TEMPLATE_WGSL, LineOrigin::Generated);
            // Only a per-pixel lit material's module (VFX-17): the others keep their text.
            if options.pixel_lit(graph.domain) {
                module.push_text(PARTICLE_PIXEL_VARYING_WGSL, LineOrigin::Generated);
            }
        }
        MaterialDomain::Terrain => {
            module.push_text(GBUFFER_MODEL_WGSL, LineOrigin::Generated);
            module.push_text(TERRAIN_TEMPLATE_WGSL, LineOrigin::Generated);
        }
        MaterialDomain::PostProcess => module.push_text(POST_TEMPLATE_WGSL, LineOrigin::Generated),
        MaterialDomain::Ui => module.push_text(UI_TEMPLATE_WGSL, LineOrigin::Generated),
        MaterialDomain::Volume => module.push_text(VOLUME_TEMPLATE_WGSL, LineOrigin::Generated),
        MaterialDomain::Foliage => {
            module.push_text(GBUFFER_MODEL_WGSL, LineOrigin::Generated);
            module.push_text(FOLIAGE_TEMPLATE_WGSL, LineOrigin::Generated);
        }
        _ if variant == ShaderVariant::CardCapture => {
            module.push_text(CARD_CAPTURE_WGSL, LineOrigin::Generated);
            module.push_text(MATERIAL_CARD_WGSL, LineOrigin::Generated);
        }
        _ => {
            module.push_text(MATERIAL_GBUFFER_WGSL, LineOrigin::Generated);
            // Standard modules stay as they were: only another model writes the model word.
            if graph.shading_model != ShadingModelId::STANDARD {
                module.push_text(GBUFFER_MODEL_WGSL, LineOrigin::Generated);
            }
            module.push_text(
                match variant {
                    ShaderVariant::Resolve => MATERIAL_RESOLVE_WGSL,
                    _ => MATERIAL_RASTER_WGSL,
                },
                LineOrigin::Generated,
            );
            // Translucent modules shade over the renderer's forward light (REND-07). They do not
            // include FORWARD_WGSL: binding 1 stays reserved for the scene depth.
            if graph.domain == MaterialDomain::Translucent {
                module.push_text(FORWARD_LIGHT_WGSL, LineOrigin::Generated);
                module.push_text(FORWARD_FOG_WGSL, LineOrigin::Generated);
                module.push_text(TRANSLUCENT_WGSL, LineOrigin::Generated);
                module.push_text(MATERIAL_FORWARD_WGSL, LineOrigin::Generated);
            }
        }
    }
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
    // Virtual textures (REND-39): only a graph with a virtual texture parameter gets these,
    // so every other module's text, and hash, is what it was.
    let uses_vt = layout.virtual_textures > 0;
    if uses_vt {
        module.push_text(VT_WGSL, LineOrigin::Generated);
        module.push_text(VT_FEEDBACK_WGSL, LineOrigin::Generated);
        if options.vt_residency {
            module.push_text(VT_RESIDENCY_WGSL, LineOrigin::Generated);
        }
        module.push_text(
            &vt_decls(&layout, options.vt_residency),
            LineOrigin::Generated,
        );
    }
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
        if graph.domain == MaterialDomain::Terrain {
            "fn evaluate_material(s: SurfaceContext, layer: MatTerrainLayer) -> MaterialOutput {"
        } else {
            "fn evaluate_material(s: SurfaceContext) -> MaterialOutput {"
        },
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
        &fragment_entry(
            graph.domain,
            uses_normal,
            variant,
            graph.shading_model,
            uses_vt,
        ),
        LineOrigin::Generated,
    );
    let pixel_lit = options.pixel_lit(graph.domain);
    if pixel_lit {
        module.push_text(&particle_pixel_entry(uses_normal), LineOrigin::Generated);
    }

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
        pixel_lit,
        switches: graph
            .static_switches
            .iter()
            .map(|s| {
                let on = options.switches.get(&s.name).copied().unwrap_or(s.default);
                (s.name.clone(), on)
            })
            .collect(),
        warnings,
        variant,
    })
}

/// The body every G-buffer entry shares, after it has `s` (the surface) and `px` (the pixel).
/// A model other than the standard one writes its id in the model word, with parameter 0; its
/// metallic slot is the graph's `metallic` output.
fn shade_body(domain: MaterialDomain, uses_normal: bool, model: ShadingModelId) -> String {
    let normal = if uses_normal {
        "    let n = mat_perturb_normal(s, px.tangent, px.front, m.normal);"
    } else {
        "    let n = s.normal;"
    };
    let cut = if domain == MaterialDomain::Masked {
        "    if (m.opacity_mask < m.alpha_cutoff) {\n        discard;\n    }\n"
    } else {
        ""
    };
    let ret = if model == ShadingModelId::STANDARD {
        "    return mat_gbuffer(px, m, n);\n".to_string()
    } else {
        format!(
            "    var g = mat_gbuffer(px, m, n);\n    g.emissive.a = gb_model_word({}u, 0u);\n    return g;\n",
            model.0
        )
    };
    format!("    let m = evaluate_material(s);\n{normal}\n{cut}{ret}")
}

fn fragment_entry(
    domain: MaterialDomain,
    uses_normal: bool,
    variant: ShaderVariant,
    model: ShadingModelId,
    uses_vt: bool,
) -> String {
    let body = shade_body(domain, uses_normal, model);
    // A module that samples a virtual texture writes feedback from the pixel its entry
    // names; shadow entries name none.
    let vt_pixel = |position: &str| {
        if uses_vt {
            format!("    mat_vt_px = vec2<u32>({position}.xy);\n")
        } else {
            String::new()
        }
    };
    if variant == ShaderVariant::CardCapture {
        // Lighting's card: no pixel of a view, so no virtual texture feedback (as shadow
        // entries).
        let normal = if uses_normal {
            "mat_perturb_normal(s, in.tangent, facing, m.normal)"
        } else {
            "s.normal"
        };
        let cut = if domain == MaterialDomain::Masked {
            "    if (m.opacity_mask < m.alpha_cutoff) {\n        discard;\n    }\n"
        } else {
            ""
        };
        return format!(
            "\n@fragment\nfn {FS_CARD}(in: MatCardVsOut, @builtin(front_facing) front: bool) -> MatCardOut {{\n    let facing = mat_card_facing(front);\n    let s = mat_card_surface(in, facing || !mat_card_two_sided());\n    let m = evaluate_material(s);\n{cut}    let n = {normal};\n    return mat_card_out(in, m, n, facing);\n}}\n"
        );
    }
    if variant == ShaderVariant::Resolve {
        let px = vt_pixel("pos");
        return format!(
            "\n@fragment\nfn {FS_RESOLVE}(@builtin(position) pos: vec4<f32>) -> MatGBufferOut {{\n    let r = mat_resolve(pos);\n    if (!r.ok) {{\n        discard;\n    }}\n{px}    let s = r.s;\n    let px = r.px;\n{body}}}\n"
        );
    }
    match domain {
        MaterialDomain::Foliage => {
            let normal = if uses_normal {
                "mat_perturb_normal(s, vec4<f32>(0.0), front, m.normal)"
            } else {
                "s.normal"
            };
            let cut = "    if (m.opacity_mask < m.alpha_cutoff) {\n        discard;\n    }\n";
            format!(
                "\n@fragment\nfn {FS_FOLIAGE}(in: FoliageVarying, @builtin(front_facing) front: bool) -> MatFoliageOut {{\n    let s = mat_foliage_surface(in, front);\n    let m = evaluate_material(s);\n    let n = {normal};\n{cut}    return mat_foliage_gbuffer(m, n, in.cur_clip, in.prev_clip, gb_model_word({}u, {}u));\n}}\n\n@fragment\nfn {FS_FOLIAGE_DEPTH}(in: FoliageVarying, @builtin(front_facing) front: bool) {{\n    let s = mat_foliage_surface(in, front);\n    let m = evaluate_material(s);\n{cut}}}\n",
                model.0,
                // Its normals face up whatever the leaves do, so no puddle lies on it. Another
                // model's parameter is its own.
                if model == ShadingModelId::STANDARD {
                    PARAM_NO_PUDDLES
                } else {
                    0
                },
            )
        }
        // Their templates hold the entries; a terrain stage holds both of its own.
        MaterialDomain::Decal
        | MaterialDomain::Particle
        | MaterialDomain::Terrain
        | MaterialDomain::PostProcess
        | MaterialDomain::Ui
        | MaterialDomain::Volume => String::new(),
        MaterialDomain::Translucent => {
            let normal = if uses_normal {
                "mat_perturb_normal(s, px.tangent, px.front, m.normal)"
            } else {
                "s.normal"
            };
            let vt = vt_pixel("in.clip");
            format!(
                "\n@fragment\nfn {FS_FORWARD}(in: MatVsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {{\n{vt}    let s = mat_surface(in, front);\n    let px = mat_pixel(in, front);\n    let m = evaluate_material(s);\n    let n = {normal};\n    return mat_forward(px, s, m, n, in.clip.xy);\n}}\n"
            )
        }
        _ => {
            let vt = vt_pixel("in.clip");
            let mut entry = format!(
                "\n@fragment\nfn {FS_GBUFFER}(in: MatVsOut, @builtin(front_facing) front: bool) -> MatGBufferOut {{\n{vt}    let s = mat_surface(in, front);\n    let px = mat_pixel(in, front);\n{body}}}\n"
            );
            if domain == MaterialDomain::Masked {
                entry.push_str(&format!(
                    "\n@fragment\nfn {FS_SHADOW}(in: MatVsOut, @builtin(front_facing) front: bool) {{\n    let s = mat_surface(in, front);\n    let m = evaluate_material(s);\n    if (m.opacity_mask < m.alpha_cutoff) {{\n        discard;\n    }}\n}}\n"
                ));
            }
            entry
        }
    }
}

/// [`FS_PARTICLE_LIT`] (VFX-17): [`PARTICLE_TEMPLATE_WGSL`]'s entry with the light evaluated at
/// the pixel, the quantity a stage's lit entry gives at a vertex, along `m.normal` in the
/// stage's tangent frame when the graph connects it. The light is looked up at the pixel `world`
/// projects to in the view, so the entry holds in a target of any size, and it is computed
/// before any branch, so no uniform load sits in one some lanes left (GEOM-27's lavapipe fault).
fn particle_pixel_entry(uses_normal: bool) -> String {
    // The stage's normal faces the viewer whichever way the quad winds, so the frame never flips.
    let normal = if uses_normal {
        "mat_perturb_normal(s, in.tangent, true, m.normal)"
    } else {
        "s.normal"
    };
    format!(
        r#"
@fragment
fn {FS_PARTICLE_LIT}(in: ParticlePixelVarying) -> @location(0) vec4<f32> {{
    var s: SurfaceContext;
    s.uv = in.uv;
    s.uv1 = in.uv1;
    s.world_position = in.world;
    s.view_dir = mat_view_dir(in.world);
    // Corner normals bent all the way out cancel at the quad's centre: it faces the viewer.
    let len2 = dot(in.normal, in.normal);
    s.normal = select(s.view_dir, in.normal * inverseSqrt(max(len2, 1e-12)), len2 > 1e-12);
    s.time = u_view.params.z;
    s.uv_dx = dpdx(in.uv);
    s.uv_dy = dpdy(in.uv);
    s.uv1_dx = dpdx(in.uv1);
    s.uv1_dy = dpdy(in.uv1);
    s.world_dx = dpdx(in.world);
    s.world_dy = dpdy(in.world);
    s.color = in.color;
    s.particle = vec4<f32>(in.misc.y, in.misc.z, in.misc.w, 0.0);
    s.frame_size = in.frame_size;
    let m = evaluate_material(s);
    let n = {normal};
    let direct = fwd_direct(in.world, n, s.view_dir, fwd_pixel_of(in.world), vec3<f32>(1.0), 1.0, 0.0);
    let lighting = direct.diffuse + fwd_ambient_irradiance(in.world, n) / FWD_PI;
    let fade = fwd_soft_fade(vec2<i32>(in.clip.xy), fwd_view_depth(in.world), in.misc.x);
    var base = max(m.base_color, vec3<f32>(0.0));
    var emissive = max(m.emissive, vec3<f32>(0.0));
    if ((u_mat.header.y & 1u) != 0u) {{
        base = mat_bin_color(u_mat.header.z);
        emissive = vec3<f32>(0.0);
    }}
    let rgb = base * max(lighting, vec3<f32>(0.0)) + emissive;
    let a = clamp(m.opacity, 0.0, 1.0) * fade;
    let blend = (u_mat.header.y >> PARTICLE_BLEND_SHIFT) & 3u;
    var out = vec4<f32>(rgb * a, a);
    if (blend == 1u) {{
        out = vec4<f32>(rgb * a, 0.0);
    }} else if (blend == 2u) {{
        out = vec4<f32>(rgb * fade, a);
    }}
    // The fog between the eye and the sprite (ENV-19); additive sprites only dim (a = 0).
    return fwd_fog_apply(out, in.world, in.clip.xy);
}}
"#
    )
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

/// Compiles every static permutation and gathers all diagnostics, errors first. Only the
/// standard shading model counts as registered here; [`validate_with_models`] takes the
/// registered ones. A graph has no particle options, so a Particle one is checked as an unlit
/// material's: a connected `normal` warns.
pub fn validate(graph: &MaterialGraph, includes: &ShaderIncludes) -> Vec<ShaderDiagnostic> {
    validate_with_models(graph, includes, &BTreeSet::new())
}

/// [`validate`] with `shading_models` registered besides the standard one.
pub fn validate_with_models(
    graph: &MaterialGraph,
    includes: &ShaderIncludes,
    shading_models: &BTreeSet<ShadingModelId>,
) -> Vec<ShaderDiagnostic> {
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
            variant: ShaderVariant::Raster,
            shading_models: shading_models.clone(),
            vt_residency: false,
            particle_lighting: ParticleLighting::default(),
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

    /// [`Self::validate`] with `shading_models` registered besides the standard one.
    pub fn validate_with_models(
        &self,
        includes: &ShaderIncludes,
        shading_models: &BTreeSet<ShadingModelId>,
    ) -> Vec<ShaderDiagnostic> {
        validate_with_models(self, includes, shading_models)
    }

    /// Compiles one permutation. The resolve variant of a domain other than Surface is
    /// [`crate::MaterialError::DomainNotBuilt`].
    pub fn compile(&self, options: &CompileOptions) -> Result<CompiledGraph, crate::MaterialError> {
        if options.variant == ShaderVariant::Resolve && self.domain != MaterialDomain::Surface {
            return Err(crate::MaterialError::DomainNotBuilt(format!(
                "{} resolve",
                self.domain.name()
            )));
        }
        if options.variant == ShaderVariant::CardCapture && !card_capture_domain(self.domain) {
            return Err(crate::MaterialError::DomainNotBuilt(format!(
                "{} card capture",
                self.domain.name()
            )));
        }
        compile(self, options).map_err(crate::MaterialError::from_diagnostics)
    }
}

/// Domains whose graphs may sample virtual textures (REND-39): those the material feature
/// draws with the instance's group 3 into the G-buffer or the forward pass.
pub fn vt_domain(domain: MaterialDomain) -> bool {
    matches!(
        domain,
        MaterialDomain::Surface | MaterialDomain::Masked | MaterialDomain::Translucent
    )
}

/// Group 3's virtual texture bindings and their sampling functions (REND-39), after the
/// samplers: the atlas sampler, the feedback buffer, then per parameter its `VtParams`, its
/// indirection texture and its atlas ([`crate::shader::material_layout_desc`]).
/// `mat_vt_sample_{k}` samples parameter `k` at explicit derivatives through its footprint
/// (anisotropic by `r.vt.anisotropy`, REND-41) and, from the pixel the
/// entry put in `mat_vt_px`, writes the page it wants: a module with several virtual textures
/// writes one a frame, in turn, since a pixel holds one request. The `vt_residency` debug
/// variant (`residency`, REND-45) also writes each sample's residency class, the worst of the
/// pixel's samples so far, into the pixel's residency word.
fn vt_decls(layout: &ParameterLayout, residency: bool) -> String {
    let base = layout.virtual_texture_binding();
    let n = layout.virtual_textures;
    let mut out = String::new();
    let _ = writeln!(out, "@group(3) @binding({base}) var mat_vt_samp: sampler;");
    let _ = writeln!(
        out,
        "@group(3) @binding({}) var<storage, read_write> mat_vt_feedback: VtFeedbackBuffer;",
        base + 1
    );
    for k in 0..n {
        let b = base + 2 + 3 * k;
        let _ = writeln!(
            out,
            "@group(3) @binding({b}) var<uniform> mat_vt_params_{k}: VtParams;"
        );
        let _ = writeln!(
            out,
            "@group(3) @binding({}) var mat_vt_table_{k}: texture_2d<u32>;",
            b + 1
        );
        let _ = writeln!(
            out,
            "@group(3) @binding({}) var mat_vt_atlas_{k}: texture_2d<f32>;",
            b + 2
        );
    }
    let _ = writeln!(
        out,
        "var<private> mat_vt_px: vec2<u32> = vec2<u32>(4294967295u, 4294967295u);"
    );
    let _ = writeln!(
        out,
        "\nfn mat_vt_write(p: VtParams, uv: vec2<f32>, lod: f32, k: u32) {{\n    let h = mat_vt_feedback.header;\n    if (h.frame % {n}u != k) {{\n        return;\n    }}\n    let i = vt_feedback_slot(h, mat_vt_px);\n    if (i < 0) {{\n        return;\n    }}\n    let w = vt_feedback_lod(p, uv, lod);\n    mat_vt_feedback.words[u32(i)] = w.x;\n    mat_vt_feedback.words[u32(i) + 1u] = w.y;\n}}"
    );
    if residency {
        let _ = writeln!(
            out,
            "\nvar<private> mat_vt_class: u32 = 0u;\n\nfn mat_vt_residency(c: u32) {{\n    mat_vt_class = max(mat_vt_class, c + 1u);\n    let i = vt_residency_slot(mat_vt_feedback.header, mat_vt_px);\n    if (i < 0) {{\n        return;\n    }}\n    mat_vt_feedback.words[u32(i)] = mat_vt_class;\n}}"
        );
    }
    for k in 0..n {
        let classify = if residency {
            format!("    mat_vt_residency(vt_residency_class(mat_vt_params_{k}, mat_vt_table_{k}, uv, lod));\n")
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "\nfn mat_vt_sample_{k}(uv: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec4<f32> {{\n    let f = vt_footprint(mat_vt_params_{k}, ddx, ddy);\n    let lod = f.lod;\n    mat_vt_write(mat_vt_params_{k}, uv, lod, {k}u);\n{classify}    return vt_sample_footprint(mat_vt_params_{k}, mat_vt_table_{k}, mat_vt_atlas_{k}, mat_vt_samp, uv, f);\n}}"
        );
    }
    out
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
        ParamType::VirtualTexture => ValueType::VirtualTexture,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{BuiltinTexture, ParameterDecl, TextureRef};

    /// The standard opaque module's hash (see `other_modules_hash_as_before`). REND-32 and
    /// REND-34 changed it, and every module that includes `SCENE_WGSL` with it: the scene's
    /// per-instance data is read through accessors that decode compact records in place, so
    /// cooked PSO payloads are cooked again. POST-18 changed it again, and every module's: the
    /// view block (`VIEW_WGSL`) gained the allocation and last frame's render size, and the
    /// render-rectangle helpers. REND-35 changed it again, and every static mesh module's: the
    /// vertex gained an RGBA colour (location 5) carried to the pixel stage. REND-59 changed it
    /// again, and every module's: the view block gained the near and sight fades, and the mesh
    /// pixel stages drop faded pixels. REND-66 and MAT-25 changed it again: see
    /// `STANDARD_HASHES_BEFORE_VT`.
    const STANDARD_OPAQUE_HASH: &str = "ContentHash(4851558184392409367)";

    fn options(variant: ShaderVariant) -> CompileOptions {
        CompileOptions {
            variant,
            ..CompileOptions::default()
        }
    }

    #[test]
    fn compile_accepts_registered_model_and_refuses_unregistered() {
        let standard = crate::material::standard_material(MaterialDomain::Surface).graph;
        let registered = CompileOptions {
            shading_models: [ShadingModelId(3)].into(),
            ..options(ShaderVariant::Raster)
        };
        // Registering a model changes nothing in a standard module.
        let plain = compile(&standard, &options(ShaderVariant::Raster)).unwrap();
        assert_eq!(compile(&standard, &registered).unwrap().wgsl, plain.wgsl);
        assert!(!plain.wgsl.contains("gb_model_word"));

        let mut other = standard.clone();
        other.shading_model = ShadingModelId(3);
        let errors = compile(&other, &options(ShaderVariant::Raster)).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|d| d.message.contains("shading model 3 is not registered")),
            "{errors:?}"
        );
        for variant in [ShaderVariant::Raster, ShaderVariant::Resolve] {
            let compiled = compile(
                &other,
                &CompileOptions {
                    variant,
                    ..registered.clone()
                },
            )
            .unwrap();
            assert!(compiled
                .wgsl
                .contains("g.emissive.a = gb_model_word(3u, 0u);"));
            assert!(compiled.wgsl.contains("fn gb_model_word("));
        }
        let mut translucent = crate::material::standard_material(MaterialDomain::Translucent).graph;
        translucent.shading_model = ShadingModelId(3);
        let errors = compile(&translucent, &registered).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|d| d.message.contains("needs the G-buffer")),
            "{errors:?}"
        );
    }

    fn both(graph: &MaterialGraph) -> (CompiledGraph, CompiledGraph) {
        let raster = compile(graph, &options(ShaderVariant::Raster)).unwrap();
        let resolve = compile(graph, &options(ShaderVariant::Resolve)).unwrap();
        (raster, resolve)
    }

    /// The text of `evaluate_material`.
    fn material_fn(wgsl: &str) -> String {
        let start = wgsl.find("fn evaluate_material").unwrap();
        let end = start + wgsl[start..].find("\n}\n").unwrap();
        wgsl[start..end + 2].to_string()
    }

    /// `textureSampleGrad(a, b, c, d, e)` as `textureSample(a, b, c)`.
    fn implicit(line: &str) -> String {
        let Some(at) = line.find("textureSampleGrad(") else {
            return line.to_string();
        };
        let args_start = at + "textureSampleGrad(".len();
        let mut depth = 0;
        let mut commas = Vec::new();
        let mut close = args_start;
        for (i, c) in line[args_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => {
                    close = args_start + i;
                    break;
                }
                ')' => depth -= 1,
                ',' if depth == 0 => commas.push(args_start + i),
                _ => {}
            }
        }
        format!(
            "{}textureSample({}){}",
            &line[..at],
            &line[args_start..commas[2]],
            implicit(&line[close + 1..])
        )
    }

    /// The resolve function with its derivative lines dropped and its samples implicit.
    fn without_derivatives(text: &str) -> String {
        text.lines()
            .filter(|l| {
                let l = l.trim_start();
                !(l.starts_with("let n")
                    && l.split(' ')
                        .nth(1)
                        .is_some_and(|name| name.contains("_dx") || name.contains("_dy")))
            })
            .map(implicit)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn texture(graph: &mut MaterialGraph, name: &str) -> NodeId {
        if !graph.parameters.iter().any(|p| p.name == name) {
            graph.parameters.push(ParameterDecl::texture(
                name,
                TextureRef::Builtin(BuiltinTexture::White),
            ));
        }
        graph.add(NodeOp::Parameter { name: name.into() })
    }

    fn sample(graph: &mut MaterialGraph, uv: Option<(NodeId, &str)>) -> NodeId {
        let tex = texture(graph, "albedo");
        let node = graph.add(NodeOp::TextureSample);
        graph.connect(tex, "out", node, "texture");
        if let Some((from, pin)) = uv {
            graph.connect(from, pin, node, "uv");
        }
        node
    }

    fn binary(graph: &mut MaterialGraph, op: NodeOp, a: NodeId, b: NodeId) -> NodeId {
        let node = graph.add(op);
        graph.connect(a, "out", node, "a");
        graph.connect(b, "out", node, "b");
        node
    }

    fn unary(graph: &mut MaterialGraph, op: NodeOp, x: NodeId) -> NodeId {
        let node = graph.add(op);
        graph.connect(x, "out", node, "x");
        node
    }

    /// A Surface graph whose sample's uv runs through every node kind the chain rule derives.
    fn every_node_kind() -> MaterialGraph {
        let mut g = MaterialGraph::new(MaterialDomain::Surface);
        g.parameters.push(ParameterDecl::float("blend", 0.25));
        g.static_switches = vec![crate::graph::StaticSwitchDecl {
            name: "detail".into(),
            default: false,
        }];
        let uv = g.add(NodeOp::TexCoord);
        let world = g.add(NodeOp::WorldPosition);
        let half = g.add(NodeOp::Constant { value: vec![0.5] });
        let two = g.add(NodeOp::Constant { value: vec![2.0] });
        let blend = g.add(NodeOp::Parameter {
            name: "blend".into(),
        });
        let xz = g.add(NodeOp::Swizzle { mask: "xz".into() });
        g.connect(world, "out", xz, "x");
        let lerp = g.add(NodeOp::Lerp);
        g.connect(uv, "out", lerp, "a");
        g.connect(xz, "out", lerp, "b");
        g.connect(blend, "out", lerp, "t");
        let abs = unary(&mut g, NodeOp::Abs, lerp);
        let power = binary(&mut g, NodeOp::Power, abs, two);
        let divide = binary(&mut g, NodeOp::Divide, power, two);
        let max = binary(&mut g, NodeOp::Max, divide, half);
        let min = binary(&mut g, NodeOp::Min, max, two);
        let clamp = unary(&mut g, NodeOp::Clamp, min);
        let saturate = unary(&mut g, NodeOp::Saturate, clamp);
        let one_minus = unary(&mut g, NodeOp::OneMinus, saturate);
        let smooth = g.add(NodeOp::SmoothStep);
        g.connect(one_minus, "out", smooth, "x");
        let sqrt = unary(&mut g, NodeOp::Sqrt, smooth);
        let cos = unary(&mut g, NodeOp::Cos, sqrt);
        let sin = unary(&mut g, NodeOp::Sin, cos);
        let dot = binary(&mut g, NodeOp::Dot, sin, uv);
        let length = unary(&mut g, NodeOp::Length, xz);
        let normalize = unary(&mut g, NodeOp::Normalize, lerp);
        let nx = g.add(NodeOp::Swizzle { mask: "x".into() });
        g.connect(normalize, "out", nx, "x");
        let combine = g.add(NodeOp::Combine);
        g.connect(dot, "out", combine, "x");
        g.connect(length, "out", combine, "y");
        let subtract = binary(&mut g, NodeOp::Subtract, combine, nx);
        let floor = unary(&mut g, NodeOp::Floor, subtract);
        let fract = unary(&mut g, NodeOp::Fract, subtract);
        let step = g.add(NodeOp::Step);
        g.connect(half, "out", step, "edge");
        g.connect(floor, "out", step, "x");
        let added = binary(&mut g, NodeOp::Add, fract, step);
        let scaled = binary(&mut g, NodeOp::Multiply, added, half);
        let tiling = g.add(NodeOp::TilingOffset);
        g.connect(scaled, "out", tiling, "uv");
        let switch = g.add(NodeOp::StaticSwitch {
            name: "detail".into(),
        });
        g.connect(tiling, "out", switch, "on");
        g.connect(scaled, "out", switch, "off");
        let s = sample(&mut g, Some((switch, "out")));
        g.connect_output(s, "rgb", "base_color");
        g
    }

    fn standard(with_normal: bool) -> MaterialGraph {
        let mut graph = crate::standard_material(MaterialDomain::Surface).graph;
        if !with_normal {
            let output = graph.output().unwrap();
            graph
                .edges
                .retain(|e| !(e.to.node == output && e.to.pin == "normal"));
        }
        graph
    }

    #[test]
    fn resolve_variant_shares_the_material_function() {
        for graph in [standard(true), standard(false), every_node_kind()] {
            let (raster, resolve) = both(&graph);
            assert_eq!(
                material_fn(&raster.wgsl),
                without_derivatives(&material_fn(&resolve.wgsl))
            );
            assert!(resolve.wgsl.contains("textureSampleGrad("));
            assert!(resolve.wgsl.contains("_dx = "), "derivatives are bound");
            assert_eq!(raster.cost, resolve.cost);
        }
        // Without samples the two functions are the same as emitted.
        let mut plain = MaterialGraph::new(MaterialDomain::Surface);
        let world = plain.add(NodeOp::WorldPosition);
        let length = unary(&mut plain, NodeOp::Length, world);
        plain.connect_output(length, "out", "roughness");
        let (raster, resolve) = both(&plain);
        assert_eq!(material_fn(&raster.wgsl), material_fn(&resolve.wgsl));
    }

    #[test]
    fn raster_modules_carry_no_derivative_code() {
        for graph in [standard(true), every_node_kind()] {
            let raster = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert_eq!(raster.variant, ShaderVariant::Raster);
            assert!(!raster.wgsl.contains("textureSampleGrad"));
            assert!(!raster
                .wgsl
                .lines()
                .any(|l| l.trim_start().starts_with("let n") && l.contains("_dx =")));
            assert!(raster.wgsl.contains(MATERIAL_COMMON_WGSL.trim()));
            assert!(raster.wgsl.contains(MATERIAL_RASTER_WGSL.trim()));
            assert!(!raster.wgsl.contains("fn mat_resolve"));
            assert!(!raster.wgsl.contains("vis_clusters"));
        }
    }

    #[test]
    fn resolve_modules_use_explicit_gradients_only() {
        for graph in [standard(true), standard(false), every_node_kind()] {
            let resolve = compile(&graph, &options(ShaderVariant::Resolve)).unwrap();
            for implicit in ["textureSample(", "dpdx", "dpdy", "fwidth"] {
                assert!(!resolve.wgsl.contains(implicit), "{implicit}");
            }
            assert!(resolve.wgsl.contains(&format!("fn {FS_RESOLVE}(")));
            assert!(resolve.wgsl.contains(&format!("fn {VS_TILE}(")));
            assert!(!resolve.wgsl.contains(&format!("fn {FS_GBUFFER}(")));
            assert!(!resolve.wgsl.contains("fn vs_material_static"));
        }
    }

    #[test]
    fn derivatives_follow_only_sampled_uvs() {
        let mut g = MaterialGraph::new(MaterialDomain::Surface);
        let uv = g.add(NodeOp::TexCoord);
        let tiling = g.add(NodeOp::TilingOffset);
        g.connect(uv, "out", tiling, "uv");
        let s = sample(&mut g, Some((tiling, "out")));
        g.connect_output(s, "rgb", "base_color");
        let world = g.add(NodeOp::WorldPosition);
        let length = unary(&mut g, NodeOp::Length, world);
        let sin = unary(&mut g, NodeOp::Sin, length);
        g.connect_output(sin, "out", "roughness");
        let resolve = compile(&g, &options(ShaderVariant::Resolve)).unwrap();
        let bound: Vec<&str> = resolve
            .wgsl
            .lines()
            .filter_map(|l| l.trim().strip_prefix("let "))
            .filter_map(|l| l.split(' ').next())
            .filter(|name| name.contains("_dx") || name.contains("_dy"))
            .collect();
        assert_eq!(
            bound,
            [format!("n{}_dx", tiling.0), format!("n{}_dy", tiling.0)]
        );
        assert!(resolve.warnings.is_empty());
    }

    #[test]
    fn unsupported_derivatives_warn_on_the_node() {
        // A dependent read: the second sample's uv is the first one's rg.
        let mut g = MaterialGraph::new(MaterialDomain::Surface);
        let first = sample(&mut g, None);
        let rg = g.add(NodeOp::Swizzle { mask: "rg".into() });
        g.connect(first, "rgba", rg, "x");
        let dependent = sample(&mut g, Some((rg, "out")));
        g.connect_output(dependent, "rgb", "base_color");
        // Custom code on the uv of a third sample.
        g.nodes.push(MaterialNode {
            id: NodeId(900),
            op: NodeOp::Custom {
                include: "warp".into(),
                function: "warp".into(),
                inputs: vec![("p".into(), ValueType::Vec2)],
                output: ValueType::Vec2,
            },
            pos: [0.0; 2],
            comment: None,
        });
        let uv = g.add(NodeOp::TexCoord);
        g.connect(uv, "out", NodeId(900), "p");
        let warped = sample(&mut g, Some((NodeId(900), "out")));
        g.connect_output(warped, "r", "roughness");
        let mut opts = options(ShaderVariant::Resolve);
        opts.includes.insert(
            "warp".into(),
            "fn warp(p: vec2<f32>) -> vec2<f32> { return p * 2.0; }".into(),
        );
        let resolve = compile(&g, &opts).unwrap();
        let mut warned: Vec<(Option<NodeId>, Option<String>)> = resolve
            .warnings
            .iter()
            .map(|w| (w.node, w.pin.clone()))
            .collect();
        warned.sort();
        assert_eq!(
            warned,
            [
                (Some(dependent), Some("uv".to_string())),
                (Some(warped), Some("uv".to_string())),
            ]
        );
        let message = |node: NodeId| {
            resolve
                .warnings
                .iter()
                .find(|w| w.node == Some(node))
                .unwrap()
                .message
                .clone()
        };
        assert!(message(dependent).contains(&format!("node {} (material.texture_sample)", first.0)));
        assert!(message(warped).contains("node 900 (material.custom)"));
        assert!(resolve
            .warnings
            .iter()
            .all(|w| w.severity == Severity::Warning));
        opts.variant = ShaderVariant::Raster;
        let raster = compile(&g, &opts).unwrap();
        assert!(raster.warnings.is_empty());
    }

    #[test]
    fn resolve_is_surface_only() {
        for domain in [MaterialDomain::Masked, MaterialDomain::Translucent] {
            let graph = crate::standard_material(domain).graph;
            assert_eq!(
                graph.compile(&options(ShaderVariant::Resolve)),
                Err(crate::MaterialError::DomainNotBuilt(format!(
                    "{} resolve",
                    domain.name()
                )))
            );
            assert!(compile(&graph, &options(ShaderVariant::Resolve)).is_err());
            assert!(graph.compile(&options(ShaderVariant::Raster)).is_ok());
        }
    }

    #[test]
    fn resolve_compiles_deterministically() {
        let graph = every_node_kind();
        let (raster, a) = both(&graph);
        let b = compile(&graph, &options(ShaderVariant::Resolve)).unwrap();
        assert_eq!(a.wgsl, b.wgsl);
        assert_eq!(a.hash, b.hash);
        assert_ne!(raster.hash, a.hash);
        assert_eq!(a.variant, ShaderVariant::Resolve);
    }

    /// `node`'s `out` into the output's `pin`.
    fn to_output(domain: MaterialDomain, op: NodeOp, out: &str, pin: &str) -> MaterialGraph {
        let mut graph = MaterialGraph::new(domain);
        let node = graph.add(op);
        graph.connect_output(node, out, pin);
        graph
    }

    #[test]
    fn particle_data_is_refused_outside_the_particle_domain() {
        for domain in [MaterialDomain::Surface, MaterialDomain::Decal] {
            let graph = to_output(domain, NodeOp::ParticleData, "age", "emissive");
            let errors = compile(&graph, &options(ShaderVariant::Raster)).unwrap_err();
            assert!(
                errors.iter().any(|d| d.is_error()
                    && d.node.is_some()
                    && d.message.contains("material.particle_data")),
                "{domain:?}: {errors:?}"
            );
        }
        let graph = to_output(
            MaterialDomain::Particle,
            NodeOp::ParticleData,
            "age",
            "opacity",
        );
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        assert!(compiled.wgsl.contains("s.particle.x"));
    }

    #[test]
    fn vertex_color_is_white_outside_particles() {
        let graph = to_output(
            MaterialDomain::Surface,
            NodeOp::VertexColor,
            "rgb",
            "base_color",
        );
        let (raster, resolve) = both(&graph);
        for compiled in [&raster, &resolve] {
            assert!(!material_fn(&compiled.wgsl).contains("s.color"));
        }
        let graph = to_output(
            MaterialDomain::Particle,
            NodeOp::VertexColor,
            "rgb",
            "base_color",
        );
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        assert!(material_fn(&compiled.wgsl).contains("s.color.rgb"));
    }

    #[test]
    fn decal_and_particle_domains_warn_on_pins_they_do_not_read() {
        for (domain, pin) in [
            (MaterialDomain::Decal, "occlusion"),
            (MaterialDomain::Particle, "roughness"),
        ] {
            let mut graph = to_output(domain, NodeOp::Constant { value: vec![1.0] }, "out", pin);
            let opacity = graph.add(NodeOp::Constant { value: vec![1.0] });
            graph.connect_output(opacity, "out", "opacity");
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            let warnings: Vec<_> = compiled
                .warnings
                .iter()
                .filter(|w| w.message.contains(pin))
                .collect();
            assert_eq!(warnings.len(), 1, "{domain:?}: {:?}", compiled.warnings);
            assert_eq!(warnings[0].severity, Severity::Warning);
        }
    }

    fn stage() -> crate::ParticleVertexStage {
        crate::ParticleVertexStage {
            name: "unit".into(),
            wgsl: "// a stage\n".into(),
            entry: "vs_unit".into(),
            lit_entry: None,
            volume_entries: None,
            pixel: None,
            layout: euc_rhi::BindGroupLayoutDesc::new("unit", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        }
    }

    #[test]
    fn particle_modules_have_no_scene_group() {
        let graph = crate::standard_particle_material().graph;
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        for absent in ["@group(1)", "fn mat_gbuffer", "fn instance_tint"] {
            assert!(!compiled.wgsl.contains(absent), "{absent}");
        }
        assert!(compiled.wgsl.contains(FS_PARTICLE));
        let (text, hash) = crate::particle_module(&compiled, &stage());
        assert!(text.starts_with(&compiled.wgsl));
        assert!(text.contains("// particle stage unit"));
        assert_ne!(hash, compiled.hash);
    }

    #[test]
    fn particle_modules_include_forward_lighting() {
        let graph = crate::standard_particle_material().graph;
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        let at = |text: &str| {
            compiled
                .wgsl
                .find(text)
                .unwrap_or_else(|| panic!("missing {}", &text[..text.len().min(60)]))
        };
        assert!(at(FORWARD_LIGHT_WGSL) < at(FORWARD_WGSL));
        assert!(at(PARTICLE_VARYING_WGSL) < at("fn fs_material_particle"));
        let start = at("fn fs_material_particle");
        let end = start + compiled.wgsl[start..].find("\n}\n").unwrap();
        let body = &compiled.wgsl[start..end];
        assert!(!body.contains("fwd_direct"));
        assert!(!body.contains("fwd_ambient_"));
        // Surface modules do not take the particle varying.
        let surface = compile(
            &crate::standard_material(MaterialDomain::Surface).graph,
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        assert!(!surface.wgsl.contains("struct ParticleVarying"));
    }

    fn lit_by(particle_lighting: ParticleLighting) -> CompileOptions {
        CompileOptions {
            particle_lighting,
            ..options(ShaderVariant::Raster)
        }
    }

    /// The text of the function or struct that starts at `head`, up to its closing brace.
    fn block<'a>(wgsl: &'a str, head: &str) -> &'a str {
        let start = wgsl.find(head).unwrap_or_else(|| panic!("missing {head}"));
        let end = ["\n}\n", "\n};\n"]
            .iter()
            .filter_map(|e| wgsl[start..].find(e))
            .min()
            .unwrap();
        &wgsl[start..start + end]
    }

    #[test]
    fn only_a_per_pixel_material_has_the_pixel_text() {
        for graph in [
            crate::standard_particle_material().graph,
            crate::standard_particle_flipbook_material().graph,
        ] {
            let plain = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(!plain.pixel_lit);
            for lighting in [
                ParticleLighting::Unlit,
                ParticleLighting::Lit,
                ParticleLighting::Volume,
                ParticleLighting::VolumeIsotropic,
            ] {
                let other = compile(&graph, &lit_by(lighting)).unwrap();
                assert_eq!(other.hash, plain.hash, "{lighting:?}");
                assert_eq!(other.wgsl, plain.wgsl, "{lighting:?}");
            }
            // The per-pixel module is the plain one with the varying and the entry added.
            let pixel = compile(&graph, &lit_by(ParticleLighting::LitPerPixel)).unwrap();
            assert!(pixel.pixel_lit);
            assert_ne!(pixel.hash, plain.hash);
            let entry = particle_pixel_entry(false);
            assert_eq!(pixel.wgsl.matches(PARTICLE_PIXEL_VARYING_WGSL).count(), 1);
            assert_eq!(pixel.wgsl.matches(&entry).count(), 1);
            let without = pixel
                .wgsl
                .replace(PARTICLE_PIXEL_VARYING_WGSL, "")
                .replace(&entry, "");
            assert_eq!(without, plain.wgsl);
        }
        // Other domains ignore the option.
        let surface = crate::standard_material(MaterialDomain::Surface).graph;
        let a = compile(&surface, &options(ShaderVariant::Raster)).unwrap();
        let b = compile(&surface, &lit_by(ParticleLighting::LitPerPixel)).unwrap();
        assert_eq!((a.hash, b.pixel_lit), (b.hash, false));
    }

    #[test]
    fn the_pixel_varying_extends_the_particle_varying() {
        let fields = |wgsl: &str, head: &str| -> Vec<String> {
            block(wgsl, head)
                .lines()
                .skip(1)
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with("//"))
                .map(Into::into)
                .collect()
        };
        let mut want = fields(PARTICLE_VARYING_WGSL, "struct ParticleVarying {");
        assert_eq!(want.len(), 9);
        want.push("@location(8) tangent: vec4<f32>,".into());
        assert_eq!(
            fields(PARTICLE_PIXEL_VARYING_WGSL, "struct ParticlePixelVarying {"),
            want
        );
    }

    #[test]
    fn only_a_per_pixel_particle_reads_the_normal() {
        let warned = |lighting, pin: &str, value: Vec<f32>| {
            let mut graph = to_output(
                MaterialDomain::Particle,
                NodeOp::Constant { value },
                "out",
                pin,
            );
            let opacity = graph.add(NodeOp::Constant { value: vec![1.0] });
            graph.connect_output(opacity, "out", "opacity");
            let compiled = compile(&graph, &lit_by(lighting)).unwrap();
            let count = compiled
                .warnings
                .iter()
                .filter(|w| w.severity == Severity::Warning && w.message.contains(pin))
                .count();
            (count, compiled.uses_normal)
        };
        let tilt = || vec![0.6, 0.0, 0.8];
        for lighting in [
            ParticleLighting::Unlit,
            ParticleLighting::Lit,
            ParticleLighting::Volume,
            ParticleLighting::VolumeIsotropic,
        ] {
            assert_eq!(warned(lighting, "normal", tilt()).0, 1, "{lighting:?}");
        }
        let pixel = ParticleLighting::LitPerPixel;
        assert_eq!(warned(pixel, "normal", tilt()), (0, true));
        // It has no specular, so no roughness either.
        assert_eq!(warned(pixel, "roughness", vec![1.0]).0, 1);
        assert_eq!(warned(pixel, "metallic", vec![1.0]).0, 1);
    }

    #[test]
    fn the_pixel_entry_lights_first_and_matches_the_vertex_lit_one() {
        for uses_normal in [false, true] {
            let entry = particle_pixel_entry(uses_normal);
            let at = |text: &str| entry.find(text).unwrap_or_else(|| panic!("missing {text}"));
            // Before any branch, at the pixel the point projects to (the GEOM-27 fault).
            assert!(at("fwd_direct(") < at("if ("));
            assert!(at("fwd_ambient_irradiance(") < at("if ("));
            assert!(at("fwd_pixel_of(in.world)") < at("if ("));
            assert!(!entry.contains("discard"));
            assert!(!entry.contains("specular"));
            assert!(!entry.contains("in.lighting"));
            assert_eq!(entry.contains("mat_perturb_normal("), uses_normal);

            // The rest is `fs_material_particle`, line for line.
            let lines = |body: &str| -> BTreeSet<String> {
                body.lines().skip(1).map(|l| l.trim().to_string()).collect()
            };
            let pixel = lines(block(&entry, "fn fs_material_particle_lit("));
            let vertex = lines(block(PARTICLE_TEMPLATE_WGSL, "fn fs_material_particle("));
            let only_vertex: Vec<_> = vertex.difference(&pixel).cloned().collect();
            assert_eq!(
                only_vertex,
                [
                    "let lit = (u_mat.header.y & PARTICLE_LIT) != 0u;",
                    "let rgb = base * select(vec3<f32>(1.0), max(in.lighting, vec3<f32>(0.0)), \
                     lit) + emissive;",
                    "s.normal = normalize(in.normal);",
                ]
            );
        }
    }

    #[test]
    fn particle_data_frame_size() {
        // frame_size into the output's xy.
        let frame_size_to = |domain: MaterialDomain, pin: &str| {
            let mut graph = MaterialGraph::new(domain);
            let data = graph.add(NodeOp::ParticleData);
            let xyx = graph.add(NodeOp::Swizzle { mask: "xyx".into() });
            graph.connect(data, "frame_size", xyx, "x");
            graph.connect_output(xyx, "out", pin);
            graph
        };
        let compiled = compile(
            &frame_size_to(MaterialDomain::Particle, "emissive"),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        assert!(material_fn(&compiled.wgsl).contains("s.frame_size"));
        assert!(compiled.wgsl.contains("s.frame_size = in.frame_size;"));
        assert_eq!(
            NodeOp::ParticleData.output_names(),
            &["age", "random", "frame_blend", "frame_size"]
        );
        for domain in [MaterialDomain::Surface, MaterialDomain::Decal] {
            let graph = frame_size_to(domain, "base_color");
            let errors = compile(&graph, &options(ShaderVariant::Raster)).unwrap_err();
            assert!(
                errors
                    .iter()
                    .any(|d| d.is_error() && d.message.contains("material.particle_data")),
                "{domain:?}: {errors:?}"
            );
        }
        let surface = to_output(
            MaterialDomain::Surface,
            NodeOp::Constant { value: vec![1.0] },
            "out",
            "roughness",
        );
        let (raster, resolve) = both(&surface);
        for compiled in [&raster, &resolve] {
            assert!(compiled.wgsl.contains("s.frame_size = vec2<f32>(1.0);"));
        }
    }

    #[test]
    fn catalogue_lists_the_particle_nodes() {
        let catalogue = crate::catalogue();
        for (kind, outputs) in [
            ("material.vertex_color", &["rgba", "rgb", "a"][..]),
            (
                "material.particle_data",
                &["age", "random", "frame_blend", "frame_size"][..],
            ),
        ] {
            let desc = catalogue
                .iter()
                .find(|d| d.kind == kind)
                .unwrap_or_else(|| panic!("{kind}"));
            assert_eq!(desc.outputs, outputs);
            assert!(desc.inputs.is_empty());
        }
    }

    #[test]
    fn resolve_refuses_decal_and_particle() {
        for graph in [
            crate::standard_decal_material().graph,
            crate::standard_particle_material().graph,
        ] {
            assert!(matches!(
                graph.compile(&options(ShaderVariant::Resolve)),
                Err(crate::MaterialError::DomainNotBuilt(_))
            ));
            assert!(graph.compile(&options(ShaderVariant::Raster)).is_ok());
        }
    }

    // ---------- Terrain domain (MAT-10) ----------

    fn terrain_texture(map: crate::TerrainMap) -> MaterialGraph {
        to_output(
            MaterialDomain::Terrain,
            NodeOp::TerrainLayerTexture { map },
            "rgb",
            "base_color",
        )
    }

    #[test]
    fn the_standard_terrain_material_compiles_to_a_layer_function() {
        let material = crate::standard_terrain_material();
        let compiled = material
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        assert_eq!(compiled.domain, MaterialDomain::Terrain);
        let function = material_fn(&compiled.wgsl);
        assert!(function.starts_with(
            "fn evaluate_material(s: SurfaceContext, layer: MatTerrainLayer) -> MaterialOutput {"
        ));
        // Its three maps, each at the layer's uv with the layer's gradients.
        for map in 0..3 {
            assert!(
                function.contains(&format!(
                    "terrain_layer_texel({map}u, layer.index, layer.uv, layer.uv_dx, layer.uv_dy)"
                )),
                "{function}"
            );
        }
        assert_eq!(compiled.cost.texture_samples, 3);
        assert!(function.contains("layer.color") && function.contains("layer.roughness"));
        assert!(function.contains("out.height = "));
        // The module has the template, no scene group and no entry of its own.
        let wgsl = &compiled.wgsl;
        assert!(wgsl.contains("fn mat_terrain_gbuffer(") && wgsl.contains("fn gb_model_word("));
        assert!(!wgsl.contains("@group(1)") && !wgsl.contains("@group(2)"));
        assert!(!wgsl.contains("@fragment") && !wgsl.contains("@vertex"));
        assert!(wgsl.contains("@group(3) @binding(0) var<uniform> u_mat: MaterialParams;"));
    }

    // ---------- Foliage domain (TERR-21) ----------

    #[test]
    fn the_standard_foliage_material_compiles_to_gbuffer_and_depth_entries() {
        let material = crate::standard_foliage_material();
        let compiled = material
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        assert_eq!(compiled.domain, MaterialDomain::Foliage);
        let function = material_fn(&compiled.wgsl);
        // The plant's colour from the stage, the card map's alpha as the mask.
        assert!(function.contains("s.color"), "{function}");
        for pin in ["base_color", "opacity_mask", "alpha_cutoff", "roughness"] {
            assert!(function.contains(&format!("out.{pin} = ")), "{pin}");
        }
        let wgsl = &compiled.wgsl;
        assert!(wgsl.contains("struct FoliageVarying {") && wgsl.contains("fn gb_model_word("));
        // No scene group: group 1 and 2 are the stage's.
        assert!(!wgsl.contains("@group(1)") && !wgsl.contains("@group(2)"));
        assert!(!wgsl.contains("@vertex"));
        for entry in [FS_FOLIAGE, FS_FOLIAGE_DEPTH] {
            let at = wgsl.find(&format!("fn {entry}(")).expect(entry);
            let body = &wgsl[at..at + wgsl[at..].find("\n}\n").unwrap()];
            // The surface (and its screen differences) first, then the cut.
            let surface = body.find("mat_foliage_surface(in, front)").unwrap();
            let cut = body.find("if (m.opacity_mask < m.alpha_cutoff)").unwrap();
            assert!(surface < cut, "{body}");
        }
        assert!(wgsl.contains(
            "return mat_foliage_gbuffer(m, n, in.cur_clip, in.prev_clip, gb_model_word(0u, 64u));"
        ));
    }

    #[test]
    fn foliage_reads_the_surface_outputs_and_the_mask() {
        for pin in [
            "base_color",
            "normal",
            "roughness",
            "metallic",
            "emissive",
            "occlusion",
            "opacity_mask",
            "alpha_cutoff",
        ] {
            assert!(domain_reads(MaterialDomain::Foliage, pin), "{pin}");
        }
        for pin in ["opacity", "height", "density"] {
            assert!(!domain_reads(MaterialDomain::Foliage, pin), "{pin}");
        }
        // A connected pin foliage does not read warns.
        let mut graph = MaterialGraph::new(MaterialDomain::Foliage);
        let half = graph.add(NodeOp::Constant { value: vec![0.5] });
        graph.connect_output(half, "out", "opacity");
        let compiled = graph.compile(&options(ShaderVariant::Raster)).unwrap();
        assert!(compiled
            .warnings
            .iter()
            .any(|w| w.message.contains("does not use opacity")));
        // A normal map perturbs the stage's normal by screen differences (no stored tangent).
        let mut graph = MaterialGraph::new(MaterialDomain::Foliage);
        let n = graph.add(NodeOp::Constant {
            value: vec![0.0, 0.3, 0.9],
        });
        graph.connect_output(n, "out", "normal");
        let wgsl = graph.compile(&options(ShaderVariant::Raster)).unwrap().wgsl;
        assert!(wgsl.contains("let n = mat_perturb_normal(s, vec4<f32>(0.0), front, m.normal);"));
    }

    #[test]
    fn vertex_colour_reads_the_stage_in_foliage() {
        let graph = |domain| {
            let mut g = MaterialGraph::new(domain);
            let colour = g.add(NodeOp::VertexColor);
            g.connect_output(colour, "rgb", "base_color");
            g
        };
        let foliage = graph(MaterialDomain::Foliage)
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(material_fn(&foliage.wgsl).contains("out.base_color = s.color.rgb;"));
        // Elsewhere outside particles and UI it is white.
        let surface = graph(MaterialDomain::Surface)
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(!material_fn(&surface.wgsl).contains("s.color"));
    }

    #[test]
    fn foliage_takes_a_registered_shading_model() {
        let mut graph = crate::standard_foliage_material().graph;
        graph.shading_model = ShadingModelId(3);
        let mut opts = options(ShaderVariant::Raster);
        opts.shading_models = BTreeSet::from([ShadingModelId(3)]);
        let wgsl = graph.compile(&opts).unwrap().wgsl;
        assert!(wgsl.contains("gb_model_word(3u, 0u)"));
    }

    /// No other domain's module changed when the foliage domain was added: the standard opaque
    /// module hashes as it did before (cooked PSO payloads stay valid). If this fails, every
    /// material module's hash changed: say so loudly in the PR, since payloads must be cooked
    /// again.
    #[test]
    fn other_modules_hash_as_before() {
        let compiled = crate::standard_material(MaterialDomain::Surface)
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        println!("standard opaque module: {:?}", compiled.hash);
        assert_eq!(format!("{:?}", compiled.hash), STANDARD_OPAQUE_HASH);
    }

    /// Every standard material's module hash in both variants, recorded before REND-39 added
    /// virtual texture parameters and the `material.virtual_texture_sample` node. A graph that
    /// samples no virtual texture compiles to the same text, so its cooked pipelines stay
    /// valid; only graphs that use a virtual texture get new modules. If this fails, a change
    /// re-cooks PSO payloads: say so loudly in the PR.
    #[test]
    fn standard_modules_hash_as_before_virtual_textures() {
        let materials = [
            crate::standard_material(MaterialDomain::Surface),
            crate::standard_material(MaterialDomain::Masked),
            crate::standard_material(MaterialDomain::Translucent),
            crate::material::standard_decal_material(),
            crate::material::standard_particle_material(),
            crate::material::standard_particle_flipbook_material(),
            crate::material::standard_post_material(),
            crate::material::standard_ui_material(),
            crate::material::standard_volume_material(),
            crate::material::standard_foliage_material(),
            crate::material::standard_terrain_material(),
        ];
        let mut got = Vec::new();
        for material in &materials {
            for variant in [ShaderVariant::Raster, ShaderVariant::Resolve] {
                if variant == ShaderVariant::Resolve
                    && material.graph.domain != MaterialDomain::Surface
                {
                    continue;
                }
                let compiled = material.graph.compile(&options(variant)).unwrap();
                got.push(format!("{} {variant:?} {:?}", material.name, compiled.hash));
            }
        }
        let want = STANDARD_HASHES_BEFORE_VT;
        println!("{}", got.join("\n"));
        assert_eq!(got, want);
    }

    /// A surface graph whose base colour is a virtual texture sampled at UV0 and whose
    /// roughness is a second one's green, beside an ordinary texture parameter.
    fn vt_graph(domain: MaterialDomain) -> MaterialGraph {
        let mut graph = MaterialGraph::new(domain);
        graph.parameters = vec![
            ParameterDecl::texture("detail", TextureRef::Builtin(BuiltinTexture::White)),
            ParameterDecl::virtual_texture("ground", "terrain.ground"),
            ParameterDecl::virtual_texture("mask", "terrain.mask"),
        ];
        let ground = graph.add(NodeOp::Parameter {
            name: "ground".into(),
        });
        let sample = graph.add(NodeOp::VirtualTextureSample);
        graph.connect(ground, "out", sample, "texture");
        graph.connect_output(sample, "rgb", "base_color");
        let mask = graph.add(NodeOp::Parameter {
            name: "mask".into(),
        });
        let uv = graph.add(NodeOp::TexCoord);
        let tiled = graph.add(NodeOp::TilingOffset);
        graph.connect(uv, "out", tiled, "uv");
        let second = graph.add(NodeOp::VirtualTextureSample);
        graph.connect(mask, "out", second, "texture");
        graph.connect(tiled, "out", second, "uv");
        graph.connect_output(second, "g", "roughness");
        graph
    }

    #[test]
    fn card_capture_compiles_for_surface_and_masked_only() {
        for domain in [MaterialDomain::Surface, MaterialDomain::Masked] {
            let graph = crate::standard_material(domain).graph;
            let card = compile(&graph, &options(ShaderVariant::CardCapture)).unwrap();
            let raster = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert_eq!(card.variant, ShaderVariant::CardCapture);
            assert_ne!(card.hash, raster.hash);
            let wgsl = &card.wgsl;
            // The card's uniform at group 0, no view, scene or visible list; the material at 3.
            assert!(wgsl.contains("@group(0) @binding(0) var<uniform> u_card: CardCapture;"));
            assert!(wgsl.contains("var<private> u_view: ViewUniforms;"));
            for absent in [
                "@group(1)",
                "@group(2)",
                "fn mat_gbuffer",
                "fn instance_tint",
            ] {
                assert!(!wgsl.contains(absent), "{absent}");
            }
            assert!(wgsl.contains(&format!("fn {VS_CARD}(")));
            assert!(wgsl.contains(&format!("fn {FS_CARD}(")));
            assert_eq!(
                wgsl.contains("discard"),
                domain == MaterialDomain::Masked,
                "{domain:?}"
            );
            // The same graph walk as the raster variant.
            let body = |w: &str| {
                let start = w.find("fn evaluate_material").unwrap();
                w[start..start + w[start..].find("\n}").unwrap()].to_string()
            };
            assert_eq!(body(wgsl), body(&raster.wgsl));
        }
        for domain in [
            MaterialDomain::Translucent,
            MaterialDomain::Decal,
            MaterialDomain::Particle,
            MaterialDomain::PostProcess,
        ] {
            let graph = MaterialGraph::new(domain);
            let errors = compile(&graph, &options(ShaderVariant::CardCapture)).unwrap_err();
            assert!(
                errors.iter().any(|d| d.message.contains("no card capture")),
                "{domain:?}: {errors:?}"
            );
            assert!(matches!(
                graph.compile(&options(ShaderVariant::CardCapture)),
                Err(crate::MaterialError::DomainNotBuilt(_))
            ));
        }
    }

    /// The card-capture variant (LGT-43) is a module of its own: every standard module's raster
    /// and resolve text and hash are what they were (`STANDARD_OPAQUE_HASH` and
    /// `standard_modules_hash_as_before_virtual_textures` pin them), and a graph sampling a
    /// virtual texture writes no feedback from a card (no pixel of a view).
    #[test]
    fn the_card_variant_leaves_every_raster_and_resolve_module_unchanged() {
        let compiled = crate::standard_material(MaterialDomain::Surface)
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert_eq!(format!("{:?}", compiled.hash), STANDARD_OPAQUE_HASH);
        assert!(!compiled.wgsl.contains("u_card"));
        let card = compile(
            &vt_graph(MaterialDomain::Surface),
            &options(ShaderVariant::CardCapture),
        )
        .unwrap();
        assert!(
            !card.wgsl.contains("mat_vt_px = "),
            "no pixel to write feedback for"
        );
        assert!(
            card.wgsl.contains("dpdx("),
            "implicit derivatives, as the raster"
        );
    }

    #[test]
    fn virtual_texture_graphs_bind_after_the_samplers_and_write_feedback_from_the_entry() {
        let graph = vt_graph(MaterialDomain::Surface);
        let raster = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        let resolve = compile(&graph, &options(ShaderVariant::Resolve)).unwrap();
        assert_eq!(raster.layout.virtual_textures, 2);
        assert_eq!(raster.layout.virtual_texture_binding(), 3);
        for (compiled, pixel, gradient) in [
            (&raster, "mat_vt_px = vec2<u32>(in.clip.xy);", "dpdx("),
            (
                &resolve,
                "mat_vt_px = vec2<u32>(pos.xy);",
                "mat_vt_sample_0(s.uv, ",
            ),
        ] {
            let wgsl = &compiled.wgsl;
            for line in [
                "@group(3) @binding(2) var mat_tex_0: texture_2d<f32>;",
                "@group(3) @binding(3) var mat_vt_samp: sampler;",
                "@group(3) @binding(4) var<storage, read_write> mat_vt_feedback: VtFeedbackBuffer;",
                "@group(3) @binding(5) var<uniform> mat_vt_params_0: VtParams;",
                "@group(3) @binding(6) var mat_vt_table_0: texture_2d<u32>;",
                "@group(3) @binding(7) var mat_vt_atlas_0: texture_2d<f32>;",
                "@group(3) @binding(10) var mat_vt_atlas_1: texture_2d<f32>;",
                "    if (h.frame % 2u != k) {",
                pixel,
                gradient,
            ] {
                assert!(wgsl.contains(line), "{:?}: {line}", compiled.variant);
            }
            assert!(wgsl.contains("fn vt_sample_lod("));
            assert!(wgsl.contains("fn vt_feedback_slot("));
            assert_eq!(compiled.cost.texture_samples, 4);
        }
        // The resolve's gradients come from the chain rule, never the screen.
        assert!(!resolve.wgsl.contains("dpdx("));
        let layout = crate::shader::material_layout_desc(&raster.layout);
        assert_eq!(layout.entries.len(), 3 + 2 + 2 * 3);
        assert_eq!(
            layout.entries[4].ty,
            euc_rhi::BindingType::STORAGE_RW,
            "the feedback buffer"
        );
        assert!(layout
            .entries
            .iter()
            .all(|e| e.binding < 2 || e.visibility == euc_rhi::ShaderStages::FRAGMENT));
    }

    /// REND-45: the `vt_residency` debug variant changes only virtual texture modules. A
    /// standard module compiles to REND-39's hashes with the flag on or off; a virtual texture
    /// module without the flag is REND-41's text (the golden below), and with it gains the
    /// classifier in each sample and nothing else.
    #[test]
    fn the_residency_variant_changes_only_virtual_texture_modules() {
        for material in [
            crate::standard_material(MaterialDomain::Surface),
            crate::standard_material(MaterialDomain::Masked),
            crate::standard_material(MaterialDomain::Translucent),
        ] {
            for variant in [ShaderVariant::Raster, ShaderVariant::Resolve] {
                if variant == ShaderVariant::Resolve
                    && material.graph.domain != MaterialDomain::Surface
                {
                    continue;
                }
                let plain = material.graph.compile(&options(variant)).unwrap();
                let debug = material
                    .graph
                    .compile(&CompileOptions {
                        vt_residency: true,
                        ..options(variant)
                    })
                    .unwrap();
                assert_eq!(plain.hash, debug.hash, "{} {variant:?}", material.name);
            }
        }
        let mut got = Vec::new();
        for (domain, variant) in [
            (MaterialDomain::Surface, ShaderVariant::Raster),
            (MaterialDomain::Surface, ShaderVariant::Resolve),
            (MaterialDomain::Masked, ShaderVariant::Raster),
            (MaterialDomain::Translucent, ShaderVariant::Raster),
        ] {
            let graph = vt_graph(domain);
            let plain = compile(&graph, &options(variant)).unwrap();
            assert!(!plain.wgsl.contains("residency"));
            got.push(format!("{domain:?} {variant:?} {:?}", plain.hash));
            let debug = compile(
                &graph,
                &CompileOptions {
                    vt_residency: true,
                    ..options(variant)
                },
            )
            .unwrap();
            assert_ne!(plain.hash, debug.hash);
            assert!(debug.wgsl.contains("fn vt_residency_class("));
            assert_eq!(
                debug
                    .wgsl
                    .matches("mat_vt_residency(vt_residency_class(mat_vt_params_")
                    .count(),
                2,
                "one classifier a virtual texture"
            );
            // Every line of the plain module is in the variant, in order: it only adds.
            let mut debug_lines = debug.wgsl.lines();
            for line in plain.wgsl.lines() {
                assert!(
                    debug_lines.any(|l| l == line),
                    "{domain:?} {variant:?}: `{line}` is not in the variant"
                );
            }
        }
        println!("{}", got.join("\n"));
        assert_eq!(got, VT_HASHES_REND_41);
    }

    /// REND-41: each virtual texture sample takes its footprint once, writes feedback and the
    /// residency class at the footprint's level (the minor axis's), and returns the
    /// anisotropic average.
    #[test]
    fn virtual_texture_modules_sample_through_the_footprint() {
        for variant in [ShaderVariant::Raster, ShaderVariant::Resolve] {
            let wgsl = compile(&vt_graph(MaterialDomain::Surface), &options(variant))
                .unwrap()
                .wgsl;
            for k in 0..2 {
                for line in [
                    format!("    let f = vt_footprint(mat_vt_params_{k}, ddx, ddy);"),
                    "    let lod = f.lod;".to_string(),
                    format!("    mat_vt_write(mat_vt_params_{k}, uv, lod, {k}u);"),
                    format!("    return vt_sample_footprint(mat_vt_params_{k}, mat_vt_table_{k}, mat_vt_atlas_{k}, mat_vt_samp, uv, f);"),
                ] {
                    assert!(wgsl.contains(&line), "{variant:?}: {line}");
                }
            }
            assert!(wgsl.contains("fn vt_footprint("));
            assert!(wgsl.contains("    anisotropy: u32,"));
        }
    }

    #[test]
    fn only_the_entries_of_virtual_texture_modules_name_a_pixel() {
        // A masked module's shadow entry evaluates the material too, but names no pixel: the
        // sentinel in `mat_vt_px` keeps it from writing feedback.
        let masked = compile(
            &vt_graph(MaterialDomain::Masked),
            &options(ShaderVariant::Raster),
        )
        .unwrap()
        .wgsl;
        assert_eq!(masked.matches("mat_vt_px = ").count(), 1);
        assert!(masked.contains("var<private> mat_vt_px: vec2<u32> = vec2<u32>(4294967295u"));
        let translucent = compile(
            &vt_graph(MaterialDomain::Translucent),
            &options(ShaderVariant::Raster),
        )
        .unwrap()
        .wgsl;
        assert_eq!(translucent.matches("mat_vt_px = ").count(), 1);
        // Without a virtual texture parameter, nothing of it is in the module.
        let plain = crate::standard_material(MaterialDomain::Surface)
            .graph
            .compile(&options(ShaderVariant::Resolve))
            .unwrap()
            .wgsl;
        assert!(!plain.contains("mat_vt") && !plain.contains("VtParams"));
    }

    #[test]
    fn virtual_textures_are_refused_outside_the_surface_domains() {
        for domain in [
            MaterialDomain::Decal,
            MaterialDomain::Terrain,
            MaterialDomain::Particle,
            MaterialDomain::PostProcess,
            MaterialDomain::Ui,
            MaterialDomain::Volume,
            MaterialDomain::Foliage,
        ] {
            let errors = compile(&vt_graph(domain), &options(ShaderVariant::Raster)).unwrap_err();
            assert!(
                errors
                    .iter()
                    .any(|d| d.message.contains("virtual texture parameters are only")),
                "{domain:?}: {errors:?}"
            );
        }
        // A virtual texture input takes only a virtual texture parameter.
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        graph.parameters = vec![ParameterDecl::texture(
            "albedo",
            TextureRef::Builtin(BuiltinTexture::White),
        )];
        let albedo = graph.add(NodeOp::Parameter {
            name: "albedo".into(),
        });
        let sample = graph.add(NodeOp::VirtualTextureSample);
        graph.connect(albedo, "out", sample, "texture");
        graph.connect_output(sample, "rgb", "base_color");
        assert!(compile(&graph, &options(ShaderVariant::Raster)).is_err());
        // And it needs one.
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        let sample = graph.add(NodeOp::VirtualTextureSample);
        graph.connect_output(sample, "rgb", "base_color");
        assert!(compile(&graph, &options(ShaderVariant::Raster)).is_err());
    }

    /// Virtual texture modules (`vt_graph`) as REND-41 compiles them, sampling through the
    /// footprint. REND-41 changed them on purpose (a re-cook of virtual texture modules only):
    /// REND-39's, recorded on `main` at `74503c1`, were Surface Raster 16870112941165692382,
    /// Surface Resolve 18156288900439733033, Masked Raster 2691844741084243192 and Translucent
    /// Raster 1992296634963076793. The residency variant still adds to them without changing
    /// them (`the_residency_variant_changes_only_virtual_texture_modules`).
    /// REND-48 changed them again with every module that reads the GPU scene (the scene's
    /// tables packed into one binding, a re-cook of those modules): REND-41's were Surface Raster
    /// 15298358762972360387, Surface Resolve 10938302932059688570, Masked Raster
    /// 2566757039906239923 and Translucent Raster 5635519547997234740.
    /// LGT-56 changed the translucent one, on purpose, with every module that reads the forward
    /// light (the sky's reflection spreads by roughness): it was 1954117857619770797.
    /// REND-59 changed them again with every module (the view block gained the view's fades).
    /// REND-66 and MAT-25 changed them again with every module: see `STANDARD_HASHES_BEFORE_VT`.
    const VT_HASHES_REND_41: [&str; 4] = [
        "Surface Raster ContentHash(9660453025941897120)",
        "Surface Resolve ContentHash(4312577586215764018)",
        "Masked Raster ContentHash(4418031074341916322)",
        "Translucent Raster ContentHash(10855838330341267111)",
    ];

    /// Recorded on `main` at `f99f2c5`, before REND-39 (`standard_modules_hash_as_before_virtual_textures`).
    /// REND-48 changed the five modules that read the GPU scene, on purpose (the scene's tables
    /// packed into one binding, so those pipelines are cooked again); the other seven are as
    /// recorded. They were opaque Raster 11155015131173919928, opaque Resolve
    /// 9307924111206687338, masked 4089439615912746946, translucent 9833956307634045834 and
    /// decal 5541705431166228560.
    /// LGT-56 changed the three that read the forward light, on purpose (the sky's reflection
    /// spreads by roughness, so those pipelines are cooked again): they were translucent
    /// 12730114573874445175, particle 3947866247421288849 and particle_flipbook
    /// 2142105916575439894.
    /// REND-59 changed all twelve, on purpose: every module holds the view block, which gained
    /// the near and sight fades.
    /// REND-66, MAT-25 and UI-46 changed all twelve, on purpose. Every module gained the lens
    /// shift's `view_lens` and `view_centred` (particle and translucent ones use it) and the
    /// material header's `mat_keeps_normal`; surface ones (opaque, masked, translucent) write its model
    /// word in the emissive target's alpha and can keep a back face's normal; the UI one clips
    /// to rounded corners. A diff of the twelve modules before and after shows nothing else.
    /// ENV-35 changed foliage alone, on purpose: its model word says that no puddle lies on it. It
    /// was 5713767471136691348.
    const STANDARD_HASHES_BEFORE_VT: [&str; 12] = [
        "standard.opaque Raster ContentHash(4851558184392409367)",
        "standard.opaque Resolve ContentHash(10851228329411148978)",
        "standard.masked Raster ContentHash(15354622243955037053)",
        "standard.translucent Raster ContentHash(13625823050445179249)",
        "standard.decal Raster ContentHash(5454806281589366971)",
        "standard.particle Raster ContentHash(1782192945058475433)",
        "standard.particle_flipbook Raster ContentHash(17812755162589875630)",
        "standard.post Raster ContentHash(3858334359480215664)",
        "standard.ui Raster ContentHash(7153226559036862813)",
        "standard.volume Raster ContentHash(16077330712902400683)",
        "standard.foliage Raster ContentHash(11443625382182211740)",
        "standard.terrain Raster ContentHash(5396310197115702833)",
    ];

    #[test]
    fn terrain_modules_take_no_implicit_derivative() {
        // A plain texture parameter read at the surface's uv, scaled: explicit gradients by
        // the chain rule, as in the resolve variant.
        let mut graph = MaterialGraph::new(MaterialDomain::Terrain);
        graph.parameters = vec![crate::ParameterDecl::texture(
            "macro_map",
            crate::TextureRef::Builtin(crate::BuiltinTexture::White),
        )];
        let texture = graph.add(NodeOp::Parameter {
            name: "macro_map".into(),
        });
        let uv = graph.add(NodeOp::TexCoord);
        let scale = graph.add(NodeOp::Constant { value: vec![0.25] });
        let scaled = graph.add(NodeOp::Multiply);
        graph.connect(uv, "out", scaled, "a");
        graph.connect(scale, "out", scaled, "b");
        let sample = graph.add(NodeOp::TextureSample);
        graph.connect(texture, "out", sample, "texture");
        graph.connect(scaled, "out", sample, "uv");
        graph.connect_output(sample, "rgb", "base_color");
        // And a layer map at twice the layer's uv.
        let layer = graph.add(NodeOp::TerrainLayer);
        let two = graph.add(NodeOp::Constant { value: vec![2.0] });
        let doubled = graph.add(NodeOp::Multiply);
        graph.connect(layer, "uv", doubled, "a");
        graph.connect(two, "out", doubled, "b");
        let map = graph.add(NodeOp::TerrainLayerTexture {
            map: crate::TerrainMap::Surface,
        });
        graph.connect(doubled, "out", map, "uv");
        graph.connect_output(map, "a", "height");
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        let function = material_fn(&compiled.wgsl);
        assert!(function.contains("textureSampleGrad(mat_tex_0, mat_sampler,"));
        assert!(function.contains("s.uv_dx") && function.contains("layer.uv_dx"));
        for implicit in ["textureSample(", "dpdx", "dpdy", "fwidth"] {
            assert!(!compiled.wgsl.contains(implicit), "{implicit}");
        }
    }

    #[test]
    fn terrain_nodes_are_refused_outside_the_terrain_domain() {
        for domain in [
            MaterialDomain::Surface,
            MaterialDomain::Decal,
            MaterialDomain::Particle,
        ] {
            for (op, out, kind) in [
                (NodeOp::TerrainLayer, "color", "material.terrain_layer"),
                (
                    NodeOp::TerrainLayerTexture {
                        map: crate::TerrainMap::Normal,
                    },
                    "rgb",
                    "material.terrain_layer_texture",
                ),
            ] {
                let graph = to_output(domain, op, out, "base_color");
                let errors = compile(&graph, &options(ShaderVariant::Raster)).unwrap_err();
                assert!(
                    errors
                        .iter()
                        .any(|d| d.is_error() && d.node.is_some() && d.message.contains(kind)),
                    "{domain:?}: {errors:?}"
                );
            }
        }
        assert!(compile(
            &terrain_texture(crate::TerrainMap::BaseColor),
            &options(ShaderVariant::Raster)
        )
        .is_ok());
    }

    #[test]
    fn terrain_reads_height_and_other_domains_warn_on_it() {
        let height = |domain| {
            to_output(
                domain,
                NodeOp::Constant { value: vec![0.75] },
                "out",
                "height",
            )
        };
        let terrain = compile(
            &height(MaterialDomain::Terrain),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        assert!(terrain.warnings.is_empty());
        assert!(material_fn(&terrain.wgsl).contains("out.height = 0.75"));
        let surface = compile(
            &height(MaterialDomain::Surface),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        assert!(surface
            .warnings
            .iter()
            .any(|w| w.message.contains("does not use height")));
        assert!(material_fn(&surface.wgsl).contains("out.height = 0.5"));
        // Terrain has no emission and no opacity.
        for pin in ["emissive", "opacity", "opacity_mask"] {
            let graph = to_output(
                MaterialDomain::Terrain,
                NodeOp::Constant { value: vec![1.0] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled
                    .warnings
                    .iter()
                    .any(|w| w.message.contains(&format!("does not use {pin}"))),
                "{pin}"
            );
        }
    }

    #[test]
    fn a_terrain_sample_through_an_underived_node_warns_and_takes_the_finest_mip() {
        // The uv comes out of another map's texels: a dependent read.
        let mut graph = MaterialGraph::new(MaterialDomain::Terrain);
        let first = graph.add(NodeOp::TerrainLayerTexture {
            map: crate::TerrainMap::Normal,
        });
        let second = graph.add(NodeOp::TerrainLayerTexture {
            map: crate::TerrainMap::BaseColor,
        });
        graph.connect(first, "rgb", second, "uv");
        graph.connect_output(second, "rgb", "base_color");
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        assert!(compiled.warnings.iter().any(
            |w| w.message.starts_with("terrain layer:") && w.message.contains("zero gradients")
        ));
        assert!(material_fn(&compiled.wgsl).contains("vec2<f32>(0.0), vec2<f32>(0.0))"));
    }

    #[test]
    fn terrain_has_no_resolve_and_the_catalogue_lists_its_nodes() {
        let graph = crate::standard_terrain_material().graph;
        assert!(matches!(
            graph.compile(&options(ShaderVariant::Resolve)),
            Err(crate::MaterialError::DomainNotBuilt(_))
        ));
        let kinds: Vec<_> = crate::catalogue().iter().map(|d| d.kind).collect();
        assert!(kinds.contains(&"material.terrain_layer"));
        assert!(kinds.contains(&"material.terrain_layer_texture"));
        let text = graph.to_ron().unwrap();
        assert_eq!(MaterialGraph::from_ron(&text).unwrap(), graph);
        assert!(MaterialDomain::Terrain.is_built() && MaterialDomain::Terrain.is_drawn());
        assert!(MaterialDomain::Terrain.is_staged() && !MaterialDomain::Terrain.is_deferred());
        assert!(!MaterialDomain::Custom(3).is_built());
    }

    // ---------- Post-process domain (MAT-17) ----------

    #[test]
    fn the_standard_post_material_passes_the_scene_through() {
        let compiled = crate::standard_post_material()
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        assert_eq!(compiled.domain, MaterialDomain::PostProcess);
        let function = material_fn(&compiled.wgsl);
        assert!(
            function.contains("textureSampleLevel(post_color, post_sampler, s.uv, 0.0)"),
            "{function}"
        );
        assert!(function.contains("out.emissive = n1.rgb;"), "{function}");
        assert!(function.contains("out.opacity = 1.0"), "{function}");
        assert_eq!(compiled.cost.texture_samples, 1);
        // The template's entries, and no G-buffer write.
        let wgsl = &compiled.wgsl;
        for entry in [VS_POST, FS_POST] {
            assert!(wgsl.contains(&format!("fn {entry}(")), "{entry}");
        }
        assert!(!wgsl.contains("fn mat_gbuffer("));
    }

    #[test]
    fn post_nodes_are_refused_outside_the_post_domain() {
        for domain in [
            MaterialDomain::Surface,
            MaterialDomain::Translucent,
            MaterialDomain::Decal,
            MaterialDomain::Particle,
            MaterialDomain::Terrain,
        ] {
            for (op, out, kind) in [
                (NodeOp::SceneColor, "rgb", "material.scene_color"),
                (NodeOp::SceneDepth, "linear", "material.scene_depth"),
                (NodeOp::Screen, "texel", "material.screen"),
            ] {
                // Through one component into base colour, which each of these domains reads.
                let mut graph = MaterialGraph::new(domain);
                let node = graph.add(op);
                let x = graph.add(NodeOp::Swizzle { mask: "x".into() });
                graph.connect(node, out, x, "x");
                graph.connect_output(x, "out", "base_color");
                let errors = compile(&graph, &options(ShaderVariant::Raster)).unwrap_err();
                assert!(
                    errors.iter().any(|d| d.is_error()
                        && d.node.is_some()
                        && d.message
                            .contains(&format!("{kind} is only in the post-process"))),
                    "{domain:?}: {errors:?}"
                );
            }
        }
        // In the domain, each reads what its outputs say.
        let depth = compile(
            &to_output(
                MaterialDomain::PostProcess,
                NodeOp::SceneDepth,
                "linear",
                "opacity",
            ),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        let function = material_fn(&depth.wgsl);
        assert!(function.contains("mat_post_raw_depth(s.uv)"), "{function}");
        assert!(
            function.contains("mat_post_view_depth(s.uv, n1)"),
            "{function}"
        );
        let screen = compile(
            &to_output(
                MaterialDomain::PostProcess,
                NodeOp::Screen,
                "size",
                "opacity",
            ),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        let function = material_fn(&screen.wgsl);
        assert!(
            function
                .lines()
                .any(|l| l.contains("out.opacity = ") && l.contains("mat_post_size()")),
            "{function}"
        );
        let kinds: Vec<_> = crate::catalogue().iter().map(|d| d.kind).collect();
        for kind in [
            "material.scene_color",
            "material.scene_depth",
            "material.screen",
        ] {
            assert!(kinds.contains(&kind), "{kind}");
        }
    }

    #[test]
    fn post_reads_emissive_and_opacity_and_warns_on_the_rest() {
        for pin in [
            "base_color",
            "roughness",
            "metallic",
            "occlusion",
            "height",
            "normal",
        ] {
            let graph = to_output(
                MaterialDomain::PostProcess,
                NodeOp::Constant { value: vec![0.5] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled
                    .warnings
                    .iter()
                    .any(|w| w.message == format!("the postprocess domain does not use {pin}")),
                "{pin}: {:?}",
                compiled.warnings
            );
        }
        for pin in ["emissive", "opacity"] {
            let graph = to_output(
                MaterialDomain::PostProcess,
                NodeOp::Constant { value: vec![0.25] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(compiled.warnings.is_empty(), "{pin}");
            assert!(material_fn(&compiled.wgsl).contains(&format!("out.{pin} = ")));
        }
    }

    #[test]
    fn post_modules_have_no_scene_group_and_no_resolve() {
        let graph = crate::standard_post_material().graph;
        let compiled = graph.compile(&options(ShaderVariant::Raster)).unwrap();
        assert!(!compiled.wgsl.contains("var<storage, read> transforms"));
        assert!(compiled
            .wgsl
            .contains("@group(1) @binding(0) var post_color: texture_2d<f32>;"));
        assert!(matches!(
            graph.compile(&options(ShaderVariant::Resolve)),
            Err(crate::MaterialError::DomainNotBuilt(_))
        ));
        let domain = MaterialDomain::PostProcess;
        assert!(domain.is_built() && domain.is_drawn() && domain.is_caller_drawn());
        assert!(!domain.is_staged() && !domain.is_deferred());
        let text = graph.to_ron().unwrap();
        assert_eq!(MaterialGraph::from_ron(&text).unwrap(), graph);
    }

    // ---------- UI domain (MAT-18) ----------

    #[test]
    fn the_standard_ui_material_reads_its_image_and_tint() {
        let compiled = crate::standard_ui_material()
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        assert_eq!(compiled.domain, MaterialDomain::Ui);
        let function = material_fn(&compiled.wgsl);
        assert!(
            function.contains("textureSample(mat_tex_0, mat_sampler, s.uv)"),
            "{function}"
        );
        // The tint is the quad's colour here, not white.
        assert!(function.contains("s.color"), "{function}");
        assert!(function.contains("out.base_color = ") && function.contains("out.opacity = "));
        assert_eq!(compiled.cost.texture_samples, 1);
        for entry in [VS_UI, FS_UI] {
            assert!(compiled.wgsl.contains(&format!("fn {entry}(")), "{entry}");
        }
        // Outside the particle and UI domains the vertex colour is still white.
        let surface = compile(
            &to_output(
                MaterialDomain::Surface,
                NodeOp::VertexColor,
                "rgb",
                "base_color",
            ),
            &options(ShaderVariant::Raster),
        )
        .unwrap();
        assert!(!material_fn(&surface.wgsl).contains("s.color"));
    }

    #[test]
    fn ui_reads_base_color_and_opacity_and_warns_on_the_rest() {
        for pin in [
            "emissive",
            "roughness",
            "metallic",
            "occlusion",
            "height",
            "normal",
        ] {
            let graph = to_output(
                MaterialDomain::Ui,
                NodeOp::Constant { value: vec![0.5] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled
                    .warnings
                    .iter()
                    .any(|w| w.message == format!("the ui domain does not use {pin}")),
                "{pin}: {:?}",
                compiled.warnings
            );
        }
        for pin in ["base_color", "opacity"] {
            let graph = to_output(
                MaterialDomain::Ui,
                NodeOp::Constant { value: vec![0.25] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(compiled.warnings.is_empty(), "{pin}");
        }
    }

    #[test]
    fn ui_modules_bind_no_view() {
        let graph = crate::standard_ui_material().graph;
        let compiled = graph.compile(&options(ShaderVariant::Raster)).unwrap();
        let wgsl = &compiled.wgsl;
        // Group 0 is the UI's globals; the view is private, so helpers that name it compile.
        assert!(wgsl.contains("var<private> u_view: ViewUniforms;"));
        assert!(!wgsl.contains("var<uniform> u_view"));
        assert!(wgsl.contains("@group(0) @binding(0) var<uniform> u_ui: MatUiGlobals;"));
        assert!(!wgsl.contains("var<storage, read> transforms"));
        assert!(!wgsl.contains("@group(1)") && !wgsl.contains("@group(2)"));
        assert!(matches!(
            graph.compile(&options(ShaderVariant::Resolve)),
            Err(crate::MaterialError::DomainNotBuilt(_))
        ));
        let domain = MaterialDomain::Ui;
        assert!(domain.is_built() && domain.is_drawn() && domain.is_caller_drawn());
        assert!(!domain.is_staged() && !domain.is_deferred());
        // Other domains keep the view's uniform.
        let surface = crate::standard_material(MaterialDomain::Surface)
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(surface
            .wgsl
            .contains("@group(0) @binding(0) var<uniform> u_view: ViewUniforms;"));
    }

    // ---------- Volume domain (MAT-16) ----------

    #[test]
    fn the_standard_volume_material_compiles_to_a_medium() {
        let compiled = crate::standard_volume_material()
            .graph
            .compile(&options(ShaderVariant::Raster))
            .unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        assert_eq!(compiled.domain, MaterialDomain::Volume);
        let function = material_fn(&compiled.wgsl);
        for pin in ["density", "base_color", "emissive"] {
            assert!(
                function
                    .lines()
                    .any(|l| l.starts_with(&format!("    out.{pin} = "))
                        && l.contains("u_mat.rows[")),
                "{pin}: {function}"
            );
        }
        // The template's functions, no scene group, and no entry of its own.
        let wgsl = &compiled.wgsl;
        assert!(wgsl.contains("fn mat_volume_medium(") && wgsl.contains("fn mat_volume_add("));
        assert!(!wgsl.contains("@group(1)") && !wgsl.contains("@group(2)"));
        assert!(!wgsl.contains("@compute") && !wgsl.contains("@fragment"));
        let domain = MaterialDomain::Volume;
        assert!(domain.is_built() && domain.is_drawn() && domain.is_staged());
        assert!(domain.is_caller_drawn() && !domain.is_deferred());
        assert!(matches!(
            crate::standard_volume_material()
                .graph
                .compile(&options(ShaderVariant::Resolve)),
            Err(crate::MaterialError::DomainNotBuilt(_))
        ));
    }

    #[test]
    fn volume_reads_density_albedo_and_emission_and_other_domains_warn_on_density() {
        for pin in ["density", "base_color", "emissive"] {
            let graph = to_output(
                MaterialDomain::Volume,
                NodeOp::Constant { value: vec![0.25] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled.warnings.is_empty(),
                "{pin}: {:?}",
                compiled.warnings
            );
        }
        for pin in ["roughness", "opacity", "normal", "occlusion"] {
            let graph = to_output(
                MaterialDomain::Volume,
                NodeOp::Constant { value: vec![0.25] },
                "out",
                pin,
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled
                    .warnings
                    .iter()
                    .any(|w| w.message == format!("the volume domain does not use {pin}")),
                "{pin}"
            );
        }
        for domain in [
            MaterialDomain::Surface,
            MaterialDomain::Terrain,
            MaterialDomain::PostProcess,
        ] {
            let graph = to_output(
                domain,
                NodeOp::Constant { value: vec![0.25] },
                "out",
                "density",
            );
            let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
            assert!(
                compiled
                    .warnings
                    .iter()
                    .any(|w| w.message.ends_with("does not use density")),
                "{domain:?}"
            );
            // Every module carries the field, at its default.
            assert!(material_fn(&compiled.wgsl).contains("out.density = 0.0"));
        }
    }

    #[test]
    fn volume_modules_take_no_derivative() {
        let mut graph = MaterialGraph::new(MaterialDomain::Volume);
        graph.parameters = vec![crate::ParameterDecl::texture(
            "noise",
            crate::TextureRef::Builtin(crate::BuiltinTexture::White),
        )];
        let noise = texture(&mut graph, "noise");
        let position = graph.add(NodeOp::WorldPosition);
        let xz = graph.add(NodeOp::Swizzle { mask: "xz".into() });
        graph.connect(position, "out", xz, "x");
        let sample = sample(&mut graph, Some((xz, "out")));
        graph.connect(noise, "out", sample, "texture");
        graph.connect_output(sample, "r", "density");
        let compiled = compile(&graph, &options(ShaderVariant::Raster)).unwrap();
        assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        let function = material_fn(&compiled.wgsl);
        assert!(
            function.contains("textureSampleLevel(mat_tex_0, mat_sampler, "),
            "{function}"
        );
        assert!(!function.contains("textureSample(") && !function.contains("textureSampleGrad("));
        // Nothing in the module takes a screen derivative.
        for derivative in ["dpdx(", "dpdy(", "fwidth("] {
            assert!(!compiled.wgsl.contains(derivative), "{derivative}");
        }
    }
}
