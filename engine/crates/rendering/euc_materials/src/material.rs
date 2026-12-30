//! Materials, material instances, and the standard PBR material that imported glTF materials
//! map onto.

use std::collections::BTreeMap;

use euc_renderer::MaterialWeather;
use serde::{Deserialize, Serialize};

use crate::graph::{MaterialDomain, MaterialGraph, NodeId, NodeOp};
use crate::params::{BuiltinTexture, ParamType, ParameterDecl, ParameterValue, TextureRef};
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

/// The standard deferred box decal.
pub const STANDARD_DECAL: &str = "standard.decal";
/// The standard particle material: unlit, alpha-blended, coloured by its vertex stage.
pub const STANDARD_PARTICLE: &str = "standard.particle";
/// The standard flipbook particle material: unlit, alpha-blended, blending a stage's two
/// flipbook frames, optionally along a motion-vector atlas (`motion_vectors`, VFX-07).
pub const STANDARD_PARTICLE_FLIPBOOK: &str = "standard.particle_flipbook";

/// The standard terrain material: each layer's table colour and roughness over its maps.
pub const STANDARD_TERRAIN: &str = "standard.terrain";

/// The standard post-process material: the scene, passed through.
pub const STANDARD_POST: &str = "standard.post";

/// The standard UI material: an image times the quad's tint.
pub const STANDARD_UI: &str = "standard.ui";

/// The standard volume material: a uniform medium from its parameters.
pub const STANDARD_VOLUME: &str = "standard.volume";

/// The standard foliage material: the plant's colour from its stage over an optional card map.
pub const STANDARD_FOLIAGE: &str = "standard.foliage";

/// G-buffer channels a decal material writes. All four are required when written in RON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecalChannels {
    /// Albedo RGB. Material occlusion (albedo alpha) is never written.
    pub base_color: bool,
    /// The octahedral normal (gbuffer.normal xy).
    pub normal: bool,
    /// Roughness and metallic (gbuffer.normal zw).
    pub roughness_metallic: bool,
    /// Emitted radiance (gbuffer.emissive rgb).
    pub emissive: bool,
}

impl DecalChannels {
    pub const NONE: Self = Self {
        base_color: false,
        normal: false,
        roughness_metallic: false,
        emissive: false,
    };
    pub const ALL: Self = Self {
        base_color: true,
        normal: true,
        roughness_metallic: true,
        emissive: true,
    };
    pub const BASE_COLOR: Self = Self {
        base_color: true,
        ..Self::NONE
    };
    pub const NORMAL: Self = Self {
        normal: true,
        ..Self::NONE
    };
    pub const ROUGHNESS_METALLIC: Self = Self {
        roughness_metallic: true,
        ..Self::NONE
    };
    pub const EMISSIVE: Self = Self {
        emissive: true,
        ..Self::NONE
    };

    pub fn union(self, other: Self) -> Self {
        Self {
            base_color: self.base_color || other.base_color,
            normal: self.normal || other.normal,
            roughness_metallic: self.roughness_metallic || other.roughness_metallic,
            emissive: self.emissive || other.emissive,
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::NONE
    }

    /// The decal writes `gbuffer.normal`, so it needs the normal merge.
    pub fn needs_merge(self) -> bool {
        self.normal || self.roughness_metallic
    }
}

impl Default for DecalChannels {
    fn default() -> Self {
        Self::ALL
    }
}

/// Options of a Decal-domain material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DecalOptions {
    #[serde(default)]
    pub channels: DecalChannels,
}

