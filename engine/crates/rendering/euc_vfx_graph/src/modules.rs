//! Modules as typed graph nodes: each declares its stage and its inputs with their types and
//! defaults. [`ModuleRegistry::builtin`] holds the modules the shared kernel runs today, one per
//! version 1 module. Code generation per module (`emit_gpu`, `emit_cpu`) arrives with the
//! compiler (VFX-04).

use std::collections::BTreeMap;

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
}

impl VfxModule for ModuleDesc {
    fn desc(&self) -> ModuleDesc {
        self.clone()
    }
}

/// The modules a graph may use, by name.
#[derive(Clone, Debug, Default)]
pub struct ModuleRegistry {
    modules: BTreeMap<&'static str, ModuleDesc>,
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
            registry.register(&desc);
        }
        registry
    }

    /// Adds `module`, replacing one of the same name.
    pub fn register(&mut self, module: &dyn VfxModule) {
        let desc = module.desc();
        self.modules.insert(desc.name, desc);
    }

    pub fn get(&self, name: &str) -> Option<&ModuleDesc> {
        self.modules.get(name)
    }

    /// Every module, by name.
    pub fn iter(&self) -> impl Iterator<Item = &ModuleDesc> {
        self.modules.values()
    }
}
