//! Materials, material instances, and the standard PBR material that imported glTF materials
//! map onto.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::graph::{MaterialDomain, MaterialGraph, NodeId, NodeOp};
use crate::params::{BuiltinTexture, ParameterDecl, ParameterValue, TextureRef};
use crate::MaterialError;

/// Most links from an instance up to its material: an instance of an instance of ... of a
/// material, four instances deep at most.
pub const MAX_INSTANCE_DEPTH: usize = 4;

/// The standard PBR material for opaque surfaces.
pub const STANDARD_OPAQUE: &str = "standard.opaque";
/// The standard PBR material for alpha-tested surfaces.
pub const STANDARD_MASKED: &str = "standard.masked";
/// The standard PBR material for blended surfaces. It compiles and validates, but v1 has no
/// forward pass to draw it in.
pub const STANDARD_TRANSLUCENT: &str = "standard.translucent";

/// A material: a graph plus the render state the graph does not hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    pub graph: MaterialGraph,
    /// Draws back faces too. An instance may override it.
    #[serde(default)]
    pub two_sided: bool,
}

impl Material {
    pub fn new(name: impl Into<String>, graph: MaterialGraph) -> Self {
        Self {
            name: name.into(),
            graph,
            two_sided: false,
        }
    }

    pub fn domain(&self) -> MaterialDomain {
        self.graph.domain
    }

    pub fn to_ron(&self) -> Result<String, MaterialError> {
        euc_reflect::to_ron(self).map_err(|err| MaterialError::Format(err.to_string()))
    }

    pub fn from_ron(text: &str) -> Result<Self, MaterialError> {
        let material: Self =
            euc_reflect::from_ron(text).map_err(|err| MaterialError::Format(err.to_string()))?;
        // Checks the graph version the same way a graph file does.
        MaterialGraph::from_ron(&material.graph.to_ron()?)?;
        Ok(material)
    }
}

/// Parameter values and static switches over a parent material or instance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialInstance {
    pub name: String,
    /// The material or instance this one overrides.
    pub parent: String,
    #[serde(default)]
    pub overrides: BTreeMap<String, ParameterValue>,
    /// Static switch values. They pick a compiled permutation.
    #[serde(default)]
    pub static_switches: BTreeMap<String, bool>,
    /// Overrides the material's `two_sided`.
    #[serde(default)]
    pub two_sided: Option<bool>,
}

impl MaterialInstance {
    pub fn new(name: impl Into<String>, parent: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            parent: parent.into(),
            ..Self::default()
        }
    }

    /// Sets an override; builder style.
    pub fn with(mut self, name: impl Into<String>, value: ParameterValue) -> Self {
        self.overrides.insert(name.into(), value);
        self
    }

    pub fn with_switch(mut self, name: impl Into<String>, on: bool) -> Self {
        self.static_switches.insert(name.into(), on);
        self
    }

    pub fn to_ron(&self) -> Result<String, MaterialError> {
        euc_reflect::to_ron(self).map_err(|err| MaterialError::Format(err.to_string()))
    }

    pub fn from_ron(text: &str) -> Result<Self, MaterialError> {
        euc_reflect::from_ron(text).map_err(|err| MaterialError::Format(err.to_string()))
    }
}

/// How a PBR material treats alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum PbrAlphaMode {
    #[default]
    Opaque,
    /// Alpha-tested at the cutoff.
    Mask(f32),
    Blend,
}

/// Plain metallic-roughness material data, as glTF and most importers describe a material.
/// Textures are named by the key the runtime registers them under.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrMaterialData {
    pub name: String,
    /// Linear base colour and alpha factor.
    pub base_color: [f32; 4],
    pub base_color_texture: Option<String>,
    pub metallic: f32,
    pub roughness: f32,
    /// glTF packing: green is roughness, blue is metallic.
    pub metallic_roughness_texture: Option<String>,
    /// Tangent-space normal map, RGB.
    pub normal_texture: Option<String>,
    pub normal_scale: f32,
    /// Linear emitted radiance factor.
    pub emissive: [f32; 3],
    pub emissive_texture: Option<String>,
    /// Baked ambient occlusion in the red channel, as glTF's `occlusionTexture`.
    pub occlusion_texture: Option<String>,
    /// How much of the occlusion applies: 0 none, 1 all of it.
    pub occlusion_strength: f32,
    /// The UV set the occlusion map reads: 0 or 1 (glTF's `texCoord`); higher reads set 1.
    pub occlusion_uv_set: u32,
    pub alpha_mode: PbrAlphaMode,
    pub double_sided: bool,
}

