//! People from their glTF files, in the bind pose with the arms lowered, split into tinted parts.
//! Troy's hi-vis singlet, shorts and boots are tints by height band until his own model exists.

use std::path::Path;

use mer_asset_pipeline::ir::{AlphaMode, MaterialIr, Pixels, TextureSource};
use mer_asset_pipeline::{import_gltf_scene, AssetError, SceneIr};
use mer_io::IoError;
use mer_materials::{PbrAlphaMode, PbrMaterialData, SharedRuntime};
use mer_renderer::MeshData;

/// One part of a figure: its triangles and its standard material.
#[derive(Clone, Debug)]
pub struct FigurePart {
    pub name: String,
    pub mesh: MeshData,
    pub material: PbrMaterialData,
}

/// An imported glTF material as the standard PBR material, field by field. Textures are named
/// `<file>/texture<index>`, the keys [`upload_textures`] registers them under. Normal maps are
/// left off: the renderer's static vertices carry no tangents yet.
pub fn pbr_from_gltf(file: &str, ir: &MaterialIr) -> PbrMaterialData {
    let name = |t: &Option<mer_asset_pipeline::ir::TextureRef>| {
        t.map(|t| format!("{file}/texture{}", t.texture))
    };
    PbrMaterialData {
        name: ir.name.clone(),
        base_color: ir.base_color,
        base_color_texture: name(&ir.base_color_texture),
        metallic: ir.metallic,
        roughness: ir.roughness,
        metallic_roughness_texture: name(&ir.metallic_roughness_texture),
        normal_texture: None,
        normal_scale: ir.normal_scale,
        emissive: ir.emissive,
        emissive_texture: name(&ir.emissive_texture),
        alpha_mode: match ir.alpha_mode {
            AlphaMode::Opaque => PbrAlphaMode::Opaque,
            AlphaMode::Mask(cutoff) => PbrAlphaMode::Mask(cutoff),
            AlphaMode::Blend => PbrAlphaMode::Blend,
        },
        double_sided: ir.double_sided,
    }
}

/// Uploads a scene's embedded 8-bit textures to the material runtime as `<file>/texture<i>`.
fn upload_textures(file: &str, scene: &SceneIr, runtime: &SharedRuntime) {
    let Ok(mut rt) = runtime.lock() else {
        return;
    };
    for (i, texture) in scene.textures.iter().enumerate() {
        if let TextureSource::Embedded(image) = &texture.source {
            if let Pixels::Rgba8(rgba) = &image.pixels {
                let key = format!("{file}/texture{i}");
                if let Err(e) = rt.upload_texture(key, image.width, image.height, rgba, image.srgb)
                {
                    eprintln!("sky-pool-drop: texture {i} of {file}: {e}");
                }
            }
        }
    }
}

/// How to colour a figure: by the file's materials, or by Troy's bands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Materials,
    Troy,
}

/// Linear colours from sRGB hex.
pub fn srgb(hex: u32) -> [f32; 4] {
    let c = |v: u32| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [c((hex >> 16) & 255), c((hex >> 8) & 255), c(hex & 255), 1.0]
}

/// Troy's bands in the bind pose: boots, shorts, singlet, skin.
const BOOTS: u32 = 0x3a2a1e;
const SHORTS: u32 = 0x1f2a4a;
pub const HI_VIS: u32 = 0xff7a1a;
const SKIN: u32 = 0xc89474;
const HAIR: u32 = 0x2a1f18;

fn band(y: f32, x: f32) -> u32 {
    if y < 0.13 {
        BOOTS
    } else if (0.6..1.0).contains(&y) && x.abs() < 0.26 {
        SHORTS
    } else if (1.0..1.47).contains(&y) && x.abs() < 0.23 {
        HI_VIS
    } else {
        SKIN
    }
}

fn invert3(m: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 {
        return None;
    }
    let d = 1.0 / det;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * d,
        ],
    ])
}

/// A joint's bind position from its inverse bind matrix (column-major).
fn bind_position(inverse_bind: &[[f32; 4]; 4]) -> Option<[f32; 3]> {
    // Row-major 3x3 of the linear part, then p = -A^-1 t.
    let a = [
        [inverse_bind[0][0], inverse_bind[1][0], inverse_bind[2][0]],
        [inverse_bind[0][1], inverse_bind[1][1], inverse_bind[2][1]],
        [inverse_bind[0][2], inverse_bind[1][2], inverse_bind[2][2]],
    ];
    let t = [inverse_bind[3][0], inverse_bind[3][1], inverse_bind[3][2]];
    let inv = invert3(a)?;
    Some(std::array::from_fn(|r| {
        -(inv[r][0] * t[0] + inv[r][1] * t[1] + inv[r][2] * t[2])
    }))
}

