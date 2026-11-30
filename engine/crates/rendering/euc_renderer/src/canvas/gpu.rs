//! The canvas's GPU side: draws and their pipelines, what a batch samples, recording, and
//! the shader.

use super::palette::PALETTE_SHADER;
use super::*;

/// How one batch draws: its fragment entry and blend, by the target it draws into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Draw {
    /// A quad with straight alpha (premultiplied into an overlay's target).
    Alpha,
    Additive,
    Multiply,
    /// An ink layer's colour over its coverage mask, in the layer's blend.
    InkAlpha,
    InkAdditive,
    InkMultiply,
    /// A stamp's alpha into an ink layer's coverage mask, by the larger.
    Coverage,
    /// The canvas target to the output, replacing it.
    Scale,
    /// An overlay's target over the output, premultiplied.
    Composite,
    /// A point light into the light buffer (its own vertex layout).
    Light,
    /// An emissive mask into the light buffer.
    Emissive,
    /// The light buffer over the lit quads.
    LightMultiply,
    /// Indexed quads, read through their palette, in each blend.
    IndexedAlpha,
    IndexedAdditive,
    IndexedMultiply,
}

impl Draw {
    pub(super) fn quad(blend: CanvasBlend) -> Self {
        match blend {
            CanvasBlend::Alpha => Draw::Alpha,
            CanvasBlend::Additive => Draw::Additive,
            CanvasBlend::Multiply => Draw::Multiply,
        }
    }

    /// The same quad draw from an indexed texture; `None` for draws that read RGBA only (ink
    /// stamps and emissive masks).
    pub(super) fn indexed(self) -> Option<Self> {
        match self {
            Draw::Alpha => Some(Draw::IndexedAlpha),
            Draw::Additive => Some(Draw::IndexedAdditive),
            Draw::Multiply => Some(Draw::IndexedMultiply),
            _ => None,
        }
    }

    pub(super) fn ink(blend: CanvasBlend) -> Self {
        match blend {
            CanvasBlend::Alpha => Draw::InkAlpha,
            CanvasBlend::Additive => Draw::InkAdditive,
            CanvasBlend::Multiply => Draw::InkMultiply,
        }
    }
}

/// What a batch samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// The white texel: the background and the grade.
    White,
    /// A canvas texture.
    Texture(u32),
    /// An indexed canvas texture and the palette it draws with.
    Indexed(u32, u32),
    /// A texture an earlier canvas pass drew this frame: the drawn ink layers' coverage masks
    /// by slot, then the light buffer.
    Pass(usize),
    /// The texture the pass was handed: the canvas target, for the scale pass.
    Input,
}

pub(super) struct Gpu {
    pub(super) device: Device,
    pub(super) pipelines: HashMap<(Draw, bool), PipelineHandle>,
    pub(super) layout: BindGroupLayout,
    /// Indices and palette, both read with `textureLoad`.
    pub(super) palette_layout: BindGroupLayout,
    pub(super) sampler: Sampler,
    /// One white texel, for the solid background.
    pub(super) white: Texture,
    pub(super) textures: HashMap<u32, Texture>,
    pub(super) palettes: HashMap<u32, Texture>,
}

