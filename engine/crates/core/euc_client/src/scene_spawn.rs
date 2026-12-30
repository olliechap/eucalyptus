//! [`Client::spawn_scene`]: a scene file's static meshes spawned with their own materials, one
//! instance per mesh part (KERN-30).
//!
//! A cooked scene's static mesh that the cook gave a distance field and surface cards
//! (`sdf/<mesh>` and `cards/<mesh>`, LGT-30) is also a GI mesh of the lighting feature, placed
//! with each node that draws it (LGT-50). Its `gpu` names the whole mesh, uploaded once more
//! for the capture, and the material of each part, so its cards are captured through the
//! materials' graphs on the GPU; a mesh with a part that has no material of its own keeps the
//! CPU capture of its parts' flat colours. A content folder is not cooked, so its scenes have
//! no GI meshes.
//!
//! A release package's large textures load at their mip tail and stream their finer mips by
//! distance from the camera over the nodes that draw them (IO-27, [`crate::texture_stream`]).
//!
//! A spawned scene keeps its file's node hierarchy and clips, so its parts move on their own:
//! [`SceneInstance::pose`] plays a clip and [`SceneInstance::set_node`] moves one part (KERN-54).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_asset_pipeline::ir::{
    AlphaMode, MaterialIr, MeshIr, Pixels, SceneIr, TextureIr, TextureRef, TextureSource,
    TextureUsage, Transform as IrTransform,
};
use euc_char_render::{MorphTarget, MorphTargets};
use euc_lighting::{
    capture_cards_flat, CardMaterial, GiInstance, GiMeshDesc, GiMeshGpu, GiMeshId, GiMeshPart,
    LightingHandle, MeshCards, MeshSdf,
};
use euc_materials::{PbrAlphaMode, PbrMaterialData, TextureOptions};
use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, MaterialId, MeshData, RenderError,
    FLAG_CAST_SHADOW, FLAG_NEAR_FADE, FLAG_SIGHT_FADE, FLAG_USER_ALL,
};

use crate::scene_rig::{RigPose, SceneRig};
use crate::texture_stream::{Sphere, StreamHold};
use crate::Client;
use euc_asset_db::AssetId;

/// Where and how [`Client::spawn_scene`] places a scene.
#[derive(Clone, Copy, Debug)]
pub struct SceneOptions<'a> {
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    /// Materials to draw in place of the scene's own, by the scene material's name: a game
    /// recolouring a prop's paint or swapping its glass.
    pub overrides: &'a [(&'a str, MaterialId)],
    pub cast_shadows: bool,
    /// [`euc_renderer::FLAG_NEAR_FADE`] and [`euc_renderer::FLAG_SIGHT_FADE`], or 0: how every
    /// node fades near the camera or in its way ([`crate::Camera::fade`]). Other bits are
    /// ignored.
    pub fade_flags: u32,
    /// The game's own flags for every node ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0.
    /// Other bits are ignored.
    pub user_flags: u32,
}

impl SceneOptions<'_> {
    /// Unrotated and unscaled at `position`, casting shadows, with the scene's own materials.
    pub fn at(position: WorldPos) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            overrides: &[],
            cast_shadows: true,
            fade_flags: 0,
            user_flags: 0,
        }
    }
}

/// One mesh part ready to spawn: its geometry, its material and that material's name.
#[derive(Clone, Debug)]
struct LoadedPart {
    geometry: GeometryId,
    material: MaterialId,
    material_name: String,
}

/// A node that draws a static mesh, placed in the scene's space.
#[derive(Clone, Debug)]
struct LoadedNode {
    name: String,
    /// Its index among the scene file's nodes.
    index: usize,
    mesh: usize,
    local: Transform,
}

/// The sub-asset kinds a cooked static mesh's distance field and surface cards are written
/// under, `<kind>/<mesh name>`: `euc_lighting_bake`'s `SDF_KIND` and `CARDS_KIND` (LGT-30), a
/// tool crate a client does not link. A test checks they agree.
pub const GI_SDF_KIND: &str = "sdf";
pub const GI_CARDS_KIND: &str = "cards";

/// GI instance keys `spawn_scene` takes, from the top of the key space so they stay clear of a
/// game's own small keys.
static NEXT_GI_KEY: AtomicU64 = AtomicU64::new(1 << 62);

/// A scene's meshes and materials, uploaded once per path and shared by its instances.
#[derive(Debug, Default)]
pub(crate) struct LoadedScene {
    /// Per scene mesh, its parts; `None` for a skinned mesh, which is not spawned.
    meshes: Vec<Option<Vec<LoadedPart>>>,
    /// Per scene mesh, its GI mesh when the cook gave it a field and cards (LGT-50).
    gi: Vec<Option<GiMeshId>>,
    nodes: Vec<LoadedNode>,
    /// What was left out, and why.
    skipped: Vec<String>,
    /// Per scene mesh, the textures its materials sample that stream (IO-27), and its
    /// bounding sphere in its own space.
    streams: Vec<(Vec<AssetId>, Vec3, f32)>,
    /// Every node's place in the hierarchy, and the clips that move them (KERN-54).
    rig: Arc<SceneRig>,
}

