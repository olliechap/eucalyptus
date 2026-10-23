//! Built-in placeholders for content that is missing or does not load, made in code: a magenta
//! checker texture, a unit box scene with a magenta material, and a short click.
//!
//! [`Content`](crate::Content) hands them out in development, with a logged warning, so a
//! broken reference shows up in the game instead of stopping it. A packaged cook refuses a
//! missing reference instead ([`Cooker::cook`](crate::Cooker::cook)).

use crate::ir::{MaterialIr, NodeIr, Submesh, Transform};
use crate::mesh::generate_tangents;
use crate::{MeshIr, PcmWav, Pixels, SceneIr, TextureIr};

/// Width and height of the placeholder texture, in texels.
pub const PLACEHOLDER_TEXTURE_SIZE: u32 = 8;
/// Linear magenta, the colour of every placeholder.
pub const PLACEHOLDER_COLOR: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
/// Sample rate of the placeholder click.
pub const PLACEHOLDER_SAMPLE_RATE: u32 = 48_000;

/// Which placeholder an asset got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlaceholderKind {
    Texture,
    Scene,
    Sound,
}

/// An 8x8 magenta and black checker of 2x2-texel squares, sRGB.
pub fn placeholder_texture(name: &str) -> TextureIr {
    let n = PLACEHOLDER_TEXTURE_SIZE;
    let mut pixels = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let on = (x / 2 + y / 2) % 2 == 0;
            pixels.extend_from_slice(if on {
                &[255, 0, 255, 255]
            } else {
                &[0, 0, 0, 255]
            });
        }
    }
    TextureIr {
        name: name.to_string(),
        width: n,
        height: n,
        pixels: Pixels::Rgba8(pixels),
        srgb: true,
    }
}

/// A magenta material with no textures.
pub fn placeholder_material() -> MaterialIr {
    MaterialIr {
        name: "placeholder".into(),
        base_color: PLACEHOLDER_COLOR,
        roughness: 0.6,
        metallic: 0.0,
        ..MaterialIr::default()
    }
}

/// A unit box (1 m on a side, centred on the origin) with normals, UVs and tangents.
pub fn placeholder_mesh() -> MeshIr {
    // Each face: its normal and two axes across it.
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    let mut mesh = MeshIr {
        name: "placeholder".into(),
        ..MeshIr::default()
    };
    for (n, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for (su, sv) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = [0, 1, 2].map(|i| 0.5 * (n[i] + su * u[i] + sv * v[i]));
            mesh.positions.push(p);
            mesh.normals.push(n);
            // V runs down the texture, as glTF's does.
            mesh.uv0.push([(su + 1.0) * 0.5, (1.0 - sv) * 0.5]);
        }
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh.tangents = generate_tangents(&mesh.positions, &mesh.normals, &mesh.uv0, &mesh.indices);
    mesh.submeshes = vec![Submesh {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: Some(0),
    }];
    mesh
}

/// A scene of one node drawing [`placeholder_mesh`] with [`placeholder_material`].
pub fn placeholder_scene(name: &str) -> SceneIr {
    SceneIr {
        name: name.to_string(),
        nodes: vec![NodeIr {
            name: "placeholder".into(),
            parent: None,
            children: Vec::new(),
            transform: Transform::default(),
            mesh: Some(0),
            skin: None,
        }],
        roots: vec![0],
        meshes: vec![placeholder_mesh()],
        materials: vec![placeholder_material()],
        warnings: vec![format!("{name} is a placeholder")],
        ..SceneIr::default()
    }
}

/// A 10 ms mono click: a short decaying burst at 1 kHz.
pub fn placeholder_sound() -> PcmWav {
    let rate = PLACEHOLDER_SAMPLE_RATE as f32;
    let samples = (0..PLACEHOLDER_SAMPLE_RATE / 100)
        .map(|i| {
            let t = i as f32 / rate;
            0.5 * (-t * 600.0).exp() * (std::f32::consts::TAU * 1000.0 * t).sin()
        })
        .collect();
    PcmWav {
        sample_rate: PLACEHOLDER_SAMPLE_RATE,
        channels: 1,
        samples,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_valid_and_magenta() {
        let texture = placeholder_texture("missing");
        texture.validate().unwrap();
        let Pixels::Rgba8(pixels) = &texture.pixels else {
            panic!("8-bit")
        };
        assert_eq!(&pixels[..4], &[255, 0, 255, 255]);
        assert_eq!(&pixels[8..12], &[0, 0, 0, 255]);
        let mesh = placeholder_mesh();
        mesh.validate().unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.bounds(), Some(([-0.5; 3], [0.5; 3])));
        // Every triangle winds counter-clockwise around its outward normal.
        for tri in mesh.indices.chunks(3) {
            let p = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
            let e1 = [0, 1, 2].map(|k| p[1][k] - p[0][k]);
            let e2 = [0, 1, 2].map(|k| p[2][k] - p[0][k]);
            let cross = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let n = mesh.normals[tri[0] as usize];
            assert!(cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2] > 0.0);
        }
        let scene = placeholder_scene("missing");
        assert_eq!(scene.materials[0].base_color, PLACEHOLDER_COLOR);
        assert_eq!(scene.triangle_count(), 12);
        let click = placeholder_sound();
        assert_eq!(click.samples.len(), 480);
        assert!(click.samples.iter().all(|s| s.abs() <= 0.5));
        assert!(click.samples.iter().any(|s| s.abs() > 0.1));
    }
}
