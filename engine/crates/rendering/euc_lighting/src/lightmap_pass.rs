//! The run-time side of lightmaps (LGT-21) inside [`crate::LightingFeature`]: the atlases and
//! receivers the handle holds, the frame's receiver draws and baked casters, and the lightmap
//! pass that writes `lighting.lightmap` for the resolve.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::Vec3;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::mesh::{STATIC_STRIDE, STATIC_UV1_OFFSET};
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    upload_cooked_texture, GpuScene, GraphTexture, InsertionPoint, PassKind, RenderError,
    RenderGraph, TextureRead, View, FLAG_MIRRORED, GBUFFER_DEPTH, GBUFFER_IDS, GBUFFER_NORMAL,
};
use euc_rhi::{
    BindGroupLayout, BindingResource, BindingType, Buffer, ColorAttachment, ColorTarget,
    CompareFunction, CullMode, DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc,
    IndexFormat, LoadOp, PipelineDesc, PipelineHandle, RasterState, RenderPassDesc, Sampler,
    SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages, StoreOp, Texture, TextureUsage,
    VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::gpu::layout;
use crate::lightmap::{Lightmap, LightmapId, LightmapReceiver, SHADOW_MASK_LIGHTS};
use crate::lights::{LightKey, LightList};
use crate::shaders::LIGHTMAP_WGSL;
use crate::shadow::sphere_in_frustum;
use crate::time_keys::{held_key_blend, KeyBlend};
use crate::timing::GpuTimer;
use crate::LightingError;

/// The lightmap pass's target: per pixel the irradiance its lightmap gives the G-buffer's
/// normal, the lightmap's index + 1 (0: none) and its shadow mask (Rgba32Uint, render size;
/// [`crate::lightmap::LightmapTexel`] reads one texel).
pub const LIGHTMAP_TARGET: &str = "lighting.lightmap";
/// The pass that writes [`LIGHTMAP_TARGET`].
pub const LIGHTMAP_PASS: &str = "lighting.lightmap";
/// The resolve's word for a mask channel that holds the shadowed directional light.
pub(crate) const SUN_CHANNEL: u32 = u32::MAX;
/// With slot + 1, a probe channel's word for a light that counts only where it has no shadow map in
/// the view (LGT-73). [`SUN_CHANNEL`] has the bit too.
pub(crate) const UNMAPPED_CHANNEL: u32 = euc_renderer::forward_light::PROBE_CHANNEL_UNMAPPED;

pub(crate) fn is_unmapped(code: u32) -> bool {
    code != SUN_CHANNEL && code & UNMAPPED_CHANNEL != 0
}

/// Whether a channel's word names a light whose maps leave its baked casters out.
pub(crate) fn is_masked(code: u32) -> bool {
    code != 0 && !is_unmapped(code)
}
/// Bytes of one receiver in the pass's storage buffer.
const RECEIVER_BYTES: usize = 32;
/// Depth bias toward the eye (reverse-Z), so a receiver passes the test against the G-buffer
/// depth its own triangles wrote through another pipeline. The slot test drops any other
/// surface it lets through.
const DEPTH_BIAS: i32 = 8;
const DEPTH_BIAS_SLOPE: f32 = 2.0;

/// An atlas the handle holds.
pub(crate) struct Entry {
    pub(crate) lightmap: Lightmap,
    /// The point lights of the mask's channels after the sun, in order.
    pub(crate) points: Vec<LightKey>,
    pub(crate) gpu: Option<[Texture; 3]>,
    /// A keyed atlas's other keys (LGT-36); `lightmap` is key 0.
    pub(crate) keyed: Option<KeyedAtlas>,
}

/// An atlas baked at several time keys (LGT-36): every key on the CPU, the pair the sun picks on
/// the GPU.
pub(crate) struct KeyedAtlas {
    /// Unit directions toward the sun at each key's time.
    pub(crate) keys: Vec<Vec3>,
    /// Each key's atlas while it is loaded, in key order (a streamed atlas loads only the keys
    /// the sun wants, LGT-37).
    pub(crate) lightmaps: Vec<Option<Lightmap>>,
    /// The keys on the GPU, at most two.
    pub(crate) resident: Vec<(usize, [Texture; 3])>,
    /// The pair and weight this frame.
    pub(crate) blend: Option<KeyBlend>,
}

/// Refuses a keyed set whose keys are not 1 to [`crate::time_keys::MAX_TIME_KEYS`] unit
/// directions, one per item.
pub(crate) fn check_keys(keys: &[Vec3], items: usize) -> Result<(), String> {
    if keys.is_empty() || keys.len() > crate::time_keys::MAX_TIME_KEYS {
        return Err(format!(
            "{} time keys; 1 to {}",
            keys.len(),
            crate::time_keys::MAX_TIME_KEYS
        ));
    }
    if keys.len() != items {
        return Err(format!("{} time keys for {items} bakes", keys.len()));
    }
    if keys
        .iter()
        .any(|k| !k.x.is_finite() || !k.y.is_finite() || !k.z.is_finite() || k.length() < 1e-6)
    {
        return Err("a time key's direction is not a direction".into());
    }
    Ok(())
}

/// Lightmaps and receivers, kept in the handle's shared state.
#[derive(Default)]
pub(crate) struct LightmapStore {
    pub(crate) entries: BTreeMap<LightmapId, Entry>,
    pub(crate) next: u32,
    pub(crate) user: BTreeMap<u64, LightmapReceiver>,
    pub(crate) ecs: Vec<(u64, LightmapReceiver)>,
    /// Textures of removed lightmaps, freed at the next prepare.
    pub(crate) trash: Vec<Texture>,
}

impl LightmapStore {
    pub(crate) fn add(
        &mut self,
        lightmap: Lightmap,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        lightmap.check()?;
        if points.len() != lightmap.shadow_points as usize {
            return Err(LightingError::BadLightmap(format!(
                "the mask holds {} point lights and {} were named",
                lightmap.shadow_points,
                points.len()
            )));
        }
        let id = LightmapId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| LightingError::BadLightmap("too many lightmaps".into()))?;
        self.entries.insert(
            id,
            Entry {
                lightmap,
                points: points.to_vec(),
                gpu: None,
                keyed: None,
            },
        );
        Ok(id)
    }

    /// Adds an atlas baked at `keys` (LGT-36): one atlas a key, all the same size, rects and
    /// mask channels. One key is [`Self::add`].
    pub(crate) fn add_keyed(
        &mut self,
        keys: &[Vec3],
        mut lightmaps: Vec<Lightmap>,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        check_keys(keys, lightmaps.len()).map_err(LightingError::BadLightmap)?;
        if lightmaps.len() == 1 {
            return self.add(lightmaps.remove(0), points);
        }
        let first = &lightmaps[0];
        for (k, l) in lightmaps.iter().enumerate() {
            l.check()?;
            if (l.width, l.height, &l.rects, l.shadow_sun, l.shadow_points)
                != (
                    first.width,
                    first.height,
                    &first.rects,
                    first.shadow_sun,
                    first.shadow_points,
                )
            {
                return Err(LightingError::BadLightmap(format!(
                    "key {k}'s atlas does not match key 0's size, rects or mask channels"
                )));
            }
        }
        let id = self.add(first.clone(), points)?;
        let entry = self.entries.get_mut(&id).expect("added above");
        entry.keyed = Some(KeyedAtlas {
            keys: keys.iter().map(|k| k.normalize_or_zero()).collect(),
            lightmaps: lightmaps.into_iter().map(Some).collect(),
            resident: Vec::new(),
            blend: None,
        });
        Ok(id)
    }

    /// Adds an atlas baked at `keys` with no key loaded yet (LGT-37): `layout` gives the size,
    /// rects and mask channels every key has (its texels are not used).
    pub(crate) fn add_streamed(
        &mut self,
        keys: &[Vec3],
        layout: Lightmap,
        points: &[LightKey],
    ) -> Result<LightmapId, LightingError> {
        check_keys(keys, keys.len()).map_err(LightingError::BadLightmap)?;
        let id = self.add(layout, points)?;
        let entry = self.entries.get_mut(&id).expect("added above");
        entry.keyed = Some(KeyedAtlas {
            keys: keys.iter().map(|k| k.normalize_or_zero()).collect(),
            lightmaps: vec![None; keys.len()],
            resident: Vec::new(),
            blend: None,
        });
        Ok(id)
    }

    /// Loads (`Some`) or drops (`None`) one key of a keyed atlas (LGT-37). A loaded key must
    /// have the atlas's size, rects and mask channels.
    pub(crate) fn set_key(
        &mut self,
        id: LightmapId,
        key: usize,
        lightmap: Option<Lightmap>,
    ) -> Result<(), LightingError> {
        let bad = |why: String| LightingError::BadLightmap(format!("atlas {}: {why}", id.0));
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| bad("not placed".into()))?;
        let layout = &entry.lightmap;
        let keyed = entry
            .keyed
            .as_mut()
            .ok_or_else(|| bad("not a keyed atlas".into()))?;
        if key >= keyed.lightmaps.len() {
            return Err(bad(format!("no key {key}")));
        }
        if let Some(l) = &lightmap {
            l.check()?;
            if (l.width, l.height, &l.rects, l.shadow_sun, l.shadow_points)
                != (
                    layout.width,
                    layout.height,
                    &layout.rects,
                    layout.shadow_sun,
                    layout.shadow_points,
                )
            {
                return Err(bad(format!(
                    "key {key}'s atlas does not match the atlas's size, rects or mask channels"
                )));
            }
        }
        keyed.lightmaps[key] = lightmap;
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: LightmapId) {
        if let Some(entry) = self.entries.remove(&id) {
            self.trash.extend(entry.gpu.into_iter().flatten());
            if let Some(keyed) = entry.keyed {
                self.trash
                    .extend(keyed.resident.into_iter().flat_map(|(_, t)| t));
            }
        }
    }

    /// Picks each keyed atlas's pair for a sun toward `to_sun` (`None`: keep the held pair), off
    /// `blend` the nearest key alone, and keeps only the pair's keys on the GPU, uploading the
    /// ones it lacks. Returns the keys uploaded.
    pub(crate) fn update_keys(
        &mut self,
        device: &Device,
        to_sun: Option<Vec3>,
        blend: bool,
        hysteresis_deg: f32,
    ) -> Result<u64, RenderError> {
        let mut uploads = 0;
        for (id, entry) in &mut self.entries {
            let Some(keyed) = entry.keyed.as_mut() else {
                continue;
            };
            let present: Vec<bool> = keyed.lightmaps.iter().map(Option::is_some).collect();
            let sun = to_sun.unwrap_or(Vec3::ZERO);
            // A streamed atlas with no key loaded draws nothing: probes light its receivers.
            let Some(first) = present.iter().position(|p| *p) else {
                keyed.blend = None;
                self.trash
                    .extend(keyed.resident.drain(..).flat_map(|(_, t)| t));
                continue;
            };
            let mut pair = held_key_blend(keyed.blend, &keyed.keys, &present, sun, hysteresis_deg)
                .unwrap_or(KeyBlend::single(first));
            if !blend {
                pair = pair.nearest();
            }
            keyed.blend = Some(pair);
            let wanted = pair.keys();
            let (keep, drop): (Vec<_>, Vec<_>) = keyed
                .resident
                .drain(..)
                .partition(|(k, _)| wanted.contains(k));
            self.trash.extend(drop.into_iter().flat_map(|(_, t)| t));
            keyed.resident = keep;
            for k in wanted {
                if keyed.resident.iter().any(|(r, _)| *r == k) {
                    continue;
                }
                let Some(lightmap) = keyed.lightmaps[k].as_ref() else {
                    continue;
                };
                let gpu = upload_atlas(device, &format!("{}.key{k}", id.0), lightmap)?;
                keyed.resident.push((k, gpu));
                uploads += 1;
            }
        }
        Ok(uploads)
    }

    /// Each keyed atlas's pair this frame, and the most keys any holds on the GPU.
    pub(crate) fn key_state(&self) -> (Vec<(LightmapId, KeyBlend)>, u32) {
        let mut pairs = Vec::new();
        let mut most = 0;
        for (id, entry) in &self.entries {
            if let Some(keyed) = &entry.keyed {
                if let Some(b) = keyed.blend {
                    pairs.push((*id, b));
                }
                most = most.max(keyed.resident.len() as u32);
            }
        }
        (pairs, most)
    }

    /// Frees removed atlases and uploads new ones: BC6H and BC7 as they are, or decoded on an
    /// adapter without BC.
    pub(crate) fn upload(&mut self, device: &Device) -> Result<(), RenderError> {
        for t in self.trash.drain(..) {
            device.destroy_texture(t);
        }
        for (id, entry) in &mut self.entries {
            if entry.gpu.is_some() || entry.keyed.is_some() {
                continue;
            }
            entry.gpu = Some(upload_atlas(device, &id.0.to_string(), &entry.lightmap)?);
        }
        Ok(())
    }

    /// Every receiver, the caller's then the ECS's, by key.
    fn receivers(&self) -> impl Iterator<Item = &LightmapReceiver> {
        self.user.values().chain(self.ecs.iter().map(|(_, r)| r))
    }
}