/// A spawned scene: every instance of every node, which move and go together.
#[derive(Clone, Debug)]
pub struct SceneInstance {
    pub path: String,
    pub nodes: Vec<SceneNode>,
    /// Meshes and textures left out (skinned meshes are characters' job:
    /// `Characters::spawn_parts`), and why.
    pub skipped: Vec<String>,
    root: (WorldPos, Quat, Vec3),
    /// The lighting feature its nodes' GI instances live in, when any node has one.
    gi: Option<GiHandle>,
    /// Its hold on the textures it streams, when any node draws one (IO-27).
    stream: Option<StreamHold>,
    rig: Arc<SceneRig>,
    pose: RigPose,
}

/// The lighting feature a scene's GI instances live in.
#[derive(Clone)]
struct GiHandle(LightingHandle);

impl std::fmt::Debug for GiHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GiHandle")
    }
}

/// A node of a spawned scene: its name and the instance of each of its mesh's parts.
#[derive(Clone, Debug)]
pub struct SceneNode {
    pub name: String,
    pub instances: Vec<InstanceId>,
    /// Its GI instance's key and mesh, when its mesh is a GI mesh (LGT-50).
    pub gi: Option<(u64, GiMeshId)>,
    /// Its index among the scene file's nodes.
    index: usize,
    /// Its place in the scene's space: as the file has it, and now.
    rest: Transform,
    local: Transform,
    /// The textures its mesh streams, with the mesh's bounding sphere in its own space.
    streams: (Vec<AssetId>, Vec3, f32),
}

impl SceneInstance {
    /// Every instance, node by node.
    pub fn instances(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.nodes.iter().flat_map(|n| n.instances.iter().copied())
    }

    /// Moves the whole scene: each node keeps its place in it. A node's parts share one
    /// transform (REND-38), so each node is one move.
    pub fn set_transform(
        &mut self,
        scene: &mut GpuScene,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        self.place_nodes(scene, (position, rotation, scale), GpuScene::set_transform)
    }

    /// Moves the whole scene with no motion, as [`GpuScene::teleport`] does: a respawn or a
    /// snap, which motion vectors do not smear.
    pub fn teleport(
        &mut self,
        scene: &mut GpuScene,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        self.place_nodes(scene, (position, rotation, scale), GpuScene::teleport)
    }

    fn place_nodes(
        &mut self,
        scene: &mut GpuScene,
        root: (WorldPos, Quat, Vec3),
        mut apply: impl FnMut(
            &mut GpuScene,
            InstanceId,
            WorldPos,
            Quat,
            Vec3,
        ) -> Result<(), RenderError>,
    ) -> Result<(), RenderError> {
        self.root = root;
        self.hold_streams();
        for node in &self.nodes {
            let (p, r, s) = place(self.root, node.local);
            if let Some(&id) = node.instances.first() {
                apply(scene, id, p, r, s)?;
            }
            self.place_gi(node);
        }
        Ok(())
    }

    /// Moves a node's GI instance, if it has one, to where the node is now.
    fn place_gi(&self, node: &SceneNode) {
        if let (Some(GiHandle(lighting)), Some((key, mesh))) = (&self.gi, node.gi) {
            let (p, r, s) = place(self.root, node.local);
            match gi_instance(mesh, p, r, s) {
                // A key the surface cache refuses (a scale it cannot trace) goes.
                Some(instance) if lighting.set_gi_instance(key, instance).is_ok() => {}
                _ => lighting.remove_gi_instance(key),
            }
        }
    }

