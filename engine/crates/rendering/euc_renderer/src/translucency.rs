//! Translucent surfaces (REND-07): [`TranslucencyFeature`] blends instances whose material has
//! [`MATERIAL_FLAG_TRANSLUCENT`] over the lit HDR at [`InsertionPoint::Translucency`], sorted
//! back to front on the CPU and tested against the opaque depth without writing it.
//!
//! An instance draws with the `TranslucentDraw` a material feature registered for its material
//! on the [`GpuScene`], or with the renderer's default translucent pipelines, which shade the GPU
//! scene's material entry (base colour alpha is the opacity). Both shade with
//! [`crate::shaders::TRANSLUCENT_WGSL`]'s `translucent_shade`, lit through the forward-lighting
//! contract ([`crate::forward_light`]): the frame's [`ForwardLight`] (up to four directional
//! lights and the sky) and whatever a lighting feature published for the view (the sun's
//! cascades, the froxel's local lights, the probes). [`twin`] is its CPU copy, term for term.
//!
//! Glass draws before later translucent features, such as particles, by feature order: the
//! renderer adds this feature before any a game adds.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_math::Vec3;
use euc_rhi::{
    AccessScope, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    CullMode, DepthState, Device, Format, GraphicsPipelineDesc, IndexFormat, LoadOp, PipelineDesc,
    RasterState, ShaderStages, StoreOp,
};

use crate::deferred::{
    bin_front_face, bin_is_mirrored, bin_is_skinned, bin_of, create_pipeline, either_side,
    vertex_layout, BinPipelines, GBUFFER_DEPTH, SCENE_HDR, WINDING_BINS,
};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::forward_light::{
    forward_fog_layout_entries, forward_light_layout_entries, ForwardFogReads, ForwardLightReads,
};
use crate::graph::{BufferRead, InsertionPoint, PassBuilder, PassContext, PassKind, RenderGraph};
use crate::math::Mat4Ext;
use crate::scene::{
    GpuScene, InstanceId, MaterialId, FLAG_HIDDEN, FLAG_MIRRORED, MATERIAL_FLAG_TRANSLUCENT,
    MATERIAL_FLAG_TWO_SIDED,
};
use crate::shaders::{
    FORWARD_FOG_WGSL, FORWARD_LIGHT_WGSL, GBUFFER_WGSL, SCENE_WGSL, TRANSLUCENT_DEFAULT_WGSL,
    TRANSLUCENT_WGSL, VIEW_WGSL,
};
use crate::view::{Projection, View, ViewId, ViewKind};
use crate::RenderError;

pub use crate::forward_light::{ForwardDirectional, ForwardLight, MAX_FORWARD_DIRECTIONAL};

/// Bits of a translucent shade's options (materials' `u_mat.header.y`; the fallback's constant).
/// Bit 0 is materials' debug-bins bit. Bits 1..3 match the particle domain's encoding.
pub const OPTION_LIT: u32 = 2;
/// Bits 2..3: 0 alpha, 1 additive.
pub const OPTION_BLEND_SHIFT: u32 = 2;
pub const OPTION_ADDITIVE: u32 = 1 << OPTION_BLEND_SHIFT;
pub const OPTION_PRESERVE_SPECULAR: u32 = 16;
/// Lit, alpha, preserve specular: the default and the fallback's options.
pub const DEFAULT_OPTIONS: u32 = OPTION_LIT | OPTION_PRESERVE_SPECULAR;

/// The graph name of a view's sorted translucent list.
pub const TRANSLUCENT_LIST: &str = "renderer.translucent_list";

/// Group 2 of every translucent pipeline: binding 0 the sorted visible list (storage, vertex),
/// bindings 2..=9 forward lighting ([`forward_light_layout_entries`] for the fragment stage)
/// and 10..=12 the fog ([`forward_fog_layout_entries`], ENV-19).
/// Binding 1 stays reserved for the opaque scene depth (materials' `FORWARD_WGSL` convention,
/// MAT-07), which the pass does not bind: it uses `gbuffer.depth` as its read-only depth
/// attachment. Bindings 13 and up are reserved for later forward lighting.
pub fn translucent_layout_desc() -> BindGroupLayoutDesc {
    let mut entries = vec![BindGroupLayoutEntry::new(
        0,
        ShaderStages::VERTEX,
        BindingType::STORAGE_READ,
    )];
    entries.extend(forward_light_layout_entries(ShaderStages::FRAGMENT));
    entries.extend(forward_fog_layout_entries(ShaderStages::FRAGMENT));
    BindGroupLayoutDesc::new("renderer.translucent", entries)
}

/// One translucent instance to sort.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SortItem {
    pub slot: u32,
    pub id: InstanceId,
    /// World sphere, relative to the scene origin.
    pub centre: Vec3,
    pub radius: f32,
}

/// Keeps the items whose sphere touches the frustum (`planes` from `Mat4Ext::frustum_planes`,
/// inside when a·x + b·y + c·z + d ≥ −radius for all six) and sorts them back to front: by
/// squared distance from `eye` to the centre, largest first, for a perspective view; by view
/// depth `dot(centre − eye, forward)`, largest first, for an orthographic one. Ties go to the
/// lower `InstanceId` first. Returns the number culled.
///
/// Distance, not view depth, for perspective views: it does not change when the camera turns in
/// place, so turning never reorders glass. The order never depends on slot order.
pub fn order(
    eye: Vec3,
    forward: Vec3,
    orthographic: bool,
    planes: &[[f32; 4]; 6],
    items: &mut Vec<SortItem>,
) -> u32 {
    let before = items.len();
    items.retain(|item| {
        let c = item.centre;
        planes
            .iter()
            .all(|p| p[0] * c.x + p[1] * c.y + p[2] * c.z + p[3] >= -item.radius)
    });
    let culled = (before - items.len()) as u32;
    let key = |item: &SortItem| {
        let d = item.centre - eye;
        if orthographic {
            d.dot(forward)
        } else {
            d.dot(d)
        }
    };
    // Ids are unique, so the order is total and an unstable sort (which needs no buffer) gives
    // the stable one's result.
    items.sort_unstable_by(|a, b| key(b).total_cmp(&key(a)).then(a.id.cmp(&b.id)));
    culled
}

/// What decides whether two sorted items can share one instanced draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawKey {
    /// The registered material, or `None` for the default pipelines.
    pub source: Option<MaterialId>,
    /// The source draws back faces first, so its instances never merge.
    pub two_sided: bool,
    pub bin: u32,
    /// `(first_index, index_count, base_vertex)`.
    pub mesh: (u32, u32, i32),
}

/// Runs of adjacent sorted items that draw as one instanced draw: the same key, from a one-sided
/// source. `(start, len)` in the sorted order.
pub fn runs(keys: &[DrawKey]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < keys.len() {
        let mut end = start + 1;
        if !keys[start].two_sided {
            while end < keys.len() && keys[end] == keys[start] {
                end += 1;
            }
        }
        out.push((start, end - start));
        start = end;
    }
    out
}

