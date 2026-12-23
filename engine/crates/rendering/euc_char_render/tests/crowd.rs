//! A character's lighter meshes (CHAR-25) and baked crowd bodies (CHAR-07) on whatever adapter is
//! present (lavapipe here). Each test returns early when there is no adapter. The reference for a
//! crowd body is the same character with `r.char.animtex` off, which the skinning pass skins in
//! the pose its playback names.

use std::time::Instant;

use euc_char_render::{
    CharacterDesc, CharacterError, CharacterFeature, CharacterId, CharacterLod, CharacterLodChain,
    CharacterLodMesh, CharacterLods, CharacterMeshId, CharacterPose, CharacterTier, Characters,
    CrowdAnimationId, CrowdClips, CrowdPlayback, MorphTarget, MorphTargets, PartCoverage,
    SkinnedCharacter,
};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Mat4, Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, TextureDesc, TextureUsage};

const SIZE: u32 = 96;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera(z: f64) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, z), 1.0, SIZE, SIZE).looking_at(at(0.0, 1.0, 0.0))
}

/// Everything seen is at the crowd LOD.
fn all_crowd() -> CharacterLodChain {
    CharacterLodChain {
        distances_m: [0.0, 0.0, 1e6],
        ..CharacterLodChain::default()
    }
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

/// "sway" bends from side to side over eight steps; "lean" is one held pose.
fn clips() -> CrowdClips {
    let mut clips = CrowdClips::new(2);
    let sway: Vec<[f32; 12]> = (0..=8)
        .flat_map(|k| {
            let t = k as f32 / 8.0 * std::f32::consts::TAU;
            pose(t.sin() * 0.1, t.sin() * 0.7)
        })
        .collect();
    clips.push("sway", &sway).unwrap();
    clips.push("lean", &pose(0.0, 0.9)).unwrap();
    clips
}

struct Rig {
    r: Renderer,
    characters: Characters,
}

impl Rig {
    fn new() -> Option<Self> {
        Self::timed().map(|(rig, _)| rig)
    }

    fn timed() -> Option<(Self, euc_char_render::PassTimings)> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        let timings = feature.timings();
        r.add_feature(Box::new(feature)).expect("feature");
        Some((Self { r, characters }, timings))
    }

    fn mesh(&mut self, data: &MeshData) -> CharacterMeshId {
        let device = self.r.device().clone();
        self.characters
            .add_mesh(&device, self.r.scene_mut(), data)
            .unwrap()
    }

    fn material(&mut self, base_color: [f32; 4]) -> MaterialId {
        let scene = self.r.scene_mut();
        let id = scene.add_material(MaterialParams {
            base_color,
            ..MaterialParams::default()
        });
        if base_color[3] < 1.0 {
            scene
                .set_material_flags(id, MATERIAL_FLAG_TRANSLUCENT)
                .unwrap();
        }
        id
    }

    /// `mesh`'s crowd LOD is `crowd`, playing [`clips`].
    fn bake(&mut self, mesh: CharacterMeshId, crowd: Option<CharacterMeshId>) -> CrowdAnimationId {
        let id = self
            .characters
            .add_crowd_animation(self.r.device(), clips())
            .unwrap();
        self.characters
            .set_mesh_lods(
                mesh,
                CharacterLods {
                    near: None,
                    crowd: crowd.map(Into::into),
                    animation: Some(id),
                },
            )
            .unwrap();
        id
    }

    fn animtex(&mut self, on: bool) {
        let applied = self
            .r
            .apply_settings(&|key| (key == "r.char.animtex").then_some(SettingValue::Bool(on)));
        assert!(applied.contains(&"r.char.animtex".to_string()));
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

    fn drawn(&self, id: CharacterId) -> (CharacterMeshId, bool) {
        self.characters.drawn_from(id).expect("placed")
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
        animation: None,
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
    assert_eq!(rig.characters.drawn_from(id), None, "no frame placed it");
    let bent = matrices(&pose(0.0, 0.5));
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
        assert_eq!(rig.drawn(id), (mesh, false));
        assert!(rig.characters.needs_pose(id));
        assert_eq!(rig.characters.stats().skinned_vertices, vertices);
        assert_eq!(rig.characters.stats().crowd, 0);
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

/// Crowd bodies in one draw look as the skinning pass's do: bent, turned, scaled, blended, with
/// a cut part and a translucent one, moving, and in a shadow view.
#[test]
fn a_crowd_body_draws_as_the_skinned_character_it_stands_for() {
    let mut shots = Vec::new();
    for baked in [true, false] {
        let Some(mut rig) = Rig::new() else { return };
        let hero = rig.mesh(&figure(33, true, true));
        let crowd = rig.mesh(&figure(17, true, true));
        rig.bake(hero, Some(crowd));
        rig.animtex(baked);
        rig.characters.set_lod_chain(all_crowd());
        let device = rig.r.device().clone();
        let mut texels = Vec::new();
        for i in 0..16 * 16u32 {
            let solid = (i % 16 / 4 + i / 16 / 4).is_multiple_of(2);
            texels.extend([255, 255, 255, if solid { 255 } else { 0 }]);
        }
        let checker = device
            .create_texture_with_levels(
                &TextureDesc::d2(
                    "test.coverage",
                    16,
                    16,
                    Format::Rgba8Unorm,
                    TextureUsage::SAMPLED,
                ),
                &[&texels],
            )
            .unwrap();
        let parts = [RED, GREEN, [0.05, 0.05, 0.8, 0.5]].map(|c| rig.material(c));
        let ids: Vec<CharacterId> = (0..3)
            .map(|k| {
                let mut desc =
                    CharacterDesc::new(hero, parts[0], at(f64::from(k) * 1.6 - 1.6, 0.0, 0.0));
                desc.rotation = Quat::from_axis_angle(Vec3::Y, k as f32 * 0.4 - 0.4);
                desc.scale = Vec3::new(1.0, 1.0 - k as f32 * 0.1, 1.0);
                let id = rig
                    .characters
                    .spawn_parts(rig.r.scene_mut(), desc, &parts)
                    .unwrap();
                rig.characters
                    .set_part_coverage(id, 1, Some(PartCoverage::cut(checker, 0.5)))
                    .unwrap();
                id
            })
            .collect();
        let play = |rig: &mut Rig, phase: f32| {
            for (k, id) in ids.iter().enumerate() {
                let mut p = CrowdPlayback::new(0, phase + k as f32 * 0.23);
                if k == 2 {
                    p = p.blended(1, 0.0, 0.4);
                }
                rig.characters.set_crowd_playback(*id, Some(p)).unwrap();
            }
        };
        let view = camera(6.0);
        let shadow = View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 5.0, 10.0, 64);
        play(&mut rig, 0.1);
        rig.frame(&[view.clone(), shadow.clone()]);
        let stats = rig.characters.stats();
        assert_eq!(stats.characters, 3);
        let vertices = 17 * 4 + 8;
        if baked {
            assert_eq!((stats.crowd, stats.skinned_vertices), (3, 0));
            // One batch a part, whatever the number of bodies; the visors draw in the queue.
            assert_eq!(stats.crowd_batches, 3);
            assert!(ids.iter().all(|id| !rig.characters.needs_pose(*id)));
        } else {
            assert_eq!((stats.crowd, stats.skinned_vertices), (0, 3 * vertices));
        }
        assert!(ids.iter().all(|id| rig.drawn(*id) == (crowd, baked)));
        assert_eq!(rig.characters.drawn(ViewId(0)), 9);
        assert_eq!(rig.characters.drawn(ViewId(1)), 6, "no visor casts");
        let depth: Vec<bool> = rig
            .r
            .capture(ViewId(1))
            .unwrap()
            .to_f32()
            .unwrap()
            .iter()
            .map(|d| d[0] > 0.0)
            .collect();
        let mut images = vec![
            rig.shot(&view, DebugView::Albedo),
            rig.shot(&view, DebugView::Normals),
            rig.shot(&view, DebugView::None),
        ];
        // It moves between two frames.
        play(&mut rig, 0.16);
        images.push(rig.shot(&view, DebugView::MotionVectors));
        shots.push((depth, images));
    }
    let (baked, skinned) = (&shots[0], &shots[1]);
    let texels = baked.0.iter().filter(|d| **d).count();
    let differ = baked
        .0
        .iter()
        .zip(&skinned.0)
        .filter(|(a, b)| a != b)
        .count();
    assert!(texels > 200, "{texels} texels of shadow");
    assert!(differ <= 4, "{differ} of {texels} texels of shadow differ");
    for (k, (a, b)) in baked.1.iter().zip(&skinned.1).enumerate() {
        let shown = differing(a, &vec![a[0]; a.len()], 8);
        assert!(shown > 300, "picture {k} shows {shown} pixels");
        let off = differing(a, b, 6);
        assert!(off <= 8, "picture {k}: {off} of {shown} pixels differ");
    }
}

/// A body coming near stays a crowd body for the one frame that asks for its pose, then is
/// skinned in it; going far it is baked at once, and gives up its skinned vertices.
#[test]
fn a_body_coming_near_waits_for_its_pose() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(33, false, false));
    let crowd = rig.mesh(&figure(5, false, false));
    rig.bake(hero, Some(crowd));
    let red = rig.material(RED);
    let id = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(hero, red, WorldPos::ORIGIN),
        )
        .unwrap();
    assert!(rig.characters.needs_pose(id));
    let play = CrowdPlayback::new(0, 0.25);
    rig.characters.set_crowd_playback(id, Some(play)).unwrap();
    let posed = matrices(&pose(0.0, 0.3));
    rig.characters
        .set_pose(rig.r.scene_mut(), id, &posed)
        .unwrap();
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, true));
    assert!(!rig.characters.needs_pose(id));
    assert!(rig.characters.read_skinned(rig.r.device(), id).is_err());

    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.drawn(id), (crowd, true), "it waits");
    assert_eq!(rig.characters.lod(id), Some(CharacterLod::Hero));
    assert!(rig.characters.needs_pose(id), "and says so");
    rig.characters
        .set_pose(rig.r.scene_mut(), id, &posed)
        .unwrap();
    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.drawn(id), (hero, false));
    let skinned = rig.characters.read_skinned(rig.r.device(), id).unwrap();
    assert_eq!(skinned.len(), 33 * 4);
    // The first skinned frame has no motion: its old palette was from long ago.
    assert!(skinned.iter().all(|v| v.position == v.previous));

    // Posed the frame it comes near, it does not wait.
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, true));
    rig.characters
        .set_pose(rig.r.scene_mut(), id, &posed)
        .unwrap();
    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.drawn(id), (hero, false));

    // A body whose playback is taken away is skinned at once.
    rig.frame(&[camera(40.0)]);
    rig.characters.set_crowd_playback(id, None).unwrap();
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, false));
    // So is one playing a clip the set lacks.
    let unknown = Some(CrowdPlayback::new(9, 0.0));
    rig.characters.set_crowd_playback(id, unknown).unwrap();
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, false));
}