    /// The clips that move this scene's own nodes, each with its length in seconds: a door's
    /// `open`, a lever's `pull`.
    pub fn clips(&self) -> impl Iterator<Item = (&str, f32)> + '_ {
        self.rig.clips()
    }

    /// Poses the scene's own nodes from its clip `clip` at `time_s` (KERN-54). Call it every
    /// frame the clip plays, with a time the game keeps: a time past either end holds that end,
    /// `time_s.rem_euclid(length)` loops, and a falling time plays backwards.
    ///
    /// Only the nodes the clip has tracks for are set, and the nodes below them follow, so
    /// clips that move different parts play together. A part stays where its last clip left it
    /// until another moves it or [`Self::reset_pose`] puts it back. Motion vectors, shadows, GI and
    /// streamed textures follow. [`Self::teleport`] after it makes the change with no motion.
    pub fn pose(&mut self, scene: &mut GpuScene, clip: &str, time_s: f32) -> Result<(), String> {
        self.rig
            .sample(&mut self.pose, clip, time_s)
            .map_err(|e| format!("{}: {e}", self.path))?;
        self.move_nodes(scene)
    }

    /// Moves one node by name, and the nodes below it: `local` is its transform in its parent's
    /// space, as the file's nodes and clips have it. Start from [`Self::node_local`] to turn a
    /// wheel or slide a drawer from code. The first node takes a name the file uses twice.
    pub fn set_node(
        &mut self,
        scene: &mut GpuScene,
        name: &str,
        local: Transform,
    ) -> Result<(), String> {
        let node = self.find(name)?;
        let Transform {
            translation: t,
            rotation: q,
            scale: s,
        } = local;
        let values = [t.x, t.y, t.z, q.x, q.y, q.z, q.w, s.x, s.y, s.z];
        if values.iter().any(|v| !v.is_finite()) {
            return Err(format!(
                "{}: node {name}: {local:?} is not finite",
                self.path
            ));
        }
        self.rig.set(&mut self.pose, node, local);
        self.move_nodes(scene)
    }

    /// Puts every node back where the file has it.
    pub fn reset_pose(&mut self, scene: &mut GpuScene) -> Result<(), String> {
        self.pose = RigPose::default();
        self.move_nodes(scene)
    }

    /// A node's transform in its parent's space, as it is posed now. Any node of the file has
    /// one, with or without a mesh.
    pub fn node_local(&self, name: &str) -> Result<Transform, String> {
        Ok(self.rig.local(&self.pose, self.find(name)?))
    }

    /// Where a node is in the world, as it is posed now: an empty node marks where to hold a
    /// tool, start an effect or seat a passenger. Any node of the file has a place, with or
    /// without a mesh.
    pub fn node_place(&self, name: &str) -> Result<(WorldPos, Quat, Vec3), String> {
        let node = self.find(name)?;
        Ok(place(self.root, self.rig.place(&self.pose, node)))
    }

    fn find(&self, name: &str) -> Result<usize, String> {
        let found = self.rig.find(name);
        found.map_err(|e| format!("{}: {e}", self.path))
    }

    /// Places the nodes the pose has moved since they were last placed.
    fn move_nodes(&mut self, scene: &mut GpuScene) -> Result<(), String> {
        let mut streams = false;
        for i in 0..self.nodes.len() {
            let node = &mut self.nodes[i];
            let local = self.pose.place(node.index).unwrap_or(node.rest);
            if local == node.local {
                continue;
            }
            node.local = local;
            streams |= !node.streams.0.is_empty();
            let node = &self.nodes[i];
            let (p, r, s) = place(self.root, node.local);
            if let Some(&id) = node.instances.first() {
                scene
                    .set_transform(id, p, r, s)
                    .map_err(|e| format!("{}: node {}: {e}", self.path, node.name))?;
            }
            self.place_gi(node);
        }
        if streams {
            self.hold_streams();
        }
        Ok(())
    }

    /// Registers each streamed texture's sphere over the nodes that draw it, where they are now.
    fn hold_streams(&self) {
        let Some(hold) = &self.stream else {
            return;
        };
        let mut spheres = Vec::new();
        for node in &self.nodes {
            let (ids, center, radius) = &node.streams;
            if ids.is_empty() {
                continue;
            }
            let sphere = world_sphere(place(self.root, node.local), *center, *radius);
            spheres.extend(ids.iter().map(|id| (*id, sphere)));
        }
        hold.set(spheres);
    }

    /// Removes every instance. The scene's meshes and materials stay loaded for the next spawn;
    /// the textures it streamed go back to their tails once nothing else draws them.
    pub fn despawn(self, scene: &mut GpuScene) {
        if let Some(hold) = &self.stream {
            hold.release();
        }
        for id in self.instances() {
            scene.despawn(id);
        }
        if let Some(GiHandle(lighting)) = &self.gi {
            for (key, _) in self.nodes.iter().filter_map(|n| n.gi) {
                lighting.remove_gi_instance(key);
            }
        }
    }
}

/// A GI instance of `mesh` at a node's place. The surface cache traces uniform scales only,
/// so a node scaled unevenly has none.
fn gi_instance(
    mesh: GiMeshId,
    position: WorldPos,
    rotation: Quat,
    scale: Vec3,
) -> Option<GiInstance> {
    let uniform = (scale.x - scale.y).abs() <= 1e-4 * scale.x.abs().max(1.0)
        && (scale.x - scale.z).abs() <= 1e-4 * scale.x.abs().max(1.0);
    (uniform && scale.x > 0.0).then_some(GiInstance {
        mesh,
        position,
        rotation,
        scale: scale.x,
    })
}