/// The graph name the translucency queue's users declare (REND-14): a feature that submits
/// declares [`UseKind::Modify`] on it at [`InsertionPoint::Translucency`], and
/// [`TranslucencyFeature`], which draws the queue, declares [`UseKind::Read`], so every
/// submitter builds first. It names no graph resource.
pub const TRANSLUCENT_QUEUE: &str = "renderer.translucent_queue";

/// Where an item draws relative to the others: every `Before` item, then the sorted items back
/// to front, then every `After` item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TranslucentLayer {
    /// Before anything sorted: surfaces a distance key cannot order, such as water.
    Before,
    /// Sorted back to front by [`TranslucentItem::depth`].
    Sorted,
    /// After everything sorted: a low-resolution or order-independent composite.
    After,
}

/// How the queue measures an item's depth, the same for every source: the squared distance from
/// the eye in a perspective view, the view depth in an orthographic one ([`order`]'s key).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SortView {
    /// The eye, relative to the scene origin.
    pub eye: Vec3,
    /// The view's forward direction (−Z of its rotation).
    pub forward: Vec3,
    pub orthographic: bool,
}

impl SortView {
    pub fn new(view: &View, scene: &GpuScene) -> Self {
        Self {
            eye: view.position.relative_to(scene.origin()),
            forward: view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0)),
            orthographic: matches!(view.projection, Projection::Orthographic { .. }),
        }
    }

    /// The key of an object whose centre (relative to the scene origin) is `centre`: larger
    /// draws first.
    pub fn depth(&self, centre: Vec3) -> f32 {
        let d = centre - self.eye;
        if self.orthographic {
            d.dot(self.forward)
        } else {
            d.dot(d)
        }
    }
}

/// One object a source asks the queue to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranslucentItem {
    pub layer: TranslucentLayer,
    /// [`SortView::depth`] of the object's centre; ignored in the `Before` and `After` layers.
    pub depth: f32,
    /// Breaks ties, lower first: an [`InstanceId::to_bits`], an emitter's id, or a fixed
    /// layer's order.
    pub tie: u64,
    /// Adjacent items of one source with the same `Some` batch are recorded as one span.
    pub batch: Option<u64>,
    /// Handed back to the source's recorder.
    pub payload: u32,
}

