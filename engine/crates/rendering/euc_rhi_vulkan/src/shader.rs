//! WGSL to SPIR-V on Vulkan (RHI-12a, RHI-12b), through the `naga` release `wgpu` 31 translates with and
//! with its rules: the same capabilities, the same checks of a shader against its pipeline's
//! layouts, and bounds checks and bounded loops in the generated code, so a shader that runs on
//! one backend runs on the other and none reads outside what it was given.

use ash::vk;
use euc_rhi::{
    BindingType, DeviceCaps, Format, SampleKind, SamplerKind, ShaderStages, StorageAccess,
    ViewDimension,
};
use naga::back::spv;
use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use naga::{AddressSpace, ImageClass, ImageDimension, ScalarKind, ShaderStage, TypeInner};

use crate::binding::Layout;
use crate::caps::Supported;

/// The WGSL name of `format` as a storage texture; `None` for one no shader stores to. SPIR-V has
/// no name for `Bgra8Unorm`, and the device leaves off the feature that would do without one.
pub(crate) fn storage_format(format: Format) -> Option<naga::StorageFormat> {
    use naga::StorageFormat as S;
    Some(match format {
        Format::R8Unorm => S::R8Unorm,
        Format::Rg8Unorm => S::Rg8Unorm,
        Format::Rgba8Unorm => S::Rgba8Unorm,
        Format::R16Uint => S::R16Uint,
        Format::R16Float => S::R16Float,
        Format::Rg16Float => S::Rg16Float,
        Format::Rgba16Float => S::Rgba16Float,
        Format::R32Uint => S::R32Uint,
        Format::Rg32Uint => S::Rg32Uint,
        Format::Rgba32Uint => S::Rgba32Uint,
        Format::R32Float => S::R32Float,
        Format::Rg32Float => S::Rg32Float,
        Format::Rgba32Float => S::Rgba32Float,
        Format::Rgb10a2Unorm => S::Rgb10a2Unorm,
        Format::Rg11b10Ufloat => S::Rg11b10Ufloat,
        _ => return None,
    })
}

/// What the device's shaders may use.
pub(crate) struct Translator {
    wgsl: Capabilities,
    spirv: naga::FastHashSet<spv::Capability>,
    /// Vertex shaders, and fragment shaders, may write storage.
    vertex_stores: bool,
    fragment_stores: bool,
    limits: vk::PhysicalDeviceLimits,
}

/// A WGSL module, parsed and checked.
pub(crate) struct Module {
    module: naga::Module,
    info: ModuleInfo,
}

/// One entry point as SPIR-V.
#[derive(Debug)]
pub(crate) struct Stage {
    pub words: Vec<u32>,
    pub needs: Needs,
    pub interface: Interface,
}

/// What an entry point asks of the groups bound for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Needs {
    /// The smallest range each buffer binding it uses needs, by group and binding.
    pub min_sizes: Vec<(u32, u32, u64)>,
    /// The depth textures it reads through a filtering sampler: the group and binding of each,
    /// then of the sampler.
    pub filtered_depth: Vec<[(u32, u32); 2]>,
}

/// The user-defined inputs and outputs of an entry point.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Interface {
    pub inputs: Vec<Varying>,
    pub outputs: Vec<Varying>,
    /// It writes the depth of its fragments.
    pub writes_depth: bool,
    /// It reads a built-in value other than the position.
    pub reads_built_in: bool,
}

/// One input or output at a location.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Varying {
    pub location: u32,
    pub kind: ScalarKind,
    pub components: u32,
    pub interpolation: Option<naga::Interpolation>,
    pub sampling: Option<naga::Sampling>,
}