/// A mesh's bounding sphere, `center` and `radius` in its own space, placed in the world.
fn world_sphere(placed: (WorldPos, Quat, Vec3), center: Vec3, radius: f32) -> Sphere {
    let (position, rotation, scale) = placed;
    let c = position.offset(rotation.rotate(Vec3::new(
        center.x * scale.x,
        center.y * scale.y,
        center.z * scale.z,
    )));
    let grow = scale.x.abs().max(scale.y.abs()).max(scale.z.abs());
    Sphere {
        center: [c.0.x, c.0.y, c.0.z],
        radius: radius * grow,
    }
}

/// A mesh's bounding sphere in its own space: its box's centre and half diagonal.
fn mesh_sphere(mesh: &MeshIr) -> (Vec3, f32) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in &mesh.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if mesh.positions.is_empty() {
        return (Vec3::ZERO, 0.0);
    }
    let center = Vec3::new(
        (lo[0] + hi[0]) / 2.0,
        (lo[1] + hi[1]) / 2.0,
        (lo[2] + hi[2]) / 2.0,
    );
    let half = Vec3::new(hi[0] - center.x, hi[1] - center.y, hi[2] - center.z);
    (center, half.length())
}

/// The textures a material samples, by scene texture index.
fn material_textures(material: &MaterialIr) -> impl Iterator<Item = usize> + '_ {
    [
        material.base_color_texture,
        material.metallic_roughness_texture,
        material.normal_texture,
        material.occlusion_texture,
        material.emissive_texture,
    ]
    .into_iter()
    .flatten()
    .map(|t: TextureRef| t.texture as usize)
}

/// A node's world place under the scene's root.
fn place(root: (WorldPos, Quat, Vec3), local: Transform) -> (WorldPos, Quat, Vec3) {
    let (position, rotation, scale) = root;
    let scaled = Vec3::new(
        local.translation.x * scale.x,
        local.translation.y * scale.y,
        local.translation.z * scale.z,
    );
    (
        position.offset(rotation.rotate(scaled)),
        rotation * local.rotation,
        Vec3::new(
            local.scale.x * scale.x,
            local.scale.y * scale.y,
            local.scale.z * scale.z,
        ),
    )
}

/// A scene mesh as renderer mesh data: its streams, and its submeshes as parts.
pub fn mesh_data_from_ir(mesh: &MeshIr) -> MeshData {
    let skinned = !mesh.joints.is_empty();
    MeshData {
        positions: mesh.positions.clone(),
        normals: mesh.normals.clone(),
        uvs: mesh.uv0.clone(),
        uv1: mesh.uv1.clone(),
        tangents: mesh.tangents.clone(),
        indices: mesh.indices.clone(),
        joints: mesh.joints.clone(),
        weights: mesh.weights.clone(),
        colors: if skinned {
            Vec::new()
        } else {
            mesh.colors.clone()
        },
        submeshes: mesh
            .submeshes
            .iter()
            .map(|s| s.first_index..s.first_index + s.index_count)
            .collect(),
    }
}

/// A scene mesh's morph targets (blend shapes) as the renderer's, in the same order, for
/// `Characters::set_mesh_morphs` on the character mesh made from the same [`MeshIr`]
/// ([`mesh_data_from_ir`]). Empty for a mesh without any, which `set_mesh_morphs` takes too. An
/// animation's weight track (`AnimClip::sample_morph_weights`) is in this order as well;
/// [`MorphTargets::index_of`] finds a target by name.
pub fn morph_targets_from_ir(mesh: &MeshIr) -> MorphTargets {
    MorphTargets {
        targets: mesh
            .morph_targets
            .iter()
            .map(|t| MorphTarget {
                name: t.name.clone(),
                positions: t.deltas.clone(),
                normals: t.normal_deltas.clone(),
            })
            .collect(),
    }
}

/// A scene material as the standard PBR material, its textures named `name(texture index)`.
pub fn pbr_from_ir(material: &MaterialIr, name: impl Fn(u32) -> String) -> PbrMaterialData {
    let texture = |t: &Option<TextureRef>| t.map(|t| name(t.texture));
    PbrMaterialData {
        name: material.name.clone(),
        base_color: material.base_color,
        base_color_texture: texture(&material.base_color_texture),
        metallic: material.metallic,
        roughness: material.roughness,
        metallic_roughness_texture: texture(&material.metallic_roughness_texture),
        normal_texture: texture(&material.normal_texture),
        normal_scale: material.normal_scale,
        emissive: material.emissive,
        emissive_texture: texture(&material.emissive_texture),
        occlusion_texture: texture(&material.occlusion_texture),
        occlusion_strength: material.occlusion_strength,
        occlusion_uv_set: material.occlusion_texture.map_or(0, |t| t.uv_set),
        alpha_mode: match material.alpha_mode {
            AlphaMode::Opaque => PbrAlphaMode::Opaque,
            AlphaMode::Mask(cutoff) => PbrAlphaMode::Mask(cutoff),
            AlphaMode::Blend => PbrAlphaMode::Blend,
        },
        double_sided: material.double_sided,
        keep_normal: false,
        light_through: 0.0,
        fog: 1.0,
        weather: Default::default(),
    }
}

