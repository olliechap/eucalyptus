//! Compute passes on Vulkan (RHI-12a), with `euc_rhi`'s calls, messages and counts.
//!
//! Vulkan has no compute pass: a pass here is what the encoder has bound. Descriptor sets are bound
//! when a dispatch needs them, so changing pipelines rebinds only what the new layout disturbs. A
//! dispatch is checked as `wgpu` checks it (every group there and made with the pipeline's layout,
//! buffer ranges large enough, nothing both written and used otherwise), then its barriers are
//! recorded (`before_uses`), so nothing invalid reaches the driver.

use std::sync::Arc;

use ash::vk;
use euc_rhi::pipeline_core::Unbound;
use euc_rhi::{
    AccessScope, AliasEvent, BindGroup, BindGroupDesc, Buffer, BufferUsage, ComputePassDesc,
    PipelineHandle, RhiError, ValidationKind, MAX_PUSH_CONSTANT_BYTES,
};

use crate::barriers::{Span, Use};
use crate::binding::{Group, MAX_GROUPS};
use crate::command::CommandEncoder;
use crate::pipeline::Compiled;

/// The pipeline commands use.
#[derive(Default)]
enum Bound {
    /// None was set in this pass.
    #[default]
    None,
    /// The one set, or a group set after it, cannot be used: commands are skipped.
    Skip,
    Ready(Arc<Compiled>),
}

/// What an encoder has bound in its open pass.
#[derive(Default)]
pub(crate) struct PassState {
    open: bool,
    bound: Bound,
    groups: [Option<Arc<Group>>; MAX_GROUPS],
    /// Groups, by bit, whose sets the next dispatch must bind.
    dirty: u32,
    /// The pipeline and layout the command buffer has; they outlive a pass.
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    /// This pass set a pipeline, so the push constants are its own.
    begun: bool,
}

impl CommandEncoder {
    pub(crate) fn in_pass(&self) -> bool {
        self.pass.open
    }

