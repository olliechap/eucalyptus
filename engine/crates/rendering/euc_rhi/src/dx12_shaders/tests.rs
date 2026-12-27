//! What the shader cache makes of a pipeline, on any desktop, and on Direct3D 12 (Windows, or
//! Wine with Microsoft's own `d3dcompiler_47.dll`) the cache itself.

use std::sync::Arc;

use super::*;
use crate::{
    BindGroupLayoutEntry, BindingType, ColorTarget, ComputePipelineDesc, Format,
    GraphicsPipelineDesc, SamplerKind, ShaderLibrary, ShaderStages, StorageAccess, ViewDimension,
};

const DRAW: &str = "
struct Push { tint: vec4<f32>, offset: u32 }
struct Globals { size: vec2<f32>, scale: f32 }
struct Item { at: vec4<f32>, kind: u32 }
@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(3) var<storage, read> items: array<Item>;
@group(2) @binding(1) var smooth_sampler: sampler;
@group(2) @binding(2) var near_sampler: sampler_comparison;
@group(2) @binding(0) var colour: texture_2d<f32>;
@group(2) @binding(5) var shadow: texture_depth_2d;
var<immediate> push: Push;
struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) kind: u32,
    @location(2) unused: vec3<f32>,
}
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32,
              @location(0) corner: vec2<f32>) -> Out {
    var out: Out;
    let item = items[i + push.offset];
    out.at = item.at + vec4<f32>(corner * globals.scale / globals.size, 0.0, 1.0);
    out.uv = vec2<f32>(f32(v & 1u), f32(v >> 1u));
    out.kind = item.kind;
    out.unused = vec3<f32>(f32(v));
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    let lit = textureSampleCompareLevel(shadow, near_sampler, in.uv, 0.5);
    return textureSample(colour, smooth_sampler, in.uv) * push.tint * lit * f32(in.kind);
}
";

const COMPUTE: &str = "
struct Grid { sums: array<vec4<u32>, 64>, count: atomic<u32> }
@group(0) @binding(1) var<storage, read_write> grid: Grid;
@group(0) @binding(0) var picture: texture_storage_2d<rgba8unorm, write>;
@group(1) @binding(4) var<storage, read> source: array<u32>;
var<workgroup> scratch: array<u32, 16>;
@compute @workgroup_size(4, 4) fn main(@builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) i: u32, @builtin(num_workgroups) groups: vec3<u32>) {
    scratch[i] = source[id.x] + groups.x;
    workgroupBarrier();
    var sum = 0u;
    for (var k = 0u; k < 16u; k = k + 1u) { sum += scratch[k]; }
    grid.sums[id.y].x = sum;
    atomicAdd(&grid.count, sum);
    textureStore(picture, id.xy, vec4<f32>(f32(sum)));
}
@compute @workgroup_size(1) fn other() { atomicStore(&grid.count, 0u); }
";

fn entry(binding: u32, ty: BindingType) -> BindGroupLayoutEntry {
    let written = ty == BindingType::STORAGE_RW || ty == PICTURE;
    let visible = if written {
        ShaderStages::COMPUTE
    } else {
        ShaderStages::ALL
    };
    BindGroupLayoutEntry::new(binding, visible, ty)
}

fn layout(entries: Vec<BindGroupLayoutEntry>) -> BindGroupLayoutDesc {
    BindGroupLayoutDesc {
        label: String::new(),
        entries,
    }
}

const PICTURE: BindingType = BindingType::StorageTexture {
    format: Format::Rgba8Unorm,
    access: StorageAccess::WriteOnly,
    dimension: ViewDimension::D2,
};

/// The two pipelines above, with their layouts' entries out of order and an empty group.
fn pipelines(
    library: &ShaderLibrary,
    samples: u8,
) -> Vec<(PipelineDesc, Vec<BindGroupLayoutDesc>)> {
    let mut draw = GraphicsPipelineDesc::new("draw", library.stage(DRAW, "vs"));
    draw.fragment = Some(library.stage(DRAW, "fs"));
    draw.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    draw.samples = samples;
    draw.push_constant_bytes = 32;
    draw.vertex_buffers = vec![crate::VertexBufferLayout {
        stride: 8,
        step: crate::VertexStepMode::Vertex,
        attributes: vec![crate::VertexAttribute {
            format: crate::VertexFormat::Float32x2,
            offset: 0,
            location: 0,
        }],
    }];
    let draw_layouts = vec![
        layout(vec![
            entry(3, BindingType::STORAGE_READ),
            entry(0, BindingType::UniformBuffer),
        ]),
        layout(Vec::new()),
        layout(vec![
            entry(0, BindingType::TEXTURE_2D),
            entry(2, BindingType::Sampler(SamplerKind::Comparison)),
            entry(1, BindingType::Sampler(SamplerKind::Filtering)),
            entry(5, BindingType::DEPTH_2D),
        ]),
    ];
    let compute = ComputePipelineDesc {
        label: "compute".into(),
        shader: library.stage(COMPUTE, "main"),
        layouts: Vec::new(),
        push_constant_bytes: 0,
    };
    let compute_layouts = vec![
        layout(vec![entry(1, BindingType::STORAGE_RW), entry(0, PICTURE)]),
        layout(vec![entry(4, BindingType::STORAGE_READ)]),
    ];
    vec![
        (PipelineDesc::Graphics(draw), draw_layouts),
        (PipelineDesc::Compute(compute), compute_layouts),
    ]
}

