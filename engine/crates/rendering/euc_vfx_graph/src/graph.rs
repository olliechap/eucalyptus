//! The graph model (`.mvfx` version 2): an effect's emitters, each a list of module nodes in the
//! stages they run in, with inputs that are constants or the effect's user parameters.
//!
//! [`VfxGraph::lower`] turns a graph into the module list the runtime's shared kernel reads
//! ([`VfxSystem`]), with every user parameter at its default. Fused kernels per effect, links
//! between module outputs and parameters set on running instances arrive with the compiler
//! (VFX-04).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::flipbook::{FlipbookEnd, FlipbookMode};
use crate::v1::{
    material_name_ok, CompiledSystem, EmitterDesc, EmitterModule, MeshShape, SpriteBlend,
    VfxAssetError, VfxCategory, VfxDeterminism, VfxSystem,
};
use crate::{ModuleDesc, ModuleRegistry};

/// The graph format's version.
pub const GRAPH_VERSION: u32 = 2;

/// Where in a particle's life a module runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Stage {
    /// How many particles start, and when.
    Spawn,
    /// A new particle's starting attributes.
    Init,
    /// Every step of a particle's life.
    Update,
    /// How particles draw.
    Render,
}

impl Stage {
    pub const ALL: [Stage; 4] = [Stage::Spawn, Stage::Init, Stage::Update, Stage::Render];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Spawn => "Spawn",
            Stage::Init => "Init",
            Stage::Update => "Update",
            Stage::Render => "Render",
        }
    }
}

/// Which side owns a parameter: the effect's author or caller (`User`), the engine (`System`:
/// time, delta, the effect's transform), the emitter (age, spawn count) or each particle (its
/// attributes). Graphs declare only user parameters; the others are the compiler's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParamScope {
    User,
    System,
    Emitter,
    Particle,
}

/// The type of a parameter or module input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParamType {
    Float,
    Int,
    Bool,
    Vec3,
    Color,
    /// A size curve over normalised age: up to four `(t, value)` keys.
    Curve,
    /// A colour curve over normalised age: up to four `(t, rgba)` keys.
    ColorCurve,
    /// One of a module's named choices.
    Choice,
    /// A Particle-domain material instance's name; empty for none.
    Material,
}

/// A value of a parameter or module input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParamValue {
    Float(f32),
    Int(i64),
    Bool(bool),
    Vec3((f32, f32, f32)),
    Color((f32, f32, f32, f32)),
    Curve(Vec<(f32, f32)>),
    ColorCurve(Vec<(f32, (f32, f32, f32, f32))>),
    Choice(String),
    /// A Particle-domain material instance's name; "" means none.
    Material(String),
}

impl ParamValue {
    pub fn ty(&self) -> ParamType {
        match self {
            ParamValue::Float(_) => ParamType::Float,
            ParamValue::Int(_) => ParamType::Int,
            ParamValue::Bool(_) => ParamType::Bool,
            ParamValue::Vec3(_) => ParamType::Vec3,
            ParamValue::Color(_) => ParamType::Color,
            ParamValue::Curve(_) => ParamType::Curve,
            ParamValue::ColorCurve(_) => ParamType::ColorCurve,
            ParamValue::Choice(_) => ParamType::Choice,
            ParamValue::Material(_) => ParamType::Material,
        }
    }
}

/// A user parameter: a name the caller may set, with its default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamDecl {
    pub name: String,
    pub default: ParamValue,
}

/// What a module input reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Input {
    /// A constant.
    Value(ParamValue),
    /// A user parameter of the effect, by name.
    User(String),
}

/// One module node: a registered module's name, the stage it runs in, and its inputs by name.
/// Inputs left out take the module's defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub module: String,
    pub stage: Stage,
    #[serde(default)]
    pub inputs: BTreeMap<String, Input>,
}

/// Where an emitter simulates. The GPU is the default; the CPU target is for tiny or
/// gameplay-readable emitters and is still to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SimTarget {
    #[default]
    Gpu,
    Cpu,
}

/// One emitter of a graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEmitter {
    pub name: String,
    pub max_particles: u32,
    #[serde(default)]
    pub sim: SimTarget,
    pub nodes: Vec<Node>,
}

