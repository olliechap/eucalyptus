//! The GPU viewport: a level drawn by the engine renderer with lighting, shadows and
//! materials, read back for the studio.
//!
//! # How the image reaches the studio
//!
//! The studio's `Gpu` owns the window's wgpu device and its egui renderer, and does not hand
//! out the egui renderer, so the viewport cannot register a renderer texture with egui
//! directly. Instead [`LevelViewport`] renders offscreen with the same [`Device`] (an `Arc`
//! clone), reads the frame back with [`Renderer::capture`] and returns RGBA8 bytes; the studio
//! uploads them as an egui texture. The same frame reads back the instance-ID buffer
//! (`gbuffer.ids`) and the view distance (`lighting.linear_depth`), which picking, marquee
//! selection and the overlay's depth test use. It costs one copy per frame and redraws only
//! when the camera, the level or the preview changes.
//!
//! # What draws
//!
//! Actors with a [`StaticMesh`] become renderer instances: primitives made here, mesh files
//! through `mer_asset_pipeline` with their glTF materials and textures as `mer_materials`
//! standard instances. A [`MaterialTint`] sets the renderer's default material parameters.
//! [`Light`] actors become `mer_lighting` lights (directional, point, spot). A sky light always
//! fills the shadows; without one, shadowed sides go black. Exposure follows the brightest
//! light, so a lamp-lit night reads as well as a sunny day.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use mer_lighting::{LightDesc, LightingFeature, LightingHandle, SkyLight, LINEAR_DEPTH};
use mer_materials::{
    standard_material, MaterialDomain, MaterialFeature, MaterialRuntime, PbrAlphaMode,
    PbrMaterialData, SharedRuntime,
};
use mer_reflect::settings::SettingValue;
use mer_renderer::{
    DebugView, FrameInput, GeometryId, InstanceDesc, InstanceId, MaterialId, MaterialParams,
    Renderer, RendererDesc, ViewId, FLAG_CAST_SHADOW, FLAG_HIDDEN, GBUFFER_IDS,
};
use mer_rhi::{Device, Format};

use crate::camera::Camera;
use crate::component::{Light, LightKind, MaterialTint, MeshShape, StaticMesh, LIGHT};
use crate::component::{MATERIAL_TINT, STATIC_MESH};
use crate::document::WorldDocument;
use crate::error::WorldEditorError;
use crate::math::{Quatd, Vec3d, Xform};
use crate::meshes::{self, MeshFile};

/// Line segments in a mesh's own space, for the wireframe overlay.
pub type Edges = Arc<Vec<[[f32; 3]; 2]>>;

/// The renderer view the viewport draws.
pub const VIEW: ViewId = ViewId(1);

/// How the viewport shades the level (`world_editor.view_mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ViewMode {
    /// Lights, shadows and materials.
    #[default]
    Lit,
    /// Base colour only.
    Unlit,
    /// Base colour, dimmed, with every triangle edge on top.
    Wireframe,
    /// Base colour, dimmed, with collider outlines coloured by surface.
    Collision,
}

impl ViewMode {
    pub const ALL: [ViewMode; 4] = [
        ViewMode::Lit,
        ViewMode::Unlit,
        ViewMode::Wireframe,
        ViewMode::Collision,
    ];

    /// The setting's value: `lit`, `unlit`, `wireframe`, `collision`.
    pub fn key(self) -> &'static str {
        match self {
            ViewMode::Lit => "lit",
            ViewMode::Unlit => "unlit",
            ViewMode::Wireframe => "wireframe",
            ViewMode::Collision => "collision",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Lit => "Lit",
            ViewMode::Unlit => "Unlit",
            ViewMode::Wireframe => "Wireframe",
            ViewMode::Collision => "Collision",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == text)
    }

    /// The overlay dims the image by this much in this mode.
    pub fn image_brightness(self) -> f32 {
        match self {
            ViewMode::Lit | ViewMode::Unlit => 1.0,
            ViewMode::Wireframe => 0.3,
            ViewMode::Collision => 0.45,
        }
    }
}

