//! Render passes and draws on Vulkan (RHI-12b), with `euc_rhi`'s calls, messages and counts.
//!
//! A pass's commands wait as plain data ([`Op`]) until [`CommandEncoder::end_render_pass`], as no
//! barrier may be recorded inside dynamic rendering and only then is every resource the pass uses
//! known. One barrier then orders the whole pass ([`CommandEncoder::before_uses`]), and the
//! commands follow it. Every draw is checked as `wgpu` checks it when it is recorded: its
//! pipeline against the attachments, its groups and buffers, and that nothing the pass writes is
//! used in another way anywhere in it. A bad draw is reported and left out.
//!
//! The contents of an indirect draw's arguments are the caller's to get right, as a count over the
//! limits is in `dispatch_indirect`. Robust buffer access keeps vertices inside their buffers, but
//! nothing checks indices past the index buffer, nor a first instance where the adapter takes only 0.

use std::sync::Arc;

use ash::vk;
use euc_rhi::{
    AccessScope, AliasEvent, Buffer, BufferUsage, Format, IndexFormat, LoadOp, RenderPassDesc,
    StoreOp, TextureState, TextureUsage, ValidationKind, ViewRef,
};

use crate::barriers::Span;
use crate::command::CommandEncoder;
use crate::pass::{clash, Bound, Open};
use crate::pipeline::Compiled;
use crate::raster::{is_uint, MAX_VERTEX_BUFFERS};
use crate::resources::{Attachment, BufferInfo};

const MAX_COLORS: usize = crate::caps::MAX_COLOR_ATTACHMENTS as usize;

/// Bytes between indexed draws' arguments, and between other draws'.
const INDEXED_ARGS: u32 = 20;
const DRAW_ARGS: u32 = 16;

/// A command of an open render pass.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Op {
    Pipeline(vk::Pipeline),
    Set {
        layout: vk::PipelineLayout,
        index: u32,
        set: vk::DescriptorSet,
    },
    /// Bytes `at..at + len` of the pass's.
    Push {
        layout: vk::PipelineLayout,
        stages: vk::ShaderStageFlags,
        at: usize,
        len: usize,
    },
    Vertex {
        slot: u32,
        buffer: vk::Buffer,
        offset: u64,
    },
    Index {
        buffer: vk::Buffer,
        offset: u64,
        wide: bool,
    },
    Viewport(vk::Viewport),
    Scissor(vk::Rect2D),
    Draw {
        vertices: u32,
        instances: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    DrawIndexed {
        indices: u32,
        instances: u32,
        first_index: u32,
        base_vertex: i32,
        first_instance: u32,
    },
    DrawIndirect {
        buffer: vk::Buffer,
        offset: u64,
    },
    DrawIndexedIndirect {
        buffer: vk::Buffer,
        offset: u64,
        count: u32,
    },
    DrawIndexedIndirectCount {
        buffer: vk::Buffer,
        offset: u64,
        counts: vk::Buffer,
        count_offset: u64,
        max: u32,
    },
    /// Text `at..at + len` of the pass's.
    BeginMarker {
        at: usize,
        len: usize,
    },
    EndMarker,
    InsertMarker {
        at: usize,
        len: usize,
    },
}

/// A colour attachment as the pass begins it.
#[derive(Clone, Copy, Debug, Default)]
struct ColorTarget {
    view: vk::ImageView,
    resolve: Option<vk::ImageView>,
    /// `None` loads.
    clear: Option<[f64; 4]>,
    discard: bool,
    uint: bool,
}

/// The depth attachment, and its stencil where the format has one: the operations of each.
#[derive(Clone, Copy, Debug)]
struct DepthTarget {
    view: vk::ImageView,
    read_only: bool,
    stencil: bool,
    depth_ops: Ops<f32>,
    stencil_ops: Ops<u32>,
}

/// Loads with no clear; stores nothing back when neither the store nor a discard is asked for.
#[derive(Clone, Copy, Debug)]
struct Ops<T> {
    clear: Option<T>,
    store: vk::AttachmentStoreOp,
}

impl<T> Ops<T> {
    /// What the pass only tests against stays as it is, unwritten.
    const KEPT: Self = Self {
        clear: None,
        store: vk::AttachmentStoreOp::NONE,
    };

    fn load(&self) -> vk::AttachmentLoadOp {
        if self.clear.is_some() {
            vk::AttachmentLoadOp::CLEAR
        } else {
            vk::AttachmentLoadOp::LOAD
        }
    }
}

fn store_op(store: StoreOp) -> vk::AttachmentStoreOp {
    match store {
        StoreOp::Store => vk::AttachmentStoreOp::STORE,
        StoreOp::Discard => vk::AttachmentStoreOp::DONT_CARE,
    }
}

/// The value to clear to, or `None` to load. What the caller does not care about is cleared to
/// zero, as on `wgpu`, so both backends draw one picture.
fn clear_value<T: Copy + Default>(load: LoadOp<T>) -> Option<T> {
    match load {
        LoadOp::Load => None,
        LoadOp::Clear(value) => Some(value),
        LoadOp::DontCare => Some(T::default()),
    }
}

