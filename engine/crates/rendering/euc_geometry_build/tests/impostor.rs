//! The impostor baker (GEOM-05), on meshes generated here: what each frame shows is checked
//! against what the shape must look like from that direction.

use euc_geometry_build::impostor::{
    bake_impostor, BakeAlpha, BakeMaterial, BakeMesh, BakeSection, BakeTexture, BakedFrame,
    ImpostorBake, ImpostorBakeError, ImpostorSettings,
};
use euc_geometry_format::impostor::{
    frame_basis, frame_direction, frames_around, Impostor, ImpostorLayout,
};

/// A mesh that owns its streams.
#[derive(Clone, Default)]
struct Mesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 4]>,
    uv0: Vec<[f32; 2]>,
    indices: Vec<u32>,
    sections: Vec<BakeSection>,
}

impl Mesh {
    fn bake(&self) -> BakeMesh<'_> {
        BakeMesh {
            positions: &self.positions,
            normals: &self.normals,
            tangents: &self.tangents,
            uv0: &self.uv0,
            indices: &self.indices,
            sections: &self.sections,
        }
    }

    fn one_section(mut self) -> Self {
        self.sections = vec![BakeSection {
            first_index: 0,
            index_count: self.indices.len() as u32,
            material: 0,
        }];
        self
    }
}

/// A unit sphere at the origin, wound counter-clockwise seen from outside.
fn sphere(rings: u32, segments: u32) -> Mesh {
    let mut mesh = Mesh::default();
    for ring in 0..=rings {
        let polar = std::f32::consts::PI * ring as f32 / rings as f32;
        for segment in 0..=segments {
            let around = std::f32::consts::TAU * segment as f32 / segments as f32;
            let p = [
                polar.sin() * around.cos(),
                polar.cos(),
                polar.sin() * around.sin(),
            ];
            mesh.positions.push(p);
            mesh.normals.push(p);
        }
    }
    let row = segments + 1;
    for ring in 0..rings {
        for segment in 0..segments {
            let a = ring * row + segment;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            mesh.indices.extend([a, b, c, b, d, c]);
        }
    }
    mesh.one_section()
}

/// The six faces of a box, each its own section and material: +X, -X, +Y, -Y, +Z, -Z.
fn cuboid(half: [f32; 3]) -> Mesh {
    let mut mesh = Mesh::default();
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    for (face, (n, u, v)) in faces.iter().enumerate() {
        let first = mesh.positions.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            mesh.positions.push(std::array::from_fn(|i| {
                (n[i] + u[i] * su + v[i] * sv) * half[i]
            }));
            mesh.normals.push(*n);
        }
        // u x v is the face's normal, so this winds counter-clockwise seen from outside.
        mesh.sections.push(BakeSection {
            first_index: mesh.indices.len() as u32,
            index_count: 6,
            material: face as u32,
        });
        mesh.indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    mesh
}

const FACE_COLORS: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 0.0],
    [1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0],
    [1.0, 1.0, 0.0],
];

fn face_materials() -> Vec<BakeMaterial<'static>> {
    FACE_COLORS
        .iter()
        .enumerate()
        .map(|(i, c)| BakeMaterial {
            base_color: [c[0], c[1], c[2], 1.0],
            roughness: 0.25 + 0.1 * i as f32,
            metallic: 0.1 * i as f32,
            ..BakeMaterial::default()
        })
        .collect()
}

/// A square in the XY plane facing +Z, two units a side, with uvs and tangents.
fn quad() -> Mesh {
    Mesh {
        positions: vec![
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; 4],
        uv0: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        sections: Vec::new(),
    }
    .one_section()
}

fn settings(layout: ImpostorLayout, frames: u16, frame_px: u16) -> ImpostorSettings {
    ImpostorSettings {
        layout,
        frames,
        atlas_px: u32::from(frames) * u32::from(frame_px),
        supersample: 2,
        dilate_px: 4,
    }
}

