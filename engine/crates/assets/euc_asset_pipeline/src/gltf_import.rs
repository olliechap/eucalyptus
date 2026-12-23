//! glTF 2.0 import (`.gltf` with embedded or external buffers, and `.glb`) into [`SceneIr`].
//!
//! The `gltf` crate parses and validates the JSON. Accessor data is read here with checked
//! offsets: every count is checked against the bytes its buffer view holds before anything is
//! allocated, so a hostile file errors instead of exhausting memory.

use std::collections::BTreeMap;

use gltf::accessor::{DataType, Dimensions};
use gltf::animation::{Interpolation as GltfInterpolation, Property};
use gltf::mesh::{Mode, Semantic};

use crate::ir::{
    AlphaMode, AnimChannelIr, AnimPath, AnimationIr, Interpolation, JointIr, MaterialIr, MeshIr,
    MorphTargetIr, NodeIr, SceneIr, SceneTexture, SkeletonIr, Submesh, TextureIr, TextureRef,
    TextureSource, TextureUsage, Transform,
};
use crate::raster::ImageBudget;
use crate::{mesh, AssetError};

/// Largest accessor without a buffer view (all zeros, or sparse only), in bytes.
const MAX_VIEWLESS_BYTES: usize = 64 << 20;
/// Most bytes a scene's morph targets take as imported (24 a vertex and target): a face rig of
/// 100,000 vertices and 256 targets fits. Targets may share one accessor, or have none of their
/// own bytes, so a small file could otherwise ask for any amount.
const MAX_MORPH_BYTES: usize = 1 << 30;

fn err(message: impl Into<String>) -> AssetError {
    AssetError::Gltf(message.into())
}

/// Imports a glTF or GLB file at content-relative `path`.
///
/// `read` returns the bytes of another content file (an external buffer), by content-relative
/// path. External images are not read: they become [`TextureSource::External`] references to
/// their own assets.
pub fn import_gltf_scene(
    path: &str,
    bytes: &[u8],
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<SceneIr, AssetError> {
    import_gltf_scene_within(path, bytes, read, crate::MAX_SCENE_IMAGE_BYTES)
}

/// [`import_gltf_scene`] with the scene's embedded images held to `max_image_bytes` decoded
/// bytes in all; a scene over it is refused (APIPE-24).
pub fn import_gltf_scene_within(
    path: &str,
    bytes: &[u8],
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
    max_image_bytes: u64,
) -> Result<SceneIr, AssetError> {
    let images = ImageBudget::new(max_image_bytes);
    let gltf = parse(bytes)?;
    let doc = &gltf.document;
    let mut scene = SceneIr {
        name: stem(path),
        ..SceneIr::default()
    };

    // Buffers.
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for buffer in doc.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Bin => gltf
                .blob
                .clone()
                .ok_or_else(|| err("a buffer names the GLB binary chunk, which is missing"))?,
            gltf::buffer::Source::Uri(uri) if uri.starts_with("data:") => decode_data_uri(uri)?,
            gltf::buffer::Source::Uri(uri) => {
                let rel = join_gltf_uri(path, &percent_decode(uri)?)?;
                let data = read(&rel)?;
                scene.references.push(rel);
                data
            }
        };
        if data.len() < buffer.length() {
            return Err(err(format!(
                "buffer {} is {} bytes; byteLength says {}",
                buffer.index(),
                data.len(),
                buffer.length()
            )));
        }
        buffers.push(data);
    }
    let reader = Accessors { buffers: &buffers };

    // Nodes and hierarchy.
    let node_count = doc.nodes().count();
    let mut nodes: Vec<NodeIr> = Vec::with_capacity(node_count);
    for node in doc.nodes() {
        let (translation, rotation, scale) = node.transform().decomposed();
        nodes.push(NodeIr {
            name: node
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("node{}", node.index())),
            parent: None,
            children: node.children().map(|c| c.index() as u32).collect(),
            transform: Transform {
                translation,
                rotation: crate::ir::normalize4(rotation),
                scale,
            },
            mesh: node.mesh().map(|m| m.index() as u32),
            skin: node.skin().map(|s| s.index() as u32),
        });
    }
    for index in 0..nodes.len() {
        for child in nodes[index].children.clone() {
            let slot = &mut nodes[child as usize].parent;
            if slot.is_some() || child as usize == index {
                return Err(err(format!("node {child} has more than one parent")));
            }
            *slot = Some(index as u32);
        }
    }
    for start in 0..nodes.len() {
        let (mut at, mut steps) = (Some(start as u32), 0);
        while let Some(index) = at {
            steps += 1;
            if steps > nodes.len() {
                return Err(err("the node hierarchy has a cycle"));
            }
            at = nodes[index as usize].parent;
        }
    }
    let roots: Vec<u32> = match doc.default_scene().or_else(|| doc.scenes().next()) {
        Some(s) => s.nodes().map(|n| n.index() as u32).collect(),
        None => (0..nodes.len() as u32)
            .filter(|n| nodes[*n as usize].parent.is_none())
            .collect(),
    };
    scene.nodes = nodes;
    scene.roots = roots;

    // Textures are added when a material slot first uses them.
    let mut textures = TextureTable {
        images,
        ..TextureTable::default()
    };

    // Materials.
    for material in doc.materials() {
        let pbr = material.pbr_metallic_roughness();
        let mut slot = |info: Option<(gltf::Texture<'_>, u32)>, usage| {
            info.and_then(|(texture, uv_set)| {
                textures
                    .use_texture(&texture, usage, path, &buffers, &mut scene.warnings)
                    .map(|index| TextureRef {
                        texture: index,
                        uv_set,
                    })
            })
        };
        let base_color_texture = slot(
            pbr.base_color_texture()
                .map(|i| (i.texture(), i.tex_coord())),
            TextureUsage::Color,
        );
        let metallic_roughness_texture = slot(
            pbr.metallic_roughness_texture()
                .map(|i| (i.texture(), i.tex_coord())),
            TextureUsage::Linear,
        );
        let normal = material.normal_texture();
        let normal_texture = slot(
            normal.as_ref().map(|n| (n.texture(), n.tex_coord())),
            TextureUsage::Normal,
        );
        let occlusion = material.occlusion_texture();
        let occlusion_texture = slot(
            occlusion.as_ref().map(|o| (o.texture(), o.tex_coord())),
            TextureUsage::Linear,
        );
        let emissive_texture = slot(
            material
                .emissive_texture()
                .map(|i| (i.texture(), i.tex_coord())),
            TextureUsage::Color,
        );
        scene.materials.push(MaterialIr {
            name: material
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("material{}", material.index().unwrap_or(0))),
            base_color: pbr.base_color_factor(),
            base_color_texture,
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            metallic_roughness_texture,
            normal_texture,
            normal_scale: normal.as_ref().map(|n| n.scale()).unwrap_or(1.0),
            occlusion_texture,
            occlusion_strength: occlusion.as_ref().map(|o| o.strength()).unwrap_or(1.0),
            emissive: material.emissive_factor(),
            emissive_texture,
            alpha_mode: match material.alpha_mode() {
                gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
                gltf::material::AlphaMode::Mask => {
                    AlphaMode::Mask(material.alpha_cutoff().unwrap_or(0.5))
                }
                gltf::material::AlphaMode::Blend => AlphaMode::Blend,
            },
            double_sided: material.double_sided(),
        });
    }
    // A scene whose embedded images went over their budget fails, not just the texture.
    textures.images.check()?;
    scene.textures = textures.textures;
    scene.references.extend(textures.external_paths);

    // Meshes.
    let mut morph_bytes = 0usize;
    for gmesh in doc.meshes() {
        let name = gmesh
            .name()
            .map(str::to_string)
            .unwrap_or_else(|| format!("mesh{}", gmesh.index()));
        let mut out = MeshIr {
            name: name.clone(),
            ..MeshIr::default()
        };
        let mut any_uv0 = false;
        let mut any_uv1 = false;
        let mut any_color = false;
        let mut any_skin = false;
        let mut parts = Vec::new();
        for primitive in gmesh.primitives() {
            match read_primitive(&reader, &primitive, &mut morph_bytes)? {
                Some(part) => {
                    any_uv0 |= !part.uv0.is_empty();
                    any_uv1 |= !part.uv1.is_empty();
                    any_color |= !part.colors.is_empty();
                    any_skin |= !part.joints.is_empty();
                    parts.push((part, primitive.material().index().map(|m| m as u32)));
                }
                None => scene.warnings.push(format!(
                    "{name}: primitive {} skipped (points or lines)",
                    primitive.index()
                )),
            }
        }
        out.morph_targets = empty_morph_targets(&gmesh, &parts, &mut scene.warnings);
        add_morph_vertices(&mut out.morph_targets, &parts);
        for (part, material) in parts {
            append_part(
                &mut out, part, material, any_uv0, any_uv1, any_color, any_skin,
            );
        }
        out.validate()?;
        scene.meshes.push(out);
    }

    // Skins.
    for skin in doc.skins() {
        let gltf_joints: Vec<u32> = skin.joints().map(|n| n.index() as u32).collect();
        let inverse_bind: Vec<[[f32; 4]; 4]> = match skin.inverse_bind_matrices() {
            Some(accessor) => {
                let mats = reader.mat4(&accessor)?;
                if mats.len() < gltf_joints.len() {
                    return Err(err(format!(
                        "skin {} has fewer inverse bind matrices than joints",
                        skin.index()
                    )));
                }
                mats
            }
            None => vec![Transform::IDENTITY.to_matrix(); gltf_joints.len()],
        };
        let (skeleton, remap) = build_skeleton(
            skin.name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("skin{}", skin.index())),
            &scene.nodes,
            &gltf_joints,
            &inverse_bind,
        );
        // Mesh joint indices follow the skin's joint order; reorder them to match.
        let skin_index = skin.index() as u32;
        let mut done = BTreeMap::new();
        for node in &scene.nodes {
            let (Some(mesh_index), Some(node_skin)) = (node.mesh, node.skin) else {
                continue;
            };
            if node_skin != skin_index {
                continue;
            }
            if let Some(previous) = done.insert(mesh_index, skin_index) {
                if previous != skin_index {
                    scene
                        .warnings
                        .push(format!("mesh {mesh_index} is skinned by two skins"));
                }
                continue;
            }
            let mesh = &mut scene.meshes[mesh_index as usize];
            for joints in &mut mesh.joints {
                for joint in joints.iter_mut() {
                    *joint = remap.get(*joint as usize).copied().unwrap_or(0) as u16;
                }
            }
        }
        scene.skins.push(skeleton);
    }

    // Animations.
    for animation in doc.animations() {
        let mut clip = AnimationIr {
            name: animation
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("animation{}", animation.index())),
            ..AnimationIr::default()
        };
        for channel in animation.channels() {
            let sampler = channel.sampler();
            let times = reader.scalar_f32(&sampler.input())?;
            if times.windows(2).any(|w| w[1] < w[0]) || times.iter().any(|t| !t.is_finite()) {
                return Err(err("animation key times must be finite and increasing"));
            }
            let interpolation = match sampler.interpolation() {
                GltfInterpolation::Step => Interpolation::Step,
                GltfInterpolation::Linear => Interpolation::Linear,
                GltfInterpolation::CubicSpline => Interpolation::CubicSpline,
            };
            let path = match channel.target().property() {
                Property::Translation => AnimPath::Translation,
                Property::Rotation => AnimPath::Rotation,
                Property::Scale => AnimPath::Scale,
                Property::MorphTargetWeights => AnimPath::Weights,
            };
            let values = reader.flat_f32(&sampler.output())?;
            let per_key_mult = if interpolation == Interpolation::CubicSpline {
                3
            } else {
                1
            };
            let components = match path {
                AnimPath::Weights => {
                    let denom = times.len() * per_key_mult;
                    if denom == 0 || values.len() % denom != 0 {
                        return Err(err("morph weight output does not match its keys"));
                    }
                    values.len() / denom
                }
                other => other.components(),
            };
            if values.len() != times.len() * per_key_mult * components {
                return Err(err(format!(
                    "{}: channel output has {} values for {} keys",
                    clip.name,
                    values.len(),
                    times.len()
                )));
            }
            clip.duration = clip.duration.max(times.last().copied().unwrap_or(0.0));
            clip.channels.push(AnimChannelIr {
                node: channel.target().node().index() as u32,
                path,
                interpolation,
                times,
                values,
                components: components as u32,
            });
        }
        scene.animations.push(clip);
    }

    scene.references.sort();
    scene.references.dedup();
    Ok(scene)
}

