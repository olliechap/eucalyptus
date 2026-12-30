//! A material library without a device: materials, instances and WGSL includes, with instance
//! chains resolved, parameters checked, graphs compiled per permutation and the permutation
//! budgets reported. Tools and cooks use it where no GPU is around; [`MaterialRuntime`]
//! resolves instance chains with the same [`resolve_chain`].
//!
//! [`MaterialRuntime`]: crate::MaterialRuntime

use std::collections::{BTreeMap, BTreeSet};

use euc_renderer::MaterialWeather;

use crate::compile::{
    switch_permutations, CompileOptions, CompiledGraph, ShaderCost, ShaderDiagnostic,
};
use crate::graph::MaterialGraph;
use crate::graph::{MaterialDomain, ShadingModelId};
use crate::material::{
    standard_decal_material, standard_foliage_material, standard_material,
    standard_particle_flipbook_material, standard_particle_material, standard_post_material,
    standard_terrain_material, standard_ui_material, standard_volume_material, Material,
    MaterialInstance, MAX_INSTANCE_DEPTH,
};
use crate::params::{ParameterBlock, ParameterValue};
use crate::runtime::PsoCook;
use crate::settings::MaterialSettings;
use crate::shader::VertexPath;
use crate::MaterialError;

/// An instance chain resolved down to its material.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedInstance {
    /// The material at the root of the chain.
    pub material: String,
    /// Every static switch of the material, with the chain's values over the defaults.
    pub switches: BTreeMap<String, bool>,
    pub two_sided: bool,
    pub keep_normal: bool,
    pub light_through: f32,
    pub fog: f32,
    pub weather: MaterialWeather,
    /// Every parameter of the material, with the chain's overrides over the defaults.
    pub values: ParameterBlock,
    /// Overrides that did not apply when resolving leniently.
    pub warnings: Vec<String>,
}

/// Resolves `instance` through its parents to a material. `material` and `parent` look names
/// up. A strict resolve fails on an unknown switch or a parameter that does not fit; a lenient
/// one skips it with a warning.
pub fn resolve_chain<'a>(
    instance: &'a MaterialInstance,
    material: impl Fn(&str) -> Option<&'a Material>,
    parent: impl Fn(&str) -> Option<&'a MaterialInstance>,
    strict: bool,
) -> Result<ResolvedInstance, MaterialError> {
    // Walk up to the material: [leaf, parent, ...].
    let mut chain = vec![instance];
    let mut name = instance.parent.as_str();
    let material = loop {
        if let Some(material) = material(name) {
            break material;
        }
        let Some(next) = parent(name) else {
            return Err(MaterialError::Unknown(name.into()));
        };
        if chain.len() >= MAX_INSTANCE_DEPTH {
            return Err(MaterialError::ChainTooDeep(instance.name.clone()));
        }
        chain.push(next);
        name = next.parent.as_str();
    };
    let graph = &material.graph;
    let mut switches: BTreeMap<String, bool> = graph
        .static_switches
        .iter()
        .map(|s| (s.name.clone(), s.default))
        .collect();
    let mut values = ParameterBlock::defaults(&graph.parameters);
    let mut two_sided = material.two_sided;
    let mut keep_normal = material.keep_normal;
    let mut light_through = material.light_through;
    let mut fog = material.fog;
    let mut weather = material.weather;
    let mut warnings = Vec::new();
    for link in chain.iter().rev() {
        for (name, on) in &link.static_switches {
            match switches.get_mut(name) {
                Some(slot) => *slot = *on,
                None if strict => return Err(MaterialError::UnknownSwitch(name.clone())),
                None => warnings.push(format!("{}: no static switch {name}", link.name)),
            }
        }
        for (name, value) in &link.overrides {
            match values.set(&graph.parameters, name, value.clone()) {
                Ok(()) => {}
                Err(err) if strict => return Err(err),
                Err(err) => warnings.push(format!("{}: {err}", link.name)),
            }
        }
        if let Some(on) = link.two_sided {
            two_sided = on;
        }
        keep_normal = link.keep_normal.unwrap_or(keep_normal);
        light_through = link.light_through.unwrap_or(light_through);
        fog = link.fog.unwrap_or(fog);
        weather = link.weather.unwrap_or(weather);
    }
    Ok(ResolvedInstance {
        material: material.name.clone(),
        switches,
        two_sided,
        keep_normal,
        light_through,
        fog,
        weather,
        values,
        warnings,
    })
}

