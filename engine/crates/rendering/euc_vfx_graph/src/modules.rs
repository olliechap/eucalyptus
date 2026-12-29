//! Modules as typed graph nodes: each declares its stage and its inputs with their types and
//! defaults. [`ModuleRegistry::builtin`] holds the modules the shared kernel runs today, one per
//! version 1 module. Each module emits its WGSL for the graph compiler through
//! [`VfxModule::emit_gpu`] (VFX-04, [`crate::compile`]); CPU code (`emit_cpu`) arrives with the
//! CPU simulation target.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::compile::{GpuEmitContext, VfxCompileError};
use crate::graph::{ParamValue, Stage};

/// One input of a module: its name, its default (which fixes its type) and, for a choice, the
/// names it may take.
#[derive(Clone, Debug, PartialEq)]
pub struct InputDesc {
    pub name: &'static str,
    pub default: ParamValue,
    pub choices: &'static [&'static str],
}

/// What a module is: its name, the stage it runs in, and its inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleDesc {
    pub name: &'static str,
    pub stage: Stage,
    pub inputs: Vec<InputDesc>,
}

/// A VFX graph node type.
pub trait VfxModule: Send + Sync + 'static {
    fn desc(&self) -> ModuleDesc;

    /// Writes the module's part of its emitter's fused kernel. A module that has no GPU code
    /// cannot be compiled.
    fn emit_gpu(&self, ctx: &mut GpuEmitContext<'_>) -> Result<(), VfxCompileError> {
        Err(ctx.no_gpu_code())
    }
}

impl VfxModule for ModuleDesc {
    fn desc(&self) -> ModuleDesc {
        self.clone()
    }
}

/// A built-in module: its description and the WGSL [`crate::compile`] emits for it.
struct Builtin(ModuleDesc);

impl VfxModule for Builtin {
    fn desc(&self) -> ModuleDesc {
        self.0.clone()
    }

    fn emit_gpu(&self, ctx: &mut GpuEmitContext<'_>) -> Result<(), VfxCompileError> {
        crate::compile::emit_builtin(self.0.name, ctx)
    }
}

/// The modules a graph may use, by name.
#[derive(Clone, Default)]
pub struct ModuleRegistry {
    modules: BTreeMap<&'static str, ModuleDesc>,
    /// The modules that emit code: the built-ins and those added with
    /// [`ModuleRegistry::register_module`].
    code: BTreeMap<&'static str, Arc<dyn VfxModule>>,
}

impl std::fmt::Debug for ModuleRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleRegistry")
            .field("modules", &self.modules.keys().collect::<Vec<_>>())
            .field("code", &self.code.keys().collect::<Vec<_>>())
            .finish()
    }
}

fn input(name: &'static str, default: ParamValue) -> InputDesc {
    InputDesc {
        name,
        default,
        choices: &[],
    }
}

fn float(name: &'static str, v: f32) -> InputDesc {
    input(name, ParamValue::Float(v))
}

fn vec3(name: &'static str, x: f32, y: f32, z: f32) -> InputDesc {
    input(name, ParamValue::Vec3((x, y, z)))
}