/// The frame of a sphere layout that looks along `axis` (a signed unit axis).
fn axis_frame(frames: u16, axis: [f32; 3]) -> u32 {
    let mut best = (0, -2.0f32);
    for y in 0..frames {
        for x in 0..frames {
            let d = frame_direction(ImpostorLayout::Sphere, frames, x, y);
            let along = d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2];
            if along > best.1 {
                best = (u32::from(y) * u32::from(frames) + u32::from(x), along);
            }
        }
    }
    assert!(best.1 > 0.9999, "no frame looks along {axis:?}");
    best.0
}

fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance)
}

#[test]
fn a_sphere_fills_the_disc_of_every_frame() {
    let mesh = sphere(48, 96);
    let materials = [BakeMaterial::default()];
    for layout in [ImpostorLayout::Sphere, ImpostorLayout::Hemisphere] {
        let settings = settings(layout, 4, 64);
        let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
        let bounds = bake.bounds();
        // The mesh's sphere with a texel's margin.
        assert!(bounds.center.iter().all(|v| v.abs() < 1e-3));
        assert!(
            (bounds.radius - (1.0 + 2.0 / 64.0)).abs() < 1e-3,
            "{bounds:?}"
        );
        let disc = std::f32::consts::FRAC_PI_4 / (bounds.radius * bounds.radius);
        for index in 0..bake.frame_count() {
            let frame = bake.render_frame(index);
            let mean: f32 = (0..64u16)
                .flat_map(|y| (0..64u16).map(move |x| (x, y)))
                .map(|(x, y)| frame.alpha(x, y))
                .sum::<f32>()
                / 4096.0;
            assert!(
                (mean - disc).abs() < 0.01,
                "frame {index}: {mean} of {disc}"
            );
            assert!(frame.coverage() >= mean);
            // Full in the middle, empty in the corners, and never touching the edge.
            assert_eq!(frame.alpha(32, 32), 1.0);
            assert_eq!(frame.alpha(1, 1), 0.0);
            for i in 0..64 {
                for (x, y) in [(i, 0), (i, 63), (0, i), (63, i)] {
                    assert_eq!(frame.alpha(x, y), 0.0, "frame {index} touches its edge");
                }
            }
        }
        let frames = (0..bake.frame_count())
            .map(|i| bake.render_frame(i))
            .collect();
        let (impostor, stats) = bake.assemble(frames).unwrap();
        assert_eq!(
            (stats.frames, stats.frame_px, stats.atlas_px),
            (16, 64, 256)
        );
        assert_eq!(stats.levels, 5);
        assert_eq!(stats.triangles, 48 * 96 * 2);
        assert_eq!(stats.empty_frames, 0);
        assert!(
            stats.coverage > disc && stats.coverage < disc + 0.05,
            "{stats:?}"
        );
        assert_eq!(impostor.bounds, bounds);
        assert_eq!(impostor.level_count(), 5);
        impostor.validate().unwrap();
    }
}

#[test]
fn depth_and_normals_are_the_spheres() {
    let mesh = sphere(64, 128);
    let materials = [BakeMaterial::default()];
    let settings = settings(ImpostorLayout::Sphere, 5, 64);
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    let radius = bake.bounds().radius;
    let mut checked = 0;
    for index in [0, 7, 12, 18, 24] {
        let frame = bake.render_frame(index);
        for y in 0..64u16 {
            for x in 0..64u16 {
                let u = ((f32::from(x) + 0.5) / 32.0 - 1.0) * radius;
                let v = -((f32::from(y) + 0.5) / 32.0 - 1.0) * radius;
                let inside = u * u + v * v;
                if inside > 0.85 {
                    continue;
                }
                // On a unit sphere the normal in the frame's basis is the point itself.
                let z = (1.0 - inside).sqrt();
                assert_eq!(frame.alpha(x, y), 1.0);
                let normal = frame.normal(x, y);
                assert!(
                    close(normal, [u, v, z], 0.03),
                    "frame {index} ({x}, {y}): {normal:?} against {:?}",
                    [u, v, z]
                );
                let depth = frame.depth(x, y);
                assert!(
                    (depth - (0.5 + 0.5 * z / radius)).abs() < 0.01,
                    "frame {index} ({x}, {y}): depth {depth}"
                );
                assert_eq!(frame.albedo(x, y), [1.0; 3]);
                assert_eq!((frame.roughness(x, y), frame.metallic(x, y)), (1.0, 0.0));
                checked += 1;
            }
        }
    }
    assert!(checked > 5 * 2000);
}

