//! The virtual texturing render feature (REND-39): one page format's system, atlas and
//! feedback in the renderer's frame.
//!
//! [`VirtualTextureFeature`] owns a [`VirtualTextureSystem`] and its [`VtGpu`]. Each frame, in
//! `prepare`, it takes the feedback that has landed, runs [`VirtualTextureSystem::update`]
//! against its page source and writes the frame's uploads; then it publishes what materials
//! bind for each texture ([`VtBindingTable`]). Materials sample a texture with `vt_sample`
//! through their own group 3, which the material system declares, and write feedback from the
//! visibility buffer's resolve: one pixel of each `r.vt.feedback_scale`² block, at a phase that
//! moves each frame ([`crate::resolve_feedback_phase`]), into the feedback buffer
//! ([`VT_FEEDBACK`], [`crate::VtFeedbackHeader`]). There is no feedback raster pass.
//!
//! In the first main view of a frame, `vt.feedback_readback` (at `PostOpaque`, after the
//! resolve and the translucent passes) reads the buffer in the frame's own command list and
//! clears it; the read lands a frame or two later and `prepare` takes it without waiting. Other
//! views write into the same buffer, so their pages are asked for too, and their words are
//! read with the next main view's.
//!
//! Textures are added through [`VirtualTextures`], a handle the game keeps: by name, so a
//! material instance names the texture it samples.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_asset_db::AssetId;
use euc_io::ResidencyManager;
use euc_memory::{MemorySystem, PressureLevel, SubscriptionId};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, DebugView, InsertionPoint, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, ResourceUse, UseKind, View, ViewKind, OUTPUT,
    VT_RESIDENCY_LEGEND,
};
use euc_rhi::{
    AccessScope, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, Readback, Sampler, ShaderStages,
    StoreOp, Texture,
};

use crate::budget::AtlasCharge;
use crate::format::{VtHeader, VtIndex, VtPageFormat};
use crate::gpu::{VtGpu, FEEDBACK_IN_FLIGHT};
use crate::io::IoPageSource;
use crate::layout::VirtualTextureId;
use crate::prefetch::{PrefetchId, PrefetchStatus, VtPrefetch, VtRegion};
use crate::shader::{VtFeedbackHeader, VT_FEEDBACK_WGSL, VT_RESIDENCY_WGSL, VT_WGSL};
use crate::system::{
    PageArrival, PageSource, VirtualTextureSystem, VtSettings, VtStats, ANISOTROPY, ATLAS_SIZE,
    FEEDBACK_SCALE, MAX_REQUESTS_IN_FLIGHT, MAX_UPLOADS_PER_FRAME, PAGE_SIZE, PREFETCH_HOLD_FRAMES,
    PREFETCH_MAX_IN_FLIGHT, PRESSURE_CRITICAL_PCT, PRESSURE_HARD_PCT, PRESSURE_RECOVER_FRAMES,
    PRESSURE_SOFT_PCT, TEXTURE_BUDGET_PCT,
};
use crate::{PageKey, VtError};

/// The feature's name; its counters are `vt.*`.
pub const VT_FEATURE: &str = "vt";
/// The resolve's feedback buffer in a view's graph: imported by [`VirtualTextureFeature`],
/// written by material passes that sample a virtual texture (`BufferWrite::Storage` at
/// `MaterialResolve`), read and cleared by [`VT_FEEDBACK_PASS`].
pub const VT_FEEDBACK: &str = "vt.feedback";
/// Reads the feedback buffer in the frame's list and clears its words, at `PostOpaque`.
pub const VT_FEEDBACK_PASS: &str = "vt.feedback_readback";
/// The `vt_residency` debug view (REND-45): clears the residency words at `PreDepth`, before
/// the materials' debug variants write them.
pub const VT_RESIDENCY_CLEAR_PASS: &str = "vt.residency_clear";
/// The `vt_residency` debug view (REND-45): colours the output's pixels that sample a virtual
/// texture by their residency class, at `Debug`, over the renderer's grey.
pub const VT_RESIDENCY_PASS: &str = "vt.residency";

