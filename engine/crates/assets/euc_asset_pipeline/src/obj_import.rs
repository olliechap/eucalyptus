//! Wavefront OBJ import, hand-written: positions (with optional vertex colours), normals, UVs,
//! groups and material switches as submeshes, and the `mtllib` diffuse colour, opacity and
//! texture.
//!
//! Polygons are fanned into triangles. Negative indices count back from the last vertex read.
//! Normals are generated when any corner has none; UVs are kept only when every corner has one,
//! flipped to a top-left origin. A missing `.mtl` file or an unknown `usemtl` name is a warning;
//! an index out of range, a number that does not read, or a file over [`MAX_OBJ_BYTES`] is an
//! error.
//!
//! The caps are checked before anything is allocated for what would pass them: a face is
//! fanned corner by corner and refused at the triangle that would pass [`MAX_OBJ_CORNERS`], each
//! `mtllib` file is read once however often it is named, and a material or texture past
//! [`MAX_OBJ_MATERIALS`] is refused.

use std::collections::{BTreeMap, BTreeSet};

use crate::gltf_import::join_gltf_uri;
use crate::ir::{
    AlphaMode, MaterialIr, MeshIr, NodeIr, SceneIr, SceneTexture, Submesh, TextureRef,
    TextureSource, Transform,
};
use crate::{mesh, AssetError, TextureUsage};

/// The largest OBJ or MTL file read.
pub const MAX_OBJ_BYTES: usize = 1 << 30;
/// The most triangle corners one OBJ may make.
pub const MAX_OBJ_CORNERS: usize = 1 << 26;
/// The most materials, and the most textures, one OBJ's `.mtl` files may make, and the most
/// distinct `.mtl` files it may name.
pub const MAX_OBJ_MATERIALS: usize = 1 << 16;
/// The most warnings one import keeps. Past it they are counted in one last entry.
pub const MAX_OBJ_WARNINGS: usize = 64;

/// The caps an import runs under. Tests pass small ones.
#[derive(Clone, Copy)]
struct Caps {
    corners: usize,
    materials: usize,
    warnings: usize,
    mtl_bytes: usize,
}

/// The most `.mtl` bytes one OBJ import reads, over all its `mtllib` files: [`MAX_OBJ_BYTES`].
/// On a case-insensitive file system each spelling of one name reads the file again, so
/// without it `MAX_OBJ_MATERIALS` spellings of a large file could take hours (APIPE-32).
pub const MAX_OBJ_MTL_BYTES: usize = MAX_OBJ_BYTES;

const CAPS: Caps = Caps {
    corners: MAX_OBJ_CORNERS,
    materials: MAX_OBJ_MATERIALS,
    warnings: MAX_OBJ_WARNINGS,
    mtl_bytes: MAX_OBJ_MTL_BYTES,
};

/// Warnings past the cap are counted, not kept, so a file of bad lines makes one entry more,
/// not one per line.
struct Warnings {
    cap: usize,
    more: usize,
}

impl Warnings {
    fn push(&mut self, scene: &mut SceneIr, message: impl FnOnce() -> String) {
        if scene.warnings.len() < self.cap {
            scene.warnings.push(message());
        } else {
            self.more += 1;
        }
    }

    fn finish(self, path: &str, scene: &mut SceneIr) {
        if self.more > 0 {
            scene
                .warnings
                .push(format!("{path}: {} more warnings left out", self.more));
        }
    }
}

/// Starts a submesh at `at`. A run that would have no triangles is replaced rather than kept, so
/// `g`, `o` and `usemtl` lines with no face after them add nothing.
fn start_run(runs: &mut Vec<(usize, Option<u32>)>, at: usize, material: Option<u32>) {
    match runs.last_mut() {
        Some(last) if last.0 == at => *last = (at, material),
        _ => runs.push((at, material)),
    }
}

fn err(message: impl std::fmt::Display) -> AssetError {
    AssetError::Mesh(format!("obj: {message}"))
}

/// A corner's indices into the position, UV and normal lists.
type Corner = (u32, Option<u32>, Option<u32>);

/// What an OBJ import calls to fetch a `.mtl`: its content-relative path and `limit`, the bytes
/// left under [`MAX_OBJ_MTL_BYTES`]. It reads at most `limit + 1` bytes of the file (APIPE-36):
/// the import refuses anything past `limit`, so a huge `.mtl` is never read whole.
pub type MtlRead<'a> = dyn FnMut(&str, usize) -> Result<Vec<u8>, AssetError> + 'a;

