//! The material graph: typed nodes joined by edges between named pins, with parameters and
//! static switches. [`MaterialGraph::compile`] turns it into WGSL ([`crate::compile`](mod@crate::compile)).
//!
//! Stored as `.mgraph` RON with graph-tools' common header (`graph_version`, `nodes` with `id`,
//! `pos` and `comment`, and links, here `edges`), plus the material sections (`domain`,
//! `parameters`, `static_switches`). Node ids, not list order, name everything in the output,
//! so moving or reordering nodes never changes the shader.

use serde::{Deserialize, Serialize};

use crate::params::ParameterDecl;
use crate::MaterialError;

/// `.mgraph` format version this crate writes and reads.
pub const GRAPH_VERSION: u32 = 1;

/// A node's stable id inside its graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u64);

/// What a material is for. Each domain sets the outputs it reads and the passes it gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialDomain {
    /// Opaque surfaces in the G-buffer.
    #[default]
    Surface,
    /// Alpha-tested surfaces in the G-buffer: `opacity_mask` below `alpha_cutoff` is cut.
    Masked,
    /// Blended surfaces in a forward pass.
    Translucent,
    /// A box projected onto the G-buffer after the surfaces: it writes the channels its
    /// material selects (MAT-07).
    Decal,
    /// One layer of the ground at one point: the caller's terrain stage blends a point's layers
    /// by weight and `height` and writes the G-buffer (MAT-10).
    Terrain,
    /// What a participating medium (fog, smoke, cloud) is at one point in space: the caller's
    /// compute stage evaluates it where it needs and integrates the answers (MAT-16).
    Volume,
    /// What one pixel of a view becomes, from the scene's colour and depth: post draws it over
    /// the view's HDR before the grade (MAT-17).
    PostProcess,
    /// One pixel of a UI quad, from its uv and tint: the UI renderer draws it in its place in
    /// the draw list, unlit and blended (MAT-18).
    Ui,
    /// A fragment stage fed by a caller's particle vertex stage, drawn in the caller's pass
    /// (MAT-07).
    Particle,
    /// One point of a blade, card or leaf whose vertices a caller's stage makes: written to the
    /// G-buffer and cut by its alpha mask, and drawn depth-only into shadow views (TERR-21).
    Foliage,
    /// Registered by other crates; id < 64.
    Custom(u8),
}

impl MaterialDomain {
    /// Domains the compiler builds: Surface, Masked, Translucent, Decal, Particle, Terrain,
    /// PostProcess, Ui, Volume, Foliage.
    pub fn is_built(self) -> bool {
        matches!(
            self,
            MaterialDomain::Surface
                | MaterialDomain::Masked
                | MaterialDomain::Translucent
                | MaterialDomain::Decal
                | MaterialDomain::Particle
                | MaterialDomain::Terrain
                | MaterialDomain::PostProcess
                | MaterialDomain::Ui
                | MaterialDomain::Volume
                | MaterialDomain::Foliage
        )
    }

    /// Drawn into the G-buffer by surface draws (opaque or masked).
    pub fn is_deferred(self) -> bool {
        matches!(self, MaterialDomain::Surface | MaterialDomain::Masked)
    }

    /// Has a pass in this version: Surface, Masked, Translucent (REND-07), Decal, Particle,
    /// Terrain, PostProcess, Ui, Volume (dispatched by its caller's compute stage), Foliage.
    pub fn is_drawn(self) -> bool {
        matches!(
            self,
            MaterialDomain::Surface
                | MaterialDomain::Masked
                | MaterialDomain::Translucent
                | MaterialDomain::Decal
                | MaterialDomain::Particle
                | MaterialDomain::Terrain
                | MaterialDomain::PostProcess
                | MaterialDomain::Ui
                | MaterialDomain::Volume
                | MaterialDomain::Foliage
        )
    }

    /// Drawn by a caller over a stage it registers, not by `MaterialFeature`: Particle,
    /// Terrain, Volume and Foliage.
    pub fn is_staged(self) -> bool {
        matches!(
            self,
            MaterialDomain::Particle
                | MaterialDomain::Terrain
                | MaterialDomain::Volume
                | MaterialDomain::Foliage
        )
    }

    /// Drawn in another module's pass, which binds groups 1 and 2 and may still hold this
    /// frame's bind group when an instance is removed: the staged domains, PostProcess and Ui.
    /// Its modules have no scene group.
    pub fn is_caller_drawn(self) -> bool {
        self.is_staged() || matches!(self, MaterialDomain::PostProcess | MaterialDomain::Ui)
    }