#[test]
fn each_frame_sees_the_side_it_faces() {
    let mesh = cuboid([0.5; 3]);
    let materials = face_materials();
    let settings = settings(ImpostorLayout::Sphere, 5, 32);
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    let radius = bake.bounds().radius;
    let axes: [[f32; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    for (face, axis) in axes.iter().enumerate() {
        let frame = bake.render_frame(axis_frame(5, *axis));
        // Head on, a cube is a square of one face: its colour, its material, facing the
        // viewer, half a unit in front of the centre.
        let side = 0.5 / radius * 16.0;
        let (low, high) = (
            (16.0 - side).ceil() as u16 + 1,
            (16.0 + side).floor() as u16 - 2,
        );
        for y in low..=high {
            for x in low..=high {
                assert_eq!(frame.alpha(x, y), 1.0, "face {face} ({x}, {y})");
                assert_eq!(frame.albedo(x, y), FACE_COLORS[face]);
                assert!(close(frame.normal(x, y), [0.0, 0.0, 1.0], 1e-5));
                assert!((frame.depth(x, y) - (0.5 + 0.25 / radius)).abs() < 1e-5);
                assert!((frame.roughness(x, y) - (0.25 + 0.1 * face as f32)).abs() < 1e-6);
                assert!((frame.metallic(x, y) - 0.1 * face as f32).abs() < 1e-6);
            }
        }
        let covered: f32 = (0..32u16)
            .flat_map(|y| (0..32u16).map(move |x| (x, y)))
            .map(|(x, y)| frame.alpha(x, y))
            .sum();
        let square = (2.0 * side) * (2.0 * side);
        // The edge falls between samples, so the count is the area to within a ring of
        // half-texels.
        assert!(
            (covered - square).abs() < 2.0 * side,
            "{covered} of {square}"
        );
    }
    // From a corner three faces show, and the nearest corner is nearest in depth.
    let corner = bake.render_view([1.0, 1.0, 1.0], 32);
    let mut seen = [false; 6];
    for y in 0..32u16 {
        for x in 0..32u16 {
            if corner.alpha(x, y) < 1.0 {
                continue;
            }
            // A texel across an edge mixes two faces' colours; one inside a face has its own.
            if let Some(face) = FACE_COLORS.iter().position(|c| *c == corner.albedo(x, y)) {
                seen[face] = true;
            }
        }
    }
    assert_eq!(seen, [true, false, true, false, true, false]);
    let nearest = 0.5 + 0.5 * (0.75f32.sqrt() / radius);
    let deepest = (0..32u16)
        .flat_map(|y| (0..32u16).map(move |x| (x, y)))
        .map(|(x, y)| corner.depth(x, y))
        .fold(0.0f32, f32::max);
    assert!(
        (deepest - nearest).abs() < 0.03,
        "{deepest} against {nearest}"
    );
}

fn checker(size: u32, cells: u32) -> BakeTexture {
    let mut rgba = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let on = (x * cells / size + y * cells / size).is_multiple_of(2);
            rgba.extend([255, 255, 255, if on { 255 } else { 0 }]);
        }
    }
    BakeTexture {
        width: size,
        height: size,
        rgba,
        srgb: true,
    }
}

fn mean_alpha(frame: &BakedFrame) -> f32 {
    let px = frame.px();
    (0..px)
        .flat_map(|y| (0..px).map(move |x| (x, y)))
        .map(|(x, y)| frame.alpha(x, y))
        .sum::<f32>()
        / (f32::from(px) * f32::from(px))
}