impl ModuleRegistry {
    /// No modules.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in modules: the version 1 modules, each in its stage, with version 1's
    /// defaults where it has them.
    pub fn builtin() -> Self {
        use Stage::{Init, Render, Spawn, Update};
        let module = |name, stage, inputs| ModuleDesc {
            name,
            stage,
            inputs,
        };
        let mut registry = Self::new();
        for desc in [
            module("SpawnRate", Spawn, vec![float("per_second", 0.0)]),
            module(
                "SpawnBurst",
                Spawn,
                vec![float("at_s", 0.0), input("count", ParamValue::Int(0))],
            ),
            module("SpawnDuration", Spawn, vec![float("seconds", 1.0)]),
            module(
                "Lifetime",
                Init,
                vec![float("min_s", 1.0), float("max_s", 1.0)],
            ),
            module("ShapeSphere", Init, vec![float("radius_m", 0.0)]),
            module(
                "ShapeBox",
                Init,
                vec![vec3("half_extents_m", 0.0, 0.0, 0.0)],
            ),
            module(
                "VelocityCone",
                Init,
                vec![
                    vec3("direction", 0.0, 1.0, 0.0),
                    float("angle_deg", 0.0),
                    float("min_mps", 0.0),
                    float("max_mps", 0.0),
                ],
            ),
            module(
                "VelocityRadial",
                Init,
                vec![float("min_mps", 0.0), float("max_mps", 0.0)],
            ),
            module(
                "InitSize",
                Init,
                vec![float("min_m", 0.1), float("max_m", 0.1)],
            ),
            module(
                "Gravity",
                Update,
                vec![vec3("acceleration", 0.0, -9.81, 0.0)],
            ),
            module("Drag", Update, vec![float("per_second", 0.0)]),
            module(
                "CollideDepth",
                Update,
                vec![float("bounce", 0.0), float("friction", 0.0)],
            ),
            module(
                "CollideScene",
                Update,
                vec![
                    float("bounce", 0.0),
                    float("friction", 0.0),
                    input("kill", ParamValue::Bool(false)),
                ],
            ),
            module(
                "Wind",
                Update,
                vec![float("response_per_s", 1.0), float("gust", 0.0)],
            ),
            module("RainCover", Update, vec![]),
            module("RainSurface", Init, vec![float("reach_m", 10.0)]),
            module(
                "WrapVolume",
                Update,
                vec![vec3("half_extents_m", 10.0, 10.0, 10.0)],
            ),
            module(
                "ColorOverLife",
                Update,
                vec![input(
                    "keys",
                    ParamValue::ColorCurve(vec![(0.0, (1.0, 1.0, 1.0, 1.0))]),
                )],
            ),
            module(
                "SizeOverLife",
                Update,
                vec![input("keys", ParamValue::Curve(vec![(0.0, 1.0)]))],
            ),
            module(
                "Sprite",
                Render,
                vec![
                    InputDesc {
                        name: "blend",
                        default: ParamValue::Choice("Alpha".into()),
                        choices: &["Alpha", "Additive", "Premultiplied"],
                    },
                    float("soft_m", 0.0),
                    input("material", ParamValue::Material(String::new())),
                    float("normal_bend", 0.5),
                ],
            ),
            module(
                "Ribbon",
                Render,
                vec![
                    InputDesc {
                        name: "blend",
                        default: ParamValue::Choice("Alpha".into()),
                        choices: &["Alpha", "Additive", "Premultiplied"],
                    },
                    input("material", ParamValue::Material(String::new())),
                ],
            ),
            module(
                "Beam",
                Render,
                vec![
                    InputDesc {
                        name: "blend",
                        default: ParamValue::Choice("Alpha".into()),
                        choices: &["Alpha", "Additive", "Premultiplied"],
                    },
                    input("material", ParamValue::Material(String::new())),
                    float("length_s", crate::DEFAULT_BEAM_LENGTH_S),
                ],
            ),
            module(
                "Mesh",
                Render,
                vec![
                    InputDesc {
                        name: "shape",
                        default: ParamValue::Choice("Box".into()),
                        choices: &["Box", "Prism"],
                    },
                    input("material", ParamValue::Material(String::new())),
                    float("stretch", 1.0),
                    float("spin_rps", 0.0),
                ],
            ),
            module(
                "FogMedium",
                Render,
                vec![float("density_per_m", 0.5), vec3("albedo", 0.5, 0.5, 0.5)],
            ),
            module(
                "Flipbook",
                Render,
                vec![
                    input("columns", ParamValue::Int(1)),
                    input("rows", ParamValue::Int(1)),
                    input("frames", ParamValue::Int(0)),
                    InputDesc {
                        name: "mode",
                        default: ParamValue::Choice("OverLife".into()),
                        choices: &["OverLife", "Rate"],
                    },
                    float("cycles", 1.0),
                    float("fps", 0.0),
                    InputDesc {
                        name: "end",
                        default: ParamValue::Choice("Hold".into()),
                        choices: &["Hold", "Loop"],
                    },
                    input("random_start", ParamValue::Bool(false)),
                    input("blend", ParamValue::Bool(true)),
                ],
            ),
        ] {
            registry.register_module(Arc::new(Builtin(desc)));
        }
        registry
    }

    /// Adds `module`'s description, replacing one of the same name. The graph compiler cannot
    /// compile it: use [`ModuleRegistry::register_module`] for a module that emits code.
    pub fn register(&mut self, module: &dyn VfxModule) {
        let desc = module.desc();
        self.code.remove(desc.name);
        self.modules.insert(desc.name, desc);
    }

    /// Adds `module` with its code, replacing one of the same name.
    pub fn register_module(&mut self, module: Arc<dyn VfxModule>) {
        let desc = module.desc();
        self.code.insert(desc.name, module);
        self.modules.insert(desc.name, desc);
    }

    /// The module that emits code for `name`, if it has any.
    pub fn module(&self, name: &str) -> Option<&dyn VfxModule> {
        self.code.get(name).map(|m| m.as_ref())
    }

    pub fn get(&self, name: &str) -> Option<&ModuleDesc> {
        self.modules.get(name)
    }

    /// Every module, by name.
    pub fn iter(&self) -> impl Iterator<Item = &ModuleDesc> {
        self.modules.values()
    }
}