    pub fn name(self) -> String {
        match self {
            MaterialDomain::Custom(id) => format!("custom{id}"),
            other => format!("{other:?}").to_lowercase(),
        }
    }
}

/// A shading model id: bits 0..4 of the G-buffer's model word
/// (`euc_renderer::deferred::GBUFFER_MODEL_WGSL`). A graph may name the standard model or one
/// registered in a [`crate::ShadingModelRegistry`]; see [`crate::shading`] for the id table.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ShadingModelId(pub u8);

impl ShadingModelId {
    /// Metallic-roughness GGX, the renderer's lighting model.
    pub const STANDARD: Self = Self(0);
    /// Reserved: the real id is in the extended G-buffer target (REND-15). Never registered.
    pub const EXTENDED: Self = Self(15);
}

/// The type of a value flowing along an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Texture2D,
    Sampler,
    /// A virtual texture parameter (REND-39); only `material.virtual_texture_sample` takes it.
    VirtualTexture,
}

impl ValueType {
    /// 1 to 4 for numbers, `None` for textures and samplers.
    pub fn components(self) -> Option<u32> {
        match self {
            ValueType::Float => Some(1),
            ValueType::Vec2 => Some(2),
            ValueType::Vec3 => Some(3),
            ValueType::Vec4 => Some(4),
            ValueType::Texture2D | ValueType::Sampler | ValueType::VirtualTexture => None,
        }
    }

    /// The numeric type with `n` components.
    pub fn numeric(n: u32) -> Option<Self> {
        match n {
            1 => Some(ValueType::Float),
            2 => Some(ValueType::Vec2),
            3 => Some(ValueType::Vec3),
            4 => Some(ValueType::Vec4),
            _ => None,
        }
    }

    pub fn wgsl(self) -> &'static str {
        match self {
            ValueType::Float => "f32",
            ValueType::Vec2 => "vec2<f32>",
            ValueType::Vec3 => "vec3<f32>",
            ValueType::Vec4 => "vec4<f32>",
            ValueType::Texture2D => "texture_2d<f32>",
            ValueType::Sampler => "sampler",
            // The parameter's slot: it names the bindings the sample reads.
            ValueType::VirtualTexture => "u32",
        }
    }
}

/// One of a terrain layer's maps, which the terrain stage holds for every layer of a world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TerrainMap {
    /// Colour, sRGB; white for a layer without one.
    #[default]
    BaseColor,
    /// A tangent-space normal map (x in red, y in green, z in blue); flat without one.
    Normal,
    /// Occlusion in red, roughness in green, metallic in blue, blend height in alpha;
    /// (1, 1, 0, 0.5) without one.
    Surface,
}

impl TerrainMap {
    /// The map's number in `terrain_layer_texel` (`TERRAIN_MAP_*` in the template).
    pub fn index(self) -> u32 {
        match self {
            TerrainMap::BaseColor => 0,
            TerrainMap::Normal => 1,
            TerrainMap::Surface => 2,
        }
    }
}