/// A buffer bound for vertices or indices.
#[derive(Clone, Copy, Debug)]
struct Slot {
    buffer: Buffer,
    raw: vk::Buffer,
    offset: u64,
    /// Bytes from the offset to the buffer's end.
    size: u64,
}

/// The open render pass.
#[derive(Default)]
pub(crate) struct Render {
    ops: Vec<Op>,
    /// Push constants, and the pass's label with its markers' names.
    bytes: Vec<u8>,
    text: String,
    label: usize,
    colors: [ColorTarget; MAX_COLORS],
    formats: [Option<Format>; MAX_COLORS],
    depth: Option<DepthTarget>,
    depth_format: Option<Format>,
    samples: u8,
    extent: [u32; 2],
    vertex: [Option<Slot>; MAX_VERTEX_BUFFERS],
    index: Option<(Slot, bool)>,
    /// The groups and vertex buffers bound were checked for the pipeline bound and are among the
    /// pass's uses, and so is the index buffer.
    ready: bool,
    index_ready: bool,
    /// Vertices and instances the bound buffers hold for the pipeline.
    limits: [u64; 2],
    /// The viewport is empty: draws show nothing, and Vulkan has no such viewport.
    empty: bool,
}

impl Render {
    pub(crate) fn begin(&mut self) {
        self.ops.clear();
        self.bytes.clear();
        self.text.clear();
        self.formats = Default::default();
        self.depth = None;
        self.depth_format = None;
        self.vertex = Default::default();
        self.index = None;
        self.index_ready = false;
        self.empty = false;
        self.unready();
    }

    /// The pipeline or a group changed.
    pub(crate) fn unready(&mut self) {
        self.ready = false;
    }

    pub(crate) fn push(&mut self, op: Op) {
        self.ops.push(op);
    }

    pub(crate) fn push_constants(&mut self, compiled: &Compiled, data: &[u8]) {
        let at = self.bytes.len();
        self.bytes.extend_from_slice(data);
        self.ops.push(Op::Push {
            layout: compiled.layout,
            stages: compiled.push_stages,
            at,
            len: data.len(),
        });
    }

    /// Keeps `name` with the pass.
    fn name(&mut self, name: &str) -> (usize, usize) {
        let at = self.text.len();
        self.text.push_str(name);
        (at, name.len())
    }

    pub(crate) fn begin_marker(&mut self, name: &str) {
        let (at, len) = self.name(name);
        self.ops.push(Op::BeginMarker { at, len });
    }

    pub(crate) fn insert_marker(&mut self, name: &str) {
        let (at, len) = self.name(name);
        self.ops.push(Op::InsertMarker { at, len });
    }

    /// Why a pipeline cannot draw into the pass's attachments, if it cannot.
    pub(crate) fn mismatch(&self, compiled: &Compiled) -> Option<String> {
        let raster = compiled.raster.as_ref()?;
        let colors = self.formats.iter().map_while(|f| *f);
        if !colors.clone().eq(raster.colors.iter().copied())
            || self.depth_format != raster.depth
            || self.samples != raster.samples
        {
            return Some(format!(
                "a pipeline for {:?} and depth {:?} with {} samples in a pass of {:?} and depth \
                 {:?} with {}",
                raster.colors,
                raster.depth,
                raster.samples,
                colors.collect::<Vec<_>>(),
                self.depth_format,
                self.samples
            ));
        }
        (raster.writes_depth && self.depth.is_some_and(|d| d.read_only))
            .then(|| "a pipeline that writes depth in a pass whose depth is read-only".into())
    }

    /// What a draw of `count` vertices or indices from `first`, and of instances, runs past.
    fn past(&self, what: usize, first: u32, count: u32) -> Option<String> {
        let most = self.limits[what];
        let end = u64::from(first) + u64::from(count);
        let name = ["vertices", "instances"][what];
        if end > u64::from(u32::MAX) {
            return Some(format!(
                "{name} {first} and {count} on are more than there can be"
            ));
        }
        (count > 0 && end > most)
            .then(|| format!("{name} up to {end}; the buffers bound hold {most}"))
    }
}

/// The viewport whose y points up in clip space, as `wgpu` has it.
fn viewport(x: f32, y: f32, width: f32, height: f32) -> vk::Viewport {
    vk::Viewport {
        x,
        y: y + height,
        width,
        height: -height,
        min_depth: 0.0,
        max_depth: 1.0,
    }
}

fn rect([x, y]: [u32; 2], [width, height]: [u32; 2]) -> vk::Rect2D {
    vk::Rect2D {
        // Inside a target, so far below `i32::MAX`.
        offset: vk::Offset2D {
            x: x as i32,
            y: y as i32,
        },
        extent: vk::Extent2D { width, height },
    }
}