/// The lighting preview: a sun from the time of day, and a night toggle. Nothing here is
/// saved unless someone saves it to the level's sun.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightingPreview {
    /// Hours, 0 to 24, when the scrubber drives the sun; `None` keeps the level's own sun.
    pub hour: Option<f64>,
    /// Sun and sky off; only the level's lamps light it (`world_editor.preview.night`).
    pub night: bool,
}

/// Daylight sun in lux for the editor's default sun.
pub const DEFAULT_SUN_LUX: f64 = 20_000.0;

/// The sun for `hour` (0 to 24): the direction its light travels and its lux. The sun rises
/// in the east (+X) at six, is highest at noon towards the south (−Z... tilted), and sets in the
/// west at eighteen. Below the horizon it gives no light.
pub fn sun_at(hour: f64, lux: f64) -> (Vec3d, f64) {
    let t = (hour.rem_euclid(24.0) - 6.0) / 12.0 * std::f64::consts::PI;
    let elevation_sin = t.sin();
    // From east (+X) over the south (+Z tilt) to west (−X).
    let to_sun = Vec3d::new(t.cos(), elevation_sin * 0.9, elevation_sin * 0.43).normalize_or_zero();
    let strength = elevation_sin.max(0.0).powf(0.6);
    (-to_sun, lux * strength)
}

/// The direction an actor's light travels: its local −Z in the world.
pub fn light_direction(world: &Xform) -> Vec3d {
    world
        .rotation
        .rotate(Vec3d::new(0.0, 0.0, -1.0))
        .normalize_or_zero()
}

/// The rotation that sends light along `direction`, for saving a previewed sun.
pub fn rotation_for_direction(direction: Vec3d) -> Quatd {
    Quatd::from_to(Vec3d::new(0.0, 0.0, -1.0), direction)
}

/// One rendered frame, read back.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// sRGB RGBA8, top row first.
    pub rgba: Vec<u8>,
    /// Per pixel: the instance slot plus one, 0 where nothing drew. Empty when the ID
    /// buffer could not be read.
    ids: Vec<u32>,
    /// Per pixel: metres along the view axis, 0 where nothing drew. Empty when unread.
    depth: Vec<f32>,
    owners: Arc<HashMap<u32, u64>>,
}

impl Frame {
    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.width && y < self.height).then(|| (y * self.width + x) as usize)
    }

    /// True when picking can use the ID buffer.
    pub fn has_ids(&self) -> bool {
        !self.ids.is_empty()
    }

    /// The actor drawn at pixel (`x`, `y`).
    pub fn actor_at(&self, x: u32, y: u32) -> Option<u64> {
        let id = *self.ids.get(self.index(x, y)?)? & 0x0fff_ffff;
        if id == 0 {
            return None;
        }
        self.owners.get(&(id - 1)).copied()
    }

    /// Metres along the view axis at pixel (`x`, `y`); `None` where nothing drew.
    pub fn depth_at(&self, x: u32, y: u32) -> Option<f32> {
        let d = *self.depth.get(self.index(x, y)?)?;
        (d > 0.0 && d.is_finite()).then_some(d)
    }

    /// The actors with at least one pixel inside the rectangle, corners in pixels.
    pub fn actors_in(&self, a: [u32; 2], b: [u32; 2]) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        if self.ids.is_empty() {
            return out;
        }
        let (x0, x1) = (
            a[0].min(b[0]),
            a[0].max(b[0]).min(self.width.saturating_sub(1)),
        );
        let (y0, y1) = (
            a[1].min(b[1]),
            a[1].max(b[1]).min(self.height.saturating_sub(1)),
        );
        let mut last = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let id = self.ids[(y * self.width + x) as usize] & 0x0fff_ffff;
                if id != 0 && id != last {
                    last = id;
                    if let Some(guid) = self.owners.get(&(id - 1)) {
                        out.insert(*guid);
                    }
                }
            }
        }
        out
    }
}