impl Interface {
    fn of(module: &naga::Module, function: &naga::Function) -> Result<Self, String> {
        let mut out = Self::default();
        let mut masks = false;
        let is_mask = |b: &naga::Binding| *b == naga::Binding::BuiltIn(naga::BuiltIn::SampleMask);
        for argument in &function.arguments {
            varyings(
                module,
                argument.ty,
                argument.binding.as_ref(),
                &mut |binding, varying| {
                    masks |= is_mask(binding);
                    out.reads_built_in |= matches!(
                        binding,
                        naga::Binding::BuiltIn(b) if !matches!(b, naga::BuiltIn::Position { .. })
                    );
                    out.inputs.extend(varying);
                },
            )?;
        }
        if let Some(result) = &function.result {
            varyings(
                module,
                result.ty,
                result.binding.as_ref(),
                &mut |binding, varying| {
                    let depth = naga::Binding::BuiltIn(naga::BuiltIn::FragDepth);
                    masks |= is_mask(binding);
                    out.writes_depth |= *binding == depth;
                    out.outputs.extend(varying);
                },
            )?;
        }
        if masks {
            // naga 31.0.1 writes it as a number where Vulkan has an array
            // (VUID-SampleMask-SampleMask-04359).
            return Err("sample_mask is not supported on this backend yet".into());
        }
        Ok(out)
    }
}

/// Visits each binding of an entry point's argument or result: its own, or its members'.
fn varyings(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
    binding: Option<&naga::Binding>,
    visit: &mut dyn FnMut(&naga::Binding, Option<Varying>),
) -> Result<(), String> {
    let inner = &module.types[ty].inner;
    let Some(binding) = binding else {
        if let TypeInner::Struct { members, .. } = inner {
            for member in members {
                varyings(module, member.ty, member.binding.as_ref(), visit)?;
            }
        }
        return Ok(());
    };
    let naga::Binding::Location {
        location,
        interpolation,
        sampling,
        ..
    } = *binding
    else {
        visit(binding, None);
        return Ok(());
    };
    let (scalar, components) = match *inner {
        TypeInner::Scalar(scalar) => (scalar, 1),
        TypeInner::Vector { size, scalar } => (scalar, size as u32),
        _ => return Err(format!("location {location} is no number or vector")),
    };
    // What WGSL takes when the shader does not say.
    let sampling = interpolation.map(|how| {
        sampling.unwrap_or(match how {
            naga::Interpolation::Flat => naga::Sampling::First,
            _ => naga::Sampling::Center,
        })
    });
    let varying = Varying {
        location,
        kind: scalar.kind,
        components,
        interpolation,
        sampling,
    };
    visit(binding, Some(varying));
    Ok(())
}

impl Translator {
    pub(crate) fn new(
        caps: &DeviceCaps,
        supported: &Supported,
        limits: &vk::PhysicalDeviceLimits,
    ) -> Self {
        use spv::Capability as S;
        let mut wgsl = Capabilities::IMMEDIATES;
        // Every Vulkan device has these but the extended formats, which `spirv` names only where
        // the device turned the feature on.
        let mut spirv = vec![
            S::Shader,
            S::Matrix,
            S::Sampled1D,
            S::Image1D,
            S::ImageQuery,
            S::DerivativeControl,
        ];
        if supported.storage_formats {
            spirv.push(S::StorageImageExtendedFormats);
        }
        if supported.cube_arrays {
            wgsl |= Capabilities::CUBE_ARRAY_TEXTURES;
            spirv.push(S::SampledCubeArray);
        }
        if caps.bindless {
            wgsl |= Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING;
            spirv.push(S::ShaderNonUniform);
        }
        if supported.sample_rate_shading {
            wgsl |= Capabilities::MULTISAMPLED_SHADING;
            spirv.push(S::SampleRateShading);
        }
        Self {
            wgsl,
            spirv: spirv.into_iter().collect(),
            vertex_stores: supported.vertex_stores,
            fragment_stores: supported.fragment_stores,
            limits: *limits,
        }
    }