fn whole(desc: &PipelineDesc, layouts: &[BindGroupLayoutDesc]) -> Whole {
    let wgsl = |stage: &crate::ShaderStageRef| {
        let text = if stage.bytecode == ContentHash::of(DRAW.as_bytes()) {
            DRAW
        } else {
            COMPUTE
        };
        (stage.bytecode, Arc::from(text.as_bytes()))
    };
    Whole {
        desc: desc.clone(),
        layouts: layouts.to_vec(),
        sources: desc.stages().into_iter().map(wgsl).collect(),
    }
}

fn abilities() -> hlsl::Abilities {
    hlsl::Abilities {
        features: wgpu::Features::IMMEDIATES,
        downlevel: wgpu::DownlevelFlags::all(),
        limits: wgpu::Limits::default(),
    }
}

/// A new `wgpu-hal` may number registers another way or write other text, and nothing at run time
/// would tell. When this fails, do what `hlsl`'s own documentation says.
#[test]
fn the_text_is_written_for_the_wgpu_in_the_lock() {
    let lock = include_str!("../../../../../Cargo.lock").replace("\r\n", "\n");
    for name in ["wgpu-hal", "wgpu-core", "naga", "wgpu-naga-bridge"] {
        let found: Vec<&str> = lock
            .split("[[package]]")
            .filter_map(|package| {
                let mut lines = package.lines().skip(1);
                (lines.next()? == format!("name = \"{name}\"")).then_some(())?;
                lines
                    .next()?
                    .strip_prefix("version = \"")?
                    .strip_suffix('"')
            })
            .collect();
        assert_eq!(found, [hlsl::WGPU_HAL], "{name}");
    }
}

/// Registers count up through the groups in binding order, push constants take a space of their
/// own, samplers are indexed through a buffer after their group's textures, and an empty group
/// takes nothing.
#[test]
fn registers_follow_wgpus_root_signature() {
    let library = ShaderLibrary::new();
    let [(draw, draw_layouts), (compute, compute_layouts)] =
        <[_; 2]>::try_from(pipelines(&library, 1)).expect("two");
    let stages = texts(&whole(&draw, &draw_layouts), &abilities()).expect("draw");
    let [vertex, fragment] = &stages[..] else {
        panic!("two stages")
    };
    assert_eq!((vertex.profile, fragment.profile), ("vs_5_1", "ps_5_1"));
    let has = |text: &hlsl::StageText, line: &str| {
        assert!(text.source.contains(line), "{line}\n{}", text.source);
    };
    has(vertex, "cbuffer push_block : register(b0) ");
    has(vertex, "cbuffer globals : register(b1, space1) ");
    has(vertex, "ByteAddressBuffer items : register(t0);");
    has(vertex, "register(b2, space1)");
    has(fragment, "Texture2D<float4> colour : register(t1);");
    has(fragment, "Texture2D<float> shadow : register(t2);");
    has(
        fragment,
        "nagaGroup2SamplerIndexArray : register(t3, space0);",
    );
    let stages = texts(&whole(&compute, &compute_layouts), &abilities()).expect("compute");
    has(&stages[0], "picture : register(u0);");
    has(&stages[0], "RWByteAddressBuffer grid : register(u1);");
    has(&stages[0], "ByteAddressBuffer source : register(t0);");
}

#[test]
fn a_binding_array_and_an_override_are_left_to_wgpu() {
    let library = ShaderLibrary::new();
    let (desc, mut layouts) = pipelines(&library, 1).remove(1);
    let mut overridden = whole(&desc, &layouts);
    assert!(texts(&overridden, &abilities()).is_some());
    let wgsl = format!("override size: u32 = 4u;\n{COMPUTE}");
    overridden.sources[0].1 = Arc::from(wgsl.as_bytes());
    assert!(texts(&overridden, &abilities()).is_none());
    layouts[1].entries[0].count = Some(4);
    assert!(texts(&whole(&desc, &layouts), &abilities()).is_none());
}