/// The node library. Each variant is one node kind; see [`NodeOp::kind`] and [`catalogue`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NodeOp {
    /// 1 to 4 numbers.
    Constant {
        value: Vec<f32>,
    },
    /// A linear RGBA colour.
    Color {
        value: [f32; 4],
    },
    /// A declared parameter, by name.
    Parameter {
        name: String,
    },
    /// The mesh's first UV set.
    TexCoord,
    /// The mesh's second UV set, such as glTF's `TEXCOORD_1`; the first on meshes without one.
    TexCoord1,
    WorldPosition,
    /// The interpolated world normal, facing the viewer on two-sided back faces.
    VertexNormal,
    /// Unit vector from the surface to the camera.
    ViewDirection,
    /// Seconds since the renderer started.
    Time,
    /// The particle's colour from its vertex stage, or a UI quad's tint (linear, straight
    /// alpha): outputs `rgba`, `rgb`, `a`. White (1, 1, 1, 1) outside the particle and UI
    /// domains.
    VertexColor,
    /// Particle domain only: outputs `age` (seconds), `random` ([0, 1), fixed per particle),
    /// `frame_blend` ([0, 1], the flipbook blend between `uv` and `uv1`) and `frame_size` (one
    /// flipbook frame's size in atlas UV, (1, 1) without a flipbook).
    ParticleData,
    /// Terrain domain only, the layer being shaded: outputs `color` (the layer table's linear
    /// colour), `roughness`, `uv` (the ground over the layer's tiling: one unit is one repeat)
    /// and `weight` (the layer's painted weight at the point, 0 to 1).
    TerrainLayer,
    /// Terrain domain only: reads one of the layer's maps. Input `uv` (optional, the layer's
    /// `uv`); outputs `rgba`, `rgb`, `r`, `g`, `b`, `a`. A layer without the map reads the
    /// map's neutral value ([`TerrainMap`]).
    TerrainLayerTexture {
        map: TerrainMap,
    },
    /// PostProcess domain only: the view's HDR colour (linear, before the exposure and the
    /// grade). Input `uv` (optional, the pixel's own); outputs `rgba`, `rgb`, `r`, `g`, `b`, `a`.
    SceneColor,
    /// PostProcess domain only: the opaque scene's depth. Input `uv` (optional, the pixel's
    /// own); outputs `linear` (metres along the view, `post::twin::SKY_DEPTH_M` for the sky)
    /// and `raw` (the device's reverse-Z value, 0 for the sky).
    SceneDepth,
    /// PostProcess domain only: outputs `size` (the target in pixels) and `texel` (one pixel in
    /// uv).
    Screen,
    /// Inputs `texture`, `sampler` (optional), `uv` (optional, UV0); outputs `rgba`, `rgb`,
    /// `r`, `g`, `b`, `a`.
    TextureSample,
    /// Surface, masked and translucent domains (REND-39): samples a virtual texture with
    /// `vt_sample`, trilinear across its pages, and writes the page it wants into the
    /// feedback, from one pixel of each feedback block. Inputs `texture` (a virtual texture
    /// parameter) and `uv` (optional, UV0); outputs `rgba`, `rgb`, `r`, `g`, `b`, `a`.
    VirtualTextureSample,
    Add,
    Subtract,
    Multiply,
    Divide,
    Min,
    Max,
    Power,
    /// `mix(a, b, t)`.
    Lerp,
    Clamp,
    Saturate,
    OneMinus,
    Abs,
    Floor,
    Fract,
    Sin,
    Cos,
    Sqrt,
    Dot,
    Normalize,
    Length,
    Step,
    SmoothStep,
    /// Picks and reorders components: `mask` uses `xyzw` or `rgba`, 1 to 4 letters.
    Swizzle {
        mask: String,
    },
    /// Builds a vector from `x`, `y`, and optionally `z` and `w`.
    Combine,
    /// `uv * tiling + offset`.
    TilingOffset,
    /// A normal-map texel to a tangent-space normal. `two_channel` rebuilds z (BC5 maps).
    NormalMapUnpack {
        two_channel: bool,
    },
    /// `pow(1 - saturate(dot(normal, view)), exponent)`.
    Fresnel,
    /// Chooses `on` or `off` at compile time from a declared static switch.
    StaticSwitch {
        name: String,
    },
    /// Calls a WGSL function from a named include ([`crate::ShaderIncludes`]).
    Custom {
        include: String,
        function: String,
        inputs: Vec<(String, ValueType)>,
        output: ValueType,
    },
    /// The surface: `base_color`, `normal` (tangent space), `roughness`, `metallic`,
    /// `emissive`, `opacity`, `opacity_mask`, `alpha_cutoff`, `occlusion`, `height` (the
    /// Terrain domain's blend height, 0 to 1) and `density` (the Volume domain's extinction
    /// per metre).
    Output,
}

/// What an input pin accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinKind {
    /// Exactly this type; a `Float` splats and a wider vector truncates into it.
    Exact(ValueType),
    /// Any number type; the node unifies its inputs.
    Numeric,
}

/// The value an unconnected input takes, or `None` when it must be connected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinDefault {
    Required,
    Value(&'static [f32]),
    /// A surface input: `uv`, `normal`, `world_position`, `view_dir`.
    Surface(&'static str),
    /// The material's default sampler.
    DefaultSampler,
    /// The terrain layer's `uv` (Terrain domain).
    LayerUv,
}

/// One input pin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputPin {
    pub name: &'static str,
    pub kind: PinKind,
    pub default: PinDefault,
}

const fn pin(name: &'static str, kind: PinKind, default: PinDefault) -> InputPin {
    InputPin {
        name,
        kind,
        default,
    }
}

const NUM: PinKind = PinKind::Numeric;
const REQ: PinDefault = PinDefault::Required;
const fn exact(t: ValueType) -> PinKind {
    PinKind::Exact(t)
}

