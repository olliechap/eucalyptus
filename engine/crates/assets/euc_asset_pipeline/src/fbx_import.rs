//! FBX import through ufbx, run in a worker process (spec decision PIPE-D5): the parent sends
//! the file's bytes on stdin and reads a [`SceneIr`] blob from stdout, so a crash in the C
//! parser ends the worker, not the editor or the cook.
//!
//! The scene is converted to engine space (right-handed, Y up, metres). Polygons are
//! triangulated, one submesh per material, skin clusters become a skeleton, blend shapes become
//! morph targets, and every animation stack is baked to linear keys. Material textures come out
//! as scene textures: embedded images decoded, other files as external references relative to
//! the FBX file, which the cook resolves against the file's path.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::gltf_import::build_skeleton;
use crate::ir::{
    AnimChannelIr, AnimPath, AnimationIr, Interpolation, MaterialIr, MeshIr, MorphTargetIr, NodeIr,
    SceneIr, SceneTexture, Submesh, TextureRef, TextureSource, TextureUsage, Transform,
};
use crate::raster::{ImageBudget, MAX_SCENE_IMAGE_BYTES};
use crate::AssetError;

/// Largest FBX the worker reads, in bytes.
pub const MAX_FBX_BYTES: u64 = 2 << 30;

/// The most bytes the parent reads back from the worker (APIPE-24): the scene's embedded images
/// ([`MAX_SCENE_IMAGE_BYTES`]) plus the largest input again for meshes and animation, 4 GiB. A
/// worker that writes more is killed and the import fails, so the parent's memory is bounded
/// whatever the worker decodes: the read buffer never grows past the cap (it does not double
/// past it), and decoding the scene copies it once.
///
/// A constant, not a setting, for the same reason as [`MAX_SCENE_IMAGE_BYTES`]: it bounds what an
/// untrusted file can make the cook allocate. Pinned by `importers::the_scene_limits_are_pinned`.
pub const MAX_FBX_WORKER_OUTPUT: u64 = MAX_SCENE_IMAGE_BYTES + MAX_FBX_BYTES;

/// The longest the parent waits for one FBX worker, from its start to its exit (APIPE-45): 600
/// s. Past it the worker is killed and the import fails, so a worker that hangs or loops on a
/// hostile file (or keeps its output open without writing) cannot stall a cook or the editor
/// for ever. ufbx reads a [`MAX_FBX_BYTES`] file and its images in well under a minute on a
/// development machine; ten minutes leaves a slow or loaded machine ten times that.
///
/// The deadline kills the worker itself. It does not cover a process the worker started that
/// inherits its pipes: the parent's threads would wait on such a process until it exits. The
/// worker starts none; a process-group kill or a detached reader is the fix if it ever runs
/// sandboxed code that could (APIPE-45, "Still open").
///
/// A constant, not a setting, beside [`MAX_FBX_WORKER_OUTPUT`]: it bounds what an untrusted
/// file can make the cook wait for. Pinned by `importers::the_scene_limits_are_pinned`.
pub const MAX_FBX_WORKER_SECS: u64 = 600;