/// An effect graph (`.mvfx` version 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxGraph {
    pub version: u32,
    pub name: String,
    pub category: VfxCategory,
    #[serde(default)]
    pub determinism: VfxDeterminism,
    pub bounds_m: f32,
    #[serde(default)]
    pub user_params: Vec<ParamDecl>,
    pub emitters: Vec<GraphEmitter>,
}

/// Errors from reading, checking or lowering a graph.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum VfxGraphError {
    #[error(transparent)]
    Asset(#[from] VfxAssetError),
    #[error("user parameter {0} is declared twice")]
    DuplicateParam(String),
    #[error("emitter {emitter}: no module named {module}")]
    UnknownModule { emitter: String, module: String },
    #[error("emitter {emitter}: {module} cannot run in {stage}; it runs in {allowed}")]
    WrongStage {
        emitter: String,
        module: String,
        stage: &'static str,
        allowed: &'static str,
    },
    #[error(
        "emitter {emitter}: {module} nodes must come in stage order (Spawn, Init, Update, Render)"
    )]
    StageOrder { emitter: String, module: String },
    #[error("emitter {emitter}: {module} has no input {input}")]
    UnknownInput {
        emitter: String,
        module: String,
        input: String,
    },
    #[error("emitter {emitter}: {module}.{input} needs a {want:?}, not a {got:?}")]
    WrongType {
        emitter: String,
        module: String,
        input: String,
        want: ParamType,
        got: ParamType,
    },
    #[error(
        "emitter {emitter}: {module}.{input} reads user parameter {param}, which is not declared"
    )]
    UnknownParam {
        emitter: String,
        module: String,
        input: String,
        param: String,
    },
    #[error("emitter {emitter}: {module} is not a built-in module; it runs once the graph compiler (VFX-04) does")]
    NeedsCompiler { emitter: String, module: String },
    #[error("emitter {emitter}: {module}.{input} must be one of {allowed}")]
    BadChoice {
        emitter: String,
        module: String,
        input: String,
        allowed: String,
    },
    #[error("emitter {emitter}: {module}.{input} must name a material: at most 128 bytes, with no spaces or control characters")]
    BadMaterial {
        emitter: String,
        module: String,
        input: String,
    },
}

/// Errors from reading an `.mvfx` file of either version.
pub type MvfxResult<T> = Result<T, VfxGraphError>;

/// The version field of any `.mvfx`; the other fields are skipped.
#[derive(Deserialize)]
struct Head {
    version: u32,
}

/// Reads an `.mvfx` file of either version into a checked graph: version 1 module lists convert
/// ([`VfxGraph::from_v1`]), version 2 graphs parse.
pub fn load_mvfx(text: &str, registry: &ModuleRegistry) -> MvfxResult<VfxGraph> {
    let head: Head =
        euc_reflect::from_ron(text).map_err(|e| VfxAssetError::Parse(e.to_string()))?;
    let graph = match head.version {
        1 => VfxGraph::from_v1(&VfxSystem::from_ron(text)?),
        GRAPH_VERSION => VfxGraph::from_ron(text)?,
        found => return Err(VfxAssetError::UnsupportedVersion { found }.into()),
    };
    graph.validate(registry)?;
    Ok(graph)
}

/// Reads an `.mvfx` file of either version and lowers it for the runtime, user parameters at
/// their defaults. This is the runtime's one loading path.
pub fn system_from_mvfx(text: &str) -> MvfxResult<VfxSystem> {
    let registry = ModuleRegistry::builtin();
    load_mvfx(text, &registry)?.lower(&registry)
}

fn v3(v: [f32; 3]) -> ParamValue {
    ParamValue::Vec3((v[0], v[1], v[2]))
}

fn blend_choice(blend: SpriteBlend) -> ParamValue {
    ParamValue::Choice(
        match blend {
            SpriteBlend::Alpha => "Alpha",
            SpriteBlend::Additive => "Additive",
            SpriteBlend::Premultiplied => "Premultiplied",
        }
        .into(),
    )
}

fn node(module: &str, stage: Stage, inputs: Vec<(&str, ParamValue)>) -> Node {
    Node {
        module: module.into(),
        stage,
        inputs: inputs
            .into_iter()
            .map(|(k, v)| (k.to_string(), Input::Value(v)))
            .collect(),
    }
}