    /// Whether no pass is open, as `what` needs; else it is reported.
    pub(crate) fn require_no_pass(&mut self, what: &str) -> bool {
        if self.pass.open {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} inside a pass; end the pass first"),
            );
        }
        !self.pass.open
    }

    /// Ends a pass left open at `finish`, with an error.
    pub(crate) fn close_pass(&mut self) {
        if self.pass.open {
            self.report(
                ValidationKind::EncoderState,
                "finish with a pass still open".into(),
            );
            self.pass.open = false;
        }
    }

    /// Starts a compute pass. Dispatches go into it until [`Self::end_compute_pass`].
    pub fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        if !self.require_no_pass("begin_compute_pass") {
            return;
        }
        if !self
            .stages()
            .contains(vk::PipelineStageFlags2::COMPUTE_SHADER)
        {
            let queue = self.queue();
            self.report(
                ValidationKind::EncoderState,
                format!("compute pass {} on the {queue:?} queue", desc.label),
            );
            return;
        }
        // No timestamp pool exists before RHI-12c, so one named here is not this device's.
        if desc.timestamps.is_some_and(|t| t.begin.or(t.end).is_some()) {
            self.report(
                ValidationKind::InvalidHandle,
                "timestamp pool was destroyed".into(),
            );
        }
        self.pass = PassState {
            open: true,
            pipeline: self.pass.pipeline,
            layout: self.pass.layout,
            ..PassState::default()
        };
        self.stats.compute_passes += 1;
    }

    pub fn end_compute_pass(&mut self) {
        if !std::mem::take(&mut self.pass.open) {
            self.report(
                ValidationKind::EncoderState,
                "end_compute_pass without a compute pass".into(),
            );
        }
        self.pass.bound = Bound::None;
        self.pass.groups = Default::default();
    }

    /// Binds a pipeline. A pending pipeline skips the following dispatches; a failed one also logs
    /// an error.
    pub fn set_pipeline(&mut self, pipeline: PipelineHandle) {
        if !self.pass.open {
            self.report(
                ValidationKind::EncoderState,
                "set_pipeline outside a pass".into(),
            );
            return;
        }
        let bound = self
            .device
            .shared
            .pipelines
            .bind(pipeline, self.list, &mut self.pipelines);
        self.pass.bound = Bound::Skip;
        match bound {
            Ok(compiled) => {
                if let Some(cmd) = self.cmd() {
                    self.use_pipeline(cmd, &compiled);
                }
                self.pass.bound = Bound::Ready(compiled);
            }
            Err((Unbound::Pending, _)) => {}
            Err((Unbound::Released, _)) => self.report(
                ValidationKind::InvalidHandle,
                format!("set_pipeline on released pipeline {pipeline:?}"),
            ),
            Err((Unbound::Failed, label)) => {
                let label = label.unwrap_or_else(|| format!("{pipeline:?}"));
                self.report(
                    ValidationKind::PipelineNotReady,
                    format!("pipeline {label} failed to compile and was bound"),
                );
            }
        }
    }

    fn cmd(&self) -> Option<vk::CommandBuffer> {
        self.entry.as_ref().map(|entry| entry.buffer)
    }

    fn use_pipeline(&mut self, cmd: vk::CommandBuffer, compiled: &Compiled) {
        let raw = &self.device.shared.raw;
        if self.pass.pipeline != compiled.raw {
            // SAFETY: the buffer is recording on a queue with compute (`begin_compute_pass`;
            // VUID-vkCmdBindPipeline-pipelineBindPoint-00777), and the pipeline is a compute one
            // (-00779), kept until this list's submit completes by its note in the cache.
            unsafe {
                raw.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, compiled.raw);
            }
            self.pass.pipeline = compiled.raw;
        }
        let kept = std::mem::replace(&mut self.pass.begun, true);
        if self.pass.layout != compiled.layout {
            self.pass.layout = compiled.layout;
            self.pass.dirty = u32::MAX;
        } else if kept {
            return;
        }
        // Push constants read as zero until the pass sets them for this layout, as on `wgpu`.
        if compiled.push > 0 {
            let zeros = [0u8; MAX_PUSH_CONSTANT_BYTES as usize];
            self.push(cmd, compiled, &zeros[..compiled.push as usize]);
        }
    }

    /// Sets the first bytes of the pipeline's push constants.
    fn push(&self, cmd: vk::CommandBuffer, compiled: &Compiled, data: &[u8]) {
        // SAFETY: the buffer is recording; `data` is a non-empty multiple of 4 bytes within the
        // layout's one range, which is compute's (VUID-vkCmdPushConstants-offset-01795, -01796,
        // -size-00369, -size-arraylength).
        unsafe {
            self.device.shared.raw.cmd_push_constants(
                cmd,
                compiled.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                data,
            )
        };
    }

    pub fn push_constants(&mut self, data: &[u8]) {
        let Bound::Ready(compiled) = &self.pass.bound else {
            return;
        };
        let compiled = Arc::clone(compiled);
        if data.len() > compiled.push as usize || !data.len().is_multiple_of(4) {
            self.report(
                ValidationKind::PushConstants,
                format!(
                    "{} push-constant bytes; the pipeline declares {} (max 128, multiple of 4)",
                    data.len(),
                    compiled.push
                ),
            );
            return;
        }
        if let Some(cmd) = self.cmd()
            && !data.is_empty()
        {
            self.push(cmd, &compiled, data);
        }
    }

    pub fn set_bind_group(&mut self, index: u32, group: BindGroup) {
        let Some(found) = self.device.shared.bindings.group(group) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("bind group {group:?} was destroyed"),
            );
            self.pass.bound = Bound::Skip;
            return;
        };
        self.set_group(index, found);
    }

    /// Creates a bind group for this pass only and binds it; nothing needs destroying afterwards.
    pub fn bind_transient(&mut self, index: u32, desc: &BindGroupDesc) {
        let device = self.device.clone();
        let Some(entry) = &mut self.entry else {
            // The device was lost, or gave no command buffer (the log says so).
            self.pass.bound = Bound::Skip;
            return;
        };
        match device.list_group(desc, &mut entry.sets) {
            Ok(group) => self.set_group(index, Arc::new(group)),
            Err(err) => {
                self.pass.bound = Bound::Skip;
                self.stats.refused += 1;
                let kind = match err {
                    RhiError::InvalidHandle(_) => ValidationKind::InvalidHandle,
                    _ => ValidationKind::Backend,
                };
                self.report(kind, format!("transient bind group {}: {err}", desc.label));
            }
        }
    }

    fn set_group(&mut self, index: u32, group: Arc<Group>) {
        if !self.pass.open {
            self.report(
                ValidationKind::EncoderState,
                "set_bind_group outside a pass".into(),
            );
            return;
        }
        if index as usize >= MAX_GROUPS {
            self.report(
                ValidationKind::EncoderState,
                format!("set_bind_group at {index}; a pass has {MAX_GROUPS} groups"),
            );
            return;
        }
        if !self.keep_group(&group) {
            self.pass.groups[index as usize] = None;
            self.pass.bound = Bound::Skip;
            return;
        }
        self.pass.dirty |= 1 << index;
        self.pass.groups[index as usize] = Some(group);
    }

    /// Keeps the group, and what it names, until the list's submit completes. `false`, with an
    /// error, when one of its resources was destroyed: its descriptor may name nothing.
    fn keep_group(&mut self, group: &Arc<Group>) -> bool {
        if self.groups.iter().any(|kept| Arc::ptr_eq(kept, group)) {
            return true;
        }
        for range in &group.buffers {
            if !self.keep(range.buffer.into()) {
                self.lost_resource(group, format!("{:?}", range.buffer));
                return false;
            }
        }
        if !group.textures.is_empty() && !self.may_use_textures("set_bind_group") {
            return false;
        }
        for area in &group.textures {
            if !self.keep(area.texture.into()) {
                self.lost_resource(group, format!("{:?}", area.texture));
                return false;
            }
        }
        self.groups.push(Arc::clone(group));
        true
    }

    fn lost_resource(&mut self, group: &Group, what: String) {
        self.report(
            ValidationKind::InvalidHandle,
            format!(
                "bind group {} names {what}, which was destroyed",
                group.label
            ),
        );
    }

    // ---------- Dispatches ----------

    /// The pipeline a dispatch uses, or `None`, counted or reported as `euc_rhi` does.
    fn dispatching(&mut self, what: &str) -> Option<Arc<Compiled>> {
        let problem = match &self.pass.bound {
            _ if !self.pass.open => format!("{what} outside a compute pass"),
            Bound::Ready(compiled) => return Some(Arc::clone(compiled)),
            Bound::None => format!("{what} without a pipeline"),
            Bound::Skip => {
                self.stats.skipped += 1;
                return None;
            }
        };
        self.report(ValidationKind::EncoderState, problem);
        None
    }

    pub fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        if x == 0 || y == 0 || z == 0 {
            return;
        }
        let Some(compiled) = self.dispatching("dispatch") else {
            return;
        };
        let most = self.device.shared.limits.max_compute_work_group_count;
        if [x, y, z].iter().zip(most).any(|(n, most)| *n > most) {
            self.report(
                ValidationKind::EncoderState,
                format!("dispatch of {x} x {y} x {z} groups; this adapter allows {most:?}"),
            );
            return;
        }
        let Some(cmd) = self.ready("dispatch", &compiled, None) else {
            return;
        };
        // SAFETY: the buffer is recording on a queue with compute, outside rendering; the pipeline
        // is bound, with every set it uses, made with its layout's (`ready`;
        // VUID-vkCmdDispatch-None-08600, -None-08606), its push constants set
        // (`use_pipeline`; -maintenance4-08602), and each descriptor valid and live; the counts are
        // within the limits (-groupCountX-00386, -groupCountY-00387, -groupCountZ-00388).
        unsafe { self.device.shared.raw.cmd_dispatch(cmd, x, y, z) };
    }

    /// A dispatch whose group counts (three `u32`) come from `args`. A count over the adapter's
    /// limit is the caller's error, which nothing checks.
    pub fn dispatch_indirect(&mut self, args: Buffer, offset: u64) {
        // Kept first, so that no other thread's destroy comes between the look-up and the hold.
        let kept = self.keep(args.into());
        let Some(info) = self.device.bound_buffer(args).ok().filter(|_| kept) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("indirect buffer {args:?} was destroyed"),
            );
            return;
        };
        let problem = if !info.usage.contains(BufferUsage::INDIRECT) {
            Some(format!(
                "{} is used for indirect arguments without INDIRECT",
                info.label
            ))
        } else if !offset.is_multiple_of(4)
            || offset.checked_add(12).is_none_or(|end| end > info.size)
        {
            Some(format!(
                "dispatch_indirect reads 12 bytes at {offset} of {} ({} bytes), at a multiple of 4",
                info.label, info.size
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, problem);
            return;
        }
        let Some(compiled) = self.dispatching("dispatch_indirect") else {
            return;
        };
        let Some(cmd) = self.ready(
            "dispatch_indirect",
            &compiled,
            Some((args, info.raw, offset)),
        ) else {
            return;
        };
        // SAFETY: as in `dispatch`; the buffer is live, kept by this list, has the indirect usage
        // (VUID-vkCmdDispatchIndirect-buffer-02709), and holds the 12 bytes at an offset that is a
        // multiple of 4 (-offset-02710, -offset-00407).
        unsafe {
            self.device
                .shared
                .raw
                .cmd_dispatch_indirect(cmd, info.raw, offset)
        };
    }

    /// Checks what a dispatch binds, then binds its sets and records its barriers.
    fn ready(
        &mut self,
        what: &str,
        compiled: &Compiled,
        args: Option<(Buffer, vk::Buffer, u64)>,
    ) -> Option<vk::CommandBuffer> {
        let mut groups = Vec::with_capacity(compiled.groups.len());
        for (index, layout) in compiled.groups.iter().enumerate() {
            let problem = match &self.pass.groups[index] {
                Some(group) if group.layout == *layout => {
                    groups.push((index, Arc::clone(group)));
                    continue;
                }
                Some(group) => format!(
                    "{what}: bind group {} at {index} has another layout than the pipeline",
                    group.label
                ),
                // Nothing reads a group with no bindings.
                None if (self.device.shared.bindings.layout(*layout))
                    .is_some_and(|l| l.desc.entries.is_empty()) =>
                {
                    continue;
                }
                None => format!("{what}: the pipeline needs a bind group at {index}"),
            };
            self.report(ValidationKind::EncoderState, problem);
            return None;
        }
        if let Some(problem) = too_small(compiled, &groups).or_else(|| clash(&groups, args)) {
            self.report(ValidationKind::EncoderState, format!("{what}: {problem}"));
            return None;
        }
        self.stats.dispatches += 1;
        let mut uses = Vec::new();
        if let Some((args, buffer, offset)) = args {
            self.note(AliasEvent::Use(args.into()));
            uses.push(Use::Buffer {
                buffer,
                span: Span::bytes(offset, 12),
                access: AccessScope::INDIRECT,
            });
        }
        for (_, group) in &groups {
            for range in &group.buffers {
                self.note(AliasEvent::Use(range.buffer.into()));
                uses.push(Use::Buffer {
                    buffer: range.raw,
                    span: Span::bytes(range.offset, range.size),
                    access: range.access,
                });
            }
            for part in &group.textures {
                self.note(AliasEvent::Use(part.texture.into()));
                uses.push(Use::Image {
                    states: &part.states,
                    area: part.area.clone(),
                    span: Span::everything(),
                    access: part.access,
                });
            }
        }
        let cmd = self.cmd()?;
        self.before_uses(&uses);
        for (index, group) in &groups {
            if self.pass.dirty & (1 << index) == 0 {
                continue;
            }
            self.pass.dirty &= !(1 << index);
            // SAFETY: the buffer is recording; the set was made with the layout's own set layout
            // at `index` (checked above; VUID-vkCmdBindDescriptorSets-pDescriptorSets-00358), which
            // has no dynamic offsets (-dynamicOffsetCount-00359); the list keeps the group, so the
            // set stays until its submit completes.
            unsafe {
                self.device.shared.raw.cmd_bind_descriptor_sets(
                    cmd,
                    vk::PipelineBindPoint::COMPUTE,
                    compiled.layout,
                    *index as u32,
                    &[group.set],
                    &[],
                )
            };
        }
        Some(cmd)
    }
}

