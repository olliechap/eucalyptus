//! [`Client::spawn_scene`]: a scene file's static meshes spawned with their own materials, one
//! instance per mesh part (KERN-30).

use std::collections::HashMap;
use std::sync::Arc;

use euc_asset_pipeline::ir::{
    AlphaMode, MaterialIr, MeshIr, Pixels, SceneIr, TextureIr, TextureRef, TextureSource,
    TextureUsage, Transform as IrTransform,
};
use euc_materials::{PbrAlphaMode, PbrMaterialData, TextureOptions};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, MaterialId, MeshData, RenderError,
    FLAG_CAST_SHADOW,
};

use crate::Client;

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
    mesh: usize,
    local: Pose,
}

/// A scene's meshes and materials, uploaded once per path and shared by its instances.
#[derive(Debug, Default)]
pub(crate) struct LoadedScene {
    /// Per scene mesh, its parts; `None` for a skinned mesh, which is not spawned.
    meshes: Vec<Option<Vec<LoadedPart>>>,
    nodes: Vec<LoadedNode>,
    /// What was left out, and why.
    skipped: Vec<String>,
}

/// Position, rotation and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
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
}

/// A node of a spawned scene: its name and the instance of each of its mesh's parts.
#[derive(Clone, Debug)]
pub struct SceneNode {
    pub name: String,
    pub instances: Vec<InstanceId>,
    local: Pose,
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
        for node in &self.nodes {
            let (p, r, s) = place(self.root, node.local);
            if let Some(&id) = node.instances.first() {
                apply(scene, id, p, r, s)?;
            }
        }
        Ok(())
    }

    /// Removes every instance. The scene's meshes and materials stay loaded for the next spawn.
    pub fn despawn(self, scene: &mut GpuScene) {
        for id in self.instances() {
            scene.despawn(id);
        }
    }
}

/// `a * b`.
fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// A node's world place under the scene's root.
fn place(root: (WorldPos, Quat, Vec3), local: Pose) -> (WorldPos, Quat, Vec3) {
    let (position, rotation, scale) = root;
    let scaled = Vec3::new(
        local.position.x * scale.x,
        local.position.y * scale.y,
        local.position.z * scale.z,
    );
    (
        position.offset(rotation.rotate(scaled)),
        quat_mul(rotation, local.rotation),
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
        let flags = if options.cast_shadows {
            FLAG_CAST_SHADOW
        } else {
            0
        };
        let mut out = SceneInstance {
            path: path.to_string(),
            nodes: Vec::new(),
            skipped: loaded.skipped.clone(),
            root,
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
                Ok(instances) => out.nodes.push(SceneNode {
                    name: node.name.clone(),
                    instances,
                    local: node.local,
                }),
                Err(e) => {
                    out.despawn(scene);
                    return Err(format!("{path}: node {}: {e}", node.name));
                }
            }
        }
        Ok(out)
    }

    /// Imports `path` and uploads its static meshes, textures and materials.
    fn load_scene(&mut self, path: &str) -> Result<LoadedScene, String> {
        let world = self.features.world()?.clone();
        let ir: SceneIr = self
            .content
            .scene(path)
            .map_err(|e| format!("{path}: {e}"))?;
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
        for (i, texture) in ir.textures.iter().enumerate() {
            let image = match &texture.source {
                TextureSource::Embedded(image) => Ok(image.clone()),
                TextureSource::External(file) => {
                    self.content.texture(file).map_err(|e| e.to_string())
                }
            };
            let image = match image {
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
            if let Err(e) = runtime.upload_texture_with(
                texture_name(i as u32),
                image.width,
                image.height,
                &rgba8(&image),
                srgb,
                options,
            ) {
                loaded
                    .skipped
                    .push(format!("texture {}: {e}", texture.name));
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
                    loaded.skipped.push(format!(
                        "mesh {}: skinned; spawn it with Characters::spawn_parts",
                        mesh.name
                    ));
                    continue;
                }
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
        for (i, node) in ir.nodes.iter().enumerate() {
            let Some(mesh) = node.mesh else {
                continue;
            };
            let t = IrTransform::from_matrix(ir.world_matrix(i as u32));
            let [x, y, z, w] = t.rotation;
            loaded.nodes.push(LoadedNode {
                name: node.name.clone(),
                mesh: mesh as usize,
                local: Pose {
                    position: Vec3::new(t.translation[0], t.translation[1], t.translation[2]),
                    rotation: Quat { x, y, z, w },
                    scale: Vec3::new(t.scale[0], t.scale[1], t.scale[2]),
                },
            });
        }
        Ok(loaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    #[test]
    fn a_node_is_placed_under_the_scenes_root() {
        // A node one metre along +X, turned a quarter about Y, under a root turned a quarter
        // about Y, scaled by 2 and moved to (10, 0, 0).
        let quarter = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2);
        let local = Pose {
            position: Vec3::new(1.0, 0.0, 0.0),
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
        // `quat_mul` agrees with rotating twice.
        let v = Vec3::new(0.3, -0.2, 0.9);
        let a = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), 0.7);
        let both = quat_mul(a, quarter).rotate(v);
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