impl Default for PbrMaterialData {
    /// The glTF defaults: white, fully metallic, fully rough.
    fn default() -> Self {
        Self {
            name: String::new(),
            base_color: [1.0; 4],
            base_color_texture: None,
            metallic: 1.0,
            roughness: 1.0,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            emissive: [0.0; 3],
            emissive_texture: None,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            occlusion_uv_set: 0,
            alpha_mode: PbrAlphaMode::Opaque,
            double_sided: false,
        }
    }
}

impl PbrMaterialData {
    /// The standard material this data maps onto.
    pub fn material_name(&self) -> &'static str {
        match self.alpha_mode {
            PbrAlphaMode::Opaque => STANDARD_OPAQUE,
            PbrAlphaMode::Mask(_) => STANDARD_MASKED,
            PbrAlphaMode::Blend => STANDARD_TRANSLUCENT,
        }
    }

    /// An instance of the matching standard material carrying every factor and texture.
    /// Non-finite factors are an error.
    pub fn to_instance(&self) -> Result<MaterialInstance, MaterialError> {
        let finite = |name: &str, values: &[f32]| {
            if values.iter().all(|v| v.is_finite()) {
                Ok(())
            } else {
                Err(MaterialError::ParameterNotFinite(format!(
                    "{}.{name}",
                    self.name
                )))
            }
        };
        finite("base_color", &self.base_color)?;
        finite(
            "metallic",
            &[self.metallic, self.roughness, self.normal_scale],
        )?;
        finite("emissive", &self.emissive)?;
        finite("occlusion_strength", &[self.occlusion_strength])?;
        let texture = |name: &Option<String>, fallback: BuiltinTexture| {
            ParameterValue::Texture(match name {
                Some(name) => TextureRef::Named(name.clone()),
                None => TextureRef::Builtin(fallback),
            })
        };
        let mut instance = MaterialInstance::new(self.name.clone(), self.material_name())
            .with(BASE_COLOR_FACTOR, ParameterValue::Vec4(self.base_color))
            .with(
                BASE_COLOR_MAP,
                texture(&self.base_color_texture, BuiltinTexture::White),
            )
            .with(
                METALLIC_FACTOR,
                ParameterValue::Float(self.metallic.clamp(0.0, 1.0)),
            )
            .with(
                ROUGHNESS_FACTOR,
                ParameterValue::Float(self.roughness.clamp(0.0, 1.0)),
            )
            .with(
                METAL_ROUGH_MAP,
                texture(&self.metallic_roughness_texture, BuiltinTexture::White),
            )
            .with(
                NORMAL_MAP,
                texture(&self.normal_texture, BuiltinTexture::FlatNormal),
            )
            .with(NORMAL_SCALE, ParameterValue::Float(self.normal_scale))
            .with(EMISSIVE_FACTOR, ParameterValue::Vec3(self.emissive))
            .with(
                EMISSIVE_MAP,
                texture(&self.emissive_texture, BuiltinTexture::White),
            )
            .with(
                OCCLUSION_MAP,
                texture(&self.occlusion_texture, BuiltinTexture::White),
            )
            .with(
                OCCLUSION_STRENGTH,
                ParameterValue::Float(self.occlusion_strength.clamp(0.0, 1.0)),
            )
            .with(
                OCCLUSION_UV1,
                ParameterValue::Float(if self.occlusion_uv_set > 0 { 1.0 } else { 0.0 }),
            );
        if let PbrAlphaMode::Mask(cutoff) = self.alpha_mode {
            finite("alpha_cutoff", &[cutoff])?;
            instance = instance.with(ALPHA_CUTOFF, ParameterValue::Float(cutoff.clamp(0.0, 1.0)));
        }
        instance.two_sided = Some(self.double_sided);
        Ok(instance)
    }
}

pub const BASE_COLOR_FACTOR: &str = "base_color_factor";
pub const BASE_COLOR_MAP: &str = "base_color_map";
pub const METALLIC_FACTOR: &str = "metallic_factor";
pub const ROUGHNESS_FACTOR: &str = "roughness_factor";
pub const METAL_ROUGH_MAP: &str = "metal_rough_map";
pub const NORMAL_MAP: &str = "normal_map";
pub const NORMAL_SCALE: &str = "normal_scale";
pub const EMISSIVE_FACTOR: &str = "emissive_factor";
pub const EMISSIVE_MAP: &str = "emissive_map";
pub const ALPHA_CUTOFF: &str = "alpha_cutoff";
pub const OCCLUSION_MAP: &str = "occlusion_map";
pub const OCCLUSION_STRENGTH: &str = "occlusion_strength";
/// 0 reads the occlusion map with UV set 0, 1 with UV set 1.
pub const OCCLUSION_UV1: &str = "occlusion_uv1";