/// The overlay's fragment shader, after [`VT_WGSL`], [`VT_FEEDBACK_WGSL`] and
/// [`VT_RESIDENCY_WGSL`]: the class each pixel's word holds, in the legend's colour.
fn residency_overlay_wgsl() -> String {
    let mut colors = String::new();
    for (class, (_, rgb)) in VT_RESIDENCY_LEGEND.iter().enumerate() {
        let [r, g, b] = rgb.map(crate::cook::srgb_to_linear);
        colors.push_str(&format!(
            "        case {}u: {{ return vec3<f32>({r:.6}, {g:.6}, {b:.6}); }}\n",
            class + 1
        ));
    }
    format!(
        "{VIEW_WGSL}{FULLSCREEN_WGSL}{VT_WGSL}{VT_FEEDBACK_WGSL}{VT_RESIDENCY_WGSL}
@group(1) @binding(0) var<storage, read> vt_residency_words: VtFeedbackBuffer;

fn vt_residency_color(word: u32) -> vec3<f32> {{
    switch word {{
{colors}        default: {{ return vec3<f32>(-1.0); }}
    }}
}}

@fragment
fn fs_vt_residency(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{
    let px = vec2<u32>(pos.xy * u_view.output.zw);
    let i = vt_residency_slot(vt_residency_words.header, px);
    if (i < 0) {{
        discard;
    }}
    let c = vt_residency_color(vt_residency_words.words[u32(i)]);
    if (c.x < 0.0) {{
        discard;
    }}
    return vec4<f32>(c, 1.0);
}}
"
    )
}

/// The overlay's pipeline for one output format, and its group 1 layout.
#[derive(Clone, Copy)]
struct ResidencyOverlay {
    format: Format,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
}
/// Frames a replaced feedback buffer is kept before it is destroyed.
const RETIRE_FRAMES: u64 = 4;

/// What a material binds for one virtual texture: its parameters, its indirection texture and
/// the atlas of its page format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VtBinding {
    pub id: VirtualTextureId,
    pub params: Buffer,
    pub table: Texture,
    pub atlas: Texture,
}

/// Everything materials bind for virtual textures, published by [`VirtualTextureFeature`]
/// each frame. `revision` changes whenever any handle in it does, so a material system
/// rebuilds the groups that hold the old ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VtBindingTable {
    pub revision: u64,
    /// The atlas's sampler: linear, clamping, no mips.
    pub sampler: Option<Sampler>,
    /// The resolve's feedback buffer: [`VtFeedbackHeader`], then two words a cell.
    pub feedback: Option<Buffer>,
    /// Textures by the name they were added under.
    pub textures: BTreeMap<String, VtBinding>,
}

/// The binding table, shared between the feature and the material system.
pub type SharedVtBindings = Arc<Mutex<VtBindingTable>>;

/// Where a feature's pages come from.
pub enum VtPages {
    /// Cooked textures stored as assets, read through the IO service
    /// ([`VirtualTextures::add_streamed`]).
    Io(IoPageSource),
    /// Anything else: a test's model, a game's own store ([`VirtualTextures::add`]).
    Custom(Box<dyn PageSource + Send>),
}

impl PageSource for VtPages {
    fn request(&mut self, key: PageKey, priority: euc_io::IoPriority, deadline_frames: u32) {
        match self {
            VtPages::Io(s) => s.request(key, priority, deadline_frames),
            VtPages::Custom(s) => s.request(key, priority, deadline_frames),
        }
    }

    fn cancel(&mut self, key: PageKey) {
        match self {
            VtPages::Io(s) => s.cancel(key),
            VtPages::Custom(s) => s.cancel(key),
        }
    }

    fn poll(&mut self, out: &mut Vec<PageArrival>) {
        match self {
            VtPages::Io(s) => s.poll(out),
            VtPages::Custom(s) => s.poll(out),
        }
    }
}

struct VtState {
    system: VirtualTextureSystem,
    pages: VtPages,
    names: BTreeMap<String, VirtualTextureId>,
    /// Added or removed since the last `prepare`: the GPU side follows there.
    added: Vec<(String, VirtualTextureId)>,
    removed: Vec<(String, VirtualTextureId)>,
    /// Landed feedback kept for [`VirtualTextures::take_feedback`], while asked for.
    keep_feedback: bool,
    kept: Vec<(u64, Vec<u32>)>,
    /// Materials write feedback; off freezes what is asked for.
    feedback_on: bool,
    /// The last frame `prepare` ran: hints' deadlines count from it.
    frame: u64,
    /// Where the atlas is charged.
    residency: Option<AtlasCharge>,
}

fn level_from(v: u8) -> PressureLevel {
    match v {
        0 => PressureLevel::Ok,
        1 => PressureLevel::Soft,
        2 => PressureLevel::Hard,
        _ => PressureLevel::Critical,
    }
}

fn level_to(level: PressureLevel) -> u8 {
    match level {
        PressureLevel::Ok => 0,
        PressureLevel::Soft => 1,
        PressureLevel::Hard => 2,
        PressureLevel::Critical => 3,
    }
}

