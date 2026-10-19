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