/// Output pins of the [`NodeOp::Output`] node with their types and defaults.
pub const SURFACE_OUTPUTS: [InputPin; 11] = [
    pin(
        "base_color",
        exact(ValueType::Vec3),
        PinDefault::Value(&[0.8, 0.8, 0.8]),
    ),
    pin(
        "normal",
        exact(ValueType::Vec3),
        PinDefault::Value(&[0.0, 0.0, 1.0]),
    ),
    pin(
        "roughness",
        exact(ValueType::Float),
        PinDefault::Value(&[0.5]),
    ),
    pin(
        "metallic",
        exact(ValueType::Float),
        PinDefault::Value(&[0.0]),
    ),
    pin(
        "emissive",
        exact(ValueType::Vec3),
        PinDefault::Value(&[0.0, 0.0, 0.0]),
    ),
    pin(
        "opacity",
        exact(ValueType::Float),
        PinDefault::Value(&[1.0]),
    ),
    pin(
        "opacity_mask",
        exact(ValueType::Float),
        PinDefault::Value(&[1.0]),
    ),
    pin(
        "alpha_cutoff",
        exact(ValueType::Float),
        PinDefault::Value(&[0.5]),
    ),
    pin(
        "occlusion",
        exact(ValueType::Float),
        PinDefault::Value(&[1.0]),
    ),
    // Terrain domain: how high the layer stands at the point, which decides who wins a blend
    // between layers with blend contrast. 0.5 leaves the blend to the weights.
    pin("height", exact(ValueType::Float), PinDefault::Value(&[0.5])),
    // Volume domain: the medium's extinction per metre (MAT-16).
    pin(
        "density",
        exact(ValueType::Float),
        PinDefault::Value(&[0.0]),
    ),
];