/// Records one span of a source's items: their payloads, in queue order, inside the queue's
/// render pass (`scene.hdr` loaded, `gbuffer.depth` read-only). It sets every pipeline and bind
/// group it draws with.
pub type TranslucentRecorder = Box<dyn FnMut(&mut PassContext<'_>, &[u32]) + Send>;

/// Declares a source's reads in the queue's pass, at graph compile time, and returns its
/// recorder.
pub type TranslucentSetup =
    Box<dyn FnOnce(&mut PassBuilder<'_>) -> TranslucentRecorder + Send + 'static>;

/// Hands a source its spans before the queue's pass is added (VFX-26): the payloads of each
/// span, in draw order. Called in the queue feature's build, so a source can lay out work its
/// own earlier passes do at execute time; never called when the queue is not drawn.
pub type TranslucentOrdered = Box<dyn FnOnce(&[Vec<u32>]) + Send + 'static>;

/// What one feature submitted for a view.
pub struct TranslucentSource {
    pub name: &'static str,
    pub setup: TranslucentSetup,
    pub items: Vec<TranslucentItem>,
    /// Told the source's spans before its recorder runs ([`TranslucentQueue::submit_ordered`]).
    pub ordered: Option<TranslucentOrdered>,
}

/// A view's translucency queue (REND-14), reached through [`BuildContext::translucent`]. The
/// renderer empties it before each view's features build; [`TranslucencyFeature`] takes what
/// was submitted, orders it with [`queue_order`] and records it in one pass.
#[derive(Default)]
pub struct TranslucentQueue {
    sources: Mutex<Vec<TranslucentSource>>,
}

impl TranslucentQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Submits `items` drawn by the recorder `setup` returns. Nothing is kept for no items.
    pub fn submit(&self, name: &'static str, setup: TranslucentSetup, items: Vec<TranslucentItem>) {
        self.push(name, setup, items, None);
    }

    /// As [`TranslucentQueue::submit`], and `ordered` is told the source's spans (their
    /// payloads, in draw order) when the queue is ordered, before any pass runs.
    pub fn submit_ordered(
        &self,
        name: &'static str,
        setup: TranslucentSetup,
        items: Vec<TranslucentItem>,
        ordered: TranslucentOrdered,
    ) {
        self.push(name, setup, items, Some(ordered));
    }

    fn push(
        &self,
        name: &'static str,
        setup: TranslucentSetup,
        items: Vec<TranslucentItem>,
        ordered: Option<TranslucentOrdered>,
    ) {
        if items.is_empty() {
            return;
        }
        self.lock().push(TranslucentSource {
            name,
            setup,
            items,
            ordered,
        });
    }

    /// Items submitted and not yet taken.
    pub fn len(&self) -> usize {
        self.lock().iter().map(|s| s.items.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Takes every source submitted so far, in submission order.
    pub fn take(&self) -> Vec<TranslucentSource> {
        std::mem::take(&mut *self.lock())
    }

    /// Moves every source submitted so far onto the end of `out`, in submission order. The
    /// queue keeps its capacity for the next view (REND-30).
    pub fn drain_into(&self, out: &mut Vec<TranslucentSource>) {
        out.append(&mut self.lock());
    }

    /// Drops what is left and returns how many items that was.
    pub(crate) fn clear(&self) -> usize {
        let mut sources = self.lock();
        let items = sources.iter().map(|s| s.items.len()).sum();
        sources.clear();
        items
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<TranslucentSource>> {
        self.sources.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The queue's draw order over `(source index, item)` pairs: by layer; in
/// [`TranslucentLayer::Sorted`] by depth, largest first; then by tie, lower first; then by
/// source index, then by position in `items`. Returns positions in `items`.
pub fn queue_order(items: &[(usize, TranslucentItem)]) -> Vec<usize> {
    let mut order = Vec::new();
    queue_order_into(items, &mut order);
    order
}

/// [`queue_order`] into `order`, which it clears first and whose capacity it keeps.
pub fn queue_order_into(items: &[(usize, TranslucentItem)], order: &mut Vec<usize>) {
    order.clear();
    order.extend(0..items.len());
    // Positions are unique, so the order is total and an unstable sort (which needs no buffer)
    // gives the stable one's result.
    order.sort_unstable_by(|&a, &b| {
        let (sa, ia) = items[a];
        let (sb, ib) = items[b];
        let depth = if ia.layer == TranslucentLayer::Sorted && ib.layer == TranslucentLayer::Sorted
        {
            ib.depth.total_cmp(&ia.depth)
        } else {
            std::cmp::Ordering::Equal
        };
        ia.layer
            .cmp(&ib.layer)
            .then(depth)
            .then(ia.tie.cmp(&ib.tie))
            .then(sa.cmp(&sb))
            .then(a.cmp(&b))
    });
}

/// Spans of `order` (positions in it, `(start, len)`) recorded together: adjacent items of one
/// source with the same `Some` batch. An item without a batch is a span of its own.
pub fn queue_spans(items: &[(usize, TranslucentItem)], order: &[usize]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    queue_spans_into(items, order, &mut out);
    out
}

/// [`queue_spans`] into `out`, which it clears first and whose capacity it keeps.
pub fn queue_spans_into(
    items: &[(usize, TranslucentItem)],
    order: &[usize],
    out: &mut Vec<(usize, usize)>,
) {
    out.clear();
    let mut start = 0;
    while start < order.len() {
        let (source, first) = items[order[start]];
        let mut end = start + 1;
        if let Some(batch) = first.batch {
            while end < order.len() {
                let (s, item) = items[order[end]];
                if s != source || item.batch != Some(batch) {
                    break;
                }
                end += 1;
            }
        }
        out.push((start, end - start));
        start = end;
    }
}

/// The CPU copy of `TRANSLUCENT_WGSL`, term for term: the goldens' reference.
pub mod twin {
    use euc_math::Vec3;

    use std::f32::consts::PI;

    use super::{ForwardLight, OPTION_BLEND_SHIFT, OPTION_LIT, OPTION_PRESERVE_SPECULAR};
    use crate::forward_light::twin::{add, direct, mix, mul, scale};
    pub use crate::forward_light::twin::{
        brdf, env_brdf, irradiance_from, radiance_from, reflection_from, sky_irradiance,
        sky_radiance, ForwardInputs,
    };

    /// A translucent surface at one pixel.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Surface {
        pub base_color: [f32; 3],
        pub roughness: f32,
        pub metallic: f32,
        pub emissive: [f32; 3],
        pub opacity: f32,
        /// Unit; facing the viewer on two-sided back faces.
        pub normal: Vec3,
        /// Unit, from the surface to the camera.
        pub view_dir: Vec3,
    }

    /// `translucent_shade` with nothing published for the view: premultiplied colour. `light`
    /// as packed (the first four non-zero directions, normalised).
    pub fn shade(light: &ForwardLight, s: &Surface, options: u32) -> [f32; 4] {
        shade_with(light, &ForwardInputs::none(), s, options)
    }

    /// `translucent_shade`, lit by `light` and the view's published `inputs`, with no
    /// reflection capture.
    pub fn shade_with(
        light: &ForwardLight,
        inputs: &ForwardInputs<'_>,
        s: &Surface,
        options: u32,
    ) -> [f32; 4] {
        shade_with_reflection(light, inputs, s, options, &|_, _, fallback| fallback)
    }

    /// [`shade_with`] where the reflected radiance is `reflection(r, roughness, fallback)`:
    /// `fwd_specular_radiance`, given the probes' or the sky's radiance along `r` as
    /// `fallback`. With the view's reflection captures it is
    /// `crate::captures::CaptureBlock::specular` at the surface's position (LGT-17).
    pub fn shade_with_reflection(
        light: &ForwardLight,
        inputs: &ForwardInputs<'_>,
        s: &Surface,
        options: u32,
        reflection: &dyn Fn(Vec3, f32, [f32; 3]) -> [f32; 3],
    ) -> [f32; 4] {
        let a = s.opacity.clamp(0.0, 1.0);
        let base = s.base_color.map(|c| c.clamp(0.0, 1.0));
        let emissive = s.emissive.map(|c| c.max(0.0));
        let mut diffuse = base;
        let mut specular = [0.0; 3];
        let mut reflectance = 0.0;
        if options & OPTION_LIT != 0 {
            let (n, v) = (s.normal, s.view_dir);
            let roughness = s.roughness.clamp(0.0, 1.0);
            let metallic = s.metallic.clamp(0.0, 1.0);
            (diffuse, specular) = direct(light, inputs, n, v, base, roughness, metallic);
            let nv = n.dot(v).max(1e-4);
            let f0 = mix([0.04; 3], base, metallic);
            let env = env_brdf(f0, roughness, nv);
            let probe = inputs.probe.as_ref();
            diffuse = add(
                diffuse,
                scale(
                    mul(irradiance_from(light, probe, n), base),
                    (1.0 - metallic) / PI,
                ),
            );
            // reflect(-v, n)
            let r = n * (2.0 * n.dot(v)) - v;
            let fallback = reflection_from(light, probe, r, roughness);
            specular = add(specular, mul(reflection(r, roughness, fallback), env));
            reflectance = ((env[0] + env[1] + env[2]) / 3.0).clamp(0.0, 1.0);
        }
        let all = add(add(diffuse, specular), emissive);
        if (options >> OPTION_BLEND_SHIFT) & 3 == 1 {
            let c = scale(all, a);
            return [c[0], c[1], c[2], 0.0];
        }
        if options & OPTION_PRESERVE_SPECULAR != 0 {
            let c = add(add(scale(diffuse, a), specular), emissive);
            return [c[0], c[1], c[2], a + (1.0 - a) * reflectance];
        }
        let c = scale(all, a);
        [c[0], c[1], c[2], a]
    }

    /// Premultiplied over: (src.rgb + dst.rgb (1 − src.a), src.a + dst.a (1 − src.a)).
    pub fn over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
        std::array::from_fn(|i| src[i] + dst[i] * (1.0 - src[3]))
    }
}

#[derive(Clone, Copy)]
struct TranslucentGpu {
    fallback: BinPipelines,
    /// The default pipelines' back faces, drawn first for two-sided materials (REND-16).
    fallback_back: BinPipelines,
    layout: BindGroupLayout,
}

/// Blends translucent surfaces over the lit HDR, tested against the opaque depth (REND-07).
#[derive(Default)]
pub struct TranslucencyFeature {
    gpu: Option<TranslucentGpu>,
    /// Per view: the sorted list buffer, its capacity in entries and the frame it was last used.
    lists: BTreeMap<ViewId, (Buffer, u32, u64)>,
    frame: Option<u64>,
    instances: u64,
    fallback: u64,
    culled: u64,
    draws: u64,
    queue_items: u64,
    queue_sources: u64,
    queue_spans: u64,
    /// Views this frame whose pass bound a published `forward.view_light`; counted in setup.
    forward_lit: Arc<AtomicU64>,
    /// Lists reused from view to view and frame to frame (REND-30).
    scratch: BuildScratch,
}

/// What one view's build fills and the next reuses, so a steady frame builds its lists in
/// memory kept from the frames before (REND-30). Lists moved into a pass come back through
/// [`Spares`] once the pass has recorded.
#[derive(Default)]
struct BuildScratch {
    items: Vec<SortItem>,
    /// Per drawn slot, sorted by slot: material, bin and mesh.
    info: Vec<(u32, GlassDraw)>,
    keys: Vec<DrawKey>,
    batches: HashMap<DrawKey, u64>,
    back: Vec<bool>,
    bytes: Vec<u8>,
    /// The glass source's items, back from the queue once ordered.
    queued: Vec<TranslucentItem>,
    sources: Vec<TranslucentSource>,
    queue: Vec<(usize, TranslucentItem)>,
    order: Vec<usize>,
    runs: Vec<(usize, usize)>,
    draws: Spares<ItemDraw>,
    spans: Spares<(usize, u32, u32)>,
    payloads: Spares<u32>,
    setups: Spares<TranslucentSetup>,
    recorders: Spares<TranslucentRecorder>,
}

/// A glass instance's material, draw bin and mesh `(first_index, index_count, base_vertex)`.
type GlassDraw = (MaterialId, u32, (u32, u32, i32));

/// Empty lists a pass hands back when it has recorded, for the next frame's build to fill.
struct Spares<T>(Arc<Mutex<Vec<Vec<T>>>>);

impl<T> Default for Spares<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> Clone for Spares<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Spares<T> {
    /// An empty list, with the capacity a pass gave back when there is one.
    fn take(&self) -> Vec<T> {
        let mut spares = self.0.lock().unwrap_or_else(|p| p.into_inner());
        spares.pop().unwrap_or_default()
    }

    /// Empties `list` and keeps it for [`Self::take`].
    fn give(&self, mut list: Vec<T>) {
        list.clear();
        if list.capacity() > 0 {
            let mut spares = self.0.lock().unwrap_or_else(|p| p.into_inner());
            spares.push(list);
        }
    }
}

impl TranslucencyFeature {
    pub const NAME: &'static str = "renderer.translucency";

    pub fn new() -> Self {
        Self::default()
    }

    /// Culls and sorts this view's translucent instances, writes their list and returns them as
    /// the queue's source 0; `self.scratch.back` holds whether each draws its back faces too. A
    /// span of glass items is a run of its sorted list: the queue's order restricted to glass is
    /// [`order`]'s.
    fn glass(
        &mut self,
        gpu: TranslucentGpu,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) -> Option<TranslucentSource> {
        let scene: &GpuScene = ctx.scene;
        let sort = SortView::new(view, scene);
        let planes = view.view_proj(scene.origin()).frustum_planes();
        let s = &mut self.scratch;
        s.items.clear();
        s.info.clear();
        s.keys.clear();
        s.batches.clear();
        s.back.clear();
        s.queued.clear();
        for (slot, geometry, flags) in scene.draw_items() {
            if flags & FLAG_HIDDEN != 0 {
                continue;
            }
            let Some(material) = scene.slot_material(slot) else {
                continue;
            };
            if scene.uploaded_material_flags(material) & MATERIAL_FLAG_TRANSLUCENT == 0 {
                continue;
            }
            let Some(range) = scene.meshes().lod_range(geometry, 0) else {
                continue;
            };
            let (Some((centre, radius)), Some(id)) =
                (scene.slot_bounds(slot), scene.slot_instance(slot))
            else {
                continue;
            };
            let bin = bin_of(range.skinned, flags & FLAG_MIRRORED != 0, false);
            let mesh = (range.first_index, range.index_count, range.base_vertex);
            s.info.push((slot, (material, bin, mesh)));
            s.items.push(SortItem {
                slot,
                id,
                centre,
                radius,
            });
        }
        // Slots are unique; a lookup below finds each sorted item's draw by slot.
        s.info.sort_unstable_by_key(|(slot, _)| *slot);
        self.culled += order(
            sort.eye,
            sort.forward,
            sort.orthographic,
            &planes,
            &mut s.items,
        ) as u64;
        if s.items.is_empty() {
            return None;
        }
        let info = &s.info;
        let of = |slot: u32| {
            let at = info
                .binary_search_by_key(&slot, |(s, _)| *s)
                .expect("every sorted item has its draw");
            info[at].1
        };
        s.keys.extend(s.items.iter().map(|item| {
            let (material, bin, mesh) = of(item.slot);
            let draw = scene.translucent_draw(material);
            // A default material's flag; a registered draw says it with its back faces.
            let two_sided = match draw {
                Some(d) => d.back_faces.is_some(),
                None => scene.uploaded_material_flags(material) & MATERIAL_FLAG_TWO_SIDED != 0,
            };
            DrawKey {
                source: draw.map(|_| material),
                two_sided,
                bin,
                mesh,
            }
        }));
        let mut draws = s.draws.take();
        draws.extend(s.keys.iter().map(|key| {
            let draw = key.source.and_then(|m| scene.translucent_draw(m));
            ItemDraw {
                pipelines: draw.map_or(gpu.fallback, |d| d.pipelines),
                back_faces: match draw {
                    Some(d) => d.back_faces,
                    None => key.two_sided.then_some(gpu.fallback_back),
                },
                group: draw.map(|d| d.bind_group),
                bin: key.bin,
                mesh: key.mesh,
            }
        }));
        // One batch per distinct one-sided key, so adjacent equal keys merge as `runs` merges
        // them; a two-sided instance draws back then front faces, alone.
        let batches = &mut s.batches;
        s.queued.extend(
            s.items
                .iter()
                .zip(&s.keys)
                .enumerate()
                .map(|(i, (item, key))| {
                    let next = batches.len() as u64;
                    TranslucentItem {
                        layer: TranslucentLayer::Sorted,
                        depth: sort.depth(item.centre),
                        tie: item.id.to_bits(),
                        batch: (!key.two_sided).then(|| *batches.entry(*key).or_insert(next)),
                        payload: i as u32,
                    }
                }),
        );
        self.instances += s.items.len() as u64;
        self.fallback += s.keys.iter().filter(|k| k.source.is_none()).count() as u64;

        // This view's list buffer, grown to the next power of two.
        let device = ctx.device;
        let needed = (s.items.len() as u32).next_power_of_two().max(64);
        let entry = self.lists.get(&view.id).copied();
        let buffer = match entry {
            Some((buffer, capacity, _)) if capacity >= needed => buffer,
            _ => {
                if let Some((old, _, _)) = entry {
                    device.destroy_buffer(old);
                }
                let Ok(buffer) = device.create_buffer(&BufferDesc::new(
                    format!("renderer.translucent_list{}", view.id.0),
                    needed as u64 * 4,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                )) else {
                    self.lists.remove(&view.id);
                    s.draws.give(draws);
                    return None;
                };
                buffer
            }
        };
        let capacity = entry.map_or(needed, |(_, c, _)| c.max(needed));
        self.lists.insert(view.id, (buffer, capacity, ctx.frame));
        s.bytes.clear();
        s.bytes
            .extend(s.items.iter().flat_map(|i| i.slot.to_le_bytes()));
        if device.write_buffer(buffer, 0, &s.bytes).is_err() {
            s.draws.give(draws);
            return None;
        }
        graph.import_buffer(TRANSLUCENT_LIST, buffer, AccessScope::COPY_DST);
        s.back.extend(draws.iter().map(|d| d.back_faces.is_some()));

        let scene_group = ctx.scene_group;
        let view_layout = ctx.view_layout;
        let layout = gpu.layout;
        let bindings = scene.forward_bindings();
        let forward_lit = Arc::clone(&self.forward_lit);
        let vertices = [
            scene.meshes().static_vertices(),
            scene.meshes().skinned_vertices(),
        ];
        let indices = scene.meshes().indices();
        let spares = s.draws.clone();
        let setup: TranslucentSetup = Box::new(move |pass: &mut PassBuilder<'_>| {
            let list = pass
                .buffer(TRANSLUCENT_LIST)
                .map(|b| pass.read_buffer(b, BufferRead::Storage));
            let reads = ForwardLightReads::declare(pass);
            let fog = ForwardFogReads::declare(pass);
            if reads.published() {
                forward_lit.fetch_add(1, Ordering::Relaxed);
            }
            // The list and the view's forward entries, resolved at the first span.
            let mut entries: Option<(BindGroupEntry, [BindGroupEntry; 12], [BindGroupEntry; 3])> =
                None;
            // The draws go back to the feature when the recorder drops, after the pass.
            let draws = Returned::new(draws, spares);
            Box::new(move |ctx: &mut PassContext<'_>, span: &[u32]| {
                let (Some(&first), Some(view)) = (span.first(), ctx.view_uniforms()) else {
                    return;
                };
                if entries.is_none() {
                    let Some(list) = list.and_then(|b| ctx.buffer(b)) else {
                        return;
                    };
                    let list = BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::buffer(list),
                    };
                    entries = Some((
                        list,
                        reads.bind_entries(ctx, &bindings),
                        fog.bind_entries(ctx, &bindings),
                    ));
                }
                let Some((list, light, fog)) = &entries else {
                    return;
                };
                // A span is `first..first + len` of the sorted list.
                debug_assert!(span.windows(2).all(|w| w[1] == w[0] + 1));
                let run = draws[first as usize];
                let bin = run.bin as usize;
                let passes = run
                    .back_faces
                    .map(|b| b[bin])
                    .into_iter()
                    .chain([run.pipelines[bin]]);
                for pipeline in passes {
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind(
                        2,
                        "renderer.translucent",
                        layout,
                        std::iter::once(list.clone())
                            .chain(light.iter().cloned())
                            .chain(fog.iter().cloned()),
                    );
                    if let Some(group) = run.group {
                        ctx.encoder.set_bind_group(3, group);
                    }
                    ctx.encoder
                        .set_vertex_buffer(0, vertices[bin_is_skinned(run.bin) as usize], 0);
                    ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                    let (first_index, index_count, base_vertex) = run.mesh;
                    ctx.encoder.draw_indexed(
                        index_count,
                        span.len() as u32,
                        first_index,
                        base_vertex,
                        first,
                    );
                }
            })
        });
        Some(TranslucentSource {
            name: Self::NAME,
            setup,
            items: std::mem::take(&mut s.queued),
            ordered: None,
        })
    }
}

/// A list a pass owns while it records, handed back to its [`Spares`] when the pass drops it.
struct Returned<T> {
    list: Vec<T>,
    spares: Spares<T>,
}

impl<T> Returned<T> {
    fn new(list: Vec<T>, spares: Spares<T>) -> Self {
        Self { list, spares }
    }
}

impl<T> std::ops::Deref for Returned<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Vec<T> {
        &self.list
    }
}