    /// Parses and checks `source`. An error names its line: `wgsl:LINE:COLUMN`.
    pub(crate) fn parse(&self, source: &str) -> Result<Module, String> {
        let mut options = naga::front::wgsl::Options::new();
        options.capabilities = self.wgsl;
        let module = naga::front::wgsl::Frontend::new_with_options(options)
            .parse(source)
            .map_err(|err| err.emit_to_string(source))?;
        let info = Validator::new(ValidationFlags::all(), self.wgsl)
            .validate(&module)
            .map_err(|err| err.emit_to_string(source))?;
        Ok(Module { module, info })
    }

    /// `entry` of `module` for a pipeline with `layouts` and `push` push-constant bytes, or why
    /// the two do not fit. A vertex shader that draws `points` gives each a size of one pixel, as
    /// WGSL has none to give.
    pub(crate) fn translate(
        &self,
        module: &Module,
        stage: ShaderStage,
        entry: &str,
        layouts: &[&Layout],
        push: u32,
        points: bool,
    ) -> Result<Stage, String> {
        let known = |m: &naga::Module| {
            m.entry_points
                .iter()
                .position(|e| e.stage == stage && e.name == entry)
        };
        let missing = || format!("no {stage:?} entry point {entry}");
        known(&module.module).ok_or_else(missing)?;
        // Overrides take their defaults, and what the entry point does not use goes.
        let (module, info) = naga::back::pipeline_constants::process_overrides(
            &module.module,
            &module.info,
            Some((stage, entry)),
            &naga::back::PipelineConstants::default(),
        )
        .map_err(|err| format!("{entry}: {err}"))?;
        let at = known(&module).ok_or_else(missing)?;
        let needs = self
            .check(&module, &info, at, layouts, push)
            .map_err(|problem| format!("{entry}: {problem}"))?;
        let interface = Interface::of(&module, &module.entry_points[at].function)
            .map_err(|problem| format!("{entry}: {problem}"))?;
        let mut binding_map = spv::BindingMap::default();
        for (group, layout) in layouts.iter().enumerate() {
            for slot in &layout.desc.entries {
                binding_map.insert(
                    naga::ResourceBinding {
                        group: group as u32,
                        binding: slot.binding,
                    },
                    spv::BindingInfo {
                        descriptor_set: group as u32,
                        binding: slot.binding,
                        binding_array_size: slot.count,
                        external_texture: false,
                    },
                );
            }
        }
        let options = spv::Options {
            // Vulkan 1.3 takes SPIR-V 1.6.
            lang_version: (1, 6),
            flags: if points {
                spv::WriterFlags::FORCE_POINT_SIZE
            } else {
                spv::WriterFlags::empty()
            },
            fake_missing_bindings: false,
            binding_map,
            capabilities: Some(self.spirv.clone()),
            // Robust buffer access may give an access past a range any value in the whole buffer,
            // so the code keeps to the range itself.
            bounds_check_policies: BoundsCheckPolicies {
                index: BoundsCheckPolicy::Restrict,
                buffer: BoundsCheckPolicy::Restrict,
                // Robust image access, which every device turns on, bounds texel loads, as on `wgpu`.
                // naga's own checks are no better: `Restrict` writes invalid SPIR-V for unsigned
                // coordinates (31.0.1), and `ReadZeroSkipWrite` asks for the size of a mip that
                // differs between invocations, which lavapipe answers wrongly.
                image_load: BoundsCheckPolicy::Unchecked,
                binding_array: BoundsCheckPolicy::Restrict,
            },
            zero_initialize_workgroup_memory: spv::ZeroInitializeWorkgroupMemoryMode::Native,
            force_loop_bounding: true,
            use_storage_input_output_16: false,
            ..spv::Options::default()
        };
        let which = spv::PipelineOptions {
            shader_stage: stage,
            entry_point: entry.to_owned(),
        };
        let words = spv::write_vec(&module, &info, &options, Some(&which))
            .map_err(|err| format!("{entry}: {err}"))?;
        Ok(Stage {
            words,
            needs,
            interface,
        })
    }