/// Parses and validates the document. Missing `min`/`max` on POSITION accessors is allowed;
/// many exporters leave them out and the bounds are recomputed anyway.
fn parse(bytes: &[u8]) -> Result<gltf::Gltf, AssetError> {
    use gltf::json::validation::{Error as Invalid, Validate};
    let gltf = gltf::Gltf::from_slice_without_validation(bytes).map_err(|e| err(e.to_string()))?;
    let root = gltf.document.as_json();
    // gltf-json's own check indexes a primitive's POSITION accessor without a bounds check, so
    // an out-of-range index is refused here first.
    for (m, mesh) in root.meshes.iter().enumerate() {
        for (p, primitive) in mesh.primitives.iter().enumerate() {
            for (semantic, index) in &primitive.attributes {
                if index.value() >= root.accessors.len() {
                    return Err(err(format!(
                        "meshes[{m}].primitives[{p}].attributes: {semantic:?} names accessor {} of {}",
                        index.value(),
                        root.accessors.len()
                    )));
                }
            }
        }
    }
    let mut errors = Vec::new();
    root.validate(root, gltf::json::Path::new, &mut |path, error| {
        errors.push((path(), error))
    });
    errors.retain(|(path, error)| {
        !(matches!(error, Invalid::Missing)
            && (path.as_str().ends_with(".min") || path.as_str().ends_with(".max")))
    });
    match errors.first() {
        Some((path, error)) => Err(err(format!("{}: {error}", path.as_str()))),
        None => Ok(gltf),
    }
}

