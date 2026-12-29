//! What the open pass has bound, and compute passes (RHI-12a), with `euc_rhi`'s calls, messages
//! and counts. Render passes are in `render_pass.rs`.
//!
//! Vulkan has no compute pass: a pass here is what the encoder has bound. Descriptor sets are bound
//! when a dispatch or a draw needs them, so changing pipelines rebinds only what the new layout
//! disturbs. A command is checked as `wgpu` checks it (every group there and made with the
//! pipeline's layout, buffer ranges large enough, nothing both written and used otherwise), then
//! its barriers are recorded (`before_uses`), so nothing invalid reaches the driver.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ash::vk;
use euc_rhi::pipeline_core::Unbound;
use euc_rhi::{
    AccessScope, AliasEvent, BindGroup, BindGroupDesc, Buffer, BufferUsage, ComputePassDesc,
    PassTimestamps, PipelineHandle, RhiError, TextureState, ValidationKind,
    MAX_PUSH_CONSTANT_BYTES,
};

use crate::barriers::{Area, ImageStates, Kind, Span, Use};
use crate::binding::{Group, MAX_GROUPS};
use crate::command::CommandEncoder;
use crate::pipeline::Compiled;
use crate::render_pass::{Op, Render};
use crate::resources::BufferInfo;

/// The pipeline commands use.
#[derive(Default)]
pub(crate) enum Bound {
    /// None was set in this pass.
    #[default]
    None,
    /// The one set, or something set after it, cannot be used: commands are skipped.
    Skip,
    Ready(Arc<Compiled>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Open {
    #[default]
    No,
    Compute,
    Render,
    /// A render pass whose attachments cannot be used: its draws are counted as skipped, and
    /// everything else in it is ignored.
    SkippedRender,
}

/// What an encoder has bound in its open pass.
#[derive(Default)]
pub(crate) struct PassState {
    pub open: Open,
    pub bound: Bound,
    pub groups: [Option<Arc<Group>>; MAX_GROUPS],
    /// Groups, by bit, whose sets the next command must bind.
    pub dirty: u32,
    /// The pipeline and layout the command buffer, or the render pass, has bound. A compute
    /// pipeline outlives its pass.
    pub pipeline: vk::Pipeline,
    pub layout: vk::PipelineLayout,
    /// This pass set a pipeline, so the push constants are its own.
    begun: bool,
    /// Markers begun in the pass and not ended.
    pub markers: u32,
    /// What the pass, or one dispatch, uses.
    pub uses: PassUses,
    pub render: Render,
    /// The compute pipeline and layout from before a render pass.
    compute: (vk::Pipeline, vk::PipelineLayout),
}

impl PassState {
    pub(crate) fn begin(&mut self, open: Open) {
        if open == Open::Compute {
            (self.pipeline, self.layout) = self.compute;
        } else {
            self.pipeline = vk::Pipeline::null();
            self.layout = vk::PipelineLayout::null();
        }
        self.open = open;
        self.dirty = 0;
        self.begun = false;
        self.markers = 0;
        self.uses.clear();
        self.render.begin();
    }

    pub(crate) fn end(&mut self) {
        if self.open == Open::Compute {
            self.compute = (self.pipeline, self.layout);
        }
        self.open = Open::No;
        self.bound = Bound::None;
        self.groups = Default::default();
        self.uses.clear();
    }

    /// Forgets the list; the buffers stay for the next one.
    pub(crate) fn clear(&mut self) {
        self.end();
        self.compute = Default::default();
    }
}

// ---------- What a pass or a dispatch uses ----------

/// The resources one dispatch, or a whole render pass, uses: `wgpu`'s usage scope. Nothing in it
/// may be written and also used in another way: its invocations could not be ordered, and an
/// image would need two states.
#[derive(Default)]
pub(crate) struct PassUses {
    pub list: Vec<Use>,
    /// The groups whose resources are in it, by address: the list keeps each alive.
    groups: HashSet<usize>,
    /// Every kind of use of each buffer.
    buffers: HashMap<vk::Buffer, Kind>,
    /// Where a buffer's use of each kind is in `list`.
    spans: HashMap<(vk::Buffer, Kind), usize>,
    /// The parts of images it writes.
    written: Vec<(vk::Image, Area, Kind)>,
    /// Where an image's last use of each kind is in `list`.
    images: HashMap<(vk::Image, Kind), usize>,
}

impl PassUses {
    pub(crate) fn clear(&mut self) {
        self.list.clear();
        self.groups.clear();
        self.buffers.clear();
        self.spans.clear();
        self.written.clear();
        self.images.clear();
    }

    /// Adds a buffer range; `false` when something in it writes the buffer and one of the two uses
    /// it otherwise. The whole buffer counts, as on `wgpu`.
    pub(crate) fn add_buffer(
        &mut self,
        buffer: vk::Buffer,
        span: Span,
        access: AccessScope,
    ) -> bool {
        let kind = Kind::of(access);
        let kinds = self.buffers.entry(buffer).or_default();
        let all = kinds.union(kind);
        if all.writes() && all != kind {
            return false;
        }
        *kinds = all;
        match self.spans.get(&(buffer, kind)) {
            Some(at) => {
                if let Use::Buffer { span: known, .. } = &mut self.list[*at] {
                    *known = known.join(span);
                }
            }
            None => {
                self.spans.insert((buffer, kind), self.list.len());
                self.list.push(Use::Buffer {
                    buffer,
                    span,
                    access,
                });
            }
        }
        true
    }

    /// Adds part of an image, as [`Self::add_buffer`] does a buffer.
    fn add_image(&mut self, states: &Arc<ImageStates>, area: &Area, access: AccessScope) -> bool {
        let kind = Kind::of(access);
        let image = states.image;
        if let Some(at) = self.images.get(&(image, kind))
            && let Use::Image { area: known, .. } = &self.list[*at]
            && known == area
        {
            return true;
        }
        let meets = |other: &vk::Image, part: &Area| *other == image && part.overlaps(area);
        if self
            .written
            .iter()
            .any(|(other, part, by)| *by != kind && meets(other, part))
        {
            return false;
        }
        if kind.writes() {
            // Storage a pass writes is rare: every use is looked at.
            let clash = self
                .list
                .iter()
                .filter_map(Use::image)
                .any(|(other, part, state)| {
                    state != TextureState::StorageWrite && meets(&other.image, part)
                });
            if clash {
                return false;
            }
            self.written.push((image, area.clone(), kind));
        }
        self.images.insert((image, kind), self.list.len());
        self.list.push(Use::Image {
            states: Arc::clone(states),
            area: area.clone(),
            span: Span::everything(),
            access,
        });
        true
    }

    /// Adds an attachment, before anything else is; `false` when it overlaps another.
    pub(crate) fn add_attachment(
        &mut self,
        states: Arc<ImageStates>,
        area: Area,
        state: TextureState,
    ) -> bool {
        let taken = |one: &Use| {
            one.image()
                .is_some_and(|(other, part, _)| other.image == states.image && part.overlaps(&area))
        };
        if self.list.iter().any(taken) {
            return false;
        }
        let one = Use::Attachment {
            states,
            area,
            state,
        };
        if one.kind().writes()
            && let Some((states, area, _)) = one.image()
        {
            self.written.push((states.image, area.clone(), one.kind()));
        }
        self.list.push(one);
        true
    }

    /// Adds what `group` binds, once; the resource that is written and used in another way, if one
    /// is.
    fn add_group(&mut self, group: &Arc<Group>) -> Option<String> {
        if self.groups.contains(&address(group)) {
            return None;
        }
        for range in &group.buffers {
            let span = Span::bytes(range.offset, range.size);
            if !self.add_buffer(range.raw, span, range.access) {
                return Some(clash(range.buffer));
            }
        }
        for part in &group.textures {
            if !self.add_image(&part.states, &part.area, part.access) {
                return Some(format!(
                    "part of {:?} is written and used in another way",
                    part.texture
                ));
            }
        }
        self.groups.insert(address(group));
        None
    }
}

pub(crate) fn clash(buffer: Buffer) -> String {
    format!("{buffer:?} is written and used in another way")
}

/// What tells one group from another while something keeps both.
fn address(group: &Arc<Group>) -> usize {
    Arc::as_ptr(group).addr()
}

/// The groups a list keeps.
#[derive(Default)]
pub(crate) struct KeptGroups {
    pub list: Vec<Arc<Group>>,
    /// The callers' own, by address: a pass may bind one again and again.
    known: HashSet<usize>,
}

impl KeptGroups {
    pub(crate) fn clear(&mut self) {
        self.known.clear();
        self.list.clear();
    }
}

impl CommandEncoder {
    pub(crate) fn in_pass(&self) -> bool {
        self.pass.open != Open::No
    }

    /// Whether no pass is open, as `what` needs; else it is reported.
    pub(crate) fn require_no_pass(&mut self, what: &str) -> bool {
        if self.in_pass() {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} inside a pass; end the pass first"),
            );
        }
        !self.in_pass()
    }