/// An atlas's irradiance, direction and mask textures, BC6H and BC7 as they are, or decoded on an
/// adapter without BC.
fn upload_atlas(device: &Device, name: &str, l: &Lightmap) -> Result<[Texture; 3], RenderError> {
    let up = |part: &str, t| {
        upload_cooked_texture(
            device,
            &format!("lighting.lightmap{name}.{part}"),
            t,
            TextureUsage::empty(),
        )
        .map(|u| u.texture)
    };
    Ok([
        up("irradiance", &l.irradiance)?,
        up("direction", &l.direction)?,
        up("shadow", &l.shadow)?,
    ])
}

/// One receiver to draw.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReceiverDraw {
    pub(crate) slot: u32,
    /// The LOD drawn: the pass keeps the pixels `gbuffer.ids` holds at this slot and LOD.
    pub(crate) lod: u32,
    /// Its lightmap's index this frame.
    pub(crate) index: u32,
    /// Its transform turns its triangles inside out.
    pub(crate) mirrored: bool,
    pub(crate) scale_offset: [f32; 4],
    pub(crate) first_index: u32,
    pub(crate) index_count: u32,
    pub(crate) base_vertex: i32,
    pub(crate) center: Vec3,
    pub(crate) radius: f32,
}

/// What a baked caster leaves under `r.shadow.method = baked`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BakedOut {
    /// The cascades.
    pub(crate) sun: bool,
    /// The maps of these light slots.
    pub(crate) lights: BTreeSet<u32>,
}