/// Packs a glTF JSON document and its binary buffer into a GLB container.
pub fn make_glb(json: &[u8], bin: &[u8]) -> Vec<u8> {
    let pad = |n: usize| n.div_ceil(4) * 4;
    let (json_len, bin_len) = (pad(json.len()), pad(bin.len()));
    let total = 12 + 8 + json_len + if bin.is_empty() { 0 } else { 8 + bin_len };
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((json_len as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.resize(20 + json_len, b' ');
    if !bin.is_empty() {
        out.extend((bin_len as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out.resize(total, 0);
    }
    out
}

/// Joints in parent-before-child order, and the map from glTF joint index to the new index.
pub(crate) fn build_skeleton(
    name: String,
    nodes: &[NodeIr],
    joints: &[u32],
    inverse_bind: &[[[f32; 4]; 4]],
) -> (SkeletonIr, Vec<u32>) {
    let in_skin: BTreeMap<u32, usize> = joints.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let joint_parent = |node: u32| -> Option<u32> {
        let mut at = nodes.get(node as usize).and_then(|n| n.parent);
        let mut steps = 0;
        while let Some(p) = at {
            steps += 1;
            if steps > nodes.len() {
                return None;
            }
            if in_skin.contains_key(&p) {
                return Some(p);
            }
            at = nodes.get(p as usize).and_then(|n| n.parent);
        }
        None
    };
    let depth = |node: u32| -> usize {
        let mut d = 0;
        let mut at = joint_parent(node);
        while let Some(p) = at {
            d += 1;
            if d > joints.len() {
                break;
            }
            at = joint_parent(p);
        }
        d
    };
    let mut order: Vec<usize> = (0..joints.len()).collect();
    order.sort_by_key(|i| (depth(joints[*i]), *i));
    let mut remap = vec![0u32; joints.len()];
    for (new, old) in order.iter().enumerate() {
        remap[*old] = new as u32;
    }
    let skeleton = SkeletonIr {
        name,
        joints: order
            .iter()
            .map(|old| {
                let node = joints[*old];
                JointIr {
                    name: nodes
                        .get(node as usize)
                        .map(|n| n.name.clone())
                        .unwrap_or_default(),
                    parent: joint_parent(node).map(|p| remap[in_skin[&p]]),
                    rest: nodes
                        .get(node as usize)
                        .map(|n| n.transform)
                        .unwrap_or_default(),
                    node,
                }
            })
            .collect(),
        inverse_bind: order.iter().map(|old| inverse_bind[*old]).collect(),
    };
    (skeleton, remap)
}

/// The mesh's morph targets with no vertices yet: as many as its primitive with the most has,
/// named by `extras.targetNames` (on the mesh, where Blender and most tools write it, or on a
/// primitive), else `target<i>`.
fn empty_morph_targets(
    gmesh: &gltf::Mesh<'_>,
    parts: &[(Part, Option<u32>)],
    warnings: &mut Vec<String>,
) -> Vec<MorphTargetIr> {
    let count = parts.iter().map(|(p, _)| p.morphs.len()).max().unwrap_or(0);
    if count == 0 {
        return Vec::new();
    }
    let mesh_name = gmesh.name().unwrap_or("mesh");
    if parts.iter().any(|(p, _)| p.morphs.len() != count) {
        warnings.push(format!(
            "{mesh_name}: its primitives have different numbers of morph targets; a missing one \
             moves nothing"
        ));
    }
    if gmesh.weights().is_some_and(|w| w.iter().any(|w| *w != 0.0)) {
        warnings.push(format!(
            "{mesh_name}: its default morph weights are not imported; every target starts at 0"
        ));
    }
    let names = target_names(gmesh.extras())
        .or_else(|| gmesh.primitives().find_map(|p| target_names(p.extras())))
        .unwrap_or_default();
    (0..count)
        .map(|i| MorphTargetIr {
            name: names
                .get(i)
                .cloned()
                .flatten()
                .unwrap_or_else(|| format!("target{i}")),
            ..MorphTargetIr::default()
        })
        .collect()
}

/// `targetNames` of an `extras` object; `None` when it has none. An entry that is not a
/// non-empty string is `None`, so the names after it keep their places.
fn target_names(extras: &gltf::json::Extras) -> Option<Vec<Option<String>>> {
    let value: serde_json::Value = serde_json::from_str(extras.as_ref()?.get()).ok()?;
    let names = value.get("targetNames")?.as_array()?;
    Some(
        names
            .iter()
            .map(|n| n.as_str().filter(|n| !n.is_empty()).map(str::to_string))
            .collect(),
    )
}

/// Appends every part's offsets to the mesh's targets, in the order [`append_part`] appends the
/// vertices. A part without a target gets zeros; a target has normal offsets when any part does.
fn add_morph_vertices(targets: &mut [MorphTargetIr], parts: &[(Part, Option<u32>)]) {
    for (i, target) in targets.iter_mut().enumerate() {
        let of = |part: &Part| part.morphs.get(i).map(|m| m.normals.len()).unwrap_or(0);
        let any_normals = parts.iter().any(|(part, _)| of(part) > 0);
        for (part, _) in parts {
            let n = part.positions.len();
            let add = |out: &mut Vec<[f32; 3]>, from: Option<&Vec<[f32; 3]>>| match from {
                Some(from) if !from.is_empty() => out.extend(from),
                _ => out.extend(std::iter::repeat_n([0.0; 3], n)),
            };
            let morph = part.morphs.get(i);
            add(&mut target.deltas, morph.map(|m| &m.positions));
            if any_normals {
                add(&mut target.normal_deltas, morph.map(|m| &m.normals));
            }
        }
    }
}

/// One morph target of a primitive: offsets per vertex, each empty when the file gives none.
#[derive(Default)]
pub(crate) struct PartMorph {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

/// One primitive's vertex streams, triangulated.
pub(crate) struct Part {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub uv0: Vec<[f32; 2]>,
    pub uv1: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub morphs: Vec<PartMorph>,
    pub indices: Vec<u32>,
}

fn read_primitive(
    reader: &Accessors<'_>,
    primitive: &gltf::Primitive<'_>,
    morph_bytes: &mut usize,
) -> Result<Option<Part>, AssetError> {
    let positions = match primitive.get(&Semantic::Positions) {
        Some(a) => reader.vec3(&a)?,
        None => return Err(err("a primitive has no POSITION")),
    };
    let n = positions.len();
    let check = |len: usize, what: &str| {
        if len == n {
            Ok(())
        } else {
            Err(err(format!("{what} has {len} entries for {n} positions")))
        }
    };
    let mut part = Part {
        positions,
        normals: Vec::new(),
        tangents: Vec::new(),
        uv0: Vec::new(),
        uv1: Vec::new(),
        colors: Vec::new(),
        joints: Vec::new(),
        weights: Vec::new(),
        morphs: Vec::new(),
        indices: Vec::new(),
    };
    if let Some(a) = primitive.get(&Semantic::Normals) {
        part.normals = reader.vec3(&a)?;
        check(part.normals.len(), "NORMAL")?;
    }
    if let Some(a) = primitive.get(&Semantic::Tangents) {
        part.tangents = reader.vec4(&a)?;
        check(part.tangents.len(), "TANGENT")?;
    }
    if let Some(a) = primitive.get(&Semantic::TexCoords(0)) {
        part.uv0 = reader.vec2(&a)?;
        check(part.uv0.len(), "TEXCOORD_0")?;
    }
    if let Some(a) = primitive.get(&Semantic::TexCoords(1)) {
        part.uv1 = reader.vec2(&a)?;
        check(part.uv1.len(), "TEXCOORD_1")?;
    }
    if let Some(a) = primitive.get(&Semantic::Colors(0)) {
        part.colors = reader.color(&a)?;
        check(part.colors.len(), "COLOR_0")?;
    }
    if let (Some(j), Some(w)) = (
        primitive.get(&Semantic::Joints(0)),
        primitive.get(&Semantic::Weights(0)),
    ) {
        part.joints = reader.joints(&j)?;
        part.weights = reader.vec4(&w)?;
        check(part.joints.len(), "JOINTS_0")?;
        check(part.weights.len(), "WEIGHTS_0")?;
        for weights in &mut part.weights {
            let sum: f32 = weights.iter().sum();
            if sum > 1e-6 && sum.is_finite() {
                for w in weights.iter_mut() {
                    *w /= sum;
                }
            } else {
                *weights = [1.0, 0.0, 0.0, 0.0];
            }
        }
    }
    // Every target is counted before any is read.
    *morph_bytes = n
        .checked_mul(24)
        .and_then(|bytes| bytes.checked_mul(primitive.morph_targets().count()))
        .and_then(|bytes| morph_bytes.checked_add(bytes))
        .filter(|total| *total <= MAX_MORPH_BYTES)
        .ok_or_else(|| err("the scene's morph targets are too large"))?;
    for target in primitive.morph_targets() {
        let mut morph = PartMorph::default();
        if let Some(a) = target.positions() {
            morph.positions = reader.vec3(&a)?;
            check(morph.positions.len(), "a morph target's POSITION")?;
        }
        if let Some(a) = target.normals() {
            morph.normals = reader.vec3(&a)?;
            check(morph.normals.len(), "a morph target's NORMAL")?;
        }
        part.morphs.push(morph);
    }
    let raw: Vec<u32> = match primitive.indices() {
        Some(a) => reader.indices(&a)?,
        None => (0..n as u32).collect(),
    };
    if raw.iter().any(|i| *i as usize >= n) {
        return Err(err("index past the last position"));
    }
    part.indices = match primitive.mode() {
        Mode::Triangles => raw[..raw.len() / 3 * 3].to_vec(),
        Mode::TriangleStrip => strip_to_list(&raw),
        Mode::TriangleFan => fan_to_list(&raw),
        _ => return Ok(None),
    };
    if part.normals.is_empty() {
        part.normals = mesh::generate_normals(&part.positions, &part.indices);
    }
    if part.tangents.is_empty() && !part.uv0.is_empty() {
        // Each side of a mirrored UV seam gets its own vertices, so each can carry its sign.
        let copies = mesh::split_mirrored_vertices(&part.uv0, &mut part.indices);
        mesh::push_copies(&mut part.positions, &copies);
        mesh::push_copies(&mut part.normals, &copies);
        mesh::push_copies(&mut part.uv0, &copies);
        mesh::push_copies(&mut part.uv1, &copies);
        mesh::push_copies(&mut part.colors, &copies);
        mesh::push_copies(&mut part.joints, &copies);
        mesh::push_copies(&mut part.weights, &copies);
        for morph in &mut part.morphs {
            mesh::push_copies(&mut morph.positions, &copies);
            mesh::push_copies(&mut morph.normals, &copies);
        }
        part.tangents =
            mesh::generate_tangents(&part.positions, &part.normals, &part.uv0, &part.indices);
    }
    Ok(Some(part))
}

/// Appends a primitive to a mesh, filling streams other primitives have with defaults.
pub(crate) fn append_part(
    out: &mut MeshIr,
    part: Part,
    material: Option<u32>,
    any_uv0: bool,
    any_uv1: bool,
    any_color: bool,
    any_skin: bool,
) {
    let base = out.positions.len() as u32;
    let n = part.positions.len();
    let first_index = out.indices.len() as u32;
    out.positions.extend(part.positions);
    out.normals.extend(part.normals);
    if any_uv0 {
        if part.uv0.is_empty() {
            out.uv0.extend(std::iter::repeat_n([0.0; 2], n));
            out.tangents
                .extend(std::iter::repeat_n([1.0, 0.0, 0.0, 1.0], n));
        } else {
            out.uv0.extend(part.uv0);
            out.tangents.extend(part.tangents);
        }
    }
    if any_uv1 {
        if part.uv1.is_empty() {
            out.uv1.extend(std::iter::repeat_n([0.0; 2], n));
        } else {
            out.uv1.extend(part.uv1);
        }
    }
    if any_color {
        if part.colors.is_empty() {
            out.colors.extend(std::iter::repeat_n([1.0; 4], n));
        } else {
            out.colors.extend(part.colors);
        }
    }
    if any_skin {
        if part.joints.is_empty() {
            out.joints.extend(std::iter::repeat_n([0; 4], n));
            out.weights
                .extend(std::iter::repeat_n([1.0, 0.0, 0.0, 0.0], n));
        } else {
            out.joints.extend(part.joints);
            out.weights.extend(part.weights);
        }
    }
    let count = part.indices.len() as u32;
    out.indices
        .extend(part.indices.into_iter().map(|i| i + base));
    out.submeshes.push(Submesh {
        first_index,
        index_count: count,
        material,
    });
}

fn strip_to_list(strip: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(strip.len().saturating_sub(2) * 3);
    for i in 2..strip.len() {
        let (a, b, c) = (strip[i - 2], strip[i - 1], strip[i]);
        if i % 2 == 0 {
            out.extend([a, b, c]);
        } else {
            out.extend([b, a, c]);
        }
    }
    out
}

fn fan_to_list(fan: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(fan.len().saturating_sub(2) * 3);
    for i in 2..fan.len() {
        out.extend([fan[0], fan[i - 1], fan[i]]);
    }
    out
}

#[derive(Default)]
struct TextureTable {
    /// glTF texture index -> scene texture index (None when it could not be used).
    by_gltf: BTreeMap<usize, Option<u32>>,
    textures: Vec<SceneTexture>,
    external_paths: Vec<String>,
    /// The scene's decoded-pixel budget for embedded images (APIPE-24).
    images: ImageBudget,
}

impl TextureTable {
    fn use_texture(
        &mut self,
        texture: &gltf::Texture<'_>,
        usage: TextureUsage,
        gltf_path: &str,
        buffers: &[Vec<u8>],
        warnings: &mut Vec<String>,
    ) -> Option<u32> {
        if let Some(known) = self.by_gltf.get(&texture.index()) {
            if let Some(index) = known {
                let existing = &self.textures[*index as usize];
                if existing.usage != usage {
                    warnings.push(format!(
                        "texture {} is used as {} and {}; it is cooked as {}",
                        existing.name,
                        existing.usage.as_str(),
                        usage.as_str(),
                        existing.usage.as_str()
                    ));
                }
            }
            return *known;
        }
        let image = texture.source();
        let name = texture
            .name()
            .or(image.name())
            .map(str::to_string)
            .unwrap_or_else(|| format!("texture{}", texture.index()));
        let source = match image.source() {
            gltf::image::Source::View { view, mime_type } => {
                let bytes = view_bytes(buffers, &view);
                bytes
                    .ok_or_else(|| err("image buffer view is out of range"))
                    .and_then(|bytes| decode_embedded(&mut self.images, &name, mime_type, bytes))
            }
            gltf::image::Source::Uri { uri, mime_type } if uri.starts_with("data:") => {
                decode_data_uri(uri).and_then(|bytes| {
                    let mime = mime_type.unwrap_or_else(|| {
                        uri.trim_start_matches("data:")
                            .split([';', ','])
                            .next()
                            .unwrap_or("")
                    });
                    decode_embedded(&mut self.images, &name, mime, &bytes)
                })
            }
            gltf::image::Source::Uri { uri, .. } => percent_decode(uri)
                .and_then(|uri| join_gltf_uri(gltf_path, &uri))
                .map(|rel| {
                    self.external_paths.push(rel.clone());
                    TextureSource::External(rel)
                }),
        };
        let slot = match source {
            Ok(source) => {
                self.textures.push(SceneTexture {
                    name,
                    source,
                    usage,
                });
                Some(self.textures.len() as u32 - 1)
            }
            Err(e) => {
                warnings.push(format!("texture {name} skipped: {e}"));
                None
            }
        };
        self.by_gltf.insert(texture.index(), slot);
        slot
    }
}

fn decode_embedded(
    images: &mut ImageBudget,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<TextureSource, AssetError> {
    let held = crate::image_import::ktx2_level_bytes(bytes);
    let mut texture = images.decode(held, || decode_embedded_image(mime, bytes))?;
    texture.name = name.to_string();
    Ok(TextureSource::Embedded(texture))
}

/// Decodes an image held inside a scene file, by MIME type.
pub(crate) fn decode_embedded_image(mime: &str, bytes: &[u8]) -> Result<TextureIr, AssetError> {
    Ok(match mime {
        "image/png" => crate::raster::decode_png_texture(bytes)?,
        "image/x-exr" | "image/exr" => crate::raster::decode_exr(bytes)?,
        "image/jpeg" => crate::image_import::decode_jpeg_texture(bytes)?,
        "image/ktx2" => crate::image_import::decode_texture(bytes)?,
        other => {
            return Err(err(format!(
                "embedded {other} images are not supported (PNG, JPEG, KTX2 and EXR are)"
            )))
        }
    })
}

fn view_bytes<'a>(buffers: &'a [Vec<u8>], view: &gltf::buffer::View<'_>) -> Option<&'a [u8]> {
    let buffer = buffers.get(view.buffer().index())?;
    let end = view.offset().checked_add(view.length())?;
    buffer.get(view.offset()..end)
}

/// Checked accessor reads.
struct Accessors<'a> {
    buffers: &'a [Vec<u8>],
}

impl Accessors<'_> {
    /// The accessor's elements as tightly packed bytes, with sparse values applied.
    fn elements(&self, a: &gltf::Accessor<'_>) -> Result<(Vec<u8>, usize), AssetError> {
        let comp = component_size(a.data_type());
        let dims = dimension_count(a.dimensions());
        let elem = comp * dims;
        let count = a.count();
        let total = count
            .checked_mul(elem)
            .ok_or_else(|| err("accessor size overflows"))?;
        let mut out = match a.view() {
            Some(view) => {
                let bytes = view_bytes(self.buffers, &view)
                    .ok_or_else(|| err("buffer view is out of range"))?;
                let stride = view.stride().unwrap_or(elem);
                if stride < elem {
                    return Err(err("byteStride is shorter than the element"));
                }
                if count > 0 {
                    let last = (count - 1)
                        .checked_mul(stride)
                        .and_then(|at| at.checked_add(a.offset()))
                        .and_then(|at| at.checked_add(elem))
                        .ok_or_else(|| err("accessor offset overflows"))?;
                    if last > bytes.len() {
                        return Err(err(format!(
                            "accessor {} needs {last} bytes; its view has {}",
                            a.index(),
                            bytes.len()
                        )));
                    }
                }
                let mut out = Vec::with_capacity(total);
                for i in 0..count {
                    let at = a.offset() + i * stride;
                    out.extend_from_slice(&bytes[at..at + elem]);
                }
                out
            }
            None => {
                if total > MAX_VIEWLESS_BYTES {
                    return Err(err("accessor without a buffer view is too large"));
                }
                vec![0u8; total]
            }
        };
        if let Some(sparse) = a.sparse() {
            let n = sparse.count();
            if n > count {
                return Err(err("sparse count is larger than the accessor"));
            }
            let indices_view = sparse.indices().view();
            let index_bytes = view_bytes(self.buffers, &indices_view)
                .ok_or_else(|| err("sparse index view is out of range"))?;
            let width = match sparse.indices().index_type() {
                gltf::accessor::sparse::IndexType::U8 => 1,
                gltf::accessor::sparse::IndexType::U16 => 2,
                gltf::accessor::sparse::IndexType::U32 => 4,
            };
            let values_view = sparse.values().view();
            let value_bytes = view_bytes(self.buffers, &values_view)
                .ok_or_else(|| err("sparse value view is out of range"))?;
            let index_at = sparse.indices().offset();
            let value_at = sparse.values().offset();
            for k in 0..n {
                let ib = index_bytes
                    .get(index_at + k * width..index_at + (k + 1) * width)
                    .ok_or_else(|| err("sparse indices run past their view"))?;
                let target = match width {
                    1 => ib[0] as usize,
                    2 => u16::from_le_bytes([ib[0], ib[1]]) as usize,
                    _ => u32::from_le_bytes([ib[0], ib[1], ib[2], ib[3]]) as usize,
                };
                if target >= count {
                    return Err(err("sparse index past the accessor"));
                }
                let vb = value_bytes
                    .get(value_at + k * elem..value_at + (k + 1) * elem)
                    .ok_or_else(|| err("sparse values run past their view"))?;
                out[target * elem..(target + 1) * elem].copy_from_slice(vb);
            }
        }
        Ok((out, dims))
    }

    /// Components as f32, normalising integer types when the accessor says so.
    fn floats(&self, a: &gltf::Accessor<'_>) -> Result<(Vec<f32>, usize), AssetError> {
        let (bytes, dims) = self.elements(a)?;
        let normalized = a.normalized();
        let values = match a.data_type() {
            DataType::F32 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
            DataType::U8 => bytes
                .iter()
                .map(|v| {
                    if normalized {
                        f32::from(*v) / 255.0
                    } else {
                        f32::from(*v)
                    }
                })
                .collect(),
            DataType::I8 => bytes
                .iter()
                .map(|v| {
                    let v = *v as i8;
                    if normalized {
                        (f32::from(v) / 127.0).max(-1.0)
                    } else {
                        f32::from(v)
                    }
                })
                .collect(),
            DataType::U16 => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    let v = u16::from_le_bytes([c[0], c[1]]);
                    if normalized {
                        f32::from(v) / 65535.0
                    } else {
                        f32::from(v)
                    }
                })
                .collect(),
            DataType::I16 => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    let v = i16::from_le_bytes([c[0], c[1]]);
                    if normalized {
                        (f32::from(v) / 32767.0).max(-1.0)
                    } else {
                        f32::from(v)
                    }
                })
                .collect(),
            DataType::U32 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32)
                .collect(),
        };
        Ok((values, dims))
    }

    fn fixed<const N: usize>(
        &self,
        a: &gltf::Accessor<'_>,
        what: &str,
    ) -> Result<Vec<[f32; N]>, AssetError> {
        let (values, dims) = self.floats(a)?;
        if dims != N {
            return Err(err(format!("{what} must have {N} components, has {dims}")));
        }
        Ok(values
            .as_chunks::<N>()
            .0
            .iter()
            .map(|c| std::array::from_fn(|i| c[i]))
            .collect())
    }

    fn vec2(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[f32; 2]>, AssetError> {
        self.fixed::<2>(a, "a VEC2 attribute")
    }

    fn vec3(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[f32; 3]>, AssetError> {
        let out = self.fixed::<3>(a, "a VEC3 attribute")?;
        if out.iter().flatten().any(|v| !v.is_finite()) {
            return Err(err("a VEC3 attribute holds NaN or infinity"));
        }
        Ok(out)
    }

    fn vec4(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[f32; 4]>, AssetError> {
        self.fixed::<4>(a, "a VEC4 attribute")
    }

    fn color(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[f32; 4]>, AssetError> {
        let (values, dims) = self.floats(a)?;
        match dims {
            3 => Ok(values
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| [c[0], c[1], c[2], 1.0])
                .collect()),
            4 => Ok(values
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| [c[0], c[1], c[2], c[3]])
                .collect()),
            _ => Err(err("COLOR_0 must be VEC3 or VEC4")),
        }
    }

    fn joints(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[u16; 4]>, AssetError> {
        let (bytes, dims) = self.elements(a)?;
        if dims != 4 {
            return Err(err("JOINTS_0 must be VEC4"));
        }
        match a.data_type() {
            DataType::U8 => Ok(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| [c[0].into(), c[1].into(), c[2].into(), c[3].into()])
                .collect()),
            DataType::U16 => Ok(bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| std::array::from_fn(|i| u16::from_le_bytes([c[2 * i], c[2 * i + 1]])))
                .collect()),
            _ => Err(err("JOINTS_0 must be UNSIGNED_BYTE or UNSIGNED_SHORT")),
        }
    }

    fn indices(&self, a: &gltf::Accessor<'_>) -> Result<Vec<u32>, AssetError> {
        let (bytes, dims) = self.elements(a)?;
        if dims != 1 {
            return Err(err("indices must be SCALAR"));
        }
        match a.data_type() {
            DataType::U8 => Ok(bytes.iter().map(|v| u32::from(*v)).collect()),
            DataType::U16 => Ok(bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u32::from(u16::from_le_bytes([c[0], c[1]])))
                .collect()),
            DataType::U32 => Ok(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect()),
            _ => Err(err(
                "indices are not UNSIGNED_BYTE, UNSIGNED_SHORT, or UNSIGNED_INT",
            )),
        }
    }

    fn scalar_f32(&self, a: &gltf::Accessor<'_>) -> Result<Vec<f32>, AssetError> {
        let (values, dims) = self.floats(a)?;
        if dims != 1 {
            return Err(err("animation input must be SCALAR"));
        }
        Ok(values)
    }

    fn flat_f32(&self, a: &gltf::Accessor<'_>) -> Result<Vec<f32>, AssetError> {
        let (values, _) = self.floats(a)?;
        if values.iter().any(|v| !v.is_finite()) {
            return Err(err("animation output holds NaN or infinity"));
        }
        Ok(values)
    }

    fn mat4(&self, a: &gltf::Accessor<'_>) -> Result<Vec<[[f32; 4]; 4]>, AssetError> {
        let (values, dims) = self.floats(a)?;
        if dims != 16 {
            return Err(err("inverse bind matrices must be MAT4"));
        }
        Ok(values
            .as_chunks::<16>()
            .0
            .iter()
            .map(|c| std::array::from_fn(|col| std::array::from_fn(|row| c[col * 4 + row])))
            .collect())
    }
}