/// What the viewport draws besides the level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewportOptions {
    pub mode: ViewMode,
    /// Actors not drawn (hidden in the outliner, or outside an isolated set).
    pub hidden: BTreeSet<u64>,
    /// Actors drawn darker, such as the rest of the level while a prefab is edited in place.
    pub dimmed: BTreeSet<u64>,
    pub preview: LightingPreview,
}

/// A mesh file on the GPU: a geometry and a material per part.
struct FileGpu {
    parts: Vec<(GeometryId, MaterialId)>,
    edges: Edges,
    bounds: ([f64; 3], [f64; 3]),
}

struct ActorGpu {
    look: String,
    instances: Vec<InstanceId>,
    /// The mesh scale on top of the actor's world scale.
    mesh_scale: [f64; 3],
    edges: Edges,
}

/// The light the viewport is lit by this frame, for the status line and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LitBy {
    /// The direction sunlight travels, and its lux; `None` at night or with no sun.
    pub sun: Option<(Vec3d, f64)>,
    pub lamps: usize,
    pub exposure: f64,
    /// The level has no sun, so the editor's default sun lights it.
    pub default_sun: bool,
}

/// A level drawn by the engine renderer.
pub struct LevelViewport {
    renderer: Renderer,
    lighting: Option<LightingHandle>,
    materials: Option<SharedRuntime>,
    project: PathBuf,
    primitives: HashMap<String, (GeometryId, Edges)>,
    files: HashMap<String, Result<Arc<FileGpu>, String>>,
    params: HashMap<[u32; 9], MaterialId>,
    actors: HashMap<u64, ActorGpu>,
    owners: Arc<HashMap<u32, u64>>,
    synced: Option<(u64, ViewportOptions)>,
    lit: LitBy,
    frames: u64,
    /// Mesh files that did not load, and other drawing problems.
    pub problems: Vec<String>,
}

impl std::fmt::Debug for LevelViewport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LevelViewport")
            .field("actors", &self.actors.len())
            .field("lit", &self.lit)
            .finish()
    }
}

impl LevelViewport {
    /// A viewport on `device`. `project` is the root mesh paths are relative to.
    pub fn new(device: &Device, project: impl Into<PathBuf>) -> Result<Self, WorldEditorError> {
        let gpu = |e: &dyn std::fmt::Display| WorldEditorError::Gpu(e.to_string());
        let desc = RendererDesc {
            output_format: Format::Rgba8UnormSrgb,
            ..RendererDesc::default()
        };
        let mut renderer = Renderer::new(device, desc).map_err(|e| gpu(&e))?;
        let mut problems = Vec::new();
        let materials = match MaterialRuntime::new(device, Default::default()) {
            Ok(runtime) => {
                let runtime = runtime.shared();
                let added = {
                    let mut rt = runtime.lock().map_err(|_| gpu(&"materials lock"))?;
                    rt.add_material(standard_material(MaterialDomain::Surface))
                        .and_then(|_| rt.add_material(standard_material(MaterialDomain::Masked)))
                };
                match added.map_err(|e| e.to_string()).and_then(|_| {
                    renderer
                        .add_feature(Box::new(MaterialFeature::new(runtime.clone())))
                        .map_err(|e| e.to_string())
                }) {
                    Ok(()) => Some(runtime),
                    Err(error) => {
                        problems.push(format!("materials are off: {error}"));
                        None
                    }
                }
            }
            Err(error) => {
                problems.push(format!("materials are off: {error}"));
                None
            }
        };
        let feature = LightingFeature::new();
        let handle = feature.handle();
        let lighting = match renderer.add_feature(Box::new(feature)) {
            Ok(()) => {
                handle.request_capture(&[GBUFFER_IDS, LINEAR_DEPTH]);
                Some(handle)
            }
            Err(error) => {
                problems.push(format!("lighting is off, so picking uses rays: {error}"));
                None
            }
        };
        Ok(Self {
            renderer,
            lighting,
            materials,
            project: project.into(),
            primitives: HashMap::new(),
            files: HashMap::new(),
            params: HashMap::new(),
            actors: HashMap::new(),
            owners: Arc::new(HashMap::new()),
            synced: None,
            lit: LitBy::default(),
            frames: 0,
            problems,
        })
    }