    /// Ends a pass left open at `finish`, with an error.
    pub(crate) fn close_pass(&mut self) {
        if !self.in_pass() {
            return;
        }
        self.report(
            ValidationKind::EncoderState,
            "finish with a pass still open".into(),
        );
        if self.pass.open == Open::Compute {
            self.end_compute_pass();
        } else {
            self.end_render_pass();
        }
    }

    /// No timestamp pool exists before RHI-12c, so one named here is not this device's.
    pub(crate) fn refuse_timestamps(&mut self, timestamps: Option<PassTimestamps>) {
        if timestamps.is_some_and(|t| t.begin.or(t.end).is_some()) {
            self.report(
                ValidationKind::InvalidHandle,
                "timestamp pool was destroyed".into(),
            );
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
        self.refuse_timestamps(desc.timestamps);
        self.pass.begin(Open::Compute);
        self.stats.compute_passes += 1;
        if let Some(cmd) = self.cmd() {
            // SAFETY: the buffer is recording and only this encoder has it.
            unsafe { self.device.shared.names.begin(cmd, &desc.label) };
        }
    }

    pub fn end_compute_pass(&mut self) {
        if self.pass.open != Open::Compute {
            self.report(
                ValidationKind::EncoderState,
                "end_compute_pass without a compute pass".into(),
            );
            return;
        }
        if let Some(cmd) = self.cmd() {
            // The pass's own label, and the markers still open in it.
            for _ in 0..=self.pass.markers {
                // SAFETY: as in `begin_compute_pass`, which opened one, and `begin_marker` the rest.
                unsafe { self.device.shared.names.end(cmd) };
            }
        }
        self.pass.end();
    }

    /// Binds a pipeline. A pending pipeline skips the following draws or dispatches; a failed one
    /// also logs an error.
    pub fn set_pipeline(&mut self, pipeline: PipelineHandle) {
        match self.pass.open {
            Open::No => {
                self.report(
                    ValidationKind::EncoderState,
                    "set_pipeline outside a pass".into(),
                );
                return;
            }
            Open::SkippedRender => {
                self.pass.bound = Bound::Skip;
                return;
            }
            Open::Compute | Open::Render => {}
        }
        let bound = self
            .device
            .shared
            .pipelines
            .bind(pipeline, self.list, &mut self.pipelines);
        self.pass.bound = Bound::Skip;
        self.pass.render.unready();
        match bound {
            Ok(compiled) if compiled.raster.is_some() != (self.pass.open == Open::Render) => {
                self.report(
                    ValidationKind::EncoderState,
                    "pipeline kind does not match the open pass".into(),
                );
            }
            Ok(compiled) => {
                if let Some(problem) = self.pass.render.mismatch(&compiled) {
                    self.report(ValidationKind::EncoderState, problem);
                    return;
                }
                self.use_pipeline(&compiled);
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

    pub(crate) fn cmd(&self) -> Option<vk::CommandBuffer> {
        self.entry.as_ref().map(|entry| entry.buffer)
    }

    fn use_pipeline(&mut self, compiled: &Compiled) {
        if self.pass.pipeline != compiled.raw {
            if self.pass.open == Open::Render {
                self.pass.render.push(Op::Pipeline(compiled.raw));
            } else if let Some(cmd) = self.cmd() {
                // SAFETY: the buffer is recording on a queue with compute (`begin_compute_pass`;
                // VUID-vkCmdBindPipeline-pipelineBindPoint-00777), and the pipeline is a compute
                // one (`set_pipeline`; -00779), kept until this list's submit completes by its note
                // in the cache.
                unsafe {
                    self.device.shared.raw.cmd_bind_pipeline(
                        cmd,
                        vk::PipelineBindPoint::COMPUTE,
                        compiled.raw,
                    );
                }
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
            self.push(compiled, &zeros[..compiled.push as usize]);
        }
    }

    /// Sets the first bytes of the pipeline's push constants.
    fn push(&mut self, compiled: &Compiled, data: &[u8]) {
        if self.pass.open == Open::Render {
            self.pass.render.push_constants(compiled, data);
            return;
        }
        let Some(cmd) = self.cmd() else { return };
        // SAFETY: the buffer is recording; `data` is a non-empty multiple of 4 bytes within the
        // layout's one range, which is `push_stages`' (VUID-vkCmdPushConstants-offset-01795, -01796,
        // -size-00369, -size-arraylength).
        unsafe {
            self.device.shared.raw.cmd_push_constants(
                cmd,
                compiled.layout,
                compiled.push_stages,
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
        if !data.is_empty() {
            self.push(&compiled, data);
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
        self.set_group(index, found, false);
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
            Ok(group) => self.set_group(index, Arc::new(group), true),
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

    /// Binds `group`, which `new` says was just made.
    fn set_group(&mut self, index: u32, group: Arc<Group>, new: bool) {
        match self.pass.open {
            Open::No => {
                self.report(
                    ValidationKind::EncoderState,
                    "set_bind_group outside a pass".into(),
                );
                return;
            }
            Open::SkippedRender => return,
            Open::Compute | Open::Render => {}
        }
        if index as usize >= MAX_GROUPS {
            self.report(
                ValidationKind::EncoderState,
                format!("set_bind_group at {index}; a pass has {MAX_GROUPS} groups"),
            );
            return;
        }
        self.pass.render.unready();
        if !self.keep_group(&group, new) {
            self.pass.groups[index as usize] = None;
            self.pass.bound = Bound::Skip;
            return;
        }
        self.pass.dirty |= 1 << index;
        self.pass.groups[index as usize] = Some(group);
    }

    /// Keeps the group, and what it names, until the list's submit completes. `false`, with an
    /// error, when one of its resources was destroyed: its descriptor may name nothing.
    fn keep_group(&mut self, group: &Arc<Group>, new: bool) -> bool {
        // A group just made cannot be known, so a long list of them costs no search (S10).
        if !new && self.groups.known.contains(&address(group)) {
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
        self.groups.list.push(Arc::clone(group));
        if !new {
            self.groups.known.insert(address(group));
        }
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

    /// The pipeline a dispatch, or a draw, uses, or `None`, counted or reported as `euc_rhi` does.
    pub(crate) fn usable(&mut self, what: &str, wanted: Open) -> Option<Arc<Compiled>> {
        let problem = match (&self.pass.bound, self.pass.open) {
            (_, Open::SkippedRender) if wanted == Open::Render => {
                self.stats.skipped += 1;
                return None;
            }
            (_, open) if open != wanted => {
                let kind = if wanted == Open::Render {
                    "render"
                } else {
                    "compute"
                };
                format!("{what} outside a {kind} pass")
            }
            (Bound::Ready(compiled), _) => return Some(Arc::clone(compiled)),
            (Bound::None, _) => format!("{what} without a pipeline"),
            (Bound::Skip, _) => {
                self.stats.skipped += 1;
                return None;
            }
        };
        self.report(ValidationKind::EncoderState, problem);
        None
    }

    /// Adds the groups `compiled` uses to the pass's uses, or says why they do not suit it.
    pub(crate) fn add_groups(&mut self, compiled: &Compiled) -> Option<String> {
        let pass = &mut self.pass;
        for (index, layout) in compiled.groups.iter().enumerate() {
            match &pass.groups[index] {
                Some(group) if group.layout == *layout => {}
                Some(group) => {
                    return Some(format!(
                        "bind group {} at {index} has another layout than the pipeline",
                        group.label
                    ));
                }
                // Nothing reads a group with no bindings.
                None if (self.device.shared.bindings.layout(*layout))
                    .is_some_and(|l| l.desc.entries.is_empty()) => {}
                None => return Some(format!("the pipeline needs a bind group at {index}")),
            }
        }
        let problem = too_small(compiled, &pass.groups)
            .or_else(|| filtered_depth(compiled, &pass.groups))
            .or_else(|| {
                pass.groups[..compiled.groups.len()]
                    .iter()
                    .flatten()
                    .find_map(|group| pass.uses.add_group(group))
            });
        if problem.is_none() {
            for index in 0..compiled.groups.len() {
                if let Some(group) = self.pass.groups[index].take() {
                    for range in &group.buffers {
                        self.note(AliasEvent::Use(range.buffer.into()));
                    }
                    for part in &group.textures {
                        self.note(AliasEvent::Use(part.texture.into()));
                    }
                    self.pass.groups[index] = Some(group);
                }
            }
        }
        problem
    }

    /// The live buffer indirect arguments come from, kept by the list; `None`, reported, when it
    /// was destroyed or has not the usage.
    pub(crate) fn indirect_buffer(&mut self, args: Buffer) -> Option<BufferInfo> {
        // Kept first, so that no other thread's destroy comes between the look-up and the hold.
        let kept = self.keep(args.into());
        let Some(info) = self.device.buffer_info(args).filter(|_| kept) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("indirect buffer {args:?} was destroyed"),
            );
            return None;
        };
        if !info.usage.contains(BufferUsage::INDIRECT) {
            let label = self.buffer_label(args);
            self.report(
                ValidationKind::EncoderState,
                format!("{label} is used for indirect arguments without INDIRECT"),
            );
            return None;
        }
        Some(info)
    }

    /// Whether `bytes` at `offset` of an indirect buffer are there, at a multiple of 4; else it is
    /// reported.
    pub(crate) fn indirect_range(
        &mut self,
        what: &str,
        (buffer, info): (Buffer, &BufferInfo),
        offset: u64,
        bytes: Option<u64>,
    ) -> bool {
        let end = bytes.and_then(|bytes| offset.checked_add(bytes));
        let fits = offset.is_multiple_of(4) && end.is_some_and(|end| end <= info.size);
        if !fits {
            let label = self.buffer_label(buffer);
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "{what} reads {} bytes at {offset} of {label} ({} bytes), at a multiple of 4",
                    bytes.unwrap_or(u64::MAX),
                    info.size
                ),
            );
        }
        fits
    }

    pub(crate) fn buffer_label(&self, buffer: Buffer) -> String {
        self.device
            .buffer_desc(buffer)
            .map_or_else(|| format!("{buffer:?}"), |desc| desc.label)
    }

    // ---------- Dispatches ----------

    pub fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        if x == 0 || y == 0 || z == 0 {
            return;
        }
        let Some(compiled) = self.usable("dispatch", Open::Compute) else {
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
        let what = "dispatch_indirect";
        let Some(info) = self.indirect_buffer(args) else {
            return;
        };
        if !self.indirect_range(what, (args, &info), offset, Some(12)) {
            return;
        }
        let Some(compiled) = self.usable(what, Open::Compute) else {
            return;
        };
        let Some(cmd) = self.ready(what, &compiled, Some((args, info.raw, offset))) else {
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
        // Each dispatch is a scope of its own: a barrier can come between two.
        self.pass.uses.clear();
        let mut problem = None;
        if let Some((args, buffer, offset)) = args {
            self.note(AliasEvent::Use(args.into()));
            let span = Span::bytes(offset, 12);
            self.pass
                .uses
                .add_buffer(buffer, span, AccessScope::INDIRECT);
        }
        problem = problem.or_else(|| self.add_groups(compiled));
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, format!("{what}: {problem}"));
            return None;
        }
        self.stats.dispatches += 1;
        let cmd = self.cmd()?;
        let uses = std::mem::take(&mut self.pass.uses.list);
        self.before_uses(&uses);
        self.pass.uses.list = uses;
        for index in 0..compiled.groups.len() {
            let Some(group) = &self.pass.groups[index] else {
                continue;
            };
            if self.pass.dirty & (1 << index) == 0 {
                continue;
            }
            self.pass.dirty &= !(1 << index);
            // SAFETY: the buffer is recording; the set was made with the layout's own set layout
            // at `index` (`add_groups`; VUID-vkCmdBindDescriptorSets-pDescriptorSets-00358), which
            // has no dynamic offsets (-dynamicOffsetCount-00359); the list keeps the group, so the
            // set stays until its submit completes.
            unsafe {
                self.device.shared.raw.cmd_bind_descriptor_sets(
                    cmd,
                    vk::PipelineBindPoint::COMPUTE,
                    compiled.layout,
                    index as u32,
                    &[group.set],
                    &[],
                )
            };
        }
        Some(cmd)
    }
}

type Groups = [Option<Arc<Group>>; MAX_GROUPS];

/// A buffer binding smaller than what the shader declares there.
fn too_small(compiled: &Compiled, groups: &Groups) -> Option<String> {
    let min_sizes = &compiled.needs.min_sizes;
    min_sizes.iter().find_map(|(at, binding, needed)| {
        let group = groups[*at as usize].as_ref()?;
        let range = group.buffers.iter().find(|b| b.binding == *binding)?;
        (range.size < *needed).then(|| {
            format!(
                "bind group {} binding {binding} has {} bytes; the shader needs {needed}",
                group.label, range.size
            )
        })
    })
}

/// A depth texture the shader reads through a sampler that filters, in a format this adapter does
/// not filter (VUID-vkCmdDraw-magFilter-04553, -mipmapMode-04770).
fn filtered_depth(compiled: &Compiled, groups: &Groups) -> Option<String> {
    let pairs = &compiled.needs.filtered_depth;
    pairs.iter().find_map(|[image, sampler]| {
        let texture = groups[image.0 as usize].as_ref()?;
        let filters = groups[sampler.0 as usize].as_ref()?;
        let bad = texture.unfiltered_depth.contains(&image.1)
            && filters.linear_samplers.contains(&sampler.1);
        bad.then(|| {
            format!(
                "bind group {} binding {} is a depth texture this adapter does not filter, read \
                 through a linear sampler",
                texture.label, image.1
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use euc_rhi::{
        BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType, ColorAttachment,
        ColorTarget, Format, GraphicsPipelineDesc, InstanceDesc, PipelineDesc, QueueKind,
        RenderPassDesc, SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages, TextureDesc,
        TextureUsage,
    };

    use super::*;

    const SHADER: &str = "\
@group(0) @binding(0) var image: texture_depth_2d;
@group(0) @binding(1) var how: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(image, how, vec2<f32>(0.5), 0));
}
";

    /// S9: on an adapter that does not filter a depth format, a linear sampler may not read it, and
    /// a nearest one may (VUID-vkCmdDraw-magFilter-04553).
    #[test]
    fn a_depth_format_is_filtered_only_where_the_adapter_can() {
        for filters in [true, false] {
            let instance = crate::Instance::new(&InstanceDesc {
                api_validation: true,
                ..InstanceDesc::default()
            })
            .unwrap();
            let Some(device) = instance.create_edited(|adapter| {
                if !filters {
                    adapter.supported = adapter.supported.without_depth_filtering();
                }
            }) else {
                return;
            };
            let make = |format, usage| {
                device
                    .create_texture(&TextureDesc::d2("s9", 4, 4, format, usage))
                    .unwrap()
            };
            let sampled = TextureUsage::SAMPLED | TextureUsage::DEPTH_STENCIL;
            let depth = make(Format::Depth32Float, sampled);
            let color = make(Format::Rgba8Unorm, TextureUsage::COLOR_TARGET);
            let types = [
                BindingType::DEPTH_2D,
                BindingType::Sampler(SamplerKind::Filtering),
            ];
            let entry = |(i, ty): (usize, &BindingType)| {
                BindGroupLayoutEntry::new(i as u32, ShaderStages::FRAGMENT, *ty)
            };
            let entries = types.iter().enumerate().map(entry).collect();
            let layout = device
                .create_bind_group_layout(&BindGroupLayoutDesc::new("s9", entries))
                .unwrap();
            let library = ShaderLibrary::new();
            let mut desc = GraphicsPipelineDesc::new("s9", library.stage(SHADER, "vs"));
            desc.fragment = Some(library.stage(SHADER, "fs"));
            desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
            desc.layouts = vec![layout];
            let cache = device.pipeline_cache();
            let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
            assert_eq!(cache.error(pipeline), None);
            for linear in [true, false] {
                let sampler = if linear {
                    SamplerDesc::linear("s9")
                } else {
                    SamplerDesc::nearest("s9")
                };
                let sampler = device.create_sampler(&sampler).unwrap();
                let mut encoder = device.encoder(QueueKind::Graphics);
                encoder.begin_render_pass(&RenderPassDesc {
                    label: "s9".into(),
                    color: vec![ColorAttachment::clear(color, [0.0; 4])],
                    ..RenderPassDesc::default()
                });
                encoder.set_pipeline(pipeline);
                let of = vec![
                    BindingResource::Texture(depth),
                    BindingResource::Sampler(sampler),
                ];
                encoder.bind_transient(0, &BindGroupDesc::sequential("s9", layout, of));
                encoder.draw(3, 1, 0, 0);
                encoder.end_render_pass();
                let list = encoder.finish();
                let runs = filters || !linear;
                assert_eq!(list.stats().draws, u32::from(runs));
                let queue = device.queue(QueueKind::Graphics);
                queue.submit(vec![list], &[], &[]).unwrap();
                let errors = device.take_validation_errors();
                if runs {
                    assert!(errors.is_empty(), "{errors:?}");
                } else {
                    assert_eq!(errors.len(), 1, "{errors:?}");
                    assert!(errors[0].message.contains("does not filter"), "{errors:?}");
                }
            }
        }
    }
}