/// The game's handle on a [`VirtualTextureFeature`]: adds and removes textures by name and
/// reads the system's state. Cheap to clone.
#[derive(Clone)]
pub struct VirtualTextures {
    state: Arc<Mutex<VtState>>,
    bindings: SharedVtBindings,
    /// The memory pressure level, set from any thread without a lock (a pressure callback may
    /// run inside a `Drop`); `prepare` hands it to the system.
    pressure: Arc<AtomicU8>,
}

impl VirtualTextures {
    fn lock(&self) -> MutexGuard<'_, VtState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Adds a texture whose pages the custom page source serves. Its GPU side is made in the
    /// next frame's `prepare`; until then materials naming it sample their placeholder.
    pub fn add(&self, name: &str, header: &VtHeader) -> Result<VirtualTextureId, VtError> {
        let mut state = self.lock();
        if state.names.contains_key(name) {
            return Err(VtError::Layout(format!(
                "a virtual texture named {name} exists"
            )));
        }
        let id = state.system.add(header)?;
        state.names.insert(name.to_string(), id);
        state.added.push((name.to_string(), id));
        Ok(id)
    }

    /// Adds a cooked texture stored as `asset`, whose header and index [`crate::VtOpen`] read.
    /// Refused unless the feature reads pages through the IO service.
    pub fn add_streamed(
        &self,
        name: &str,
        asset: AssetId,
        index: VtIndex,
    ) -> Result<VirtualTextureId, VtError> {
        let mut state = self.lock();
        if !matches!(state.pages, VtPages::Io(_)) {
            return Err(VtError::Io(
                "this feature's pages do not come from the IO service".into(),
            ));
        }
        if state.names.contains_key(name) {
            return Err(VtError::Layout(format!(
                "a virtual texture named {name} exists"
            )));
        }
        let id = state.system.add(&index.header)?;
        if let VtPages::Io(source) = &mut state.pages {
            source.insert(id, asset, index);
        }
        state.names.insert(name.to_string(), id);
        state.added.push((name.to_string(), id));
        Ok(id)
    }

    /// Removes a texture: its slots are freed and its reads cancelled.
    pub fn remove(&self, name: &str) {
        let mut state = self.lock();
        let Some(id) = state.names.remove(name) else {
            return;
        };
        state.system.remove(id);
        if let VtPages::Io(source) = &mut state.pages {
            source.remove(id);
        }
        state.added.retain(|(_, a)| *a != id);
        state.removed.push((name.to_string(), id));
    }

    pub fn id(&self, name: &str) -> Option<VirtualTextureId> {
        self.lock().names.get(name).copied()
    }

    pub fn stats(&self) -> VtStats {
        self.lock().system.stats().clone()
    }

    pub fn residency_hash(&self) -> u64 {
        self.lock().system.residency_hash()
    }

    /// The table materials bind from ([`VtBindingTable`]).
    pub fn bindings(&self) -> SharedVtBindings {
        self.bindings.clone()
    }

    /// Turns the resolve's feedback writes on or off from the next frame. Off, nothing new is
    /// asked for and what is resident stays until something asks again: for inspecting a
    /// frozen residency, and for measuring what the writes cost. On by default.
    pub fn set_feedback_enabled(&self, on: bool) {
        self.lock().feedback_on = on;
    }

    /// Keeps every feedback frame that lands from now on, for [`Self::take_feedback`]: tools
    /// and tests that check what the resolve asked for. Off by default.
    pub fn set_keep_feedback(&self, on: bool) {
        let mut state = self.lock();
        state.keep_feedback = on;
        if !on {
            state.kept.clear();
        }
    }

    /// The feedback frames kept since the last call, oldest first: the frame each was written
    /// in and its words, two a cell, rows in order.
    pub fn take_feedback(&self) -> Vec<(u64, Vec<u32>)> {
        std::mem::take(&mut self.lock().kept)
    }

    /// Asks for a region of the texture named `name` down to `mip`, wanted within
    /// `deadline_frames` frames of the last one prepared: a gameplay hint (REND-42). See
    /// [`VirtualTextureSystem::prefetch`] for how hints rank against feedback.
    pub fn prefetch(
        &self,
        name: &str,
        region: VtRegion,
        mip: u8,
        deadline_frames: u32,
    ) -> Result<PrefetchId, VtError> {
        let mut state = self.lock();
        let hint = Self::hint(&state, name, region, mip, deadline_frames)?;
        state.system.prefetch(hint)
    }

    /// Changes a live hint, keeping its handle: a camera path that changed. False when the
    /// hint has ended.
    pub fn replace_prefetch(
        &self,
        id: PrefetchId,
        name: &str,
        region: VtRegion,
        mip: u8,
        deadline_frames: u32,
    ) -> Result<bool, VtError> {
        let mut state = self.lock();
        let hint = Self::hint(&state, name, region, mip, deadline_frames)?;
        state.system.replace_prefetch(id, hint)
    }