    /// A viewport on a headless device, for tests and agents.
    pub fn headless(project: impl Into<PathBuf>) -> Result<Self, WorldEditorError> {
        let device = Device::headless().map_err(|e| WorldEditorError::Gpu(e.to_string()))?;
        Self::new(&device, project)
    }

    pub fn device(&self) -> &Device {
        self.renderer.device()
    }

    /// What lights the last synced frame.
    pub fn lit_by(&self) -> LitBy {
        self.lit
    }

    /// True while materials are still compiling, so another frame will look different.
    pub fn settling(&self) -> bool {
        self.materials.as_ref().is_some_and(|rt| {
            rt.lock()
                .map(|rt| rt.counters().fallback > 0)
                .unwrap_or(false)
        }) || self.frames < 3
    }

    /// The local bounds of a mesh file, once loaded.
    pub fn mesh_bounds(&self) -> std::collections::BTreeMap<String, ([f64; 3], [f64; 3])> {
        self.files
            .iter()
            .filter_map(|(path, file)| Some((path.clone(), file.as_ref().ok()?.bounds)))
            .collect()
    }

    /// The edges of what `guid` draws and the scale they need on top of its world transform.
    pub fn edges_of(&self, guid: u64) -> Option<(Edges, [f64; 3])> {
        self.actors
            .get(&guid)
            .map(|a| (a.edges.clone(), a.mesh_scale))
    }

    fn material(&mut self, params: MaterialParams) -> MaterialId {
        let key = [
            params.base_color[0].to_bits(),
            params.base_color[1].to_bits(),
            params.base_color[2].to_bits(),
            params.base_color[3].to_bits(),
            params.emissive[0].to_bits(),
            params.emissive[1].to_bits(),
            params.emissive[2].to_bits(),
            params.roughness.to_bits(),
            params.metallic.to_bits(),
        ];
        if let Some(id) = self.params.get(&key) {
            return *id;
        }
        let id = self.renderer.scene_mut().add_material(params);
        self.params.insert(key, id);
        id
    }

    fn primitive(&mut self, shape: MeshShape, size: [f64; 3]) -> Option<(GeometryId, Edges)> {
        let key = meshes::primitive_key(shape, size);
        if let Some(found) = self.primitives.get(&key) {
            return Some(found.clone());
        }
        let mesh = meshes::primitive(shape, size);
        let device = self.renderer.device().clone();
        let scene = self.renderer.scene_mut();
        let made = scene
            .meshes_mut()
            .upload(&device, &mesh)
            .and_then(|handle| scene.meshes_mut().single(handle));
        match made {
            Ok(geometry) => {
                let entry = (geometry, Arc::new(meshes::edges(&mesh)));
                self.primitives.insert(key, entry.clone());
                Some(entry)
            }
            Err(error) => {
                self.problems.push(format!("{}: {error}", shape.key()));
                None
            }
        }
    }

    fn file(&mut self, path: &str) -> Result<Arc<FileGpu>, String> {
        if let Some(found) = self.files.get(path) {
            return found.clone();
        }
        let loaded =
            meshes::load_mesh_file(&self.project, path).and_then(|f| self.upload_file(path, f));
        if let Err(error) = &loaded {
            self.problems.push(error.clone());
        }
        self.files.insert(path.to_string(), loaded.clone());
        loaded
    }