/// How a surface material takes decals. Stored as renderer material flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DecalReceiver {
    #[default]
    All,
    /// Decals write base colour, roughness/metallic and emission here, never the normal.
    NoNormals,
    /// Decals write nothing here.
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParticleLighting {
    /// base + emissive. The cheap default.
    #[default]
    Unlit,
    /// base × the stage's `lighting` + emissive: the stage lights each vertex from the
    /// renderer's forward lighting (VFX-07).
    Lit,
    /// base × the lighting volume's irradiance along the vertex normal / π + emissive (VFX-27):
    /// local lights with their shadows, the probes or the sky's SH, and the directional lights,
    /// in O(1) a vertex whatever the number of lights. A stage without volume entries lights
    /// it as `Lit`.
    Volume,
    /// base × the lighting volume's mean radiance + emissive (VFX-27): for sprites that
    /// scatter light every way alike (smoke, dust), so they do not darken facing away.
    VolumeIsotropic,
    /// base × the light `Lit` gives, evaluated at each pixel along the graph's `normal` in the
    /// stage's tangent frame + emissive (VFX-17): for a few large sprites (a fireball, hero
    /// smoke). The only particle lighting that reads `normal`. A stage without a pixel part
    /// lights it as `Lit`, and so does VFX at `vfx.tier` Low.
    LitPerPixel,
}

impl ParticleLighting {
    /// Every variant but `Unlit`: the fragment multiplies base colour by a lighting term.
    pub fn is_lit(self) -> bool {
        self != ParticleLighting::Unlit
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParticleBlend {
    /// Output (rgb·a, a).
    #[default]
    Alpha,
    /// Output (rgb·a, 0): adds light, occludes nothing.
    Additive,
    /// The graph's colour is already multiplied by its opacity: output (rgb·fade, a).
    Premultiplied,
}

/// Options of a Particle-domain material. They are packed into the parameter block header, so
/// they cost no permutations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParticleOptions {
    #[serde(default)]
    pub lighting: ParticleLighting,
    #[serde(default)]
    pub blend: ParticleBlend,
}

/// How a translucent surface is lit (REND-07).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TranslucentLighting {
    /// The frame's forward light: directional lights and the sky, unshadowed.
    #[default]
    Lit,
    /// base · opacity + emissive.
    Unlit,
}

/// How a translucent surface blends over the scene (REND-07).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TranslucentBlend {
    /// Over the scene by opacity.
    #[default]
    Alpha,
    /// Adds light, occludes nothing.
    Additive,
}

fn yes() -> bool {
    true
}

fn all() -> f32 {
    1.0
}

/// Options of a Translucent-domain material (REND-07). They are packed into the parameter
/// block header, so they cost no permutations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TranslucentOptions {
    #[serde(default)]
    pub lighting: TranslucentLighting,
    #[serde(default)]
    pub blend: TranslucentBlend,
    /// Alpha blend only: reflections and emission keep full strength at low opacity (glass).
    #[serde(default = "yes")]
    pub preserve_specular: bool,
}

impl Default for TranslucentOptions {
    fn default() -> Self {
        Self {
            lighting: TranslucentLighting::Lit,
            blend: TranslucentBlend::Alpha,
            preserve_specular: true,
        }
    }
}

impl TranslucentOptions {
    /// The header bits `TRANSLUCENT_WGSL`'s `translucent_shade` reads.
    pub fn bits(self) -> u32 {
        use euc_renderer::translucency::{OPTION_ADDITIVE, OPTION_LIT, OPTION_PRESERVE_SPECULAR};
        let lit = if self.lighting == TranslucentLighting::Lit {
            OPTION_LIT
        } else {
            0
        };
        let blend = match self.blend {
            TranslucentBlend::Alpha => 0,
            TranslucentBlend::Additive => OPTION_ADDITIVE,
        };
        let preserve = if self.preserve_specular {
            OPTION_PRESERVE_SPECULAR
        } else {
            0
        };
        lit | blend | preserve
    }
}