    fn hint(
        state: &VtState,
        name: &str,
        region: VtRegion,
        mip: u8,
        deadline_frames: u32,
    ) -> Result<VtPrefetch, VtError> {
        let vt = *state
            .names
            .get(name)
            .ok_or_else(|| VtError::Layout(format!("no virtual texture named {name}")))?;
        Ok(VtPrefetch {
            vt,
            region,
            mip,
            due_frame: state.frame + u64::from(deadline_frames),
        })
    }

    /// Ends a hint. False when it had already ended.
    pub fn cancel_prefetch(&self, id: PrefetchId) -> bool {
        self.lock().system.cancel_prefetch(id)
    }

    /// How far a hint has got: a loading screen can wait for [`PrefetchStatus::ready`].
    pub fn prefetch_status(&self, id: PrefetchId) -> Option<PrefetchStatus> {
        self.lock().system.prefetch_status(id)
    }

    /// Sets the priority weight of the texture named `name` (1 by default; see
    /// [`VirtualTextureSystem::set_weight`]).
    pub fn set_weight(&self, name: &str, weight: f32) {
        let mut state = self.lock();
        if let Some(id) = state.names.get(name).copied() {
            state.system.set_weight(id, weight);
        }
    }

    /// Reports the memory pressure level; the atlas follows from the next frame. Takes no
    /// lock, so it may be called from a pressure callback.
    pub fn set_memory_pressure(&self, level: PressureLevel) {
        self.pressure.store(level_to(level), Ordering::Relaxed);
    }

    /// Follows the process's memory pressure ([`MemorySystem::on_pressure`]) from now on, and
    /// takes its level now. Unsubscribe with [`MemorySystem::unsubscribe`].
    pub fn follow_memory_pressure(&self) -> SubscriptionId {
        let pressure = self.pressure.clone();
        let id = MemorySystem::on_pressure(Box::new(move |level| {
            pressure.store(level_to(level), Ordering::Relaxed);
        }));
        self.set_memory_pressure(MemorySystem::pressure());
        id
    }

    /// Sets the atlas's budget in bytes directly (`None`: only `r.vt.atlas_size` limits it).
    /// A manager given to [`VirtualTextures::charge_to`] sets it every frame instead.
    pub fn set_budget_bytes(&self, bytes: Option<u64>) {
        self.lock().system.set_budget_bytes(bytes);
    }

    /// Charges the atlas to `manager`'s texture budget from the next frame (`None` stops):
    /// see [`AtlasCharge`].
    pub fn charge_to(&self, manager: Option<Arc<ResidencyManager>>) {
        let mut state = self.lock();
        let format = state.system.format();
        if let Some(old) = state.residency.take() {
            old.detach(&mut state.system);
        }
        state.residency = manager.map(|m| AtlasCharge::new(m, format));
    }

    /// Runs `f` over the system: its page tables, slots and last frame.
    pub fn with_system<R>(&self, f: impl FnOnce(&VirtualTextureSystem) -> R) -> R {
        f(&self.lock().system)
    }
}

/// The resolve's feedback buffer and the reads of it in flight.
struct ResolveFeedback {
    buffer: Buffer,
    header: VtFeedbackHeader,
    capacity: u64,
    pending: Arc<Mutex<VecDeque<(u64, Readback)>>>,
}

/// Counters taken at the end of `prepare`.
#[derive(Clone, Copy, Debug, Default)]
struct Counters {
    textures: u64,
    feedback_skipped: u64,
    feedback_cells: u64,
    memory_bytes: u64,
}

/// The render feature: see the module docs.
pub struct VirtualTextureFeature {
    settings: VtSettings,
    format: VtPageFormat,
    state: Arc<Mutex<VtState>>,
    bindings: SharedVtBindings,
    gpu: Option<VtGpu>,
    feedback: Option<ResolveFeedback>,
    retired: Vec<(u64, Buffer)>,
    /// The frame whose main view last read the feedback.
    read_frame: Option<u64>,
    /// This frame's debug view is `vt_residency` (REND-45).
    residency: bool,
    /// The residency overlay's pipeline, made the first time the view is drawn.
    overlay: Option<ResidencyOverlay>,
    feedback_skipped: Arc<Mutex<u64>>,
    pressure: Arc<AtomicU8>,
    counters: Counters,
    stats: VtStats,
    pressure_applied: PressureLevel,
    error: Option<String>,
}

