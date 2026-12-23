//! A character's lighter meshes ([`Characters::set_mesh_lods`], CHAR-36) on whatever adapter is
//! present (lavapipe here). Each test returns early when there is no adapter.

use std::time::Instant;

use euc_char_render::{
    CharacterDesc, CharacterError, CharacterFeature, CharacterId, CharacterLod, CharacterLodChain,
    CharacterLodMesh, CharacterLods, CharacterMeshId, Characters, MorphTarget, MorphTargets,
};
use euc_math::{DVec3, Mat4, WorldPos};
use euc_renderer::{
    DebugView, FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 96;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera(z: f64) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, z), 1.0, SIZE, SIZE).looking_at(at(0.0, 1.0, 0.0))
}

/// A bar 2 m tall of `rings` rings bending at 1 m: its lower half on joint 0, its upper on joint
/// 1 and the middle on both. With `card`, a second submesh: a card beside it on joint 1; with
/// `visor`, a third, in front.
fn figure(rings: u32, card: bool, visor: bool) -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..rings {
        let y = 2.0 * ring as f32 / (rings - 1) as f32;
        let upper = ((y - 0.8) / 0.4).clamp(0.0, 1.0);
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push([0, 1, 0, 0]);
            mesh.weights.push([1.0 - upper, upper, 0.0, 0.0]);
        }
    }
    for ring in 0..rings - 1 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    mesh.submeshes.push(0..mesh.indices.len() as u32);
    let mut quad = |x: f32, y: f32, z: f32, half: f32| {
        let base = mesh.positions.len() as u32;
        let first = mesh.indices.len() as u32;
        for (u, v) in [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
            mesh.positions
                .push([x + (u * 2.0 - 1.0) * half, y + (1.0 - v * 2.0) * half, z]);
            mesh.uvs.push([u, v]);
            mesh.joints.push([1, 0, 0, 0]);
            mesh.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        mesh.indices
            .extend([0, 1, 2, 0, 2, 3].map(|i: u32| base + i));
        mesh.submeshes.push(first..mesh.indices.len() as u32);
    };
    if card {
        quad(0.55, 1.5, 0.0, 0.3);
    }
    if visor {
        quad(-0.2, 1.5, 0.4, 0.2);
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// Joint 1 turned by `angle` about the bend, joint 0 moved by `x`.
fn pose(x: f32, angle: f32) -> Vec<[f32; 12]> {
    let (s, c) = angle.sin_cos();
    vec![
        [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        [c, -s, 0.0, x + s, s, c, 0.0, 1.0 - c, 0.0, 0.0, 1.0, 0.0],
    ]
}

fn matrices(rows: &[[f32; 12]]) -> Vec<Mat4> {
    rows.iter()
        .map(|r| {
            let mut c = Mat4::IDENTITY.to_cols_array();
            for row in 0..3 {
                for (col, out) in c.iter_mut().enumerate() {
                    out[row] = r[row * 4 + col];
                }
            }
            Mat4::from_cols_array(c)
        })
        .collect()
}

struct Rig {
    r: Renderer,
    characters: Characters,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        r.add_feature(Box::new(feature)).expect("feature");
        Some(Self { r, characters })
    }

    fn mesh(&mut self, data: &MeshData) -> CharacterMeshId {
        let device = self.r.device().clone();
        self.characters
            .add_mesh(&device, self.r.scene_mut(), data)
            .unwrap()
    }

    fn material(&mut self, base_color: [f32; 4]) -> MaterialId {
        self.r.scene_mut().add_material(MaterialParams {
            base_color,
            ..MaterialParams::default()
        })
    }

    fn frame(&mut self, views: &[View]) {
        self.r.render(&FrameInput { views, time: 0.0 }).unwrap();
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    fn shot(&mut self, view: &View, debug: DebugView) -> Vec<[u8; 3]> {
        self.r.set_debug_view(debug);
        let image = self
            .r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .unwrap()
            .to_rgba8()
            .unwrap();
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        image.chunks(4).map(|p| [p[0], p[1], p[2]]).collect()
    }
}

/// Pixels that differ by more than `by` in a channel.
fn differing(a: &[[u8; 3]], b: &[[u8; 3]], by: u8) -> usize {
    a.iter()
        .zip(b)
        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > by))
        .count()
}

fn count(image: &[[u8; 3]], f: impl Fn([u8; 3]) -> bool) -> usize {
    image.iter().filter(|p| f(**p)).count()
}

/// Red, green and blue surfaces in the albedo view.
fn reddish(p: [u8; 3]) -> bool {
    p[0] > 100 && p[1] < 100 && p[2] < 100
}
fn greenish(p: [u8; 3]) -> bool {
    p[1] > 100 && p[0] < 100 && p[2] < 100
}
fn blueish(p: [u8; 3]) -> bool {
    p[2] > 100 && p[0] < 100 && p[1] < 100
}

const RED: [f32; 4] = [0.8, 0.05, 0.05, 1.0];
const GREEN: [f32; 4] = [0.05, 0.8, 0.05, 1.0];
const BLUE: [f32; 4] = [0.05, 0.05, 0.8, 1.0];

/// A character walking away draws its hero, near and crowd meshes in turn, in its own pose, each
/// part with the material of the part it stands for, and swapping is no motion.
#[test]
fn a_character_draws_a_lighter_mesh_at_each_lod() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(33, true, true));
    // The near mesh's second submesh is the hero's third part; the crowd mesh dropped both.
    let near = rig.mesh(&figure(9, true, false));
    let crowd = rig.mesh(&figure(5, false, false));
    let lods = CharacterLods {
        near: Some(CharacterLodMesh {
            mesh: near,
            parts: vec![0, 2],
        }),
        crowd: Some(crowd.into()),
    };
    rig.characters.set_mesh_lods(hero, lods.clone()).unwrap();
    assert_eq!(rig.characters.mesh_lods(hero), Some(lods));
    let parts = [RED, GREEN, BLUE].map(|c| rig.material(c));
    let id = rig
        .characters
        .spawn_parts(
            rig.r.scene_mut(),
            CharacterDesc::new(hero, parts[0], WorldPos::ORIGIN),
            &parts,
        )
        .unwrap();
    assert_eq!(rig.characters.drawn_mesh(id), None, "no frame placed it");
    let bent = matrices(&pose(0.0, 0.5));
    // A frame at the hero LOD first, so going from the bind pose to this one is no motion below.
    rig.characters
        .set_pose(rig.r.scene_mut(), id, &bent)
        .unwrap();
    rig.frame(&[camera(5.0)]);
    let mut covered = Vec::new();
    for (z, lod, mesh, vertices, colours) in [
        (5.0, CharacterLod::Hero, hero, 33 * 4 + 8, [true, true]),
        (12.0, CharacterLod::Near, near, 9 * 4 + 4, [false, true]),
        (40.0, CharacterLod::Crowd, crowd, 5 * 4, [false, false]),
        (100.0, CharacterLod::Impostor, crowd, 5 * 4, [false, false]),
        (5.0, CharacterLod::Hero, hero, 33 * 4 + 8, [true, true]),
    ] {
        // The same size on screen whatever the distance is what the LOD reads, so the camera
        // comes near again for the picture by moving the edges instead.
        let mut chain = CharacterLodChain::default();
        chain.distances_m = chain.distances_m.map(|d| d * 5.0 / z as f32);
        rig.characters.set_lod_chain(chain);
        rig.characters
            .set_pose(rig.r.scene_mut(), id, &bent)
            .unwrap();
        let motion = rig.shot(&camera(5.0), DebugView::MotionVectors);
        assert_eq!(rig.characters.lod(id), Some(lod));
        assert_eq!(rig.characters.drawn_mesh(id), Some(mesh));
        assert_eq!(rig.characters.stats().skinned_vertices, vertices);
        // The swap moved nothing: every pixel is the still background's or as still.
        let still = motion[(SIZE * 95) as usize];
        assert_eq!(differing(&motion, &vec![still; motion.len()], 1), 0);

        let albedo = rig.shot(&camera(5.0), DebugView::Albedo);
        let red = count(&albedo, reddish);
        assert!(red > 100, "{red}");
        assert_eq!(count(&albedo, greenish) > 20, colours[0], "at {z} m");
        assert_eq!(count(&albedo, blueish) > 20, colours[1], "at {z} m");
        covered.push(red);
    }
    // Every mesh is the same bent bar.
    let (least, most) = (covered.iter().min().unwrap(), covered.iter().max().unwrap());
    assert!(most - least < most / 5, "{covered:?}");
    assert_eq!(covered[0], covered[4], "back to where it started");
}