/// The lightmaps of one frame, made in prepare.
#[derive(Default)]
pub(crate) struct LightmapFrame {
    /// By index: the atlas's irradiance, direction and mask, then its second key's (LGT-36;
    /// the same three for a plain atlas).
    pub(crate) textures: Vec<[Texture; 6]>,
    /// By index: the second key's weight, 0 for a plain atlas.
    pub(crate) weights: Vec<f32>,
    /// By index: what each mask channel holds (0, [`SUN_CHANNEL`] or slot + 1); all 0 unless
    /// shadows are baked.
    pub(crate) channels: Vec<[u32; 4]>,
    /// Sorted by lightmap, mesh, winding and slot.
    pub(crate) draws: Vec<ReceiverDraw>,
    /// By GPU-scene slot; empty unless shadows are baked.
    pub(crate) baked: BTreeMap<u32, BakedOut>,
    /// The lights whose maps leave some baked caster out this frame (LGT-23): the union of
    /// `baked`.
    pub(crate) masked: BakedOut,
    /// Receivers that could not be placed: no instance, lightmap or rect, or a skinned mesh.
    pub(crate) skipped: u32,
}

impl LightmapFrame {
    /// The frame's lightmaps from `store`. `sun` is whether a shadowed directional light leads
    /// the list; `baked_shadows` whether `r.shadow.method = baked`.
    pub(crate) fn new(
        store: &LightmapStore,
        scene: &GpuScene,
        lights: &LightList,
        sun: bool,
        baked_shadows: bool,
    ) -> Self {
        let mut frame = Self::default();
        let mut index_of = BTreeMap::new();
        for (id, entry) in &store.entries {
            let (gpu, weight) = match (&entry.keyed, entry.gpu) {
                (None, Some(gpu)) => ([gpu[0], gpu[1], gpu[2], gpu[0], gpu[1], gpu[2]], 0.0),
                (Some(keyed), _) => {
                    let Some(pair) = keyed.blend else {
                        continue;
                    };
                    let tex = |k: usize| keyed.resident.iter().find(|(r, _)| *r == k);
                    let (Some((_, a)), Some((_, b))) = (tex(pair.first), tex(pair.second)) else {
                        continue;
                    };
                    ([a[0], a[1], a[2], b[0], b[1], b[2]], pair.weight)
                }
                _ => continue,
            };
            let mut channels = [0u32; SHADOW_MASK_LIGHTS];
            if baked_shadows {
                let l = &entry.lightmap;
                let first = usize::from(l.shadow_sun);
                if l.shadow_sun && sun {
                    channels[0] = SUN_CHANNEL;
                }
                for (k, key) in entry.points.iter().enumerate() {
                    if let (Some(slot), Some(c)) = (lights.slot(*key), channels.get_mut(first + k))
                    {
                        *c = slot + 1;
                    }
                }
            }
            index_of.insert(*id, frame.textures.len() as u32);
            frame.textures.push(gpu);
            frame.weights.push(weight);
            frame.channels.push(channels);
        }
        if store.user.is_empty() && store.ecs.is_empty() {
            return frame;
        }
        // Each instance's geometry, once, and whether it is mirrored.
        let geometry: BTreeMap<u32, _> = scene
            .draw_items()
            .map(|(s, g, flags)| (s, (g, flags & FLAG_MIRRORED != 0)))
            .collect();
        // An instance placed twice keeps its first placement: the caller's keys, then the ECS's.
        let mut placed = BTreeSet::new();
        for r in store.receivers() {
            let (Some(slot), Some(&index)) = (scene.slot(r.instance), index_of.get(&r.lightmap))
            else {
                frame.skipped += 1;
                continue;
            };
            let k = index as usize;
            if baked_shadows {
                let out = frame.baked.entry(slot).or_default();
                for c in frame.channels[k] {
                    match c {
                        0 => {}
                        SUN_CHANNEL => {
                            out.sun = true;
                            frame.masked.sun = true;
                        }
                        s => {
                            out.lights.insert(s - 1);
                            frame.masked.lights.insert(s - 1);
                        }
                    }
                }
            }
            let Some(rect) = r.rect else {
                continue;
            };
            if !placed.insert(slot) {
                frame.skipped += 1;
                continue;
            }
            let entry = &store.entries[&r.lightmap];
            // Every LOD that holds the layout (LGT-23): the fragment test keeps the pixels the
            // G-buffer holds at each, whichever LOD the cull chose.
            let lods = geometry
                .get(&slot)
                .and_then(|(g, _)| scene.meshes().geometry(*g))
                .map_or(0, |g| g.lods.len() as u32)
                .min(r.lods.max(1));
            let ranges: Vec<_> = (0..lods)
                .map_while(|lod| {
                    geometry
                        .get(&slot)
                        .and_then(|(g, _)| scene.meshes().lod_range(*g, lod as usize))
                })
                .collect();
            let bounds = scene.slot_bounds(slot);
            match (entry.lightmap.rects.get(rect as usize), bounds) {
                (Some(_), Some((center, radius)))
                    if !ranges.is_empty() && ranges.iter().all(|r| !r.skinned) =>
                {
                    for (lod, range) in ranges.iter().enumerate() {
                        frame.draws.push(ReceiverDraw {
                            slot,
                            lod: lod as u32,
                            index,
                            mirrored: geometry.get(&slot).is_some_and(|g| g.1),
                            scale_offset: entry.lightmap.scale_offset(rect as usize),
                            first_index: range.first_index,
                            index_count: range.index_count,
                            base_vertex: range.base_vertex,
                            center,
                            radius,
                        });
                    }
                }
                _ => frame.skipped += 1,
            }
        }
        frame.draws.sort_by_key(|d| {
            let mesh = (d.first_index, d.base_vertex, d.index_count);
            (d.index, mesh, d.mirrored, d.slot)
        });
        frame
    }