/// Imports an OBJ at content-relative `path`; `read` fetches its `.mtl` files by
/// content-relative path, each read bounded by what is left of [`MAX_OBJ_MTL_BYTES`].
pub fn import_obj(path: &str, bytes: &[u8], read: &mut MtlRead) -> Result<SceneIr, AssetError> {
    import_obj_capped(path, bytes, read, CAPS)
}

fn import_obj_capped(
    path: &str,
    bytes: &[u8],
    read: &mut MtlRead,
    caps: Caps,
) -> Result<SceneIr, AssetError> {
    if bytes.len() > MAX_OBJ_BYTES {
        return Err(err(format!(
            "the file is larger than {MAX_OBJ_BYTES} bytes"
        )));
    }
    let text = String::from_utf8_lossy(bytes);
    let mut scene = SceneIr {
        name: stem(path),
        ..SceneIr::default()
    };
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    // Corners in order, and where each submesh (a group and material run) starts.
    let mut corners: Vec<Corner> = Vec::new();
    let mut runs: Vec<(usize, Option<u32>)> = Vec::new();
    let mut material: Option<u32> = None;
    let mut materials: BTreeMap<String, u32> = BTreeMap::new();
    // The `.mtl` paths already asked for, read or not, and the bytes read for them.
    let mut libraries: BTreeSet<String> = BTreeSet::new();
    let mut mtl_bytes = 0usize;
    // What `scene.references` holds, for a lookup that does not scan it.
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    let mut warnings = Warnings {
        cap: caps.warnings,
        more: 0,
    };

    for (number, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut words = line.split_whitespace();
        let Some(keyword) = words.next() else {
            continue;
        };
        let at = |m: &str| err(format!("line {}: {m}", number + 1));
        let floats = |words: std::str::SplitWhitespace| -> Result<Vec<f32>, AssetError> {
            words
                .map(|w| {
                    w.parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| at(&format!("{w} is not a number")))
                })
                .collect()
        };
        match keyword {
            "v" => {
                let v = floats(words)?;
                if v.len() < 3 {
                    return Err(at("a vertex needs x, y and z"));
                }
                positions.push([v[0], v[1], v[2]]);
                // `v x y z r g b` is a common extension for vertex colours.
                if v.len() >= 6 {
                    colors.resize(positions.len() - 1, [1.0; 3]);
                    colors.push([v[3], v[4], v[5]]);
                }
            }
            "vt" => {
                let v = floats(words)?;
                if v.is_empty() {
                    return Err(at("a texture coordinate needs u"));
                }
                uvs.push([v[0], 1.0 - v.get(1).copied().unwrap_or(0.0)]);
            }
            "vn" => {
                let v = floats(words)?;
                if v.len() < 3 {
                    return Err(at("a normal needs x, y and z"));
                }
                normals.push([v[0], v[1], v[2]]);
            }
            "f" => {
                // Fan the polygon as its corners are read, so a long line allocates nothing
                // before the cap refuses it.
                let mut first: Option<Corner> = None;
                let mut previous: Option<Corner> = None;
                let mut count = 0usize;
                for word in words {
                    let next = corner(word, positions.len(), uvs.len(), normals.len())
                        .map_err(|m| at(&m))?;
                    count += 1;
                    let (Some(a), Some(b)) = (first, previous) else {
                        if first.is_none() {
                            first = Some(next);
                        } else {
                            previous = Some(next);
                        }
                        continue;
                    };
                    if corners.len() + 3 > caps.corners {
                        return Err(at(&format!("more than {} triangle corners", caps.corners)));
                    }
                    if count == 3 && runs.last().is_none_or(|(_, m)| *m != material) {
                        start_run(&mut runs, corners.len(), material);
                    }
                    corners.extend([a, b, next]);
                    previous = Some(next);
                }
                if count < 3 {
                    return Err(at("a face needs three corners"));
                }
            }
            "g" | "o" => start_run(&mut runs, corners.len(), material),
            "usemtl" => {
                let name = line["usemtl".len()..].trim();
                material = materials.get(name).copied();
                if material.is_none() {
                    warnings.push(&mut scene, || {
                        format!("{path}: material {name} is not in a loaded mtllib")
                    });
                }
                start_run(&mut runs, corners.len(), material);
            }
            "mtllib" => {
                for file in line["mtllib".len()..].split_whitespace() {
                    let rel = join_gltf_uri(path, file)?;
                    // A file named again adds nothing: it is read, and its materials made, once.
                    if libraries.contains(&rel) {
                        continue;
                    }
                    // Spellings the path join does not merge (case, on a case-insensitive file
                    // system) each count, so the files asked for stay bounded.
                    if libraries.len() >= caps.materials {
                        return Err(at(&format!("more than {} mtllib files", caps.materials)));
                    }
                    libraries.insert(rel.clone());
                    // The read stops one byte past what is left, so one huge file is never read
                    // whole (APIPE-36).
                    let got = read(&rel, caps.mtl_bytes.saturating_sub(mtl_bytes));
                    if let Ok(bytes) = &got {
                        mtl_bytes = mtl_bytes.saturating_add(bytes.len());
                        if mtl_bytes > caps.mtl_bytes {
                            return Err(at(&format!(
                                "its mtllib files are more than {} bytes in all",
                                caps.mtl_bytes
                            )));
                        }
                    }
                    match got {
                        Ok(bytes) => {
                            if referenced.insert(rel.clone()) {
                                scene.references.push(rel.clone());
                            }
                            let mut mtl = Mtl {
                                names: &mut materials,
                                referenced: &mut referenced,
                                warnings: &mut warnings,
                                cap: caps.materials,
                            };
                            read_mtl(&rel, &bytes, &mut scene, &mut mtl)?;
                        }
                        Err(e) => warnings.push(&mut scene, || format!("{rel} skipped: {e}")),
                    }
                }
            }
            _ => {}
        }
    }
    if corners.is_empty() {
        return Err(err(format!("{path} has no faces")));
    }

    let mut mesh = MeshIr {
        name: scene.name.clone(),
        ..MeshIr::default()
    };
    let has_uvs = corners.iter().all(|c| c.1.is_some());
    let has_normals = corners.iter().all(|c| c.2.is_some());
    // One warning at most, so it is kept outside the cap, never only counted.
    if !has_uvs && corners.iter().any(|c| c.1.is_some()) {
        scene
            .warnings
            .push(format!("{path}: some faces have no UVs, so none are kept"));
    }
    warnings.finish(path, &mut scene);
    let mut by_corner: BTreeMap<Corner, u32> = BTreeMap::new();
    for c in &corners {
        let key = (c.0, c.1.filter(|_| has_uvs), c.2.filter(|_| has_normals));
        let next = mesh.positions.len() as u32;
        let index = *by_corner.entry(key).or_insert_with(|| {
            mesh.positions.push(positions[key.0 as usize]);
            if !colors.is_empty() {
                let color = colors.get(key.0 as usize).copied().unwrap_or([1.0; 3]);
                mesh.colors.push([color[0], color[1], color[2], 1.0]);
            }
            if let Some(uv) = key.1 {
                mesh.uv0.push(uvs[uv as usize]);
            }
            if let Some(n) = key.2 {
                mesh.normals.push(normals[n as usize]);
            }
            next
        });
        mesh.indices.push(index);
    }
    if !has_normals {
        mesh.normals = mesh::generate_normals(&mesh.positions, &mesh.indices);
    }
    // One submesh per run that has triangles.
    runs.push((corners.len(), None));
    for pair in runs.windows(2) {
        let ((start, material), (end, _)) = (pair[0], pair[1]);
        if end > start {
            mesh.submeshes.push(Submesh {
                first_index: start as u32,
                index_count: (end - start) as u32,
                material,
            });
        }
    }
    mesh::split_and_generate_tangents(&mut mesh);
    mesh.validate()?;
    scene.meshes.push(mesh);
    scene.nodes.push(NodeIr {
        name: scene.name.clone(),
        parent: None,
        children: Vec::new(),
        transform: Transform::default(),
        mesh: Some(0),
        skin: None,
    });
    scene.roots.push(0);
    Ok(scene)
}