/// Characters hold skinned vertices for the mesh they are drawn from only, one no view has seen
/// holds none, and the caps bound a crowd at the camera.
#[test]
fn a_horde_skins_only_the_meshes_it_draws() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(501, false, false));
    let near = rig.mesh(&figure(65, false, false));
    let crowd = rig.mesh(&figure(9, false, false));
    let lods = CharacterLods {
        near: Some(near.into()),
        crowd: Some(crowd.into()),
    };
    rig.characters.set_mesh_lods(hero, lods).unwrap();
    let red = rig.material(RED);
    let spawn = |rig: &mut Rig, x: f64, z: f64| {
        let desc = CharacterDesc::new(hero, red, at(x, 0.0, z));
        rig.characters.spawn(rig.r.scene_mut(), desc).unwrap()
    };
    let ids: Vec<CharacterId> = (0..400)
        .map(|k| spawn(&mut rig, f64::from(k % 20) - 10.0, -f64::from(k / 20)))
        .collect();
    let behind = spawn(&mut rig, 0.0, 200.0);
    rig.frame(&[camera(40.0)]);
    let stats = rig.characters.stats();
    assert_eq!((stats.characters, stats.unseen), (400, 1));
    assert_eq!(stats.skinned_vertices, 400 * 36);
    assert_eq!(rig.characters.drawn_mesh(behind), None);
    // 14,400 vertices fit the least the pass keeps, 16,384; the hero meshes would take 800,000.
    let skinned = rig.characters.skinning().buffer().unwrap();
    let held = rig.r.device().buffer_desc(skinned).unwrap().size;
    assert_eq!(held, 16_384 * 64);

    // Every one within the hero distance: the caps hold the cost.
    rig.characters.set_lod_chain(CharacterLodChain {
        distances_m: [1e3, 2e3, 3e3],
        ..CharacterLodChain::default()
    });
    rig.frame(&[camera(40.0)]);
    let stats = rig.characters.stats();
    assert_eq!(stats.lods, [8, 56, 336, 0]);
    assert_eq!(stats.skinned_vertices, (8 * 501 + 56 * 65 + 336 * 9) * 4);

    // Back to one mesh, for characters already there.
    for id in &ids[8..] {
        rig.characters.despawn(rig.r.scene_mut(), *id);
    }
    rig.characters
        .set_mesh_lods(hero, CharacterLods::default())
        .unwrap();
    rig.characters.set_lod_chain(CharacterLodChain::default());
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.characters.stats().skinned_vertices, 8 * 501 * 4);
    assert_eq!(rig.characters.drawn_mesh(ids[0]), Some(hero));
}