#[test]
fn a_masked_texture_cuts_holes() {
    let mesh = quad();
    let settings = settings(ImpostorLayout::Sphere, 5, 64);
    let front = axis_frame(5, [0.0, 0.0, 1.0]);
    let checker_texture = checker(64, 4);
    let render = |alpha: BakeAlpha, base_alpha: f32| {
        let materials = [BakeMaterial {
            base_color: [0.5, 1.0, 1.0, base_alpha],
            alpha,
            base_color_texture: Some(&checker_texture),
            ..BakeMaterial::default()
        }];
        let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
        bake.render_frame(front)
    };
    let whole = mean_alpha(&render(BakeAlpha::Opaque, 1.0));
    assert!(whole > 0.4);
    // Half the checker's cells are see-through.
    let masked = render(BakeAlpha::Mask(0.5), 1.0);
    assert!((mean_alpha(&masked) / whole - 0.5).abs() < 0.03);
    // The texture's colour is on what is left, times the factor.
    let lit = (0..64u16)
        .flat_map(|y| (0..64u16).map(move |x| (x, y)))
        .find(|(x, y)| masked.alpha(*x, *y) == 1.0)
        .unwrap();
    assert!(close(masked.albedo(lit.0, lit.1), [0.5, 1.0, 1.0], 1e-4));
    // A blended material is cut at one half, and the factor's alpha counts.
    assert!((mean_alpha(&render(BakeAlpha::Blend, 1.0)) / whole - 0.5).abs() < 0.03);
    assert_eq!(mean_alpha(&render(BakeAlpha::Blend, 0.4)), 0.0);
    let low_cut = mean_alpha(&render(BakeAlpha::Mask(0.3), 0.4));
    assert!((low_cut / whole - 0.5).abs() < 0.05, "{low_cut} of {whole}");
    // Without uvs the texture is not sampled at all.
    let mut bare = quad();
    bare.uv0.clear();
    bare.tangents.clear();
    let materials = [BakeMaterial {
        alpha: BakeAlpha::Mask(0.5),
        base_color_texture: Some(&checker_texture),
        ..BakeMaterial::default()
    }];
    let bake = ImpostorBake::new(&bare.bake(), &materials, &settings).unwrap();
    assert_eq!(mean_alpha(&bake.render_frame(front)), whole);
}

#[test]
fn back_faces_are_culled_unless_two_sided() {
    let mesh = quad();
    let settings = settings(ImpostorLayout::Sphere, 5, 32);
    let (front, back) = (
        axis_frame(5, [0.0, 0.0, 1.0]),
        axis_frame(5, [0.0, 0.0, -1.0]),
    );
    let one_sided = [BakeMaterial::default()];
    let bake = ImpostorBake::new(&mesh.bake(), &one_sided, &settings).unwrap();
    assert!(mean_alpha(&bake.render_frame(front)) > 0.4);
    assert_eq!(mean_alpha(&bake.render_frame(back)), 0.0);
    let frames = (0..25).map(|i| bake.render_frame(i)).collect();
    let (_, stats) = bake.assemble(frames).unwrap();
    // Every direction from behind or edge on sees nothing.
    assert!(stats.empty_frames >= 12, "{stats:?}");

    let two_sided = [BakeMaterial {
        double_sided: true,
        ..BakeMaterial::default()
    }];
    let bake = ImpostorBake::new(&mesh.bake(), &two_sided, &settings).unwrap();
    let behind = bake.render_frame(back);
    assert_eq!(mean_alpha(&behind), mean_alpha(&bake.render_frame(front)));
    // The back's normal is turned to the viewer.
    assert!(close(behind.normal(16, 16), [0.0, 0.0, 1.0], 1e-5));
    // The same without vertex normals: the flat normal faces the viewer from both sides.
    let mut flat = quad();
    flat.normals.clear();
    flat.tangents.clear();
    let bake = ImpostorBake::new(&flat.bake(), &two_sided, &settings).unwrap();
    for index in [front, back] {
        assert!(close(
            bake.render_frame(index).normal(16, 16),
            [0.0, 0.0, 1.0],
            1e-5
        ));
    }
}