    /// Whether a caster at `slot` draws into a map: `light` is `None` for a cascade, else the
    /// map's light slot.
    pub(crate) fn casts(&self, slot: u32, light: Option<u32>) -> bool {
        self.baked.get(&slot).is_none_or(|out| match light {
            None => !out.sun,
            Some(s) => !out.lights.contains(&s),
        })
    }

    /// The probe channel table (`Lighting.probe_lights`, LGT-23): what each of the probe
    /// volume's shadow channels holds (0, [`SUN_CHANNEL`] or slot + 1), naming a light only
    /// when the volume holds it and its maps leave baked casters out this frame, so no light
    /// is shadowed by its static casters twice. A point light whose maps, if it has any, hold them
    /// has [`UNMAPPED_CHANNEL`] too when it is in `casting`, the slots of the lights that cast
    /// shadows: it counts in the views where it has no map (LGT-73). `sun` is whether the volume's
    /// first channel is the sun; `points` the slots of its point channels' lights, in order.
    pub(crate) fn probe_lights(
        &self,
        sun: bool,
        points: &[Option<u32>],
        casting: &BTreeSet<u32>,
    ) -> [u32; 4] {
        let mut out = [0u32; SHADOW_MASK_LIGHTS];
        let first = usize::from(sun);
        if sun && self.masked.sun {
            out[0] = SUN_CHANNEL;
        }
        for (k, slot) in points.iter().enumerate() {
            if let (Some(slot), Some(c)) = (slot, out.get_mut(first + k)) {
                if self.masked.lights.contains(slot) {
                    *c = slot + 1;
                } else if casting.contains(slot) {
                    *c = (slot + 1) | UNMAPPED_CHANNEL;
                }
            }
        }
        out
    }