/// Morph weights reach the targets of the drawn mesh with the same names.
#[test]
fn morph_weights_follow_a_character_through_its_lods() {
    let Some(mut rig) = Rig::new() else { return };
    let target = |name: &str, vertices: usize, x: f32| MorphTarget {
        name: name.into(),
        positions: vec![[x, 0.0, 0.0]; vertices],
        normals: Vec::new(),
    };
    let hero = rig.mesh(&figure(9, false, false));
    let crowd = rig.mesh(&figure(5, false, false));
    let set = |mesh, targets| {
        let targets = MorphTargets { targets };
        rig.characters.set_mesh_morphs(mesh, targets).unwrap();
    };
    set(hero, vec![target("fat", 36, 0.1), target("tall", 36, 0.2)]);
    set(crowd, vec![target("tall", 20, 0.4)]);
    let lods = CharacterLods {
        near: None,
        crowd: Some(crowd.into()),
    };
    rig.characters.set_mesh_lods(hero, lods).unwrap();
    let red = rig.material(RED);
    let id = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(hero, red, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.characters.set_morph_weights(id, &[1.0, 0.5]).unwrap();
    assert_eq!(rig.characters.morph_weights(id), Some(vec![1.0, 0.5]));
    let first_x = |rig: &Rig| {
        let v = rig.characters.read_skinned(rig.r.device(), id).unwrap();
        (v.len(), v[0].position[0], v[0].previous[0])
    };
    let is = |a: (usize, f32, f32), n: usize, x: f32| {
        assert!(
            a.0 == n && (a.1 - x).abs() < 1e-4 && (a.2 - x).abs() < 1e-4,
            "{a:?}"
        );
    };
    rig.frame(&[camera(5.0)]);
    is(first_x(&rig), 36, -0.2 + 0.1 + 0.1);
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.characters.drawn_mesh(id), Some(crowd));
    is(first_x(&rig), 20, -0.2 + 0.2);
    // Weights set far away are the hero's when it is near again.
    rig.characters.set_morph_weights(id, &[1.0]).unwrap();
    assert_eq!(rig.characters.morph_weights(id), Some(vec![1.0, 0.0]));
    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.characters.drawn_mesh(id), Some(hero));
    is(first_x(&rig), 36, -0.2 + 0.1);
    // The crowd mesh's deltas went with the last character that used them.
    assert_eq!(rig.characters.skinning().stats().morph_sets, 1);
}

