//! FBX import runs in the `eucalyptus-cook fbx-worker` process.

use euc_asset_pipeline::{FbxWorker, SceneIr};

/// A one-quad ASCII FBX in centimetres with Z up.
const QUAD_FBX: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 1000, "Geometry::Quad", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,100,0,0,100,0,100,0,0,100
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
		GeometryVersion: 124
	}
	Model: 2000, "Model::Quad", "Mesh" {
		Version: 232
	}
	Material: 3000, "Material::Paint", "" {
		Version: 102
		ShadingModel: "phong"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",0.5,0.25,1
		}
	}
}
Connections:  {
	C: "OO",2000,0
	C: "OO",1000,2000
	C: "OO",3000,2000
}
"#;

fn worker() -> FbxWorker {
    FbxWorker::with_program(env!("CARGO_BIN_EXE_eucalyptus-cook"))
}

fn quad_scene() -> SceneIr {
    worker().import(QUAD_FBX.as_bytes()).unwrap()
}

#[test]
fn the_worker_imports_an_fbx_quad_in_engine_space() {
    let scene = quad_scene();
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.name, "Quad");
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(
        mesh.vertex_count(),
        4,
        "corners with equal attributes merge"
    );
    // Centimetres become metres, and Z up becomes Y up once the node places the mesh.
    let node = scene.nodes.iter().position(|n| n.mesh == Some(0)).unwrap();
    let placed = euc_asset_pipeline::ImportedMesh::from_scene(&scene).unwrap();
    let (min, max) = euc_asset_pipeline::mesh_bounds(&placed.positions).unwrap();
    for axis in 0..3 {
        let want_max = [1.0, 1.0, 0.0][axis];
        assert!(min[axis].abs() < 1e-4, "{min:?}");
        assert!((max[axis] - want_max).abs() < 1e-4, "{max:?}");
    }
    let m = scene.world_matrix(node as u32);
    for n in &mesh.normals {
        let world_z: f32 = (0..3).map(|c| m[c][2] * n[c]).sum();
        assert!((world_z.abs() - 1.0).abs() < 1e-4, "normal {n:?}");
    }
    assert_eq!(scene.materials[0].name, "Paint");
    assert_eq!(mesh.submeshes[0].material, Some(0));
    assert_eq!(scene.nodes[node].name, "Quad");
}

#[test]
fn a_hostile_fbx_fails_in_the_worker_not_here() {
    let err = worker()
        .import(b"Kaydara FBX Binary  \0\x1a\0garbage")
        .unwrap_err();
    assert!(err.to_string().starts_with("fbx:"), "{err}");
    let err = worker().import(&[0xff; 4096]).unwrap_err();
    assert!(err.to_string().starts_with("fbx:"), "{err}");
    // The parent is fine and the next import works.
    assert_eq!(quad_scene().meshes.len(), 1);
}

/// A quad with two blend shapes, a diffuse map in a file beside it and an embedded normal map.
/// `{normal_png}` is the normal map's PNG in base64.
const CHARACTER_FBX: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 1000, "Geometry::Face", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,100,0,0,100,0,100,0,0,100
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
		GeometryVersion: 124
		LayerElementUV: 0 {
			Version: 101
			Name: "map1"
			MappingInformationType: "ByPolygonVertex"
			ReferenceInformationType: "Direct"
			UV: *8 {
				a: 0,0,1,0,1,1,0,1
			}
		}
		Layer: 0 {
			Version: 100
			LayerElement:  {
				Type: "LayerElementUV"
				TypedIndex: 0
			}
		}
	}
	Geometry: 1100, "Geometry::Smile", "Shape" {
		Version: 100
		Indexes: *2 {
			a: 2,3
		}
		Vertices: *6 {
			a: 0,0,10,0,0,10
		}
		Normals: *6 {
			a: 0,0,0,0,0,0
		}
	}
	Geometry: 1101, "Geometry::Blink", "Shape" {
		Version: 100
		Indexes: *1 {
			a: 0
		}
		Vertices: *3 {
			a: 5,0,0
		}
		Normals: *3 {
			a: 0,0,0
		}
	}
	Model: 2000, "Model::Face", "Mesh" {
		Version: 232
	}
	Deformer: 1200, "Deformer::Face", "BlendShape" {
		Version: 100
	}
	Deformer: 1300, "SubDeformer::Smile", "BlendShapeChannel" {
		Version: 100
		DeformPercent: 0
		FullWeights: *1 {
			a: 100
		}
	}
	Deformer: 1301, "SubDeformer::Blink", "BlendShapeChannel" {
		Version: 100
		DeformPercent: 0
		FullWeights: *1 {
			a: 100
		}
	}
	Material: 3000, "Material::Skin", "" {
		Version: 102
		ShadingModel: "phong"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",1,1,1
		}
	}
	Video: 5000, "Video::SkinNormal", "Clip" {
		Type: "Clip"
		FileName: "skin_n.png"
		RelativeFilename: "skin_n.png"
		Content: , "{normal_png}"
	}
	Texture: 4000, "Texture::SkinColor", "" {
		Type: "TextureVideoClip"
		Version: 202
		TextureName: "Texture::SkinColor"
		FileName: "D:/art/hero/tex/skin.png"
		RelativeFilename: "tex/skin.png"
	}
	Texture: 4001, "Texture::SkinNormal", "" {
		Type: "TextureVideoClip"
		Version: 202
		TextureName: "Texture::SkinNormal"
		FileName: "skin_n.png"
		RelativeFilename: "skin_n.png"
	}
}
Connections:  {
	C: "OO",2000,0
	C: "OO",1000,2000
	C: "OO",3000,2000
	C: "OO",1200,1000
	C: "OO",1300,1200
	C: "OO",1301,1200
	C: "OO",1100,1300
	C: "OO",1101,1301
	C: "OP",4000,3000, "DiffuseColor"
	C: "OP",4001,3000, "NormalMap"
	C: "OO",5000,4001
}
"#;

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn png(rgba: [u8; 4]) -> Vec<u8> {
    euc_asset_pipeline::encode_png(2, 2, &rgba.repeat(4)).unwrap()
}