/// A material: a graph plus the render state the graph does not hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    pub graph: MaterialGraph,
    /// Draws back faces too. An instance may override it. Ignored by Decal and Particle
    /// materials, whose cull state is fixed.
    #[serde(default)]
    pub two_sided: bool,
    /// Back faces keep the mesh's normal instead of turning it to the eye, so both sides of a
    /// leaf are lit the same. An instance may override it. Read with `two_sided`, by the
    /// Surface, Masked and Translucent domains.
    #[serde(default)]
    pub keep_normal: bool,
    /// How much light a thin surface lets through to its far side: 0 none, 1 as much as it
    /// reflects ([`crate::leaf`]). An instance may override it. Surface and Masked domains with
    /// the standard shading model only.
    #[serde(default)]
    pub light_through: f32,
    /// How much of the fog and haze in front of it the surface takes: 1 all of it, 0 none, so far
    /// hills stay clear while the ground near them fades. An instance may override it. Surface
    /// and Masked domains only (ENV-45).
    #[serde(default = "all")]
    pub fog: f32,
    /// What the surface takes of the weather: how much water it soaks up, and whether water,
    /// puddles and snow lie on it. By default all of it, but no puddles or snow on what is
    /// skinned. An instance may override it. Surface and Masked domains only (ENV-35).
    #[serde(default)]
    pub weather: MaterialWeather,
    /// Decal domain only; ignored by other domains.
    #[serde(default)]
    pub decal: DecalOptions,
    /// Particle domain only; ignored by other domains.
    #[serde(default)]
    pub particle: ParticleOptions,
    /// Surface and Masked domains: how this material takes decals. Ignored by other domains.
    #[serde(default)]
    pub decal_receiver: DecalReceiver,
    /// Translucent domain only; ignored by other domains.
    #[serde(default)]
    pub translucent: TranslucentOptions,
}

impl Material {
    pub fn new(name: impl Into<String>, graph: MaterialGraph) -> Self {
        Self {
            name: name.into(),
            graph,
            two_sided: false,
            keep_normal: false,
            light_through: 0.0,
            fog: 1.0,
            weather: MaterialWeather::default(),
            decal: DecalOptions::default(),
            particle: ParticleOptions::default(),
            decal_receiver: DecalReceiver::default(),
            translucent: TranslucentOptions::default(),
        }
    }