/// The most of the worker's error text the parent keeps.
const MAX_WORKER_STDERR: u64 = 64 << 10;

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
             build it with `cargo build -p euc_asset_pipeline`"
        )))
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Imports FBX bytes in a new worker process.
    pub fn import(&self, bytes: &[u8]) -> Result<SceneIr, AssetError> {
        self.import_capped(bytes, MAX_FBX_WORKER_OUTPUT)
    }

    /// [`FbxWorker::import`], reading at most `cap` bytes of the worker's output (APIPE-24).
    pub fn import_capped(&self, bytes: &[u8], cap: u64) -> Result<SceneIr, AssetError> {
        self.import_within(
            bytes,
            cap,
            std::time::Duration::from_secs(MAX_FBX_WORKER_SECS),
        )
    }

    /// [`FbxWorker::import_capped`] that kills the worker and fails once it has run for
    /// `limit` without exiting (APIPE-45).
    pub fn import_within(
        &self,
        bytes: &[u8],
        cap: u64,
        limit: std::time::Duration,
    ) -> Result<SceneIr, AssetError> {
        let deadline = wall_now() + limit;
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
        let mut stderr = child.stderr.take().expect("piped");
        let errors = std::thread::spawn(move || {
            let mut kept = Vec::new();
            let _ = (&mut stderr).take(MAX_WORKER_STDERR).read_to_end(&mut kept);
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            kept
        });
        // Never more than `cap` bytes of the scene, however much the worker writes. The read
        // runs on its own thread, so this one can stop waiting at the deadline (APIPE-45).
        let mut stdout = child.stdout.take().expect("piped");
        let (sent, scene_read) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut scene = Vec::new();
            let read = read_capped(&mut stdout, cap + 1, &mut scene);
            let _ = sent.send((scene, read));
        });
        let timeout = || {
            AssetError::Fbx(format!(
                "the worker did not finish within {} s (APIPE-45)",
                limit.as_secs_f64()
            ))
        };
        // The scene, or why the worker is killed: over the cap, a failed read, or the deadline.
        let outcome = match scene_read.recv_timeout(deadline.saturating_duration_since(wall_now()))
        {
            Ok((scene, Ok(()))) if scene.len() as u64 <= cap => Ok(scene),
            Ok((_, Ok(()))) => Err(AssetError::Fbx(format!(
                "the worker's scene is larger than {cap} bytes (APIPE-24)"
            ))),
            Ok((_, Err(e))) => Err(AssetError::Fbx(e.to_string())),
            Err(_) => Err(timeout()),
        };
        // A worker that closed its output may still not exit: it gets until the deadline.
        let status = match outcome {
            Ok(_) => wait_until(&mut child, deadline),
            Err(_) => Ok(None),
        };
        let scene = match (outcome, status) {
            (Ok(scene), Ok(Some(status))) => Ok((scene, status)),
            (Ok(_), Ok(None)) => Err(timeout()),
            (Ok(_), Err(e)) => Err(AssetError::Fbx(e.to_string())),
            (Err(e), _) => Err(e),
        };
        let (scene, status) = match scene {
            Ok(done) => done,
            Err(e) => {
                // The worker may be blocked writing, or hung: it is killed before it is
                // waited on, which ends every pipe the threads read or write.
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                let _ = writer.join();
                let _ = errors.join();
                return Err(e);
            }
        };
        let _ = reader.join();
        let status: Result<_, AssetError> = Ok(status);
        let _ = writer.join();
        let stderr = errors.join().unwrap_or_default();
        let status = status?;
        if !status.success() {
            let message = String::from_utf8_lossy(&stderr);
            let message: String = message.trim().chars().take(500).collect();
            return Err(AssetError::Fbx(if message.is_empty() {
                format!("the worker failed ({status})")
            } else {
                message
            }));
        }
        SceneIr::decode(&scene)
    }
}

/// The wall clock, for the worker's deadline: process control waits on wall time, never
/// simulation time.
#[allow(clippy::disallowed_methods)]
fn wall_now() -> std::time::Instant {
    std::time::Instant::now()
}