/// Every canvas pipeline, by draw and by whether it draws into an overlay's target.
pub(super) fn pipelines(
    device: &Device,
    layout: BindGroupLayout,
    palette_layout: BindGroupLayout,
    format: Format,
) -> Result<HashMap<(Draw, bool), PipelineHandle>, RenderError> {
    let library = ShaderLibrary::new();
    let blended = |blend| ColorTarget::blended(format, blend);
    // (draw, into an overlay's target, label, fragment entry, target state). Additive and
    // multiply outputs are right on an opaque and a premultiplied target alike, so only the
    // alpha draws have overlay variants. Into a transparent target the premultiplied alpha
    // draw equals the plain one under wgpu's alpha blending; it is kept to state the
    // overlay's premultiplied contract.
    let table = [
        (Draw::Alpha, false, "", "fs", blended(BlendMode::Alpha)),
        (
            Draw::Alpha,
            true,
            ".premultiplied",
            "fs_premultiplied",
            blended(BlendMode::Premultiplied),
        ),
        (
            Draw::Additive,
            false,
            ".add",
            "fs_add",
            blended(BlendMode::Additive),
        ),
        (
            Draw::Multiply,
            false,
            ".mul",
            "fs_mul",
            blended(BlendMode::Multiply),
        ),
        (
            Draw::InkAlpha,
            false,
            ".ink",
            "fs_ink",
            blended(BlendMode::Alpha),
        ),
        (
            Draw::InkAlpha,
            true,
            ".ink.premultiplied",
            "fs_ink_premultiplied",
            blended(BlendMode::Premultiplied),
        ),
        (
            Draw::InkAdditive,
            false,
            ".ink.add",
            "fs_ink_add",
            blended(BlendMode::Additive),
        ),
        (
            Draw::InkMultiply,
            false,
            ".ink.mul",
            "fs_ink_mul",
            blended(BlendMode::Multiply),
        ),
        (
            Draw::Coverage,
            false,
            ".coverage",
            "fs_coverage",
            ColorTarget::blended(Format::R8Unorm, BlendMode::Max),
        ),
        (Draw::Scale, false, ".scale", "fs", ColorTarget::new(format)),
        (
            Draw::Light,
            false,
            ".light",
            "fs_light",
            ColorTarget::blended(Format::Rgba16Float, BlendMode::Additive),
        ),
        (
            Draw::Emissive,
            false,
            ".emissive",
            "fs_add",
            ColorTarget::blended(Format::Rgba16Float, BlendMode::Additive),
        ),
        (
            Draw::LightMultiply,
            false,
            ".lit",
            "fs_lit",
            blended(BlendMode::Multiply),
        ),
        (
            Draw::Composite,
            false,
            ".composite",
            "fs",
            blended(BlendMode::Premultiplied),
        ),
        (
            Draw::IndexedAlpha,
            false,
            ".indexed",
            "fs_indexed",
            blended(BlendMode::Alpha),
        ),
        (
            Draw::IndexedAlpha,
            true,
            ".indexed.premultiplied",
            "fs_indexed_premultiplied",
            blended(BlendMode::Premultiplied),
        ),
        (
            Draw::IndexedAdditive,
            false,
            ".indexed.add",
            "fs_indexed_add",
            blended(BlendMode::Additive),
        ),
        (
            Draw::IndexedMultiply,
            false,
            ".indexed.mul",
            "fs_indexed_mul",
            blended(BlendMode::Multiply),
        ),
    ];
    let mut pipelines = HashMap::new();
    for (draw, overlay, suffix, fs, target) in table {
        let label = format!("renderer.canvas2d{suffix}");
        let layout = if fs.starts_with("fs_indexed") {
            palette_layout
        } else {
            layout
        };
        pipelines.insert(
            (draw, overlay),
            pipeline(device, &library, layout, &label, fs, target)?,
        );
    }
    Ok(pipelines)
}

impl Gpu {
    /// The pipeline for `draw`, into an overlay's target or not.
    pub(super) fn pipeline(&self, draw: Draw, overlay: bool) -> Option<PipelineHandle> {
        self.pipelines
            .get(&(draw, overlay))
            .or_else(|| self.pipelines.get(&(draw, false)))
            .copied()
    }
}

/// A canvas pipeline: the one shader, its fragment entry `fs` and blend into `format`.
pub(super) fn pipeline(
    device: &Device,
    library: &ShaderLibrary,
    layout: BindGroupLayout,
    label: &str,
    fs: &str,
    target: ColorTarget,
) -> Result<PipelineHandle, RenderError> {
    // Lights carry their falloff and bands after the tint; indexed quads have their own shader.
    let light = fs == "fs_light";
    let source = if fs.starts_with("fs_indexed") {
        PALETTE_SHADER
    } else {
        SHADER
    };
    let mut desc = GraphicsPipelineDesc::new(
        label,
        library.stage(source, if light { "vs_light" } else { "vs" }),
    );
    desc.fragment = Some(library.stage(source, fs));
    let mut attributes = vec![
        VertexAttribute {
            location: 0,
            format: VertexFormat::Float32x2,
            offset: 0,
        },
        VertexAttribute {
            location: 1,
            format: VertexFormat::Float32x2,
            offset: 8,
        },
        VertexAttribute {
            location: 2,
            format: VertexFormat::Float32x4,
            offset: 16,
        },
    ];
    if light {
        attributes.push(VertexAttribute {
            location: 3,
            format: VertexFormat::Float32x2,
            offset: 32,
        });
    }
    desc.vertex_buffers = vec![VertexBufferLayout {
        stride: if light {
            LIGHT_VERTEX_BYTES
        } else {
            VERTEX_BYTES
        } as u64,
        step: VertexStepMode::Vertex,
        attributes,
    }];
    desc.color_targets = vec![target];
    desc.layouts = vec![layout];
    let pipeline = device
        .pipeline_cache()
        .get_or_create_blocking(&PipelineDesc::Graphics(desc), library);
    // On a WebGPU page a new pipeline is `Pending` until a later poll reads its error scopes
    // (RHI-34); only `Failed` is an error here.
    if device.pipeline_cache().status(pipeline) == PipelineStatus::Failed {
        return Err(RenderError::Rhi(euc_rhi::RhiError::Pipeline(
            device
                .pipeline_cache()
                .error(pipeline)
                .unwrap_or_else(|| "canvas pipeline failed".into()),
        )));
    }
    Ok(pipeline)
}