    /// Refuses a Decal-domain material that writes no channel.
    pub fn check_options(&self) -> Result<(), MaterialError> {
        if self.graph.domain == MaterialDomain::Decal && self.decal.channels.is_empty() {
            return Err(MaterialError::Format(format!(
                "decal material {} writes no channel",
                self.name
            )));
        }
        Ok(())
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
    /// Overrides the material's `keep_normal`.
    #[serde(default)]
    pub keep_normal: Option<bool>,
    /// Overrides the material's `light_through`.
    #[serde(default)]
    pub light_through: Option<f32>,
    /// Overrides the material's `fog`.
    #[serde(default)]
    pub fog: Option<f32>,
    /// Overrides the material's `weather`, all of it.
    #[serde(default)]
    pub weather: Option<MaterialWeather>,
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
    /// With `double_sided`: the back keeps the mesh's normal, so a leaf is lit the same from
    /// both sides.
    #[serde(default)]
    pub keep_normal: bool,
    /// How much light passes through to the far side: 0 none, 1 as much as is reflected. Opaque
    /// and masked materials only.
    #[serde(default)]
    pub light_through: f32,
    /// How much of the fog the surface takes: 1 all of it, 0 none. Opaque and masked materials
    /// only.
    #[serde(default = "all")]
    pub fog: f32,
    /// What the surface takes of the weather: how much water it soaks up, and whether water,
    /// puddles and snow lie on it. By default all of it, but no puddles or snow on what is
    /// skinned. Opaque and masked materials only.
    #[serde(default)]
    pub weather: MaterialWeather,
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
            keep_normal: false,
            light_through: 0.0,
            fog: 1.0,
            weather: MaterialWeather::default(),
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
        finite("light_through", &[self.light_through])?;
        finite("fog", &[self.fog])?;
        finite("weather.porosity", self.weather.porosity.as_slice())?;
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
        // Written only when asked for, so an instance over a leaf material keeps its parent's.
        instance.keep_normal = self.keep_normal.then_some(true);
        instance.light_through =
            (self.light_through > 0.0).then_some(self.light_through.clamp(0.0, 1.0));
        instance.fog = (self.fog < 1.0).then_some(self.fog.max(0.0));
        instance.weather = (self.weather != MaterialWeather::default()).then_some(self.weather);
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

/// An atlas rectangle: the scale in xy and the offset in zw (`standard.decal`).
pub const UV_RECT: &str = "uv_rect";

/// The standard deferred box decal (channels `ALL`): `uv = TexCoord * uv_rect.xy + uv_rect.zw`,
/// base colour and opacity from `base_color_factor * base_color_map(uv)`, a tangent-space
/// `normal_map` scaled by `normal_scale`, and roughness, metallic and emission from their factors.
pub fn standard_decal_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Decal);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::texture(NORMAL_MAP, TextureRef::Builtin(BuiltinTexture::FlatNormal)),
        ParameterDecl::float(NORMAL_SCALE, 1.0),
        ParameterDecl::float(ROUGHNESS_FACTOR, 0.5),
        ParameterDecl::float(METALLIC_FACTOR, 0.0),
        ParameterDecl::vec3(EMISSIVE_FACTOR, [0.0; 3]),
        ParameterDecl::new(
            UV_RECT,
            ParamType::Vec4,
            ParameterValue::Vec4([1.0, 1.0, 0.0, 0.0]),
        ),
    ];
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let rect = param(&mut graph, UV_RECT);
    let scale = graph.add(NodeOp::Swizzle { mask: "xy".into() });
    graph.connect(rect, "out", scale, "x");
    let offset = graph.add(NodeOp::Swizzle { mask: "zw".into() });
    graph.connect(rect, "out", offset, "x");
    let uv_in = graph.add(NodeOp::TexCoord);
    let uv = graph.add(NodeOp::TilingOffset);
    graph.connect(uv_in, "out", uv, "uv");
    graph.connect(scale, "out", uv, "tiling");
    graph.connect(offset, "out", uv, "offset");

    let sample = |graph: &mut MaterialGraph, map: &str| -> NodeId {
        let texture = param(graph, map);
        let node = graph.add(NodeOp::TextureSample);
        graph.connect(texture, "out", node, "texture");
        graph.connect(uv, "out", node, "uv");
        node
    };
    let base_map = sample(&mut graph, BASE_COLOR_MAP);
    let base_factor = param(&mut graph, BASE_COLOR_FACTOR);
    let base = graph.add(NodeOp::Multiply);
    graph.connect(base_map, "rgba", base, "a");
    graph.connect(base_factor, "out", base, "b");
    let rgb = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    graph.connect(base, "out", rgb, "x");
    graph.connect_output(rgb, "out", "base_color");
    let alpha = graph.add(NodeOp::Swizzle { mask: "a".into() });
    graph.connect(base, "out", alpha, "x");
    graph.connect_output(alpha, "out", "opacity");

    let normal_map = sample(&mut graph, NORMAL_MAP);
    let normal_scale = param(&mut graph, NORMAL_SCALE);
    let normal = graph.add(NodeOp::NormalMapUnpack { two_channel: false });
    graph.connect(normal_map, "rgb", normal, "texel");
    graph.connect(normal_scale, "out", normal, "strength");
    graph.connect_output(normal, "out", "normal");

    for (name, pin) in [
        (ROUGHNESS_FACTOR, "roughness"),
        (METALLIC_FACTOR, "metallic"),
        (EMISSIVE_FACTOR, "emissive"),
    ] {
        let node = param(&mut graph, name);
        graph.connect_output(node, "out", pin);
    }
    Material::new(STANDARD_DECAL, graph)
}

/// The standard particle material (`Unlit`, `Alpha`): base colour and opacity from
/// `base_color_factor * base_color_map(uv) * VertexColor`, emission from `emissive_factor`.
pub fn standard_particle_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Particle);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::vec3(EMISSIVE_FACTOR, [0.0; 3]),
    ];
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let texture = param(&mut graph, BASE_COLOR_MAP);
    let base_map = graph.add(NodeOp::TextureSample);
    graph.connect(texture, "out", base_map, "texture");
    let base_factor = param(&mut graph, BASE_COLOR_FACTOR);
    let tinted = graph.add(NodeOp::Multiply);
    graph.connect(base_map, "rgba", tinted, "a");
    graph.connect(base_factor, "out", tinted, "b");
    let color = graph.add(NodeOp::VertexColor);
    let base = graph.add(NodeOp::Multiply);
    graph.connect(tinted, "out", base, "a");
    graph.connect(color, "rgba", base, "b");
    let rgb = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    graph.connect(base, "out", rgb, "x");
    graph.connect_output(rgb, "out", "base_color");
    let alpha = graph.add(NodeOp::Swizzle { mask: "a".into() });
    graph.connect(base, "out", alpha, "x");
    graph.connect_output(alpha, "out", "opacity");
    let emissive = param(&mut graph, EMISSIVE_FACTOR);
    graph.connect_output(emissive, "out", "emissive");
    Material::new(STANDARD_PARTICLE, graph)
}