/// `wgpu` checks none of this for kept code, so each must make another pipeline.
#[test]
fn everything_wgpu_would_check_is_part_of_what_a_pipeline_is_known_by() {
    let library = ShaderLibrary::new();
    let (desc, layouts) = pipelines(&library, 1).remove(0);
    let base = whole(&desc, &layouts);
    let hash = |w: &Whole| pipeline_hash(&[1; 32], w);
    let mut same = base.clone();
    let mut seen = vec![hash(&base), pipeline_hash(&[2; 32], &base)];
    let mut other = |change: &dyn Fn(&mut GraphicsPipelineDesc, &mut Whole)| {
        let mut changed = base.clone();
        let PipelineDesc::Graphics(mut desc) = changed.desc.clone() else {
            panic!("a draw")
        };
        change(&mut desc, &mut changed);
        changed.desc = PipelineDesc::Graphics(desc);
        seen.push(hash(&changed));
    };
    other(&|d, _| d.samples = 4);
    other(&|d, _| d.push_constant_bytes = 36);
    other(&|d, _| d.color_targets[0].format = Format::Rgba16Float);
    other(&|d, _| d.vertex_buffers[0].stride = 16);
    other(&|d, _| d.vertex_buffers[0].attributes[0].location = 1);
    other(&|d, _| d.fragment = None);
    other(&|d, _| d.vertex.entry = "vs2".into());
    other(&|d, _| d.depth = Some(crate::DepthState::reverse_z(Format::Depth32Float, true)));
    other(&|_, w| w.layouts[0].entries[0].visibility = ShaderStages::VERTEX);
    other(&|_, w| w.layouts[0].entries[0].ty = BindingType::STORAGE_RW);
    other(&|_, w| w.sources[1].1 = Arc::from(&b"// changed"[..]));
    let count = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), count);
    if let PipelineDesc::Graphics(desc) = &mut same.desc {
        desc.label = "another name".into();
    }
    assert_eq!(hash(&same), hash(&base), "a label is only a name");
}

/// The cache on Direct3D 12. Each test returns early on another API, and fails there when
/// [`crate::REQUIRE_GPU_VAR`] is set.
#[cfg(windows)]
mod on_direct3d_12 {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use super::*;
    use crate::{BackendKind, BackendPreference, Device, DeviceDesc, Instance, InstanceDesc};
    use crate::{KeepDx12Shaders, PipelineStatus};