impl VirtualTextureFeature {
    pub const NAME: &'static str = VT_FEATURE;

    /// A feature over one atlas of `format` pages, reading pages from `pages`.
    pub fn new(settings: VtSettings, format: VtPageFormat, pages: VtPages) -> Self {
        let state = VtState {
            system: VirtualTextureSystem::new(settings, format),
            pages,
            names: BTreeMap::new(),
            added: Vec::new(),
            removed: Vec::new(),
            keep_feedback: false,
            kept: Vec::new(),
            feedback_on: true,
            frame: 0,
            residency: None,
        };
        Self {
            settings,
            format,
            state: Arc::new(Mutex::new(state)),
            bindings: Arc::new(Mutex::new(VtBindingTable::default())),
            gpu: None,
            feedback: None,
            retired: Vec::new(),
            read_frame: None,
            residency: false,
            overlay: None,
            feedback_skipped: Arc::new(Mutex::new(0)),
            pressure: Arc::new(AtomicU8::new(0)),
            counters: Counters::default(),
            stats: VtStats::default(),
            pressure_applied: PressureLevel::Ok,
            error: None,
        }
    }

    /// The handle a game adds textures through.
    pub fn handle(&self) -> VirtualTextures {
        VirtualTextures {
            state: self.state.clone(),
            bindings: self.bindings.clone(),
            pressure: self.pressure.clone(),
        }
    }

    pub fn format(&self) -> VtPageFormat {
        self.format
    }

