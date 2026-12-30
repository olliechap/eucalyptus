//! The pipeline cache on Vulkan (RHI-12a): `euc_rhi`'s table and background compile thread
//! (`pipeline_core`) over Vulkan compute and render pipelines (RHI-12b; `raster.rs` has what only
//! those need). The disk cache is RHI-12d's.
//!
//! A pipeline and its shader module are destroyed when the table frees them: once every hold is
//! released, no unsubmitted list has bound it, and the last submit that did has completed.
//! Pipeline layouts are shared by what they hold and live as long as the device.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ash::vk;
use euc_rhi::pipeline_core::{CompileWorker, PipelineCore, Unbound};
use euc_rhi::{
    BindGroupLayout, BytecodeSource, BytecodeTarget, ContentHash, DeviceCaps, GraphicsPipelineDesc,
    PipelineCacheStats, PipelineDesc, PipelineHandle, PipelineKey, PipelineStatus,
    PrimitiveTopology, ShaderStageRef, ShaderStages, ValidationKind, MAX_PUSH_CONSTANT_BYTES,
};

use crate::binding::{Counts, Layout, MAX_GROUPS};
use crate::caps::Supported;
use crate::device::{Device, Shared};
use crate::labels::Names;
use crate::log::ValidationLog;
use crate::raster::{self, Raster};
use crate::shader::{Module, Needs, Stage, Translator};

/// A pipeline ready to bind. Dropped, it is destroyed: the table drops it only once nothing uses
/// it, and a list that binds it holds a note in the table, not this.
pub(crate) struct Compiled {
    device: Arc<ash::Device>,
    pub raw: vk::Pipeline,
    /// Lives as long as the device.
    pub layout: vk::PipelineLayout,
    pub groups: Vec<BindGroupLayout>,
    /// Push-constant bytes.
    pub push: u32,
    /// The stages its push constants go to.
    pub push_stages: vk::ShaderStageFlags,
    /// What it asks of the groups bound for it.
    pub needs: Needs,
    /// What a render pipeline asks of the pass; `None` for a compute one.
    pub raster: Option<Raster>,
}

impl Drop for Compiled {
    fn drop(&mut self) {
        // SAFETY: the table freed it, or the device goes, idle or lost: no submit uses it
        // (VUID-vkDestroyPipeline-pipeline-00765), and `Shared` drops every one before the device.
        unsafe { self.device.destroy_pipeline(self.raw, None) };
    }
}

/// What a compile needs, gathered on the calling thread. It holds no handle to the cache.
struct Job {
    handle: PipelineHandle,
    label: String,
    program: Program,
    groups: Vec<BindGroupLayout>,
    layouts: Vec<Arc<Layout>>,
    push: u32,
}

/// An entry point and the WGSL it is in.
struct Source {
    shader: ShaderStageRef,
    text: Arc<[u8]>,
}

enum Program {
    Compute(Source),
    Render {
        desc: Box<GraphicsPipelineDesc>,
        vertex: Source,
        fragment: Option<Source>,
    },
}

impl Program {
    /// The stages push constants go to.
    fn push_stages(&self) -> vk::ShaderStageFlags {
        match self {
            Program::Compute(_) => vk::ShaderStageFlags::COMPUTE,
            Program::Render { .. } => vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
        }
    }
}

/// A pipeline layout's groups, push-constant bytes and the stages those go to.
type LayoutKey = (Vec<BindGroupLayout>, u32, vk::ShaderStageFlags);

struct Inner {
    device: Arc<ash::Device>,
    errors: Arc<ValidationLog>,
    translator: Translator,
    limits: vk::PhysicalDeviceLimits,
    supported: Supported,
    names: Names,
    bindless: u32,
    core: PipelineCore<Arc<Module>, Arc<Compiled>>,
    layouts: Mutex<Vec<(LayoutKey, vk::PipelineLayout)>>,
}

/// The device's pipelines and their compile thread, which holds only a `Weak` of the table.
pub(crate) struct Pipelines {
    inner: Arc<Inner>,
    worker: CompileWorker<Job>,
}