    /// The resolve's channel table: four words a lightmap, at least one entry.
    pub(crate) fn channel_bytes(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = self
            .channels
            .iter()
            .flatten()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        if bytes.is_empty() {
            bytes = vec![0; 16];
        }
        bytes
    }
}

/// The lightmap pipeline and its group 2.
#[derive(Clone, Copy)]
pub(crate) struct LightmapGpu {
    /// The faces turned away, then those turned to the camera: see [`LightmapGpu::new`]. A
    /// mirrored instance's are the other way round.
    pub(crate) pipelines: [PipelineHandle; 2],
    pub(crate) layout: BindGroupLayout,
    pub(crate) sampler: Sampler,
    /// A 1 × 1 Rgba32Uint of zeros, bound in place of the target when the pass does not run.
    pub(crate) no_target: Texture,
}

impl LightmapGpu {
    pub(crate) fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        view_layout: BindGroupLayout,
        scene_layout: BindGroupLayout,
    ) -> Result<Self, RenderError> {
        let vf = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let f = ShaderStages::FRAGMENT;
        let group = layout(
            device,
            "lighting.lightmap",
            &[
                (vf, BindingType::STORAGE_READ),
                (f, BindingType::TEXTURE_2D_UNFILTERED),
                (f, BindingType::TEXTURE_2D_UINT),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::Sampler(SamplerKind::Filtering)),
                // The second time key's atlas (LGT-36).
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D),
                (f, BindingType::TEXTURE_2D),
            ],
        )?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{LIGHTMAP_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new(LIGHTMAP_PASS, shaders.stage(&source, "vs_lightmap"));
        desc.fragment = Some(shaders.stage(&source, "fs_lightmap"));
        desc.vertex_buffers = vec![VertexBufferLayout {
            stride: STATIC_STRIDE,
            step: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    location: 0,
                    format: VertexFormat::Float32x3,
                    offset: 0,
                },
                VertexAttribute {
                    location: 1,
                    format: VertexFormat::Float32x2,
                    offset: STATIC_UV1_OFFSET,
                },
            ],
        }];
        desc.depth = Some(DepthState {
            format: Format::Depth32Float,
            write: false,
            compare: CompareFunction::GreaterEqual,
            bias: DEPTH_BIAS,
            bias_slope_scale: DEPTH_BIAS_SLOPE,
        });
        desc.color_targets = vec![ColorTarget::new(Format::Rgba32Uint)];
        desc.layouts = vec![view_layout, scene_layout, group];
        // Both windings and both faces, since a G-buffer draw may be mirrored or two-sided: the
        // depth and slot tests keep its surface. At an object's edge the depth bias lets a face
        // turned away through too, such as a wall's end that stands in the next wall, whose
        // texels are black. So those are drawn first, and the faces seen go over them (LGT-71).
        let mut faces = |cull| {
            desc.raster = RasterState {
                cull,
                ..RasterState::default()
            };
            create_pipeline(device, shaders, PipelineDesc::Graphics(desc.clone()))
        };
        let pipelines = [faces(CullMode::Front)?, faces(CullMode::Back)?];
        let sampler = device.create_sampler(&SamplerDesc::linear("lighting.lightmap"))?;
        let no_target = device.create_texture(&euc_rhi::TextureDesc::d2(
            "lighting.no_lightmap",
            1,
            1,
            Format::Rgba32Uint,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(
            no_target,
            &euc_rhi::TextureRegion::full(1, 1),
            &[0u8; 16],
            None,
        )?;
        Ok(Self {
            pipelines,
            layout: group,
            sampler,
            no_target,
        })
    }
}

