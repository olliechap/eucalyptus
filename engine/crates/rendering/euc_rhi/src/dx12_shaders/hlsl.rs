//! The HLSL `wgpu` gives Direct3D 12's compiler, written again from the same WGSL (RHI-54).
//!
//! The text is the shader cache's key, so it must be exactly `wgpu`'s. [`options`] is what
//! `wgpu-hal`'s `create_pipeline_layout` gives `naga`, and [`Module::stage`] is its `load_shader`,
//! as they stand in [`WGPU_HAL`]. A test fails when `Cargo.lock` moves to another version: read
//! both functions again, run the tests that compare the texts (`src/dx12_shaders/tests.rs`, on
//! Direct3D 12), then change [`WGPU_HAL`].

use std::fmt::Write as _;

use naga::back::{hlsl, pipeline_constants::process_overrides, TaskDispatchLimits};
use naga::ShaderStage;

use crate::binding::{BindGroupLayoutDesc, BindingType, StorageAccess};

/// The `wgpu-hal` whose register numbers and options this module copies.
pub(crate) const WGPU_HAL: &str = "31.0.1";

/// What a device was made with, as far as the shaders' text depends on it.
#[derive(Clone)]
pub(crate) struct Abilities {
    pub features: wgpu::Features,
    pub downlevel: wgpu::DownlevelFlags,
    pub limits: wgpu::Limits,
}

/// A stage as the compiler gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StageText {
    pub source: String,
    /// The entry point's name in the HLSL.
    pub entry: String,
    /// The compiler's target, such as `ps_5_1`.
    pub profile: &'static str,
}

/// The options for a pipeline layout, or `None` for a layout this copy does not cover (binding
/// arrays). `euc_rhi` has no dynamic offsets, external textures or acceleration structures.
pub(crate) fn options(
    layouts: &[BindGroupLayoutDesc],
    push_constant_bytes: u32,
    limits: &wgpu::Limits,
) -> Option<hlsl::Options> {
    let mut binding_map = hlsl::BindingMap::default();
    let mut sampler_buffers = hlsl::SamplerIndexBufferBindingMap::default();
    let mut cbv = hlsl::BindTarget::default();
    let mut srv = hlsl::BindTarget::default();
    let mut uav = hlsl::BindTarget::default();
    let mut immediates_target = None;
    if push_constant_bytes != 0 {
        immediates_target = Some(cbv);
        cbv.register += 1;
        cbv.space += 1;
    }
    for (group, layout) in layouts.iter().enumerate() {
        let group = group as u32;
        // `wgpu-core` hands the entries over by binding number.
        let mut entries = layout.entries.clone();
        entries.sort_by_key(|entry| entry.binding);
        let mut samplers = 0;
        for entry in &entries {
            if entry.count.is_some() {
                return None;
            }
            let target = match entry.ty {
                BindingType::UniformBuffer => &mut cbv,
                BindingType::StorageBuffer { read_only: true }
                | BindingType::SampledTexture { .. } => &mut srv,
                BindingType::StorageTexture {
                    access: StorageAccess::ReadOnly,
                    ..
                } => &mut srv,
                BindingType::StorageBuffer { read_only: false }
                | BindingType::StorageTexture { .. } => &mut uav,
                BindingType::Sampler(_) => continue,
            };
            let binding = naga::ResourceBinding {
                group,
                binding: entry.binding,
            };
            binding_map.insert(binding, *target);
            target.register += 1;
        }
        for entry in &entries {
            if let BindingType::Sampler(_) = entry.ty {
                let binding = naga::ResourceBinding {
                    group,
                    binding: entry.binding,
                };
                let index = hlsl::BindTarget {
                    space: 255,
                    register: samplers,
                    ..hlsl::BindTarget::default()
                };
                binding_map.insert(binding, index);
                samplers += 1;
            }
        }
        if samplers != 0 {
            sampler_buffers.insert(hlsl::SamplerIndexBufferKey { group }, srv);
            srv.register += 1;
        }
    }
    Some(hlsl::Options {
        // `D3DCompile` knows nothing newer.
        shader_model: hlsl::ShaderModel::V5_1,
        binding_map,
        fake_missing_bindings: false,
        special_constants_binding: Some(cbv),
        immediates_target,
        sampler_heap_target: hlsl::SamplerHeapBindTargets {
            standard_samplers: hlsl::BindTarget::default(),
            comparison_samplers: hlsl::BindTarget {
                register: 2048,
                ..hlsl::BindTarget::default()
            },
        },
        sampler_buffer_binding_map: sampler_buffers,
        dynamic_storage_buffer_offsets_targets: Default::default(),
        external_texture_binding_map: Default::default(),
        zero_initialize_workgroup_memory: true,
        restrict_indexing: true,
        force_loop_bounding: true,
        task_dispatch_limits: Some(TaskDispatchLimits {
            max_mesh_workgroups_per_dim: limits.max_mesh_workgroups_per_dimension,
            max_mesh_workgroups_total: limits.max_mesh_workgroup_total_count,
        }),
        mesh_shader_primitive_indices_clamp: true,
        ray_query_initialization_tracking: true,
    })
}

