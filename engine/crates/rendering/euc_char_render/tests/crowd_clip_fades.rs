//! Crowd clip crossfades (ANIM-27) on whatever adapter is present (lavapipe here): a fading
//! crowd body draws the mix of its two clips' palettes, blended once a frame into rows its atlas
//! reserves and read as a one-frame clip, as a character twin posed with the same rows draws;
//! faders past the reserve draw their frame's clip; motion follows the blend; a frame with no
//! fade is CHAR-33's to the byte; a fader casts its blend; cut and skin parts keep their batches;
//! and the ECS component drives it. Each GPU test returns early with no adapter. Generated data
//! only: CHAR-07's bar and its `swing` and `lift` clips, CHAR-33's headed bar, CHAR-20's checker
//! coverage, grey and skin coloured materials.

use euc_char_render::{
    appearance_variant, AnimTexture, CharacterDesc, CharacterFeature, CharacterMeshId, Characters,
    CrowdCharacter, CrowdClip, CrowdClipFade, CrowdClipFadeStats, CrowdDesc, CrowdFadeFrom,
    CrowdFrame, CrowdId, CrowdMeshId, CrowdVariant, CrowdVariantTable, Crowds, PartCoverage,
    SkinProfile, SKIN_MODEL_ID,
};
use euc_ecs::{World, WorldDesc};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ReflectionMethod, SkyLight, CASCADE_SHADOWS,
};
use euc_math::{splitmix64, DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    decode_model_word, DebugView, FrameInput, Mat4Ext, MaterialId, MeshData, Renderer,
    RendererDesc, View, ViewId, GBUFFER_EMISSIVE,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

/// CHAR-07's clips, CHAR-33's still clip, and a third clip for cuts.
const SWING: u64 = 11;
const LIFT: u64 = 22;
const STILL: u64 = 33;
const SWAY: u64 = 44;
/// A padding clip that fills an atlas toward the texture limit.
const PAD: u64 = 99;

const HEAD_R: f32 = 0.09;
const HEAD_Y: f32 = 2.1;
const GREY: [f32; 3] = [0.5, 0.5, 0.5];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn skin(family: u8) -> SkinProfile {
    SkinProfile {
        family,
        ..SkinProfile::with_albedo([0.75, 0.5, 0.4])
    }
}

// ---------------------------------------------------------------------------------------------
// Meshes and atlases

fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
    let mut mesh = MeshData::default();
    for r in 0..=rings {
        let theta = std::f32::consts::PI * r as f32 / rings as f32;
        for s in 0..=segments {
            let phi = std::f32::consts::TAU * s as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            mesh.positions
                .push([n.x * radius, n.y * radius, n.z * radius]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs
                .push([s as f32 / segments as f32, r as f32 / rings as f32]);
        }
    }
    let row = segments + 1;
    for r in 0..rings {
        for s in 0..segments {
            let a = r * row + s;
            let b = a + row;
            mesh.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    mesh
}

/// CHAR-07's bar, 2 m tall: rings of four vertices; the lower rings follow joint 0, the middle
/// ring is shared, the upper rings follow joint 1, and one ring's weights do not sum to one.
fn bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 6] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.25, [0, 1, 0, 0], [0.1, 0.3, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push(joints);
            mesh.weights.push(weights);
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

/// CHAR-33's headed bar: part 0 a sphere of `HEAD_R` at `HEAD_Y` on the upper joint; part 1
/// CHAR-07's bar.
fn headed_bar() -> MeshData {
    let mut mesh = uv_sphere(HEAD_R, 24, 48);
    for p in &mut mesh.positions {
        p[1] += HEAD_Y;
    }
    let n = mesh.positions.len();
    mesh.joints = vec![[1, 0, 0, 0]; n];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; n];
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; n];
    let head = 0..mesh.indices.len() as u32;
    let body = bar();
    let base = mesh.positions.len() as u32;
    mesh.positions.extend(&body.positions);
    mesh.normals.extend(&body.normals);
    mesh.uvs.extend(&body.uvs);
    mesh.joints.extend(&body.joints);
    mesh.weights.extend(&body.weights);
    mesh.tangents.extend(&body.tangents);
    mesh.indices.extend(body.indices.iter().map(|i| base + i));
    mesh.submeshes = vec![head.clone(), head.end..mesh.indices.len() as u32];
    mesh
}

fn rows_of(t: &Transform) -> [f32; 12] {
    euc_renderer::math::instance_matrix(t, Vec3::ZERO).to_affine_rows()
}

/// CHAR-07's `bend`: the upper joint bent by `angle` about Z at 1 m, the whole lifted by `lift`.
fn bend(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    let up = Vec3::new(0.0, lift, 0.0);
    [
        rows_of(&Transform {
            translation: up,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }),
        rows_of(&Transform {
            translation: pivot - rotation.rotate(pivot) + up,
            rotation,
            scale: Vec3::ONE,
        }),
    ]
}

/// CHAR-07's `swing` (key 11) and `lift` (key 22), CHAR-33's still clip (33), a third clip
/// `sway` (44, the upper joint bent the other way and turning), and, with `pad` frames, a
/// padding clip (99) that brings the atlas toward the texture's limit.
fn atlas_padded(pad: u16) -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| bend(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(SWING, 8.0 / 30.0, 8, &swing).unwrap();
    let lift: Vec<[f32; 12]> = (0..5)
        .flat_map(|f| bend(0.2, 0.3 * (std::f32::consts::TAU * f as f32 / 5.0).sin()))
        .collect();
    atlas.add_clip(LIFT, 5.0 / 30.0, 5, &lift).unwrap();
    atlas
        .add_clip(STILL, 1.0 / 30.0, 1, &bend(0.0, 0.0))
        .unwrap();
    let sway: Vec<[f32; 12]> = (0..6)
        .flat_map(|f| bend(-0.5 + 0.1 * f as f32, 0.0))
        .collect();
    atlas.add_clip(SWAY, 6.0 / 30.0, 6, &sway).unwrap();
    if pad > 0 {
        let rows: Vec<[f32; 12]> = (0..pad).flat_map(|_| bend(0.0, 0.0)).collect();
        atlas
            .add_clip(PAD, f32::from(pad) / 30.0, pad, &rows)
            .unwrap();
    }
    atlas
}

fn atlas() -> AnimTexture {
    atlas_padded(0)
}

/// Rows of `atlas_padded(0)`: the bind row and 8 + 5 + 1 + 6 frames.
const BASE_ROWS: u16 = 21;

/// A seed whose pedestrian wears row `row` of a table of `rows` rows.
fn seed_of(row: u16, rows: u16) -> u64 {
    let mut s = 7;
    loop {
        let seed = splitmix64(&mut s);
        if appearance_variant(seed, rows) == Some(row) {
            return seed;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The rig (CHAR-33's, with the sun's direction a parameter for CHAR-25's cascade)

struct Rig {
    r: Renderer,
    crowds: Crowds,
    characters: Characters,
    lighting: LightingHandle,
    grey: MaterialId,
    skin: MaterialId,
}

/// CHAR-33's lighting: a sun without shadows, no AO, a black sky.
fn new_rig() -> Option<Rig> {
    rig_with(Vec3::new(1.0, -0.4, -0.5), false)
}

/// CHAR-25's hook rig: a sun nearly overhead casting into one cascade.
fn shadow_rig() -> Option<Rig> {
    rig_with(Vec3::new(0.1, -1.0, 0.05), true)
}

fn rig_with(sun_direction: Vec3, shadows: bool) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let crowds = feature.crowds();
    let characters = feature.characters();
    let casters = feature.casters();
    r.add_feature(Box::new(feature)).expect("characters");
    let feature = LightingFeature::new().with_casters(casters);
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting");
    lighting.set_settings(LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        cascades: 1,
        shadow_distance_m: 12.0,
        shadow_resolution: 1024,
        ..LightingSettings::default()
    });
    lighting.set_sky(SkyLight {
        intensity_scale: 0.0,
        upper_hemisphere_color: [0.0; 3],
        lower_hemisphere_color: [0.0; 3],
    });
    let mut sun = LightDesc::directional(sun_direction.normalize_or_zero(), 4.0);
    sun.casts_shadows = shadows;
    sun.contact_shadows = false;
    lighting.set_light(1, sun);
    let mut names = vec![GBUFFER_EMISSIVE];
    if shadows {
        names.push(CASCADE_SHADOWS);
    }
    lighting.request_capture(&names);
    r.scene_mut()
        .set_shading_models(vec![euc_char_render::skin_shading_model()]);
    let grey = r.scene_mut().add_material(euc_renderer::MaterialParams {
        base_color: [GREY[0], GREY[1], GREY[2], 1.0],
        roughness: 0.5,
        ..euc_renderer::MaterialParams::default()
    });
    let skin = r.scene_mut().add_material(skin(0).standard_material());
    Some(Rig {
        r,
        crowds,
        characters,
        lighting,
        grey,
        skin,
    })
}

/// A crowd mesh and its clips.
#[derive(Clone, Copy)]
struct Mesh {
    id: CrowdMeshId,
    swing: Option<CrowdClip>,
    lift: Option<CrowdClip>,
    sway: Option<CrowdClip>,
    still: Option<CrowdClip>,
}

impl Rig {
    fn add_mesh(&mut self, mesh: &MeshData, atlas: AnimTexture) -> Mesh {
        let device = self.r.device().clone();
        let atlas_id = self.crowds.add_atlas(&device, atlas).unwrap();
        let id = self
            .crowds
            .add_mesh(&device, self.r.scene_mut(), mesh, atlas_id)
            .unwrap();
        Mesh {
            id,
            swing: self.crowds.clip(id, SWING),
            lift: self.crowds.clip(id, LIFT),
            sway: self.crowds.clip(id, SWAY),
            still: self.crowds.clip(id, STILL),
        }
    }

    fn add_character_mesh(&mut self, mesh: &MeshData) -> CharacterMeshId {
        let device = self.r.device().clone();
        self.characters
            .add_mesh(&device, self.r.scene_mut(), mesh)
            .unwrap()
    }

    /// CHAR-33's head binding: one row (outfit 0, untinted) with the outfit `[skin, grey]`.
    fn bind_head(&mut self, mesh: CrowdMeshId) {
        let t = CrowdVariantTable {
            version: 1,
            outfits: vec!["outfit_a".into()],
            variants: vec![CrowdVariant {
                outfit: 0,
                tint: (1.0, 1.0, 1.0),
            }],
        };
        let outfits = vec![vec![self.skin, self.grey]];
        let id = self
            .crowds
            .add_part_variants(self.r.scene(), &t, &outfits)
            .unwrap();
        self.crowds
            .set_variants(self.r.scene_mut(), mesh, Some(id))
            .unwrap();
    }

    /// A grey member of `mesh` at `position` turned by `facing`, at `clip` and `phase`.
    fn member(
        &mut self,
        mesh: Mesh,
        position: WorldPos,
        facing: f32,
        clip: Option<CrowdClip>,
        phase: f32,
    ) -> CrowdId {
        let id = self
            .crowds
            .spawn(
                self.r.scene_mut(),
                CrowdDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    seed: Some(seed_of(0, 1)),
                    ..CrowdDesc::new(mesh.id, self.grey, position)
                },
            )
            .unwrap();
        self.crowds.set_frame(id, clip, phase).unwrap();
        id
    }

    fn fade(&self, id: CrowdId, clip: Option<CrowdClip>, phase: f32, weight: f32) {
        self.crowds
            .set_fade_from(
                id,
                Some(CrowdFadeFrom {
                    clip,
                    phase,
                    weight,
                }),
            )
            .unwrap();
    }

    /// A character of `mesh` posed with `rows`.
    fn twin(
        &mut self,
        mesh: CharacterMeshId,
        position: WorldPos,
        facing: f32,
        rows: &[[f32; 12]],
    ) -> euc_char_render::CharacterId {
        let id = self
            .characters
            .spawn(
                self.r.scene_mut(),
                CharacterDesc {
                    rotation: Quat::from_axis_angle(Vec3::Y, facing),
                    ..CharacterDesc::new(mesh, self.grey, position)
                },
            )
            .unwrap();
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, rows)
            .unwrap();
        id
    }

    fn frame(&mut self, views: &[View]) {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    fn capture(&mut self, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.set_debug_view(debug);
        let image = self
            .r
            .render_and_capture(std::slice::from_ref(view), view.id)
            .unwrap()
            .to_rgba8()
            .unwrap();
        self.r.set_debug_view(DebugView::None);
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        image
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert!(used.iter().any(|k| k == key), "{key}");
    }

    fn set_debug(&mut self, value: &str) {
        let value = value.to_string();
        self.r.apply_settings(&|key| match key {
            "r.char.debug_view" => Some(SettingValue::Text(value.clone())),
            _ => None,
        });
    }

    /// The G-buffer's emissive capture of the last frame.
    fn emissive(&self, view: &View) -> Vec<[f32; 4]> {
        self.lighting
            .read_capture(self.r.device(), view.id, GBUFFER_EMISSIVE)
            .expect("emissive")
            .to_f32()
            .unwrap()
    }

    fn cascade(&self, view: &View) -> Vec<f32> {
        self.lighting
            .read_capture_layer(self.r.device(), view.id, CASCADE_SHADOWS, 0)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }

    fn shadow_depth(&self, id: ViewId) -> Vec<f32> {
        self.r
            .capture(id)
            .unwrap()
            .to_f32()
            .unwrap()
            .iter()
            .map(|t| t[0])
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Views and measures

/// CHAR-07's camera: the bar at the origin from 4 m south, 1 m up.
fn camera(size: u32) -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 4.0), 1.0, size, size).looking_at(at(0.0, 1.0, 0.0))
}

/// CHAR-25's camera, looking down at the origin from above as the sun does.
fn high_camera() -> View {
    View::perspective(ViewId(0), at(0.0, 5.0, 7.0), 1.0, 96, 64).looking_at(at(0.0, 0.5, 0.0))
}

/// CHAR-25's renderer shadow view, looking down -Z at the bar from 5 m south.
fn shadow_view() -> View {
    View::shadow(ViewId(1), at(0.0, 1.0, 5.0), 3.0, 10.0, 128)
}

/// Pixels covered in a `Depth` capture (the background is black).
fn covered(depth: &[u8]) -> Vec<bool> {
    depth.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect()
}

fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|m| **m).count()
}

