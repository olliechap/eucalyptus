//! Characters cast into lighting's own shadow maps (CHAR-21) through
//! `CharacterFeature::casters` registered with `LightingFeature::with_casters`. One sun cascade is
//! captured and read back: reverse-Z depth, 0 where nothing cast. Numbers on whatever adapter is
//! present (lavapipe here), no goldens; each test returns early without an adapter.

use euc_char_render::{
    CharacterDesc, CharacterFeature, CharacterId, CharacterLodChain, CharacterLods, Characters,
    CrowdClips, CrowdPlayback, PartCoverage, PartDomain,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    CASCADE_SHADOWS,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId, FLAG_CAST_SHADOW, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

const W: u32 = 96;
const H: u32 = 64;
/// Texels a side of the coverage maps; the checker has 4 × 4 squares.
const MAP_SIZE: u32 = 32;
const BODY: Vec3 = Vec3::new(-1.5, 0.5, 0.0);
const CARD: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const VISOR: Vec3 = Vec3::new(1.5, 1.0, 0.0);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Appends `part` moved to `centre` to `mesh` as a new submesh.
fn append(mesh: &mut MeshData, part: &MeshData, centre: Vec3) {
    let base = mesh.positions.len() as u32;
    let first = mesh.indices.len() as u32;
    mesh.positions.extend(
        part.positions
            .iter()
            .map(|p| [p[0] + centre.x, p[1] + centre.y, p[2] + centre.z]),
    );
    mesh.normals.extend(&part.normals);
    mesh.uvs.extend(&part.uvs);
    let tangents = if part.tangents.is_empty() {
        vec![[1.0, 0.0, 0.0, 1.0]; part.positions.len()]
    } else {
        part.tangents.clone()
    };
    mesh.tangents.extend(tangents);
    mesh.indices.extend(part.indices.iter().map(|i| i + base));
    mesh.submeshes.push(first..mesh.indices.len() as u32);
}

/// A body (a box) and, with `parts`, a card and a visor laid flat facing the sun.
fn mesh(parts: bool) -> MeshData {
    let mut mesh = MeshData::default();
    append(&mut mesh, &MeshData::cube(0.4), BODY);
    if parts {
        append(&mut mesh, &MeshData::plane(0.5, 0.5), CARD);
        append(&mut mesh, &MeshData::plane(0.4, 0.4), VISOR);
    }
    mesh
}

fn skinned(mut mesh: MeshData) -> MeshData {
    mesh.joints = vec![[0; 4]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    mesh
}

fn coverage_map(device: &Device, alpha: impl Fn(u32, u32) -> u8) -> Texture {
    let mut texels = Vec::new();
    for y in 0..MAP_SIZE {
        for x in 0..MAP_SIZE {
            texels.extend([255, 255, 255, alpha(x, y)]);
        }
    }
    device
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.coverage",
                MAP_SIZE,
                MAP_SIZE,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&texels],
        )
        .unwrap()
}

/// How lighting is wired: with the characters' hook or without.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hook {
    Characters,
    None,
}

struct Rig {
    r: Renderer,
    characters: Characters,
    lighting: LightingHandle,
}