/// The material runtime's name for scene material `index`: `{path}/{name}`, so scenes that
/// share a material name (`Material`, `Default`) load side by side, or `{path}#{index}` for an
/// unnamed material or a name the file uses twice. The second form never starts `{path}/`, so it
/// cannot meet a named material of the same file (one named `material1`, say).
fn scene_material_name(path: &str, index: usize, name: &str, taken: &[String]) -> String {
    let named = format!("{path}/{name}");
    if name.is_empty() || taken.contains(&named) {
        format!("{path}#{index}")
    } else {
        named
    }
}

/// 8-bit RGBA of a texture; float texels are clamped to 0..1.
fn rgba8(texture: &TextureIr) -> Vec<u8> {
    match &texture.pixels {
        Pixels::Rgba8(p) => p.clone(),
        Pixels::RgbaF32(p) => p
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
            .collect(),
    }
}

impl Client {
    /// Spawns a scene file's static meshes (glTF, GLB, OBJ or FBX, or its cook) at `options`'
    /// place: one instance per mesh part, each drawn with its own material from the scene
    /// (textures uploaded with mips, alpha-cut ones keeping their coverage), or the override
    /// named for it. The meshes, textures and materials load once per path; later spawns reuse
    /// them. Skinned meshes are left out and listed in [`SceneInstance::skipped`]. Needs the
    /// world features.
    pub fn spawn_scene(
        &mut self,
        path: &str,
        options: &SceneOptions<'_>,
    ) -> Result<SceneInstance, String> {
        let loaded = match self.scenes.get(path) {
            Some(loaded) => loaded.clone(),
            None => {
                let loaded = Arc::new(self.load_scene(path)?);
                self.scenes.insert(path.to_string(), loaded.clone());
                loaded
            }
        };
        let overrides: HashMap<&str, MaterialId> = options.overrides.iter().copied().collect();
        let root = (options.position, options.rotation, options.scale);
        let mut flags = (options.fade_flags & (FLAG_NEAR_FADE | FLAG_SIGHT_FADE))
            | (options.user_flags & FLAG_USER_ALL);
        if options.cast_shadows {
            flags |= FLAG_CAST_SHADOW;
        }
        let lighting = loaded
            .gi
            .iter()
            .any(Option::is_some)
            .then(|| self.features.world().map(|w| w.lighting.clone()))
            .transpose()?;
        let mut out = SceneInstance {
            path: path.to_string(),
            nodes: Vec::new(),
            skipped: loaded.skipped.clone(),
            root,
            gi: lighting.clone().map(GiHandle),
            stream: loaded
                .streams
                .iter()
                .any(|(ids, _, _)| !ids.is_empty())
                .then(|| self.texture_streaming.hold()),
            rig: loaded.rig.clone(),
            pose: RigPose::default(),
        };
        let scene = self.renderer.scene_mut();
        for node in &loaded.nodes {
            let Some(Some(parts)) = loaded.meshes.get(node.mesh) else {
                continue;
            };
            if parts.is_empty() {
                continue;
            }
            let (position, rotation, scale) = place(root, node.local);
            let parts: Vec<(GeometryId, MaterialId)> = parts
                .iter()
                .map(|p| {
                    let material = overrides
                        .get(p.material_name.as_str())
                        .copied()
                        .unwrap_or(p.material);
                    (p.geometry, material)
                })
                .collect();
            let mut desc = InstanceDesc::new(parts[0].0, position);
            desc.rotation = rotation;
            desc.scale = scale;
            desc.flags = flags;
            match scene.spawn_parts(desc, &parts) {
                Ok(instances) => {
                    let gi = match (&lighting, loaded.gi.get(node.mesh).copied().flatten()) {
                        (Some(lighting), Some(mesh)) => {
                            let key = NEXT_GI_KEY.fetch_add(1, Ordering::Relaxed);
                            gi_instance(mesh, position, rotation, scale)
                                .filter(|i| lighting.set_gi_instance(key, *i).is_ok())
                                .map(|_| (key, mesh))
                        }
                        _ => None,
                    };
                    out.nodes.push(SceneNode {
                        name: node.name.clone(),
                        instances,
                        gi,
                        index: node.index,
                        rest: node.local,
                        local: node.local,
                        streams: loaded.streams.get(node.mesh).cloned().unwrap_or_default(),
                    })
                }
                Err(e) => {
                    out.despawn(scene);
                    return Err(format!("{path}: node {}: {e}", node.name));
                }
            }
        }
        out.hold_streams();
        Ok(out)
    }