impl NodeOp {
    /// The stable kind string editors and agents use, such as `material.lerp`.
    pub fn kind(&self) -> &'static str {
        match self {
            NodeOp::Constant { .. } => "material.constant",
            NodeOp::Color { .. } => "material.color",
            NodeOp::Parameter { .. } => "material.parameter",
            NodeOp::TexCoord => "material.tex_coord",
            NodeOp::TexCoord1 => "material.tex_coord1",
            NodeOp::WorldPosition => "material.world_position",
            NodeOp::VertexNormal => "material.vertex_normal",
            NodeOp::ViewDirection => "material.view_direction",
            NodeOp::Time => "material.time",
            NodeOp::VertexColor => "material.vertex_color",
            NodeOp::ParticleData => "material.particle_data",
            NodeOp::TerrainLayer => "material.terrain_layer",
            NodeOp::TerrainLayerTexture { .. } => "material.terrain_layer_texture",
            NodeOp::SceneColor => "material.scene_color",
            NodeOp::SceneDepth => "material.scene_depth",
            NodeOp::Screen => "material.screen",
            NodeOp::TextureSample => "material.texture_sample",
            NodeOp::VirtualTextureSample => "material.virtual_texture_sample",
            NodeOp::Add => "material.add",
            NodeOp::Subtract => "material.subtract",
            NodeOp::Multiply => "material.multiply",
            NodeOp::Divide => "material.divide",
            NodeOp::Min => "material.min",
            NodeOp::Max => "material.max",
            NodeOp::Power => "material.power",
            NodeOp::Lerp => "material.lerp",
            NodeOp::Clamp => "material.clamp",
            NodeOp::Saturate => "material.saturate",
            NodeOp::OneMinus => "material.one_minus",
            NodeOp::Abs => "material.abs",
            NodeOp::Floor => "material.floor",
            NodeOp::Fract => "material.fract",
            NodeOp::Sin => "material.sin",
            NodeOp::Cos => "material.cos",
            NodeOp::Sqrt => "material.sqrt",
            NodeOp::Dot => "material.dot",
            NodeOp::Normalize => "material.normalize",
            NodeOp::Length => "material.length",
            NodeOp::Step => "material.step",
            NodeOp::SmoothStep => "material.smooth_step",
            NodeOp::Swizzle { .. } => "material.swizzle",
            NodeOp::Combine => "material.combine",
            NodeOp::TilingOffset => "material.tiling_offset",
            NodeOp::NormalMapUnpack { .. } => "material.normal_map_unpack",
            NodeOp::Fresnel => "material.fresnel",
            NodeOp::StaticSwitch { .. } => "material.static_switch",
            NodeOp::Custom { .. } => "material.custom",
            NodeOp::Output => "material.output",
        }
    }

    /// One sentence on what the node does, for editor palettes and agents (graph-tools).
    pub fn summary(&self) -> &'static str {
        match self {
            NodeOp::Constant { .. } => "One to four fixed numbers, built into the shader.",
            NodeOp::Color { .. } => "A fixed linear RGBA colour, built into the shader.",
            NodeOp::Parameter { .. } => {
                "A declared parameter by name; instances change it without a recompile."
            }
            NodeOp::TexCoord => "The mesh's first UV set.",
            NodeOp::TexCoord1 => "The mesh's second UV set; the first on meshes without one.",
            NodeOp::WorldPosition => "The surface point's position in the world.",
            NodeOp::VertexNormal => "The interpolated world normal, facing the viewer.",
            NodeOp::ViewDirection => "Unit vector from the surface to the camera.",
            NodeOp::Time => "Seconds since the renderer started.",
            NodeOp::VertexColor => {
                "The particle's colour from its vertex stage; white outside particles."
            }
            NodeOp::ParticleData => {
                "A particle's age, random value, flipbook frame blend and frame size."
            }
            NodeOp::TerrainLayer => {
                "The terrain layer being shaded: its colour, roughness, tiled UV and weight."
            }
            NodeOp::TerrainLayerTexture { .. } => {
                "Reads one of the terrain layer's maps, by default at the layer's UV."
            }
            NodeOp::SceneColor => "Post only: the view's HDR colour, by default at this pixel.",
            NodeOp::SceneDepth => {
                "Post only: the scene's depth in metres along the view, by default at this pixel."
            }
            NodeOp::Screen => "Post only: the target's size in pixels and one pixel in UV.",
            NodeOp::TextureSample => "Reads a texture at a UV, by default the mesh's first UVs.",
            NodeOp::VirtualTextureSample => {
                "Reads a streamed virtual texture at a UV, by default the mesh's first UVs."
            }
            NodeOp::Add => "a + b, per component.",
            NodeOp::Subtract => "a - b, per component.",
            NodeOp::Multiply => "a * b, per component.",
            NodeOp::Divide => "a / b, per component.",
            NodeOp::Min => "The smaller of a and b, per component.",
            NodeOp::Max => "The larger of a and b, per component.",
            NodeOp::Power => "a raised to the power b.",
            NodeOp::Lerp => "Blends from a to b by t: mix(a, b, t).",
            NodeOp::Clamp => "Keeps x between min and max.",
            NodeOp::Saturate => "Keeps x between 0 and 1.",
            NodeOp::OneMinus => "1 - x.",
            NodeOp::Abs => "The absolute value of x.",
            NodeOp::Floor => "x rounded down.",
            NodeOp::Fract => "The fractional part of x.",
            NodeOp::Sin => "The sine of x, in radians.",
            NodeOp::Cos => "The cosine of x, in radians.",
            NodeOp::Sqrt => "The square root of x.",
            NodeOp::Dot => "The dot product of a and b.",
            NodeOp::Normalize => "x scaled to length 1.",
            NodeOp::Length => "The length of vector x.",
            NodeOp::Step => "0 where x is below edge, else 1.",
            NodeOp::SmoothStep => "A smooth 0 to 1 ramp of x between low and high.",
            NodeOp::Swizzle { .. } => "Picks and reorders components by a mask such as xy or bgr.",
            NodeOp::Combine => "Builds a vector from x, y and optionally z and w.",
            NodeOp::TilingOffset => "uv * tiling + offset.",
            NodeOp::NormalMapUnpack { .. } => {
                "Turns a normal-map texel into a tangent-space normal."
            }
            NodeOp::Fresnel => "Edge brightening: pow(1 - saturate(dot(normal, view)), exponent).",
            NodeOp::StaticSwitch { .. } => {
                "Picks on or off at compile time from a declared static switch."
            }
            NodeOp::Custom { .. } => "Calls a WGSL function from a named include.",
            NodeOp::Output => "The surface the material draws: colour, normal, roughness and more.",
        }
    }

    /// Palette category.
    pub fn category(&self) -> &'static str {
        match self {
            NodeOp::Constant { .. } | NodeOp::Color { .. } | NodeOp::Parameter { .. } => "Inputs",
            NodeOp::TexCoord
            | NodeOp::TexCoord1
            | NodeOp::WorldPosition
            | NodeOp::VertexNormal
            | NodeOp::ViewDirection
            | NodeOp::Time
            | NodeOp::VertexColor
            | NodeOp::ParticleData
            | NodeOp::TerrainLayer
            | NodeOp::Screen => "Surface",
            NodeOp::TextureSample
            | NodeOp::VirtualTextureSample
            | NodeOp::TerrainLayerTexture { .. }
            | NodeOp::SceneColor
            | NodeOp::SceneDepth
            | NodeOp::TilingOffset
            | NodeOp::NormalMapUnpack { .. } => "Textures",
            NodeOp::Fresnel => "Shading",
            NodeOp::StaticSwitch { .. } | NodeOp::Custom { .. } => "Utility",
            NodeOp::Output => "Output",
            _ => "Math",
        }
    }

    /// Input pins in order. `Custom` pins come from its declaration.
    pub fn inputs(&self) -> Vec<InputPin> {
        use PinDefault::{Surface, Value};
        match self {
            NodeOp::Constant { .. }
            | NodeOp::Color { .. }
            | NodeOp::Parameter { .. }
            | NodeOp::TexCoord
            | NodeOp::TexCoord1
            | NodeOp::WorldPosition
            | NodeOp::VertexNormal
            | NodeOp::ViewDirection
            | NodeOp::Time
            | NodeOp::VertexColor
            | NodeOp::ParticleData
            | NodeOp::TerrainLayer
            | NodeOp::Screen => Vec::new(),
            NodeOp::TerrainLayerTexture { .. } => {
                vec![pin("uv", exact(ValueType::Vec2), PinDefault::LayerUv)]
            }
            NodeOp::SceneColor | NodeOp::SceneDepth => {
                vec![pin("uv", exact(ValueType::Vec2), Surface("uv"))]
            }
            NodeOp::TextureSample => vec![
                pin("texture", exact(ValueType::Texture2D), REQ),
                pin(
                    "sampler",
                    exact(ValueType::Sampler),
                    PinDefault::DefaultSampler,
                ),
                pin("uv", exact(ValueType::Vec2), Surface("uv")),
            ],
            NodeOp::VirtualTextureSample => vec![
                pin("texture", exact(ValueType::VirtualTexture), REQ),
                pin("uv", exact(ValueType::Vec2), Surface("uv")),
            ],
            NodeOp::Add
            | NodeOp::Subtract
            | NodeOp::Multiply
            | NodeOp::Divide
            | NodeOp::Min
            | NodeOp::Max
            | NodeOp::Power
            | NodeOp::Dot => vec![pin("a", NUM, REQ), pin("b", NUM, REQ)],
            NodeOp::Lerp => vec![pin("a", NUM, REQ), pin("b", NUM, REQ), pin("t", NUM, REQ)],
            NodeOp::Clamp => vec![
                pin("x", NUM, REQ),
                pin("min", NUM, Value(&[0.0])),
                pin("max", NUM, Value(&[1.0])),
            ],
            NodeOp::Saturate
            | NodeOp::OneMinus
            | NodeOp::Abs
            | NodeOp::Floor
            | NodeOp::Fract
            | NodeOp::Sin
            | NodeOp::Cos
            | NodeOp::Sqrt
            | NodeOp::Normalize
            | NodeOp::Length
            | NodeOp::Swizzle { .. } => vec![pin("x", NUM, REQ)],
            NodeOp::Step => vec![pin("edge", NUM, REQ), pin("x", NUM, REQ)],
            NodeOp::SmoothStep => vec![
                pin("low", NUM, Value(&[0.0])),
                pin("high", NUM, Value(&[1.0])),
                pin("x", NUM, REQ),
            ],
            NodeOp::Combine => vec![
                pin("x", exact(ValueType::Float), REQ),
                pin("y", exact(ValueType::Float), REQ),
                pin("z", exact(ValueType::Float), Value(&[])),
                pin("w", exact(ValueType::Float), Value(&[])),
            ],
            NodeOp::TilingOffset => vec![
                pin("uv", exact(ValueType::Vec2), Surface("uv")),
                pin("tiling", exact(ValueType::Vec2), Value(&[1.0, 1.0])),
                pin("offset", exact(ValueType::Vec2), Value(&[0.0, 0.0])),
            ],
            NodeOp::NormalMapUnpack { .. } => vec![
                pin("texel", exact(ValueType::Vec3), REQ),
                pin("strength", exact(ValueType::Float), Value(&[1.0])),
            ],
            NodeOp::Fresnel => vec![
                pin("exponent", exact(ValueType::Float), Value(&[5.0])),
                pin("normal", exact(ValueType::Vec3), Surface("normal")),
            ],
            NodeOp::StaticSwitch { .. } => vec![pin("on", NUM, REQ), pin("off", NUM, REQ)],
            NodeOp::Custom { .. } => Vec::new(),
            NodeOp::Output => SURFACE_OUTPUTS.to_vec(),
        }
    }

    /// Output pin names. Most nodes have one, `out`.
    pub fn output_names(&self) -> &'static [&'static str] {
        match self {
            NodeOp::Output => &[],
            NodeOp::TextureSample
            | NodeOp::VirtualTextureSample
            | NodeOp::TerrainLayerTexture { .. }
            | NodeOp::SceneColor => &["rgba", "rgb", "r", "g", "b", "a"],
            NodeOp::SceneDepth => &["linear", "raw"],
            NodeOp::Screen => &["size", "texel"],
            NodeOp::TerrainLayer => &["color", "roughness", "uv", "weight"],
            NodeOp::VertexColor => &["rgba", "rgb", "a"],
            NodeOp::ParticleData => &["age", "random", "frame_blend", "frame_size"],
            _ => &["out"],
        }
    }
}