/// CHAR-07's `compare`: the share of covered pixels whose coverage differs, and the largest
/// channel difference where both cover.
fn compare(a: &[u8], a_cover: &[bool], b: &[u8], b_cover: &[bool]) -> (f32, u8) {
    let any = a_cover
        .iter()
        .zip(b_cover)
        .filter(|(x, y)| **x || **y)
        .count();
    let differ = a_cover.iter().zip(b_cover).filter(|(x, y)| x != y).count();
    let mut worst = 0u8;
    for (i, (x, y)) in a_cover.iter().zip(b_cover).enumerate() {
        if *x && *y {
            for c in 0..3 {
                worst = worst.max(a[i * 4 + c].abs_diff(b[i * 4 + c]));
            }
        }
    }
    (differ as f32 / any.max(1) as f32, worst)
}

/// CHAR-07's `twin_captures`: `Normals` then `Depth` of both rigs in step, so both draw the same
/// frame numbers (the view's jitter follows the frame).
fn twin_captures(a: &mut Rig, b: &mut Rig, view: &View) -> [Vec<u8>; 4] {
    let a_normals = a.capture(view, DebugView::Normals);
    let b_normals = b.capture(view, DebugView::Normals);
    let a_depth = a.capture(view, DebugView::Depth);
    let b_depth = b.capture(view, DebugView::Depth);
    [a_normals, a_depth, b_normals, b_depth]
}