impl Rig {
    fn new(hook: Hook) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        let mut lighting = LightingFeature::new();
        if hook == Hook::Characters {
            lighting = lighting.with_casters(feature.casters());
        }
        r.add_feature(Box::new(feature)).expect("characters");
        let handle = lighting.handle();
        r.add_feature(Box::new(lighting)).expect("lighting");
        handle.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            cascades: 1,
            shadow_distance_m: 12.0,
            shadow_resolution: 1024,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        let mut sun = LightDesc::directional(Vec3::new(0.1, -1.0, 0.05).normalize_or_zero(), 5.0);
        sun.contact_shadows = false;
        handle.set_light(1, sun);
        handle.request_capture(&[CASCADE_SHADOWS]);
        Some(Self {
            r,
            characters,
            lighting: handle,
        })
    }

    fn material(&mut self, base_color: [f32; 4], translucent: bool) -> MaterialId {
        let scene = self.r.scene_mut();
        let m = scene.add_material(MaterialParams {
            base_color,
            ..MaterialParams::default()
        });
        if translucent {
            scene
                .set_material_flags(m, MATERIAL_FLAG_TRANSLUCENT)
                .unwrap();
        }
        m
    }

    fn spawn(
        &mut self,
        mesh_data: &MeshData,
        desc: impl FnOnce(CharacterDesc) -> CharacterDesc,
        parts: &[MaterialId],
    ) -> CharacterId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = self
            .characters
            .add_mesh(&device, scene, &skinned(mesh_data.clone()))
            .unwrap();
        let desc = desc(CharacterDesc::new(mesh, parts[0], WorldPos::ORIGIN));
        self.characters.spawn_parts(scene, desc, parts).unwrap()
    }

    /// `mesh` as a static GPU scene caster at the origin.
    fn spawn_static(&mut self, mesh: &MeshData, material: MaterialId) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let handle = scene.meshes_mut().upload(&device, mesh).unwrap();
        let geometry = scene.meshes_mut().single(handle).unwrap();
        let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap();
    }

    /// Renders `frames` frames of `view` and returns the cascade's depth.
    fn cascade(&mut self, view: &View, frames: u32) -> Vec<f32> {
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.lighting
            .read_capture_layer(self.r.device(), view.id, CASCADE_SHADOWS, 0)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }
}

/// A camera looking down at the character from the south.
fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 5.0, 7.0), 1.0, W, H).looking_at(at(0.0, 0.5, 0.0))
}

fn covered(depth: &[f32]) -> Vec<bool> {
    depth.iter().map(|d| *d > 0.0).collect()
}