/// A character given only a playback needs no pose from the game at any LOD.
#[test]
fn a_playback_poses_the_finer_lods_too() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(33, false, false));
    rig.bake(hero, None);
    let red = rig.material(RED);
    let id = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(hero, red, WorldPos::ORIGIN),
        )
        .unwrap();
    let play = CrowdPlayback::new(1, 0.0);
    rig.characters.set_crowd_playback(id, Some(play)).unwrap();
    let near = rig.shot(&camera(5.0), DebugView::Albedo);
    assert_eq!(rig.drawn(id), (hero, false));
    rig.characters.set_lod_chain(all_crowd());
    let far = rig.shot(&camera(5.0), DebugView::Albedo);
    assert_eq!(rig.drawn(id), (hero, true), "its own mesh, baked");
    assert!(count(&near, reddish) > 200);
    assert!(differing(&near, &far, 6) <= 4);
    // The pose is the clip's, not the bind pose.
    rig.characters.set_crowd_playback(id, None).unwrap();
    rig.characters
        .set_pose(rig.r.scene_mut(), id, &[Mat4::IDENTITY; 2])
        .unwrap();
    let bind = rig.shot(&camera(5.0), DebugView::Albedo);
    assert!(differing(&near, &bind, 6) > 100);
}

/// Hundreds of far characters hold no skinned vertices, whatever their hero mesh weighs, and
/// one draw a part shows them.
#[test]
fn a_horde_is_one_draw_and_holds_no_skinned_vertices() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(501, false, false));
    let near = rig.mesh(&figure(65, false, false));
    let crowd = rig.mesh(&figure(9, false, false));
    let animation = rig.bake(hero, Some(crowd));
    rig.characters
        .set_mesh_lods(
            hero,
            CharacterLods {
                near: Some(near.into()),
                crowd: Some(crowd.into()),
                animation: Some(animation),
            },
        )
        .unwrap();
    let red = rig.material(RED);
    let ids: Vec<CharacterId> = (0..400)
        .map(|k| {
            let place = at(f64::from(k % 20) - 10.0, 0.0, -f64::from(k / 20));
            let id = rig
                .characters
                .spawn(rig.r.scene_mut(), CharacterDesc::new(hero, red, place))
                .unwrap();
            let play = CrowdPlayback::new(0, k as f32 * 0.137);
            rig.characters.set_crowd_playback(id, Some(play)).unwrap();
            id
        })
        .collect();
    rig.frame(&[camera(40.0)]);
    let stats = rig.characters.stats();
    assert_eq!((stats.characters, stats.crowd), (400, 400));
    assert_eq!((stats.crowd_batches, stats.skinned_vertices), (1, 0));
    assert_eq!(rig.characters.drawn(ViewId(0)), 400);
    // The least the pass keeps, 16,384 vertices; the hero meshes would take 800,000.
    let skinned = rig.characters.skinning().buffer().unwrap();
    let held = rig.r.device().buffer_desc(skinned).unwrap().size;
    assert_eq!(held, 16_384 * 64);

    // Every one within the hero distance: the caps hold the cost.
    rig.characters.set_lod_chain(CharacterLodChain {
        distances_m: [1e3, 2e3, 3e3],
        ..CharacterLodChain::default()
    });
    for _ in 0..2 {
        rig.frame(&[camera(40.0)]);
    }
    let stats = rig.characters.stats();
    assert_eq!(stats.lods, [8, 56, 336, 0]);
    assert_eq!(stats.crowd, 336);
    assert_eq!(stats.skinned_vertices, (8 * 501 + 56 * 65) * 4);

    // Half of them leave; the camera sees a few of the rest.
    for id in ids.iter().step_by(2) {
        rig.characters.despawn(rig.r.scene_mut(), *id);
    }
    rig.characters.set_lod_chain(all_crowd());
    rig.frame(&[camera(1.0)]);
    let stats = rig.characters.stats();
    assert_eq!(stats.characters + stats.unseen, 200);
    assert!(stats.unseen > 0 && stats.characters > 0, "{stats:?}");
    assert_eq!(rig.characters.drawn(ViewId(0)), stats.characters);
}