    /// Imports `path` and uploads its static meshes, textures and materials.
    fn load_scene(&mut self, path: &str) -> Result<LoadedScene, String> {
        let world = self.features.world()?.clone();
        // Split textures come as their mip tails, and stream (IO-27).
        let streamed = self
            .content
            .streamed_scene(path)
            .map_err(|e| format!("{path}: {e}"))?;
        let ir: SceneIr = streamed.scene;
        let mut loaded = LoadedScene::default();
        let texture_name = |i: u32| format!("{path}/texture{i}");
        // How each texture is filtered into mips: by its use, and alpha-cut base colours by
        // their material's cutoff.
        let mut texture_options: HashMap<u32, TextureOptions> = HashMap::new();
        for material in &ir.materials {
            if let (Some(t), AlphaMode::Mask(cutoff)) =
                (material.base_color_texture, material.alpha_mode)
            {
                texture_options.insert(t.texture, TextureOptions::masked(cutoff));
            }
            if let Some(t) = material.normal_texture {
                texture_options.insert(t.texture, TextureOptions::normal_map());
            }
        }
        let mut runtime = world
            .materials
            .lock()
            .map_err(|_| "material runtime lock poisoned".to_string())?;
        let mut stream_ids: Vec<Option<AssetId>> = vec![None; ir.textures.len()];
        let mut records = streamed.textures.into_iter();
        for (i, texture) in ir.textures.iter().enumerate() {
            let record = records.next().flatten();
            // An external image streams on its own path; read whole when it is one level.
            let image = match &texture.source {
                TextureSource::Embedded(image) => {
                    Ok((image.width, image.height, rgba8(image), record))
                }
                TextureSource::External(file) => self
                    .content
                    .streamed_texture(file)
                    .map_err(|e| e.to_string())
                    .and_then(|t| {
                        let rgba = t.tail.level_rgba8(0).map_err(|e| e.to_string())?;
                        Ok((t.tail.width, t.tail.height, rgba, Some(t)))
                    }),
            };
            let (width, height, rgba, record) = match image {
                Ok(image) => image,
                Err(e) => {
                    loaded
                        .skipped
                        .push(format!("texture {}: {e}", texture.name));
                    continue;
                }
            };
            let srgb = matches!(texture.usage, TextureUsage::Color | TextureUsage::Pixel);
            let options = texture_options
                .get(&(i as u32))
                .copied()
                .unwrap_or_default();
            match runtime.upload_texture_with(
                texture_name(i as u32),
                width,
                height,
                &rgba,
                srgb,
                options,
            ) {
                Ok(_) => {
                    stream_ids[i] = record.and_then(|record| {
                        self.texture_streaming.insert(
                            (path.to_string(), i),
                            texture_name(i as u32),
                            srgb,
                            options,
                            record,
                        )
                    });
                }
                Err(e) => loaded
                    .skipped
                    .push(format!("texture {}: {e}", texture.name)),
            }
        }
        // Everything the load adds, taken back out if a later step fails, so a retry starts
        // clean. Textures are named by path and replaced by the next upload of the same name.
        let mut added_materials: Vec<String> = Vec::new();
        let mut added_geometry: Vec<GeometryId> = Vec::new();
        let device = self.renderer.device().clone();
        let scene = self.renderer.scene_mut();
        let outcome: Result<(), String> = 'load: {
            let mut materials = Vec::with_capacity(ir.materials.len());
            for (i, material) in ir.materials.iter().enumerate() {
                let mut data = pbr_from_ir(material, texture_name);
                data.name = scene_material_name(path, i, &material.name, &added_materials);
                let instance = match data.to_instance() {
                    Ok(instance) => instance,
                    Err(e) => break 'load Err(format!("{path}: material {}: {e}", material.name)),
                };
                match runtime.add_instance(scene, instance) {
                    Ok(id) => {
                        added_materials.push(data.name.clone());
                        materials.push((id, material.name.clone()));
                    }
                    Err(e) => break 'load Err(format!("{path}: material {}: {e}", material.name)),
                }
            }
            let fallback = (MaterialId::DEFAULT, String::new());
            for mesh in &ir.meshes {
                if !mesh.joints.is_empty() {
                    loaded.meshes.push(None);
                    loaded.streams.push(Default::default());
                    loaded.skipped.push(format!(
                        "mesh {}: skinned; spawn it with Characters::spawn_parts",
                        mesh.name
                    ));
                    continue;
                }
                let mut streams: Vec<AssetId> = mesh
                    .submeshes
                    .iter()
                    .filter_map(|s| s.material)
                    .filter_map(|m| ir.materials.get(m as usize))
                    .flat_map(material_textures)
                    .filter_map(|t| stream_ids.get(t).copied().flatten())
                    .collect();
                streams.sort();
                streams.dedup();
                let (center, radius) = mesh_sphere(mesh);
                loaded.streams.push((streams, center, radius));
                let data = mesh_data_from_ir(mesh);
                let geometries = match scene.meshes_mut().upload_parts(&device, &data) {
                    Ok(geometries) => geometries,
                    Err(e) => break 'load Err(format!("{path}: mesh {}: {e}", mesh.name)),
                };
                added_geometry.extend(&geometries);
                let parts = geometries
                    .into_iter()
                    .enumerate()
                    .map(|(k, geometry)| {
                        let (material, material_name) = mesh
                            .submeshes
                            .get(k)
                            .and_then(|s| s.material)
                            .and_then(|m| materials.get(m as usize))
                            .unwrap_or(&fallback)
                            .clone();
                        LoadedPart {
                            geometry,
                            material,
                            material_name,
                        }
                    })
                    .collect();
                loaded.meshes.push(Some(parts));
            }
            Ok(())
        };
        if let Err(e) = outcome {
            for geometry in added_geometry {
                scene.meshes_mut().release_geometry(geometry);
            }
            for name in added_materials.iter().rev() {
                let _ = runtime.remove_instance(scene, name);
            }
            return Err(e);
        }
        loaded.gi = self.load_gi_meshes(
            path,
            &ir,
            &loaded.meshes,
            &world.lighting,
            &mut loaded.skipped,
        );
        for (i, node) in ir.nodes.iter().enumerate() {
            let Some(mesh) = node.mesh else {
                continue;
            };
            let t = IrTransform::from_matrix(ir.world_matrix(i as u32));
            let [x, y, z, w] = t.rotation;
            loaded.nodes.push(LoadedNode {
                name: node.name.clone(),
                index: i,
                mesh: mesh as usize,
                local: Transform {
                    translation: Vec3::new(t.translation[0], t.translation[1], t.translation[2]),
                    rotation: Quat { x, y, z, w },
                    scale: Vec3::new(t.scale[0], t.scale[1], t.scale[2]),
                },
            });
        }
        loaded.rig = Arc::new(SceneRig::new(&ir, &mut loaded.skipped));
        Ok(loaded)
    }
}