fn character_fbx() -> String {
    CHARACTER_FBX.replace("{normal_png}", &base64(&png([128, 128, 255, 255])))
}

#[test]
fn blend_shapes_become_morph_targets() {
    let scene = worker().import(character_fbx().as_bytes()).unwrap();
    let mesh = &scene.meshes[0];
    let names: Vec<&str> = mesh.morph_targets.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Smile", "Blink"]);
    for target in &mesh.morph_targets {
        assert_eq!(target.deltas.len(), mesh.vertex_count());
        assert_eq!(target.normal_deltas.len(), mesh.vertex_count());
    }
    // Ten centimetres for two vertices, five for one; the rest stay still.
    let moved = |deltas: &[[f32; 3]]| -> Vec<f32> {
        let mut lengths: Vec<f32> = deltas
            .iter()
            .map(|d| d.iter().map(|c| c * c).sum::<f32>().sqrt())
            .filter(|l| *l > 1e-6)
            .collect();
        lengths.sort_by(f32::total_cmp);
        lengths
    };
    let smile = moved(&mesh.morph_targets[0].deltas);
    assert_eq!(smile.len(), 2, "{smile:?}");
    assert!(smile.iter().all(|l| (l - 0.1).abs() < 1e-5), "{smile:?}");
    let blink = moved(&mesh.morph_targets[1].deltas);
    assert_eq!(blink.len(), 1, "{blink:?}");
    assert!((blink[0] - 0.05).abs() < 1e-5, "{blink:?}");
}