/// CHAR-07's `assert_twins`: at most 1% of covered pixels differ in coverage and 2/255 in any
/// channel.
fn assert_twins(captures: &[Vec<u8>; 4], what: &str) -> (f32, u8) {
    let [a_normals, a_depth, b_normals, b_depth] = captures;
    let (a, b) = (covered(a_depth), covered(b_depth));
    assert!(count(&a) > 40, "{what}: the bar is drawn");
    let mut worst = (0.0f32, 0u8);
    for (x, y) in [(a_normals, b_normals), (a_depth, b_depth)] {
        let (share, channel) = compare(x, &a, y, &b);
        worst = (worst.0.max(share), worst.1.max(channel));
        assert!(share <= 0.01, "{what}: {share} of pixels differ");
        assert!(channel <= 2, "{what}: channels differ by {channel}");
    }
    worst
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

fn depth_gap(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .filter(|(x, y)| **x > 0.0 && **y > 0.0)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn depth_cover(depth: &[f32]) -> Vec<bool> {
    depth.iter().map(|d| *d > 0.0).collect()
}

/// The blended rows a fader draws: `sample_clip_fade` of the bar atlas.
fn blend_rows(
    clip: Option<CrowdClip>,
    phase: f32,
    from: Option<CrowdClip>,
    from_phase: f32,
    weight: f32,
) -> Vec<[f32; 12]> {
    let atlas = atlas();
    let (mut scratch, mut rows) = (Vec::new(), Vec::new());
    atlas.sample_clip_fade(
        clip,
        phase,
        from,
        from_phase,
        weight,
        &mut scratch,
        &mut rows,
    );
    rows
}

/// CHAR-20's checker coverage, 32 texels with 8-texel checks, cut at 0.5.
fn checker(rig: &Rig) -> PartCoverage {
    const MAP: u32 = 32;
    let check = MAP / 4;
    let mut texels = Vec::new();
    for y in 0..MAP {
        for x in 0..MAP {
            let a = if (x / check + y / check).is_multiple_of(2) {
                255
            } else {
                0
            };
            texels.extend([255, 255, 255, a]);
        }
    }
    let texture: Texture = rig
        .r
        .device()
        .create_texture_with_levels(
            &TextureDesc::d2(
                "test.coverage",
                MAP,
                MAP,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&texels],
        )
        .unwrap();
    PartCoverage::cut(texture, 0.5)
}

// ---------------------------------------------------------------------------------------------
// Tests

#[test]
fn a_fading_body_draws_the_blend_of_its_clips() {
    let (Some(mut crowd), Some(mut character), Some(mut plain)) = (new_rig(), new_rig(), new_rig())
    else {
        return;
    };
    let view = camera(64);
    let mesh = crowd.add_mesh(&bar(), atlas());
    let plain_mesh = plain.add_mesh(&bar(), atlas());
    let char_mesh = character.add_character_mesh(&bar());
    let mut worst = (0.0f32, 0u8);
    for facing in [0.0f32, 2.2] {
        for w in [1.0f32, 0.75, 0.5, 0.25] {
            let what = format!("facing {facing}, weight {w}");
            let id = crowd.member(mesh, WorldPos::ORIGIN, facing, mesh.lift, 0.6);
            crowd.fade(id, mesh.swing, 0.3, w);
            let rows = blend_rows(mesh.lift, 0.6, mesh.swing, 0.3, w);
            let twin = character.twin(char_mesh, WorldPos::ORIGIN, facing, &rows);
            let other = plain.member(plain_mesh, WorldPos::ORIGIN, facing, plain_mesh.swing, 0.3);
            let captures = twin_captures(&mut crowd, &mut character, &view);
            let (share, channel) = assert_twins(&captures, &what);
            worst = (worst.0.max(share), worst.1.max(channel));
            assert_eq!(
                crowd.crowds.clip_fade_stats(),
                CrowdClipFadeStats {
                    fading: 1,
                    blended: 1,
                    over_rows: 0,
                    unbaked: 0,
                    reserve_bytes: 2 * 32 * 2 * 48,
                },
                "{what}"
            );
            if w == 1.0 {
                let captures = twin_captures(&mut crowd, &mut plain, &view);
                let (share, channel) = assert_twins(&captures, &format!("{what}, plain"));
                worst = (worst.0.max(share), worst.1.max(channel));
            }
            crowd.crowds.despawn(crowd.r.scene_mut(), id);
            character.characters.despawn(character.r.scene_mut(), twin);
            plain.crowds.despawn(plain.r.scene_mut(), other);
        }
    }
    println!(
        "fading body against its blended twin: {:.4} of covered pixels differ, channels by {}",
        worst.0, worst.1
    );
}

/// A view of a grid of members: 9 columns 0.7 m apart and 4 rows 2.5 m apart, from 14 m.
fn grid_view() -> View {
    View::perspective(ViewId(0), at(0.0, 4.5, 14.0), 1.0, 160, 160).looking_at(at(0.0, 4.5, 0.0))
}

fn grid_position(i: usize) -> WorldPos {
    at((i % 9) as f64 * 0.7 - 2.8, (i / 9) as f64 * 2.5, 0.0)
}

#[test]
fn fades_over_the_rows_draw_their_frame_s_clip() {
    let view = grid_view();
    // An atlas whose rows leave a reserve of 6, 3 a half, that cannot grow: of 4 faders, the
    // highest id draws its frame's clip.
    let (Some(mut a), Some(mut b)) = (new_rig(), new_rig()) else {
        return;
    };
    for (k, rig) in [&mut a, &mut b].into_iter().enumerate() {
        let mesh = rig.add_mesh(&bar(), atlas_padded(8186 - BASE_ROWS));
        for i in 0..4 {
            let id = rig.member(mesh, grid_position(i), 0.0, mesh.lift, 0.6);
            if i < 3 || k == 0 {
                rig.fade(id, mesh.swing, 0.1 + 0.02 * i as f32, 0.5);
            }
        }
    }
    let ia = [
        a.capture(&view, DebugView::Normals),
        a.capture(&view, DebugView::Depth),
    ];
    let ib = [
        b.capture(&view, DebugView::Normals),
        b.capture(&view, DebugView::Depth),
    ];
    assert!(count(&covered(&ia[1])) > 50);
    assert!(ia == ib, "the one over the rows draws as with no fade");
    let stats = a.crowds.clip_fade_stats();
    assert_eq!(
        (
            stats.fading,
            stats.blended,
            stats.over_rows,
            stats.reserve_bytes
        ),
        (4, 3, 1, 6 * 2 * 48)
    );
    assert_eq!(a.crowds.stats().drawn, 4);

    // An atlas of 8,192 rows: no reserve, every fader draws its frame's clip.
    let (Some(mut a), Some(mut b)) = (new_rig(), new_rig()) else {
        return;
    };
    for (k, rig) in [&mut a, &mut b].into_iter().enumerate() {
        let mesh = rig.add_mesh(&bar(), atlas_padded(8192 - BASE_ROWS));
        for i in 0..3 {
            let id = rig.member(mesh, grid_position(i), 0.0, mesh.lift, 0.6);
            if k == 0 {
                rig.fade(id, mesh.swing, 0.3, 0.5);
            }
        }
    }
    let ia = a.capture(&view, DebugView::Normals);
    let ib = b.capture(&view, DebugView::Normals);
    assert!(ia == ib, "with no reserve a fader draws its frame's clip");
    let stats = a.crowds.clip_fade_stats();
    assert_eq!(
        (
            stats.fading,
            stats.blended,
            stats.over_rows,
            stats.reserve_bytes
        ),
        (3, 0, 3, 0)
    );

    // A fade from a clip not in the atlas: unbaked, drawn with its frame's clip.
    let (Some(mut a), Some(mut b)) = (new_rig(), new_rig()) else {
        return;
    };
    for (k, rig) in [&mut a, &mut b].into_iter().enumerate() {
        let mesh = rig.add_mesh(&bar(), atlas());
        let id = rig.member(mesh, WorldPos::ORIGIN, 0.0, mesh.lift, 0.6);
        if k == 0 {
            rig.fade(id, Some(CrowdClip(9)), 0.3, 0.5);
        }
    }
    let ia = a.capture(&camera(64), DebugView::Normals);
    let ib = b.capture(&camera(64), DebugView::Normals);
    assert!(ia == ib, "an unbaked fade draws its frame's clip");
    let stats = a.crowds.clip_fade_stats();
    assert_eq!((stats.fading, stats.blended, stats.unbaked), (1, 0, 1));
    a.crowds.set_fade_from(CrowdId(0), None).unwrap();
    a.fade(CrowdId(0), None, 0.3, 0.5);
    a.frame(&[camera(64)]);
    assert_eq!(a.crowds.clip_fade_stats().unbaked, 1);

    // The reserve's bytes: each atlas's reserved rows × joints × 48.
    let Some(mut rig) = new_rig() else { return };
    rig.add_mesh(&bar(), atlas());
    rig.add_mesh(&bar(), atlas_padded(8186 - BASE_ROWS));
    rig.add_mesh(&bar(), atlas_padded(8192 - BASE_ROWS));
    rig.frame(&[camera(64)]);
    assert_eq!(
        rig.crowds.clip_fade_stats().reserve_bytes,
        (64 + 6) * 2 * 48
    );
}

#[test]
fn motion_vectors_follow_a_clip_fade() {
    let view = camera(64);
    let (Some(mut rig), Some(mut plain)) = (new_rig(), new_rig()) else {
        return;
    };
    let mesh = rig.add_mesh(&bar(), atlas());
    let plain_mesh = plain.add_mesh(&bar(), atlas());
    let still = |image: &[u8], cover: &[bool]| {
        let zero = [image[0], image[1], image[2]];
        cover.iter().enumerate().filter(|(_, c)| **c).all(|(i, _)| {
            image[i * 4].abs_diff(zero[0]) <= 1 && image[i * 4 + 1].abs_diff(zero[1]) <= 1
        })
    };
    let moving = |image: &[u8], cover: &[bool]| {
        let zero = [image[0], image[1], image[2]];
        cover
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                **c && (image[i * 4].abs_diff(zero[0]) > 3
                    || image[i * 4 + 1].abs_diff(zero[1]) > 3)
            })
            .count()
    };
    let id = rig.member(mesh, WorldPos::ORIGIN, 0.0, mesh.swing, 0.0);
    let p = plain.member(plain_mesh, WorldPos::ORIGIN, 0.0, plain_mesh.swing, 0.0);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    plain.capture(&view, DebugView::Depth);

    // The clip changes with a fade from the last frame's clip, at weight 1: the motion of the
    // outgoing clip going on, within 2/255 of a plain swing from 0.0 to 0.2.
    rig.crowds.set_frame(id, mesh.lift, 0.6).unwrap();
    rig.fade(id, mesh.swing, 0.2, 1.0);
    plain.crowds.set_frame(p, plain_mesh.swing, 0.2).unwrap();
    let motion = rig.capture(&view, DebugView::MotionVectors);
    let plain_motion = plain.capture(&view, DebugView::MotionVectors);
    assert!(moving(&motion, &cover) > 5, "the fade's first frame moves");
    let (_, channel) = compare(&motion, &cover, &plain_motion, &cover);
    assert!(channel <= 2, "motion against plain swing: {channel}");
    println!("a fade's first frame against plain swing: motion channels by {channel}");

    // The weight falls: still moving.
    rig.fade(id, mesh.swing, 0.25, 0.5);
    let motion = rig.capture(&view, DebugView::MotionVectors);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    assert!(moving(&motion, &cover) > 5, "the weight's change moves");

    // After a blended frame, the fade ends: the frame's clip goes on from the blend.
    rig.crowds.set_frame(id, mesh.lift, 0.62).unwrap();
    rig.fade(id, mesh.swing, 0.05, 1.0);
    rig.frame(std::slice::from_ref(&view));
    rig.crowds.set_frame(id, mesh.lift, 0.65).unwrap();
    rig.crowds.set_fade_from(id, None).unwrap();
    let motion = rig.capture(&view, DebugView::MotionVectors);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    assert!(moving(&motion, &cover) > 5, "the end of a fade moves");

    // A fade to a clip that is neither last frame's clip nor its outgoing: a cut.
    rig.crowds.set_frame(id, mesh.sway, 0.3).unwrap();
    rig.fade(id, mesh.swing, 0.5, 0.5);
    let motion = rig.capture(&view, DebugView::MotionVectors);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    assert!(still(&motion, &cover), "a cut into a fade has no motion");

    // A teleport during a fade.
    rig.crowds.set_frame(id, mesh.sway, 0.35).unwrap();
    rig.fade(id, mesh.swing, 0.55, 0.25);
    rig.crowds
        .teleport(
            rig.r.scene_mut(),
            id,
            at(0.3, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let motion = rig.capture(&view, DebugView::MotionVectors);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    assert!(
        still(&motion, &cover),
        "a teleport during a fade has no motion"
    );

    // A fader over the rows at its fade's first frame: its frame's clip, after another clip.
    let Some(mut full) = new_rig() else { return };
    let mesh = full.add_mesh(&bar(), atlas_padded(8192 - BASE_ROWS));
    let id = full.member(mesh, WorldPos::ORIGIN, 0.0, mesh.swing, 0.0);
    full.frame(std::slice::from_ref(&view));
    full.crowds.set_frame(id, mesh.lift, 0.6).unwrap();
    full.fade(id, mesh.swing, 0.2, 1.0);
    let motion = full.capture(&view, DebugView::MotionVectors);
    let cover = covered(&full.capture(&view, DebugView::Depth));
    assert_eq!(full.crowds.clip_fade_stats().over_rows, 1);
    assert!(still(&motion, &cover), "a fader over the rows cuts");
}

/// The captures the bytes test compares: Albedo, Normals, Depth, Emissive, InstanceIds and
/// MotionVectors of `main`, the renderer's shadow view and the cascade.
fn shots(rig: &mut Rig, main: &View) -> (Vec<Vec<u8>>, Vec<f32>, Vec<f32>) {
    let mut images = Vec::new();
    for debug in [
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::Depth,
        DebugView::Emissive,
        DebugView::InstanceIds,
        DebugView::MotionVectors,
    ] {
        images.push(rig.capture(main, debug));
    }
    let shadow = shadow_view();
    rig.r
        .render(&FrameInput {
            views: &[main.clone(), shadow.clone()],
            time: 0.0,
        })
        .unwrap();
    let depth = rig.shadow_depth(shadow.id);
    let cascade = rig.cascade(main);
    (images, depth, cascade)
}

/// CHAR-33's headed bar with CHAR-35's checker on its head, at `positions`, the first with a
/// skin profile.
fn headed_members(rig: &mut Rig, positions: &[WorldPos]) -> (Mesh, Vec<CrowdId>) {
    let mesh = rig.add_mesh(&headed_bar(), atlas());
    rig.bind_head(mesh.id);
    let coverage = checker(rig);
    rig.crowds
        .set_part_coverage(mesh.id, 0, Some(coverage))
        .unwrap();
    let ids: Vec<CrowdId> = positions
        .iter()
        .map(|&p| rig.member(mesh, p, 0.0, mesh.still, 0.0))
        .collect();
    rig.crowds.set_skin(ids[0], Some(skin(4))).unwrap();
    rig.characters.wait_for_skin_lut();
    (mesh, ids)
}

#[test]
fn clip_fades_leave_every_other_byte_alone() {
    let main = View::perspective(ViewId(0), at(0.0, 1.2, 4.0), 1.0, 128, 128)
        .looking_at(at(0.0, 1.2, 0.0));
    // First: never faded, faded then `None`, faded at weight 0; the debug view off and
    // `profile`.
    for debug in ["off", "profile"] {
        let mut runs = Vec::new();
        for run in 0..3 {
            let Some(mut rig) = shadow_rig() else { return };
            let (mesh, ids) = headed_members(&mut rig, &[WorldPos::ORIGIN]);
            rig.set_debug(debug);
            match run {
                1 => {
                    rig.fade(ids[0], mesh.swing, 0.3, 0.5);
                    rig.frame(std::slice::from_ref(&main));
                    rig.crowds.set_fade_from(ids[0], None).unwrap();
                }
                2 => rig.fade(ids[0], mesh.swing, 0.3, 0.0),
                _ => rig.frame(std::slice::from_ref(&main)),
            }
            let s = shots(&mut rig, &main);
            runs.push((
                s,
                rig.crowds.batches(),
                rig.crowds.stats(),
                rig.crowds.shadow_stats(),
            ));
        }
        for k in 1..3 {
            assert!(
                runs[0].0 .0 == runs[k].0 .0,
                "{debug}, run {k}: captures differ"
            );
            assert!(
                runs[0].0 .1 == runs[k].0 .1,
                "{debug}, run {k}: shadow view differs"
            );
            assert!(
                runs[0].0 .2 == runs[k].0 .2,
                "{debug}, run {k}: cascade differs"
            );
            assert_eq!(runs[0].1, runs[k].1, "{debug}, run {k}");
            assert_eq!(runs[0].2, runs[k].2, "{debug}, run {k}");
            assert_eq!(runs[0].3, runs[k].3, "{debug}, run {k}");
        }
    }
    // Then: A fading at 0.5 beside B, against A not fading. Every pixel A covers in neither run
    // is the same in every capture.
    let mut runs = Vec::new();
    for fading in [true, false] {
        let Some(mut rig) = shadow_rig() else { return };
        let (mesh, ids) = headed_members(&mut rig, &[at(-0.6, 0.0, 0.0), at(0.6, 0.0, 0.0)]);
        if fading {
            rig.fade(ids[0], mesh.swing, 0.3, 0.5);
        }
        let s = shots(&mut rig, &main);
        let a_ids = rig.capture(&main, DebugView::InstanceIds);
        runs.push((
            s,
            a_ids,
            rig.crowds.batches(),
            rig.crowds.stats(),
            rig.crowds.shadow_stats(),
        ));
    }
    // A's pixels: those whose instance id differs from B's and the background's, in either run.
    let a_mask = |ids: &[u8], b_at: usize| -> Vec<bool> {
        let b = &ids[b_at * 4..b_at * 4 + 4];
        let bg = &ids[0..4];
        ids.chunks(4).map(|p| p != b && p != bg).collect()
    };
    let b_pixel = {
        let p = main
            .view_proj(WorldPos::ORIGIN)
            .clip_point(Vec3::new(0.6, 0.6, 0.2));
        let x = ((p[0] / p[3] * 0.5 + 0.5) * main.width as f32) as usize;
        let y = ((0.5 - p[1] / p[3] * 0.5) * main.height as f32) as usize;
        y * main.width as usize + x
    };
    let (with, without) = (&runs[0], &runs[1]);
    let mask_a: Vec<bool> = a_mask(&with.1, b_pixel)
        .iter()
        .zip(a_mask(&without.1, b_pixel))
        .map(|(x, y)| *x || y)
        .collect();
    assert!(count(&mask_a) > 100, "A is drawn");
    let mut outside = 0;
    for (x, y) in with.0 .0.iter().zip(&without.0 .0) {
        for k in 0..mask_a.len() {
            if !mask_a[k] && x[k * 4..k * 4 + 4] != y[k * 4..k * 4 + 4] {
                outside += 1;
            }
        }
    }
    assert_eq!(outside, 0, "pixels outside A changed");
    assert_eq!(with.2, without.2);
    assert_eq!(with.3, without.3);
    assert_eq!(with.4, without.4);
    println!(
        "A fading beside B: {} pixels of A, 0 changed outside",
        count(&mask_a)
    );
}

#[test]
fn a_fading_body_casts_its_blend() {
    let view = high_camera();
    for position in [WorldPos::ORIGIN, at(2.0, 8.0, -1.0)] {
        let (Some(mut crowd), Some(mut twin)) = (shadow_rig(), shadow_rig()) else {
            return;
        };
        let mesh = crowd.add_mesh(&bar(), atlas());
        let char_mesh = twin.add_character_mesh(&bar());
        let id = crowd.member(mesh, position, 0.4, mesh.lift, 0.6);
        crowd.fade(id, mesh.swing, 0.3, 0.5);
        let rows = blend_rows(mesh.lift, 0.6, mesh.swing, 0.3, 0.5);
        twin.twin(char_mesh, position, 0.4, &rows);
        for _ in 0..3 {
            crowd.frame(std::slice::from_ref(&view));
            twin.frame(std::slice::from_ref(&view));
        }
        let (a, b) = (crowd.cascade(&view), twin.cascade(&view));
        let (ca, cb) = (depth_cover(&a), depth_cover(&b));
        let overlap = iou(&ca, &cb);
        let gap = depth_gap(&a, &b);
        println!(
            "fader at {:?}: crowd {} texels, character {} texels, IoU {overlap:.4}, depth gap {gap:e}",
            position.0,
            count(&ca),
            count(&cb)
        );
        assert!(count(&cb) > 100, "the twin casts");
        assert!(overlap >= 0.995, "IoU {overlap}");
        assert!(gap <= 1e-4, "depth gap {gap}");
        assert_eq!(crowd.crowds.clip_fade_stats().blended, 1);
        if position != WorldPos::ORIGIN {
            assert_eq!(crowd.crowds.stats().drawn, 0, "out of every view");
        }
    }
}

#[test]
fn fading_cut_and_skin_parts_keep_their_batches() {
    let view = View::perspective(ViewId(0), at(0.0, f64::from(HEAD_Y), 0.9), 1.0, 128, 128)
        .looking_at(at(0.0, f64::from(HEAD_Y), 0.0));
    let mut runs = Vec::new();
    for (fading, cut) in [(false, true), (true, true), (true, false)] {
        let Some(mut rig) = new_rig() else { return };
        let mesh = rig.add_mesh(&headed_bar(), atlas());
        rig.bind_head(mesh.id);
        if cut {
            let coverage = checker(&rig);
            rig.crowds
                .set_part_coverage(mesh.id, 0, Some(coverage))
                .unwrap();
        }
        let id = rig.member(mesh, WorldPos::ORIGIN, 0.0, mesh.still, 0.0);
        rig.crowds.set_skin(id, Some(skin(5))).unwrap();
        rig.characters.wait_for_skin_lut();
        if fading {
            rig.fade(id, mesh.swing, 0.0, 0.5);
        }
        rig.frame(std::slice::from_ref(&view));
        rig.frame(std::slice::from_ref(&view));
        let words: Vec<(u8, u32)> = rig
            .emissive(&view)
            .iter()
            .map(|e| decode_model_word(e[3]))
            .collect();
        runs.push((rig.crowds.batches(), words, rig.crowds.clip_fade_stats()));
    }
    let (still_cut, fading_cut, fading_uncut) = (&runs[0], &runs[1], &runs[2]);
    assert_eq!(fading_cut.0, still_cut.0, "a fade keeps the batches");
    assert!(fading_cut.0.iter().any(|b| b.part == 0 && b.cut && b.skin));
    assert_eq!(fading_cut.2.blended, 1);
    let skin_of =
        |words: &[(u8, u32)]| -> Vec<bool> { words.iter().map(|w| w.0 == SKIN_MODEL_ID).collect() };
    let (kept, head) = (skin_of(&fading_cut.1), skin_of(&fading_uncut.1));
    assert!(count(&head) > 400, "head of {} pixels", count(&head));
    for (i, w) in fading_cut.1.iter().enumerate() {
        if w.0 == SKIN_MODEL_ID {
            assert_eq!(*w, (SKIN_MODEL_ID, 5), "pixel {i}");
        }
    }
    let k = kept.iter().zip(&head).filter(|(a, b)| **a && **b).count();
    let share = k as f32 / count(&head) as f32;
    println!("a fading cut skin head keeps {share:.3}");
    assert!((0.3..=0.7).contains(&share), "the cut keeps {share}");
}

#[test]
fn crowd_clip_fade_components_drive_the_fade() {
    let Some(mut rig) = new_rig() else { return };
    let view = camera(64);
    let mesh = rig.add_mesh(&bar(), atlas());
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    world
        .insert(e, CrowdCharacter::new(mesh.id, rig.grey))
        .unwrap();
    world
        .insert(
            e,
            WorldTransform {
                position: WorldPos::ORIGIN,
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    world
        .insert(
            e,
            CrowdFrame {
                clip_key: LIFT,
                phase: 0.6,
                facing: 0.0,
            },
        )
        .unwrap();
    world
        .insert(
            e,
            CrowdClipFade {
                clip_key: SWING,
                phase: 0.3,
                weight: 0.75,
            },
        )
        .unwrap();
    let step = |rig: &mut Rig, world: &World| {
        rig.r.extract(world);
        rig.frame(std::slice::from_ref(&view));
    };
    step(&mut rig, &world);
    let id = CrowdId(0);
    assert_eq!(
        rig.crowds.fade_from(id),
        Some(CrowdFadeFrom {
            clip: mesh.swing,
            phase: 0.3,
            weight: 0.75
        })
    );
    assert_eq!(rig.crowds.clip_fade_stats().blended, 1);
    world.get_mut::<CrowdClipFade>(e).unwrap().weight = 0.25;
    step(&mut rig, &world);
    assert_eq!(rig.crowds.fade_from(id).map(|f| f.weight), Some(0.25));
    world.remove::<CrowdClipFade>(e).unwrap();
    step(&mut rig, &world);
    assert_eq!(rig.crowds.fade_from(id), None);
    assert_eq!(rig.crowds.clip_fade_stats().fading, 0);
    world
        .insert(
            e,
            CrowdClipFade {
                clip_key: 0x5EED,
                phase: 0.3,
                weight: 0.5,
            },
        )
        .unwrap();
    step(&mut rig, &world);
    assert_eq!(rig.crowds.fade_from(id).map(|f| f.clip), Some(None));
    let stats = rig.crowds.clip_fade_stats();
    assert_eq!((stats.unbaked, stats.blended), (1, 0));
}

/// A view of 200 members, 20 columns 0.7 m apart and 10 rows 2.5 m apart.
fn horde_view() -> View {
    View::perspective(ViewId(0), at(0.0, 12.0, 34.0), 1.0, 256, 256).looking_at(at(0.0, 12.0, 0.0))
}

fn horde_position(i: usize) -> WorldPos {
    at((i % 20) as f64 * 0.7 - 6.65, (i / 20) as f64 * 2.5, 0.0)
}

/// CHAR-45: 200 bodies of one atlas, 20 of them fading a frame before the rest, against the same
/// bodies over 10 atlases, whose reserves never grow. The atlas grows on the frame the rest
/// start, and last frame's blends move with it: every pixel and motion vector is the same.
#[test]
fn a_horde_that_changes_clip_together_blends_to_the_last_body() {
    let view = horde_view();
    let (Some(mut one), Some(mut ten)) = (new_rig(), new_rig()) else {
        return;
    };
    let meshes = [vec![one.add_mesh(&bar(), atlas())], {
        (0..10).map(|_| ten.add_mesh(&bar(), atlas())).collect()
    }];
    let mut rigs = [one, ten];
    let phase = |i: usize, f: usize| (0.01 * i as f32 + 0.04 * f as f32).fract();
    let mut ids = [Vec::new(), Vec::new()];
    for ((rig, meshes), ids) in rigs.iter_mut().zip(&meshes).zip(&mut ids) {
        for i in 0..200 {
            let mesh = meshes[i % meshes.len()];
            ids.push((
                rig.member(mesh, horde_position(i), 0.0, mesh.swing, phase(i, 0)),
                mesh,
            ));
        }
        rig.frame(std::slice::from_ref(&view));
    }
    let mut frame = |f: usize, started: &dyn Fn(usize) -> bool, debug: DebugView| {
        let mut images = Vec::new();
        for (rig, ids) in rigs.iter_mut().zip(&ids) {
            for (i, &(id, mesh)) in ids.iter().enumerate() {
                if started(i) {
                    rig.crowds.set_frame(id, mesh.lift, phase(i, f)).unwrap();
                    rig.fade(id, mesh.swing, phase(i, f), 1.0 - 0.2 * f as f32);
                } else {
                    rig.crowds.set_frame(id, mesh.swing, phase(i, f)).unwrap();
                }
            }
            images.push(rig.capture(&view, debug));
        }
        assert!(images[0] == images[1], "frame {f}: {debug:?}");
        let stats = rigs[0].crowds.clip_fade_stats();
        assert_eq!((stats.over_rows, stats.blended), (0, stats.fading));
        (stats, images.swap_remove(0))
    };
    let (few, _) = frame(1, &|i| i % 10 == 7, DebugView::Normals);
    assert_eq!((few.blended, few.reserve_bytes), (20, 2 * 32 * 2 * 48));
    let (all, _) = frame(2, &|_| true, DebugView::MotionVectors);
    assert_eq!((all.blended, all.reserve_bytes), (200, 2 * 256 * 2 * 48));
    let (_, normals) = frame(3, &|_| true, DebugView::Normals);
    let (_, depth) = frame(4, &|_| true, DebugView::Depth);
    assert!(count(&covered(&depth)) > 3000);
    assert!(normals.chunks(4).any(|p| p[..3] != normals[..3]));
}

/// CHAR-45: a fading body out of every view and shadow map takes no row, and has no motion from
/// its clip on the frame it is first seen.
#[test]
fn a_fading_body_nothing_draws_takes_no_row() {
    let Some(mut rig) = new_rig() else { return };
    let mesh = rig.add_mesh(&bar(), atlas());
    let id = rig.member(mesh, WorldPos::ORIGIN, 0.0, mesh.lift, 0.6);
    rig.fade(id, mesh.swing, 0.2, 0.5);
    let away =
        View::perspective(ViewId(2), at(0.0, 1.0, 4.0), 1.0, 64, 64).looking_at(at(0.0, 1.0, 9.0));
    rig.frame(std::slice::from_ref(&away));
    let stats = rig.crowds.clip_fade_stats();
    assert_eq!((stats.fading, stats.blended, stats.over_rows), (1, 0, 0));
    assert_eq!(rig.crowds.stats().drawn, 0);
    let view = camera(64);
    let motion = rig.capture(&view, DebugView::MotionVectors);
    assert_eq!(rig.crowds.clip_fade_stats().blended, 1);
    let cover = covered(&rig.capture(&view, DebugView::Depth));
    assert!(count(&cover) > 50);
    let zero = [motion[0], motion[1]];
    assert!(
        cover.iter().enumerate().filter(|(_, c)| **c).all(|(i, _)| {
            motion[i * 4].abs_diff(zero[0]) <= 1 && motion[i * 4 + 1].abs_diff(zero[1]) <= 1
        }),
        "first seen in the middle of a fade: no motion"
    );

    // With shadow maps: a body out of the view blends while a map holds it, and not past them.
    let Some(mut rig) = shadow_rig() else { return };
    let mesh = rig.add_mesh(&bar(), atlas());
    let near = rig.member(mesh, at(2.0, 8.0, -1.0), 0.0, mesh.lift, 0.6);
    let far = rig.member(mesh, at(300.0, 0.0, 300.0), 0.0, mesh.lift, 0.6);
    for id in [near, far] {
        rig.fade(id, mesh.swing, 0.2, 0.5);
    }
    for _ in 0..3 {
        rig.frame(std::slice::from_ref(&high_camera()));
    }
    assert_eq!(rig.crowds.stats().drawn, 0);
    let stats = rig.crowds.clip_fade_stats();
    assert_eq!((stats.fading, stats.blended, stats.over_rows), (2, 1, 0));
    // With crowd bodies casting nothing (CHAR-38), nothing draws it.
    rig.set("r.char.crowd_cast_shadows", SettingValue::Bool(false));
    rig.frame(std::slice::from_ref(&high_camera()));
    assert_eq!(rig.crowds.clip_fade_stats().blended, 0);
}

/// CHAR-45: where an atlas cannot grow, a body keeps its row until its fade ends, and one that
/// cut stays cut until its own does, even once rows are free.
#[test]
fn a_body_keeps_its_row_until_its_fade_ends() {
    let view = grid_view();
    let (Some(mut a), Some(mut b)) = (new_rig(), new_rig()) else {
        return;
    };
    let mut frames = Vec::new();
    for (k, rig) in [&mut a, &mut b].into_iter().enumerate() {
        let mesh = rig.add_mesh(&bar(), atlas_padded(8186 - BASE_ROWS));
        let ids: Vec<CrowdId> = (0..6)
            .map(|i| rig.member(mesh, grid_position(i), 0.0, mesh.lift, 0.6))
            .collect();
        let blended = |rig: &Rig| {
            let s = rig.crowds.clip_fade_stats();
            (s.blended, s.over_rows)
        };
        let mut shots = Vec::new();
        // The three high ids fade first; then the low ones start and find no row. `b` never
        // fades those.
        for &id in &ids[3..] {
            rig.fade(id, mesh.swing, 0.2, 0.75);
        }
        rig.frame(std::slice::from_ref(&view));
        if k == 0 {
            for &id in &ids[..3] {
                rig.fade(id, mesh.swing, 0.2, 0.9);
            }
        }
        shots.push(rig.capture(&view, DebugView::Normals));
        assert_eq!(blended(rig), (3, if k == 0 { 3 } else { 0 }));
        // The high ones end: three rows are free, and the low ones still cut.
        for &id in &ids[3..] {
            rig.crowds.set_fade_from(id, None).unwrap();
        }
        shots.push(rig.capture(&view, DebugView::Normals));
        assert_eq!(blended(rig), (0, if k == 0 { 3 } else { 0 }));
        // Their next fade has rows.
        for &id in &ids[..3] {
            rig.crowds.set_frame(id, mesh.sway, 0.1).unwrap();
            rig.fade(id, mesh.lift, 0.6, 0.9);
        }
        shots.push(rig.capture(&view, DebugView::Normals));
        assert_eq!(blended(rig), (3, 0));
        frames.push(shots);
    }
    assert!(frames[0] == frames[1]);
}