    fn upload_file(&mut self, path: &str, file: MeshFile) -> Result<Arc<FileGpu>, String> {
        let device = self.renderer.device().clone();
        let mut edges = Vec::new();
        let mut parts = Vec::new();
        let mut instances: HashMap<usize, MaterialId> = HashMap::new();
        for texture in file.textures.iter().flatten() {
            if let Some(rt) = &self.materials {
                if let Ok(mut rt) = rt.lock() {
                    if let Err(error) = rt.upload_texture(
                        texture.name.clone(),
                        texture.width,
                        texture.height,
                        &texture.rgba8,
                        texture.srgb,
                    ) {
                        self.problems.push(format!("{}: {error}", texture.name));
                    }
                }
            }
        }
        for part in &file.parts {
            if edges.len() < meshes::MAX_EDGES {
                edges.extend(meshes::edges(&part.mesh));
            }
            let scene = self.renderer.scene_mut();
            let geometry = scene
                .meshes_mut()
                .upload(&device, &part.mesh)
                .and_then(|handle| scene.meshes_mut().single(handle))
                .map_err(|e| format!("{path}: {e}"))?;
            let material = match part.material {
                Some(index) => match instances.get(&index) {
                    Some(id) => *id,
                    None => {
                        let id = self.file_material(path, &file, index);
                        instances.insert(index, id);
                        id
                    }
                },
                None => self.material(MaterialParams::default()),
            };
            parts.push((geometry, material));
        }
        Ok(Arc::new(FileGpu {
            parts,
            edges: Arc::new(edges),
            bounds: file.bounds(),
        }))
    }

    /// A glTF material: a `mer_materials` standard instance when it has textures, else the
    /// renderer's default material with its factors.
    fn file_material(&mut self, path: &str, file: &MeshFile, index: usize) -> MaterialId {
        let Some(ir) = file.materials.get(index) else {
            return self.material(MaterialParams::default());
        };
        let fallback = MaterialParams {
            base_color: ir.base_color,
            emissive: ir.emissive,
            roughness: ir.roughness,
            metallic: ir.metallic,
        };
        let texture = |t: &Option<mer_asset_pipeline::ir::TextureRef>| {
            t.and_then(|t| file.textures.get(t.texture as usize)?.as_ref())
                .map(|t| t.name.clone())
        };
        let textured = [
            &ir.base_color_texture,
            &ir.metallic_roughness_texture,
            &ir.normal_texture,
            &ir.emissive_texture,
        ]
        .iter()
        .any(|t| texture(t).is_some());
        let Some(runtime) = self.materials.clone().filter(|_| textured) else {
            return self.material(fallback);
        };
        let data = PbrMaterialData {
            name: format!("{path}#material{index}"),
            base_color: ir.base_color,
            base_color_texture: texture(&ir.base_color_texture),
            metallic: ir.metallic,
            roughness: ir.roughness,
            metallic_roughness_texture: texture(&ir.metallic_roughness_texture),
            normal_texture: texture(&ir.normal_texture),
            normal_scale: ir.normal_scale,
            emissive: ir.emissive,
            emissive_texture: texture(&ir.emissive_texture),
            alpha_mode: match ir.alpha_mode {
                mer_asset_pipeline::ir::AlphaMode::Mask(cutoff) => PbrAlphaMode::Mask(cutoff),
                _ => PbrAlphaMode::Opaque,
            },
            double_sided: ir.double_sided,
        };
        let added = data
            .to_instance()
            .map_err(|e| e.to_string())
            .and_then(|instance| {
                let mut rt = runtime.lock().map_err(|_| "materials lock".to_string())?;
                rt.add_instance(self.renderer.scene_mut(), instance)
                    .map_err(|e| e.to_string())
            });
        match added {
            Ok(id) => id,
            Err(error) => {
                self.problems.push(format!("{path}: {error}"));
                self.material(fallback)
            }
        }
    }