/// Draws `batches` of `vertices`, each with its draw's pipeline. `masks` are the frame's ink
/// coverage masks by slot and `input` the texture a [`Source::Input`] batch samples.
pub(super) fn record(
    gpu: &Gpu,
    encoder: &mut euc_rhi::CommandEncoder,
    overlay: bool,
    vertices: &[f32],
    batches: &[Batch],
    masks: &[Option<Texture>],
    input: Option<Texture>,
) {
    let bytes: Vec<u8> = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
    let Ok(buffer) = gpu.device.create_buffer_init(
        &BufferDesc::new(
            "renderer.canvas2d.vertices",
            bytes.len() as u64,
            BufferUsage::VERTEX,
        ),
        &bytes,
    ) else {
        return;
    };
    encoder.set_vertex_buffer(0, buffer, 0);
    let mut bound = None;
    for batch in batches {
        let bindings = match batch.source {
            Source::White => Some(gpu.white),
            Source::Texture(t) => gpu.textures.get(&t).copied(),
            Source::Pass(slot) => masks.get(slot).copied().flatten(),
            Source::Input => input,
            Source::Indexed(..) => None,
        }
        .map(|texture| {
            (
                gpu.layout,
                vec![
                    BindingResource::Texture(texture),
                    BindingResource::Sampler(gpu.sampler),
                ],
            )
        });
        // An indexed texture reads its palette; a quad whose palette is gone is skipped.
        let bindings = match batch.source {
            Source::Indexed(t, p) => {
                gpu.textures
                    .get(&t)
                    .zip(gpu.palettes.get(&p))
                    .map(|(&indices, &palette)| {
                        (
                            gpu.palette_layout,
                            vec![
                                BindingResource::Texture(indices),
                                BindingResource::Texture(palette),
                            ],
                        )
                    })
            }
            _ => bindings,
        };
        let (Some((layout, resources)), Some(pipeline)) =
            (bindings, gpu.pipeline(batch.draw, overlay))
        else {
            continue;
        };
        if bound != Some(pipeline) {
            encoder.set_pipeline(pipeline);
            bound = Some(pipeline);
        }
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential("renderer.canvas2d", layout, resources),
        );
        encoder.draw(batch.count, 1, batch.first, 0);
    }
    gpu.device.destroy_buffer(buffer);
}

pub(super) const SHADER: &str = r#"
struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
}
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
}
@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.tint = in.tint;
    return out;
}
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
// A quad's colour, and an ink layer's: its colour over the mask's coverage.
fn quad(in: VsOut) -> vec4<f32> {
    return textureSample(tex, samp, in.uv) * in.tint;
}
fn ink(in: VsOut) -> vec4<f32> {
    return vec4<f32>(in.tint.rgb, in.tint.a * textureSample(tex, samp, in.uv).r);
}
// The output of each blend: straight alpha, premultiplied alpha, additive (the canvas's alpha
// kept) and multiply (a factor, white where transparent).
fn premultiplied(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}
fn additive(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, 0.0);
}
fn multiply(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(mix(vec3<f32>(1.0), c.rgb, c.a), 1.0);
}
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return quad(in);
}
@fragment
fn fs_premultiplied(in: VsOut) -> @location(0) vec4<f32> {
    return premultiplied(quad(in));
}
@fragment
fn fs_add(in: VsOut) -> @location(0) vec4<f32> {
    return additive(quad(in));
}
@fragment
fn fs_mul(in: VsOut) -> @location(0) vec4<f32> {
    return multiply(quad(in));
}
@fragment
fn fs_ink(in: VsOut) -> @location(0) vec4<f32> {
    return ink(in);
}
@fragment
fn fs_ink_premultiplied(in: VsOut) -> @location(0) vec4<f32> {
    return premultiplied(ink(in));
}
@fragment
fn fs_ink_add(in: VsOut) -> @location(0) vec4<f32> {
    return additive(ink(in));
}
@fragment
fn fs_ink_mul(in: VsOut) -> @location(0) vec4<f32> {
    return multiply(ink(in));
}
struct LightIn {
    @location(0) pos: vec2<f32>,
    @location(1) offset: vec2<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) shape: vec2<f32>,
}
struct LightOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) offset: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) shape: vec2<f32>,
}
@vertex
fn vs_light(in: LightIn) -> LightOut {
    var out: LightOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.offset = in.offset;
    out.colour = in.colour;
    out.shape = in.shape;
    return out;
}
// A point light at a pixel: (1 - d / r) to the falloff, stepped into bands when asked.
@fragment
fn fs_light(in: LightOut) -> @location(0) vec4<f32> {
    var t = clamp(1.0 - length(in.offset), 0.0, 1.0);
    if (in.shape.y > 0.0) {
        t = ceil(t * in.shape.y) / in.shape.y;
    }
    return vec4<f32>(in.colour.rgb * pow(t, in.shape.x), 0.0);
}
// The light buffer as a factor over the lit quads, clamped to 1 so a light never brightens past
// a pixel's colour, even on an scRGB target.
@fragment
fn fs_lit(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(clamp(textureSample(tex, samp, in.uv).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
@fragment
fn fs_coverage(in: VsOut) -> @location(0) vec4<f32> {
    let a = quad(in).a;
    return vec4<f32>(a, 0.0, 0.0, a);
}
"#;