#[test]
fn lods_that_do_not_fit_are_refused() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(9, true, false));
    let three = rig.mesh(&figure(5, true, true));
    let one = rig.mesh(&figure(5, false, false));
    let set = |lods| rig.characters.set_mesh_lods(hero, lods);
    let near = |mesh: CharacterMeshId, parts: &[u32]| CharacterLods {
        near: Some(CharacterLodMesh {
            mesh,
            parts: parts.to_vec(),
        }),
        ..CharacterLods::default()
    };
    let invalid = |r: Result<(), CharacterError>| {
        assert!(matches!(r, Err(CharacterError::InvalidLods(_))), "{r:?}");
    };
    invalid(set(near(hero, &[])));
    invalid(set(near(three, &[])));
    invalid(set(near(three, &[0, 1])));
    invalid(set(near(three, &[0, 1, 2])));
    set(near(three, &[0, 1, 1])).unwrap();
    let mut two_lists = near(one, &[0]);
    two_lists.crowd = Some(CharacterLodMesh {
        mesh: one,
        parts: vec![1],
    });
    invalid(set(two_lists));
    let unknown = CharacterMeshId(99);
    assert!(matches!(
        set(near(unknown, &[])),
        Err(CharacterError::UnknownMesh(m)) if m == unknown
    ));
    set(CharacterLods::default()).unwrap();
    assert_eq!(rig.characters.mesh_lods(hero), None);
}

/// 200 bodies of 14,000, 5,000 or 1,800 triangles: what a frame costs with the hero mesh at every
/// distance, and with a mesh per LOD. Run it by hand optimised:
/// `cargo test --release -p euc_char_render --test mesh_lods -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_horde() {
    let _alone = euc_verify_harness::bench::exclusive();
    for (name, lods) in [("hero mesh everywhere", false), ("a mesh per LOD", true)] {
        let Some(mut rig) = Rig::new() else { return };
        // Eight triangles between two rings.
        let [hero, near, crowd] = [1751, 626, 226].map(|n| rig.mesh(&figure(n, false, false)));
        if lods {
            let lods = CharacterLods {
                near: Some(near.into()),
                crowd: Some(crowd.into()),
            };
            rig.characters.set_mesh_lods(hero, lods).unwrap();
        }
        let red = rig.material(RED);
        let ids: Vec<CharacterId> = (0..200)
            .map(|k| {
                let place = at(
                    f64::from(k % 20) * 2.0 - 20.0,
                    0.0,
                    -f64::from(k / 20) * 2.0,
                );
                let desc = CharacterDesc::new(hero, red, place);
                rig.characters.spawn(rig.r.scene_mut(), desc).unwrap()
            })
            .collect();
        let mut ms = Vec::new();
        for frame in 0..12 {
            let start = Instant::now();
            for (k, id) in ids.iter().enumerate() {
                let t = frame as f32 * 0.12 + k as f32 * 0.86;
                let rows = pose(t.sin() * 0.1, t.sin() * 0.7);
                rig.characters
                    .set_pose_rows(rig.r.scene_mut(), *id, &rows)
                    .unwrap();
            }
            rig.frame(&[camera(12.0)]);
            rig.r.device().wait_idle().unwrap();
            if frame >= 2 {
                ms.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        ms.sort_by(f64::total_cmp);
        println!(
            "{name}: {:.1} ms a frame (median), {:?}",
            ms[ms.len() / 2],
            rig.characters.stats()
        );
    }
}