/// The node for one version 1 module.
fn node_of(m: &EmitterModule) -> Node {
    use ParamValue::{Float, Int};
    let name = m.name();
    match m {
        EmitterModule::SpawnRate { per_second } => {
            node(name, Stage::Spawn, vec![("per_second", Float(*per_second))])
        }
        EmitterModule::SpawnBurst { at_s, count } => node(
            name,
            Stage::Spawn,
            vec![("at_s", Float(*at_s)), ("count", Int(i64::from(*count)))],
        ),
        EmitterModule::SpawnDuration { seconds } => {
            node(name, Stage::Spawn, vec![("seconds", Float(*seconds))])
        }
        EmitterModule::Lifetime { min_s, max_s } => node(
            name,
            Stage::Init,
            vec![("min_s", Float(*min_s)), ("max_s", Float(*max_s))],
        ),
        EmitterModule::ShapeSphere { radius_m } => {
            node(name, Stage::Init, vec![("radius_m", Float(*radius_m))])
        }
        EmitterModule::ShapeBox { half_extents_m } => node(
            name,
            Stage::Init,
            vec![("half_extents_m", v3(*half_extents_m))],
        ),
        EmitterModule::VelocityCone {
            direction,
            angle_deg,
            min_mps,
            max_mps,
        } => node(
            name,
            Stage::Init,
            vec![
                ("direction", v3(*direction)),
                ("angle_deg", Float(*angle_deg)),
                ("min_mps", Float(*min_mps)),
                ("max_mps", Float(*max_mps)),
            ],
        ),
        EmitterModule::VelocityRadial { min_mps, max_mps } => node(
            name,
            Stage::Init,
            vec![("min_mps", Float(*min_mps)), ("max_mps", Float(*max_mps))],
        ),
        EmitterModule::InitSize { min_m, max_m } => node(
            name,
            Stage::Init,
            vec![("min_m", Float(*min_m)), ("max_m", Float(*max_m))],
        ),
        EmitterModule::Gravity { acceleration } => node(
            name,
            Stage::Update,
            vec![("acceleration", v3(*acceleration))],
        ),
        EmitterModule::Drag { per_second } => node(
            name,
            Stage::Update,
            vec![("per_second", Float(*per_second))],
        ),
        EmitterModule::CollideDepth { bounce, friction } => node(
            name,
            Stage::Update,
            vec![("bounce", Float(*bounce)), ("friction", Float(*friction))],
        ),
        EmitterModule::CollideScene {
            bounce,
            friction,
            kill,
        } => node(
            name,
            Stage::Update,
            vec![
                ("bounce", Float(*bounce)),
                ("friction", Float(*friction)),
                ("kill", ParamValue::Bool(*kill)),
            ],
        ),
        EmitterModule::Wind {
            response_per_s,
            gust,
        } => {
            let mut inputs = vec![("response_per_s", Float(*response_per_s))];
            if *gust != 0.0 {
                inputs.push(("gust", Float(*gust)));
            }
            node(name, Stage::Update, inputs)
        }
        EmitterModule::RainCover => node(name, Stage::Update, vec![]),
        EmitterModule::RainSurface { reach_m } => {
            node(name, Stage::Init, vec![("reach_m", Float(*reach_m))])
        }
        EmitterModule::WrapVolume { half_extents_m } => node(
            name,
            Stage::Update,
            vec![("half_extents_m", v3(*half_extents_m))],
        ),
        EmitterModule::ColorOverLife { keys } => node(
            name,
            Stage::Update,
            vec![(
                "keys",
                ParamValue::ColorCurve(
                    keys.iter()
                        .map(|(t, c)| (*t, (c[0], c[1], c[2], c[3])))
                        .collect(),
                ),
            )],
        ),
        EmitterModule::SizeOverLife { keys } => node(
            name,
            Stage::Update,
            vec![("keys", ParamValue::Curve(keys.clone()))],
        ),
        EmitterModule::Sprite {
            blend,
            soft_m,
            material,
            normal_bend,
        } => node(
            name,
            Stage::Render,
            vec![
                ("blend", blend_choice(*blend)),
                ("soft_m", Float(*soft_m)),
                (
                    "material",
                    ParamValue::Material(material.clone().unwrap_or_default()),
                ),
                ("normal_bend", Float(*normal_bend)),
            ],
        ),
        EmitterModule::Ribbon { blend, material } => node(
            name,
            Stage::Render,
            vec![
                ("blend", blend_choice(*blend)),
                (
                    "material",
                    ParamValue::Material(material.clone().unwrap_or_default()),
                ),
            ],
        ),
        EmitterModule::Beam {
            blend,
            material,
            length_s,
        } => node(
            name,
            Stage::Render,
            vec![
                ("blend", blend_choice(*blend)),
                (
                    "material",
                    ParamValue::Material(material.clone().unwrap_or_default()),
                ),
                ("length_s", Float(*length_s)),
            ],
        ),
        EmitterModule::Mesh {
            shape,
            material,
            stretch,
            spin_rps,
        } => node(
            name,
            Stage::Render,
            vec![
                (
                    "shape",
                    ParamValue::Choice(
                        match shape {
                            MeshShape::Box => "Box",
                            MeshShape::Prism => "Prism",
                        }
                        .into(),
                    ),
                ),
                (
                    "material",
                    ParamValue::Material(material.clone().unwrap_or_default()),
                ),
                ("stretch", Float(*stretch)),
                ("spin_rps", Float(*spin_rps)),
            ],
        ),
        EmitterModule::FogMedium {
            density_per_m,
            albedo,
        } => node(
            name,
            Stage::Render,
            vec![
                ("density_per_m", Float(*density_per_m)),
                ("albedo", v3(*albedo)),
            ],
        ),
        EmitterModule::Flipbook {
            columns,
            rows,
            frames,
            mode,
            cycles,
            fps,
            end,
            random_start,
            blend,
        } => node(
            name,
            Stage::Render,
            vec![
                ("columns", Int(i64::from(*columns))),
                ("rows", Int(i64::from(*rows))),
                ("frames", Int(i64::from(*frames))),
                (
                    "mode",
                    ParamValue::Choice(
                        match mode {
                            FlipbookMode::OverLife => "OverLife",
                            FlipbookMode::Rate => "Rate",
                        }
                        .into(),
                    ),
                ),
                ("cycles", Float(*cycles)),
                ("fps", Float(*fps)),
                (
                    "end",
                    ParamValue::Choice(
                        match end {
                            FlipbookEnd::Hold => "Hold",
                            FlipbookEnd::Loop => "Loop",
                        }
                        .into(),
                    ),
                ),
                ("random_start", ParamValue::Bool(*random_start)),
                ("blend", ParamValue::Bool(*blend)),
            ],
        ),
    }
}