/// One static-switch permutation of a graph, compiled.
#[derive(Clone, Debug, PartialEq)]
pub struct PermutationCompile {
    pub switches: BTreeMap<String, bool>,
    /// The compiled module, or `None` when it has errors.
    pub compiled: Option<CompiledGraph>,
    /// Errors and warnings, by node and pin or by include and line.
    pub diagnostics: Vec<ShaderDiagnostic>,
}

/// A material's permutations against `mat.max_permutations`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialPermutations {
    pub material: String,
    pub domain: MaterialDomain,
    /// Static switch names: each doubles the count.
    pub switches: Vec<String>,
    /// Static-switch permutations, times the two vertex paths for surface domains.
    pub count: u32,
    /// Pipelines in the PSO manifest: each distinct module in each cull state the material and
    /// its instances use, plus a masked material's shadow pipelines. Permutations that compile
    /// to the same WGSL share pipelines. Zero for a material no pass draws, and `None` when
    /// the manifest cannot be built.
    pub pipelines: Option<u32>,
    /// The cull states drawn, `false` for back-face culled and `true` for two-sided.
    pub culls: BTreeSet<bool>,
}

/// Every material's permutations, and the Surface domain's total against its budget.
#[derive(Clone, Debug, PartialEq)]
pub struct PermutationReport {
    pub materials: Vec<MaterialPermutations>,
    pub max_permutations: u32,
    /// Permutations of the materials a deferred pass draws.
    pub surface: u32,
    pub surface_budget: u32,
    /// Decal-domain permutations: each decal material's static-switch combinations.
    pub decal: u32,
    pub decal_budget: u32,
    /// Particle-domain permutations: each particle material's combinations times the stages
    /// registered (none in a `MaterialLibrary`, so 0 there).
    pub particle: u32,
    pub particle_budget: u32,
    /// Terrain-domain permutations: each terrain material's combinations times the stages
    /// registered (none in a `MaterialLibrary`, so 0 there).
    pub terrain: u32,
    pub terrain_budget: u32,
    /// PostProcess-domain permutations: each post-process material's combinations.
    pub post: u32,
    pub post_budget: u32,
    /// Ui-domain permutations: each UI material's combinations times the UI target formats
    /// registered (none in a `MaterialLibrary`, so 0 there).
    pub ui: u32,
    pub ui_budget: u32,
    /// Volume-domain permutations: each volume material's combinations times the stages
    /// registered (none in a `MaterialLibrary`, so 0 there).
    pub volume: u32,
    pub volume_budget: u32,
    /// Pipelines in the manifest, or `None` when it cannot be built (see `error`).
    pub pipelines: Option<u32>,
    /// Why the manifest cannot be built: a budget is exceeded or a graph does not compile.
    pub error: Option<MaterialError>,
}

/// Materials, instances and includes, held without a device.
#[derive(Clone, Debug, Default)]
pub struct MaterialLibrary {
    settings: MaterialSettings,
    materials: BTreeMap<String, Material>,
    instances: BTreeMap<String, MaterialInstance>,
    includes: BTreeMap<String, String>,
    /// The shading models the app registers, which graphs may name.
    shading_models: BTreeSet<ShadingModelId>,
}