#[test]
fn a_normal_map_tilts_the_normal() {
    let mesh = quad();
    let settings = settings(ImpostorLayout::Sphere, 5, 32);
    let front = axis_frame(5, [0.0, 0.0, 1.0]);
    // Every texel leans 0.6 along the tangent: (0.6, 0, 0.8).
    let lean = BakeTexture {
        width: 2,
        height: 2,
        rgba: [204u8, 128, 255, 255].repeat(4),
        srgb: false,
    };
    let material = |scale: f32| {
        [BakeMaterial {
            normal_scale: scale,
            normal_texture: Some(&lean),
            ..BakeMaterial::default()
        }]
    };
    let materials = material(1.0);
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    // Looking along +Z the frame's axes are the world's.
    assert_eq!(frame_basis([0.0, 0.0, 1.0])[0], [1.0, 0.0, 0.0]);
    let normal = bake.render_frame(front).normal(16, 16);
    assert!(close(normal, [0.6, 0.0, 0.8], 0.01), "{normal:?}");
    // The scale is on x and y.
    let materials = material(0.5);
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    let scaled = bake.render_frame(front).normal(16, 16);
    let expected = 0.3 / (0.3f32 * 0.3 + 0.8 * 0.8).sqrt();
    assert!((scaled[0] - expected).abs() < 0.01, "{scaled:?}");
    // A mirrored tangent turns the bitangent, not the tangent.
    let mut mirrored = quad();
    mirrored.tangents = vec![[0.0, 1.0, 0.0, -1.0]; 4];
    let materials = material(1.0);
    let bake = ImpostorBake::new(&mirrored.bake(), &materials, &settings).unwrap();
    let normal = bake.render_frame(front).normal(16, 16);
    assert!(close(normal, [0.0, 0.6, 0.8], 0.01), "{normal:?}");
    // Without tangents the map is left out.
    let mut bare = quad();
    bare.tangents.clear();
    let bake = ImpostorBake::new(&bare.bake(), &materials, &settings).unwrap();
    assert!(close(
        bake.render_frame(front).normal(16, 16),
        [0.0, 0.0, 1.0],
        1e-5
    ));
}

/// The four bytes of texel `(x, y)` of a plane's level.
fn texel(level: &[u8], atlas: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * atlas + x) * 4) as usize;
    [level[at], level[at + 1], level[at + 2], level[at + 3]]
}