impl CommandEncoder {
    /// Starts a render pass. Draw commands go into it until [`Self::end_render_pass`]. A pass
    /// whose attachments cannot be used is reported, and its draws are skipped.
    pub fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        if !self.require_no_pass("begin_render_pass") {
            return;
        }
        let label = &desc.label;
        let target = vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT;
        if !self.stages().contains(target) || !self.may_use_textures("begin_render_pass") {
            let queue = self.queue();
            self.report(
                ValidationKind::EncoderState,
                format!("render pass {label} on the {queue:?} queue"),
            );
            return;
        }
        self.breadcrumb(label);
        self.pass.begin(Open::SkippedRender);
        let most = self.device.caps().max_color_attachments as usize;
        let problem = if desc.color.len() > most.min(MAX_COLORS) {
            Some(format!(
                "render pass {label} has {} colour attachments; the limit is {}",
                desc.color.len(),
                most.min(MAX_COLORS)
            ))
        } else if desc.color.is_empty() && desc.depth.is_none() {
            Some(format!("render pass {label} has no attachments"))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, problem);
            return;
        }
        // The size and samples every attachment has.
        let mut shape = None;
        for (slot, color) in desc.color.iter().enumerate() {
            let state = TextureState::ColorTarget;
            let Some(one) = self.attach(color.target, state, &mut shape) else {
                return;
            };
            let mut resolved = None;
            if let Some(target) = color.resolve {
                let mut single = shape.map(|(extent, _)| (extent, 1));
                let Some(to) = self.attach(target, state, &mut single) else {
                    return;
                };
                if one.samples <= 1 || to.format != one.format || is_uint(one.format) {
                    self.report(
                        ValidationKind::EncoderState,
                        format!(
                            "render pass {label} resolves {:?} with {} samples into {:?}",
                            one.format, one.samples, to.format
                        ),
                    );
                    return;
                }
                resolved = Some(to.view);
            }
            let render = &mut self.pass.render;
            render.colors[slot] = ColorTarget {
                view: one.view,
                resolve: resolved,
                clear: clear_value(color.load),
                discard: color.store == StoreOp::Discard,
                uint: is_uint(one.format),
            };
            render.formats[slot] = Some(one.format);
        }
        if let Some(depth) = &desc.depth {
            let state = if depth.read_only {
                TextureState::DepthRead
            } else {
                TextureState::DepthWrite
            };
            let Some(one) = self.attach(depth.target, state, &mut shape) else {
                return;
            };
            let stencil = one.format.has_stencil();
            // A clear outside the format's range is undefined; one that is no number clears to 0.
            let within = |value: f32| if value > 0.0 { value.min(1.0) } else { 0.0 };
            self.pass.render.depth_format = Some(one.format);
            self.pass.render.depth = Some(DepthTarget {
                view: one.view,
                read_only: depth.read_only,
                stencil,
                depth_ops: if depth.read_only {
                    Ops::KEPT
                } else {
                    Ops {
                        clear: clear_value(depth.load).map(within),
                        store: store_op(depth.store),
                    }
                },
                stencil_ops: match depth.stencil {
                    Some((load, store)) if !depth.read_only => Ops {
                        clear: clear_value(load),
                        store: store_op(store),
                    },
                    _ => Ops::KEPT,
                },
            });
        }
        let Some((extent, samples)) = shape else {
            return;
        };
        let limits = &self.device.shared.limits;
        let widest = [limits.max_framebuffer_width, limits.max_framebuffer_height];
        if extent[0] > widest[0] || extent[1] > widest[1] {
            self.report(
                ValidationKind::EncoderState,
                format!("render pass {label} is {extent:?}; this adapter allows {widest:?}"),
            );
            return;
        }
        self.pass.times = self.pass_slots(desc.timestamps);
        let render = &mut self.pass.render;
        (render.extent, render.samples) = (extent, samples);
        render.text.push_str(label);
        render.label = render.text.len();
        let [width, height] = extent.map(|side| side as f32);
        render.push(Op::Viewport(viewport(0.0, 0.0, width, height)));
        render.push(Op::Scissor(rect([0, 0], extent)));
        self.pass.open = Open::Render;
        self.stats.render_passes += 1;
    }

    /// Finds an attachment, keeps its texture and adds it to the pass's uses. `shape` is the size
    /// and samples of those before it, which it must have. `None`, reported, when it cannot be one.
    fn attach(
        &mut self,
        target: ViewRef,
        state: TextureState,
        shape: &mut Option<([u32; 2], u8)>,
    ) -> Option<Attachment> {
        let texture = match target {
            ViewRef::Texture(texture) | ViewRef::Mip { texture, .. } => Some(texture),
            ViewRef::View(view) => self.device.view_texture(view),
        };
        // Kept first, so that no other thread's destroy comes between the look-up and the hold.
        if let Some(texture) = texture {
            self.use_texture(texture);
        }
        let usage = if state == TextureState::ColorTarget {
            TextureUsage::COLOR_TARGET
        } else {
            TextureUsage::DEPTH_STENCIL
        };
        let one = match self.device.attachment(target, usage) {
            Ok(one) => one,
            Err((kind, problem)) => {
                self.report(kind, problem);
                return None;
            }
        };
        let own = (one.extent, one.samples);
        let expected = *shape.get_or_insert(own);
        let problem = if own != expected {
            Some(format!(
                "attachment {target:?} is {:?} with {} samples; the pass has {:?} with {}",
                own.0, own.1, expected.0, expected.1
            ))
        } else if !(self.pass.uses).add_attachment(Arc::clone(&one.states), one.area.clone(), state)
        {
            Some(format!("{target:?} is two attachments of one pass"))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, problem);
            return None;
        }
        Some(one)
    }

    pub fn end_render_pass(&mut self) {
        match self.pass.open {
            Open::Render => {}
            Open::SkippedRender => {
                self.end_breadcrumb();
                self.pass.end();
                return;
            }
            Open::No | Open::Compute => {
                self.report(
                    ValidationKind::EncoderState,
                    "end_render_pass without a render pass".into(),
                );
                return;
            }
        }
        for _ in 0..self.pass.markers {
            self.pass.render.push(Op::EndMarker);
        }
        if let Some(cmd) = self.cmd() {
            let uses = std::mem::take(&mut self.pass.uses.list);
            self.before_uses(&uses);
            self.pass.uses.list = uses;
            let times = self.pass.times;
            self.stamp(times.begin);
            self.record_pass(cmd);
            self.stamp(times.end);
        }
        self.end_breadcrumb();
        self.pass.end();
    }

    /// Records the finished pass into `cmd`, after its barriers.
    fn record_pass(&self, cmd: vk::CommandBuffer) {
        let render = &self.pass.render;
        let shared = &self.device.shared;
        let raw = &shared.raw;
        let mut colors = [vk::RenderingAttachmentInfo::default(); MAX_COLORS];
        let count = render.formats.iter().flatten().count();
        for (info, target) in colors.iter_mut().zip(&render.colors[..count]) {
            *info = vk::RenderingAttachmentInfo::default()
                .image_view(target.view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(if target.clear.is_some() {
                    vk::AttachmentLoadOp::CLEAR
                } else {
                    vk::AttachmentLoadOp::LOAD
                })
                .store_op(if target.discard {
                    vk::AttachmentStoreOp::DONT_CARE
                } else {
                    vk::AttachmentStoreOp::STORE
                });
            if let Some(clear) = target.clear {
                let color = if target.uint {
                    vk::ClearColorValue {
                        uint32: clear.map(|c| c as u32),
                    }
                } else {
                    vk::ClearColorValue {
                        float32: clear.map(|c| c as f32),
                    }
                };
                *info = info.clear_value(vk::ClearValue { color });
            }
            if let Some(resolve) = target.resolve {
                *info = info
                    .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                    .resolve_image_view(resolve)
                    .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
        }
        let depth_info = |target: &DepthTarget, load, store, clear| {
            vk::RenderingAttachmentInfo::default()
                .image_view(target.view)
                .image_layout(if target.read_only {
                    vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
                } else {
                    vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL
                })
                .load_op(load)
                .store_op(store)
                .clear_value(vk::ClearValue {
                    depth_stencil: clear,
                })
        };
        let depth = render.depth.as_ref().map(|target| {
            let ops = &target.depth_ops;
            let clear = vk::ClearDepthStencilValue {
                depth: ops.clear.unwrap_or_default(),
                stencil: 0,
            };
            depth_info(target, ops.load(), ops.store, clear)
        });
        let stencil = render.depth.as_ref().filter(|t| t.stencil).map(|target| {
            let ops = &target.stencil_ops;
            let clear = vk::ClearDepthStencilValue {
                depth: 0.0,
                stencil: ops.clear.unwrap_or_default(),
            };
            depth_info(target, ops.load(), ops.store, clear)
        });
        let mut info = vk::RenderingInfo::default()
            .render_area(rect([0, 0], render.extent))
            .layer_count(1)
            .color_attachments(&colors[..count]);
        if let Some(depth) = &depth {
            info = info.depth_attachment(depth);
        }
        if let Some(stencil) = &stencil {
            info = info.stencil_attachment(stencil);
        }
        // SAFETY: the buffer is recording on a graphics queue, only this encoder has it, and no
        // rendering is under way (VUID-vkCmdBeginRendering-renderpass, -dynamicRendering-06446: the
        // feature is on). Every attachment is a live view the list keeps, of one mip and layer of
        // an image with the usage (`Device::attachment`), all of the area's size and one sample
        // count (`attach`; VUID-VkRenderingInfo-multisampledRenderToSingleSampled-06857, -pNext-06079,
        // -06080), no two the same (`PassUses::add_attachment`), in the layout `before_uses` just
        // put it in. A resolve is of a format that is no integer, from many samples to one
        // (VUID-VkRenderingAttachmentInfo-imageView-06129, -06861 to -06865). The depth and the
        // stencil are one view, attached whenever the format has them (VUID-VkRenderingInfo-
        // pDepthAttachment-06085). `NONE` stores are core in 1.3. The label is ended below.
        unsafe {
            shared.names.begin(cmd, &render.text[..render.label]);
            raw.cmd_begin_rendering(cmd, &info);
        }
        for op in &render.ops {
            // SAFETY: rendering is under way in this buffer, and the ops were checked as they were
            // made.
            unsafe { self.replay(cmd, op) };
        }
        // SAFETY: rendering was begun above in this buffer (VUID-vkCmdEndRendering-None-06161), and
        // the label with it.
        unsafe {
            raw.cmd_end_rendering(cmd);
            shared.names.end(cmd);
        }
    }

    /// Records one command of the pass.
    ///
    /// # Safety
    /// The pass's rendering is under way in `cmd`, which only this encoder has, and the ops before
    /// this one were recorded.
    unsafe fn replay(&self, cmd: vk::CommandBuffer, op: &Op) {
        let render = &self.pass.render;
        let shared = &self.device.shared;
        let raw = &shared.raw;
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        // SAFETY: the caller's contract. What each op names was checked where it was made, and is
        // kept by the list until its submit completes:
        // - a pipeline is a graphics one for these attachments (`set_pipeline`, `Render::mismatch`;
        //   VUID-vkCmdBindPipeline-pipelineBindPoint-00778, -00780, VUID-vkCmdDraw-colorAttachmentCount-
        //   06179, -dynamicRenderingUnusedAttachments-08910, -08914, -08917, -multisampledRenderTo
        //   SingleSampled-07285 to -07287);
        // - a set was made with the layout's own set layout at its index (`add_groups`;
        //   VUID-vkCmdBindDescriptorSets-pDescriptorSets-00358) and has no dynamic offsets;
        // - push constants are a non-empty multiple of 4 bytes within the layout's one range, given
        //   to all of its stages (VUID-vkCmdPushConstants-offset-01795, -01796);
        // - vertex and index buffers have the usage, and offsets inside them that are multiples of
        //   4 and of an index's size (`set_vertex_buffer`, `set_index_buffer`;
        //   VUID-vkCmdBindVertexBuffers-pOffsets-00626, -pBuffers-00627, VUID-vkCmdBindIndexBuffer-
        //   offset-08782, -08783, -buffer-08784);
        // - a viewport is within the limits and not empty, a scissor inside the target
        //   (VUID-VkViewport-width-01770, -01771, -height-01773, -x-01774, -01232, -y-01775,
        //   -01776, -01777, -01233, VUID-vkCmdSetScissor-x-00595, -offset-00596, -00597);
        // - a draw came after its pipeline, sets, push constants, vertex buffers, viewport and
        //   scissor (`drawable`; VUID-vkCmdDraw-None-08600, -08606, -04007, -maintenance4-08602,
        //   -None-07831, -07832), with vertices, indices and instances inside its buffers (-None-02721,
        //   VUID-vkCmdDrawIndexed-robustBufferAccess2-08798, -None-07312), nothing it reads is
        //   written in the pass (`PassUses`), and a read-only depth is not written
        //   (-None-06886);
        // - indirect arguments have the usage, and lie in their buffer at a multiple of 4
        //   (`indirect_range`; VUID-vkCmdDrawIndexedIndirect-buffer-02709, -offset-02710,
        //   -drawCount-00528, -00540, -drawCount-02718, -02719 below); a count from the GPU needs
        //   `drawIndirectCount`, which `multi_draw_indirect_count` says is on
        //   (VUID-vkCmdDrawIndexedIndirectCount-None-04445, -countBuffer-02715, -02716, -04129,
        //   -maxDrawCount-03143). What they hold is the caller's to get right: nothing here keeps an
        //   indexed one's indices inside the index buffer
        //   (VUID-VkDrawIndexedIndirectCommand-robustBufferAccess2-08798) or its first instance at 0
        //   where `drawIndirectFirstInstance` is off (-firstInstance-00554);
        // - markers are paired inside the pass (`end_marker`, `end_render_pass`).
        unsafe {
            match *op {
                Op::Pipeline(pipeline) => raw.cmd_bind_pipeline(cmd, graphics, pipeline),
                Op::Set { layout, index, set } => {
                    raw.cmd_bind_descriptor_sets(cmd, graphics, layout, index, &[set], &[]);
                }
                Op::Push {
                    layout,
                    stages,
                    at,
                    len,
                } => raw.cmd_push_constants(cmd, layout, stages, 0, &render.bytes[at..at + len]),
                Op::Vertex {
                    slot,
                    buffer,
                    offset,
                } => raw.cmd_bind_vertex_buffers(cmd, slot, &[buffer], &[offset]),
                Op::Index {
                    buffer,
                    offset,
                    wide,
                } => {
                    let ty = if wide {
                        vk::IndexType::UINT32
                    } else {
                        vk::IndexType::UINT16
                    };
                    raw.cmd_bind_index_buffer(cmd, buffer, offset, ty);
                }
                Op::Viewport(viewport) => raw.cmd_set_viewport(cmd, 0, &[viewport]),
                Op::Scissor(scissor) => raw.cmd_set_scissor(cmd, 0, &[scissor]),
                Op::Draw {
                    vertices,
                    instances,
                    first_vertex,
                    first_instance,
                } => raw.cmd_draw(cmd, vertices, instances, first_vertex, first_instance),
                Op::DrawIndexed {
                    indices,
                    instances,
                    first_index,
                    base_vertex,
                    first_instance,
                } => raw.cmd_draw_indexed(
                    cmd,
                    indices,
                    instances,
                    first_index,
                    base_vertex,
                    first_instance,
                ),
                Op::DrawIndirect { buffer, offset } => {
                    raw.cmd_draw_indirect(cmd, buffer, offset, 1, DRAW_ARGS);
                }
                Op::DrawIndexedIndirect {
                    buffer,
                    offset,
                    count,
                } => {
                    // One draw at a time without `multiDrawIndirect`.
                    let most = if shared.supported.multi_draw_indirect {
                        shared.limits.max_draw_indirect_count.max(1)
                    } else {
                        1
                    };
                    let mut done = 0;
                    while done < count {
                        let some = most.min(count - done);
                        let offset = offset + u64::from(done) * u64::from(INDEXED_ARGS);
                        raw.cmd_draw_indexed_indirect(cmd, buffer, offset, some, INDEXED_ARGS);
                        done += some;
                    }
                }
                Op::DrawIndexedIndirectCount {
                    buffer,
                    offset,
                    counts,
                    count_offset,
                    max,
                } => raw.cmd_draw_indexed_indirect_count(
                    cmd,
                    buffer,
                    offset,
                    counts,
                    count_offset,
                    max,
                    INDEXED_ARGS,
                ),
                Op::BeginMarker { at, len } => {
                    shared.names.begin(cmd, &render.text[at..at + len]);
                }
                Op::EndMarker => shared.names.end(cmd),
                Op::InsertMarker { at, len } => {
                    shared.names.insert(cmd, &render.text[at..at + len]);
                }
            }
        }
    }

    // ---------- State ----------

    pub fn set_vertex_buffer(&mut self, slot: u32, buffer: Buffer, offset: u64) {
        let what = "set_vertex_buffer";
        let Some(bound) = self.pass_buffer(what, buffer, offset, 4, BufferUsage::VERTEX) else {
            return;
        };
        let limits = &self.device.shared.limits;
        let most = (limits.max_vertex_input_bindings as usize).min(MAX_VERTEX_BUFFERS);
        if slot as usize >= most {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} at {slot}; this adapter allows {most}"),
            );
            return;
        }
        let render = &mut self.pass.render;
        render.ready = false;
        render.vertex[slot as usize] = Some(bound);
        // Vulkan binds no offset at a buffer's end; a draw that needs a vertex there is refused.
        if bound.size > 0 {
            render.push(Op::Vertex {
                slot,
                buffer: bound.raw,
                offset,
            });
        }
    }

    pub fn set_index_buffer(&mut self, buffer: Buffer, offset: u64, format: IndexFormat) {
        let wide = format == IndexFormat::U32;
        let align = if wide { 4 } else { 2 };
        let what = "set_index_buffer";
        let Some(bound) = self.pass_buffer(what, buffer, offset, align, BufferUsage::INDEX) else {
            return;
        };
        let render = &mut self.pass.render;
        render.index_ready = false;
        render.index = Some((bound, wide));
        if bound.size > 0 {
            render.push(Op::Index {
                buffer: bound.raw,
                offset,
                wide,
            });
        }
    }

    /// The buffer a pass binds from `offset` on, kept by the list; `None`, reported, when it
    /// cannot be, and draws are then skipped until another pipeline is set.
    fn pass_buffer(
        &mut self,
        what: &str,
        buffer: Buffer,
        offset: u64,
        align: u64,
        usage: BufferUsage,
    ) -> Option<Slot> {
        match self.pass.open {
            Open::Render => {}
            Open::SkippedRender => return None,
            Open::No | Open::Compute => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} outside a render pass"),
                );
                return None;
            }
        }
        let kept = self.use_buffer(buffer);
        let Some(info) = self.device.buffer_info(buffer).filter(|_| kept) else {
            self.pass.bound = Bound::Skip;
            self.report(
                ValidationKind::InvalidHandle,
                format!("{what}: buffer {buffer:?} was destroyed"),
            );
            return None;
        };
        let problem = if !info.usage.contains(usage) {
            Some(format!("lacks {usage:?}"))
        } else if offset > info.size || !offset.is_multiple_of(align) {
            Some(format!(
                "has {} bytes; offset {offset} must be in it and a multiple of {align}",
                info.size
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.pass.bound = Bound::Skip;
            let label = self.buffer_label(buffer);
            self.report(
                ValidationKind::EncoderState,
                format!("{what}: {label} {problem}"),
            );
            return None;
        }
        Some(Slot {
            buffer,
            raw: info.raw,
            offset,
            size: info.size - offset,
        })
    }

    /// The part of the target draws are scaled to, from its top left corner.
    pub fn set_viewport(&mut self, x: f32, y: f32, width: f32, height: f32) {
        if self.pass.open != Open::Render {
            return;
        }
        let limits = &self.device.shared.limits;
        let [least, most] = limits.viewport_bounds_range;
        let widest = limits.max_viewport_dimensions.map(|side| side as f32);
        // A NaN fails every one of these.
        let fits = x >= least
            && y >= least
            && width >= 0.0
            && height >= 0.0
            && width <= widest[0]
            && height <= widest[1]
            && x + width <= most
            && y + height <= most;
        if !fits {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "set_viewport {width} x {height} at {x}, {y}; this adapter allows {widest:?} \
                     from {least} to {most}"
                ),
            );
            return;
        }
        let render = &mut self.pass.render;
        render.empty = width == 0.0 || height == 0.0;
        if !render.empty {
            render.push(Op::Viewport(viewport(x, y, width, height)));
        }
    }

    /// The part of the target draws may touch.
    pub fn set_scissor(&mut self, x: u32, y: u32, width: u32, height: u32) {
        if self.pass.open != Open::Render {
            return;
        }
        let [wide, high] = self.pass.render.extent;
        let inside = |at: u32, size: u32, all: u32| at.checked_add(size).is_some_and(|e| e <= all);
        if !inside(x, width, wide) || !inside(y, height, high) {
            self.report(
                ValidationKind::EncoderState,
                format!("set_scissor {width} x {height} at {x}, {y} of a {wide} x {high} target"),
            );
            return;
        }
        let scissor = rect([x, y], [width, height]);
        self.pass.render.push(Op::Scissor(scissor));
    }

    // ---------- Draws ----------

    pub fn draw(
        &mut self,
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    ) {
        let what = "draw";
        let Some(compiled) = self.usable(what, Open::Render) else {
            return;
        };
        if !self.drawable(what, &compiled, false) {
            return;
        }
        let render = &self.pass.render;
        let problem = render
            .past(0, first_vertex, vertex_count)
            .or_else(|| render.past(1, first_instance, instance_count));
        self.push_draw(
            what,
            problem,
            Op::Draw {
                vertices: vertex_count,
                instances: instance_count,
                first_vertex,
                first_instance,
            },
        );
    }

    pub fn draw_indexed(
        &mut self,
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        base_vertex: i32,
        first_instance: u32,
    ) {
        let what = "draw_indexed";
        let Some(compiled) = self.usable(what, Open::Render) else {
            return;
        };
        if !self.drawable(what, &compiled, true) {
            return;
        }
        let render = &self.pass.render;
        let held = render
            .index
            .map_or(0, |(slot, wide)| slot.size / if wide { 4 } else { 2 });
        let end = u64::from(first_index) + u64::from(index_count);
        let problem = (index_count > 0 && end > held)
            .then(|| format!("indices up to {end}; the buffer bound holds {held}"))
            .or_else(|| render.past(1, first_instance, instance_count));
        self.push_draw(
            what,
            problem,
            Op::DrawIndexed {
                indices: index_count,
                instances: instance_count,
                first_index,
                base_vertex,
                first_instance,
            },
        );
    }

    /// Counts and records a draw, or reports what is wrong with it.
    fn push_draw(&mut self, what: &str, problem: Option<String>, op: Op) {
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, format!("{what}: {problem}"));
            return;
        }
        self.stats.draws += 1;
        let render = &mut self.pass.render;
        if !render.empty {
            render.push(op);
        }
    }

    /// One indexed draw whose arguments (`index_count, instance_count, first_index,
    /// base_vertex, first_instance`, 20 bytes) come from `args`.
    pub fn draw_indexed_indirect(&mut self, args: Buffer, offset: u64) {
        self.indexed_indirect("draw_indexed_indirect", args, offset, 1);
    }

    /// `count` indexed draws with tightly packed 20-byte arguments.
    pub fn multi_draw_indexed_indirect(&mut self, args: Buffer, offset: u64, count: u32) {
        self.indexed_indirect("multi_draw_indexed_indirect", args, offset, count);
    }

    fn indexed_indirect(&mut self, what: &str, args: Buffer, offset: u64, count: u32) {
        let Some(info) = self.indirect_buffer(args) else {
            return;
        };
        if count == 0 {
            return;
        }
        let op = Op::DrawIndexedIndirect {
            buffer: info.raw,
            offset,
            count,
        };
        let bytes = u64::from(count) * u64::from(INDEXED_ARGS);
        self.indirect_draw(what, &[(args, info, offset, bytes)], count, true, op);
    }

    /// Up to `max` indexed draws; the GPU reads the real count from `count` at `count_offset`.
    /// Without `DeviceCaps::multi_draw_indirect_count` this issues all `max` draws, so callers
    /// must leave unused argument slots with zero instances (GPU culling does).
    pub fn draw_indexed_indirect_count(
        &mut self,
        args: Buffer,
        args_offset: u64,
        count: Buffer,
        count_offset: u64,
        max: u32,
    ) {
        let what = "draw_indexed_indirect_count";
        if !self.device.caps().multi_draw_indirect_count {
            self.indexed_indirect(what, args, args_offset, max);
            return;
        }
        let Some(info) = self.indirect_buffer(args) else {
            return;
        };
        if max == 0 {
            return;
        }
        let Some(counts) = self.indirect_buffer(count) else {
            return;
        };
        let most = self.device.shared.limits.max_draw_indirect_count;
        if max > most {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} of {max} draws; this adapter allows {most}"),
            );
            return;
        }
        let op = Op::DrawIndexedIndirectCount {
            buffer: info.raw,
            offset: args_offset,
            counts: counts.raw,
            count_offset,
            max,
        };
        let bytes = u64::from(max) * u64::from(INDEXED_ARGS);
        let read = [
            (args, info, args_offset, bytes),
            (count, counts, count_offset, 4),
        ];
        self.indirect_draw(what, &read, max, true, op);
    }

    /// One draw whose arguments (`vertex_count, instance_count, first_vertex, first_instance`, 16
    /// bytes) come from `args`.
    pub fn draw_indirect(&mut self, args: Buffer, offset: u64) {
        let Some(info) = self.indirect_buffer(args) else {
            return;
        };
        let op = Op::DrawIndirect {
            buffer: info.raw,
            offset,
        };
        let read = [(args, info, offset, u64::from(DRAW_ARGS))];
        self.indirect_draw("draw_indirect", &read, 1, false, op);
    }

    /// Records `op`, up to `max` draws that read `reads`: buffers with the offset and bytes read.
    fn indirect_draw(
        &mut self,
        what: &str,
        reads: &[(Buffer, BufferInfo, u64, u64)],
        max: u32,
        indexed: bool,
        op: Op,
    ) {
        for (buffer, info, offset, bytes) in reads {
            if !self.indirect_range(what, (*buffer, info), *offset, Some(*bytes)) {
                return;
            }
        }
        let Some(compiled) = self.usable(what, Open::Render) else {
            return;
        };
        if !self.drawable(what, &compiled, indexed) {
            return;
        }
        let mut problem = None;
        for (buffer, info, offset, bytes) in reads {
            self.note(AliasEvent::Use((*buffer).into()));
            let span = Span::bytes(*offset, *bytes);
            let access = AccessScope::INDIRECT;
            if !self.pass.uses.add_buffer(info.raw, span, access) {
                problem = Some(clash(*buffer));
            }
        }
        if problem.is_none() {
            self.stats.indirect_draws += max;
        }
        self.push_draw(what, problem, op);
    }

    /// Checks what a draw has bound, once until something changes, and binds the sets it needs;
    /// `false`, reported, when it cannot run.
    fn drawable(&mut self, what: &str, compiled: &Compiled, indexed: bool) -> bool {
        let mut problem = None;
        if !self.pass.render.ready {
            problem = self
                .add_groups(compiled)
                .or_else(|| self.add_vertex_buffers(compiled));
            self.pass.render.ready = problem.is_none();
        }
        if problem.is_none() && indexed && !self.pass.render.index_ready {
            problem = self.add_index_buffer();
            self.pass.render.index_ready = problem.is_none();
        }
        if let Some(problem) = problem {
            self.report(ValidationKind::EncoderState, format!("{what}: {problem}"));
            return false;
        }
        let pass = &mut self.pass;
        for index in 0..compiled.groups.len() {
            if let Some(group) = &pass.groups[index]
                && pass.dirty & (1 << index) != 0
            {
                pass.dirty &= !(1 << index);
                pass.render.push(Op::Set {
                    layout: compiled.layout,
                    index: index as u32,
                    set: group.set,
                });
            }
        }
        true
    }

    /// Adds the vertex buffers `compiled` reads to the pass's uses, and counts the vertices and
    /// instances they hold; or says what is wrong.
    fn add_vertex_buffers(&mut self, compiled: &Compiled) -> Option<String> {
        let raster = compiled.raster.as_ref()?;
        let mut limits = [u64::MAX; 2];
        for (at, wanted) in raster.vertex_buffers.iter().enumerate() {
            let Some(bound) = self.pass.render.vertex[at] else {
                return Some(format!("the pipeline needs a vertex buffer at {at}"));
            };
            let held = if wanted.reach > bound.size {
                0
            } else if wanted.stride == 0 || wanted.reach == 0 {
                u64::MAX
            } else {
                (bound.size - wanted.reach) / wanted.stride + 1
            };
            let limit = &mut limits[usize::from(wanted.per_instance)];
            *limit = held.min(*limit);
            // Vulkan has nothing bound there (`set_vertex_buffer`), so not even a draw of no
            // vertices may run (VUID-vkCmdDraw-None-04007).
            if bound.size == 0 {
                return Some(format!("the vertex buffer at {at} has no bytes"));
            }
            let span = Span::bytes(bound.offset, bound.size);
            let access = AccessScope::VERTEX;
            if !self.pass.uses.add_buffer(bound.raw, span, access) {
                return Some(clash(bound.buffer));
            }
        }
        self.pass.render.limits = limits;
        None
    }

    fn add_index_buffer(&mut self) -> Option<String> {
        let Some((bound, _)) = self.pass.render.index else {
            return Some("no index buffer is set".into());
        };
        if bound.size == 0 {
            return Some("the index buffer has no bytes".into());
        }
        let span = Span::bytes(bound.offset, bound.size);
        let access = AccessScope::INDEX;
        (!self.pass.uses.add_buffer(bound.raw, span, access)).then(|| clash(bound.buffer))
    }
}