fn component_size(t: DataType) -> usize {
    match t {
        DataType::I8 | DataType::U8 => 1,
        DataType::I16 | DataType::U16 => 2,
        DataType::U32 | DataType::F32 => 4,
    }
}

fn dimension_count(d: Dimensions) -> usize {
    match d {
        Dimensions::Scalar => 1,
        Dimensions::Vec2 => 2,
        Dimensions::Vec3 => 3,
        Dimensions::Vec4 => 4,
        Dimensions::Mat2 => 4,
        Dimensions::Mat3 => 9,
        Dimensions::Mat4 => 16,
    }
}

fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file)
        .to_string()
}

/// Resolves a relative URI against the glTF file's folder. URIs that leave the content folder
/// or name a scheme are refused.
pub fn join_gltf_uri(gltf_path: &str, uri: &str) -> Result<String, AssetError> {
    if uri.contains(':') || uri.starts_with('/') || uri.starts_with('\\') {
        return Err(err(format!("buffer uri {uri}")));
    }
    let dir = gltf_path
        .rsplit_once(['/', '\\'])
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let mut parts: Vec<&str> = Vec::new();
    if !dir.is_empty() {
        parts.extend(dir.split(['/', '\\']).filter(|part| !part.is_empty()));
    }
    for part in uri.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(err(format!("buffer escapes: {uri}")));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

pub(crate) fn decode_data_uri(uri: &str) -> Result<Vec<u8>, AssetError> {
    let rest = uri
        .strip_prefix("data:")
        .ok_or_else(|| err("buffer data uri"))?;
    let (meta, data) = rest.split_once(',').ok_or_else(|| err("buffer data uri"))?;
    if !meta.split(';').any(|part| part == "base64") {
        return Err(err("buffer data uri is not base64"));
    }
    decode_base64(data)
}

fn decode_base64(input: &str) -> Result<Vec<u8>, AssetError> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let bad = || err("base64");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'=' {
            break;
        }
        let b0 = value(bytes[index]).ok_or_else(bad)?;
        let b1 = value(*bytes.get(index + 1).ok_or_else(bad)?).ok_or_else(bad)?;
        out.push((b0 << 2) | (b1 >> 4));
        if bytes.get(index + 2).copied().unwrap_or(b'=') == b'=' {
            break;
        }
        let b2 = value(bytes[index + 2]).ok_or_else(bad)?;
        out.push((b1 << 4) | (b2 >> 2));
        if bytes.get(index + 3).copied().unwrap_or(b'=') == b'=' {
            break;
        }
        let b3 = value(bytes[index + 3]).ok_or_else(bad)?;
        out.push((b2 << 6) | b3);
        index += 4;
    }
    Ok(out)
}

