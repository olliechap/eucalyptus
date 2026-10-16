//! FBX import through ufbx, run in a worker process (spec decision PIPE-D5): the parent sends
//! the file's bytes on stdin and reads a [`SceneIr`] blob from stdout, so a crash in the C
//! parser ends the worker, not the editor or the cook.
//!
//! The scene is converted to engine space (right-handed, Y up, metres). Polygons are
//! triangulated, one submesh per material, skin clusters become a skeleton, and every
//! animation stack is baked to linear keys.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::gltf_import::build_skeleton;
use crate::ir::{
    AnimChannelIr, AnimPath, AnimationIr, Interpolation, MaterialIr, MeshIr, NodeIr, SceneIr,
    Submesh, Transform,
};
use crate::AssetError;

/// The FBX importer's version. Bump it on any change to its output.
pub const FBX_IMPORTER_VERSION: u32 = 1;

/// Largest FBX the worker reads, in bytes.
pub const MAX_FBX_BYTES: u64 = 2 << 30;

/// The worker program's file name.
pub const WORKER_PROGRAM: &str = if cfg!(windows) {
    "eucalyptus-cook.exe"
} else {
    "eucalyptus-cook"
};

/// Runs FBX imports in `eucalyptus-cook fbx-worker`.
#[derive(Clone, Debug)]
pub struct FbxWorker {
    program: PathBuf,
}

