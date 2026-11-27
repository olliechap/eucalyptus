//! Part materials by domain (CHAR-20) on whatever adapter is present (lavapipe here): one
//! character with an opaque body, an alpha-cut card and a translucent visor in front of a lit
//! wall, seen by a camera and by a shadow view (`ViewKind::Shadow`, the renderer's shadow depth
//! that `char.shadow_depth` draws into). Each test returns early when there is no adapter.
//!
//! After a deliberate change to the look, rewrite the golden on the software driver with
//! `EUC_CHAR_BLESS=1 cargo test -p euc_char_render --test parts` and review the PNG.

use std::path::{Path, PathBuf};

use euc_char_render::{
    CharacterDesc, CharacterError, CharacterFeature, CharacterId, Characters, PartCoverage,
    PartDomain,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingSettings, ReflectionMethod, SkyLight,
};
use euc_math::{DVec3, Mat4, Quat, Vec3, WorldPos};
use euc_renderer::{
    DebugView, InstanceDesc, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId, FLAG_CAST_SHADOW, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const SIZE: u32 = 96;
const BLESS_ENV: &str = "EUC_CHAR_BLESS";
/// Texels a side of the coverage maps; the checker has 4 × 4 squares.
const MAP_SIZE: u32 = 32;
const BODY: Vec3 = Vec3::new(0.1, -0.75, 0.0);
const CARD: Vec3 = Vec3::new(-0.2, 0.4, 0.0);
const VISOR: Vec3 = Vec3::new(0.85, 0.3, 0.3);
/// The shadow view: metres across, texels a side.
const SHADOW_EXTENT: f32 = 4.0;
const SHADOW_SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// `plane` turned to face +Z and moved to `centre`.
fn facing_camera(half: f32, centre: Vec3) -> MeshData {
    let mut mesh = MeshData::plane(half, half);
    for p in &mut mesh.positions {
        *p = [p[0] + centre.x, -p[2] + centre.y, p[1] + centre.z];
    }
    for n in &mut mesh.normals {
        *n = [n[0], -n[2], n[1]];
    }
    mesh
}

/// Appends `part` to `mesh` as a new submesh.
fn append(mesh: &mut MeshData, part: &MeshData) {
    let base = mesh.positions.len() as u32;
    let first = mesh.indices.len() as u32;
    mesh.positions.extend(&part.positions);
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

/// Body (a box), card and visor, all on joint 0.
fn character_mesh() -> MeshData {
    let mut body = MeshData::cube(0.3);
    for p in &mut body.positions {
        *p = [p[0] + BODY.x, p[1] + BODY.y, p[2] + BODY.z];
    }
    let mut mesh = MeshData::default();
    append(&mut mesh, &body);
    append(&mut mesh, &facing_camera(0.5, CARD));
    append(&mut mesh, &facing_camera(0.3, VISOR));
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

fn checker(device: &Device) -> Texture {
    let check = MAP_SIZE / 4;
    coverage_map(device, |x, y| {
        if (x / check + y / check).is_multiple_of(2) {
            255
        } else {
            0
        }
    })
}

struct Rig {
    r: Renderer,
    characters: Characters,
    id: CharacterId,
    visor: MaterialId,
}

impl Rig {
    /// The character, a white wall 1 m behind it, a small red glass pane in front of the visor's
    /// corner, a sun from behind the camera, and no sky.
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        r.add_feature(Box::new(feature)).expect("characters");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            reflections: ReflectionMethod::Probes,
            contact_shadows: false,
            ..LightingSettings::default()
        });
        lighting.set_sky(SkyLight {
            intensity_scale: 0.0,
            upper_hemisphere_color: [0.0; 3],
            lower_hemisphere_color: [0.0; 3],
        });
        let mut sun = LightDesc::directional(Vec3::new(-0.7, -0.6, -1.0).normalize_or_zero(), 1.0);
        sun.casts_shadows = false;
        sun.contact_shadows = false;
        lighting.set_light(1, sun);

        let scene = r.scene_mut();
        let static_mesh = |scene: &mut euc_renderer::GpuScene, mesh: &MeshData| {
            let mesh = scene.meshes_mut().upload(&device, mesh).unwrap();
            scene.meshes_mut().single(mesh).unwrap()
        };
        let wall = static_mesh(scene, &facing_camera(4.0, Vec3::ZERO));
        let white = scene.add_material(MaterialParams {
            base_color: [0.8, 0.8, 0.8, 1.0],
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(wall, at(0.0, 0.0, -1.0));
        desc.material = white;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap();
        let pane = static_mesh(scene, &facing_camera(0.15, Vec3::ZERO));
        let red_glass = scene.add_material(MaterialParams {
            base_color: [0.9, 0.05, 0.05, 0.5],
            roughness: 0.3,
            ..MaterialParams::default()
        });
        scene
            .set_material_flags(red_glass, MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
        let mut desc = InstanceDesc::new(pane, at(1.05, 0.5, 1.0));
        desc.material = red_glass;
        scene.spawn(desc).unwrap();

        let mesh = characters
            .add_mesh(&device, scene, &character_mesh())
            .unwrap();
        let red = scene.add_material(MaterialParams {
            base_color: [0.8, 0.05, 0.05, 1.0],
            ..MaterialParams::default()
        });
        let green = scene.add_material(MaterialParams {
            base_color: [0.05, 0.8, 0.05, 1.0],
            ..MaterialParams::default()
        });
        let visor = scene.add_material(MaterialParams {
            base_color: [0.05, 0.1, 0.9, 0.5],
            roughness: 0.3,
            ..MaterialParams::default()
        });
        scene
            .set_material_flags(visor, MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
        let id = characters
            .spawn_parts(
                scene,
                CharacterDesc::new(mesh, red, WorldPos::ORIGIN),
                &[red, green, visor],
            )
            .unwrap();
        Some(Self {
            r,
            characters,
            id,
            visor,
        })
    }

    /// The camera's frame, and the shadow view's depth (0 where nothing casts).
    fn shoot(&mut self) -> (Vec<[u8; 3]>, Vec<f32>) {
        let view = View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
            .looking_at(WorldPos::ORIGIN);
        // Looking down -Z from the camera's place, deep enough for the character, not the wall.
        let shadow = View::shadow(
            ViewId(1),
            at(0.0, 0.0, 4.0),
            SHADOW_EXTENT,
            4.5,
            SHADOW_SIZE,
        );
        let mut image = Vec::new();
        for _ in 0..3 {
            image = self
                .r
                .render_and_capture(&[view.clone(), shadow.clone()], ViewId(0))
                .unwrap()
                .to_rgba8()
                .unwrap();
        }
        let depth = self.r.capture(ViewId(1)).unwrap().to_f32().unwrap();
        (
            image.chunks(4).map(|p| [p[0], p[1], p[2]]).collect(),
            depth.iter().map(|d| d[0]).collect(),
        )
    }

    fn counter(&self, feature: &str, name: &str) -> u64 {
        self.r
            .feature_counters(feature)
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }
}

/// The pixel a point lands on (the camera at +4 m on Z looking at the origin, 1 rad tall).
fn pixel_of(p: Vec3) -> usize {
    let d = 4.0 - p.z;
    let scale = 1.0 / (d * 0.5f32.tan());
    let x = (SIZE as f32 * 0.5 * (1.0 + p.x * scale)) as u32;
    let y = (SIZE as f32 * 0.5 * (1.0 - p.y * scale)) as u32;
    (y * SIZE + x) as usize
}

/// The shadow view's texels whose centres lie inside the square `half` metres either side of
/// `centre`, less a margin.
fn shadow_texels(centre: Vec3, half: f32) -> Vec<usize> {
    let texel = SHADOW_EXTENT / SHADOW_SIZE as f32;
    let inside = half - 0.05;
    (0..SHADOW_SIZE * SHADOW_SIZE)
        .filter(|&i| {
            let (u, v) = (i % SHADOW_SIZE, i / SHADOW_SIZE);
            let x = -SHADOW_EXTENT * 0.5 + (u as f32 + 0.5) * texel;
            let y = SHADOW_EXTENT * 0.5 - (v as f32 + 0.5) * texel;
            (x - centre.x).abs() < inside && (y - centre.y).abs() < inside
        })
        .map(|i| i as usize)
        .collect()
}

fn green(p: [u8; 3]) -> bool {
    p[1] > 40
        && u32::from(p[1]) * 2 > u32::from(p[0]) * 3
        && u32::from(p[1]) * 2 > u32::from(p[2]) * 3
}

/// The body draws opaque, the card has holes and so has its shadow, and the wall shows through
/// the visor tinted blue; the mesh is skinned once.
#[test]
fn parts_draw_opaque_cut_and_translucent_from_one_skinning() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let id = rig.id;
    // The card first without coverage: opaque, with a solid shadow.
    let (solid, solid_depth) = rig.shoot();
    let scene = rig.r.scene();
    assert_eq!(
        rig.characters.part_domain(scene, id, 0),
        Some(PartDomain::Opaque)
    );
    assert_eq!(
        rig.characters.part_domain(scene, id, 1),
        Some(PartDomain::Opaque)
    );
    assert_eq!(
        rig.characters.part_domain(scene, id, 2),
        Some(PartDomain::Translucent)
    );
    assert_eq!(rig.characters.part_domain(scene, id, 3), None);
    // Then cut by a checker, then cut away entirely (every texel below the cutoff).
    let card = checker(&device);
    rig.characters
        .set_part_coverage(id, 1, Some(PartCoverage::cut(card, 0.5)))
        .unwrap();
    assert_eq!(
        rig.characters.part_domain(rig.r.scene(), id, 1),
        Some(PartDomain::AlphaCut)
    );
    let (cut, cut_depth) = rig.shoot();
    let counters = rig.r.feature_counters(CharacterFeature::NAME);
    assert!(counters.contains(&("characters", 1)), "{counters:?}");
    assert!(counters.contains(&("skinned_vertices", 32)), "{counters:?}");
    // The visor and the glass pane, one queue item each, from two sources.
    assert_eq!(
        rig.counter("renderer.translucency", "translucent.queue_items"),
        2
    );
    assert_eq!(
        rig.counter("renderer.translucency", "translucent.queue_sources"),
        2
    );
    rig.characters
        .set_part_coverage(
            id,
            1,
            Some(PartCoverage::cut(coverage_map(&device, |_, _| 0), 0.5)),
        )
        .unwrap();
    let (gone, gone_depth) = rig.shoot();

    // The body: red where it is.
    let body = solid[pixel_of(BODY + Vec3::new(0.0, 0.0, 0.3))];
    assert!(
        body[0] > 2 * body[1].max(body[2]) && body[0] > 30,
        "body {body:?}"
    );

    // The card: solid green without coverage; about half green with the checker; none cut away.
    let card_pixels: Vec<usize> = (0..SIZE * SIZE)
        .map(|p| p as usize)
        .filter(|&p| green(solid[p]))
        .collect();
    assert!(card_pixels.len() > 200, "{} card pixels", card_pixels.len());
    let kept = card_pixels.iter().filter(|&&p| green(cut[p])).count();
    let share = kept as f32 / card_pixels.len() as f32;
    assert!((0.3..=0.7).contains(&share), "{share} of the card kept");
    assert!(
        card_pixels.iter().all(|&p| !green(gone[p])),
        "a card cut everywhere draws nothing"
    );

    // Its shadow: every card texel casts when solid, about half through the checker, none
    // once cut away. The body casts throughout; the translucent visor never does.
    let casting = |depth: &[f32], texels: &[usize]| {
        texels.iter().filter(|&&i| depth[i] > 0.0).count() as f32 / texels.len() as f32
    };
    let card_texels = shadow_texels(CARD, 0.5);
    assert!(card_texels.len() > 150, "{} card texels", card_texels.len());
    assert_eq!(casting(&solid_depth, &card_texels), 1.0);
    let share = casting(&cut_depth, &card_texels);
    assert!(
        (0.3..=0.7).contains(&share),
        "{share} of the card's shadow kept"
    );
    assert_eq!(casting(&gone_depth, &card_texels), 0.0);
    let body_texels = shadow_texels(BODY, 0.3);
    assert_eq!(casting(&cut_depth, &body_texels), 1.0);
    let visor_texels = shadow_texels(VISOR, 0.3);
    assert_eq!(casting(&cut_depth, &visor_texels), 0.0);

    // The visor: the wall behind it shows through, tinted blue; it casts no shadow.
    let visor = cut[pixel_of(VISOR)];
    let wall = cut[pixel_of(Vec3::new(1.7, -0.6, -1.0))];
    assert!(wall[0] > 60, "wall {wall:?}");
    assert!(
        u32::from(visor[2]) * 10 > u32::from(visor[0]) * 13,
        "visor {visor:?} is not blue"
    );
    assert!(
        u32::from(visor[0]) * 4 > u32::from(wall[0]),
        "visor {visor:?} hides the wall {wall:?}"
    );
    // An opaque visor would be dark blue: what is behind is not seen.
    rig.r.scene_mut().set_material_flags(rig.visor, 0).unwrap();
    let (opaque, _) = rig.shoot();
    assert!(
        opaque[pixel_of(VISOR)][0] < visor[0],
        "opaque visor {:?}, translucent {visor:?}",
        opaque[pixel_of(VISOR)]
    );
    assert_eq!(
        rig.counter("renderer.translucency", "translucent.queue_items"),
        1
    );
    assert_eq!(device.take_validation_errors(), Vec::new());

    against_golden(&device, "character_parts", &cut);
}

/// Coverage is checked: an unknown part, and a cutoff outside 0..=1, are refused; removing a
/// part's coverage makes it opaque again.
#[test]
fn coverage_is_validated_and_removable() {
    let Some(mut rig) = Rig::new() else { return };
    let id = rig.id;
    let c = PartCoverage {
        texture: None,
        cutoff: 0.5,
    };
    assert!(matches!(
        rig.characters.set_part_coverage(id, 3, Some(c)),
        Err(CharacterError::UnknownPart { part: 3, parts: 3 })
    ));
    for cutoff in [-0.5, 1.5, f32::NAN] {
        assert!(matches!(
            rig.characters
                .set_part_coverage(id, 1, Some(PartCoverage { cutoff, ..c })),
            Err(CharacterError::InvalidCoverage)
        ));
    }
    rig.characters.set_part_coverage(id, 0, Some(c)).unwrap();
    assert_eq!(rig.characters.part_coverage(id, 0), Some(c));
    let _ = rig.shoot();
    assert_eq!(
        rig.characters.part_domain(rig.r.scene(), id, 0),
        Some(PartDomain::AlphaCut)
    );
    rig.characters.set_part_coverage(id, 0, None).unwrap();
    assert_eq!(
        rig.characters.part_domain(rig.r.scene(), id, 0),
        Some(PartDomain::Opaque)
    );
    // Despawning forgets a character's coverage.
    rig.characters.set_part_coverage(id, 1, Some(c)).unwrap();
    rig.characters.despawn(rig.r.scene_mut(), id);
    assert_eq!(rig.characters.part_coverage(id, 1), None);
}

impl Rig {
    /// The camera's view alone.
    fn camera() -> View {
        View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
            .looking_at(WorldPos::ORIGIN)
    }

    /// One frame of the camera alone.
    fn frame(&mut self) -> Vec<[u8; 3]> {
        self.r
            .render_and_capture(&[Self::camera()], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap()
            .chunks(4)
            .map(|p| [p[0], p[1], p[2]])
            .collect()
    }

    /// The character's instance and its part instances, in part order.
    fn part_slots(&self) -> Vec<euc_renderer::InstanceId> {
        let mut out = vec![self.characters.instance(self.id).unwrap()];
        out.extend(self.characters.part_instances(self.id));
        out
    }
}

/// CHAR-22. A character's parts are one model of the GPU scene (REND-38): a move is one call
/// and one uploaded transform, and on the GPU every part reads the same transforms and sphere.
#[test]
fn a_multi_part_character_moves_with_one_upload() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let parts = rig.part_slots();
    assert_eq!(parts.len(), 3);
    let mut model = rig.r.scene().model_parts(parts[0]);
    model.sort();
    let mut sorted = parts.clone();
    sorted.sort();
    assert_eq!(
        model, sorted,
        "the parts are the character instance's model"
    );
    rig.frame();
    rig.frame();
    assert_eq!(
        rig.r.scene().stats().uploaded_transforms,
        0,
        "a still frame"
    );

    rig.characters
        .set_transform(
            rig.r.scene_mut(),
            rig.id,
            at(0.3, 0.0, 0.0),
            Quat::from_axis_angle(Vec3::Y, 0.2),
            Vec3::ONE,
        )
        .unwrap();
    rig.frame();
    assert_eq!(
        rig.r.scene().stats().uploaded_transforms,
        1,
        "three parts move as one transform"
    );
    let slots: Vec<usize> = parts
        .iter()
        .map(|&p| rig.r.scene().slot(p).unwrap() as usize)
        .collect();
    let gpu = rig.r.scene_mut().read_instances(&device).unwrap();
    let first = gpu[slots[0]];
    assert_ne!(first.transform, first.previous, "the move has motion");
    for &s in &slots[1..] {
        assert_eq!(
            (
                gpu[s].transform,
                gpu[s].previous,
                gpu[s].sphere,
                gpu[s].info[3]
            ),
            (first.transform, first.previous, first.sphere, first.info[3]),
            "every part reads the model's transforms, sphere and palette"
        );
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// CHAR-22 with REND-28. A snap (a teleport after the frame's pose) is no motion for any part:
/// every part's transform equals its previous one on the GPU, the joints' palette is shared,
/// and the motion vectors over the body and the card are the still wall's.
#[test]
fn a_snap_gives_every_part_zero_motion() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let parts = rig.part_slots();
    rig.r.set_debug_view(DebugView::MotionVectors);
    rig.frame();
    rig.frame();
    let wall = pixel_of(Vec3::new(-1.5, -1.5, -1.0));
    let offset = Vec3::new(0.4, 0.0, 0.0);
    let body = pixel_of(BODY + offset);
    let card = pixel_of(CARD + offset + Vec3::new(0.0, 0.3, 0.0));
    let read = |rig: &mut Rig| {
        let slots: Vec<usize> = parts
            .iter()
            .map(|&p| rig.r.scene().slot(p).unwrap() as usize)
            .collect();
        let gpu = rig.r.scene_mut().read_instances(&device).unwrap();
        slots.into_iter().map(|s| gpu[s]).collect::<Vec<_>>()
    };

    // A move with motion: the body and the card show it.
    let pose = |x: f32| [Mat4::from_translation(Vec3::new(x, 0.0, 0.0))];
    rig.characters
        .set_pose(rig.r.scene_mut(), rig.id, &pose(0.2))
        .unwrap();
    rig.characters
        .set_transform(
            rig.r.scene_mut(),
            rig.id,
            at(0.2, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let image = rig.frame();
    let moved = read(&mut rig);
    assert!(moved.iter().all(|g| g.transform != g.previous));
    let body_moving = pixel_of(BODY + Vec3::new(0.4, 0.0, 0.0));
    assert_ne!(image[body_moving], image[wall], "the move shows as motion");

    // A snap: posed, then teleported. No part moves on the frame that draws it there.
    rig.characters
        .set_pose(rig.r.scene_mut(), rig.id, &pose(0.0))
        .unwrap();
    rig.characters
        .teleport(
            rig.r.scene_mut(),
            rig.id,
            at(0.4, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let image = rig.frame();
    let snapped = read(&mut rig);
    for g in &snapped {
        assert_eq!(g.transform, g.previous, "no motion for any part");
        assert_eq!(g.info[3], snapped[0].info[3], "one palette");
        assert_eq!(g.transform[3], 0.4);
    }
    assert_eq!(image[body], image[wall], "the body's motion is zero");
    assert_eq!(image[card], image[wall], "the card's motion is zero");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

/// On a software driver, compares the frame with golden `name`, or writes it when blessing.
fn against_golden(device: &Device, name: &str, pixels: &[[u8; 3]]) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let rgba: Vec<u8> = pixels
        .iter()
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    let image = Image::new(SIZE, SIZE, rgba).expect("image");
    let path = golden_path(name);
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    assert_eq!(
        (golden.width, golden.height),
        (image.width, image.height),
        "{name}: golden size"
    );
    let result = flip(&golden, &image, DEFAULT_PPD, &[]).expect("flip");
    // The threshold the renderer's goldens use for a scene against its approved golden.
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}