/// Morph weights reach the targets of the drawn mesh with the same names, and a body shape
/// keeps a character out of the baked crowd, which could not show it.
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
    rig.bake(hero, Some(crowd));
    let red = rig.material(RED);
    let id = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(hero, red, WorldPos::ORIGIN),
        )
        .unwrap();
    let still = CrowdPlayback::new(0, 0.0);
    rig.characters.set_crowd_playback(id, Some(still)).unwrap();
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
    assert_eq!(rig.drawn(id), (crowd, false), "it has a body shape");
    is(first_x(&rig), 20, -0.2 + 0.2);
    // A weight the crowd mesh has no target for does not keep it out.
    rig.characters.set_morph_weights(id, &[1.0]).unwrap();
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, true));
    // The hero has its weights back when it is near again.
    for _ in 0..2 {
        rig.frame(&[camera(5.0)]);
    }
    assert_eq!(rig.drawn(id), (hero, false));
    is(first_x(&rig), 36, -0.2 + 0.1);
    // The crowd mesh's deltas went with the last character that used them.
    assert_eq!(rig.characters.skinning().stats().morph_sets, 1);
}

/// The components do what the handle does, and a crowd body's pose component is not read.
#[test]
fn an_entity_plays_baked_clips_from_components() {
    let Some(mut rig) = Rig::new() else { return };
    let hero = rig.mesh(&figure(33, false, false));
    let crowd = rig.mesh(&figure(9, false, false));
    rig.bake(hero, Some(crowd));
    let red = rig.material(RED);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(hero, red))
        .unwrap();
    let place = WorldTransform {
        position: WorldPos::ORIGIN,
        rotation: Quat::IDENTITY,
    };
    world.insert(entity, place).unwrap();
    let rows = pose(0.0, 0.2);
    world.insert(entity, CharacterPose { rows }).unwrap();
    world.insert(entity, CrowdPlayback::new(1, 0.0)).unwrap();
    let id = CharacterId(0);
    assert!(rig.characters.entity_needs_pose(entity));
    rig.r.extract(&world);
    rig.frame(&[camera(40.0)]);
    assert_eq!(rig.drawn(id), (crowd, true));
    assert!(!rig.characters.entity_needs_pose(entity));
    // The pose that changed while it is a crowd body is read once it is near.
    world.get_mut::<CharacterPose>(entity).unwrap().rows = pose(0.0, -0.4);
    rig.r.extract(&world);
    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.drawn(id), (crowd, true));
    assert!(rig.characters.entity_needs_pose(entity));
    rig.r.extract(&world);
    rig.frame(&[camera(5.0)]);
    assert_eq!(rig.drawn(id), (hero, false));
    let top = |rig: &Rig| {
        let v = rig.characters.read_skinned(rig.r.device(), id).unwrap();
        v[32 * 4].position[0]
    };
    let leaning_right = top(&rig);
    assert!(leaning_right > 0.1, "{leaning_right}");

    // Without a pose of its own it plays the clip, which leans left.
    world.remove::<CharacterPose>(entity).unwrap();
    rig.r.extract(&world);
    rig.frame(&[camera(5.0)]);
    let leaning_left = top(&rig);
    assert!(leaning_left < -0.8, "{leaning_left}");
    // A tier moves it down the table; without a playback it is skinned.
    world.insert(entity, CharacterTier::Reduced).unwrap();
    world.remove::<CrowdPlayback>(entity).unwrap();
    rig.r.extract(&world);
    rig.frame(&[camera(12.0)]);
    assert_eq!(rig.characters.lod(id), Some(CharacterLod::Crowd));
    assert_eq!(rig.drawn(id), (crowd, false));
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
    let mut short = CrowdClips::new(1);
    short.push("one", &pose(0.0, 0.0)[..1]).unwrap();
    let device = rig.r.device();
    let empty = rig
        .characters
        .add_crowd_animation(device, CrowdClips::new(2));
    assert!(matches!(empty, Err(CharacterError::InvalidCrowd(_))));
    let short = rig.characters.add_crowd_animation(device, short).unwrap();
    invalid(set(CharacterLods {
        animation: Some(short),
        ..CharacterLods::default()
    }));
    let missing = CrowdAnimationId(7);
    assert!(matches!(
        set(CharacterLods {
            animation: Some(missing),
            ..CharacterLods::default()
        }),
        Err(CharacterError::UnknownCrowdAnimation(a)) if a == missing
    ));
    set(CharacterLods::default()).unwrap();
    assert_eq!(rig.characters.mesh_lods(hero), None);
}