impl FbxWorker {
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// Looks for the worker beside the running program (and one folder up, for test
    /// binaries in `target/<profile>/deps`).
    pub fn find() -> Result<Self, AssetError> {
        let exe = std::env::current_exe().map_err(|e| AssetError::Fbx(e.to_string()))?;
        let mut dir = exe.parent();
        for _ in 0..2 {
            let Some(at) = dir else { break };
            let candidate = at.join(WORKER_PROGRAM);
            if candidate.is_file() {
                return Ok(Self::with_program(candidate));
            }
            dir = at.parent();
        }
        Err(AssetError::Fbx(format!(
            "FBX import runs in the {WORKER_PROGRAM} worker, which is not beside this program; \
             build it with `cargo build -p mer_asset_pipeline`"
        )))
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Imports FBX bytes in a new worker process.
    pub fn import(&self, bytes: &[u8]) -> Result<SceneIr, AssetError> {
        let mut child = Command::new(&self.program)
            .arg("fbx-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AssetError::Fbx(format!("{}: {e}", self.program.display())))?;
        let mut stdin = child.stdin.take().expect("piped");
        let input = bytes.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let output = child
            .wait_with_output()
            .map_err(|e| AssetError::Fbx(e.to_string()))?;
        let _ = writer.join();
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            let message: String = message.trim().chars().take(500).collect();
            return Err(AssetError::Fbx(if message.is_empty() {
                format!("the worker failed ({})", output.status)
            } else {
                message
            }));
        }
        SceneIr::decode(&output.stdout)
    }
}

/// The worker side: reads FBX from stdin, writes the scene to stdout. Returns the exit code.
pub fn run_fbx_worker() -> i32 {
    let mut bytes = Vec::new();
    if let Err(e) = std::io::stdin()
        .take(MAX_FBX_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        eprintln!("fbx: {e}");
        return 2;
    }
    if bytes.len() as u64 > MAX_FBX_BYTES {
        eprintln!("fbx: the file is larger than {MAX_FBX_BYTES} bytes");
        return 2;
    }
    match import_fbx(&bytes) {
        Ok(scene) => {
            let mut out = std::io::stdout().lock();
            if out
                .write_all(&scene.encode())
                .and_then(|_| out.flush())
                .is_err()
            {
                return 3;
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn v3(v: ufbx::Vec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

fn matrix(m: &ufbx::Matrix) -> [[f32; 4]; 4] {
    [
        [m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.0],
        [m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.0],
        [m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.0],
        [m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.0],
    ]
}

/// Imports FBX bytes in this process. Call it only from the worker.
pub fn import_fbx(bytes: &[u8]) -> Result<SceneIr, AssetError> {
    let limit = ufbx::AllocatorOpts {
        memory_limit: 4 << 30,
        ..Default::default()
    };
    let opts = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes {
            right: ufbx::CoordinateAxis::PositiveX,
            up: ufbx::CoordinateAxis::PositiveY,
            front: ufbx::CoordinateAxis::PositiveZ,
        },
        target_unit_meters: 1.0,
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        generate_missing_normals: true,
        load_external_files: false,
        ignore_embedded: true,
        temp_allocator: limit,
        result_allocator: ufbx::AllocatorOpts {
            memory_limit: 4 << 30,
            ..Default::default()
        },
        ..Default::default()
    };
    let fbx = ufbx::load_memory(bytes, opts).map_err(|e| {
        let description: &str = &e.description;
        AssetError::Fbx(description.to_string())
    })?;
    let mut scene = SceneIr::default();

    // Nodes.
    for node in fbx.nodes.iter() {
        let name: &str = &node.element.name;
        let t = &node.local_transform;
        scene.nodes.push(NodeIr {
            name: if name.is_empty() {
                format!("node{}", node.element.typed_id)
            } else {
                name.to_string()
            },
            parent: node.parent.as_ref().map(|p| p.element.typed_id),
            children: node.children.iter().map(|c| c.element.typed_id).collect(),
            transform: Transform {
                translation: v3(t.translation),
                rotation: crate::ir::normalize4([
                    t.rotation.x as f32,
                    t.rotation.y as f32,
                    t.rotation.z as f32,
                    t.rotation.w as f32,
                ]),
                scale: v3(t.scale),
            },
            mesh: node.mesh.as_ref().map(|m| m.element.typed_id),
            skin: None,
        });
    }
    scene.roots = (0..scene.nodes.len() as u32)
        .filter(|n| scene.nodes[*n as usize].parent.is_none())
        .collect();

    // Materials.
    for material in fbx.materials.iter() {
        let pbr = &material.pbr;
        let base = pbr.base_color.value_vec4;
        let factor = if pbr.base_factor.has_value {
            pbr.base_factor.value_vec4.x as f32
        } else {
            1.0
        };
        let name: &str = &material.element.name;
        if !material.textures.is_empty() {
            scene.warnings.push(format!(
                "material {name}: FBX textures are not imported; assign them in the material"
            ));
        }
        scene.materials.push(MaterialIr {
            name: name.to_string(),
            base_color: [
                base.x as f32 * factor,
                base.y as f32 * factor,
                base.z as f32 * factor,
                if pbr.base_color.value_components >= 4 {
                    base.w as f32
                } else {
                    1.0
                },
            ],
            metallic: if pbr.metalness.has_value {
                pbr.metalness.value_vec4.x as f32
            } else {
                0.0
            },
            roughness: if pbr.roughness.has_value {
                pbr.roughness.value_vec4.x as f32
            } else {
                1.0
            },
            ..MaterialIr::default()
        });
    }

    // Meshes and their skins.
    let mut tri = Vec::new();
    for mesh in fbx.meshes.iter() {
        let name: &str = &mesh.element.name;
        let skin = mesh.skin_deformers.first();
        let mut by_material: BTreeMap<Option<u32>, Vec<usize>> = BTreeMap::new();
        for (face_index, face) in mesh.faces.iter().enumerate() {
            let count = ufbx::triangulate_face_vec(&mut tri, mesh, *face);
            let material = mesh
                .face_material
                .get(face_index)
                .and_then(|m| mesh.materials.get(*m as usize))
                .map(|m| m.element.typed_id);
            by_material
                .entry(material)
                .or_default()
                .extend(tri[..count as usize * 3].iter().map(|i| *i as usize));
        }
        let mut out = MeshIr {
            name: if name.is_empty() {
                format!("mesh{}", mesh.element.typed_id)
            } else {
                name.to_string()
            },
            ..MeshIr::default()
        };
        let mut seen: HashMap<Vec<u32>, u32> = HashMap::new();
        for (material, corners) in by_material {
            let first_index = out.indices.len() as u32;
            for ix in corners {
                let position = v3(mesh.vertex_position[ix]);
                let normal = if mesh.vertex_normal.exists {
                    v3(mesh.vertex_normal[ix])
                } else {
                    [0.0, 1.0, 0.0]
                };
                let uv = mesh.vertex_uv.exists.then(|| {
                    let uv = mesh.vertex_uv[ix];
                    // FBX UVs start at the bottom; engine UVs start at the top.
                    [uv.x as f32, 1.0 - uv.y as f32]
                });
                let color = mesh.vertex_color.exists.then(|| {
                    let c = mesh.vertex_color[ix];
                    [c.x as f32, c.y as f32, c.z as f32, c.w as f32]
                });
                let (joints, weights) = match skin {
                    Some(skin) => skin_weights(skin, mesh.vertex_indices[ix] as usize),
                    None => ([0; 4], [0.0; 4]),
                };
                let mut key: Vec<u32> = position
                    .iter()
                    .chain(&normal)
                    .map(|v| v.to_bits())
                    .collect();
                if let Some(uv) = uv {
                    key.extend(uv.iter().map(|v| v.to_bits()));
                }
                if let Some(c) = color {
                    key.extend(c.iter().map(|v| v.to_bits()));
                }
                key.extend(joints.iter().map(|j| u32::from(*j)));
                key.extend(weights.iter().map(|w| w.to_bits()));
                let next = out.positions.len() as u32;
                let index = *seen.entry(key).or_insert_with(|| {
                    out.positions.push(position);
                    out.normals.push(normal);
                    if let Some(uv) = uv {
                        out.uv0.push(uv);
                    }
                    if let Some(c) = color {
                        out.colors.push(c);
                    }
                    if skin.is_some() {
                        out.joints.push(joints);
                        out.weights.push(weights);
                    }
                    next
                });
                out.indices.push(index);
            }
            out.submeshes.push(Submesh {
                first_index,
                index_count: out.indices.len() as u32 - first_index,
                material,
            });
        }
        if !out.uv0.is_empty() {
            out.tangents = crate::mesh::generate_tangents(
                &out.positions,
                &out.normals,
                &out.uv0,
                &out.indices,
            );
        }
        out.validate()?;
        let mesh_index = scene.meshes.len() as u32;
        if let Some(skin) = skin {
            let joints: Vec<u32> = skin
                .clusters
                .iter()
                .map(|c| {
                    c.bone_node
                        .as_ref()
                        .map(|n| n.element.typed_id)
                        .unwrap_or(0)
                })
                .collect();
            let inverse_bind: Vec<[[f32; 4]; 4]> = skin
                .clusters
                .iter()
                .map(|c| matrix(&c.geometry_to_bone))
                .collect();
            let (skeleton, remap) = build_skeleton(
                format!("{}_skin", out.name),
                &scene.nodes,
                &joints,
                &inverse_bind,
            );
            for j in &mut out.joints {
                for joint in j.iter_mut() {
                    *joint = remap.get(*joint as usize).copied().unwrap_or(0) as u16;
                }
            }
            let skin_index = scene.skins.len() as u32;
            scene.skins.push(skeleton);
            for node in &mut scene.nodes {
                if node.mesh == Some(mesh_index) {
                    node.skin = Some(skin_index);
                }
            }
        }
        scene.meshes.push(out);
    }

    // Animation stacks, baked.
    for stack in fbx.anim_stacks.iter() {
        let baked = ufbx::bake_anim(&fbx, &stack.anim, ufbx::BakeOpts::default()).map_err(|e| {
            let description: &str = &e.description;
            AssetError::Fbx(description.to_string())
        })?;
        let name: &str = &stack.element.name;
        let start = baked.playback_time_begin;
        let mut clip = AnimationIr {
            name: name.to_string(),
            duration: baked.playback_duration.max(0.0) as f32,
            channels: Vec::new(),
        };
        for node in baked.nodes.iter() {
            let time = |t: f64| ((t - start).max(0.0)) as f32;
            if !node.translation_keys.is_empty() {
                clip.channels.push(AnimChannelIr {
                    node: node.typed_id,
                    path: AnimPath::Translation,
                    interpolation: Interpolation::Linear,
                    times: node.translation_keys.iter().map(|k| time(k.time)).collect(),
                    values: node
                        .translation_keys
                        .iter()
                        .flat_map(|k| v3(k.value))
                        .collect(),
                    components: 3,
                });
            }
            if !node.rotation_keys.is_empty() {
                clip.channels.push(AnimChannelIr {
                    node: node.typed_id,
                    path: AnimPath::Rotation,
                    interpolation: Interpolation::Linear,
                    times: node.rotation_keys.iter().map(|k| time(k.time)).collect(),
                    values: node
                        .rotation_keys
                        .iter()
                        .flat_map(|k| {
                            [
                                k.value.x as f32,
                                k.value.y as f32,
                                k.value.z as f32,
                                k.value.w as f32,
                            ]
                        })
                        .collect(),
                    components: 4,
                });
            }
            if !node.scale_keys.is_empty() {
                clip.channels.push(AnimChannelIr {
                    node: node.typed_id,
                    path: AnimPath::Scale,
                    interpolation: Interpolation::Linear,
                    times: node.scale_keys.iter().map(|k| time(k.time)).collect(),
                    values: node.scale_keys.iter().flat_map(|k| v3(k.value)).collect(),
                    components: 3,
                });
            }
        }
        if let Some(last) = clip
            .channels
            .iter()
            .filter_map(|c| c.times.last())
            .copied()
            .reduce(f32::max)
        {
            clip.duration = clip.duration.max(last);
        }
        scene.animations.push(clip);
    }
    Ok(scene)
}

/// The four largest skin weights of a vertex, normalised.
fn skin_weights(skin: &ufbx::SkinDeformer, vertex: usize) -> ([u16; 4], [f32; 4]) {
    let Some(sv) = skin.vertices.get(vertex) else {
        return ([0; 4], [1.0, 0.0, 0.0, 0.0]);
    };
    let begin = sv.weight_begin as usize;
    let end = begin + sv.num_weights as usize;
    let mut all: Vec<(u32, f64)> = skin
        .weights
        .get(begin..end)
        .unwrap_or(&[])
        .iter()
        .map(|w| (w.cluster_index, w.weight))
        .collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut joints = [0u16; 4];
    let mut weights = [0f32; 4];
    for (slot, (cluster, weight)) in all.iter().take(4).enumerate() {
        joints[slot] = *cluster as u16;
        weights[slot] = *weight as f32;
    }
    let sum: f32 = weights.iter().sum();
    if sum > 1e-6 {
        for w in &mut weights {
            *w /= sum;
        }
    } else {
        weights = [1.0, 0.0, 0.0, 0.0];
    }
    (joints, weights)
}