/// Waits for `child` to exit until `deadline`: its status, or `None` once the deadline passes
/// with it still running.
fn wait_until(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if wall_now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Reads `from` to its end or to `limit` bytes into `out`, growing `out` by doubling but never
/// past `limit`, so its capacity stays within the limit (APIPE-24) where `read_to_end` could
/// reach twice it.
fn read_capped(from: &mut impl Read, limit: u64, out: &mut Vec<u8>) -> std::io::Result<()> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut filled = out.len();
    loop {
        if filled == limit {
            return Ok(());
        }
        if filled == out.len() {
            let grow = out.len().max(64 << 10).min(limit - out.len());
            out.reserve_exact(grow);
            out.resize(out.len() + grow, 0);
        }
        match from.read(&mut out[filled..]) {
            Ok(0) => {
                out.truncate(filled);
                return Ok(());
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                out.truncate(filled);
                return Err(e);
            }
        }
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
    import_fbx_within(bytes, MAX_SCENE_IMAGE_BYTES)
}

/// [`import_fbx`] with the scene's embedded images held to `max_image_bytes` decoded bytes in
/// all; a scene over it is refused (APIPE-24).
pub fn import_fbx_within(bytes: &[u8], max_image_bytes: u64) -> Result<SceneIr, AssetError> {
    let images = ImageBudget::new(max_image_bytes);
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
        ignore_embedded: false,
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

    // Materials, and the textures they use.
    let mut textures = Textures {
        images,
        ..Textures::default()
    };
    for material in fbx.materials.iter() {
        let pbr = &material.pbr;
        let base = pbr.base_color.value_vec4;
        let factor = if pbr.base_factor.has_value {
            pbr.base_factor.value_vec4.x as f32
        } else {
            1.0
        };
        let name: &str = &material.element.name;
        let mut texture = |map: &ufbx::MaterialMap, usage: TextureUsage| {
            map.texture
                .as_ref()
                .filter(|_| !map.feature_disabled)
                .and_then(|t| textures.slot(&mut scene, t, usage))
                .map(|texture| TextureRef { texture, uv_set: 0 })
        };
        let base_color_texture = texture(&pbr.base_color, TextureUsage::Color);
        let normal_texture = texture(&pbr.normal_map, TextureUsage::Normal);
        let emissive_texture = texture(&pbr.emission_color, TextureUsage::Color);
        let occlusion_texture = texture(&pbr.ambient_occlusion, TextureUsage::Linear);
        if pbr.metalness.texture.is_some() || pbr.roughness.texture.is_some() {
            scene.warnings.push(format!(
                "material {name}: FBX metalness and roughness maps are separate images; pack \
                 them into one metallic-roughness texture"
            ));
        }
        let emission = pbr.emission_color.value_vec4;
        let emission_factor = if pbr.emission_factor.has_value {
            pbr.emission_factor.value_vec4.x as f32
        } else {
            1.0
        };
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
            base_color_texture,
            normal_texture,
            emissive_texture,
            emissive: if emissive_texture.is_some() && !pbr.emission_color.has_value {
                [1.0; 3]
            } else {
                [
                    emission.x as f32 * emission_factor,
                    emission.y as f32 * emission_factor,
                    emission.z as f32 * emission_factor,
                ]
            },
            occlusion_texture,
            ..MaterialIr::default()
        });
    }

    // Meshes and their skins.
    let mut tri = Vec::new();
    for mesh in fbx.meshes.iter() {
        let name: &str = &mesh.element.name;
        let skin = mesh.skin_deformers.first();
        let shapes: Vec<(String, &ufbx::BlendShape)> = mesh
            .blend_deformers
            .iter()
            .flat_map(|deformer| deformer.channels.iter())
            .filter_map(|channel| {
                let shape = channel.target_shape.as_ref()?;
                let name: &str = &channel.element.name;
                Some((name.to_string(), &**shape))
            })
            .collect();
        let with_normals: Vec<bool> = shapes
            .iter()
            .map(|(_, shape)| !shape.normal_offsets.is_empty())
            .collect();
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
            morph_targets: shapes
                .iter()
                .map(|(name, _)| MorphTargetIr {
                    name: name.clone(),
                    ..MorphTargetIr::default()
                })
                .collect(),
            ..MeshIr::default()
        };
        let mut seen = crate::mesh::VertexIndex::default();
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
                let vertex = mesh.vertex_indices[ix] as usize;
                let offsets: Vec<([f32; 3], [f32; 3])> = shapes
                    .iter()
                    .map(|(_, shape)| shape_offset(shape, vertex))
                    .collect();
                for (delta, normal) in &offsets {
                    key.extend(delta.iter().chain(normal).map(|v| v.to_bits()));
                }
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
                    for (i, (delta, normal)) in offsets.iter().enumerate() {
                        let target = &mut out.morph_targets[i];
                        target.deltas.push(*delta);
                        if with_normals[i] {
                            target.normal_deltas.push(*normal);
                        }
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
        crate::mesh::split_and_generate_tangents(&mut out);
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
    // A scene whose embedded images went over their budget fails, not just the texture.
    textures.images.check()?;
    Ok(scene)
}