#[test]
fn empty_texels_carry_their_neighbours_colour() {
    // A box whose faces differ, from above: each empty texel beside the silhouette has the
    // colour of the face next to it, and the far corners the frame's mean.
    let mesh = cuboid([0.5, 0.5, 0.5]);
    let materials = face_materials();
    let mut settings = settings(ImpostorLayout::Sphere, 5, 64);
    settings.dilate_px = 2;
    let (impostor, _) = bake_impostor(&mesh.bake(), &materials, &settings).unwrap();
    let atlas = impostor.atlas_px(0);
    let albedo = &impostor.albedo.levels[0];
    // The frame that looks along +X: one red face in the middle.
    let index = axis_frame(5, [1.0, 0.0, 0.0]);
    let ([fx, fy], px) = impostor.frame_rect((index % 5) as u16, (index / 5) as u16, 0);
    let (mut covered, mut carried) = (0, 0);
    for y in fy..fy + px {
        for x in fx..fx + px {
            let [r, g, b, a] = texel(albedo, atlas, x, y);
            // Covered or not, every texel of this frame is the face's red.
            assert_eq!([r, g, b], [255, 0, 0], "({x}, {y})");
            if a > 0 {
                covered += 1;
            } else {
                carried += 1;
            }
            let [depth, roughness, metallic, _] = texel(&impostor.surface.levels[0], atlas, x, y);
            assert_eq!([roughness, metallic], [64, 0]);
            assert!(depth > 190, "depth {depth} at ({x}, {y})");
            assert_eq!(
                texel(&impostor.normal.levels[0], atlas, x, y),
                [128, 128, 255, 255]
            );
        }
    }
    assert!(covered > 1000 && carried > 1000, "{covered} {carried}");

    // Seen from an edge two faces show. A ring of two texels around the silhouette has
    // the colour of the face beside it; further out is the mean, which is no face's colour.
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    let frames: Vec<BakedFrame> = (0..25).map(|i| bake.render_frame(i)).collect();
    let corner = (0..25u32)
        .find(|i| {
            let d = frame_direction(ImpostorLayout::Sphere, 5, (i % 5) as u16, (i / 5) as u16);
            d.iter().filter(|v| v.abs() > 0.3).count() == 2
        })
        .unwrap();
    let frame = &frames[corner as usize];
    let ([fx, fy], px) = impostor.frame_rect((corner % 5) as u16, (corner / 5) as u16, 0);
    let (mut ring, mut far) = (0, 0);
    let mut far_colours = std::collections::BTreeSet::new();
    for y in 0..px {
        for x in 0..px {
            if frame.alpha(x as u16, y as u16) > 0.0 {
                continue;
            }
            let near = (-1i64..=1).any(|dy| {
                (-1i64..=1).any(|dx| {
                    let (nx, ny) = (i64::from(x) + dx, i64::from(y) + dy);
                    (0..i64::from(px)).contains(&nx)
                        && (0..i64::from(px)).contains(&ny)
                        && frame.alpha(nx as u16, ny as u16) > 0.0
                })
            });
            let [r, g, b, a] = texel(albedo, atlas, fx + x, fy + y);
            assert_eq!(a, 0);
            assert_ne!([r, g, b], [0, 0, 0], "({x}, {y}) is black");
            if near {
                ring += 1;
            } else if x < 3 && y < 3 {
                far_colours.insert([r, g, b]);
                far += 1;
            }
        }
    }
    assert!(ring > 50 && far == 9, "{ring} {far}");
    assert_eq!(
        far_colours.len(),
        1,
        "the far corner is one colour: the mean"
    );
    let mean = far_colours.first().unwrap();
    let faces: Vec<[u8; 3]> = FACE_COLORS
        .iter()
        .map(|c| c.map(|v| (v * 255.0) as u8))
        .collect();
    assert!(!faces.contains(mean), "{mean:?} is one face's colour");
    // A frame with nothing in it stays empty, with a normal that still decodes.
    let sheet = quad();
    let plain = [BakeMaterial::default()];
    let (impostor, stats) = bake_impostor(&sheet.bake(), &plain, &settings).unwrap();
    assert!(stats.empty_frames > 0);
    let back = axis_frame(5, [0.0, 0.0, -1.0]);
    let ([fx, fy], _) = impostor.frame_rect((back % 5) as u16, (back / 5) as u16, 0);
    let atlas = impostor.atlas_px(0);
    assert_eq!(
        texel(&impostor.albedo.levels[0], atlas, fx + 20, fy + 20),
        [0; 4]
    );
    assert_eq!(
        texel(&impostor.normal.levels[0], atlas, fx + 20, fy + 20),
        [128, 128, 255, 255]
    );
}

#[test]
fn lower_levels_keep_frames_apart() {
    // A one-sided sheet: frames from behind are empty beside frames that are not. A level
    // made by filtering the whole atlas would bleed across; one made a frame at a time
    // does not.
    let mesh = quad();
    let materials = [BakeMaterial {
        base_color: [0.2, 0.4, 0.8, 1.0],
        ..BakeMaterial::default()
    }];
    let settings = settings(ImpostorLayout::Sphere, 6, 32);
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
    let frames: Vec<BakedFrame> = (0..36).map(|i| bake.render_frame(i)).collect();
    let empty: Vec<bool> = frames.iter().map(|f| f.coverage() == 0.0).collect();
    assert!(empty.iter().any(|e| *e) && empty.iter().any(|e| !*e));
    let whole: Vec<f32> = frames.iter().map(mean_alpha).collect();
    let (impostor, stats) = bake.assemble(frames).unwrap();
    assert_eq!(stats.levels, 4);
    for level in 0..4 {
        let atlas = impostor.atlas_px(level);
        assert_eq!(atlas, 6 * (32 >> level));
        for index in 0..36u16 {
            let ([fx, fy], px) = impostor.frame_rect(index % 6, index / 6, level);
            let mut sum = 0.0;
            for y in fy..fy + px {
                for x in fx..fx + px {
                    let a = texel(&impostor.albedo.levels[level], atlas, x, y)[3];
                    if empty[usize::from(index)] {
                        assert_eq!(a, 0, "level {level}, frame {index} picked up a neighbour");
                    }
                    sum += f32::from(a) / 255.0;
                }
            }
            // Each level keeps the frame's coverage.
            let mean = sum / (px * px) as f32;
            assert!(
                (mean - whole[usize::from(index)]).abs() < 0.01,
                "level {level}, frame {index}: {mean} of {}",
                whole[usize::from(index)]
            );
        }
    }
}