/// A node with its id and editor data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialNode {
    pub id: NodeId,
    pub op: NodeOp,
    /// Canvas position, editor only.
    #[serde(default)]
    pub pos: [f32; 2],
    #[serde(default)]
    pub comment: Option<String>,
}

/// One end of an edge.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PinRef {
    pub node: NodeId,
    pub pin: String,
}

impl PinRef {
    pub fn new(node: NodeId, pin: impl Into<String>) -> Self {
        Self {
            node,
            pin: pin.into(),
        }
    }
}

/// An edge from an output pin to an input pin.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MaterialEdge {
    pub from: PinRef,
    pub to: PinRef,
}

/// A compile-time switch. Each switch doubles the material's permutations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticSwitchDecl {
    pub name: String,
    pub default: bool,
}

/// A material graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialGraph {
    pub graph_version: u32,
    #[serde(default)]
    pub domain: MaterialDomain,
    #[serde(default)]
    pub shading_model: ShadingModelId,
    pub nodes: Vec<MaterialNode>,
    pub edges: Vec<MaterialEdge>,
    #[serde(default)]
    pub parameters: Vec<ParameterDecl>,
    #[serde(default)]
    pub static_switches: Vec<StaticSwitchDecl>,
}

impl Default for MaterialGraph {
    fn default() -> Self {
        Self::new(MaterialDomain::Surface)
    }
}