/// A run of receivers drawn instanced: one lightmap, one mesh (a LOD's range) and one winding.
#[derive(Clone, Copy)]
struct Run {
    index: u32,
    mirrored: bool,
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    first: u32,
    count: u32,
}

/// The receivers of `frame` that `view` sees, as the pass's storage bytes, draw runs and the
/// number of receivers (each drawn at one or more LODs).
fn visible_runs(frame: &LightmapFrame, planes: &[[f32; 4]; 6]) -> (Vec<u8>, Vec<Run>, usize) {
    let mut bytes = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut slots = BTreeSet::new();
    for d in frame
        .draws
        .iter()
        .filter(|d| sphere_in_frustum(planes, d.center, d.radius))
    {
        slots.insert(d.slot);
        let entry = (bytes.len() / RECEIVER_BYTES) as u32;
        let weight = frame.weights.get(d.index as usize).copied().unwrap_or(0.0);
        for w in [d.slot, d.index, d.lod, weight.to_bits()] {
            bytes.extend(w.to_le_bytes());
        }
        for v in d.scale_offset {
            bytes.extend(v.to_le_bytes());
        }
        match runs.last_mut() {
            Some(r)
                if (
                    r.index,
                    r.first_index,
                    r.index_count,
                    r.base_vertex,
                    r.mirrored,
                ) == (
                    d.index,
                    d.first_index,
                    d.index_count,
                    d.base_vertex,
                    d.mirrored,
                ) =>
            {
                r.count += 1;
            }
            _ => runs.push(Run {
                index: d.index,
                mirrored: d.mirrored,
                first_index: d.first_index,
                index_count: d.index_count,
                base_vertex: d.base_vertex,
                first: entry,
                count: 1,
            }),
        }
    }
    (bytes, runs, slots.len())
}