    /// Checks an entry point against its pipeline's layouts and the adapter's limits, as `wgpu`
    /// does, and gives what it needs of the groups bound for it.
    fn check(
        &self,
        module: &naga::Module,
        info: &ModuleInfo,
        at: usize,
        layouts: &[&Layout],
        push: u32,
    ) -> Result<Needs, String> {
        let entry = &module.entry_points[at];
        let used = info.get_entry_point(at);
        let visible = match entry.stage {
            ShaderStage::Vertex => ShaderStages::VERTEX,
            ShaderStage::Fragment => ShaderStages::FRAGMENT,
            ShaderStage::Compute => ShaderStages::COMPUTE,
            other => return Err(format!("{other:?} shaders are not supported")),
        };
        let slot = |binding: &naga::ResourceBinding| {
            layouts
                .get(binding.group as usize)
                .and_then(|l| l.desc.entries.iter().find(|e| e.binding == binding.binding))
        };
        let mut needs = Needs::default();
        // A stage without the feature may name no storage it could write
        // (VUID-RuntimeSpirv-NonWritable-06340, -06341).
        let stores = match entry.stage {
            ShaderStage::Vertex => self.vertex_stores,
            ShaderStage::Fragment => self.fragment_stores,
            _ => true,
        };
        let mut shared = 0u64;
        for (handle, var) in module.global_variables.iter() {
            if used[handle].is_empty() {
                continue;
            }
            let name = var.name.as_deref().unwrap_or("a global");
            let inner = &module.types[var.ty].inner;
            let size = || u64::from(inner.size(module.to_ctx()));
            match var.space {
                AddressSpace::Immediate if size() > u64::from(push) => {
                    return Err(format!(
                        "{name} takes {} push-constant bytes; the pipeline declares {push}",
                        size()
                    ));
                }
                AddressSpace::WorkGroup => {
                    shared = shared.saturating_add(size().next_multiple_of(16));
                }
                _ => {}
            }
            let Some(binding) = &var.binding else {
                continue;
            };
            let place = format!("group {} binding {}", binding.group, binding.binding);
            let Some(slot) = slot(binding) else {
                return Err(format!("{name} is {place}, which no layout has"));
            };
            if !slot.visibility.contains(visible) {
                return Err(format!(
                    "{name} is {place}, which the layout hides from {visible:?}"
                ));
            }
            let (inner, array) = match inner {
                TypeInner::BindingArray { base, .. } => (&module.types[*base].inner, true),
                inner => (inner, false),
            };
            if array != slot.count.is_some() {
                return Err(format!(
                    "{name} is {place}: a binding array in one of shader and layout"
                ));
            }
            if !fits(var.space, inner, slot.ty) {
                return Err(format!(
                    "{name} is {place}, which the layout has as {:?}",
                    slot.ty
                ));
            }
            if matches!(
                var.space,
                AddressSpace::Uniform | AddressSpace::Storage { .. }
            ) {
                needs
                    .min_sizes
                    .push((binding.group, binding.binding, size()));
            }
            let written = match (var.space, inner) {
                (AddressSpace::Storage { access }, _) => access,
                (
                    _,
                    TypeInner::Image {
                        class: ImageClass::Storage { access, .. },
                        ..
                    },
                ) => *access,
                _ => naga::StorageAccess::empty(),
            }
            .contains(naga::StorageAccess::STORE);
            if written && !stores {
                return Err(format!(
                    "{name} is written; this adapter's {:?} shaders write no storage",
                    entry.stage
                ));
            }
        }
        for pair in &used.sampling_set {
            let bound = |handle: naga::Handle<naga::GlobalVariable>| {
                let binding = module.global_variables[handle].binding.as_ref()?;
                Some((slot(binding)?.ty, (binding.group, binding.binding)))
            };
            let (Some((image, image_at)), Some((sampler, sampler_at))) =
                (bound(pair.image), bound(pair.sampler))
            else {
                continue;
            };
            if sampler != BindingType::Sampler(SamplerKind::Filtering) {
                continue;
            }
            match image {
                // The layout does not say which depth format: the group bound does.
                BindingType::SampledTexture {
                    sample: SampleKind::Depth,
                    ..
                } => needs.filtered_depth.push([image_at, sampler_at]),
                BindingType::SampledTexture { sample, .. }
                    if sample != (SampleKind::Float { filterable: true }) =>
                {
                    return Err(format!(
                        "a filtering sampler reads a texture the layout has as {sample:?}"
                    ));
                }
                _ => {}
            }
        }
        if entry.stage == ShaderStage::Compute {
            let size = entry.workgroup_size;
            let most = self.limits.max_compute_work_group_size;
            let total = size.iter().try_fold(1u32, |all, n| all.checked_mul(*n));
            let in_all = self.limits.max_compute_work_group_invocations;
            if size.contains(&0)
                || size.iter().zip(most).any(|(n, most)| *n > most)
                || total.is_none_or(|total| total > in_all)
            {
                return Err(format!(
                    "workgroup size {size:?}; this adapter allows {most:?}, {in_all} in all"
                ));
            }
            let most = self.limits.max_compute_shared_memory_size;
            if shared > u64::from(most) {
                return Err(format!(
                    "{shared} bytes of workgroup memory; this adapter allows {most}"
                ));
            }
        }
        Ok(needs)
    }
}