impl<T> std::ops::DerefMut for Returned<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.list
    }
}

impl<T> Drop for Returned<T> {
    fn drop(&mut self) {
        self.spares.give(std::mem::take(&mut self.list));
    }
}

/// How one sorted translucent instance draws; a span draws as its first item does.
#[derive(Clone, Copy, Debug)]
struct ItemDraw {
    pipelines: BinPipelines,
    back_faces: Option<BinPipelines>,
    group: Option<euc_rhi::BindGroup>,
    bin: u32,
    mesh: (u32, u32, i32),
}

impl RenderFeature for TranslucencyFeature {
    /// Frees every view's sorted list (REND-52).
    fn destroy(&mut self, device: &Device) {
        for (_, (buffer, _, _)) in std::mem::take(&mut self.lists) {
            device.destroy_buffer(buffer);
        }
    }

    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees a gone view's sorted list, on the renderer's grace (REND-50).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some((buffer, _, _)) = self.lists.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    /// Blends translucent surfaces over the lit HDR, tested against the opaque depth.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Translucency, SCENE_HDR, UseKind::Modify),
            ResourceUse::new(InsertionPoint::Translucency, GBUFFER_DEPTH, UseKind::Read),
            ResourceUse::new(
                InsertionPoint::Translucency,
                TRANSLUCENT_QUEUE,
                UseKind::Read,
            ),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&translucent_layout_desc())?;
        let source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{FORWARD_LIGHT_WGSL}{FORWARD_FOG_WGSL}{TRANSLUCENT_WGSL}{TRANSLUCENT_DEFAULT_WGSL}"
        );
        let layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let make = |bin: u32, cull: CullMode| {
            let skinned = bin_is_skinned(bin);
            let vertex = if skinned { "vs_skinned" } else { "vs_static" };
            let mirrored = if bin_is_mirrored(bin) {
                ".mirrored"
            } else {
                ""
            };
            let path = if skinned { "skinned" } else { "static" };
            let back = if cull == CullMode::Front { ".back" } else { "" };
            let mut desc = GraphicsPipelineDesc::new(
                format!("renderer.translucent.{path}{mirrored}{back}"),
                ctx.shaders.stage(&source, vertex),
            );
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_translucent_default"));
            desc.vertex_buffers = vec![vertex_layout(skinned)];
            desc.raster = RasterState {
                cull,
                front_face: bin_front_face(bin),
                ..RasterState::default()
            };
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, false));
            desc.color_targets = vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )];
            desc.layouts = layouts.clone();
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        // Two-sided instances draw their back faces, then their front faces, in the winding
        // bins: translucency sorts by instance and never draws without culling.
        let winding = |cull: CullMode| -> Result<BinPipelines, RenderError> {
            Ok(either_side([
                make(0, cull)?,
                make(1, cull)?,
                make(2, cull)?,
                make(3, cull)?,
            ]))
        };
        let fallback = winding(CullMode::Back)?;
        let fallback_back = winding(CullMode::Front)?;
        self.gpu = Some(TranslucentGpu {
            fallback,
            fallback_back,
            layout,
        });
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if self.frame != Some(ctx.frame) {
            self.frame = Some(ctx.frame);
            (self.instances, self.fallback, self.culled, self.draws) = (0, 0, 0, 0);
            (self.queue_items, self.queue_sources, self.queue_spans) = (0, 0, 0);
            self.forward_lit.store(0, Ordering::Relaxed);
            // A gone view's list goes in `forget_view`, after the renderer's grace (REND-50).
        }
        let Some(gpu) = self.gpu else { return };
        // Without a pass the queue's items stay, and the renderer counts them as late.
        if view.kind == ViewKind::Shadow
            || graph.texture(SCENE_HDR).is_none()
            || graph.texture(GBUFFER_DEPTH).is_none()
        {
            return;
        }
        // Glass is source 0; every other source submitted before this feature built.
        let mut sources = std::mem::take(&mut self.scratch.sources);
        sources.clear();
        let glass = self.glass(gpu, view, graph, ctx);
        let has_glass = glass.is_some();
        sources.extend(glass);
        ctx.translucent.drain_into(&mut sources);
        let s = &mut self.scratch;
        s.queue.clear();
        s.queue.extend(
            sources
                .iter()
                .enumerate()
                .flat_map(|(i, source)| source.items.iter().map(move |&item| (i, item))),
        );
        if s.queue.is_empty() {
            s.sources = sources;
            return;
        }
        queue_order_into(&s.queue, &mut s.order);
        queue_spans_into(&s.queue, &s.order, &mut s.runs);
        // Each span as (source, start, len) into one list of payloads in draw order.
        let (mut spans, mut payloads) = (s.spans.take(), s.payloads.take());
        for &(start, len) in &s.runs {
            let at = payloads.len() as u32;
            payloads.extend(
                s.order[start..start + len]
                    .iter()
                    .map(|&k| s.queue[k].1.payload),
            );
            spans.push((s.queue[s.order[start]].0, at, len as u32));
        }
        self.queue_items += s.queue.len() as u64;
        self.queue_sources += sources.len() as u64;
        self.queue_spans += spans.len() as u64;
        if has_glass {
            self.draws += spans
                .iter()
                .filter(|(source, _, _)| *source == 0)
                .map(|&(_, at, _)| 1 + s.back[payloads[at as usize] as usize] as u64)
                .sum::<u64>();
        }
        let mut setups = s.setups.take();
        for (index, source) in sources.drain(..).enumerate() {
            if let Some(ordered) = source.ordered {
                let own: Vec<Vec<u32>> = spans
                    .iter()
                    .filter(|(s, _, _)| *s == index)
                    .map(|&(_, at, len)| payloads[at as usize..(at + len) as usize].to_vec())
                    .collect();
                ordered(&own);
            }
            // The glass items' list comes back for the next view.
            if index == 0 && has_glass {
                s.queued = source.items;
            }
            setups.push(source.setup);
        }
        s.sources = sources;
        let (setup_spares, recorder_spares) = (s.setups.clone(), s.recorders.clone());
        let (span_spares, payload_spares) = (s.spans.clone(), s.payloads.clone());
        graph.add_pass(
            "renderer.translucency",
            InsertionPoint::Translucency,
            PassKind::Raster,
            move |pass| {
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_test(depth);
                }
                let mut recorders = Returned::new(recorder_spares.take(), recorder_spares);
                let mut setups = Returned::new(setups, setup_spares);
                recorders.extend(setups.drain(..).map(|setup| setup(pass)));
                let spans = Returned::new(spans, span_spares);
                let payloads = Returned::new(payloads, payload_spares);
                Box::new(move |ctx| {
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    for &(source, at, len) in spans.iter() {
                        recorders[source](ctx, &payloads[at as usize..(at + len) as usize]);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("translucent.instances", self.instances),
            ("translucent.fallback", self.fallback),
            ("translucent.culled", self.culled),
            ("translucent.draws", self.draws),
            (
                "translucent.forward_lit",
                self.forward_lit.load(Ordering::Relaxed),
            ),
            ("translucent.queue_items", self.queue_items),
            ("translucent.queue_sources", self.queue_sources),
            ("translucent.queue_spans", self.queue_spans),
        ]
    }
}

// Translucency draws in the winding bins only.
const _: () = assert!(WINDING_BINS == 4);

#[cfg(test)]
mod tests {
    use super::twin::{self, Surface};
    use super::*;
    use crate::scene::InstanceId;

    fn item(slot: u32, id: InstanceId, centre: Vec3) -> SortItem {
        SortItem {
            slot,
            id,
            centre,
            radius: 0.5,
        }
    }

    /// Ids 0, 1, 2... from a scene, since ids have no public constructor.
    fn ids(n: usize) -> Option<Vec<InstanceId>> {
        let device = euc_rhi::Device::headless_for_test()?;
        let mut scene = GpuScene::new(&device, 64).ok()?;
        let mesh = scene
            .meshes_mut()
            .upload(&device, &crate::MeshData::cube(0.5))
            .ok()?;
        let geometry = scene.meshes_mut().single(mesh).ok()?;
        (0..n)
            .map(|_| {
                scene
                    .spawn(crate::InstanceDesc::new(
                        geometry,
                        euc_math::WorldPos::ORIGIN,
                    ))
                    .ok()
            })
            .collect()
    }

    const OPEN: [[f32; 4]; 6] = [[0.0, 0.0, 0.0, 1.0]; 6];

    #[test]
    fn order_is_far_to_near_with_id_ties() {
        let Some(id) = ids(4) else { return };
        let eye = Vec3::new(0.0, 0.0, 0.0);
        let forward = Vec3::new(0.0, 0.0, -1.0);
        // A is farther by distance (√10 > 2) and nearer by view depth (1 < 2).
        let a = item(0, id[0], Vec3::new(3.0, 0.0, -1.0));
        let b = item(1, id[1], Vec3::new(0.0, 0.0, -2.0));
        let mut items = vec![b, a];
        assert_eq!(order(eye, forward, false, &OPEN, &mut items), 0);
        assert_eq!(items, [a, b]);
        // Orthographic views order by view depth.
        let mut items = vec![a, b];
        order(eye, forward, true, &OPEN, &mut items);
        assert_eq!(items, [b, a]);
        // Equal distance: the lower id first, whatever the slot order.
        let c = item(5, id[3], Vec3::new(0.0, 2.0, 0.0));
        let d = item(9, id[2], Vec3::new(0.0, -2.0, 0.0));
        let mut items = vec![c, d];
        order(eye, forward, false, &OPEN, &mut items);
        assert_eq!(items, [d, c]);
        // Turning in place changes no perspective order.
        let turned = Vec3::new(1.0, 0.0, 0.0);
        let mut items = vec![b, a];
        order(eye, turned, false, &OPEN, &mut items);
        assert_eq!(items, [a, b]);
        // x ≥ 1 is inside: a sphere wholly at x < 1 − r is culled, one straddling kept.
        let mut planes = OPEN;
        planes[0] = [1.0, 0.0, 0.0, -1.0];
        let out = item(2, id[2], Vec3::new(0.4, 0.0, -1.0));
        let straddle = item(3, id[3], Vec3::new(0.6, 0.0, -1.0));
        let mut items = vec![out, straddle];
        assert_eq!(order(eye, forward, false, &planes, &mut items), 1);
        assert_eq!(items, [straddle]);
    }

    #[test]
    fn runs_merge_only_adjacent_one_sided_draws() {
        let key = |source: Option<u32>, two_sided: bool, bin: u32, mesh: u32| DrawKey {
            source: source.map(MaterialId),
            two_sided,
            bin,
            mesh: (mesh, 36, 0),
        };
        let a = key(None, false, 0, 0);
        let keys = [
            a,
            a,
            key(None, false, 0, 6), // another mesh
            key(None, false, 2, 6), // another bin
            key(Some(1), true, 0, 0),
            key(Some(1), true, 0, 0), // two-sided: never merged
            a,                        // equal to the first, but not adjacent
        ];
        assert_eq!(
            runs(&keys),
            [(0, 2), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1)]
        );
        assert_eq!(runs(&[]), []);
    }

    fn light() -> ForwardLight {
        crate::DirectionalLight::default().forward_light()
    }

    fn surface(opacity: f32) -> Surface {
        Surface {
            base_color: [0.2, 0.5, 0.9],
            roughness: 0.35,
            metallic: 0.0,
            emissive: [0.04, 0.02, 0.0],
            opacity,
            normal: Vec3::new(0.0, 0.6, 0.8),
            view_dir: Vec3::new(0.0, 0.0, 1.0),
        }
    }

    #[test]
    fn twin_shade_modes() {
        let l = light();
        let s = surface(0.3);
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= 1e-6);
        // Unlit with preserve: (base a + E, a).
        let unlit = twin::shade(&l, &s, OPTION_PRESERVE_SPECULAR);
        assert!(close(
            unlit,
            [0.2 * 0.3 + 0.04, 0.5 * 0.3 + 0.02, 0.9 * 0.3, 0.3]
        ));
        // Additive has alpha 0.
        assert_eq!(twin::shade(&l, &s, OPTION_LIT | OPTION_ADDITIVE)[3], 0.0);
        // Alpha without preserve scales everything by a.
        let full = twin::shade(&l, &surface(1.0), OPTION_LIT);
        let plain = twin::shade(&l, &s, OPTION_LIT);
        assert!(close(
            plain,
            [full[0] * 0.3, full[1] * 0.3, full[2] * 0.3, 0.3]
        ));
        // At a = 1 the default is D + S + E with alpha 1, like the no-preserve shade.
        let opaque = twin::shade(&l, &surface(1.0), DEFAULT_OPTIONS);
        assert!(close(opaque, full), "{opaque:?} {full:?}");
        // Preserve at a = 0 is (S, F̄): only reflection and emission, alpha the reflected share.
        let clear = twin::shade(&l, &surface(0.0), DEFAULT_OPTIONS);
        assert!(clear[3] > 0.0 && clear[3] < 0.2, "{clear:?}");
        assert!(clear[2] > 0.0);
        // env_brdf stays in [0, 1].
        for r in 0..=10 {
            for v in 1..=10 {
                for f0 in [[0.04; 3], [1.0; 3], [0.9, 0.5, 0.1]] {
                    let e = twin::env_brdf(f0, r as f32 / 10.0, v as f32 / 10.0);
                    assert!(e.iter().all(|c| (0.0..=1.0).contains(c)), "{e:?}");
                }
            }
        }
    }

    #[test]
    fn twin_shade_with_none_is_shade() {
        let l = light();
        let options = [
            0,
            OPTION_LIT,
            OPTION_PRESERVE_SPECULAR,
            OPTION_LIT | OPTION_ADDITIVE,
            DEFAULT_OPTIONS,
        ];
        let none = twin::ForwardInputs::none();
        // Nothing listed and no probe: the position must not matter either.
        let elsewhere = twin::ForwardInputs {
            position: Vec3::new(3.0, -2.0, 7.0),
            ..twin::ForwardInputs::none()
        };
        for opacity in [0.0, 0.3, 1.0] {
            let s = surface(opacity);
            for o in options {
                let want = twin::shade(&l, &s, o).map(f32::to_bits);
                assert_eq!(twin::shade_with(&l, &none, &s, o).map(f32::to_bits), want);
                assert_eq!(
                    twin::shade_with(&l, &elsewhere, &s, o).map(f32::to_bits),
                    want
                );
            }
        }
    }

    #[test]
    fn forward_light_packs_like_the_wgsl() {
        let d = |x: f32, c: f32| ForwardDirectional {
            direction: Vec3::new(x, -2.0, 0.0),
            color: [c, c * 2.0, c * 3.0],
        };
        let zero = ForwardDirectional {
            direction: Vec3::new(0.0, 0.0, 0.0),
            color: [9.0; 3],
        };
        let light = ForwardLight {
            directional: vec![
                d(0.0, 1.0),
                zero,
                d(1.0, 2.0),
                d(2.0, 3.0),
                d(3.0, 4.0),
                d(4.0, 5.0),
            ],
            sky_up: [0.1, 0.2, 0.3],
            sky_down: [0.4, 0.5, 0.6],
        };
        let bytes = light.to_bytes();
        assert_eq!(bytes.len() as u64, ForwardLight::BYTES);
        let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        let float = |i: usize| f32::from_bits(word(i));
        // counts.x: at most four, the zero direction skipped.
        assert_eq!((word(0), word(1), word(2), word(3)), (4, 0, 0, 0));
        assert_eq!(
            [float(4), float(5), float(6), float(7)],
            [0.1, 0.2, 0.3, 0.0]
        );
        assert_eq!([float(8), float(9), float(10)], [0.4, 0.5, 0.6]);
        // dirs[0] at byte 48: the first light, normalised; its colour at 64.
        assert_eq!([float(12), float(13), float(14)], [0.0, -1.0, 0.0]);
        assert_eq!([float(16), float(17), float(18)], [1.0, 2.0, 3.0]);
        // dirs[1] is the third given light (the zero one was skipped); dirs[3] the fifth.
        assert_eq!([float(24), float(25), float(26)], [2.0, 4.0, 6.0]);
        assert_eq!([float(40), float(41), float(42)], [4.0, 8.0, 12.0]);
        let empty = ForwardLight::default().to_bytes();
        assert!(empty.iter().all(|&b| b == 0));
    }

    #[test]
    fn deferred_light_maps_to_the_forward_light() {
        let light = crate::DirectionalLight::default();
        let f = light.forward_light();
        assert_eq!(f.directional.len(), 1);
        assert_eq!(f.directional[0].direction, light.direction);
        assert_eq!(
            f.directional[0].color,
            light.color.map(|c| c * light.illuminance)
        );
        let ambient = light.ambient.map(|c| c * light.ambient_intensity);
        assert_eq!((f.sky_up, f.sky_down), (ambient, ambient));
        // Diffuse ambient on a non-metal: irradiance × base / π is ambient × base.
        let n = Vec3::new(0.3, 0.8, 0.5).normalize_or_zero();
        let e = twin::sky_irradiance(&f, n);
        for c in 0..3 {
            assert!((e[c] / std::f32::consts::PI - ambient[c]).abs() < 1e-6);
        }
    }

    #[test]
    fn option_constants_match_the_wgsl() {
        let constant = |name: &str| -> u32 {
            let prefix = format!("const {name}: u32 = ");
            crate::shaders::TRANSLUCENT_WGSL
                .lines()
                .find_map(|l| l.trim().strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{name} is not in TRANSLUCENT_WGSL"))
                .trim_end_matches("u;")
                .parse()
                .unwrap()
        };
        assert_eq!(constant("TRANSLUCENT_LIT"), OPTION_LIT);
        assert_eq!(constant("TRANSLUCENT_BLEND_SHIFT"), OPTION_BLEND_SHIFT);
        assert_eq!(
            constant("TRANSLUCENT_PRESERVE_SPECULAR"),
            OPTION_PRESERVE_SPECULAR
        );
        assert_eq!(constant("TRANSLUCENT_DEFAULT_OPTIONS"), DEFAULT_OPTIONS);
    }

    fn queued(
        layer: TranslucentLayer,
        depth: f32,
        tie: u64,
        batch: Option<u64>,
    ) -> TranslucentItem {
        TranslucentItem {
            layer,
            depth,
            tie,
            batch,
            payload: 0,
        }
    }

    #[test]
    fn queue_order_is_layer_then_depth_then_tie_whatever_the_submission_order() {
        use TranslucentLayer::{After, Before, Sorted};
        let items = vec![
            (0, queued(After, 1.0, 0, None)),
            (0, queued(Sorted, 2.0, 5, None)),
            (1, queued(Sorted, 9.0, 0, None)),
            (1, queued(Before, 100.0, 1, None)),
            (0, queued(Before, -5.0, 0, None)),
            (1, queued(Sorted, 2.0, 3, None)),
            (0, queued(After, 50.0, 0, None)),
        ];
        let order = queue_order(&items);
        // Before by tie (depth ignored), sorted far to near with ties by `tie`, After by
        // source and index on equal ties.
        assert_eq!(order, [4, 3, 2, 5, 1, 0, 6]);
        let mut reversed = items.clone();
        reversed.reverse();
        let back: Vec<usize> = queue_order(&reversed)
            .into_iter()
            .map(|k| items.len() - 1 - k)
            .collect();
        // Only the exact ties (the two `After` items of one source) follow submission order.
        assert_eq!(back, [4, 3, 2, 5, 1, 6, 0]);
    }

    #[test]
    fn equal_keys_fall_back_to_source_then_index() {
        let s = TranslucentLayer::Sorted;
        let items = vec![
            (1, queued(s, 3.0, 0, None)),
            (0, queued(s, 3.0, 0, None)),
            (1, queued(s, 3.0, 0, None)),
            (0, queued(s, 3.0, 0, None)),
        ];
        assert_eq!(queue_order(&items), [1, 3, 0, 2]);
    }

    #[test]
    fn spans_merge_one_sources_equal_batches_only() {
        let s = TranslucentLayer::Sorted;
        let items = vec![
            (0, queued(s, 9.0, 0, Some(1))),
            (0, queued(s, 8.0, 0, Some(1))),
            (1, queued(s, 7.0, 0, Some(1))),
            (0, queued(s, 6.0, 0, Some(1))),
            (0, queued(s, 5.0, 0, Some(2))),
            (0, queued(s, 4.0, 0, None)),
            (0, queued(s, 3.0, 0, None)),
            (1, queued(s, 2.0, 0, Some(1))),
            (1, queued(s, 1.0, 0, Some(1))),
        ];
        let order = queue_order(&items);
        assert_eq!(order, (0..9).collect::<Vec<_>>());
        assert_eq!(
            queue_spans(&items, &order),
            [(0, 2), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1), (7, 2)]
        );
        assert!(queue_spans(&[], &[]).is_empty());
    }

    #[test]
    fn spans_of_one_source_are_its_runs() {
        let key = |source: Option<u32>, two_sided: bool, bin: u32, first: u32| DrawKey {
            source: source.map(MaterialId),
            two_sided,
            bin,
            mesh: (first, 36, 0),
        };
        let keys = [
            key(None, false, 0, 0),
            key(None, false, 0, 0),
            key(Some(3), false, 0, 0),
            key(Some(3), true, 0, 0),
            key(Some(3), true, 0, 0),
            key(None, false, 1, 0),
            key(None, false, 1, 0),
            key(None, false, 1, 36),
            key(None, false, 0, 0),
        ];
        // Batches as the glass source assigns them.
        let mut batches: HashMap<DrawKey, u64> = HashMap::new();
        let items: Vec<(usize, TranslucentItem)> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let next = batches.len() as u64;
                let batch = (!k.two_sided).then(|| *batches.entry(*k).or_insert(next));
                (
                    0,
                    queued(TranslucentLayer::Sorted, 100.0 - i as f32, 0, batch),
                )
            })
            .collect();
        let order = queue_order(&items);
        assert_eq!(queue_spans(&items, &order), runs(&keys));
    }

    #[test]
    fn sort_view_depth_is_the_order_key() {
        let view = SortView {
            eye: Vec3::new(1.0, 2.0, 3.0),
            forward: Vec3::new(0.0, 0.0, -1.0),
            orthographic: false,
        };
        assert_eq!(view.depth(Vec3::new(1.0, 2.0, -1.0)), 16.0);
        let ortho = SortView {
            orthographic: true,
            ..view
        };
        assert_eq!(ortho.depth(Vec3::new(5.0, 2.0, -1.0)), 4.0);
    }

    #[test]
    fn a_queue_keeps_nothing_for_no_items_and_empties_when_taken() {
        let queue = TranslucentQueue::new();
        let setup = || -> TranslucentSetup { Box::new(|_| Box::new(|_, _| {})) };
        queue.submit("a", setup(), Vec::new());
        assert!(queue.is_empty());
        let one = queued(TranslucentLayer::Sorted, 1.0, 0, None);
        queue.submit("a", setup(), vec![one, one]);
        queue.submit("b", setup(), vec![one]);
        assert_eq!(queue.len(), 3);
        let taken = queue.take();
        assert_eq!(
            taken
                .iter()
                .map(|s| (s.name, s.items.len()))
                .collect::<Vec<_>>(),
            [("a", 2), ("b", 1)]
        );
        assert!(queue.is_empty());
        queue.submit("c", setup(), vec![one]);
        assert_eq!(queue.clear(), 1);
        assert_eq!(queue.clear(), 0);
    }
}