#[test]
fn fbx_textures_become_assets() {
    use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
    use euc_asset_pipeline::{
        decode_cooked_mesh, decode_material, CookMode, CookTarget, CookedScene, Cooker,
        TextureUsage,
    };

    let root = std::env::temp_dir().join(format!("euc-fbx-textures-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let content = root.join("content");
    std::fs::create_dir_all(content.join("chars/tex")).unwrap();
    std::fs::write(content.join("chars/hero.fbx"), character_fbx()).unwrap();
    std::fs::write(
        content.join("chars/tex/skin.png"),
        png([200, 150, 120, 255]),
    )
    .unwrap();

    let mut cooker = Cooker::new(&root, &content).unwrap();
    cooker.set_fbx_worker(worker());
    let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let hero = report
        .sources
        .iter()
        .find(|s| s.path == "chars/hero.fbx")
        .unwrap();
    assert!(
        hero.references.contains(&"chars/tex/skin.png".to_string()),
        "{:?}",
        hero.references
    );
    let scene = hero
        .artifacts
        .iter()
        .find(|a| a.id == hero.id)
        .map(|a| CookedScene::decode(&a.bytes).unwrap())
        .unwrap();
    let skin = db.by_path("chars/tex/skin.png").unwrap();
    assert_eq!(scene.textures.len(), 2, "{:?}", scene.textures);
    let color = &scene.textures[0];
    assert_eq!(color.usage, TextureUsage::Color);
    assert_eq!(color.external.as_deref(), Some("chars/tex/skin.png"));
    assert_eq!(color.id, skin, "the external image is its own asset");
    let normal = &scene.textures[1];
    assert_eq!(normal.usage, TextureUsage::Normal);
    assert_eq!(normal.external, None);
    assert_ne!(normal.id, AssetId::NONE);
    let embedded = hero.artifacts.iter().find(|a| a.id == normal.id).unwrap();
    assert_eq!(embedded.type_id, types::TEXTURE);

    let ids: Vec<AssetId> = scene.textures.iter().map(|t| t.id).collect();
    let material = hero
        .artifacts
        .iter()
        .find(|a| a.type_id == types::MATERIAL)
        .map(|a| decode_material(&a.bytes, &ids).unwrap())
        .unwrap();
    assert_eq!(material.base_color_texture.map(|t| t.texture), Some(0));
    assert_eq!(material.normal_texture.map(|t| t.texture), Some(1));

    // The cooked mesh keeps both targets.
    let mesh = hero
        .artifacts
        .iter()
        .find(|a| a.type_id == types::MESH)
        .map(|a| decode_cooked_mesh(&a.bytes).unwrap())
        .unwrap();
    assert_eq!(mesh.morph_targets.len(), 2);
    let _ = std::fs::remove_dir_all(&root);
}

/// APIPE-24: the scene's embedded images are held to a decoded-byte budget; the character's one
/// embedded normal map is 2×2 at 8-bit RGBA, 16 bytes.
#[test]
fn an_fbx_over_its_embedded_image_budget_is_refused() {
    let fbx = character_fbx();
    let err = euc_asset_pipeline::import_fbx_within(fbx.as_bytes(), 15).unwrap_err();
    assert!(err.to_string().contains("more than 15 bytes"), "{err}");
    let scene = euc_asset_pipeline::import_fbx_within(fbx.as_bytes(), 16).unwrap();
    assert!(!scene.textures.is_empty());
}

/// APIPE-24: the parent reads at most its cap of the worker's output, then kills the worker.
#[test]
fn a_worker_output_over_the_cap_is_refused() {
    let err = worker().import_capped(QUAD_FBX.as_bytes(), 16).unwrap_err();
    assert!(err.to_string().contains("larger than 16 bytes"), "{err}");
    // The cap is not reached by an ordinary scene, and the next import works.
    assert_eq!(quad_scene().meshes.len(), 1);
}

/// A stand-in worker for APIPE-45: a shell script that behaves badly, in a folder of its own.
/// It answers `probe` by exiting, and is probed until it runs: another test spawning a child
/// at the same moment can hold the script's write descriptor between its fork and exec, and the
/// kernel then refuses to run it (`ETXTBSY`) for a moment (#979 review C1).
#[cfg(unix)]
fn bad_worker(name: &str, script: &str) -> (FbxWorker, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fbx_bad_worker_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("worker.sh");
    std::fs::write(
        &path,
        format!("#!/bin/sh\nif [ \"$1\" = probe ]; then exit 0; fi\n{script}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut tries = 0;
    loop {
        match std::process::Command::new(&path).arg("probe").status() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 200 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            status => {
                assert!(status.unwrap().success(), "the stand-in worker runs");
                break;
            }
        }
    }
    (FbxWorker::with_program(&path), dir)
}

/// APIPE-45: a worker that never exits is killed at its limit and the import fails: one that
/// never writes, and one that writes, closes its output and stays.
#[cfg(unix)]
#[test]
#[allow(clippy::disallowed_methods)] // wall time: how long the parent waited
fn a_worker_that_never_exits_is_killed_at_its_limit() {
    let limit = std::time::Duration::from_millis(500);
    for (name, script) in [
        ("silent", "exec sleep 600"),
        ("lingering", "printf x\nexec sleep 600 >&-"),
    ] {
        let (worker, dir) = bad_worker(name, script);
        let start = std::time::Instant::now();
        let err = worker
            .import_within(QUAD_FBX.as_bytes(), 1 << 20, limit)
            .unwrap_err();
        let waited = start.elapsed();
        let _ = std::fs::remove_dir_all(dir);
        assert!(
            err.to_string().contains("did not finish within 0.5 s"),
            "{name}: {err}"
        );
        assert!(
            waited >= limit && waited < std::time::Duration::from_secs(30),
            "{name}: waited {waited:?}"
        );
    }
}

/// APIPE-45: a worker that keeps writing after the parent stops reading, at its cap, is killed;
/// the parent read at most the cap and returns well before the worker's limit.
#[cfg(unix)]
#[test]
#[allow(clippy::disallowed_methods)] // wall time: how long the parent waited
fn a_worker_writing_past_the_cap_is_killed() {
    let (worker, dir) = bad_worker("flood", "exec cat /dev/zero");
    let start = std::time::Instant::now();
    let err = worker
        .import_within(
            QUAD_FBX.as_bytes(),
            1 << 20,
            std::time::Duration::from_secs(120),
        )
        .unwrap_err();
    let waited = start.elapsed();
    let _ = std::fs::remove_dir_all(dir);
    assert!(
        err.to_string().contains("larger than 1048576 bytes"),
        "{err}"
    );
    assert!(
        waited < std::time::Duration::from_secs(60),
        "waited {waited:?}"
    );
}