/// A node's inputs resolved to values: given, from a user parameter's default, or the module's
/// default.
struct Resolved<'a> {
    desc: &'a ModuleDesc,
    values: BTreeMap<&'a str, ParamValue>,
}

impl Resolved<'_> {
    fn get(&self, name: &str) -> &ParamValue {
        &self.values[name]
    }

    fn float(&self, name: &str) -> f32 {
        match self.get(name) {
            ParamValue::Float(v) => *v,
            _ => unreachable!("validated"),
        }
    }

    fn int(&self, name: &str) -> i64 {
        match self.get(name) {
            ParamValue::Int(v) => *v,
            _ => unreachable!("validated"),
        }
    }

    fn bool(&self, name: &str) -> bool {
        match self.get(name) {
            ParamValue::Bool(v) => *v,
            _ => unreachable!("validated"),
        }
    }

    fn choice(&self, name: &str) -> &str {
        match self.get(name) {
            ParamValue::Choice(v) => v,
            _ => unreachable!("validated"),
        }
    }

    fn vec3(&self, name: &str) -> [f32; 3] {
        match self.get(name) {
            ParamValue::Vec3((x, y, z)) => [*x, *y, *z],
            _ => unreachable!("validated"),
        }
    }
}

impl VfxGraph {
    /// Parses a version 2 graph. [`VfxGraph::validate`] checks it against a registry.
    pub fn from_ron(text: &str) -> MvfxResult<Self> {
        let graph: VfxGraph =
            euc_reflect::from_ron(text).map_err(|e| VfxAssetError::Parse(e.to_string()))?;
        if graph.version != GRAPH_VERSION {
            return Err(VfxAssetError::UnsupportedVersion {
                found: graph.version,
            }
            .into());
        }
        Ok(graph)
    }