    /// The last GPU error, if the feature stopped on one.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn bindings(&self) -> MutexGuard<'_, VtBindingTable> {
        self.bindings.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Makes and removes the GPU side of textures added and removed since the last frame.
    fn follow_textures(&mut self, device: &Device, state: &mut VtState) -> Result<(), VtError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let removed = std::mem::take(&mut state.removed);
        let added = std::mem::take(&mut state.added);
        if removed.is_empty() && added.is_empty() {
            return Ok(());
        }
        let mut table = self.bindings.lock().unwrap_or_else(|p| p.into_inner());
        for (name, id) in removed {
            table.textures.remove(&name);
            gpu.remove(device, id);
        }
        for (name, id) in &added {
            let Some(header) = state.system.header(*id).copied() else {
                continue;
            };
            gpu.add(device, *id, &header)?;
            let (params, table_texture) = gpu.resources(*id).expect("just added");
            table.textures.insert(
                name.clone(),
                VtBinding {
                    id: *id,
                    params,
                    table: table_texture,
                    atlas: gpu.atlas(),
                },
            );
        }
        // The new indirection textures start from the system's tables: the top mip was asked
        // for when the texture was added, and may already be resident.
        gpu.write_tables(device, &state.system)?;
        table.revision += 1;
        Ok(())
    }

    /// The feedback buffer sized for the first main view, and this frame's header in it.
    fn follow_view(
        &mut self,
        device: &Device,
        views: &[View],
        frame: u64,
        on: bool,
    ) -> Result<(), VtError> {
        let main = views.iter().find(|v| v.kind == ViewKind::Main);
        let header = match main {
            Some(v) => VtFeedbackHeader::new(
                v.alloc_width.max(v.width),
                v.alloc_height.max(v.height),
                self.settings.feedback_scale,
                frame,
            ),
            None => VtFeedbackHeader {
                enabled: 0,
                ..VtFeedbackHeader::default()
            },
        };
        let header = VtFeedbackHeader {
            enabled: u32::from(on && header.enabled != 0),
            ..header
        }
        .with_residency(self.residency && main.is_some());
        let need = VtFeedbackHeader::BYTES + header.words_bytes().max(8) + header.residency_bytes();
        let grow = self.feedback.as_ref().is_none_or(|f| f.capacity < need);
        if grow {
            let buffer = device
                .create_buffer(&BufferDesc::new(
                    "vt.feedback",
                    need,
                    BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
                ))
                .map_err(|e| VtError::Gpu(e.to_string()))?;
            if let Some(old) = self.feedback.take() {
                self.retired.push((frame, old.buffer));
            }
            self.feedback = Some(ResolveFeedback {
                buffer,
                header,
                capacity: need,
                pending: Arc::new(Mutex::new(VecDeque::new())),
            });
            let mut table = self.bindings();
            table.feedback = Some(buffer);
            table.revision += 1;
        }
        let feedback = self.feedback.as_mut().expect("made above");
        // A smaller view keeps the buffer; words past its cells stay zero.
        feedback.header = header;
        device
            .write_buffer(feedback.buffer, 0, &header.to_bytes())
            .map_err(|e| VtError::Gpu(e.to_string()))?;
        let keep_after = frame.saturating_sub(RETIRE_FRAMES);
        let (old, keep): (Vec<_>, Vec<_>) =
            self.retired.drain(..).partition(|(at, _)| *at < keep_after);
        self.retired = keep;
        for (_, buffer) in old {
            device.destroy_buffer(buffer);
        }
        Ok(())
    }

    /// The feedback reads that have landed, oldest first; never waits.
    fn collect(&mut self, device: &Device) -> Vec<(u64, Vec<u32>)> {
        let Some(feedback) = &self.feedback else {
            return Vec::new();
        };
        device.poll();
        let mut out = Vec::new();
        let mut pending = feedback.pending.lock().unwrap_or_else(|p| p.into_inner());
        while let Some((frame, read)) = pending.front_mut() {
            let frame = *frame;
            match read.try_take() {
                None => break,
                Some(result) => {
                    pending.pop_front();
                    if let Ok(bytes) = result {
                        let words = bytes
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|c| u32::from_le_bytes(*c))
                            .collect();
                        out.push((frame, words));
                    }
                }
            }
        }
        out
    }

    fn run_prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), VtError> {
        let device = ctx.device;
        if self.gpu.is_none() {
            let gpu = VtGpu::new(device, self.settings, self.format)?;
            let mut table = self.bindings();
            table.sampler = Some(gpu.sampler());
            table.revision += 1;
            drop(table);
            self.gpu = Some(gpu);
        }
        if let Some(gpu) = &mut self.gpu
            && gpu.anisotropy() != self.settings.anisotropy.max(1)
        {
            gpu.set_anisotropy(device, self.settings.anisotropy)?;
        }
        let landed = self.collect(device);
        let state = self.state.clone();
        let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
        self.follow_textures(device, &mut state)?;
        for (frame, words) in &landed {
            state.system.submit_feedback(*frame, words);
        }
        if state.keep_feedback {
            state.kept.extend(landed);
        }
        state.frame = ctx.frame;
        self.residency = ctx.debug_view == DebugView::VtResidency;
        let VtState {
            system,
            pages,
            residency,
            ..
        } = &mut *state;
        system.on_memory_pressure(level_from(self.pressure.load(Ordering::Relaxed)));
        if let Some(charge) = residency.as_ref() {
            charge.before_update(system);
        }
        let frame = system.update(ctx.frame, pages);
        if let Some(gpu) = &mut self.gpu
            && gpu.apply(device, frame)?
        {
            // The atlas resized: materials rebind the new one.
            let atlas = gpu.atlas();
            let mut table = self.bindings.lock().unwrap_or_else(|p| p.into_inner());
            for binding in table.textures.values_mut() {
                binding.atlas = atlas;
            }
            table.revision += 1;
        }
        if let Some(charge) = residency {
            charge.after_update(system);
        }
        self.stats = system.stats().clone();
        self.pressure_applied = system.applied_pressure();
        let textures = system.textures().count() as u64;
        let feedback_on = state.feedback_on;
        drop(state);
        self.follow_view(device, ctx.views, ctx.frame, feedback_on)?;
        let header = self.feedback.as_ref().map(|f| f.header).unwrap_or_default();
        self.counters = Counters {
            textures,
            feedback_skipped: *self
                .feedback_skipped
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
            feedback_cells: u64::from(header.size[0]) * u64::from(header.size[1]),
            memory_bytes: self.gpu.as_ref().map_or(0, VtGpu::memory_bytes)
                + self.feedback.as_ref().map_or(0, |f| f.capacity),
        };
        Ok(())
    }
}