/// For each arm: the shoulder pivot and every joint index of the arm.
fn arms(scene: &SceneIr) -> Vec<([f32; 3], Vec<u16>)> {
    let Some(skin) = scene.skins.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, joint) in skin.joints.iter().enumerate() {
        let name = joint.name.to_ascii_lowercase().replace(['_', '.'], "");
        if name != "upperarml" && name != "upperarmr" {
            continue;
        }
        let Some(pivot) = skin.inverse_bind.get(i).and_then(bind_position) else {
            continue;
        };
        let mut set = vec![i as u16];
        // Parents come before children, so one pass collects every descendant.
        for (j, other) in skin.joints.iter().enumerate().skip(i + 1) {
            if other.parent.is_some_and(|p| set.contains(&(p as u16))) {
                set.push(j as u16);
            }
        }
        out.push((pivot, set));
    }
    out
}

/// Lowers the arms of a T-posed mesh by `angle` radians, weighted by the arm joints' skin
/// weights, so a bind pose reads as standing.
fn lower_arms(scene: &SceneIr, m: &mut Merged, angle: f32) {
    let Merged {
        positions,
        normals,
        joints,
        weights,
        ..
    } = m;
    for (pivot, set) in arms(scene) {
        // The arm points along +x or -x; turn it down about z.
        let a = if pivot[0] >= 0.0 { -angle } else { angle };
        let (s, c) = a.sin_cos();
        let rot = |v: [f32; 3]| [c * v[0] - s * v[1], s * v[0] + c * v[1], v[2]];
        for (v, (p, n)) in positions.iter_mut().zip(normals.iter_mut()).enumerate() {
            let w: f32 = (0..4)
                .filter(|k| set.contains(&joints[v][*k]))
                .map(|k| weights[v][k])
                .sum();
            if w <= 0.0 {
                continue;
            }
            let rel = [p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]];
            let r = rot(rel);
            for k in 0..3 {
                p[k] += w * (pivot[k] + r[k] - p[k]);
            }
            let rn = rot(*n);
            for k in 0..3 {
                n[k] += w * (rn[k] - n[k]);
            }
        }
    }
}

/// Every mesh of a scene in one list, in the bind pose, with joints renumbered to the first
/// skin's. Unskinned meshes are placed by their node.
struct Merged {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    /// Triangles with their glTF material.
    tris: Vec<(Option<u32>, [u32; 3])>,
}

fn merge(scene: &SceneIr) -> Merged {
    let mut m = Merged {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        joints: Vec::new(),
        weights: Vec::new(),
        tris: Vec::new(),
    };
    let first_skin = scene.skins.first();
    for (index, mesh) in scene.meshes.iter().enumerate() {
        let node = scene
            .nodes
            .iter()
            .position(|n| n.mesh == Some(index as u32));
        let skin = node.and_then(|n| scene.nodes[n].skin);
        let skinned = skin.is_some()
            && mesh.joints.len() == mesh.positions.len()
            && mesh.weights.len() == mesh.positions.len();
        // This skin's joint i is the first skin's joint remap[i], matched by name.
        let remap: Vec<u16> = match (skin.and_then(|k| scene.skins.get(k as usize)), first_skin) {
            (Some(own), Some(first)) => own
                .joints
                .iter()
                .map(|j| {
                    first
                        .joints
                        .iter()
                        .position(|f| f.name == j.name)
                        .unwrap_or(0) as u16
                })
                .collect(),
            _ => Vec::new(),
        };
        let place = match node {
            Some(n) if !skinned => Some(scene.world_matrix(n as u32)),
            _ => None,
        };
        let base = m.positions.len() as u32;
        for v in 0..mesh.positions.len() {
            let mut p = mesh.positions[v];
            let mut n = mesh.normals.get(v).copied().unwrap_or([0.0, 1.0, 0.0]);
            if let Some(w) = place {
                // Column-major: w[c][r].
                p = std::array::from_fn(|r| {
                    w[0][r] * p[0] + w[1][r] * p[1] + w[2][r] * p[2] + w[3][r]
                });
                n = std::array::from_fn(|r| w[0][r] * n[0] + w[1][r] * n[1] + w[2][r] * n[2]);
            }
            m.positions.push(p);
            m.normals.push(n);
            m.uvs.push(mesh.uv0.get(v).copied().unwrap_or([0.0, 0.0]));
            if skinned {
                let j = mesh.joints[v];
                m.joints
                    .push(j.map(|i| remap.get(i as usize).copied().unwrap_or(i)));
                m.weights.push(mesh.weights[v]);
            } else {
                m.joints.push([0; 4]);
                m.weights.push([0.0; 4]);
            }
        }
        let submeshes: Vec<(u32, u32, Option<u32>)> = if mesh.submeshes.is_empty() {
            vec![(0, mesh.indices.len() as u32, None)]
        } else {
            mesh.submeshes
                .iter()
                .map(|s| (s.first_index, s.index_count, s.material))
                .collect()
        };
        for (first, count, material) in submeshes {
            let range = first as usize..(first + count) as usize;
            for tri in mesh.indices[range].as_chunks::<3>().0 {
                m.tris.push((material, tri.map(|i| i + base)));
            }
        }
    }
    m
}