    pub fn to_ron(&self) -> MvfxResult<String> {
        euc_reflect::to_ron(self).map_err(|e| VfxAssetError::Parse(e.to_string()).into())
    }

    /// The graph of a version 1 effect: each module becomes a node in its stage, in the order
    /// the stages run, with every input a constant.
    pub fn from_v1(system: &VfxSystem) -> Self {
        let emitters = system
            .emitters
            .iter()
            .map(|e| {
                let mut nodes: Vec<Node> = e.modules.iter().map(node_of).collect();
                // Stable, so modules keep their order within a stage.
                nodes.sort_by_key(|n| n.stage);
                GraphEmitter {
                    name: e.name.clone(),
                    max_particles: e.max_particles,
                    sim: SimTarget::Gpu,
                    nodes,
                }
            })
            .collect();
        VfxGraph {
            version: GRAPH_VERSION,
            name: system.name.clone(),
            category: system.category,
            determinism: system.determinism,
            bounds_m: system.bounds_m,
            user_params: Vec::new(),
            emitters,
        }
    }

    /// Checks every node against `registry`: the module exists and runs in its stage, nodes come
    /// in stage order, every input exists with the right type, and every user parameter read is
    /// declared once with that type. Values are checked when the graph lowers.
    pub fn validate(&self, registry: &ModuleRegistry) -> MvfxResult<()> {
        let mut params: BTreeMap<&str, &ParamValue> = BTreeMap::new();
        for p in &self.user_params {
            if params.insert(p.name.as_str(), &p.default).is_some() {
                return Err(VfxGraphError::DuplicateParam(p.name.clone()));
            }
        }
        for e in &self.emitters {
            let mut last = Stage::Spawn;
            for n in &e.nodes {
                let desc = registry
                    .get(&n.module)
                    .ok_or_else(|| VfxGraphError::UnknownModule {
                        emitter: e.name.clone(),
                        module: n.module.clone(),
                    })?;
                if desc.stage != n.stage {
                    return Err(VfxGraphError::WrongStage {
                        emitter: e.name.clone(),
                        module: n.module.clone(),
                        stage: n.stage.name(),
                        allowed: desc.stage.name(),
                    });
                }
                if n.stage < last {
                    return Err(VfxGraphError::StageOrder {
                        emitter: e.name.clone(),
                        module: n.module.clone(),
                    });
                }
                last = n.stage;
                for (name, input) in &n.inputs {
                    let Some(want) = desc.inputs.iter().find(|i| i.name == name.as_str()) else {
                        return Err(VfxGraphError::UnknownInput {
                            emitter: e.name.clone(),
                            module: n.module.clone(),
                            input: name.clone(),
                        });
                    };
                    let value = match input {
                        Input::Value(v) => v,
                        Input::User(param) => {
                            params.get(param.as_str()).copied().ok_or_else(|| {
                                VfxGraphError::UnknownParam {
                                    emitter: e.name.clone(),
                                    module: n.module.clone(),
                                    input: name.clone(),
                                    param: param.clone(),
                                }
                            })?
                        }
                    };
                    if value.ty() != want.default.ty() {
                        return Err(VfxGraphError::WrongType {
                            emitter: e.name.clone(),
                            module: n.module.clone(),
                            input: name.clone(),
                            want: want.default.ty(),
                            got: value.ty(),
                        });
                    }
                    if let ParamValue::Choice(c) = value
                        && !want.choices.contains(&c.as_str())
                    {
                        return Err(VfxGraphError::BadChoice {
                            emitter: e.name.clone(),
                            module: n.module.clone(),
                            input: name.clone(),
                            allowed: want.choices.join(", "),
                        });
                    }
                    if let ParamValue::Material(m) = value
                        && !m.is_empty()
                        && !material_name_ok(m)
                    {
                        return Err(VfxGraphError::BadMaterial {
                            emitter: e.name.clone(),
                            module: n.module.clone(),
                            input: name.clone(),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// The module list the runtime's shared kernel reads, with every user parameter at its
    /// default. Checks the graph first, and the values as version 1 does.
    pub fn lower(&self, registry: &ModuleRegistry) -> MvfxResult<VfxSystem> {
        self.lower_with(registry, |_| None)
    }

    /// [`VfxGraph::lower`] with some user parameters at given values: `value(name)` gives a
    /// parameter's value, or `None` for its default. A value whose type is not the parameter's
    /// is not used (callers check types first), and every value is checked as version 1 does.
    pub fn lower_with(
        &self,
        registry: &ModuleRegistry,
        value: impl Fn(&str) -> Option<ParamValue>,
    ) -> MvfxResult<VfxSystem> {
        self.validate(registry)?;
        let params: BTreeMap<&str, ParamValue> = self
            .user_params
            .iter()
            .map(|p| {
                let v = value(&p.name)
                    .filter(|v| v.ty() == p.default.ty())
                    .unwrap_or_else(|| p.default.clone());
                (p.name.as_str(), v)
            })
            .collect();
        let mut emitters = Vec::with_capacity(self.emitters.len());
        for e in &self.emitters {
            let mut modules = Vec::with_capacity(e.nodes.len());
            for n in &e.nodes {
                let desc = registry.get(&n.module).expect("validated");
                let values = desc
                    .inputs
                    .iter()
                    .map(|i| {
                        let v = match n.inputs.get(i.name) {
                            Some(Input::Value(v)) => v.clone(),
                            Some(Input::User(p)) => params[p.as_str()].clone(),
                            None => i.default.clone(),
                        };
                        (i.name, v)
                    })
                    .collect();
                let r = Resolved { desc, values };
                modules.push(module_of(&e.name, &r)?);
            }
            emitters.push(EmitterDesc {
                name: e.name.clone(),
                max_particles: e.max_particles,
                modules,
            });
        }
        let system = VfxSystem {
            version: crate::ASSET_VERSION,
            name: self.name.clone(),
            category: self.category,
            determinism: self.determinism,
            bounds_m: self.bounds_m,
            emitters,
        };
        system.validate()?;
        Ok(system)
    }

    /// Lowers and packs the graph for the shared kernel: the same graph always gives the same
    /// parameter blocks, bit for bit.
    pub fn compile(&self, registry: &ModuleRegistry) -> MvfxResult<CompiledSystem> {
        Ok(self.lower(registry)?.compile()?)
    }
}

/// The version 1 module for a resolved built-in node.
fn module_of(emitter: &str, r: &Resolved<'_>) -> MvfxResult<EmitterModule> {
    let f = |n: &str| r.float(n);
    let bad = |reason: &'static str| VfxAssetError::BadValue {
        emitter: emitter.to_string(),
        module: r.desc.name,
        reason,
    };
    Ok(match r.desc.name {
        "SpawnRate" => EmitterModule::SpawnRate {
            per_second: f("per_second"),
        },
        "SpawnBurst" => {
            let ParamValue::Int(count) = r.get("count") else {
                unreachable!("validated")
            };
            EmitterModule::SpawnBurst {
                at_s: f("at_s"),
                count: u32::try_from(*count).map_err(|_| bad("count must be 0 to 2^32 - 1"))?,
            }
        }
        "SpawnDuration" => EmitterModule::SpawnDuration {
            seconds: f("seconds"),
        },
        "Lifetime" => EmitterModule::Lifetime {
            min_s: f("min_s"),
            max_s: f("max_s"),
        },
        "ShapeSphere" => EmitterModule::ShapeSphere {
            radius_m: f("radius_m"),
        },
        "ShapeBox" => EmitterModule::ShapeBox {
            half_extents_m: r.vec3("half_extents_m"),
        },
        "VelocityCone" => EmitterModule::VelocityCone {
            direction: r.vec3("direction"),
            angle_deg: f("angle_deg"),
            min_mps: f("min_mps"),
            max_mps: f("max_mps"),
        },
        "VelocityRadial" => EmitterModule::VelocityRadial {
            min_mps: f("min_mps"),
            max_mps: f("max_mps"),
        },
        "InitSize" => EmitterModule::InitSize {
            min_m: f("min_m"),
            max_m: f("max_m"),
        },
        "Gravity" => EmitterModule::Gravity {
            acceleration: r.vec3("acceleration"),
        },
        "Drag" => EmitterModule::Drag {
            per_second: f("per_second"),
        },
        "CollideDepth" => EmitterModule::CollideDepth {
            bounce: f("bounce"),
            friction: f("friction"),
        },
        "CollideScene" => EmitterModule::CollideScene {
            bounce: f("bounce"),
            friction: f("friction"),
            kill: r.bool("kill"),
        },
        "Wind" => EmitterModule::Wind {
            response_per_s: f("response_per_s"),
            gust: f("gust"),
        },
        "RainCover" => EmitterModule::RainCover,
        "RainSurface" => EmitterModule::RainSurface {
            reach_m: f("reach_m"),
        },
        "WrapVolume" => EmitterModule::WrapVolume {
            half_extents_m: r.vec3("half_extents_m"),
        },
        "ColorOverLife" => {
            let ParamValue::ColorCurve(keys) = r.get("keys") else {
                unreachable!("validated")
            };
            EmitterModule::ColorOverLife {
                keys: keys
                    .iter()
                    .map(|(t, (r, g, b, a))| (*t, [*r, *g, *b, *a]))
                    .collect(),
            }
        }
        "SizeOverLife" => {
            let ParamValue::Curve(keys) = r.get("keys") else {
                unreachable!("validated")
            };
            EmitterModule::SizeOverLife { keys: keys.clone() }
        }
        "Sprite" => {
            let ParamValue::Material(material) = r.get("material") else {
                unreachable!("validated")
            };
            EmitterModule::Sprite {
                blend: match r.choice("blend") {
                    "Additive" => SpriteBlend::Additive,
                    "Premultiplied" => SpriteBlend::Premultiplied,
                    _ => SpriteBlend::Alpha,
                },
                soft_m: f("soft_m"),
                material: (!material.is_empty()).then(|| material.clone()),
                normal_bend: f("normal_bend"),
            }
        }
        "Ribbon" | "Beam" => {
            let ParamValue::Material(material) = r.get("material") else {
                unreachable!("validated")
            };
            let blend = match r.choice("blend") {
                "Additive" => SpriteBlend::Additive,
                "Premultiplied" => SpriteBlend::Premultiplied,
                _ => SpriteBlend::Alpha,
            };
            let material = (!material.is_empty()).then(|| material.clone());
            if r.desc.name == "Ribbon" {
                EmitterModule::Ribbon { blend, material }
            } else {
                EmitterModule::Beam {
                    blend,
                    material,
                    length_s: f("length_s"),
                }
            }
        }
        "Mesh" => {
            let ParamValue::Material(material) = r.get("material") else {
                unreachable!("validated")
            };
            EmitterModule::Mesh {
                shape: match r.choice("shape") {
                    "Prism" => MeshShape::Prism,
                    _ => MeshShape::Box,
                },
                material: (!material.is_empty()).then(|| material.clone()),
                stretch: f("stretch"),
                spin_rps: f("spin_rps"),
            }
        }
        "FogMedium" => EmitterModule::FogMedium {
            density_per_m: f("density_per_m"),
            albedo: r.vec3("albedo"),
        },
        "Flipbook" => {
            let count = |n: &str| {
                u32::try_from(r.int(n))
                    .map_err(|_| bad("columns, rows and frames must be 0 to 2^32 - 1"))
            };
            EmitterModule::Flipbook {
                columns: count("columns")?,
                rows: count("rows")?,
                frames: count("frames")?,
                mode: match r.choice("mode") {
                    "Rate" => FlipbookMode::Rate,
                    _ => FlipbookMode::OverLife,
                },
                cycles: f("cycles"),
                fps: f("fps"),
                end: match r.choice("end") {
                    "Loop" => FlipbookEnd::Loop,
                    _ => FlipbookEnd::Hold,
                },
                random_start: r.bool("random_start"),
                blend: r.bool("blend"),
            }
        }
        other => {
            return Err(VfxGraphError::NeedsCompiler {
                emitter: emitter.to_string(),
                module: other.to_string(),
            })
        }
    })
}