/// One `f` corner: `v`, `v/vt`, `v//vn` or `v/vt/vn`, 1-based or negative.
fn corner(word: &str, v: usize, vt: usize, vn: usize) -> Result<Corner, String> {
    let mut parts = word.split('/');
    let index = |part: Option<&str>, count: usize, what: &str| -> Result<Option<u32>, String> {
        let Some(part) = part.filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let n: i64 = part
            .parse()
            .map_err(|_| format!("{word}: {part} is not an index"))?;
        let at = if n < 0 { count as i64 + n } else { n - 1 };
        if n == 0 || at < 0 || at >= count as i64 {
            return Err(format!(
                "{word}: {what} {n} is out of range (there are {count})"
            ));
        }
        Ok(Some(at as u32))
    };
    let position = index(parts.next(), v, "vertex")?.ok_or_else(|| format!("{word}: no vertex"))?;
    let uv = index(parts.next(), vt, "texture coordinate")?;
    let normal = index(parts.next(), vn, "normal")?;
    Ok((position, uv, normal))
}

/// What one OBJ's `.mtl` files share as they are read.
struct Mtl<'a> {
    names: &'a mut BTreeMap<String, u32>,
    referenced: &'a mut BTreeSet<String>,
    warnings: &'a mut Warnings,
    cap: usize,
}