#[test]
fn blended_frames_approach_a_direct_view() {
    // A box seen from between frames: the three frames around the direction, blended by
    // their weights, against the box drawn from that direction. Finer grids come closer.
    let mesh = cuboid([0.5, 1.0, 0.25]);
    let materials = face_materials();
    let mut errors = Vec::new();
    for frames in [4u16, 8, 16] {
        let settings = settings(ImpostorLayout::Hemisphere, frames, 32);
        let bake = ImpostorBake::new(&mesh.bake(), &materials, &settings).unwrap();
        let mut worst = 0.0f32;
        for direction in [
            [0.3, 0.5, 0.8],
            [-0.7, 0.2, 0.1],
            [0.1, 0.9, -0.4],
            [0.6, 0.05, -0.6],
        ] {
            let direct = bake.render_view(direction, 32);
            let around = frames_around(ImpostorLayout::Hemisphere, frames, direction);
            let parts: Vec<(f32, BakedFrame)> = around
                .iter()
                .map(|f| {
                    let index = u32::from(f.y) * u32::from(frames) + u32::from(f.x);
                    (f.weight, bake.render_frame(index))
                })
                .collect();
            let mut error = 0.0;
            for y in 0..32u16 {
                for x in 0..32u16 {
                    let blended: f32 = parts.iter().map(|(w, f)| w * f.alpha(x, y)).sum();
                    error += (blended - direct.alpha(x, y)).abs();
                }
            }
            worst = worst.max(error / 1024.0);
        }
        errors.push(worst);
    }
    assert!(errors[0] > errors[1] && errors[1] > errors[2], "{errors:?}");
    assert!(errors[2] < 0.03 && errors[1] < 0.06, "{errors:?}");
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn the_bake_is_the_same_bytes_in_any_frame_order() {
    let mesh = cuboid([0.5, 1.0, 0.25]);
    let mut materials = face_materials();
    let small_checker = checker(16, 4);
    materials[4].base_color_texture = Some(&small_checker);
    materials[4].alpha = BakeAlpha::Mask(0.5);
    let mut textured = mesh.clone();
    textured.uv0 = textured
        .positions
        .iter()
        .map(|p| [p[0] + 0.5, p[1] * 0.5 + 0.5])
        .collect();
    let settings = settings(ImpostorLayout::Hemisphere, 6, 32);
    let (impostor, stats) = bake_impostor(&textured.bake(), &materials, &settings).unwrap();
    let bytes = impostor.encode();
    assert_eq!(Impostor::decode(&bytes).unwrap(), impostor);
    // Again, and with the frames drawn last to first on three threads.
    assert_eq!(
        bake_impostor(&textured.bake(), &materials, &settings)
            .unwrap()
            .0,
        impostor
    );
    let bake = ImpostorBake::new(&textured.bake(), &materials, &settings).unwrap();
    let count = bake.frame_count();
    let mut frames: Vec<(u32, BakedFrame)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..3u32)
            .map(|worker| {
                let bake = &bake;
                scope.spawn(move || {
                    (0..count)
                        .rev()
                        .filter(|i| i % 3 == worker)
                        .map(|i| (i, bake.render_frame(i)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    frames.sort_by_key(|(index, _)| *index);
    let (again, again_stats) = bake
        .assemble(frames.into_iter().map(|(_, frame)| frame).collect())
        .unwrap();
    assert_eq!(again.encode(), bytes);
    assert_eq!(again_stats, stats);
    // The mesh, the texture and the baker use no library maths, so these bytes are the same
    // on every machine. A change here is a change to the baker's output: bump
    // `IMPOSTOR_BAKER_VERSION` with it.
    assert_eq!(
        bytes.len(),
        32 + 3 * 4 * (192 * 192 + 96 * 96 + 48 * 48 + 24 * 24)
    );
    assert_eq!(
        fnv(&bytes),
        4_534_667_393_682_770_649,
        "the baked bytes changed"
    );
}

#[test]
fn bad_meshes_and_settings_are_refused() {
    let mesh = quad();
    let materials = [BakeMaterial::default()];
    let good = settings(ImpostorLayout::Hemisphere, 4, 32);
    let reason = |mesh: &Mesh, materials: &[BakeMaterial<'_>], settings: &ImpostorSettings| {
        bake_impostor(&mesh.bake(), materials, settings)
            .unwrap_err()
            .to_string()
    };
    let with = |change: &dyn Fn(&mut Mesh)| {
        let mut changed = quad();
        change(&mut changed);
        reason(&changed, &materials, &good)
    };
    assert!(with(&|m| m.positions.clear()).contains("no vertices"));
    assert!(with(&|m| m.normals.pop().map(|_| ()).unwrap()).contains("3 normals for 4"));
    assert!(with(&|m| m.uv0.push([0.0; 2])).contains("5 uvs"));
    assert!(with(&|m| m.tangents.truncate(1)).contains("1 tangents"));
    assert!(with(&|m| m.positions[2][1] = f32::NAN).contains("not finite"));
    assert!(with(&|m| m.indices[4] = 4).contains("index past"));
    assert!(with(&|m| m.sections[0].index_count = 5).contains("section 0"));
    assert!(with(&|m| m.sections[0].first_index = 3).contains("section 0"));
    assert!(with(&|m| m.sections[0].material = 1).contains("material 1 of 1"));
    assert!(with(&|m| m.sections.clear()).contains("no triangles"));
    assert!(with(&|m| m.positions = vec![[1.0, 2.0, 3.0]; 4]).contains("no size"));

    let setting = |change: &dyn Fn(&mut ImpostorSettings)| {
        let mut changed = good;
        change(&mut changed);
        reason(&mesh, &materials, &changed)
    };
    assert!(setting(&|s| s.frames = 1).contains("1 views a side"));
    assert!(setting(&|s| s.frames = 65).contains("65 views"));
    assert!(setting(&|s| s.supersample = 0).contains("samples a side"));
    assert!(setting(&|s| s.supersample = 9).contains("samples a side"));
    assert!(setting(&|s| s.atlas_px = 60).contains("too small"));

    let material = |changed: BakeMaterial<'_>| reason(&mesh, &[changed], &good);
    let plain = BakeMaterial::default();
    assert!(material(BakeMaterial {
        roughness: f32::INFINITY,
        ..plain
    })
    .contains("material 0"));
    assert!(material(BakeMaterial {
        alpha: BakeAlpha::Mask(f32::NAN),
        ..plain
    })
    .contains("not finite"));
    let short = BakeTexture {
        width: 2,
        height: 2,
        rgba: vec![0; 15],
        srgb: true,
    };
    assert!(material(BakeMaterial {
        base_color_texture: Some(&short),
        ..plain
    })
    .contains("base colour texture of 2x2 with 15 bytes"));
    let flat = BakeTexture {
        width: 0,
        height: 2,
        rgba: Vec::new(),
        srgb: false,
    };
    assert!(material(BakeMaterial {
        normal_texture: Some(&flat),
        ..plain
    })
    .contains("normal texture of 0x2"));

    // The wrong frames are refused when they are put together.
    let bake = ImpostorBake::new(&mesh.bake(), &materials, &good).unwrap();
    assert!(matches!(
        bake.assemble(vec![bake.render_frame(0)]),
        Err(ImpostorBakeError::Frames(_))
    ));
    let small: Vec<BakedFrame> = (0..16)
        .map(|_| bake.render_view([0.0, 1.0, 0.0], 16))
        .collect();
    assert!(bake
        .assemble(small)
        .unwrap_err()
        .to_string()
        .contains("16 texels"));
    // A frame count that asks for less than the atlas allows uses what fits.
    let mut large = good;
    large.atlas_px = 4 * 32 + 15;
    assert_eq!(
        ImpostorBake::new(&mesh.bake(), &materials, &large)
            .unwrap()
            .frame_px(),
        32
    );
}