/// A buffer binding smaller than what the shader declares there.
fn too_small(compiled: &Compiled, groups: &[(usize, Arc<Group>)]) -> Option<String> {
    compiled.min_sizes.iter().find_map(|(at, binding, needed)| {
        let (_, group) = groups.iter().find(|(index, _)| *index == *at as usize)?;
        let range = group.buffers.iter().find(|b| b.binding == *binding)?;
        (range.size < *needed).then(|| {
            format!(
                "bind group {} binding {binding} has {} bytes; the shader needs {needed}",
                group.label, range.size
            )
        })
    })
}

/// A buffer or part of a texture that one dispatch writes and also uses in another way: its
/// invocations could not be ordered, and an image would need two states.
fn clash(
    groups: &[(usize, Arc<Group>)],
    args: Option<(Buffer, vk::Buffer, u64)>,
) -> Option<String> {
    let differ = |a: AccessScope, b: AccessScope| {
        a != b && (a == AccessScope::SHADER_WRITE || b == AccessScope::SHADER_WRITE)
    };
    let buffers: Vec<(Buffer, AccessScope)> = groups
        .iter()
        .flat_map(|(_, group)| group.buffers.iter().map(|b| (b.buffer, b.access)))
        .chain(args.map(|(buffer, ..)| (buffer, AccessScope::INDIRECT)))
        .collect();
    for (at, (buffer, access)) in buffers.iter().enumerate() {
        let other = |(b, a): &(Buffer, AccessScope)| b == buffer && differ(*a, *access);
        if buffers[..at].iter().any(other) {
            return Some(format!("{buffer:?} is written and used in another way"));
        }
    }
    let areas: Vec<_> = groups
        .iter()
        .flat_map(|(_, group)| &group.textures)
        .collect();
    for (at, one) in areas.iter().enumerate() {
        // Only a written area can clash, so long arrays of sampled textures cost one pass.
        if one.access != AccessScope::SHADER_WRITE {
            continue;
        }
        let clashes = areas.iter().enumerate().any(|(i, other)| {
            i != at
                && other.texture == one.texture
                && differ(other.access, one.access)
                && other.area.overlaps(&one.area)
        });
        if clashes {
            return Some(format!(
                "part of {:?} is written and used in another way",
                one.texture
            ));
        }
    }
    None
}