/// 200 bodies of 14,000, 5,000 or 1,800 triangles: what a frame costs with the hero mesh at every
/// distance, with a mesh per LOD, and with the crowd LOD baked. Run it by hand optimised:
/// `cargo test --release -p euc_char_render --test crowd -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_horde() {
    let _alone = euc_verify_harness::bench::exclusive();
    for (name, lods, baked) in [
        ("hero mesh everywhere", false, false),
        ("a mesh per LOD", true, false),
        ("and baked clips", true, true),
    ] {
        let Some(mut rig) = Rig::new() else { return };
        // Eight triangles between two rings.
        let [hero, near, crowd] = [1751, 626, 226].map(|n| rig.mesh(&figure(n, false, false)));
        let animation = rig
            .characters
            .add_crowd_animation(rig.r.device(), clips())
            .unwrap();
        if lods {
            let lods = CharacterLods {
                near: Some(near.into()),
                crowd: Some(crowd.into()),
                animation: baked.then_some(animation),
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
        let baked_clips = clips();
        let mut ms = Vec::new();
        for frame in 0..12 {
            let start = Instant::now();
            for (k, id) in ids.iter().enumerate() {
                let play = CrowdPlayback::new(0, frame as f32 * 0.02 + k as f32 * 0.137);
                rig.characters.set_crowd_playback(*id, Some(play)).unwrap();
                if rig.characters.needs_pose(*id) {
                    let rows = baked_clips.palette(&play).unwrap();
                    rig.characters
                        .set_pose_rows(rig.r.scene_mut(), *id, &rows)
                        .unwrap();
                }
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

/// GPU milliseconds of the G-buffer pass over 200 bodies of 1,800 triangles at the crowd LOD,
/// all in view, a frame each.
fn crowd_p5(rig: &mut Rig, timings: &euc_char_render::PassTimings, frames: usize) -> Vec<f64> {
    let mesh = rig.mesh(&figure(226, false, false));
    rig.bake(mesh, None);
    rig.characters.set_lod_chain(all_crowd());
    let red = rig.material(RED);
    let ids: Vec<CharacterId> = (0..200)
        .map(|k| {
            let place = at(f64::from(k % 20) - 9.5, 0.0, -f64::from(k / 20));
            let desc = CharacterDesc::new(mesh, red, place);
            rig.characters.spawn(rig.r.scene_mut(), desc).unwrap()
        })
        .collect();
    let device = rig.r.device().clone();
    let mut samples = Vec::new();
    for frame in 0..frames + 8 {
        for (k, id) in ids.iter().enumerate() {
            // Two clips, as in a crossfade: the dearest body there is.
            let play = CrowdPlayback::new(0, frame as f32 * 0.02 + k as f32 * 0.137);
            let play = play.blended(1, 0.0, 0.3);
            rig.characters.set_crowd_playback(*id, Some(play)).unwrap();
        }
        rig.frame(&[camera(25.0)]);
        let pass = timings.read(&device).into_iter();
        let ms = pass.filter(|(p, _)| *p == "char.gbuffer").map(|(_, ms)| ms);
        if frame >= 8 {
            samples.extend(ms);
        }
    }
    assert_eq!(rig.characters.stats().crowd, 200);
    assert_eq!(rig.characters.drawn(ViewId(0)), 200);
    samples
}

/// The `bench_crowd_p5` budget row: 200 baked bodies' GPU time in one view. A software
/// rasteriser, or an adapter with no timestamps, records nothing.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_crowd_p5() {
    let name = "euc_char_render::bench_crowd_p5";
    let _alone = euc_verify_harness::bench::exclusive();
    let Some((mut rig, timings)) = Rig::timed() else {
        println!("{name}: not measured: no GPU adapter");
        return;
    };
    let device = rig.r.device().clone();
    if device.info().is_software() || device.caps().timestamp_period_ns <= 0.0 {
        println!(
            "{name}: not measured: {} is a software rasteriser or has no timestamps",
            device.info().name
        );
        return;
    }
    let samples = crowd_p5(
        &mut rig,
        &timings,
        euc_verify_harness::bench::sample_count(),
    );
    euc_verify_harness::bench::record(name, "ms", &samples);
}

/// What the benchmark draws works on any adapter; only its budget row needs a real GPU.
#[test]
fn the_p5_crowd_draws_headless() {
    let Some((mut rig, timings)) = Rig::timed() else {
        return;
    };
    let samples = crowd_p5(&mut rig, &timings, 2);
    assert!(samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0));
}