impl VirtualTextureFeature {
    /// The residency overlay's pipeline for `format`, made on first use; `None` if it fails.
    fn overlay_pipeline(&mut self, ctx: &BuildContext<'_>) -> Option<ResidencyOverlay> {
        if let Some(o) = self.overlay.filter(|o| o.format == ctx.output_format) {
            return Some(o);
        }
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "vt.residency",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::FRAGMENT,
                    BindingType::STORAGE_READ,
                )],
            ))
            .inspect_err(|e| eprintln!("renderer: the vt_residency view is off: {e}"))
            .ok()?;
        let source = residency_overlay_wgsl();
        let mut desc =
            GraphicsPipelineDesc::new("vt.residency", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_vt_residency"));
        desc.color_targets = vec![ColorTarget::new(ctx.output_format)];
        desc.layouts = vec![ctx.view_layout, layout];
        let pipeline = ready_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
            .inspect_err(|e| eprintln!("renderer: the vt_residency view is off: {e}"))
            .ok()?;
        let overlay = ResidencyOverlay {
            format: ctx.output_format,
            pipeline,
            layout,
        };
        self.overlay = Some(overlay);
        Some(overlay)
    }

    /// The `vt_residency` view's passes in a main view: clear the residency words before the
    /// materials write them, and draw their classes over the output after the renderer's
    /// debug pass.
    fn build_residency(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(header) = self.feedback.as_ref().map(|f| f.header) else {
            return;
        };
        if view.kind != ViewKind::Main || header.residency == 0 {
            return;
        }
        let Some(overlay) = self.overlay_pipeline(ctx) else {
            return;
        };
        let offset = VtFeedbackHeader::BYTES + header.words_bytes();
        let bytes = header.residency_bytes();
        graph.add_pass(
            VT_RESIDENCY_CLEAR_PASS,
            InsertionPoint::PreDepth,
            PassKind::Copy,
            move |pass| {
                let buffer = pass
                    .buffer(VT_FEEDBACK)
                    .map(|b| pass.write_buffer(b, BufferWrite::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(buffer) = buffer.and_then(|b| ctx.buffer(b)) {
                        ctx.encoder.clear_buffer(buffer, offset, Some(bytes));
                    }
                })
            },
        );
        let view_layout = ctx.view_layout;
        graph.add_pass(
            VT_RESIDENCY_PASS,
            InsertionPoint::Debug,
            PassKind::Raster,
            move |pass| {
                let buffer = pass
                    .buffer(VT_FEEDBACK)
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                if let Some(output) = pass.texture(OUTPUT) {
                    pass.color_target(0, output, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(buffer), Some(uniforms)) =
                        (buffer.and_then(|b| ctx.buffer(b)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(overlay.pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(uniforms)],
                    );
                    ctx.bind_sequential(
                        1,
                        "vt.residency",
                        overlay.layout,
                        [BindingResource::buffer(buffer)],
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
    }
}

impl RenderFeature for VirtualTextureFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Creates the feedback buffer, so it builds before the material passes that write it.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::creates(VT_FEEDBACK),
            ResourceUse::new(InsertionPoint::PostOpaque, VT_FEEDBACK, UseKind::Modify),
            // The `vt_residency` view draws over the renderer's debug pass.
            ResourceUse::new(InsertionPoint::Debug, OUTPUT, UseKind::Modify),
        ]
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if self.error.is_some() {
            return Ok(());
        }
        if let Err(e) = self.run_prepare(ctx) {
            // Virtual textures stop; materials keep sampling what is resident.
            eprintln!("renderer: virtual texturing stopped: {e}");
            self.error = Some(e.to_string());
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow || self.error.is_some() {
            return;
        }
        let Some(feedback) = &self.feedback else {
            return;
        };
        graph.import_buffer(VT_FEEDBACK, feedback.buffer, AccessScope::COPY_DST);
        if self.residency {
            self.build_residency(view, graph, ctx);
        }
        let Some(feedback) = &self.feedback else {
            return;
        };
        // The first main view of the frame reads the words every view wrote since the last
        // read, and clears them.
        if view.kind != ViewKind::Main || self.read_frame == Some(ctx.frame) {
            return;
        }
        self.read_frame = Some(ctx.frame);
        let header = feedback.header;
        let pending = feedback.pending.clone();
        let skipped = self.feedback_skipped.clone();
        let frame = ctx.frame;
        let bytes = header.words_bytes();
        graph.add_pass(
            VT_FEEDBACK_PASS,
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let buffer = pass
                    .buffer(VT_FEEDBACK)
                    .map(|b| pass.write_buffer(b, BufferWrite::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    let Some(buffer) = buffer.and_then(|b| ctx.buffer(b)) else {
                        return;
                    };
                    if header.enabled != 0 && bytes > 0 {
                        let mut pending = pending.lock().unwrap_or_else(|p| p.into_inner());
                        if pending.len() >= FEEDBACK_IN_FLIGHT {
                            *skipped.lock().unwrap_or_else(|p| p.into_inner()) += 1;
                        } else if let Ok(read) =
                            ctx.encoder
                                .read_buffer(buffer, VtFeedbackHeader::BYTES, bytes)
                        {
                            pending.push_back((frame, read));
                        }
                    }
                    // Only the feedback words: the residency view's, after them, are read
                    // at `Debug` and cleared at the next frame's `PreDepth`.
                    if bytes > 0 {
                        ctx.encoder
                            .clear_buffer(buffer, VtFeedbackHeader::BYTES, Some(bytes));
                    }
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[
            FEEDBACK_SCALE,
            ATLAS_SIZE,
            PAGE_SIZE,
            MAX_UPLOADS_PER_FRAME,
            MAX_REQUESTS_IN_FLIGHT,
            PREFETCH_MAX_IN_FLIGHT,
            PREFETCH_HOLD_FRAMES,
            TEXTURE_BUDGET_PCT,
            PRESSURE_SOFT_PCT,
            PRESSURE_HARD_PCT,
            PRESSURE_CRITICAL_PCT,
            PRESSURE_RECOVER_FRAMES,
            ANISOTROPY,
        ]
    }

    /// `r.vt.feedback_scale` and `r.vt.anisotropy` apply from the next frame. The atlas and
    /// page sizes and the per-frame caps are read when the feature is made
    /// ([`VtSettings::from_lookup`]).
    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key != FEEDBACK_SCALE && key != ANISOTROPY {
            return false;
        }
        let lookup = |k: &str| (k == key).then(|| value.clone());
        let read = VtSettings::from_lookup(&lookup);
        if key == FEEDBACK_SCALE {
            self.settings.feedback_scale = read.feedback_scale;
        } else {
            self.settings.anisotropy = read.anisotropy;
        }
        true
    }

    /// The `vt.*` counters are frame report rows (REND-45).
    fn reports_counters(&self) -> bool {
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let s = &self.stats;
        let near_p95 = VtStats::percentile(&s.near_latency, 0.95).map_or(0, u64::from);
        vec![
            ("textures", self.counters.textures),
            ("resident", s.resident as u64),
            ("in_flight", s.in_flight as u64),
            ("waiting", s.waiting as u64),
            ("pages_asked", s.pages_asked as u64),
            ("feedback_frames", s.feedback_frames),
            ("feedback_age", s.feedback_age),
            ("feedback_skipped", self.counters.feedback_skipped),
            ("feedback_cells", self.counters.feedback_cells),
            ("requested", s.requested_total),
            ("uploaded", s.uploaded_total),
            ("evicted", s.evicted_total),
            ("cancelled", s.cancelled_total),
            ("failed", s.failed_total),
            ("dropped", s.dropped_total),
            ("atlas_full", s.atlas_full_total),
            // The budget rows' names (REND-45): the near-page latency's p95, in frames.
            ("page_latency_frames", near_p95),
            ("fallback_frames", s.fallback_frames),
            ("fallback_worst", u64::from(s.worst_fallback())),
            ("memory_bytes", self.counters.memory_bytes),
            ("prefetch_hints", s.prefetch_hints as u64),
            ("prefetch_in_flight", s.prefetch_in_flight as u64),
            ("prefetch_requested", s.prefetch_requested_total),
            ("prefetch_uploaded", s.prefetch_uploaded_total),
            ("prefetch_late", s.prefetch_late_total),
            ("slots", u64::from(s.slots)),
            ("max_slots", u64::from(s.max_slots)),
            ("atlas_bytes", s.atlas_bytes),
            ("resizes", s.resizes_total),
            ("shrink_evicted", s.shrink_evicted_total),
            ("pressure", u64::from(level_to(self.pressure_applied))),
            ("error", u64::from(self.error.is_some())),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoPages;

    impl PageSource for NoPages {
        fn request(&mut self, _: PageKey, _: euc_io::IoPriority, _: u32) {}
        fn cancel(&mut self, _: PageKey) {}
        fn poll(&mut self, _: &mut Vec<PageArrival>) {}
    }

    /// REND-41: `r.vt.anisotropy` is live and clamped to 1..=16; other keys stay unread.
    #[test]
    fn anisotropy_is_a_live_setting() {
        let mut f = VirtualTextureFeature::new(
            VtSettings::default(),
            VtPageFormat::Rgba8Unorm,
            VtPages::Custom(Box::new(NoPages)),
        );
        assert!(RenderFeature::settings(&f).contains(&ANISOTROPY));
        assert_eq!(f.settings.anisotropy, 8);
        assert!(f.apply_setting(ANISOTROPY, &SettingValue::Int(2)));
        assert_eq!(f.settings.anisotropy, 2);
        assert!(f.apply_setting(ANISOTROPY, &SettingValue::Int(64)));
        assert_eq!(f.settings.anisotropy, 16);
        assert!(f.apply_setting(ANISOTROPY, &SettingValue::Int(0)));
        assert_eq!(f.settings.anisotropy, 1);
        assert!(f.apply_setting(FEEDBACK_SCALE, &SettingValue::Int(8)));
        assert_eq!((f.settings.feedback_scale, f.settings.anisotropy), (8, 1));
        assert!(!f.apply_setting(ATLAS_SIZE, &SettingValue::Int(4096)));
    }
}