impl MaterialLibrary {
    pub fn new(settings: MaterialSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// A library with the standard opaque, masked, translucent, decal, particle, flipbook
    /// particle, terrain, post-process, UI, volume and foliage materials.
    pub fn standard(settings: MaterialSettings) -> Self {
        let mut library = Self::new(settings);
        let materials = [
            MaterialDomain::Surface,
            MaterialDomain::Masked,
            MaterialDomain::Translucent,
        ]
        .map(standard_material)
        .into_iter()
        .chain([
            standard_decal_material(),
            standard_particle_material(),
            standard_particle_flipbook_material(),
            standard_terrain_material(),
            standard_post_material(),
            standard_ui_material(),
            standard_volume_material(),
            standard_foliage_material(),
        ]);
        for material in materials {
            library.materials.insert(material.name.clone(), material);
        }
        library
    }

    /// The shading models the app registers with its runtime
    /// ([`crate::MaterialRuntime::register_shading_model`]), so graphs naming them compile here
    /// as they do there. The standard model needs no entry.
    pub fn set_shading_models(&mut self, ids: BTreeSet<ShadingModelId>) {
        self.shading_models = ids;
    }

    pub fn shading_models(&self) -> &BTreeSet<ShadingModelId> {
        &self.shading_models
    }

    pub fn settings(&self) -> MaterialSettings {
        self.settings
    }

    /// Adds or replaces a material. Its domain must be built; its graph is not compiled here
    /// (see [`MaterialLibrary::compile`]).
    pub fn add_material(&mut self, material: Material) -> Result<(), MaterialError> {
        let domain = material.graph.domain;
        if !domain.is_built() {
            return Err(MaterialError::DomainNotBuilt(domain.name()));
        }
        material.check_options()?;
        if self.instances.contains_key(&material.name) {
            return Err(MaterialError::Duplicate(material.name));
        }
        self.materials.insert(material.name.clone(), material);
        Ok(())
    }

    /// Adds or replaces an instance after resolving it strictly.
    pub fn add_instance(&mut self, instance: MaterialInstance) -> Result<(), MaterialError> {
        if self.materials.contains_key(&instance.name) {
            return Err(MaterialError::Duplicate(instance.name));
        }
        if instance.parent == instance.name {
            return Err(MaterialError::ChainTooDeep(instance.name));
        }
        self.resolve_def(&instance, true)?;
        self.instances.insert(instance.name.clone(), instance);
        Ok(())
    }

    pub fn set_include(&mut self, name: impl Into<String>, wgsl: impl Into<String>) {
        self.includes.insert(name.into(), wgsl.into());
    }

    pub fn material(&self, name: &str) -> Option<&Material> {
        self.materials.get(name)
    }

    pub fn instance(&self, name: &str) -> Option<&MaterialInstance> {
        self.instances.get(name)
    }

    pub fn materials(&self) -> impl Iterator<Item = &Material> {
        self.materials.values()
    }

    pub fn instances(&self) -> impl Iterator<Item = &MaterialInstance> {
        self.instances.values()
    }

    /// Resolves an instance leniently, as the runtime does after a parent changes.
    pub fn resolve(&self, instance: &str) -> Result<ResolvedInstance, MaterialError> {
        let def = self
            .instances
            .get(instance)
            .ok_or_else(|| MaterialError::Unknown(instance.into()))?;
        self.resolve_def(def, false)
    }

    fn resolve_def(
        &self,
        instance: &MaterialInstance,
        strict: bool,
    ) -> Result<ResolvedInstance, MaterialError> {
        resolve_chain(
            instance,
            |name| self.materials.get(name),
            |name| self.instances.get(name),
            strict,
        )
    }

    /// Sets one parameter of an instance after checking it against the material's
    /// declaration. Returns the instance as it now is.
    pub fn set_parameter(
        &mut self,
        instance: &str,
        name: &str,
        value: ParameterValue,
    ) -> Result<&MaterialInstance, MaterialError> {
        let resolved = self.resolve(instance)?;
        let material = &self.materials[&resolved.material];
        let mut values = resolved.values;
        values.set(&material.graph.parameters, name, value.clone())?;
        let def = self
            .instances
            .get_mut(instance)
            .ok_or_else(|| MaterialError::Unknown(instance.into()))?;
        def.overrides.insert(name.into(), value);
        Ok(def)
    }

    /// Compiles a material's graph in every static-switch permutation with the library's
    /// includes and cost limits, or only in `only` (missing switches take their defaults).
    pub fn compile(
        &self,
        material: &Material,
        only: Option<&BTreeMap<String, bool>>,
    ) -> Result<Vec<PermutationCompile>, MaterialError> {
        let graph = &material.graph;
        if !graph.domain.is_built() {
            return Err(MaterialError::DomainNotBuilt(graph.domain.name()));
        }
        let permutations = match only {
            Some(switches) => {
                if let Some(unknown) = switches
                    .keys()
                    .find(|k| !graph.static_switches.iter().any(|s| &s.name == *k))
                {
                    return Err(MaterialError::UnknownSwitch(unknown.clone()));
                }
                let mut full: BTreeMap<String, bool> = graph
                    .static_switches
                    .iter()
                    .map(|s| (s.name.clone(), s.default))
                    .collect();
                full.extend(switches.iter().map(|(k, v)| (k.clone(), *v)));
                vec![full]
            }
            None => {
                let count = permutation_count(graph);
                if count > self.settings.max_permutations {
                    return Err(MaterialError::PermutationBudget {
                        module: material.name.clone(),
                        count,
                        budget: self.settings.max_permutations,
                    });
                }
                switch_permutations(graph)
            }
        };
        Ok(permutations
            .into_iter()
            .map(|switches| {
                let options = CompileOptions {
                    switches: switches.clone(),
                    includes: self.includes.clone(),
                    limits: Some(self.settings.cost_limits()),
                    shading_models: self.shading_models.clone(),
                    particle_lighting: material.particle.lighting,
                    ..CompileOptions::default()
                };
                match graph.compile(&options) {
                    Ok(compiled) => PermutationCompile {
                        switches,
                        diagnostics: compiled.warnings.clone(),
                        compiled: Some(compiled),
                    },
                    Err(err) => PermutationCompile {
                        switches,
                        compiled: None,
                        diagnostics: err.diagnostics().to_vec(),
                    },
                }
            })
            .collect())
    }

    /// The most expensive permutation's cost, over the ones that compile.
    pub fn worst_cost(compiles: &[PermutationCompile]) -> ShaderCost {
        compiles.iter().filter_map(|p| p.compiled.as_ref()).fold(
            ShaderCost::default(),
            |worst, c| ShaderCost {
                texture_samples: worst.texture_samples.max(c.cost.texture_samples),
                alu: worst.alu.max(c.cost.alu),
            },
        )
    }

    /// Each material's permutations and pipelines, and the Surface total against
    /// `mat.surface_permutation_budget`, as the PSO cook counts them.
    pub fn permutation_report(&self) -> PermutationReport {
        let mut cook = PsoCook::new(self.settings);
        cook.set_shading_models(self.shading_models.clone());
        for (name, text) in &self.includes {
            cook.set_include(name.clone(), text.clone());
        }
        let mut materials = Vec::new();
        let (mut surface, mut decal, mut post) = (0, 0, 0);
        for material in self.materials.values() {
            let mut culls = BTreeSet::from([material.two_sided]);
            culls.extend(
                self.instances
                    .keys()
                    .filter_map(|i| self.resolve(i).ok())
                    .filter(|r| r.material == material.name)
                    .map(|r| r.two_sided),
            );
            let count = permutation_count(&material.graph);
            match material.graph.domain {
                MaterialDomain::Decal => decal += count,
                MaterialDomain::PostProcess => post += count,
                // A library registers no particle, terrain, volume or foliage stage and no UI
                // target, so their modules cook nothing.
                MaterialDomain::Particle
                | MaterialDomain::Terrain
                | MaterialDomain::Ui
                | MaterialDomain::Volume
                | MaterialDomain::Foliage => {}
                // Translucent permutations count against the Surface budget, as in the cook.
                domain if domain.is_deferred() || domain == MaterialDomain::Translucent => {
                    surface += count
                }
                _ => {}
            }
            if cook.add_material(material.clone()).is_ok() {
                for two_sided in &culls {
                    let _ = cook.add_cull(&material.name, *two_sided);
                }
            }
            materials.push(MaterialPermutations {
                material: material.name.clone(),
                domain: material.graph.domain,
                switches: material
                    .graph
                    .static_switches
                    .iter()
                    .map(|s| s.name.clone())
                    .collect(),
                count,
                pipelines: None,
                culls,
            });
        }
        let (pipelines, error) = match cook.manifest() {
            Ok(manifest) => {
                for row in &mut materials {
                    let n = manifest
                        .records
                        .iter()
                        .filter(|r| is_pipeline_of(&r.label, &row.material))
                        .count();
                    row.pipelines = Some(n as u32);
                }
                (Some(manifest.records.len() as u32), None)
            }
            Err(err) => (None, Some(err)),
        };
        PermutationReport {
            materials,
            max_permutations: self.settings.max_permutations,
            surface,
            surface_budget: self.settings.surface_permutation_budget,
            decal,
            decal_budget: self.settings.decal_permutation_budget,
            particle: 0,
            particle_budget: self.settings.particle_permutation_budget,
            terrain: 0,
            terrain_budget: self.settings.terrain_permutation_budget,
            post,
            post_budget: self.settings.post_permutation_budget,
            ui: 0,
            ui_budget: self.settings.ui_permutation_budget,
            volume: 0,
            volume_budget: self.settings.volume_permutation_budget,
            pipelines,
            error,
        }
    }
}

/// A module's permutations against `mat.max_permutations`: its static-switch combinations,
/// times the two vertex paths for the surface domains. Decal, particle, terrain,
/// post-process, UI, volume and foliage modules have one vertex path each (a volume module has
/// none: it is a compute stage's; a foliage module's is its stage's).
pub(crate) fn permutation_count(graph: &MaterialGraph) -> u32 {
    let paths = match graph.domain {
        MaterialDomain::Decal
        | MaterialDomain::Particle
        | MaterialDomain::Terrain
        | MaterialDomain::PostProcess
        | MaterialDomain::Ui
        | MaterialDomain::Volume
        | MaterialDomain::Foliage => 1,
        _ => VertexPath::BOTH.len() as u32,
    };
    switch_permutations(graph).len() as u32 * paths
}

/// Whether a manifest label (`materials.<material>[.two_sided].<pass>.<path>[.mirrored]`,
/// `materials.<material>.decal`, `materials.<material>.post`, `materials.<material>.ui.<format>`,
/// `materials.<material>.particle.<stage>[_pixel]`, `materials.<material>.terrain.<stage>` or
/// `materials.<material>.foliage[_shadow].<stage>`) names one of
/// `material`'s pipelines.
fn is_pipeline_of(label: &str, material: &str) -> bool {
    let Some(rest) = label
        .strip_prefix("materials.")
        .and_then(|l| l.strip_prefix(material))
        .and_then(|l| l.strip_prefix('.'))
    else {
        return false;
    };
    let rest = rest.strip_prefix("two_sided.").unwrap_or(rest);
    let rest = rest.strip_suffix(".mirrored").unwrap_or(rest);
    matches!(
        rest.split('.').collect::<Vec<_>>().as_slice(),
        [
            "gbuffer" | "forward" | "forward_back" | "shadow",
            "static" | "skinned"
        ] | ["decal"]
            | ["post"]
            | ["ui", _]
            | ["volume", _]
            | ["particle", _]
            | ["terrain", _]
            | ["foliage" | "foliage_shadow", _]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{MaterialGraph, NodeOp, StaticSwitchDecl};
    use crate::params::ParameterDecl;
    use crate::{STANDARD_MASKED, STANDARD_OPAQUE};

    fn standard() -> MaterialLibrary {
        MaterialLibrary::standard(MaterialSettings::default())
    }

    #[test]
    fn instances_resolve_through_their_parents() {
        let mut library = standard();
        library
            .add_instance(MaterialInstance::new("red", STANDARD_OPAQUE).with(
                "base_color_factor",
                ParameterValue::Vec4([1.0, 0.0, 0.0, 1.0]),
            ))
            .unwrap();
        let mut rough = MaterialInstance::new("red_rough", "red")
            .with("roughness_factor", ParameterValue::Float(0.9));
        rough.two_sided = Some(true);
        library.add_instance(rough).unwrap();
        let resolved = library.resolve("red_rough").unwrap();
        assert_eq!(resolved.material, STANDARD_OPAQUE);
        assert!(resolved.two_sided);
        assert_eq!(
            resolved.values.get("base_color_factor"),
            Some(&ParameterValue::Vec4([1.0, 0.0, 0.0, 1.0]))
        );
        assert_eq!(
            resolved.values.get("roughness_factor"),
            Some(&ParameterValue::Float(0.9))
        );
        assert!(matches!(
            library.add_instance(MaterialInstance::new("orphan", "nothing")),
            Err(MaterialError::Unknown(_))
        ));
        assert!(matches!(
            library.add_instance(
                MaterialInstance::new("bad", STANDARD_OPAQUE)
                    .with("roughness_factor", ParameterValue::Vec2([0.0, 1.0]))
            ),
            Err(MaterialError::ParameterType { .. })
        ));
    }

    #[test]
    fn a_per_pixel_label_is_its_materials() {
        let label = "materials.test.fire.particle.vfx_sprite_pixel";
        assert!(is_pipeline_of(label, "test.fire"));
        assert!(!is_pipeline_of(label, "test"));
    }

    #[test]
    fn set_parameter_checks_the_declaration() {
        let mut library = standard();
        library
            .add_instance(MaterialInstance::new("leaf", STANDARD_MASKED))
            .unwrap();
        library
            .set_parameter("leaf", "alpha_cutoff", ParameterValue::Float(0.3))
            .unwrap();
        assert_eq!(
            library.resolve("leaf").unwrap().values.get("alpha_cutoff"),
            Some(&ParameterValue::Float(0.3))
        );
        assert!(matches!(
            library.set_parameter("leaf", "nope", ParameterValue::Float(1.0)),
            Err(MaterialError::UnknownParameter(_))
        ));
        assert!(matches!(
            library.set_parameter("leaf", "alpha_cutoff", ParameterValue::Float(f32::NAN)),
            Err(MaterialError::ParameterNotFinite(_))
        ));
        assert!(library
            .set_parameter("ghost", "alpha_cutoff", ParameterValue::Float(0.1))
            .is_err());
    }

    #[test]
    fn a_broken_graph_reports_its_node_and_pin() {
        let library = standard();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        let constant = graph.add(NodeOp::Constant { value: vec![0.5] });
        let normalize = graph.add(NodeOp::Normalize);
        graph.connect(constant, "out", normalize, "x");
        graph.connect_output(normalize, "out", "roughness");
        let compiles = library
            .compile(&Material::new("broken", graph), None)
            .unwrap();
        assert_eq!(compiles.len(), 1);
        assert!(compiles[0].compiled.is_none());
        let error = compiles[0]
            .diagnostics
            .iter()
            .find(|d| d.is_error())
            .expect("an error");
        assert_eq!(error.node, Some(normalize));
        assert_eq!(error.pin.as_deref(), Some("x"));
    }

    #[test]
    fn the_report_counts_permutations_and_pipelines() {
        let mut library = standard();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        graph.parameters.push(ParameterDecl::float("wet", 0.0));
        for name in ["rain", "snow"] {
            graph.static_switches.push(StaticSwitchDecl {
                name: name.into(),
                default: false,
            });
        }
        library
            .add_material(Material::new("weather", graph))
            .unwrap();
        let mut two = MaterialInstance::new("leafy", STANDARD_OPAQUE);
        two.two_sided = Some(true);
        library.add_instance(two).unwrap();
        let report = library.permutation_report();
        let row = |name: &str| {
            report
                .materials
                .iter()
                .find(|m| m.material == name)
                .unwrap()
                .clone()
        };
        let weather = row("weather");
        assert_eq!(weather.count, 8);
        assert_eq!(weather.switches, ["rain", "snow"]);
        // Its switches change no code, so its four permutations share one module, drawn in
        // each of the four winding bins.
        assert_eq!(weather.pipelines, Some(4));
        // The standard opaque material is drawn in both cull states.
        assert_eq!(row(STANDARD_OPAQUE).pipelines, Some(8));
        // Masked adds its shadow pipelines; translucent has its four forward pipelines.
        assert_eq!(row(STANDARD_MASKED).pipelines, Some(6));
        assert_eq!(row("standard.translucent").pipelines, Some(4));
        assert_eq!(report.surface, 8 + 2 + 2 + 2);
        assert_eq!(report.error, None);
        let listed: u32 = report.materials.iter().filter_map(|m| m.pipelines).sum();
        assert_eq!(report.pipelines, Some(listed));
    }

    #[test]
    fn the_standard_library_has_decal_and_particle_materials() {
        let report = standard().permutation_report();
        assert_eq!(report.error, None);
        assert_eq!((report.decal, report.decal_budget), (1, 512));
        assert_eq!((report.particle, report.particle_budget), (0, 1024));
        assert_eq!((report.terrain, report.terrain_budget), (0, 64));
        for name in [
            crate::STANDARD_DECAL,
            crate::STANDARD_PARTICLE,
            crate::STANDARD_TERRAIN,
        ] {
            let row = report
                .materials
                .iter()
                .find(|m| m.material == name)
                .unwrap_or_else(|| panic!("{name}"));
            assert_eq!(row.count, 1, "{name}");
        }
    }
}