fn count(covered: &[bool]) -> usize {
    covered.iter().filter(|c| **c).count()
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

/// A character in view casts in the cascade where the same mesh as a static caster does, and
/// nothing without the hook.
#[test]
fn a_character_casts_in_the_cascade() {
    let Some(mut rig) = Rig::new(Hook::Characters) else {
        return;
    };
    let grey = rig.material([0.5, 0.5, 0.5, 1.0], false);
    rig.spawn(&mesh(false), |d| d, &[grey]);
    let view = camera();
    let cast = covered(&rig.cascade(&view, 3));
    assert_eq!(rig.lighting.stats().shadow_feature_casters, 1);

    let Some(mut reference) = Rig::new(Hook::Characters) else {
        return;
    };
    let grey = reference.material([0.5, 0.5, 0.5, 1.0], false);
    reference.spawn_static(&mesh(false), grey);
    let expected = covered(&reference.cascade(&view, 3));
    assert_eq!(reference.lighting.stats().shadow_feature_casters, 0);
    assert!(count(&expected) > 500, "{} texels", count(&expected));
    let overlap = iou(&cast, &expected);
    println!(
        "character {} texels, static {} texels, IoU {overlap:.4}",
        count(&cast),
        count(&expected)
    );
    assert!(overlap > 0.98, "IoU {overlap}");

    let Some(mut without) = Rig::new(Hook::None) else {
        return;
    };
    let grey = without.material([0.5, 0.5, 0.5, 1.0], false);
    without.spawn(&mesh(false), |d| d, &[grey]);
    assert_eq!(count(&covered(&without.cascade(&view, 3))), 0);
}

/// An alpha-cut card casts through its coverage, the translucent visor casts nothing, and the
/// body throughout.
#[test]
fn a_cut_part_leaves_holes_in_the_cascade() {
    let Some(mut rig) = Rig::new(Hook::Characters) else {
        return;
    };
    let device = rig.r.device().clone();
    let red = rig.material([0.8, 0.05, 0.05, 1.0], false);
    let green = rig.material([0.05, 0.8, 0.05, 1.0], false);
    let visor = rig.material([0.05, 0.1, 0.9, 0.5], true);
    let id = rig.spawn(&mesh(true), |d| d, &[red, green, visor]);
    let view = camera();
    let solid = covered(&rig.cascade(&view, 3));
    assert_eq!(
        rig.characters.part_domain(rig.r.scene(), id, 2),
        Some(PartDomain::Translucent)
    );

    let check = MAP_SIZE / 4;
    let checker = coverage_map(&device, |x, y| {
        if (x / check + y / check).is_multiple_of(2) {
            255
        } else {
            0
        }
    });
    rig.characters
        .set_part_coverage(id, 1, Some(PartCoverage::cut(checker, 0.5)))
        .unwrap();
    assert_eq!(
        rig.characters.part_domain(rig.r.scene(), id, 1),
        Some(PartDomain::AlphaCut)
    );
    let cut = covered(&rig.cascade(&view, 2));
    rig.characters
        .set_part_coverage(
            id,
            1,
            Some(PartCoverage::cut(coverage_map(&device, |_, _| 0), 0.5)),
        )
        .unwrap();
    let gone = covered(&rig.cascade(&view, 2));

    // The card's texels: covered with it solid, not with it cut away.
    let card: Vec<usize> = (0..solid.len()).filter(|&i| solid[i] && !gone[i]).collect();
    assert!(card.len() > 300, "{} card texels", card.len());
    // The cut away card leaves the body: nothing else changes.
    assert!(count(&gone) > 500, "{} body texels", count(&gone));
    assert!((0..solid.len()).all(|i| !gone[i] || solid[i]));
    let kept = card.iter().filter(|&&i| cut[i]).count() as f32 / card.len() as f32;
    println!(
        "card {} texels, {kept:.3} kept by the checker; body {}",
        card.len(),
        count(&gone)
    );
    assert!(
        (0.3..=0.7).contains(&kept),
        "{kept} of the card's shadow kept"
    );
    // The body casts throughout, whatever the card's coverage.
    assert!((0..solid.len()).all(|i| !gone[i] || cut[i]));

    // The visor casts nothing while translucent; made opaque, it adds its texels.
    rig.r.scene_mut().set_material_flags(visor, 0).unwrap();
    let opaque = covered(&rig.cascade(&view, 2));
    let visor_texels = (0..solid.len()).filter(|&i| opaque[i] && !gone[i]).count();
    assert!(visor_texels > 200, "{visor_texels} visor texels");
}

/// A character out of the camera's frustum, between the sun and what the camera sees, is
/// skinned from the frame after lighting's maps first touch it, and casts.
#[test]
fn an_off_screen_character_still_casts() {
    // Looking down at the ground ahead; the character 8 m up, above the frustum's top.
    let view =
        View::perspective(ViewId(0), at(0.0, 2.0, 4.0), 1.0, W, H).looking_at(at(0.0, 0.0, 0.0));
    for hook in [Hook::None, Hook::Characters] {
        let Some(mut rig) = Rig::new(hook) else {
            return;
        };
        let grey = rig.material([0.5, 0.5, 0.5, 1.0], false);
        rig.spawn(
            &mesh(false),
            |mut d| {
                d.position = at(1.5, 8.0, 0.0);
                d
            },
            &[grey],
        );
        let first = covered(&rig.cascade(&view, 1));
        assert_eq!(count(&first), 0, "{hook:?}: not skinned on the first frame");
        assert_eq!(rig.characters.stats().unseen, 1);
        let later = covered(&rig.cascade(&view, 2));
        match hook {
            Hook::None => {
                assert_eq!(rig.characters.stats().unseen, 1);
                assert_eq!(count(&later), 0);
            }
            Hook::Characters => {
                assert_eq!(rig.characters.stats().unseen, 0);
                assert!(count(&later) > 300, "{} texels", count(&later));
                assert_eq!(rig.lighting.stats().shadow_feature_casters, 1);
            }
        }
    }
}

/// With the hook registered and a character that does not cast, the cascade and the lit frame
/// are the same bit for bit as without the hook.
#[test]
fn characters_that_cast_nothing_leave_the_maps_bit_identical() {
    let view = camera();
    let mut shots = Vec::new();
    for hook in [Hook::None, Hook::Characters] {
        let Some(mut rig) = Rig::new(hook) else {
            return;
        };
        let grey = rig.material([0.5, 0.5, 0.5, 1.0], false);
        let red = rig.material([0.8, 0.05, 0.05, 1.0], false);
        let mut ground = MeshData::plane(6.0, 6.0);
        for p in &mut ground.positions {
            p[1] -= 0.1;
        }
        rig.spawn_static(&ground, grey);
        rig.spawn_static(&MeshData::cube(0.3), grey);
        rig.spawn(
            &mesh(true),
            |mut d| {
                d.cast_shadow = false;
                d
            },
            &[red, red, red],
        );
        let depth: Vec<u32> = rig.cascade(&view, 3).iter().map(|d| d.to_bits()).collect();
        let image = rig
            .r
            .render_and_capture(std::slice::from_ref(&view), view.id)
            .unwrap()
            .to_rgba8()
            .unwrap();
        assert_eq!(rig.lighting.stats().shadow_feature_casters, 0);
        assert!(depth.iter().any(|d| *d != 0), "the static casters cast");
        shots.push((depth, image));
    }
    assert!(shots[0].0 == shots[1].0, "cascade differs with the hook");
    assert!(shots[0].1 == shots[1].1, "lit frame differs with the hook");
}

/// Baked crowd bodies (CHAR-07) cast in the cascade in their clip's pose as the same characters
/// skinned by the skinning pass do, their cut parts with holes and their visors not at all.
#[test]
fn a_crowd_casts_in_the_cascade_as_skinned_characters_do() {
    let mut cascades = Vec::new();
    for baked in [true, false] {
        let Some(mut rig) = Rig::new(Hook::Characters) else {
            return;
        };
        let device = rig.r.device().clone();
        rig.characters.set_lod_chain(CharacterLodChain {
            distances_m: [0.0, 0.0, 1e6],
            ..CharacterLodChain::default()
        });
        let grey = rig.material([0.5, 0.5, 0.5, 1.0], false);
        let glass = rig.material([0.5, 0.5, 0.5, 0.5], true);
        let scene = rig.r.scene_mut();
        let mesh = rig
            .characters
            .add_mesh(&device, scene, &skinned(mesh(true)))
            .unwrap();
        let row = |x: f32| [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let mut clips = CrowdClips::new(1);
        clips.push("slide", &[row(-1.0), row(1.0)]).unwrap();
        let clips = rig.characters.add_crowd_animation(&device, clips).unwrap();
        if baked {
            let lods = CharacterLods {
                animation: Some(clips),
                ..CharacterLods::default()
            };
            rig.characters.set_mesh_lods(mesh, lods).unwrap();
        }
        let checker = coverage_map(&device, |x, y| {
            if (x / 8 + y / 8).is_multiple_of(2) {
                255
            } else {
                0
            }
        });
        for (k, z) in [-1.5, 0.0, 1.5].into_iter().enumerate() {
            let phase = 0.4 + k as f32 * 0.1;
            let scene = rig.r.scene_mut();
            let desc = CharacterDesc::new(mesh, grey, at(0.0, 0.0, z));
            let parts = [grey, grey, glass];
            let id = rig.characters.spawn_parts(scene, desc, &parts).unwrap();
            rig.characters
                .set_part_coverage(id, 1, Some(PartCoverage::cut(checker, 0.5)))
                .unwrap();
            if baked {
                let play = CrowdPlayback::new(0, phase);
                rig.characters.set_crowd_playback(id, Some(play)).unwrap();
            } else {
                let rows = [row(phase * 2.0 - 1.0)];
                rig.characters.set_pose_rows(scene, id, &rows).unwrap();
            }
        }
        cascades.push(covered(&rig.cascade(&camera(), 3)));
        assert_eq!(rig.lighting.stats().shadow_feature_casters, 3);
        assert_eq!(rig.characters.stats().crowd, if baked { 3 } else { 0 });
    }
    let overlap = iou(&cascades[0], &cascades[1]);
    println!("{} texels, IoU {overlap:.4}", count(&cascades[0]));
    assert!(count(&cascades[0]) > 1000);
    assert!(overlap > 0.99, "IoU {overlap}");
}