/// `standard.post` (MAT-17): PostProcess domain. The scene's colour at the pixel, at full
/// opacity: it draws the image it reads. The starting graph for a post material.
pub fn standard_post_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::PostProcess);
    let scene = graph.add(NodeOp::SceneColor);
    graph.connect_output(scene, "rgb", "emissive");
    Material::new(STANDARD_POST, graph)
}

/// `standard.ui` (MAT-18): Ui domain. `base_color_map` (white by default) at the quad's uv,
/// times `base_color_factor` and the quad's tint: colour and opacity. The starting graph for a
/// UI material.
pub fn standard_ui_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Ui);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
    ];
    let texture = graph.add(NodeOp::Parameter {
        name: BASE_COLOR_MAP.into(),
    });
    let map = graph.add(NodeOp::TextureSample);
    graph.connect(texture, "out", map, "texture");
    let factor = graph.add(NodeOp::Parameter {
        name: BASE_COLOR_FACTOR.into(),
    });
    let tinted = graph.add(NodeOp::Multiply);
    graph.connect(map, "rgba", tinted, "a");
    graph.connect(factor, "out", tinted, "b");
    let tint = graph.add(NodeOp::VertexColor);
    let colour = graph.add(NodeOp::Multiply);
    graph.connect(tinted, "out", colour, "a");
    graph.connect(tint, "rgba", colour, "b");
    let rgb = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    graph.connect(colour, "out", rgb, "x");
    graph.connect_output(rgb, "out", "base_color");
    let alpha = graph.add(NodeOp::Swizzle { mask: "a".into() });
    graph.connect(colour, "out", alpha, "x");
    graph.connect_output(alpha, "out", "opacity");
    Material::new(STANDARD_UI, graph)
}

/// `standard.volume` (MAT-16): Volume domain. A uniform medium: `density` (extinction per
/// metre, 0.02 by default), `albedo` (0.9 grey) and `emission` (none). The starting graph for a
/// volume material, and what a volume stage dispatches while a material compiles.
pub fn standard_volume_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Volume);
    graph.parameters = vec![
        ParameterDecl::float("density", 0.02),
        ParameterDecl::color("albedo", [0.9, 0.9, 0.9, 1.0]),
        ParameterDecl::vec3("emission", [0.0; 3]),
    ];
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let density = param(&mut graph, "density");
    graph.connect_output(density, "out", "density");
    let albedo = param(&mut graph, "albedo");
    graph.connect_output(albedo, "out", "base_color");
    let emission = param(&mut graph, "emission");
    graph.connect_output(emission, "out", "emissive");
    Material::new(STANDARD_VOLUME, graph)
}

/// `standard.foliage` (TERR-21): Foliage domain. Base colour is the stage's colour
/// (`material.vertex_color`) times `base_color_factor` (white) times `base_color_map` (white by
/// default) at the blade's uv; the map's alpha is the mask, cut at `alpha_cutoff` (0.5);
/// roughness is `roughness_factor` (0.85), not metallic. With the default map it draws ground
/// cover's tufts exactly as TERR-09's own fragment did. The starting graph for a grass or card
/// material, and what a foliage stage draws while a material compiles.
pub fn standard_foliage_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Foliage);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::float(ROUGHNESS_FACTOR, 0.85),
        ParameterDecl::float(ALPHA_CUTOFF, 0.5),
    ];
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let texture = param(&mut graph, BASE_COLOR_MAP);
    let map = graph.add(NodeOp::TextureSample);
    graph.connect(texture, "out", map, "texture");
    let factor = param(&mut graph, BASE_COLOR_FACTOR);
    let tinted = graph.add(NodeOp::Multiply);
    graph.connect(map, "rgba", tinted, "a");
    graph.connect(factor, "out", tinted, "b");
    let plant = graph.add(NodeOp::VertexColor);
    let colour = graph.add(NodeOp::Multiply);
    graph.connect(plant, "rgba", colour, "a");
    graph.connect(tinted, "out", colour, "b");
    let rgb = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    graph.connect(colour, "out", rgb, "x");
    graph.connect_output(rgb, "out", "base_color");
    graph.connect_output(map, "a", "opacity_mask");
    let cutoff = param(&mut graph, ALPHA_CUTOFF);
    graph.connect_output(cutoff, "out", "alpha_cutoff");
    let roughness = param(&mut graph, ROUGHNESS_FACTOR);
    graph.connect_output(roughness, "out", "roughness");
    Material::new(STANDARD_FOLIAGE, graph)
}