/// Whether a shader's variable can be what the layout has in its place.
fn fits(space: AddressSpace, inner: &TypeInner, ty: BindingType) -> bool {
    match (inner, ty) {
        (
            TypeInner::Image {
                dim,
                arrayed,
                class,
            },
            BindingType::SampledTexture {
                sample,
                dimension,
                multisampled,
            },
        ) => {
            let wanted = match sample {
                SampleKind::Depth => ImageClass::Depth {
                    multi: multisampled,
                },
                kind => ImageClass::Sampled {
                    kind: match kind {
                        SampleKind::Uint => ScalarKind::Uint,
                        SampleKind::Sint => ScalarKind::Sint,
                        _ => ScalarKind::Float,
                    },
                    multi: multisampled,
                },
            };
            *class == wanted && shaped(*dim, *arrayed, dimension)
        }
        (
            TypeInner::Image {
                dim,
                arrayed,
                class: ImageClass::Storage { format, access },
            },
            BindingType::StorageTexture {
                format: bound,
                access: allowed,
                dimension,
            },
        ) => {
            let (load, store) = (naga::StorageAccess::LOAD, naga::StorageAccess::STORE);
            let access_fits = match allowed {
                StorageAccess::ReadOnly => *access == load,
                StorageAccess::WriteOnly => *access == store,
                // A shader that only writes is served by a binding that also reads.
                StorageAccess::ReadWrite => *access == load | store || *access == store,
            };
            access_fits
                && storage_format(bound) == Some(*format)
                && shaped(*dim, *arrayed, dimension)
        }
        (TypeInner::Sampler { comparison }, BindingType::Sampler(kind)) => {
            *comparison == (kind == SamplerKind::Comparison)
        }
        (TypeInner::Image { .. } | TypeInner::Sampler { .. }, _) => false,
        (_, BindingType::UniformBuffer) => space == AddressSpace::Uniform,
        (_, BindingType::StorageBuffer { read_only }) => match space {
            AddressSpace::Storage { access } => {
                access.contains(naga::StorageAccess::STORE) != read_only
            }
            _ => false,
        },
        _ => false,
    }
}

fn shaped(dim: ImageDimension, arrayed: bool, view: ViewDimension) -> bool {
    match view {
        ViewDimension::D1 => dim == ImageDimension::D1 && !arrayed,
        ViewDimension::D2 => dim == ImageDimension::D2 && !arrayed,
        ViewDimension::D2Array => dim == ImageDimension::D2 && arrayed,
        ViewDimension::Cube => dim == ImageDimension::Cube && !arrayed,
        ViewDimension::CubeArray => dim == ImageDimension::Cube && arrayed,
        ViewDimension::D3 => dim == ImageDimension::D3 && !arrayed,
    }
}