    /// What `wgpu` writes to its log, for the text it compiles.
    struct Log;
    static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    impl log::Log for Log {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            let line = record.args().to_string();
            if let Some(rest) = line.strip_prefix("Naga generated shader for ") {
                LOGGED.lock().expect("log").push(rest.to_string());
            }
        }
        fn flush(&self) {}
    }

    /// One at a time: they read one log.
    static ONE: Mutex<()> = Mutex::new(());

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("euc_dx12_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    fn device_as(keep: KeepDx12Shaders, api_validation: bool) -> Option<Device> {
        let _ = log::set_logger(&Log);
        log::set_max_level(log::LevelFilter::Debug);
        let made = Instance::new(&InstanceDesc {
            backend: BackendPreference::Dx12,
            api_validation,
        })
        .and_then(|instance| {
            let adapter = instance.best_adapter().ok_or(crate::RhiError::NoAdapter)?;
            let desc = DeviceDesc {
                dx12_shaders: keep,
                ..DeviceDesc::default()
            };
            instance.create_device(adapter, &desc)
        });
        let device = Device::for_test(made)?;
        assert_eq!(device.info().backend, BackendKind::Dx12);
        Some(device)
    }

    fn device(folder: &Path, marker: bool) -> Option<Device> {
        let keep = KeepDx12Shaders::ForTests {
            folder: folder.into(),
            marker,
        };
        device_as(keep, false)
    }

    /// Makes the pipelines and gives how many came from kept code and how many were refused.
    fn make(device: &Device) -> (u64, u64) {
        let library = ShaderLibrary::new();
        for samples in [1, 4] {
            for (mut desc, layouts) in pipelines(&library, samples) {
                let handles = layouts
                    .iter()
                    .map(|l| device.create_bind_group_layout(l).expect("layout"))
                    .collect();
                match &mut desc {
                    PipelineDesc::Graphics(desc) => desc.layouts = handles,
                    PipelineDesc::Compute(desc) => desc.layouts = handles,
                }
                let cache = device.pipeline_cache();
                let made = cache.get_or_create_blocking(&desc, &library);
                assert_eq!(
                    cache.status(made),
                    PipelineStatus::Ready,
                    "{:?}",
                    cache.error(made)
                );
            }
        }
        let stats = device.pipeline_cache().dx12_shader_stats().expect("kept");
        (stats.hits, stats.refused)
    }

    fn file(folder: &Path) -> PathBuf {
        let files = std::fs::read_dir(folder).expect("folder").flatten();
        let mut found: Vec<PathBuf> = files
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "dxbc"))
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }

    /// The text under which code is kept is, letter for letter, what `wgpu` compiles.
    #[test]
    fn the_text_is_what_wgpu_compiles() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let folder = folder("text");
        let Some(device) = device(&folder, false) else {
            return;
        };
        LOGGED.lock().expect("log").clear();
        make(&device);
        let mut theirs = std::mem::take(&mut *LOGGED.lock().expect("log"));
        let library = ShaderLibrary::new();
        let abilities = hlsl::Abilities {
            features: device.wgpu_device().features(),
            downlevel: device.shared.adapter.get_downlevel_capabilities().flags,
            limits: device.wgpu_device().limits(),
        };
        let mut ours = Vec::new();
        for samples in [1, 4] {
            for (desc, layouts) in pipelines(&library, samples) {
                let texts = texts(&whole(&desc, &layouts), &abilities).expect("covered");
                for text in texts {
                    let stage = match text.profile {
                        "vs_5_1" => "Vertex",
                        "ps_5_1" => "Fragment",
                        _ => "Compute",
                    };
                    ours.push(format!("{:?} at {stage}:\n{}", text.entry, text.source));
                }
            }
        }
        // The second compute pipeline is the first again, which `wgpu` was not asked for twice.
        ours.sort();
        ours.dedup();
        theirs.sort();
        theirs.dedup();
        assert_eq!(ours, theirs);
        drop(device);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_second_start_uses_what_the_first_kept() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let folder = folder("second");
        let Some(first) = device(&folder, true) else {
            return;
        };
        assert_eq!(make(&first), (0, 0));
        drop(first);
        let path = file(&folder);
        let good = std::fs::read(&path).expect("the file");

        let second = device(&folder, true).expect("a device");
        assert_eq!(make(&second), (3, 0), "every pipeline");
        assert!(second.take_validation_errors().is_empty());
        drop(second);
        assert_eq!(std::fs::read(&path).expect("the file"), good, "nothing new");

        // A damaged file is not used, said once and written again.
        let mut bad = good.clone();
        bad[good.len() / 2] ^= 1;
        std::fs::write(&path, &bad).expect("write");
        let third = device(&folder, true).expect("a device");
        assert_eq!(make(&third), (0, 0));
        let errors = third.take_validation_errors();
        assert!(
            errors.iter().any(|e| e.message.contains("shader cache")),
            "{errors:?}"
        );
        drop(third);
        let fourth = device(&folder, true).expect("a device");
        assert_eq!(make(&fourth), (3, 0), "the file was written again");
        drop(fourth);

        // A start that never drew left its marker.
        let marker = crate::pso_disk::marker_path(&path);
        std::fs::write(&marker, b"").expect("marker");
        let fifth = device(&folder, true).expect("a device");
        assert_eq!(make(&fifth), (0, 0));
        drop(fifth);
        assert!(!marker.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Code Direct3D refuses costs nothing but time: the pipeline is made from its text, and the
    /// bad code is gone.
    #[test]
    fn code_the_driver_refuses_is_made_the_ordinary_way() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let folder = folder("refused");
        let Some(first) = device(&folder, false) else {
            return;
        };
        make(&first);
        drop(first);
        let path = file(&folder);
        let bytes = std::fs::read(&path).expect("the file");
        let context: file::Hash = bytes[8..40].try_into().expect("a hash");
        let mut contents = file::Contents::decode(&bytes, &context).expect("its own file");
        for shader in contents.shaders.values_mut() {
            // Its header stays right, so only Direct3D can tell.
            let mut code = shader.code.to_vec();
            code[32..].fill(0xff);
            shader.code = code.into();
        }
        std::fs::write(&path, contents.encode(&context)).expect("write");
        let second = device(&folder, false).expect("a device");
        // The two draws share their shaders, which went with the first.
        assert_eq!(make(&second), (0, 2));
        drop(second);
        let third = device(&folder, false).expect("a device");
        let (hits, refused) = make(&third);
        assert_eq!(
            (hits, refused),
            (1, 0),
            "only the second draw's code was kept again"
        );
        drop(third);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The checks `wgpu` makes at a draw need shaders it compiled.
    #[test]
    fn nothing_is_kept_with_the_apis_validation_or_in_a_debug_build() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let folder = folder("validated");
        let keep = KeepDx12Shaders::ForTests {
            folder: folder.clone(),
            marker: false,
        };
        let Some(device) = device_as(keep, true) else {
            return;
        };
        assert_eq!(device.pipeline_cache().dx12_shader_stats(), None);
        let device = device_as(KeepDx12Shaders::Yes, false).expect("a device");
        assert_eq!(device.pipeline_cache().dx12_shader_stats(), None);
        let _ = std::fs::remove_dir_all(folder);
    }
}