/// `standard.terrain` (MAT-10): Terrain domain. For the layer being shaded: base colour is
/// `base_color_factor * layer colour * base colour map`, the normal is the layer's normal map
/// scaled by `normal_scale`, and the surface map gives occlusion (red), roughness (green,
/// times the layer's roughness), metallic (blue) and the blend height (alpha). A layer with no
/// maps is its table colour and roughness, flat, at the middle height.
pub fn standard_terrain_material() -> Material {
    use crate::graph::TerrainMap;
    let mut graph = MaterialGraph::new(MaterialDomain::Terrain);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::float(NORMAL_SCALE, 1.0),
    ];
    let g = &mut graph;
    let layer = g.add(NodeOp::TerrainLayer);
    let base_map = g.add(NodeOp::TerrainLayerTexture {
        map: TerrainMap::BaseColor,
    });
    let factor = g.add(NodeOp::Parameter {
        name: BASE_COLOR_FACTOR.into(),
    });
    let layered = g.add(NodeOp::Multiply);
    g.connect(layer, "color", layered, "a");
    g.connect(base_map, "rgb", layered, "b");
    let factor_rgb = g.add(NodeOp::Swizzle { mask: "rgb".into() });
    g.connect(factor, "out", factor_rgb, "x");
    let base = g.add(NodeOp::Multiply);
    g.connect(layered, "out", base, "a");
    g.connect(factor_rgb, "out", base, "b");
    g.connect_output(base, "out", "base_color");

    let normal_map = g.add(NodeOp::TerrainLayerTexture {
        map: TerrainMap::Normal,
    });
    let strength = g.add(NodeOp::Parameter {
        name: NORMAL_SCALE.into(),
    });
    let normal = g.add(NodeOp::NormalMapUnpack { two_channel: false });
    g.connect(normal_map, "rgb", normal, "texel");
    g.connect(strength, "out", normal, "strength");
    g.connect_output(normal, "out", "normal");

    let surface = g.add(NodeOp::TerrainLayerTexture {
        map: TerrainMap::Surface,
    });
    let roughness = g.add(NodeOp::Multiply);
    g.connect(layer, "roughness", roughness, "a");
    g.connect(surface, "g", roughness, "b");
    g.connect_output(roughness, "out", "roughness");
    g.connect_output(surface, "r", "occlusion");
    g.connect_output(surface, "b", "metallic");
    g.connect_output(surface, "a", "height");
    Material::new(STANDARD_TERRAIN, graph)
}

/// `standard.particle_flipbook`'s motion atlas parameter: a linear texture whose rg in [0, 1]
/// maps to the displacement, in frame UV, from this frame to the next.
pub const MOTION_MAP: &str = "motion_map";
/// How far `motion_map`'s displacement reaches, as a multiple.
pub const MOTION_STRENGTH: &str = "motion_strength";
/// `standard.particle_flipbook`'s static switch for motion-vector blending.
pub const MOTION_VECTORS: &str = "motion_vectors";

