//! The neutral sample level in `engine/content/world/sample/cells/main/`: a floor, a few
//! boxes, a ramp, a mesh from a file, a sun, a lamp and a spawn marker. Tests check that the
//! files on disk are what [`sample_level`] writes.

use std::path::Path;

use crate::actor::Actor;
use crate::component::{
    tags_value, Collider, Light, LightKind, Marker, MaterialTint, MeshShape, StaticMesh, Transform,
    COLLIDER, LIGHT, MARKER, MATERIAL_TINT, STATIC_MESH, TAGS,
};
use crate::document::{LevelPath, WorldDocument};

/// Where the sample level lives, under the project root.
pub fn sample_path(project: &Path) -> LevelPath {
    LevelPath::new(project.join("engine/content"), "sample", "main")
}

fn crate_box(guid: u64, name: &str, at: [f64; 3], size: f64, color: [f64; 3]) -> Actor {
    Actor::new(guid, name)
        .with_transform(Transform::at(at))
        .with(
            STATIC_MESH,
            StaticMesh::primitive(MeshShape::Box, [size; 3]).to_value(),
        )
        .with(MATERIAL_TINT, MaterialTint::color(color).to_value())
        .with(COLLIDER, Collider::boxed([size; 3], "wood").to_value())
        .with(TAGS, tags_value(&["prop"]))
}

/// The sample level, not yet saved.
pub fn sample_level(project: &Path) -> WorldDocument {
    let mut doc = WorldDocument::create(project, sample_path(project));
    let id = |n: u64| 0x5a4d_0000_0000_0000 | n;
    doc.insert(
        Actor::new(id(1), "Floor")
            .with_transform(Transform::at([0.0, 0.0, 0.0]))
            .with(
                STATIC_MESH,
                StaticMesh::primitive(MeshShape::Plane, [24.0, 0.0, 24.0]).to_value(),
            )
            .with(
                MATERIAL_TINT,
                MaterialTint::color([0.55, 0.56, 0.58]).to_value(),
            )
            .with(
                COLLIDER,
                Collider {
                    offset: [0.0, -0.1, 0.0],
                    ..Collider::boxed([24.0, 0.2, 24.0], "concrete")
                }
                .to_value(),
            ),
    );
    let mut props = vec![
        crate_box(id(2), "Box A", [-2.0, 0.5, -1.0], 1.0, [0.8, 0.45, 0.2]),
        crate_box(id(3), "Box B", [-0.6, 0.5, -1.4], 1.0, [0.25, 0.5, 0.8]),
        crate_box(id(4), "Box C", [-1.4, 1.5, -1.2], 1.0, [0.85, 0.8, 0.3]),
    ];
    for prop in &mut props {
        prop.folder = "Props".into();
    }
    for prop in props {
        doc.insert(prop);
    }
    let ramp = Transform {
        position: [3.0, 0.75, 0.0],
        rotation_deg: [0.0, 0.0, 15.0],
        scale: [1.0; 3],
    };
    doc.insert(
        Actor::new(id(5), "Ramp")
            .with_transform(ramp)
            .with(
                STATIC_MESH,
                StaticMesh::primitive(MeshShape::Box, [5.0, 0.3, 2.0]).to_value(),
            )
            .with(
                MATERIAL_TINT,
                MaterialTint::color([0.4, 0.6, 0.4]).to_value(),
            )
            .with(
                COLLIDER,
                Collider::boxed([5.0, 0.3, 2.0], "wood").to_value(),
            ),
    );
    let mut mesh = Actor::new(id(6), "Mesh box")
        .with_transform(Transform::at([0.5, 0.0, 2.5]))
        .with(
            STATIC_MESH,
            StaticMesh::asset("engine/content/meshes/box.gltf").to_value(),
        )
        .with(COLLIDER, {
            Collider {
                offset: [0.5, 0.5, 0.5],
                ..Collider::boxed([1.0; 3], "wood")
            }
            .to_value()
        });
    mesh.folder = "Props".into();
    doc.insert(mesh);
    let sun = Transform {
        position: [0.0, 8.0, 0.0],
        rotation_deg: [-50.0, 30.0, 0.0],
        scale: [1.0; 3],
    };
    doc.insert(
        Actor::new(id(7), "Sun")
            .with_transform(sun)
            .with(LIGHT, Light::sun().to_value()),
    );
    let lamp = Light {
        kind: LightKind::Point,
        color: [1.0, 0.8, 0.55],
        intensity: 600.0,
        range: 8.0,
        ..Light::default()
    };
    doc.insert(
        Actor::new(id(8), "Lamp")
            .with_transform(Transform::at([-1.0, 3.0, 1.5]))
            .with(LIGHT, lamp.to_value()),
    );
    doc.insert(
        Actor::new(id(9), "Spawn")
            .with_transform(Transform::at([0.0, 0.0, 5.0]))
            .with(MARKER, Marker::new("spawn").to_value()),
    );
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the sample level into the source tree: `cargo test -p euc_editor_world --
    /// --ignored write_sample_level`.
    #[test]
    #[ignore]
    fn write_sample_level() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(4)
            .unwrap();
        let mut doc = sample_level(project);
        doc.save().unwrap();
    }
}