/// Reads the materials of one `.mtl` file into the scene.
fn read_mtl(
    path: &str,
    bytes: &[u8],
    scene: &mut SceneIr,
    mtl: &mut Mtl,
) -> Result<(), AssetError> {
    let cap = mtl.cap;
    let text = String::from_utf8_lossy(bytes);
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut words = line.split_whitespace();
        let Some(keyword) = words.next() else {
            continue;
        };
        let rest = line[keyword.len()..].trim();
        if keyword == "newmtl" {
            let index = scene.materials.len();
            if index >= cap {
                return Err(err(format!("{path}: more than {cap} materials")));
            }
            scene.materials.push(MaterialIr {
                name: rest.to_string(),
                metallic: 0.0,
                roughness: 1.0,
                ..MaterialIr::default()
            });
            mtl.names.insert(rest.to_string(), index as u32);
            current = Some(index);
            continue;
        }
        let Some(index) = current else {
            continue;
        };
        let numbers: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
        match keyword {
            "Kd" if numbers.len() >= 3 => {
                let color = &mut scene.materials[index].base_color;
                color[..3].copy_from_slice(&numbers[..3]);
            }
            "d" | "Tr" if !numbers.is_empty() => {
                let opacity = if keyword == "d" {
                    numbers[0]
                } else {
                    1.0 - numbers[0]
                };
                let material = &mut scene.materials[index];
                material.base_color[3] = opacity.clamp(0.0, 1.0);
                material.alpha_mode = if opacity < 1.0 {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Opaque
                };
            }
            "map_Kd" => {
                // Options such as `-s 1 1 1` come first; the file is the last word.
                let Some(file) = rest.split_whitespace().last() else {
                    continue;
                };
                let rel = match join_gltf_uri(path, file) {
                    Ok(rel) => rel,
                    Err(e) => {
                        mtl.warnings
                            .push(scene, || format!("{path}: map_Kd {file}: {e}"));
                        continue;
                    }
                };
                if scene.textures.len() >= cap {
                    return Err(err(format!("{path}: more than {cap} textures")));
                }
                let texture = scene.textures.len() as u32;
                scene.textures.push(SceneTexture {
                    name: stem(&rel),
                    source: TextureSource::External(rel.clone()),
                    usage: TextureUsage::Color,
                });
                if mtl.referenced.insert(rel.clone()) {
                    scene.references.push(rel);
                }
                scene.materials[index].base_color_texture = Some(TextureRef { texture, uv_set: 0 });
            }
            _ => {}
        }
    }
    Ok(())
}

fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(corners: usize, materials: usize) -> Caps {
        Caps {
            corners,
            materials,
            ..CAPS
        }
    }

    fn no_files(_: &str, _: usize) -> Result<Vec<u8>, AssetError> {
        Err(AssetError::Mesh("no file".into()))
    }

    const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";

    /// A face of `n` corners over the three vertices.
    fn face(n: usize) -> String {
        let mut line = String::from("f");
        for i in 0..n {
            line.push_str([" 1", " 2", " 3"][i % 3]);
        }
        line.push('\n');
        line
    }

    #[test]
    fn a_face_whose_fan_would_pass_the_cap_is_refused_before_it_is_built() {
        // Six corners fan into four triangles: 12 triangle corners, exactly the cap.
        let fits = format!("{TRIANGLE}{}", face(6));
        let scene =
            import_obj_capped("a.obj", fits.as_bytes(), &mut no_files, caps(12, 4)).unwrap();
        assert_eq!(scene.meshes[0].indices.len(), 12);
        // One corner more is refused, with its line.
        let over = format!("{TRIANGLE}{}", face(7));
        let e =
            import_obj_capped("a.obj", over.as_bytes(), &mut no_files, caps(12, 4)).unwrap_err();
        assert!(
            e.to_string()
                .contains("line 4: more than 12 triangle corners"),
            "{e}"
        );
        // The cap counts every face, not only the long one.
        let two = format!("{TRIANGLE}{}{}", face(5), face(4));
        assert!(import_obj_capped("a.obj", two.as_bytes(), &mut no_files, caps(12, 4)).is_err());
        // A line of two million corners is refused at its fifth triangle, with no fan built.
        let long = format!("{TRIANGLE}{}", face(2_000_000));
        let e =
            import_obj_capped("a.obj", long.as_bytes(), &mut no_files, caps(12, 4)).unwrap_err();
        assert!(e.to_string().contains("triangle corners"), "{e}");
    }

    #[test]
    fn a_repeated_mtllib_loads_its_materials_once() {
        let mtl = b"newmtl red\nKd 1 0 0\nmap_Kd red.png\nnewmtl blue\nKd 0 0 1\n".to_vec();
        let mut reads = 0;
        let mut read = |rel: &str, _: usize| {
            assert_eq!(rel, "props/a.mtl");
            reads += 1;
            Ok(mtl.clone())
        };
        let mut text = String::new();
        for _ in 0..1000 {
            text.push_str("mtllib a.mtl\n");
        }
        // And twice on one line.
        text.push_str("mtllib a.mtl a.mtl\n");
        text.push_str(TRIANGLE);
        text.push_str("usemtl blue\nf 1 2 3\n");
        let scene = import_obj_capped("props/box.obj", text.as_bytes(), &mut read, CAPS).unwrap();
        assert_eq!(reads, 1, "the file is read once");
        let names: Vec<&str> = scene.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["red", "blue"]);
        assert_eq!(scene.textures.len(), 1);
        assert_eq!(
            scene.references,
            ["props/a.mtl".to_string(), "props/red.png".to_string()]
        );
        assert_eq!(scene.meshes[0].submeshes[0].material, Some(1));
        assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
    }

    #[test]
    fn one_mtl_in_many_spellings_is_refused_once_the_total_read_passes_the_cap() {
        let mtl = b"newmtl red\nKd 1 0 0\n".to_vec();
        let mut reads = 0;
        let mut read = |_: &str, _: usize| {
            reads += 1;
            Ok(mtl.clone())
        };
        // Four spellings of one file; the cap allows three reads of it.
        let text = format!("mtllib a.mtl A.mtl a.MTL A.MTL\n{TRIANGLE}f 1 2 3\n");
        let limit = Caps {
            mtl_bytes: mtl.len() * 3,
            ..CAPS
        };
        let e = import_obj_capped("a.obj", text.as_bytes(), &mut read, limit).unwrap_err();
        assert!(e.to_string().contains("mtllib files are more than"), "{e}");
        assert_eq!(reads, 4);
        let three = format!("mtllib a.mtl A.mtl a.MTL\n{TRIANGLE}f 1 2 3\n");
        let mut read = |_: &str, _: usize| Ok(mtl.clone());
        assert!(import_obj_capped("a.obj", three.as_bytes(), &mut read, limit).is_ok());
        assert_eq!(MAX_OBJ_MTL_BYTES, MAX_OBJ_BYTES);
    }

    /// APIPE-36: each `.mtl` read is told what is left of the cap, and a single file over it is
    /// refused without the read going past it.
    #[test]
    fn one_mtl_over_the_cap_is_refused_and_each_read_is_bounded() {
        let small = b"newmtl red\nKd 1 0 0\n".to_vec();
        let limit = Caps {
            mtl_bytes: 100,
            ..CAPS
        };
        let mut asked = Vec::new();
        // A source of endless bytes that honours the bound, as the three callbacks do.
        let mut read = |rel: &str, left: usize| {
            asked.push((rel.to_string(), left));
            Ok(if rel == "small.mtl" {
                small.clone()
            } else {
                vec![b'#'; left + 1]
            })
        };
        let text = format!("mtllib small.mtl huge.mtl\n{TRIANGLE}f 1 2 3\n");
        let e = import_obj_capped("a.obj", text.as_bytes(), &mut read, limit).unwrap_err();
        assert!(
            e.to_string().contains("mtllib files are more than 100"),
            "{e}"
        );
        assert_eq!(
            asked,
            [
                ("small.mtl".to_string(), 100),
                ("huge.mtl".to_string(), 100 - small.len())
            ]
        );
        // Alone, a file of exactly the cap is read; one byte more is refused.
        for (len, ok) in [(100, true), (101, false)] {
            let mut read = |_: &str, left: usize| {
                assert_eq!(left, 100);
                let mut bytes = b"newmtl a\n".to_vec();
                bytes.resize(len, b'#');
                Ok(bytes)
            };
            let one = format!("mtllib a.mtl\n{TRIANGLE}f 1 2 3\n");
            let got = import_obj_capped("a.obj", one.as_bytes(), &mut read, limit);
            assert_eq!(got.is_ok(), ok, "{len}");
        }
    }

    #[test]
    fn a_missing_mtllib_is_asked_for_and_warned_about_once() {
        let mut reads = 0;
        let mut read = |_: &str, _: usize| {
            reads += 1;
            Err(AssetError::Mesh("no file".into()))
        };
        let text = format!("mtllib a.mtl\nmtllib a.mtl\n{TRIANGLE}f 1 2 3\n");
        let scene = import_obj_capped("a.obj", text.as_bytes(), &mut read, CAPS).unwrap();
        assert_eq!(reads, 1);
        assert_eq!(scene.warnings.len(), 1, "{:?}", scene.warnings);
    }

    #[test]
    fn materials_and_textures_past_the_cap_are_refused() {
        let text = format!("mtllib a.mtl b.mtl\n{TRIANGLE}f 1 2 3\n");
        // Three materials across two files against a cap of two.
        let mut read = |rel: &str, _: usize| {
            Ok(if rel == "a.mtl" {
                b"newmtl one\nnewmtl two\n".to_vec()
            } else {
                b"newmtl three\n".to_vec()
            })
        };
        let e = import_obj_capped("a.obj", text.as_bytes(), &mut read, caps(12, 2)).unwrap_err();
        assert!(
            e.to_string().contains("b.mtl: more than 2 materials"),
            "{e}"
        );
        assert!(import_obj_capped("a.obj", text.as_bytes(), &mut read, caps(12, 3)).is_ok());
        // One material that names a texture three times.
        let mut read = |_: &str, _: usize| {
            Ok(b"newmtl one\nmap_Kd a.png\nmap_Kd b.png\nmap_Kd c.png\n".to_vec())
        };
        let one = format!("mtllib a.mtl\n{TRIANGLE}f 1 2 3\n");
        let e = import_obj_capped("a.obj", one.as_bytes(), &mut read, caps(12, 2)).unwrap_err();
        assert!(e.to_string().contains("more than 2 textures"), "{e}");
    }

    #[test]
    fn group_and_material_lines_with_no_face_after_them_make_no_runs() {
        // Runs that would be empty are replaced, so the submeshes are those every face made.
        let text = format!(
            "{TRIANGLE}g a\no b\ng c\nf 1 2 3\ng d\ng e\nusemtl x\nusemtl y\nf 1 2 3\nf 1 2 3\ng f\ng g\n"
        );
        let scene = import_obj_capped("a.obj", text.as_bytes(), &mut no_files, CAPS).unwrap();
        let runs: Vec<(u32, u32)> = scene.meshes[0]
            .submeshes
            .iter()
            .map(|s| (s.first_index, s.index_count))
            .collect();
        assert_eq!(runs, [(0, 3), (3, 6)]);
    }

    #[test]
    fn warnings_past_the_cap_are_counted_in_one_entry() {
        let mut text = String::from(TRIANGLE);
        for i in 0..100 {
            text.push_str(&format!("usemtl m{i}\n"));
        }
        text.push_str("f 1 2 3\n");
        let scene = import_obj_capped("a.obj", text.as_bytes(), &mut no_files, CAPS).unwrap();
        assert_eq!(scene.warnings.len(), MAX_OBJ_WARNINGS + 1);
        assert_eq!(
            scene.warnings[0],
            "a.obj: material m0 is not in a loaded mtllib"
        );
        assert_eq!(
            scene.warnings.last().unwrap(),
            &format!("a.obj: {} more warnings left out", 100 - MAX_OBJ_WARNINGS)
        );
        // Bad map_Kd paths in a `.mtl` count against the same cap.
        let mut mtl = String::from("newmtl one\n");
        for _ in 0..100 {
            mtl.push_str("map_Kd ../../../out.png\n");
        }
        let mut read = |_: &str, _: usize| Ok(mtl.clone().into_bytes());
        let text = format!("mtllib a.mtl\n{TRIANGLE}f 1 2 3\n");
        let scene = import_obj_capped("a.obj", text.as_bytes(), &mut read, CAPS).unwrap();
        assert_eq!(scene.warnings.len(), MAX_OBJ_WARNINGS + 1);
        assert!(
            scene.warnings[0].contains("map_Kd ../../../out.png"),
            "{:?}",
            scene.warnings[0]
        );
    }

    #[test]
    fn distinct_mtllib_names_past_the_cap_are_refused() {
        let mut reads = 0;
        let mut read = |_: &str, _: usize| {
            reads += 1;
            Err(AssetError::Mesh("no file".into()))
        };
        let mut text = String::new();
        for i in 0..1000 {
            text.push_str(&format!("mtllib a{i}.mtl\n"));
        }
        text.push_str(TRIANGLE);
        text.push_str("f 1 2 3\n");
        let e = import_obj_capped("a.obj", text.as_bytes(), &mut read, caps(12, 4)).unwrap_err();
        assert!(
            e.to_string().contains("line 5: more than 4 mtllib files"),
            "{e}"
        );
        assert_eq!(reads, 4);
    }

    /// Set in the child that runs [`long_lines_allocate_nothing_in_proportion`] alone.
    const ALONE: &str = "EUC_OBJ_IMPORT_ALLOCATION_ALONE";

    // The test binary's allocator, so a test can read the largest single allocation.
    #[global_allocator]
    static COUNTING: euc_memory::CountingAllocator = euc_memory::CountingAllocator::new();

    /// The most one import of the inputs below may allocate at once. The old code allocated
    /// 40 MB for the long face, 32 MB of runs for the `g` lines and 24 MB of warnings for the
    /// `usemtl` lines.
    const BOUND: u64 = 64 * 1024;

    #[test]
    fn long_lines_allocate_nothing_in_proportion() {
        if std::env::var_os(ALONE).is_none() {
            // The allocator counts every thread, and the other tests in this binary allocate on
            // theirs, so this test measures in a child that runs it alone.
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "obj_import::tests::long_lines_allocate_nothing_in_proportion",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("test result: ok. 1 passed"), "{stdout}");
            return;
        }
        let largest = |text: &str, caps: Caps| {
            COUNTING.reset_largest();
            let result = import_obj_capped("a.obj", text.as_bytes(), &mut no_files, caps);
            (result, COUNTING.largest_allocation())
        };

        // A face of two million corners against a cap of twelve.
        let long = format!("{TRIANGLE}{}", face(2_000_000));
        let (result, bytes) = largest(&long, caps(12, 4));
        println!("long face: largest allocation {bytes} bytes");
        assert!(
            bytes <= BOUND,
            "the long face allocated {bytes} bytes at once"
        );
        assert!(result.unwrap_err().to_string().contains("triangle corners"));

        // Two million `g` lines, then one face.
        let mut groups = String::from(TRIANGLE);
        groups.push_str(&"g\n".repeat(2_000_000));
        groups.push_str("f 1 2 3\n");
        let (result, bytes) = largest(&groups, CAPS);
        println!("g lines: largest allocation {bytes} bytes");
        assert!(
            bytes <= BOUND,
            "the g lines allocated {bytes} bytes at once"
        );
        assert_eq!(result.unwrap().meshes[0].submeshes.len(), 1);

        // A million unknown materials, then one face.
        let mut switches = String::from(TRIANGLE);
        switches.push_str(&"usemtl x\n".repeat(1_000_000));
        switches.push_str("f 1 2 3\n");
        let (result, bytes) = largest(&switches, CAPS);
        println!("usemtl lines: largest allocation {bytes} bytes");
        assert!(
            bytes <= BOUND,
            "the usemtl lines allocated {bytes} bytes at once"
        );
        assert_eq!(result.unwrap().warnings.len(), MAX_OBJ_WARNINGS + 1);
    }
}