/// How a figure is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    /// The bind pose with the arms lowered and the feet moved to y = 0, for a static mesh.
    Standing,
    /// The bind pose as authored, with joints and weights kept, for GPU skinning.
    Skinned,
}

/// Reads every mesh of a figure in the bind pose and splits it by colour. `feet_y` of the
/// result is the lowest point, which a skinned figure is placed by.
pub fn load_figure(
    path: &Path,
    tint: Tint,
    pose: Pose,
    runtime: &SharedRuntime,
) -> Result<(Vec<FigurePart>, f32), AssetError> {
    let read = |p: &Path| {
        std::fs::read(p).map_err(|e| {
            AssetError::Io(IoError::Read {
                path: p.display().to_string(),
                message: e.to_string(),
            })
        })
    };
    let bytes = read(path)?;
    let name = path.to_string_lossy().to_string();
    let scene = import_gltf_scene(&name, &bytes, &mut |rel: &str| {
        read(&path.with_file_name(rel))
    })?;
    if scene.meshes.is_empty() {
        return Err(AssetError::Gltf("the file has no mesh".into()));
    }
    let file = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().to_string());
    if tint == Tint::Materials {
        upload_textures(&file, &scene, runtime);
    }
    let mut merged = merge(&scene);
    if pose == Pose::Standing {
        lower_arms(&scene, &mut merged, 1.25);
    }
    let min_y = merged
        .positions
        .iter()
        .map(|p| p[1])
        .fold(f32::INFINITY, f32::min);
    if pose == Pose::Standing {
        // Feet on the ground.
        for p in &mut merged.positions {
            p[1] -= min_y;
        }
    }
    let Merged {
        positions,
        normals,
        uvs,
        joints,
        weights,
        tris,
    } = merged;
    let mut parts: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut push = |key: u32, tri: [u32; 3]| match parts.iter_mut().find(|(k, _)| *k == key) {
        Some((_, list)) => list.extend(tri),
        None => parts.push((key, tri.to_vec())),
    };
    for (material, tri) in tris {
        let material_name = material
            .and_then(|m| scene.materials.get(m as usize))
            .map(|m| m.name.to_ascii_lowercase())
            .unwrap_or_default();
        let key = match tint {
            Tint::Troy => {
                if material_name.contains("hair") || material_name.contains("eye") {
                    HAIR
                } else {
                    // Bands are measured from the feet.
                    let c = tri.map(|i| positions[i as usize]);
                    let y = (c[0][1] + c[1][1] + c[2][1]) / 3.0
                        - if pose == Pose::Skinned { min_y } else { 0.0 };
                    let x = (c[0][0] + c[1][0] + c[2][0]) / 3.0;
                    band(y, x)
                }
            }
            Tint::Materials => 0x1000000 + material.unwrap_or(0),
        };
        push(key, tri);
    }
    let skinned = pose == Pose::Skinned;
    let parts = parts
        .into_iter()
        .map(|(key, indices)| {
            let (name, material) = if key >= 0x1000000 {
                let index = (key - 0x1000000) as usize;
                let material = scene.materials.get(index).map_or_else(
                    || super::world_view::tint([0.7, 0.7, 0.7, 1.0], 0.8),
                    |m| pbr_from_gltf(&file, m),
                );
                (format!("{file}.{index}"), material)
            } else {
                (
                    format!("{file}.{key:06x}"),
                    super::world_view::tint(srgb(key), 0.8),
                )
            };
            // Each part keeps only the vertices it uses.
            let mut remap = vec![u32::MAX; positions.len()];
            let mut part = MeshData::default();
            let mut out = Vec::with_capacity(indices.len());
            for i in indices {
                let slot = &mut remap[i as usize];
                if *slot == u32::MAX {
                    *slot = part.positions.len() as u32;
                    part.positions.push(positions[i as usize]);
                    part.normals.push(normals[i as usize]);
                    part.uvs.push(uvs[i as usize]);
                    if skinned {
                        part.joints.push(joints[i as usize]);
                        part.weights.push(weights[i as usize]);
                    }
                }
                out.push(*slot);
            }
            part.indices = out;
            FigurePart {
                name,
                mesh: part,
                material,
            }
        })
        .collect();
    Ok((parts, min_y))
}