    /// Brings the GPU scene and lights up to date with `doc`.
    pub fn sync(&mut self, doc: &WorldDocument, options: &ViewportOptions) {
        let key = (doc.generation(), options.clone());
        if self.synced.as_ref() == Some(&key) {
            return;
        }
        let present: BTreeSet<u64> = doc
            .actors()
            .filter(|a| a.component(STATIC_MESH).is_some())
            .map(|a| a.guid)
            .collect();
        let gone: Vec<u64> = self
            .actors
            .keys()
            .filter(|g| !present.contains(g))
            .copied()
            .collect();
        for guid in gone {
            if let Some(actor) = self.actors.remove(&guid) {
                for instance in actor.instances {
                    self.renderer.scene_mut().despawn(instance);
                }
            }
        }
        for guid in present {
            let Some(actor) = doc.actor(guid) else {
                continue;
            };
            let mesh_value = actor.component(STATIC_MESH);
            let tint_value = actor.component(MATERIAL_TINT);
            let dimmed = options.dimmed.contains(&guid);
            let look = format!("{mesh_value:?}|{tint_value:?}|{dimmed}");
            let world = doc.world_xform(guid);
            let hidden = options.hidden.contains(&guid);
            if self.actors.get(&guid).is_none_or(|a| a.look != look) {
                if let Some(old) = self.actors.remove(&guid) {
                    for instance in old.instances {
                        self.renderer.scene_mut().despawn(instance);
                    }
                }
                let Some(mesh) = mesh_value.and_then(StaticMesh::from_value) else {
                    continue;
                };
                let tint = tint_value.and_then(MaterialTint::from_value);
                let made = self.spawn_actor(&mesh, tint.as_ref(), dimmed);
                self.actors.insert(
                    guid,
                    ActorGpu {
                        look,
                        instances: made.0,
                        mesh_scale: made.1,
                        edges: made.2,
                    },
                );
            }
            if let Some(gpu) = self.actors.get(&guid) {
                let scale = world.scale.scale_by(Vec3d::from_array(gpu.mesh_scale));
                let flags = if hidden {
                    FLAG_HIDDEN
                } else {
                    FLAG_CAST_SHADOW
                };
                let instances = gpu.instances.clone();
                let scene = self.renderer.scene_mut();
                for instance in instances {
                    let _ = scene.teleport(
                        instance,
                        world.position.to_world(),
                        world.rotation.to_f32(),
                        scale.to_f32(),
                    );
                    let _ = scene.set_flags(instance, flags);
                }
            }
        }
        let mut owners = HashMap::new();
        for (guid, gpu) in &self.actors {
            for instance in &gpu.instances {
                if let Some(slot) = self.renderer.scene().slot(*instance) {
                    owners.insert(slot, *guid);
                }
            }
        }
        self.owners = Arc::new(owners);
        self.sync_lights(doc, options);
        self.synced = Some(key);
    }

    fn spawn_actor(
        &mut self,
        mesh: &StaticMesh,
        tint: Option<&MaterialTint>,
        dimmed: bool,
    ) -> (Vec<InstanceId>, [f64; 3], Edges) {
        let dim = |mut p: MaterialParams| {
            if dimmed {
                for c in &mut p.base_color[..3] {
                    *c *= 0.2;
                }
                p.emissive = [0.0; 3];
            }
            p
        };
        let tinted = tint.map(|t| MaterialParams {
            base_color: [t.color[0] as f32, t.color[1] as f32, t.color[2] as f32, 1.0],
            emissive: t.emissive.map(|v| v as f32),
            roughness: t.roughness as f32,
            metallic: t.metallic as f32,
        });
        let mut parts: Vec<(GeometryId, MaterialId)> = Vec::new();
        let (scale, edges) = if mesh.shape == MeshShape::Asset {
            match self.file(&mesh.asset) {
                Ok(file) => {
                    for (geometry, material) in &file.parts {
                        let material = match tinted {
                            Some(p) => self.material(dim(p)),
                            None if dimmed => self.material(dim(MaterialParams::default())),
                            None => *material,
                        };
                        parts.push((*geometry, material));
                    }
                    ([1.0; 3], file.edges.clone())
                }
                Err(_) => {
                    // A missing file draws as a box, so it can still be found and fixed.
                    match self.primitive(MeshShape::Box, [1.0; 3]) {
                        Some((geometry, edges)) => {
                            let m = self.material(dim(MaterialParams {
                                base_color: [0.9, 0.2, 0.6, 1.0],
                                ..MaterialParams::default()
                            }));
                            parts.push((geometry, m));
                            ([1.0; 3], edges)
                        }
                        None => ([1.0; 3], Arc::new(Vec::new())),
                    }
                }
            }
        } else {
            match self.primitive(mesh.shape, mesh.size) {
                Some((geometry, edges)) => {
                    let m = self.material(dim(tinted.unwrap_or_default()));
                    parts.push((geometry, m));
                    (meshes::primitive_scale(mesh.shape, mesh.size), edges)
                }
                None => ([1.0; 3], Arc::new(Vec::new())),
            }
        };
        let mut instances = Vec::new();
        for (geometry, material) in parts {
            let mut desc = InstanceDesc::new(geometry, mer_math::WorldPos::ORIGIN);
            desc.material = material;
            desc.flags = FLAG_CAST_SHADOW;
            match self.renderer.scene_mut().spawn(desc) {
                Ok(id) => instances.push(id),
                Err(error) => self.problems.push(format!("cannot draw more: {error}")),
            }
        }
        (instances, scale, edges)
    }