/// Base64 without line breaks, for tests and tools that write glTF.
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn percent_decode(uri: &str) -> Result<String, AssetError> {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .ok()
                .and_then(|text| u8::from_str_radix(text, 16).ok());
            if let Some(byte) = hex {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).map_err(|e| err(e.to_string()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ir::{Pixels, TextureSource};

    /// A binary buffer under construction, with 4-byte aligned views.
    #[derive(Default)]
    struct Bin {
        bytes: Vec<u8>,
        views: Vec<String>,
    }

    impl Bin {
        fn view(&mut self, data: &[u8]) -> usize {
            while !self.bytes.len().is_multiple_of(4) {
                self.bytes.push(0);
            }
            self.views.push(format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
                self.bytes.len(),
                data.len()
            ));
            self.bytes.extend(data);
            self.views.len() - 1
        }
        fn f32s(&mut self, values: &[f32]) -> usize {
            self.view(
                &values
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
        }
    }

    /// A skinned, animated, textured glTF scene as GLB bytes: two joints listed child first,
    /// a mesh node, a material with an embedded PNG, a STEP translation and a LINEAR rotation.
    pub(crate) fn skinned_glb() -> Vec<u8> {
        let mut bin = Bin::default();
        let positions = bin.f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let uvs = bin.f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        let joints = bin.view(&[0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        let weights = bin.f32s(&[0.5, 0.5, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let indices = bin.view(&[0, 0, 1, 0, 2, 0, 0, 0]);
        let mut ibm = Vec::new();
        for y in [-1.0f32, 0.0] {
            ibm.extend([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
            ibm.extend([0.0, y, 0.0, 1.0]);
        }
        let ibm = bin.f32s(&ibm);
        let times = bin.f32s(&[0.0, 1.0]);
        let rotations = bin.f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.70710677, 0.0, 0.70710677]);
        let translations = bin.f32s(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.0]);
        let png = crate::encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let image = bin.view(&png);
        let json = format!(
            r#"{{
  "asset": {{"version": "2.0"}},
  "scene": 0,
  "scenes": [{{"nodes": [0, 2]}}],
  "nodes": [
    {{"name": "hips", "children": [1], "translation": [0, 0, 0]}},
    {{"name": "spine", "translation": [0, 1, 0]}},
    {{"name": "body", "mesh": 0, "skin": 0}}
  ],
  "skins": [{{"joints": [1, 0], "inverseBindMatrices": 6}}],
  "meshes": [{{"name": "body", "primitives": [{{
    "attributes": {{"POSITION": 0, "TEXCOORD_0": 1, "JOINTS_0": 2, "WEIGHTS_0": 3}},
    "indices": 4, "material": 0}}]}}],
  "materials": [{{
    "name": "skin",
    "pbrMetallicRoughness": {{"baseColorFactor": [1, 0.5, 0.25, 1], "baseColorTexture": {{"index": 0}},
      "metallicFactor": 0.25, "roughnessFactor": 0.75}},
    "alphaMode": "MASK", "alphaCutoff": 0.3, "doubleSided": true}}],
  "textures": [{{"source": 0}}],
  "images": [{{"bufferView": {image}, "mimeType": "image/png"}}],
  "animations": [{{"name": "wave",
    "channels": [{{"sampler": 0, "target": {{"node": 1, "path": "rotation"}}}},
                 {{"sampler": 1, "target": {{"node": 0, "path": "translation"}}}}],
    "samplers": [{{"input": 5, "output": 7, "interpolation": "LINEAR"}},
                 {{"input": 5, "output": 8, "interpolation": "STEP"}}]}}],
  "accessors": [
    {{"bufferView": {positions}, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0,0,0], "max": [1,1,0]}},
    {{"bufferView": {uvs}, "componentType": 5126, "count": 3, "type": "VEC2"}},
    {{"bufferView": {joints}, "componentType": 5121, "count": 3, "type": "VEC4"}},
    {{"bufferView": {weights}, "componentType": 5126, "count": 3, "type": "VEC4"}},
    {{"bufferView": {indices}, "componentType": 5123, "count": 3, "type": "SCALAR"}},
    {{"bufferView": {times}, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1]}},
    {{"bufferView": {ibm}, "componentType": 5126, "count": 2, "type": "MAT4"}},
    {{"bufferView": {rotations}, "componentType": 5126, "count": 2, "type": "VEC4"}},
    {{"bufferView": {translations}, "componentType": 5126, "count": 2, "type": "VEC3"}}
  ],
  "bufferViews": [{views}],
  "buffers": [{{"byteLength": {len}}}]
}}"#,
            views = bin.views.join(","),
            len = bin.bytes.len(),
        );
        make_glb(json.as_bytes(), &bin.bytes)
    }

    #[test]
    fn skinned_animated_glb_imports_everything() {
        let scene = import_gltf_scene("chars/rig.glb", &skinned_glb(), &mut |p| {
            Err(err(format!("unexpected read {p}")))
        })
        .unwrap();
        assert_eq!(scene.name, "rig");
        assert_eq!(scene.roots, [0, 2]);
        assert_eq!(scene.nodes[1].parent, Some(0));
        assert_eq!(scene.nodes[1].transform.translation, [0.0, 1.0, 0.0]);

        // Joints are reordered parent first; mesh joint indices follow.
        let skin = &scene.skins[0];
        let names: Vec<&str> = skin.joints.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(names, ["hips", "spine"]);
        assert_eq!(skin.joints[1].parent, Some(0));
        assert_eq!(skin.inverse_bind[0][3][1], 0.0, "hips keeps its matrix");
        assert_eq!(skin.inverse_bind[1][3][1], -1.0, "spine keeps its matrix");
        let mesh = &scene.meshes[0];
        assert_eq!(mesh.joints[0], [1, 0, 1, 1]);
        assert_eq!(
            mesh.weights[1],
            [1.0, 0.0, 0.0, 0.0],
            "weights are normalised"
        );
        assert_eq!(scene.nodes[2].skin, Some(0));

        // Generated normals and tangents.
        assert_eq!(mesh.normals[0], [0.0, 0.0, 1.0]);
        assert!((mesh.tangents[0][0] - 1.0).abs() < 1e-6);
        assert_eq!(mesh.submeshes[0].material, Some(0));
        assert_eq!(mesh.indices, [0, 1, 2]);

        // Material and embedded texture.
        let material = &scene.materials[0];
        assert_eq!(material.base_color, [1.0, 0.5, 0.25, 1.0]);
        assert_eq!(material.metallic, 0.25);
        assert_eq!(material.alpha_mode, AlphaMode::Mask(0.3));
        assert!(material.double_sided);
        let texture = &scene.textures[material.base_color_texture.unwrap().texture as usize];
        assert_eq!(texture.usage, TextureUsage::Color);
        let TextureSource::Embedded(image) = &texture.source else {
            panic!("embedded")
        };
        assert_eq!(
            image.pixels,
            Pixels::Rgba8(vec![255, 0, 0, 255, 0, 0, 255, 255])
        );

        // Animation channels.
        let clip = &scene.animations[0];
        assert_eq!(clip.name, "wave");
        assert_eq!(clip.duration, 1.0);
        assert_eq!(clip.channels[0].path, AnimPath::Rotation);
        assert_eq!(clip.channels[1].interpolation, Interpolation::Step);
        assert_eq!(clip.channels[1].sample(0.9), [0.0, 0.0, 0.0]);
        assert_eq!(clip.channels[1].sample(1.0), [0.0, 2.0, 0.0]);

        // The IR survives its own encoding.
        assert_eq!(SceneIr::decode(&scene.encode()).unwrap(), scene);
    }

    #[test]
    fn hostile_documents_are_refused() {
        let glb = skinned_glb();
        for cut in [0, 11, 20, glb.len() / 2, glb.len() - 1] {
            assert!(import_gltf_scene("a.glb", &glb[..cut], &mut |_| Ok(Vec::new())).is_err());
        }
        let cycle = br#"{"asset":{"version":"2.0"},"nodes":[{"children":[1]},{"children":[0]}]}"#;
        assert!(import_gltf_scene("a.gltf", cycle, &mut |_| Ok(Vec::new())).is_err());
        let external =
            br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../x.bin","byteLength":4}]}"#;
        let e = import_gltf_scene("a/b.gltf", external, &mut |_| Ok(vec![0; 4])).unwrap_err();
        assert!(e.to_string().contains("escapes"), "{e}");
    }

    /// A face of two primitives with the targets "smile" and "blink". The first primitive's UVs
    /// are mirrored across its shared edge, so its vertices split; "blink" is a sparse accessor
    /// on it with no buffer view, and on the second primitive "smile" has no POSITION and
    /// "blink" no NORMAL. `extras` goes on the mesh, `weights` are its default weights.
    fn face_glb(extras: &str, weights: &str) -> Vec<u8> {
        let mut bin = Bin::default();
        let quad = bin.f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]);
        // Triangle 1 2 3 folds back over triangle 0 1 2 in UV space.
        let uvs = bin.f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let two = bin.view(&[0, 0, 1, 0, 2, 0, 1, 0, 3, 0, 2, 0]);
        let smile = bin.f32s(&[0.0, 0.1, 0.0, 0.0, 0.2, 0.0, 0.0, 0.3, 0.0, 0.0, 0.4, 0.0]);
        let smile_n = bin.f32s(&[
            0.0, 0.0, -0.1, 0.0, 0.0, -0.2, 0.0, 0.0, -0.3, 0.0, 0.0, -0.4,
        ]);
        let blink_at = bin.view(&[2, 0]);
        let blink_v = bin.f32s(&[0.0, 0.0, 0.5]);
        let tri = bin.f32s(&[5.0, 0.0, 0.0, 6.0, 0.0, 0.0, 5.0, 1.0, 0.0]);
        let tri_blink = bin.f32s(&[0.0, 0.0, 0.7, 0.0, 0.0, 0.8, 0.0, 0.0, 0.9]);
        let times = bin.f32s(&[0.0, 1.0]);
        let track = bin.f32s(&[0.0, 1.0, 1.0, 0.0]);
        let json = format!(
            r#"{{
  "asset": {{"version": "2.0"}},
  "nodes": [{{"name": "face", "mesh": 0}}],
  "meshes": [{{"name": "face"{weights}{extras}, "primitives": [
    {{"attributes": {{"POSITION": 0, "TEXCOORD_0": 1}}, "indices": 2,
      "targets": [{{"POSITION": 3, "NORMAL": 4}}, {{"POSITION": 5}}]}},
    {{"attributes": {{"POSITION": 6}}, "targets": [{{}}, {{"POSITION": 7}}]}}]}}],
  "animations": [{{"name": "talk",
    "channels": [{{"sampler": 0, "target": {{"node": 0, "path": "weights"}}}}],
    "samplers": [{{"input": 8, "output": 9}}]}}],
  "accessors": [
    {{"bufferView": {quad}, "componentType": 5126, "count": 4, "type": "VEC3"}},
    {{"bufferView": {uvs}, "componentType": 5126, "count": 4, "type": "VEC2"}},
    {{"bufferView": {two}, "componentType": 5123, "count": 6, "type": "SCALAR"}},
    {{"bufferView": {smile}, "componentType": 5126, "count": 4, "type": "VEC3"}},
    {{"bufferView": {smile_n}, "componentType": 5126, "count": 4, "type": "VEC3"}},
    {{"componentType": 5126, "count": 4, "type": "VEC3", "sparse": {{"count": 1,
      "indices": {{"bufferView": {blink_at}, "componentType": 5123}},
      "values": {{"bufferView": {blink_v}}}}}}},
    {{"bufferView": {tri}, "componentType": 5126, "count": 3, "type": "VEC3"}},
    {{"bufferView": {tri_blink}, "componentType": 5126, "count": 3, "type": "VEC3"}},
    {{"bufferView": {times}, "componentType": 5126, "count": 2, "type": "SCALAR"}},
    {{"bufferView": {track}, "componentType": 5126, "count": 4, "type": "SCALAR"}}
  ],
  "bufferViews": [{views}],
  "buffers": [{{"byteLength": {len}}}]
}}"#,
            views = bin.views.join(","),
            len = bin.bytes.len(),
        );
        make_glb(json.as_bytes(), &bin.bytes)
    }

    fn import(glb: &[u8]) -> Result<SceneIr, AssetError> {
        import_gltf_scene("chars/face.glb", glb, &mut |_| Ok(Vec::new()))
    }

    /// APIPE-56: every target comes in with its name and one offset a vertex, each still on its
    /// vertex after the UV split and across primitives, and cooks as an FBX's does.
    #[test]
    fn morph_targets_are_imported() {
        let names = r#", "extras": {"targetNames": ["smile", "blink"]}"#;
        let scene = import(&face_glb(names, "")).unwrap();
        assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
        let mesh = &scene.meshes[0];
        assert!(mesh.vertex_count() > 7, "the mirrored seam splits");
        let [smile, blink] = &mesh.morph_targets[..] else {
            panic!("{:?}", mesh.morph_targets)
        };
        assert_eq!((&*smile.name, &*blink.name), ("smile", "blink"));
        assert_eq!(smile.normal_deltas.len(), mesh.vertex_count());
        assert!(blink.normal_deltas.is_empty(), "no primitive gives any");
        for (v, p) in mesh.positions.iter().enumerate() {
            let (up, out) = if p[0] < 2.0 {
                let corner = p[0] + 2.0 * p[1];
                (0.1 * (corner + 1.0), if corner == 2.0 { 0.5 } else { 0.0 })
            } else {
                (0.0, 0.7 + 0.1 * (p[0] - 5.0) + 0.2 * p[1])
            };
            let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|c| (a[c] - b[c]).abs() < 1e-6);
            assert!(near(smile.deltas[v], [0.0, up, 0.0]), "{v} at {p:?}");
            assert!(
                near(smile.normal_deltas[v], [0.0, 0.0, -up]),
                "{v} at {p:?}"
            );
            assert!(near(blink.deltas[v], [0.0, 0.0, out]), "{v} at {p:?}");
        }
        // The weight track drives the targets in the same order.
        let track = &scene.animations[0].channels[0];
        assert_eq!((track.path, track.components), (AnimPath::Weights, 2));
        assert_eq!(track.sample(0.0), [0.0, 1.0]);
        // The scene, and the mesh once cooked, keep them.
        assert_eq!(SceneIr::decode(&scene.encode()).unwrap(), scene);
        let (optimised, _) = mesh::optimize_mesh(mesh).unwrap();
        let cooked = mesh::encode_cooked_mesh(&optimised).unwrap();
        let back = mesh::decode_cooked_mesh(&cooked).unwrap();
        assert_eq!(back.morph_targets[1].name, "blink");
        let most = |t: &MorphTargetIr| t.deltas.iter().map(|d| d[2]).fold(0.0f32, f32::max);
        assert!((most(&back.morph_targets[1]) - 0.9).abs() < 1e-3);
    }

    #[test]
    fn unnamed_targets_are_numbered_and_default_weights_are_reported() {
        let names = |extras: &str| -> Vec<String> {
            let scene = import(&face_glb(extras, "")).unwrap();
            let targets = &scene.meshes[0].morph_targets;
            targets.iter().map(|t| t.name.clone()).collect()
        };
        assert_eq!(names(""), ["target0", "target1"]);
        // A name that is not a string keeps its place; extras of another tool are ignored.
        let odd = r#", "extras": {"targetNames": [7, "blink", "extra"]}"#;
        assert_eq!(names(odd), ["target0", "blink"]);
        assert_eq!(names(r#", "extras": {"targetNames": 3}"#), names(""));
        assert_eq!(names(r#", "extras": "a note""#), names(""));

        let scene = import(&face_glb("", r#", "weights": [0.0, 0.5]"#)).unwrap();
        assert!(
            scene
                .warnings
                .iter()
                .any(|w| w.contains("default morph weights")),
            "{:?}",
            scene.warnings
        );
        let scene = import(&face_glb("", r#", "weights": [0.0, 0.0]"#)).unwrap();
        assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
    }

    /// Targets that share an accessor with no bytes of its own cost a file nothing, so what they
    /// would take is counted before it is read.
    #[test]
    fn hostile_morph_targets_are_refused() {
        // One zero index, then one zero offset: enough for a sparse accessor of any length.
        let sparse = r#""sparse": {"count": 1, "indices": {"bufferView": 0, "componentType": 5123},
"values": {"bufferView": 1}}"#;
        let file = |count: u32, target_count: u32, targets: usize| {
            format!(
                r#"{{"asset": {{"version": "2.0"}},
"buffers": [{{"uri": "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAAAAAA==", "byteLength": 16}}],
"bufferViews": [{{"buffer": 0, "byteLength": 2}}, {{"buffer": 0, "byteOffset": 4, "byteLength": 12}}],
"meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}, "targets": [{}]}}]}}],
"accessors": [{{"componentType": 5126, "count": {count}, "type": "VEC3", {sparse}}},
              {{"componentType": 5126, "count": {target_count}, "type": "VEC3", {sparse}}}]}}"#,
                vec![r#"{"POSITION": 1}"#; targets].join(",")
            )
        };
        let import = |json: String| import(json.as_bytes());
        import(file(3, 3, 2)).unwrap();
        let e = import(file(3, 4, 1)).unwrap_err().to_string();
        assert!(e.contains("morph target"), "{e}");
        let past_the_end = file(3, 3, 1).replace(r#"[{"POSITION": 1}]"#, r#"[{"POSITION": 9}]"#);
        assert!(import(past_the_end).is_err());
        // 500,000 vertices times 100 targets is 1.2 GB.
        let e = import(file(500_000, 500_000, 100)).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
    }
}