/// One stage's module with only its entry point left, as `wgpu-core` hands it to `wgpu-hal`.
pub(crate) struct Module {
    module: naga::Module,
    info: naga::valid::ModuleInfo,
    stage: ShaderStage,
    entry: String,
}

impl Module {
    /// Parses and checks `wgsl` as `wgpu-core` does. `None` when it does not pass, or uses
    /// pipeline-overridable constants, which `euc_rhi` never sets.
    pub(crate) fn parse(
        wgsl: &str,
        stage: ShaderStage,
        entry: &str,
        abilities: &Abilities,
    ) -> Option<Self> {
        let mut options = naga::front::wgsl::Options::new();
        options.capabilities = wgpu_naga_bridge::features_to_naga_capabilities(
            abilities.features,
            abilities.downlevel,
        );
        let module = naga::front::wgsl::Frontend::new_with_options(options)
            .parse(wgsl)
            .ok()?;
        if !module.overrides.is_empty() {
            return None;
        }
        let info = wgpu_naga_bridge::create_validator(
            abilities.features,
            abilities.downlevel,
            naga::valid::ValidationFlags::all(),
        )
        .validate(&module)
        .ok()?;
        let constants = naga::back::PipelineConstants::default();
        let (module, info) =
            process_overrides(&module, &info, Some((stage, entry)), &constants).ok()?;
        Some(Self {
            module: module.into_owned(),
            info: info.into_owned(),
            stage,
            entry: entry.to_string(),
        })
    }

    /// The stage's HLSL. `fragment` is the pipeline's fragment stage, for a vertex stage only.
    pub(crate) fn text(
        &self,
        options: &hlsl::Options,
        fragment: Option<&Module>,
        multisampled: bool,
    ) -> Option<StageText> {
        let fragment = match fragment {
            Some(module) => Some(hlsl::FragmentEntryPoint::new(
                &module.module,
                &module.entry,
            )?),
            None => None,
        };
        // `wgpu-hal` runs this a second time, on what `wgpu-core` made of the module.
        let constants = naga::back::PipelineConstants::default();
        let only = Some((self.stage, self.entry.as_str()));
        let (module, info) = process_overrides(&self.module, &self.info, only, &constants).ok()?;
        let pipeline = hlsl::PipelineOptions {
            entry_point: Some((self.stage, self.entry.clone())),
            multisampled,
        };
        let mut source = String::new();
        let mut names = hlsl::Writer::new(&mut source, options, &pipeline)
            .write(&module, &info, fragment.as_ref())
            .ok()?
            .entry_point_names;
        let entry = names.pop()?.ok()?;
        let profile = match self.stage {
            ShaderStage::Vertex => "vs_5_1",
            ShaderStage::Fragment => "ps_5_1",
            ShaderStage::Compute => "cs_5_1",
            _ => return None,
        };
        Some(StageText {
            source,
            entry,
            profile,
        })
    }
}

/// What the shaders' text and `wgpu`'s checks of a pipeline depend on besides the pipeline.
pub(crate) fn describe(abilities: &Abilities) -> String {
    let mut out = format!("wgpu-hal {WGPU_HAL}\0");
    let _ = write!(
        out,
        "{:?}\0{:?}\0{:?}",
        abilities.features, abilities.downlevel, abilities.limits
    );
    out
}