/// `standard.particle_flipbook` (VFX-07): Particle domain, unlit, alpha-blended. Off,
/// `c = mix(base(uv), base(uv1), frame_blend)`. With the `motion_vectors` switch, each frame is
/// read displaced along its motion: `m = (motion(uv).rg · 2 − 1) · strength · frame_size`, and
/// `c = mix(base(uv − m0 · blend), base(uv1 + m1 · (1 − blend)), blend)`. Base colour and
/// opacity are `factor · c · vertex colour`; it emits nothing. Authors clone it to make a lit
/// one, since instances cannot override options.
pub fn standard_particle_flipbook_material() -> Material {
    use crate::graph::StaticSwitchDecl;
    let mut graph = MaterialGraph::new(MaterialDomain::Particle);
    graph.parameters = vec![
        ParameterDecl::color(BASE_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::texture(BASE_COLOR_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::texture(MOTION_MAP, TextureRef::Builtin(BuiltinTexture::FlatNormal)),
        ParameterDecl::float(MOTION_STRENGTH, 1.0),
    ];
    graph.static_switches.push(StaticSwitchDecl {
        name: MOTION_VECTORS.into(),
        default: false,
    });
    let g = &mut graph;
    let param = |g: &mut MaterialGraph, name: &str| g.add(NodeOp::Parameter { name: name.into() });
    let binary = |g: &mut MaterialGraph, op: NodeOp, a: (NodeId, &str), b: (NodeId, &str)| {
        let node = g.add(op);
        g.connect(a.0, a.1, node, "a");
        g.connect(b.0, b.1, node, "b");
        node
    };
    let constant = |g: &mut MaterialGraph, v: f32| g.add(NodeOp::Constant { value: vec![v] });
    let sample = |g: &mut MaterialGraph, texture: NodeId, uv: (NodeId, &str)| {
        let node = g.add(NodeOp::TextureSample);
        g.connect(texture, "out", node, "texture");
        g.connect(uv.0, uv.1, node, "uv");
        node
    };
    let lerp = |g: &mut MaterialGraph, a: NodeId, b: NodeId, t: NodeId| {
        let node = g.add(NodeOp::Lerp);
        g.connect(a, "rgba", node, "a");
        g.connect(b, "rgba", node, "b");
        g.connect(t, "frame_blend", node, "t");
        node
    };
    let base_map = param(g, BASE_COLOR_MAP);
    let motion_map = param(g, MOTION_MAP);
    let strength = param(g, MOTION_STRENGTH);
    let uv0 = g.add(NodeOp::TexCoord);
    let uv1 = g.add(NodeOp::TexCoord1);
    let data = g.add(NodeOp::ParticleData);
    let two = constant(g, 2.0);
    let one = constant(g, 1.0);

    // Off: the two frames blended.
    let a = sample(g, base_map, (uv0, "out"));
    let b = sample(g, base_map, (uv1, "out"));
    let off = lerp(g, a, b, data);

    // On: each frame's motion in atlas UV.
    let motion = |g: &mut MaterialGraph, uv: NodeId| {
        let texel = sample(g, motion_map, (uv, "out"));
        let rg = g.add(NodeOp::Swizzle { mask: "rg".into() });
        g.connect(texel, "rgba", rg, "x");
        let doubled = binary(g, NodeOp::Multiply, (rg, "out"), (two, "out"));
        let signed = binary(g, NodeOp::Subtract, (doubled, "out"), (one, "out"));
        let scaled = binary(g, NodeOp::Multiply, (signed, "out"), (strength, "out"));
        binary(g, NodeOp::Multiply, (scaled, "out"), (data, "frame_size"))
    };
    let m0 = motion(g, uv0);
    let m1 = motion(g, uv1);
    let back = binary(g, NodeOp::Multiply, (m0, "out"), (data, "frame_blend"));
    let from = binary(g, NodeOp::Subtract, (uv0, "out"), (back, "out"));
    let rest = g.add(NodeOp::OneMinus);
    g.connect(data, "frame_blend", rest, "x");
    let ahead = binary(g, NodeOp::Multiply, (m1, "out"), (rest, "out"));
    let to = binary(g, NodeOp::Add, (uv1, "out"), (ahead, "out"));
    let a = sample(g, base_map, (from, "out"));
    let b = sample(g, base_map, (to, "out"));
    let on = lerp(g, a, b, data);

    let c = g.add(NodeOp::StaticSwitch {
        name: MOTION_VECTORS.into(),
    });
    g.connect(on, "out", c, "on");
    g.connect(off, "out", c, "off");
    let factor = param(g, BASE_COLOR_FACTOR);
    let tinted = binary(g, NodeOp::Multiply, (c, "out"), (factor, "out"));
    let color = g.add(NodeOp::VertexColor);
    let shaded = binary(g, NodeOp::Multiply, (tinted, "out"), (color, "rgba"));
    let rgb = g.add(NodeOp::Swizzle { mask: "rgb".into() });
    g.connect(shaded, "out", rgb, "x");
    g.connect_output(rgb, "out", "base_color");
    let alpha = g.add(NodeOp::Swizzle { mask: "a".into() });
    g.connect(shaded, "out", alpha, "x");
    g.connect_output(alpha, "out", "opacity");
    Material::new(STANDARD_PARTICLE_FLIPBOOK, graph)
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
    fn the_standard_decal_and_particle_materials_compile() {
        for material in [standard_decal_material(), standard_particle_material()] {
            let compiled = material
                .graph
                .compile(&CompileOptions::default())
                .unwrap_or_else(|err| panic!("{}: {err}", material.name));
            assert!(compiled.warnings.is_empty(), "{:?}", compiled.warnings);
        }
        assert_eq!(standard_decal_material().name, STANDARD_DECAL);
        assert_eq!(standard_particle_material().name, STANDARD_PARTICLE);
    }

    #[test]
    fn decal_and_particle_options_round_trip_in_ron() {
        let mut decal = standard_decal_material();
        decal.decal.channels = DecalChannels::NORMAL;
        let mut particle = standard_particle_material();
        particle.particle = ParticleOptions {
            lighting: ParticleLighting::Lit,
            blend: ParticleBlend::Premultiplied,
        };
        let mut surface = standard_material(MaterialDomain::Surface);
        surface.decal_receiver = DecalReceiver::NoNormals;
        for material in [decal, particle, surface] {
            let back = Material::from_ron(&material.to_ron().unwrap()).unwrap();
            assert_eq!(back, material);
        }
        // A file from before MAT-07 loads with the defaults.
        let graph = standard_material(MaterialDomain::Surface).graph;
        let old = format!("(name: \"old\", graph: {})", graph.to_ron().unwrap());
        let material = Material::from_ron(&old).unwrap();
        assert_eq!(material.decal.channels, DecalChannels::ALL);
        assert_eq!(material.particle, ParticleOptions::default());
        assert_eq!(material.decal_receiver, DecalReceiver::All);
        assert!(!material.two_sided);
    }

    #[test]
    fn translucent_options_round_trip_in_ron() {
        assert_eq!(
            TranslucentOptions::default().bits(),
            euc_renderer::translucency::DEFAULT_OPTIONS
        );
        let mut material = standard_material(MaterialDomain::Translucent);
        material.translucent = TranslucentOptions {
            lighting: TranslucentLighting::Unlit,
            blend: TranslucentBlend::Additive,
            preserve_specular: false,
        };
        let back = Material::from_ron(&material.to_ron().unwrap()).unwrap();
        assert_eq!(back, material);
        // A file from before REND-07 loads with the defaults.
        let graph = standard_material(MaterialDomain::Translucent).graph;
        let old = format!("(name: \"old\", graph: {})", graph.to_ron().unwrap());
        let material = Material::from_ron(&old).unwrap();
        assert_eq!(material.translucent, TranslucentOptions::default());
        // So does one that names some options only.
        let partial = format!(
            "(name: \"old\", graph: {}, translucent: (blend: Additive))",
            graph.to_ron().unwrap()
        );
        let material = Material::from_ron(&partial).unwrap();
        assert_eq!(material.translucent.lighting, TranslucentLighting::Lit);
        assert_eq!(material.translucent.blend, TranslucentBlend::Additive);
        assert!(material.translucent.preserve_specular);
    }

    #[test]
    fn a_decal_material_must_write_a_channel() {
        let mut material = standard_decal_material();
        assert_eq!(material.check_options(), Ok(()));
        material.decal.channels = DecalChannels::NONE;
        let err = material.check_options().unwrap_err();
        assert!(err.to_string().contains("writes no channel"), "{err}");
        // Other domains ignore the decal options.
        let mut surface = standard_material(MaterialDomain::Surface);
        surface.decal.channels = DecalChannels::NONE;
        assert_eq!(surface.check_options(), Ok(()));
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