impl Pipelines {
    pub(crate) fn new(
        device: &ash::Device,
        limits: &vk::PhysicalDeviceLimits,
        caps: &DeviceCaps,
        supported: &Supported,
        names: Names,
        errors: Arc<ValidationLog>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                device: Arc::new(device.clone()),
                errors,
                translator: Translator::new(caps, supported, limits),
                limits: *limits,
                supported: *supported,
                names,
                bindless: caps.max_bindless_resources,
                core: PipelineCore::default(),
                layouts: Mutex::default(),
            }),
            worker: CompileWorker::default(),
        }
    }

    pub(crate) fn entries(&self) -> u32 {
        self.inner.core.stats().entries
    }

    /// Frees released pipelines nothing uses any more.
    pub(crate) fn collect(&self, completed: u64) -> usize {
        self.inner.core.collect(completed).pipelines
    }

    pub(crate) fn bind(
        &self,
        pipeline: PipelineHandle,
        list: u64,
        noted: &mut Vec<PipelineHandle>,
    ) -> Result<Arc<Compiled>, (Unbound, Option<String>)> {
        let core = &self.inner.core;
        core.bind(pipeline, list, noted)
            .map(|(compiled, _)| compiled)
            .map_err(|why| (why, core.label(pipeline)))
    }

    /// A list that noted `pipelines` was submitted as `serial`, or dropped.
    pub(crate) fn settle(&self, pipelines: &[PipelineHandle], serial: Option<u64>) {
        if !pipelines.is_empty() {
            self.inner.core.settle(pipelines, serial);
        }
    }

    /// Stops and joins the compile thread.
    pub(crate) fn shutdown(&self) {
        self.worker.shutdown();
    }

    /// # Safety
    /// The device is idle or lost, nothing records or compiles, and [`Self::shutdown`] ran.
    pub(crate) unsafe fn destroy_all(&self) {
        drop(self.inner.core.clear());
        let mut layouts = lock(&self.inner.layouts);
        for (_, layout) in layouts.drain(..) {
            // SAFETY: the caller's contract; no command buffer that used it is recorded into again
            // (VUID-vkDestroyPipelineLayout-pipelineLayout-02004).
            unsafe { self.inner.device.destroy_pipeline_layout(layout, None) };
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Creates and keeps pipelines by their description, with the calls of `euc_rhi`'s cache:
/// [`Device::pipeline_cache`] gives the device's one. Each `get_or_create*` takes one hold on its
/// pipeline and [`Self::release`] gives one back.
#[derive(Clone)]
pub struct PipelineCache {
    shared: Arc<Shared>,
}

impl Device {
    /// The device's pipeline cache.
    pub fn pipeline_cache(&self) -> PipelineCache {
        PipelineCache {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl PipelineCache {
    fn pipelines(&self) -> &Pipelines {
        &self.shared.pipelines
    }

    fn core(&self) -> &PipelineCore<Arc<Module>, Arc<Compiled>> {
        &self.pipelines().inner.core
    }

    /// Returns at once. A new pipeline is `Pending` and compiles on the cache's background thread.
    pub fn get_or_create(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (handle, job) = self.lookup_or_insert(desc, bytecode);
        if let Some(job) = job {
            let weak = Arc::downgrade(&self.pipelines().inner);
            let sent = self.pipelines().worker.send(Box::new(job), move |job| {
                let Some(inner) = weak.upgrade() else {
                    return false;
                };
                inner.compile(&job, false);
                true
            });
            if let Err(job) = sent {
                // No worker thread: compile here rather than leave the pipeline pending.
                self.pipelines().inner.compile(&job, false);
            }
        }
        handle
    }

    /// Like [`Self::get_or_create`] but compiles in the caller, or waits for the thread that is
    /// compiling it. The result is `Ready` or `Failed`.
    pub fn get_or_create_blocking(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> PipelineHandle {
        let (handle, job) = self.lookup_or_insert(desc, bytecode);
        match job {
            Some(job) => self.pipelines().inner.compile(&job, true),
            None => {
                self.wait(handle, Duration::from_secs(120));
            }
        }
        handle
    }

    /// Gives back one hold. With the last one the pipeline is released: binding it is an error,
    /// and it is freed once no unsubmitted list has bound it and the GPU has finished the last
    /// submit that did. A stale handle, or one with no holds left, logs one `InvalidHandle`.
    pub fn release(&self, handle: PipelineHandle) {
        if !self.core().release(handle) {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("release on stale pipeline handle {handle:?}"),
            );
        }
    }

    /// Waits until the pipeline leaves `Pending` or `timeout` passes.
    pub fn wait(&self, handle: PipelineHandle, timeout: Duration) -> PipelineStatus {
        self.core().wait(handle, timeout)
    }

    /// A released or stale handle is `Failed`.
    pub fn status(&self, handle: PipelineHandle) -> PipelineStatus {
        self.core().status(handle)
    }

    /// Whether `handle`'s last hold was given back.
    pub fn released(&self, handle: PipelineHandle) -> bool {
        self.core().released(handle)
    }

    /// Why a pipeline failed; for a released one, that it was released.
    pub fn error(&self, handle: PipelineHandle) -> Option<String> {
        self.core().error(handle)
    }

    /// The key, until the pipeline is freed.
    pub fn key(&self, handle: PipelineHandle) -> Option<PipelineKey> {
        self.core().key(handle)
    }

    /// The label, until the pipeline is freed.
    pub fn label(&self, handle: PipelineHandle) -> Option<String> {
        self.core().label(handle)
    }

    /// Compiles every description, waiting for all of them. Returns how many are ready. Each
    /// takes a hold.
    pub fn prewarm(&self, descs: &[PipelineDesc], bytecode: &dyn BytecodeSource) -> usize {
        descs
            .iter()
            .map(|desc| self.get_or_create_blocking(desc, bytecode))
            .filter(|handle| self.status(*handle) == PipelineStatus::Ready)
            .count()
    }

    pub fn stats(&self) -> PipelineCacheStats {
        self.core().stats()
    }

    fn lookup_or_insert(
        &self,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> (PipelineHandle, Option<Job>) {
        self.core().lookup_or_insert(
            desc,
            |_| {},
            |handle| {
                self.gather(handle, desc, bytecode)
                    .inspect_err(|message| self.pipelines().inner.failed(desc.label(), message))
            },
        )
    }

    fn gather(
        &self,
        handle: PipelineHandle,
        desc: &PipelineDesc,
        bytecode: &dyn BytecodeSource,
    ) -> Result<Job, String> {
        if self.shared.timeline.is_lost() {
            return Err("the device was lost".into());
        }
        let push = desc.push_constant_bytes();
        if push > MAX_PUSH_CONSTANT_BYTES || !push.is_multiple_of(4) {
            return Err(format!(
                "{push} push-constant bytes (at most 128, a multiple of 4)"
            ));
        }
        let source = |shader: &ShaderStageRef| {
            let hash = shader.bytecode;
            let text = bytecode
                .bytecode(hash, BytecodeTarget::Wgsl)
                .ok_or_else(|| format!("no WGSL for shader {:016x}", hash.0))?;
            Ok::<_, String>(Source {
                shader: shader.clone(),
                text,
            })
        };
        let program = match desc {
            PipelineDesc::Compute(desc) => Program::Compute(source(&desc.shader)?),
            PipelineDesc::Graphics(desc) => Program::Render {
                vertex: source(&desc.vertex)?,
                fragment: desc.fragment.as_ref().map(source).transpose()?,
                desc: Box::new(desc.clone()),
            },
        };
        let groups = desc.layouts().to_vec();
        let layouts = groups
            .iter()
            .map(|layout| {
                self.shared
                    .bindings
                    .layout(*layout)
                    .ok_or_else(|| format!("bind group layout {layout:?} does not exist"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Job {
            handle,
            label: desc.label().to_owned(),
            program,
            groups,
            layouts,
            push,
        })
    }
}

impl Inner {
    fn failed(&self, label: &str, message: &str) {
        self.errors.report(
            ValidationKind::Backend,
            format!("pipeline {label}: {message}"),
        );
    }

    fn compile(&self, job: &Job, blocking: bool) {
        let started = Instant::now();
        let result = self.build(job).map(Arc::new);
        self.core.count_compile(blocking, started.elapsed());
        if let Err(message) = &result {
            self.failed(&job.label, message);
        }
        self.core.finish(job.handle, result);
    }

    /// The parsed module for `hash`, kept while a live pipeline uses it.
    fn module(&self, hash: ContentHash, source: &[u8]) -> Result<Arc<Module>, String> {
        if let Some(module) = self.core.module(hash) {
            return Ok(module);
        }
        let text = std::str::from_utf8(source)
            .map_err(|_| format!("shader {:016x} is not UTF-8 WGSL", hash.0))?;
        let module = Arc::new(self.translator.parse(text)?);
        self.core.keep_module(hash, &module);
        Ok(module)
    }

    /// `source`'s entry point as SPIR-V for `job`'s layouts, and as a module.
    fn stage(
        &self,
        job: &Job,
        source: &Source,
        stage: naga::ShaderStage,
        points: bool,
    ) -> Result<(ShaderModule<'_>, Stage), String> {
        let module = self.module(source.shader.bytecode, &source.text)?;
        let layouts: Vec<&Layout> = job.layouts.iter().map(Arc::as_ref).collect();
        let entry = &source.shader.entry;
        let made = self
            .translator
            .translate(&module, stage, entry, &layouts, job.push, points)?;
        // An entry point's name is a WGSL identifier, so holds no NUL.
        let entry = std::ffi::CString::new(entry.as_str())
            .map_err(|_| "a NUL in the entry point's name".to_string())?;
        let code = vk::ShaderModuleCreateInfo::default().code(&made.words);
        // SAFETY: the words are SPIR-V 1.6 that naga wrote from a module it validated, naming only
        // capabilities the device turned on (`Translator`; VUID-VkShaderModuleCreateInfo-pCode-08736
        // to -08742).
        let raw = unsafe { self.device.create_shader_module(&code, None) }
            .map_err(|err| format!("vkCreateShaderModule: {err}"))?;
        let device = &self.device;
        Ok((ShaderModule { device, raw, entry }, made))
    }

    fn build(&self, job: &Job) -> Result<Compiled, String> {
        use naga::ShaderStage as S;
        let (raw, layout, needs, raster) = match &job.program {
            Program::Compute(source) => {
                let (module, stage) = self.stage(job, source, S::Compute, false)?;
                let layout = self.layout(job)?;
                let info = vk::ComputePipelineCreateInfo::default()
                    .stage(module.info(vk::ShaderStageFlags::COMPUTE))
                    .layout(layout);
                // SAFETY: the module has the entry point for compute (`translate` found it;
                // VUID-VkPipelineShaderStageCreateInfo-pName-00707); the layout has every resource
                // and push-constant byte it uses, of the right type and for this stage
                // (`Translator::check`; VUID-VkComputePipelineCreateInfo-layout-07987, -07988,
                // -07990, -07991); its workgroup is within the limits.
                let made = unsafe {
                    self.device
                        .create_compute_pipelines(vk::PipelineCache::null(), &[info], None)
                };
                match made {
                    Ok(pipelines) => (pipelines[0], layout, stage.needs, None),
                    // A failed call leaves null in the place of its only pipeline.
                    Err((_, err)) => return Err(format!("vkCreateComputePipelines: {err}")),
                }
            }
            Program::Render {
                desc,
                vertex,
                fragment,
            } => {
                let points = desc.raster.topology == PrimitiveTopology::PointList;
                let (vertex, vertex_stage) = self.stage(job, vertex, S::Vertex, points)?;
                let fragment = fragment
                    .as_ref()
                    .map(|source| self.stage(job, source, S::Fragment, false))
                    .transpose()?;
                let raster = raster::check(
                    desc,
                    &self.limits,
                    &self.supported,
                    &vertex_stage.interface,
                    fragment.as_ref().map(|(_, stage)| &stage.interface),
                )?;
                let layout = self.layout(job)?;
                let mut stages = vec![vertex.info(vk::ShaderStageFlags::VERTEX)];
                let mut needs = vertex_stage.needs;
                if let Some((module, stage)) = &fragment {
                    stages.push(module.info(vk::ShaderStageFlags::FRAGMENT));
                    needs.min_sizes.extend(&stage.needs.min_sizes);
                    needs.filtered_depth.extend(&stage.needs.filtered_depth);
                }
                // SAFETY: the modules hold the entry points of the description's shaders, checked
                // against the layout, which lives as long as the device; `raster` was just made.
                let raw = unsafe {
                    raster::create(
                        &self.device,
                        desc,
                        &raster,
                        layout,
                        &stages,
                        self.supported.depth24_stencil8,
                    )
                }?;
                (raw, layout, needs, Some(raster))
            }
        };
        self.names.set(raw, &job.label);
        Ok(Compiled {
            device: Arc::clone(&self.device),
            raw,
            layout,
            groups: job.groups.clone(),
            push: job.push,
            push_stages: job.program.push_stages(),
            needs,
            raster,
        })
    }

    /// The pipeline layout of `job`'s groups and push constants.
    fn layout(&self, job: &Job) -> Result<vk::PipelineLayout, String> {
        let stages = job.program.push_stages();
        let key = (job.groups.clone(), job.push, stages);
        let mut layouts = lock(&self.layouts);
        if let Some((_, layout)) = layouts.iter().find(|(k, _)| *k == key) {
            return Ok(*layout);
        }
        if let Some(problem) = layout_problem(&self.limits, self.bindless, &job.layouts) {
            return Err(problem);
        }
        let sets: Vec<vk::DescriptorSetLayout> = job.layouts.iter().map(|l| l.raw).collect();
        let range = [vk::PushConstantRange::default()
            .stage_flags(stages)
            .size(job.push)];
        let mut info = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets);
        if job.push > 0 {
            info = info.push_constant_ranges(&range);
        }
        // SAFETY: the set layouts live as long as the device; their number and what each stage sees
        // are within the limits (`layout_problem`; VUID-VkPipelineLayoutCreateInfo-setLayoutCount-
        // 00286, -descriptorType-03016 to -03033); the range is a multiple of 4 and at most the 128
        // bytes every adapter has (VUID-VkPushConstantRange-size-00297, -00298).
        let layout = unsafe { self.device.create_pipeline_layout(&info, None) }
            .map_err(|err| format!("vkCreatePipelineLayout: {err}"))?;
        layouts.push((key, layout));
        Ok(layout)
    }
}

/// A shader module, alive while pipelines are made with it.
struct ShaderModule<'a> {
    device: &'a ash::Device,
    raw: vk::ShaderModule,
    entry: std::ffi::CString,
}

impl ShaderModule<'_> {
    fn info(&self, stage: vk::ShaderStageFlags) -> vk::PipelineShaderStageCreateInfo<'_> {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(self.raw)
            .name(&self.entry)
    }
}

impl Drop for ShaderModule<'_> {
    fn drop(&mut self) {
        // SAFETY: a module may go once the pipelines made with it are
        // (VUID-vkDestroyShaderModule-shaderModule-01092).
        unsafe { self.device.destroy_shader_module(self.raw, None) };
    }
}

/// The place of sampled textures, the one type arrays are made of, in a layout's counts.
const SAMPLED: usize = 2;

/// What in `layouts` together passes the adapter's limits.
fn layout_problem(
    limits: &vk::PhysicalDeviceLimits,
    bindless: u32,
    layouts: &[Arc<Layout>],
) -> Option<String> {
    let most = (limits.max_bound_descriptor_sets as usize).min(MAX_GROUPS);
    if layouts.len() > most {
        return Some(format!(
            "{} bind group layouts; this adapter allows {most}",
            layouts.len()
        ));
    }
    let per_stage: Counts = [
        limits.max_per_stage_descriptor_uniform_buffers,
        limits.max_per_stage_descriptor_storage_buffers,
        limits.max_per_stage_descriptor_sampled_images,
        limits.max_per_stage_descriptor_storage_images,
        limits.max_per_stage_descriptor_samplers,
    ];
    let in_all: Counts = [
        limits.max_descriptor_set_uniform_buffers,
        limits.max_descriptor_set_storage_buffers,
        limits.max_descriptor_set_sampled_images,
        limits.max_descriptor_set_storage_images,
        limits.max_descriptor_set_samplers,
    ];
    let names = [
        "uniform buffers",
        "storage buffers",
        "sampled textures",
        "storage textures",
        "samplers",
    ];
    let stages = [
        ShaderStages::VERTEX,
        ShaderStages::FRAGMENT,
        ShaderStages::COMPUTE,
    ];
    // A layout with update-after-bind arrays has limits of its own for the arrays' type (below); its
    // other bindings count with everyone's.
    let counted = |at: usize| {
        let apart = move |l: &&Arc<Layout>| !(at == SAMPLED && l.update_after_bind);
        layouts.iter().filter(apart)
    };
    let sum = |counts: &mut dyn Iterator<Item = u32>| counts.fold(0u32, u32::saturating_add);
    for stage in stages {
        let seen = |at: usize| sum(&mut counted(at).map(|l| l.count(stage, at)));
        for (at, name) in names.iter().enumerate() {
            if seen(at) > per_stage[at] {
                return Some(format!(
                    "{} {name} in {stage:?}; this adapter allows {}",
                    seen(at),
                    per_stage[at]
                ));
            }
        }
        let all = sum(&mut (0..names.len()).map(seen));
        if all > limits.max_per_stage_resources {
            return Some(format!(
                "{all} bindings in {stage:?}; this adapter allows {}",
                limits.max_per_stage_resources
            ));
        }
        let sampled = sum(&mut layouts.iter().map(|l| l.count(stage, SAMPLED)));
        if sampled > per_stage[SAMPLED].max(bindless) {
            return Some(format!(
                "{sampled} sampled textures in {stage:?}; this adapter allows {bindless}"
            ));
        }
    }
    (0..names.len()).find_map(|at| {
        let all = sum(&mut counted(at).map(|l| l.total(at)));
        (all > in_all[at]).then(|| {
            format!(
                "{all} {}; this adapter allows {} in a pipeline",
                names[at], in_all[at]
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType};

    use super::*;
    use crate::binding::type_index;

    fn made(entries: Vec<BindGroupLayoutEntry>, update_after_bind: bool) -> Arc<Layout> {
        let mut counts = Counts::default();
        for entry in &entries {
            counts[type_index(entry.ty)] += entry.count.unwrap_or(1);
        }
        Arc::new(Layout {
            desc: BindGroupLayoutDesc::new("made", entries),
            raw: vk::DescriptorSetLayout::null(),
            counts,
            update_after_bind,
        })
    }

    #[test]
    fn what_stands_beside_a_binding_array_counts_against_the_limits() {
        let wide = 1 << 20;
        let limits = vk::PhysicalDeviceLimits {
            max_bound_descriptor_sets: 4,
            max_per_stage_descriptor_uniform_buffers: 2,
            max_per_stage_descriptor_storage_buffers: wide,
            max_per_stage_descriptor_sampled_images: 16,
            max_per_stage_descriptor_storage_images: wide,
            max_per_stage_descriptor_samplers: wide,
            max_per_stage_resources: 20,
            max_descriptor_set_uniform_buffers: 3,
            max_descriptor_set_storage_buffers: wide,
            max_descriptor_set_sampled_images: 16,
            max_descriptor_set_storage_images: wide,
            max_descriptor_set_samplers: wide,
            ..vk::PhysicalDeviceLimits::default()
        };
        let layout = |stages: &[ShaderStages]| {
            let mut array =
                BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::TEXTURE_2D);
            array.count = Some(500);
            let buffers = stages.iter().zip(1..).map(|(stage, at)| {
                BindGroupLayoutEntry::new(at, *stage, BindingType::UniformBuffer)
            });
            made(std::iter::once(array).chain(buffers).collect(), true)
        };
        let problem = |layouts: &[Arc<Layout>]| layout_problem(&limits, 1000, layouts);
        let (compute, vertex) = (ShaderStages::COMPUTE, ShaderStages::VERTEX);
        assert_eq!(problem(&[layout(&[compute; 2])]), None);
        let one_stage = problem(&[layout(&[compute; 3])]).unwrap();
        assert!(one_stage.contains("3 uniform buffers in"), "{one_stage}");
        let across = problem(&[layout(&[compute; 2]), layout(&[vertex; 2])]).unwrap();
        assert!(across.contains("4 uniform buffers; "), "{across}");
        let arrays = problem(&[layout(&[]), layout(&[]), layout(&[])]).unwrap();
        assert!(arrays.contains("1500 sampled textures"), "{arrays}");
    }
}