    fn sync_lights(&mut self, doc: &WorldDocument, options: &ViewportOptions) {
        let Some(lighting) = &self.lighting else {
            return;
        };
        lighting.clear_lights();
        let mut lit = LitBy::default();
        let mut level_sun: Option<(Vec3d, f64, [f64; 3])> = None;
        let mut brightest_lamp: f64 = 0.0;
        for (key, actor) in doc.actors().enumerate() {
            if options.hidden.contains(&actor.guid) {
                continue;
            }
            let Some(light) = actor.component(LIGHT).and_then(Light::from_value) else {
                continue;
            };
            let world = doc.world_xform(actor.guid);
            let color = light.color.map(|c| c.max(0.0) as f32);
            match light.kind {
                LightKind::Directional => {
                    if level_sun.is_none() {
                        level_sun = Some((
                            light_direction(&world),
                            light.intensity.max(0.0),
                            light.color,
                        ));
                    }
                }
                LightKind::Point | LightKind::Spot => {
                    let mut desc = if light.kind == LightKind::Spot {
                        let outer = (light.cone_deg.clamp(1.0, 170.0).to_radians() * 0.5) as f32;
                        LightDesc::spot(
                            world.position.to_world(),
                            light_direction(&world).to_f32(),
                            0.0,
                            light.range as f32,
                            outer * 0.8,
                            outer,
                        )
                    } else {
                        LightDesc::point(world.position.to_world(), 0.0, light.range as f32)
                    };
                    desc.intensity = light.intensity.max(0.0) as f32;
                    desc.color = color;
                    desc.casts_shadows = light.shadows;
                    lighting.set_light(key as u64 + 1, desc);
                    lit.lamps += 1;
                    brightest_lamp = brightest_lamp.max(light.intensity);
                }
            }
        }
        let (mut sun_dir, mut sun_lux, sun_color) = match level_sun {
            Some(sun) => sun,
            None => {
                lit.default_sun = true;
                (
                    Vec3d::new(-0.4, -0.8, -0.45).normalize_or_zero(),
                    DEFAULT_SUN_LUX,
                    [1.0, 0.98, 0.95],
                )
            }
        };
        let day_lux = sun_lux;
        if let Some(hour) = options.preview.hour {
            let (dir, lux) = sun_at(hour, sun_lux);
            sun_dir = dir;
            sun_lux = lux;
        }
        if options.preview.night {
            sun_lux = 0.0;
        }
        if sun_lux > 0.0 {
            lighting.set_light(
                0,
                LightDesc::directional(sun_dir.to_f32(), sun_lux as f32)
                    .with_shadows(true)
                    .with_color_linear(sun_color),
            );
            lit.sun = Some((sun_dir, sun_lux));
        }
        // The sky: a share of daylight by day, a faint blue at night.
        let daylight = if options.preview.night {
            0.0
        } else {
            match options.preview.hour {
                Some(hour) => sun_at(hour, day_lux).1.max(day_lux * 0.02),
                None => day_lux,
            }
        };
        let (upper, lower) = if daylight > 0.0 {
            (
                [0.075 * daylight, 0.09 * daylight, 0.12 * daylight],
                [0.02 * daylight, 0.019 * daylight, 0.0175 * daylight],
            )
        } else {
            ([0.3, 0.4, 0.8], [0.05, 0.05, 0.08])
        };
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: upper.map(|v| v as f32),
            lower_hemisphere_color: lower.map(|v| v as f32),
        });
        // Exposure: a mid-grey surface facing the main light reads as mid-grey.
        let sky_lux = std::f64::consts::PI * (upper[0] + upper[1] + upper[2]) / 3.0;
        let reference_lux = if sun_lux > 0.0 {
            sun_lux * 0.7 + sky_lux
        } else {
            (brightest_lamp / 9.0).max(sky_lux).max(1.0)
        };
        let luminance = 0.5 / std::f64::consts::PI * reference_lux;
        lit.exposure = 0.45 / luminance.max(1e-4);
        let exposure = lit.exposure;
        self.renderer.apply_settings(&|key: &str| {
            (key == "r.post.exposure").then_some(SettingValue::Float(exposure))
        });
        // A big jump in exposure (night, or the sun going down) leaves the last frames' history
        // wrong by that factor: drop it, as at a camera cut, rather than blend it in.
        let before = self.lit.exposure;
        if before > 0.0 && (exposure / before).max(before / exposure) > 1.5 {
            self.renderer.reset_history();
        }
        self.lit = lit;
    }

    /// Renders `camera`'s view at `width` × `height` and reads it back. Call
    /// [`LevelViewport::sync`] first.
    pub fn render(
        &mut self,
        camera: &Camera,
        width: u32,
        height: u32,
        mode: ViewMode,
    ) -> Result<Frame, WorldEditorError> {
        let gpu = |e: &dyn std::fmt::Display| WorldEditorError::Gpu(e.to_string());
        let (width, height) = (width.clamp(16, 4096), height.clamp(16, 4096));
        self.renderer.set_debug_view(match mode {
            ViewMode::Lit => DebugView::None,
            _ => DebugView::Albedo,
        });
        let view = camera.view(VIEW, width, height);
        self.renderer
            .render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: self.frames as f32 / 60.0,
            })
            .map_err(|e| gpu(&e))?;
        self.frames += 1;
        let data = self.renderer.capture(VIEW).map_err(|e| gpu(&e))?;
        let mut frame = Frame {
            width: data.width,
            height: data.height,
            rgba: data.bytes,
            owners: self.owners.clone(),
            ..Frame::default()
        };
        if let Some(lighting) = &self.lighting {
            let device = self.renderer.device();
            if let Some(ids) = lighting
                .read_capture(device, VIEW, GBUFFER_IDS)
                .ok()
                .and_then(|t| t.to_u32())
            {
                if ids.len() == (frame.width * frame.height) as usize {
                    frame.ids = ids;
                }
            }
            if let Some(depth) = lighting
                .read_capture(device, VIEW, LINEAR_DEPTH)
                .ok()
                .and_then(|t| t.to_f32())
            {
                if depth.len() == (frame.width * frame.height) as usize {
                    frame.depth = depth.iter().map(|d| d[0]).collect();
                }
            }
        }
        Ok(frame)
    }
}

trait LinearColor {
    fn with_color_linear(self, color: [f64; 3]) -> Self;
}

impl LinearColor for LightDesc {
    fn with_color_linear(mut self, color: [f64; 3]) -> Self {
        self.color = color.map(|c| c.max(0.0) as f32);
        self
    }
}