/// The four largest skin weights of a vertex, normalised.
/// A blend shape's position and normal offset for one mesh vertex; zero where it does not move.
fn shape_offset(shape: &ufbx::BlendShape, vertex: usize) -> ([f32; 3], [f32; 3]) {
    let delta = v3(ufbx::get_blend_shape_vertex_offset(shape, vertex));
    let index = ufbx::get_blend_shape_offset_index(shape, vertex) as usize;
    let normal = shape
        .normal_offsets
        .get(index)
        .map(|n| v3(*n))
        .unwrap_or_default();
    (delta, normal)
}

/// FBX textures, one scene texture per texture object and usage.
#[derive(Default)]
struct Textures {
    by_fbx: BTreeMap<(u32, u8), Option<u32>>,
    /// The scene's decoded-pixel budget for embedded images (APIPE-24).
    images: ImageBudget,
}

impl Textures {
    fn slot(
        &mut self,
        scene: &mut SceneIr,
        texture: &ufbx::Texture,
        usage: TextureUsage,
    ) -> Option<u32> {
        let key = (texture.element.typed_id, usage as u8);
        if let Some(slot) = self.by_fbx.get(&key) {
            return *slot;
        }
        let name: &str = &texture.element.name;
        let source = texture_source(&mut self.images, texture);
        let name = if name.is_empty() {
            format!("texture{}", texture.element.typed_id)
        } else {
            name.to_string()
        };
        let slot = match source {
            Ok(source) => {
                scene.textures.push(SceneTexture {
                    name,
                    source,
                    usage,
                });
                Some(scene.textures.len() as u32 - 1)
            }
            Err(e) => {
                scene.warnings.push(format!("texture {name} skipped: {e}"));
                None
            }
        };
        self.by_fbx.insert(key, slot);
        slot
    }
}

/// An embedded image by its signature, otherwise the file it names, relative to the FBX file.
fn texture_source(
    images: &mut ImageBudget,
    texture: &ufbx::Texture,
) -> Result<TextureSource, AssetError> {
    let content: &[u8] = &texture.content;
    let name: &str = &texture.element.name;
    if !content.is_empty() {
        let mime = if content.starts_with(b"\x89PNG") {
            "image/png"
        } else if content.starts_with(&[0xff, 0xd8, 0xff]) {
            "image/jpeg"
        } else if content.starts_with(b"\xabKTX 20") {
            "image/ktx2"
        } else if content.starts_with(&[0x76, 0x2f, 0x31, 0x01]) {
            "image/x-exr"
        } else {
            return Err(AssetError::Fbx(
                "the embedded image is not PNG, JPEG, KTX2 or EXR".into(),
            ));
        };
        let mut decoded = images.decode(crate::image_import::ktx2_level_bytes(content), || {
            crate::gltf_import::decode_embedded_image(mime, content)
        })?;
        decoded.name = name.to_string();
        return Ok(TextureSource::Embedded(decoded));
    }
    let relative: &str = &texture.relative_filename;
    let absolute: &str = &texture.filename;
    let file = if !relative.is_empty() {
        relative.replace('\\', "/")
    } else {
        // Only an absolute path: look beside the FBX file.
        absolute
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_string()
    };
    if file.is_empty() {
        return Err(AssetError::Fbx("the texture names no file".into()));
    }
    Ok(TextureSource::External(file))
}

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