/// Adds the lightmap pass for `view` when it sees a receiver: `None` otherwise, and the resolve
/// binds [`LightmapGpu::no_target`]. `receivers` is the view's grown storage buffer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_pass(
    graph: &mut RenderGraph,
    device: &Device,
    view: &View,
    planes: &[[f32; 4]; 6],
    frame: &LightmapFrame,
    gpu: LightmapGpu,
    view_layout: BindGroupLayout,
    receivers: &mut Option<(Buffer, u64)>,
    scene: (euc_rhi::BindGroup, Buffer, Buffer),
    timer: GpuTimer,
) -> Result<Option<usize>, RenderError> {
    if frame.draws.is_empty()
        || graph.texture(GBUFFER_IDS).is_none()
        || graph.texture(GBUFFER_NORMAL).is_none()
    {
        return Ok(None);
    }
    let (bytes, runs, drawn) = visible_runs(frame, planes);
    if runs.is_empty() {
        return Ok(None);
    }
    let needed = (bytes.len() as u64).next_power_of_two();
    let buffer = match *receivers {
        Some((b, size)) if size >= needed => b,
        old => {
            if let Some((b, _)) = old {
                device.destroy_buffer(b);
            }
            let b = device.create_buffer(&euc_rhi::BufferDesc::new(
                "lighting.lightmap_receivers",
                needed,
                euc_rhi::BufferUsage::STORAGE | euc_rhi::BufferUsage::COPY_DST,
            ))?;
            *receivers = Some((b, needed));
            b
        }
    };
    device.write_buffer(buffer, 0, &bytes)?;
    graph.create_texture(LIGHTMAP_TARGET, view.render_desc(Format::Rgba32Uint));
    let textures = frame.textures.clone();
    let (scene_group, vertices, indices) = scene;
    graph.add_pass(
        LIGHTMAP_PASS,
        InsertionPoint::Lighting,
        PassKind::Raster,
        move |pass| {
            let read = |pass: &mut euc_renderer::PassBuilder<'_>, name: &str| {
                pass.texture(name)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled))
            };
            let normal = read(pass, GBUFFER_NORMAL);
            let ids = read(pass, GBUFFER_IDS);
            let depth: Option<GraphTexture> =
                pass.texture(GBUFFER_DEPTH).map(|t| pass.depth_test(t));
            let target = pass
                .texture(LIGHTMAP_TARGET)
                .map(|t| pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store));
            Box::new(move |ctx| {
                let (Some(normal), Some(ids), Some(depth), Some(target), Some(view_uniforms)) = (
                    normal.and_then(|t| ctx.texture(t)),
                    ids.and_then(|t| ctx.texture(t)),
                    depth.and_then(|t| ctx.texture(t)),
                    target.and_then(|t| ctx.texture(t)),
                    ctx.view_uniforms(),
                ) else {
                    return;
                };
                let stamps = timer.pass(ctx.pass_name());
                ctx.encoder.begin_render_pass(&RenderPassDesc {
                    label: ctx.pass_name().into(),
                    color: vec![ColorAttachment::clear(target, [0.0; 4])],
                    depth: Some(DepthAttachment {
                        read_only: true,
                        ..DepthAttachment::load(depth)
                    }),
                    timestamps: stamps,
                });
                // The rectangle drawn this frame under dynamic resolution (POST-18).
                if let Some([w, h]) = ctx.viewport() {
                    ctx.encoder.set_viewport(0.0, 0.0, w as f32, h as f32);
                    ctx.encoder.set_scissor(0, 0, w, h);
                }
                ctx.bind_sequential(
                    0,
                    "lighting.lightmap_view",
                    view_layout,
                    [BindingResource::buffer(view_uniforms)],
                );
                ctx.encoder.set_bind_group(1, scene_group);
                ctx.encoder.set_vertex_buffer(0, vertices, 0);
                ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                let (mut bound, mut set) = (None, None);
                for (n, r) in runs.iter().chain(&runs).enumerate() {
                    let seen = n >= runs.len();
                    let faces = usize::from(seen != r.mirrored);
                    if set != Some(faces) {
                        ctx.encoder.set_pipeline(gpu.pipelines[faces]);
                        set = Some(faces);
                    }
                    if bound != Some(r.index) {
                        let [irradiance, direction, shadow, irradiance_b, direction_b, shadow_b] =
                            textures[r.index as usize];
                        ctx.bind_sequential(
                            2,
                            "lighting.lightmap",
                            gpu.layout,
                            [
                                BindingResource::buffer(buffer),
                                BindingResource::Texture(normal),
                                BindingResource::Texture(ids),
                                BindingResource::Texture(irradiance),
                                BindingResource::Texture(direction),
                                BindingResource::Texture(shadow),
                                BindingResource::Sampler(gpu.sampler),
                                BindingResource::Texture(irradiance_b),
                                BindingResource::Texture(direction_b),
                                BindingResource::Texture(shadow_b),
                            ],
                        );
                        bound = Some(r.index);
                    }
                    ctx.encoder.draw_indexed(
                        r.index_count,
                        r.count,
                        r.first_index,
                        r.base_vertex,
                        r.first,
                    );
                }
                ctx.encoder.end_render_pass();
            })
        },
    );
    Ok(Some(drawn))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baked_casters_leave_only_the_maps_their_masks_hold() {
        let mut frame = LightmapFrame::default();
        frame.baked.insert(
            3,
            BakedOut {
                sun: true,
                lights: [5].into_iter().collect(),
            },
        );
        frame.baked.insert(4, BakedOut::default());
        assert!(!frame.casts(3, None));
        assert!(!frame.casts(3, Some(5)));
        assert!(frame.casts(3, Some(6)));
        assert!(frame.casts(4, None));
        assert!(frame.casts(9, None));
        assert_eq!(frame.channel_bytes(), vec![0; 16]);
        // The probes name only the lights whose maps leave casters out.
        let none = BTreeSet::new();
        assert_eq!(frame.probe_lights(true, &[Some(5)], &none), [0; 4]);
        frame.masked = BakedOut {
            sun: true,
            lights: [5].into_iter().collect(),
        };
        assert_eq!(
            frame.probe_lights(true, &[Some(6), Some(5), None], &none),
            [SUN_CHANNEL, 0, 6, 0]
        );
        assert_eq!(frame.probe_lights(false, &[Some(5)], &none), [6, 0, 0, 0]);
        // A lamp whose maps hold every caster is named for the views where it has none (LGT-73), if it
        // casts shadows at all; one whose maps leave casters out is named as before.
        let casting = [5, 6].into_iter().collect();
        let codes = frame.probe_lights(true, &[Some(6), Some(5), Some(7)], &casting);
        assert_eq!(codes, [SUN_CHANNEL, 7 | UNMAPPED_CHANNEL, 6, 0]);
        assert_eq!(codes.map(is_unmapped), [false, true, false, false]);
        assert_eq!(codes.map(is_masked), [true, false, true, false]);
        frame.channels.push([SUN_CHANNEL, 6, 0, 0]);
        assert_eq!(
            &frame.channel_bytes()[..8],
            &[255, 255, 255, 255, 6, 0, 0, 0]
        );
    }
}