/// The standard metallic-roughness material for a domain: `base_color_factor * base_color_map`,
/// roughness and metallic from the green and blue of `metal_rough_map` times their factors, a
/// tangent-space `normal_map` scaled by `normal_scale`, `emissive_factor * emissive_map`, and
/// occlusion from the red of `occlusion_map`, applied by `occlusion_strength` and read with UV
/// set 0 or, with `occlusion_uv1` at 1, UV set 1.
/// Masked surfaces test the base alpha against `alpha_cutoff`; translucent ones blend by it.
/// Missing textures default to white (and a flat normal), so one permutation serves every
/// combination of textures.
pub fn standard_material(domain: MaterialDomain) -> Material {
    let name = match domain {
        MaterialDomain::Masked => STANDARD_MASKED,
        MaterialDomain::Translucent => STANDARD_TRANSLUCENT,
        _ => STANDARD_OPAQUE,
    };
    let mut graph = MaterialGraph::new(domain);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [0.8, 0.8, 0.8, 1.0]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::float(METALLIC_FACTOR, 0.0),
        ParameterDecl::float(ROUGHNESS_FACTOR, 0.5),
        ParameterDecl::texture(METAL_ROUGH_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::texture(NORMAL_MAP, TextureRef::Builtin(BuiltinTexture::FlatNormal)),
        ParameterDecl::float(NORMAL_SCALE, 1.0),
        ParameterDecl::vec3(EMISSIVE_FACTOR, [0.0; 3]),
        ParameterDecl::texture(EMISSIVE_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::texture(OCCLUSION_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::float(OCCLUSION_STRENGTH, 1.0),
        ParameterDecl::float(OCCLUSION_UV1, 0.0),
    ];
    if domain == MaterialDomain::Masked {
        graph
            .parameters
            .push(ParameterDecl::float(ALPHA_CUTOFF, 0.5));
    }
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let sample = |graph: &mut MaterialGraph, map: &str| -> NodeId {
        let texture = param(graph, map);
        let node = graph.add(NodeOp::TextureSample);
        graph.connect(texture, "out", node, "texture");
        node
    };
    let multiply = |graph: &mut MaterialGraph, a: (NodeId, &str), b: (NodeId, &str)| {
        let node = graph.add(NodeOp::Multiply);
        graph.connect(a.0, a.1, node, "a");
        graph.connect(b.0, b.1, node, "b");
        node
    };

    let base_map = sample(&mut graph, BASE_COLOR_MAP);
    let base_factor = param(&mut graph, BASE_COLOR_FACTOR);
    let base = multiply(&mut graph, (base_map, "rgba"), (base_factor, "out"));
    graph.connect_output(base, "out", "base_color");

    let metal_rough = sample(&mut graph, METAL_ROUGH_MAP);
    let roughness_factor = param(&mut graph, ROUGHNESS_FACTOR);
    let roughness = multiply(&mut graph, (metal_rough, "g"), (roughness_factor, "out"));
    graph.connect_output(roughness, "out", "roughness");
    let metallic_factor = param(&mut graph, METALLIC_FACTOR);
    let metallic = multiply(&mut graph, (metal_rough, "b"), (metallic_factor, "out"));
    graph.connect_output(metallic, "out", "metallic");

    let normal_map = sample(&mut graph, NORMAL_MAP);
    let normal_scale = param(&mut graph, NORMAL_SCALE);
    let normal = graph.add(NodeOp::NormalMapUnpack { two_channel: false });
    graph.connect(normal_map, "rgb", normal, "texel");
    graph.connect(normal_scale, "out", normal, "strength");
    graph.connect_output(normal, "out", "normal");

    let emissive_map = sample(&mut graph, EMISSIVE_MAP);
    let emissive_factor = param(&mut graph, EMISSIVE_FACTOR);
    let emissive = multiply(&mut graph, (emissive_map, "rgb"), (emissive_factor, "out"));
    graph.connect_output(emissive, "out", "emissive");

    if domain != MaterialDomain::Translucent {
        let uv0 = graph.add(NodeOp::TexCoord);
        let uv1 = graph.add(NodeOp::TexCoord1);
        let pick = param(&mut graph, OCCLUSION_UV1);
        let uv = graph.add(NodeOp::Lerp);
        graph.connect(uv0, "out", uv, "a");
        graph.connect(uv1, "out", uv, "b");
        graph.connect(pick, "out", uv, "t");
        let occlusion_map = sample(&mut graph, OCCLUSION_MAP);
        graph.connect(uv, "out", occlusion_map, "uv");
        let one = graph.add(NodeOp::Constant { value: vec![1.0] });
        let strength = param(&mut graph, OCCLUSION_STRENGTH);
        let occlusion = graph.add(NodeOp::Lerp);
        graph.connect(one, "out", occlusion, "a");
        graph.connect(occlusion_map, "r", occlusion, "b");
        graph.connect(strength, "out", occlusion, "t");
        graph.connect_output(occlusion, "out", "occlusion");
    }

    match domain {
        MaterialDomain::Masked => {
            let alpha = graph.add(NodeOp::Swizzle { mask: "a".into() });
            graph.connect(base, "out", alpha, "x");
            graph.connect_output(alpha, "out", "opacity_mask");
            let cutoff = param(&mut graph, ALPHA_CUTOFF);
            graph.connect_output(cutoff, "out", "alpha_cutoff");
        }
        MaterialDomain::Translucent => {
            let alpha = graph.add(NodeOp::Swizzle { mask: "a".into() });
            graph.connect(base, "out", alpha, "x");
            graph.connect_output(alpha, "out", "opacity");
        }
        _ => {}
    }
    Material::new(name, graph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::CompileOptions;
    use crate::params::ParamType;

    #[test]
    fn standard_materials_compile_in_every_built_domain() {
        for domain in [
            MaterialDomain::Surface,
            MaterialDomain::Masked,
            MaterialDomain::Translucent,
        ] {
            let material = standard_material(domain);
            let compiled = material
                .graph
                .compile(&CompileOptions::default())
                .unwrap_or_else(|err| panic!("{domain:?}: {err}"));
            assert!(compiled.uses_normal);
            // Translucent surfaces do not write the G-buffer, so they skip the occlusion map.
            let maps = if domain == MaterialDomain::Translucent {
                4
            } else {
                5
            };
            assert_eq!(compiled.cost.texture_samples, maps, "{domain:?}");
            assert_eq!(
                compiled.layout.texture_names().len(),
                5,
                "every declared map binds"
            );
            if domain == MaterialDomain::Masked {
                assert!(compiled.wgsl.contains("discard"));
            }
        }
    }

    #[test]
    fn gltf_like_data_maps_onto_the_standard_material() {
        let data = PbrMaterialData {
            name: "leaf".into(),
            base_color: [0.2, 0.6, 0.1, 1.0],
            base_color_texture: Some("leaf_albedo".into()),
            alpha_mode: PbrAlphaMode::Mask(0.4),
            double_sided: true,
            roughness: 0.7,
            metallic: 0.0,
            ..PbrMaterialData::default()
        };
        let instance = data.to_instance().unwrap();
        assert_eq!(instance.parent, STANDARD_MASKED);
        assert_eq!(instance.two_sided, Some(true));
        assert_eq!(
            instance.overrides[BASE_COLOR_MAP],
            ParameterValue::Texture(TextureRef::Named("leaf_albedo".into()))
        );
        assert_eq!(
            instance.overrides[NORMAL_MAP],
            ParameterValue::Texture(TextureRef::Builtin(BuiltinTexture::FlatNormal))
        );
        assert_eq!(instance.overrides[ALPHA_CUTOFF], ParameterValue::Float(0.4));
        // Every override fits the parameter it names.
        let material = standard_material(MaterialDomain::Masked);
        for (name, value) in &instance.overrides {
            let decl = material
                .graph
                .parameters
                .iter()
                .find(|d| &d.name == name)
                .unwrap_or_else(|| panic!("{name}"));
            assert!(value.fits(decl.ty), "{name}");
        }
        let blend = PbrMaterialData {
            alpha_mode: PbrAlphaMode::Blend,
            ..PbrMaterialData::default()
        };
        assert_eq!(blend.material_name(), STANDARD_TRANSLUCENT);
        let bad = PbrMaterialData {
            metallic: f32::NAN,
            ..PbrMaterialData::default()
        };
        assert!(bad.to_instance().is_err());
        assert_eq!(
            material
                .graph
                .parameters
                .iter()
                .filter(|d| d.ty == ParamType::Texture2D)
                .count(),
            5
        );
    }

    #[test]
    fn materials_and_instances_round_trip_as_ron() {
        let material = standard_material(MaterialDomain::Surface);
        let back = Material::from_ron(&material.to_ron().unwrap()).unwrap();
        assert_eq!(back, material);
        let instance = MaterialInstance::new("red", STANDARD_OPAQUE)
            .with(
                BASE_COLOR_FACTOR,
                ParameterValue::Vec4([1.0, 0.0, 0.0, 1.0]),
            )
            .with_switch("detail", true);
        let back = MaterialInstance::from_ron(&instance.to_ron().unwrap()).unwrap();
        assert_eq!(back, instance);
    }
}