impl MaterialGraph {
    /// An empty graph with one output node (id 0).
    pub fn new(domain: MaterialDomain) -> Self {
        Self {
            graph_version: GRAPH_VERSION,
            domain,
            shading_model: ShadingModelId::STANDARD,
            nodes: vec![MaterialNode {
                id: NodeId(0),
                op: NodeOp::Output,
                pos: [0.0, 0.0],
                comment: None,
            }],
            edges: Vec::new(),
            parameters: Vec::new(),
            static_switches: Vec::new(),
        }
    }

    /// The output node's id, if there is exactly one.
    pub fn output(&self) -> Option<NodeId> {
        let mut outputs = self.nodes.iter().filter(|n| n.op == NodeOp::Output);
        match (outputs.next(), outputs.next()) {
            (Some(node), None) => Some(node.id),
            _ => None,
        }
    }

    /// Adds a node with the next free id.
    pub fn add(&mut self, op: NodeOp) -> NodeId {
        let id = NodeId(self.nodes.iter().map(|n| n.id.0 + 1).max().unwrap_or(0));
        self.nodes.push(MaterialNode {
            id,
            op,
            pos: [0.0, 0.0],
            comment: None,
        });
        id
    }

    /// Adds an edge, replacing any edge already into `to`.
    pub fn connect(&mut self, from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) {
        let to = PinRef::new(to, to_pin);
        self.edges.retain(|e| e.to != to);
        self.edges.push(MaterialEdge {
            from: PinRef::new(from, from_pin),
            to,
        });
    }

    /// Connects `from`'s `out` pin to an output pin of the output node.
    pub fn connect_output(&mut self, from: NodeId, from_pin: &str, surface_pin: &str) {
        if let Some(output) = self.output() {
            self.connect(from, from_pin, output, surface_pin);
        }
    }

    pub fn node(&self, id: NodeId) -> Option<&MaterialNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn to_ron(&self) -> Result<String, MaterialError> {
        euc_reflect::to_ron(self).map_err(|err| MaterialError::Format(err.to_string()))
    }