impl Client {
    /// The GI mesh of each of `ir`'s static meshes that the cook gave a field and cards
    /// (LGT-50): `None` for the others, and for every mesh of a scene read from a folder. A
    /// mesh whose field or cards do not load is listed in `skipped` and has none.
    fn load_gi_meshes(
        &mut self,
        path: &str,
        ir: &SceneIr,
        meshes: &[Option<Vec<LoadedPart>>],
        lighting: &LightingHandle,
        skipped: &mut Vec<String>,
    ) -> Vec<Option<GiMeshId>> {
        let mut out = vec![None; ir.meshes.len()];
        let names: Vec<&str> = ir.meshes.iter().map(|m| m.name.as_str()).collect();
        let (Ok(fields), Ok(cards)) = (
            self.content.mesh_sub_assets(path, &names, GI_SDF_KIND),
            self.content.mesh_sub_assets(path, &names, GI_CARDS_KIND),
        ) else {
            return out;
        };
        for (i, mesh) in ir.meshes.iter().enumerate() {
            let (Some(Some(parts)), Some(Some(sdf)), Some(Some(cards))) =
                (meshes.get(i), fields.get(i), cards.get(i))
            else {
                continue;
            };
            let decoded =
                MeshSdf::from_bytes(sdf).and_then(|sdf| Ok((sdf, MeshCards::from_bytes(cards)?)));
            let (sdf, cards) = match decoded {
                Ok(both) => both,
                Err(e) => {
                    skipped.push(format!("GI mesh {}: {e}", mesh.name));
                    continue;
                }
            };
            // Each part's index range, with its scene material: the CPU capture's flat colours,
            // and the renderer material the GPU capture draws it with.
            let ranges: Vec<Range<u32>> = if mesh.submeshes.is_empty() {
                std::iter::once(0..mesh.indices.len() as u32).collect()
            } else {
                mesh.submeshes
                    .iter()
                    .map(|s| s.first_index..s.first_index + s.index_count)
                    .collect()
            };
            let scene_material = |k: usize| {
                mesh.submeshes
                    .get(k)
                    .and_then(|s| s.material)
                    .and_then(|m| ir.materials.get(m as usize))
            };
            let flat: Vec<(Range<u32>, CardMaterial)> = ranges
                .iter()
                .enumerate()
                .map(|(k, range)| {
                    let card = match scene_material(k) {
                        Some(m) => CardMaterial {
                            base_color: [m.base_color[0], m.base_color[1], m.base_color[2]],
                            roughness: m.roughness,
                            metallic: m.metallic,
                            emissive: m.emissive,
                        },
                        None => CardMaterial {
                            base_color: [0.5; 3],
                            roughness: 0.5,
                            metallic: 0.0,
                            emissive: [0.0; 3],
                        },
                    };
                    (range.clone(), card)
                })
                .collect();
            let captures = match capture_cards_flat(&mesh.positions, &mesh.indices, &flat, &cards) {
                Ok(captures) => captures,
                Err(e) => {
                    skipped.push(format!("GI mesh {}: {e}", mesh.name));
                    continue;
                }
            };
            // A mesh whose every part has a material of its own is captured through them on the
            // GPU, drawing the parts' own meshes, which the scene already uploaded (LGT-52): a
            // part's mesh holds that part's indices alone, in the mesh's space.
            let all_materials = ranges.len() == parts.len()
                && (0..ranges.len()).all(|k| scene_material(k).is_some());
            let pool = self.renderer.scene_mut().meshes_mut();
            let gpu = all_materials
                .then(|| {
                    ranges
                        .iter()
                        .zip(parts)
                        .map(|(range, part)| {
                            let mesh = pool.geometry(part.geometry)?.lods.first()?.0;
                            Some(GiMeshPart {
                                mesh,
                                indices: 0..range.end - range.start,
                                material: part.material,
                            })
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(|parts| GiMeshGpu { parts })
                })
                .flatten();
            match lighting.add_gi_mesh(GiMeshDesc {
                cards,
                sdf,
                captures,
                gpu,
            }) {
                Ok(id) => out[i] = Some(id),
                Err(e) => skipped.push(format!("GI mesh {}: {e}", mesh.name)),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    #[test]
    fn morph_targets_keep_their_order_and_names() {
        use euc_asset_pipeline::MorphTargetIr;
        let target = |name: &str, y: f32, normals: usize| MorphTargetIr {
            name: name.into(),
            deltas: vec![[0.0, y, 0.0]; 3],
            normal_deltas: vec![[0.0, 0.0, y]; normals],
        };
        let mesh = MeshIr {
            positions: vec![[0.0; 3]; 3],
            morph_targets: vec![target("smile", 0.1, 3), target("blink", 0.2, 0)],
            ..MeshIr::default()
        };
        let morphs = morph_targets_from_ir(&mesh);
        morphs.check(3).unwrap();
        assert_eq!(morphs.index_of("blink"), Some(1));
        assert_eq!(morphs.index_of("frown"), None);
        assert_eq!(morphs.targets[0].normals.len(), 3);
        assert_eq!(morphs.targets[1].positions[2], [0.0, 0.2, 0.0]);
        assert!(morphs.targets[1].normals.is_empty());
        assert!(morph_targets_from_ir(&MeshIr::default()).targets.is_empty());
    }

    #[test]
    fn a_node_is_placed_under_the_scenes_root() {
        // A node one metre along +X, turned a quarter about Y, under a root turned a quarter
        // about Y, scaled by 2 and moved to (10, 0, 0).
        let quarter = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2);
        let local = Transform {
            translation: Vec3::new(1.0, 0.0, 0.0),
            rotation: quarter,
            scale: Vec3::new(1.0, 3.0, 1.0),
        };
        let root = (
            WorldPos(DVec3::new(10.0, 0.0, 0.0)),
            quarter,
            Vec3::ONE * 2.0,
        );
        let (p, r, s) = place(root, local);
        // +X turned a quarter about Y is -Z, twice as far.
        assert!(
            (p.0.x - 10.0).abs() < 1e-5 && (p.0.z + 2.0).abs() < 1e-5,
            "{p:?}"
        );
        // The two quarter turns make a half turn: +X goes to -X.
        let x = r.rotate(Vec3::new(1.0, 0.0, 0.0));
        assert!((x.x + 1.0).abs() < 1e-5, "{x:?}");
        assert_eq!(s, Vec3::new(2.0, 6.0, 2.0));
        // The product agrees with rotating twice.
        let v = Vec3::new(0.3, -0.2, 0.9);
        let a = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), 0.7);
        let both = (a * quarter).rotate(v);
        let twice = a.rotate(quarter.rotate(v));
        assert!((both - twice).length() < 1e-5);
    }

    #[test]
    fn scene_material_names_never_clash() {
        let mut taken = Vec::new();
        for (i, name) in ["material1", "", "material1", "Default"].iter().enumerate() {
            let named = scene_material_name("a.obj", i, name, &taken);
            assert!(!taken.contains(&named), "{named} twice");
            taken.push(named);
        }
        assert_eq!(
            taken,
            ["a.obj/material1", "a.obj#1", "a.obj#2", "a.obj/Default"]
        );
    }
}