    /// Reads `.mgraph` RON. A newer `graph_version` is an error.
    pub fn from_ron(text: &str) -> Result<Self, MaterialError> {
        let graph: Self =
            euc_reflect::from_ron(text).map_err(|err| MaterialError::Format(err.to_string()))?;
        if graph.graph_version > GRAPH_VERSION {
            return Err(MaterialError::Format(format!(
                "graph_version {} is newer than {GRAPH_VERSION}",
                graph.graph_version
            )));
        }
        Ok(graph)
    }
}

/// A node kind for editor palettes and agents.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeDesc {
    pub kind: &'static str,
    pub category: &'static str,
    pub inputs: Vec<InputPin>,
    pub outputs: &'static [&'static str],
    /// The node with default settings, for "add node".
    pub template: NodeOp,
}

/// Every node kind with default settings, in palette order.
pub fn catalogue() -> Vec<NodeDesc> {
    let ops = vec![
        NodeOp::Constant { value: vec![0.0] },
        NodeOp::Color {
            value: [1.0, 1.0, 1.0, 1.0],
        },
        NodeOp::Parameter {
            name: String::new(),
        },
        NodeOp::TexCoord,
        NodeOp::TexCoord1,
        NodeOp::WorldPosition,
        NodeOp::VertexNormal,
        NodeOp::ViewDirection,
        NodeOp::Time,
        NodeOp::VertexColor,
        NodeOp::ParticleData,
        NodeOp::TerrainLayer,
        NodeOp::TerrainLayerTexture {
            map: TerrainMap::BaseColor,
        },
        NodeOp::SceneColor,
        NodeOp::SceneDepth,
        NodeOp::Screen,
        NodeOp::TextureSample,
        NodeOp::VirtualTextureSample,
        NodeOp::Add,
        NodeOp::Subtract,
        NodeOp::Multiply,
        NodeOp::Divide,
        NodeOp::Min,
        NodeOp::Max,
        NodeOp::Power,
        NodeOp::Lerp,
        NodeOp::Clamp,
        NodeOp::Saturate,
        NodeOp::OneMinus,
        NodeOp::Abs,
        NodeOp::Floor,
        NodeOp::Fract,
        NodeOp::Sin,
        NodeOp::Cos,
        NodeOp::Sqrt,
        NodeOp::Dot,
        NodeOp::Normalize,
        NodeOp::Length,
        NodeOp::Step,
        NodeOp::SmoothStep,
        NodeOp::Swizzle { mask: "x".into() },
        NodeOp::Combine,
        NodeOp::TilingOffset,
        NodeOp::NormalMapUnpack { two_channel: false },
        NodeOp::Fresnel,
        NodeOp::StaticSwitch {
            name: String::new(),
        },
        NodeOp::Custom {
            include: String::new(),
            function: String::new(),
            inputs: Vec::new(),
            output: ValueType::Float,
        },
        NodeOp::Output,
    ];
    ops.into_iter()
        .map(|op| NodeDesc {
            kind: op.kind(),
            category: op.category(),
            inputs: op.inputs(),
            outputs: op.output_names(),
            template: op,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphs_round_trip_through_ron_and_ids_are_unique() {
        let mut graph = MaterialGraph::new(MaterialDomain::Masked);
        let c = graph.add(NodeOp::Constant {
            value: vec![0.25, 0.5, 0.75],
        });
        graph.connect_output(c, "out", "base_color");
        graph.connect_output(c, "out", "base_color");
        assert_eq!(graph.edges.len(), 1);
        assert_eq!(c, NodeId(1));
        let text = graph.to_ron().unwrap();
        assert_eq!(MaterialGraph::from_ron(&text).unwrap(), graph);
        let newer = text.replace("graph_version: 1", "graph_version: 99");
        assert!(MaterialGraph::from_ron(&newer).is_err());
        assert!(MaterialGraph::from_ron("(nodes: oops)").is_err());
    }

    #[test]
    fn the_catalogue_has_unique_kinds_and_the_pbr_outputs() {
        let catalogue = catalogue();
        let mut kinds: Vec<_> = catalogue.iter().map(|d| d.kind).collect();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds.len(), catalogue.len());
        assert!(catalogue.iter().all(|d| !d.template.summary().is_empty()));
        let output = catalogue
            .iter()
            .find(|d| d.kind == "material.output")
            .unwrap();
        let names: Vec<_> = output.inputs.iter().map(|p| p.name).collect();
        for want in [
            "base_color",
            "normal",
            "roughness",
            "metallic",
            "emissive",
            "opacity",
            "opacity_mask",
        ] {
            assert!(names.contains(&want), "{want}");
        }
    }
}
