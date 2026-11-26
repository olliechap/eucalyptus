//! The look features a game's art relies on, drawn by the client's standard world features on a
//! headless GPU device: alpha-cut (masked) materials and their shadows, double-sided cards,
//! blended cards and full-resolution offscreen shots.

#![cfg(feature = "world")]

use euc_client::{Camera, Client, ClientDesc};
use euc_lighting::LightDesc;
use euc_materials::{PbrAlphaMode, PbrMaterialData};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{GeometryId, InstanceDesc, MaterialId, MeshData};

static DUMPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const W: u32 = 128;
const H: u32 = 128;

fn client() -> Client {
    let mut desc = ClientDesc::new("Look", "look");
    desc.width = W;
    desc.height = H;
    Client::headless(desc).unwrap()
}

fn geometry(client: &mut Client, mesh: &MeshData) -> GeometryId {
    let device = client.renderer.device().clone();
    let meshes = client.renderer.scene_mut().meshes_mut();
    let handle = meshes.upload(&device, mesh).unwrap();
    meshes.single(handle).unwrap()
}

fn material(client: &mut Client, data: &PbrMaterialData) -> MaterialId {
    let world = client.features.world().unwrap().clone();
    let mut runtime = world.materials.lock().unwrap();
    runtime
        .add_instance(client.renderer.scene_mut(), data.to_instance().unwrap())
        .unwrap()
}

fn spawn(client: &mut Client, geometry: GeometryId, material: MaterialId, at: Vec3, scale: Vec3) {
    let mut desc = InstanceDesc::new(
        geometry,
        WorldPos(DVec3::new(
            f64::from(at.x),
            f64::from(at.y),
            f64::from(at.z),
        )),
    );
    desc.rotation = Quat::IDENTITY;
    desc.scale = scale;
    desc.material = material;
    client.renderer.scene_mut().spawn(desc).unwrap();
}

/// A checkerboard of 4 by 4 cells, alternately opaque white and fully transparent.
fn checker_alpha() -> (u32, Vec<u8>) {
    let size = 64u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let on = (x / 16 + y / 16) % 2 == 0;
            rgba.extend_from_slice(&[255, 255, 255, if on { 255 } else { 0 }]);
        }
    }
    (size, rgba)
}

/// Draws `frames` settled frames from `camera` and returns the last one's pixels.
fn settle(client: &mut Client, camera: &Camera, frames: usize) -> Vec<u8> {
    client.features.wait_for_materials();
    for _ in 0..frames {
        client.time += 1.0 / 60.0;
        client.render(camera, None).unwrap();
    }
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), (W, H));
    // `EUC_LOOK_DUMP=dir` saves each settled image, for looking at what a test checks.
    if let Some(dir) = std::env::var_os("EUC_LOOK_DUMP") {
        let n = DUMPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::path::Path::new(&dir).join(format!("look-{n}.png"));
        client.render(camera, Some(&path)).unwrap();
    }
    rgba
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [f32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]].map(f32::from)
}

fn red(p: [f32; 3]) -> bool {
    p[0] > 40.0 && p[0] > 2.0 * p[1] && p[0] > 2.0 * p[2]
}

fn luma(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// A red masked card one metre over a grey ground, lit by a sun almost straight overhead.
fn masked_scene(double_sided: bool) -> Client {
    let mut client = client();
    let (size, rgba) = checker_alpha();
    {
        let world = client.features.world().unwrap().clone();
        let mut runtime = world.materials.lock().unwrap();
        runtime
            .upload_texture("look.checker", size, size, &rgba, true)
            .unwrap();
    }
    let ground = material(
        &mut client,
        &PbrMaterialData {
            name: "look.ground".into(),
            base_color: [0.5, 0.5, 0.5, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            ..PbrMaterialData::default()
        },
    );
    let card = material(
        &mut client,
        &PbrMaterialData {
            name: "look.card".into(),
            base_color: [0.8, 0.05, 0.05, 1.0],
            base_color_texture: Some("look.checker".into()),
            metallic: 0.0,
            roughness: 0.8,
            alpha_mode: PbrAlphaMode::Mask(0.5),
            double_sided,
            ..PbrMaterialData::default()
        },
    );
    let cube = geometry(&mut client, &MeshData::cube(0.5));
    let plane = geometry(&mut client, &MeshData::plane(1.0, 1.0));
    spawn(
        &mut client,
        cube,
        ground,
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(200.0, 1.0, 200.0),
    );
    spawn(
        &mut client,
        plane,
        card,
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::ONE,
    );
    let world = client.features.world().unwrap();
    let down = Vec3::new(0.02, -1.0, 0.01).normalize_or_zero();
    world
        .lighting
        .set_light(1, LightDesc::directional(down, 80_000.0));
    client
}

/// A masked card shows the ground through its cut-out cells, and its shadow has the same
/// holes: the ground seen through a hole is as bright as the open ground beside the card.
#[test]
fn masked_cards_cut_holes_in_themselves_and_their_shadows() {
    let mut client = masked_scene(false);
    // Straight down from 3.5 m: the card fills the middle of the image.
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 3.5, 0.001)),
        WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        50f32.to_radians(),
    );
    let rgba = settle(&mut client, &camera, 12);
    // The card spans about the middle 60% of the image; sample its inner 40% on a grid.
    let (mut card, mut hole, mut hole_luma) = (0, 0, 0.0);
    for y in (W * 3 / 10..W * 7 / 10).step_by(2) {
        for x in (W * 3 / 10..W * 7 / 10).step_by(2) {
            let p = pixel(&rgba, x, y);
            if red(p) {
                card += 1;
            } else if (p[0] - p[1]).abs() < 12.0 && (p[1] - p[2]).abs() < 12.0 {
                hole += 1;
                hole_luma += luma(p);
            }
        }
    }
    let total = ((W * 4 / 10) / 2).pow(2);
    assert!(
        card > total / 4 && hole > total / 4,
        "card {card}, hole {hole} of {total}: a checkerboard is about half and half"
    );
    let hole_luma = hole_luma / hole as f32;
    // Open ground in the corners, well outside the card and its shadow.
    let open = [(4, 4), (W - 5, 4), (4, H - 5), (W - 5, H - 5)]
        .map(|(x, y)| luma(pixel(&rgba, x, y)))
        .iter()
        .sum::<f32>()
        / 4.0;
    assert!(open > 30.0, "the open ground is lit: {open}");
    assert!(
        hole_luma > open * 0.6,
        "the ground through the holes is sunlit ({hole_luma}) like the open ground ({open}), \
         so the shadow is cut too"
    );
}

/// From below, a one-sided card shows only the sky through it; a double-sided one draws its
/// back face.
#[test]
fn double_sided_masked_cards_draw_their_back_faces() {
    let below = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 0.2, 0.001)),
        WorldPos(DVec3::new(0.0, 1.0, 0.0)),
        80f32.to_radians(),
    );
    let count = |double_sided: bool| {
        let mut client = masked_scene(double_sided);
        let rgba = settle(&mut client, &below, 8);
        let mut n = 0;
        for y in (H / 4..H * 3 / 4).step_by(2) {
            for x in (W / 4..W * 3 / 4).step_by(2) {
                let p = pixel(&rgba, x, y);
                // The back face is lit by the sky and ground bounce only: dark, but red.
                n += u32::from(p[0] > p[1] * 1.5 && p[0] > p[2] * 1.5 && p[0] > 8.0);
            }
        }
        n
    };
    let (one, two) = (count(false), count(true));
    assert!(
        two > 100 && one < two / 10,
        "red pixels from below: one-sided {one}, double-sided {two}"
    );
}

/// An offscreen client draws its world at full resolution whatever `r.post.scale` and dynamic
/// resolution say, unless the game or `--shot-scale` asks for another scale.
#[test]
fn offscreen_shots_draw_at_full_resolution() {
    let mut client = client();
    let post = client.features.world().unwrap().post.clone();
    post.update(|stack| {
        stack.upscale.scale = 0.5;
        stack.drs.enabled = true;
    });
    let camera = Camera::looking_at(WorldPos(DVec3::new(0.0, 2.0, 6.0)), WorldPos::ORIGIN, 1.0);
    client.render(&camera, None).unwrap();
    assert_eq!(post.render_scale(), 1.0);
    // `--shot-scale 0.5` draws as a slow GPU's player would see it.
    let mut desc = ClientDesc::new("Look", "look");
    desc.width = W;
    desc.height = H;
    let (args, _) =
        euc_client::ClientArgs::take(["--shot-scale".to_string(), "0.5".into()]).unwrap();
    args.apply(&mut desc);
    let client = Client::headless(desc).unwrap();
    assert_eq!(client.features.world().unwrap().post.render_scale(), 0.5);
    // `None` keeps the settings.
    let mut desc = ClientDesc::new("Look", "look");
    desc.shot_scale = None;
    let client = Client::headless(desc).unwrap();
    let post = client.features.world().unwrap().post.clone();
    post.update(|stack| stack.upscale.scale = 0.75);
    assert_eq!(post.render_scale(), 0.75);
}

/// A blended (translucent) card draws: the ground shows through it, tinted toward its colour.
#[test]
fn translucent_cards_blend_over_the_ground() {
    let mut client = client();
    let ground = material(
        &mut client,
        &PbrMaterialData {
            name: "look.ground".into(),
            base_color: [0.5, 0.5, 0.5, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            ..PbrMaterialData::default()
        },
    );
    let glass = material(
        &mut client,
        &PbrMaterialData {
            name: "look.glass".into(),
            base_color: [0.9, 0.05, 0.05, 0.5],
            metallic: 0.0,
            roughness: 0.5,
            alpha_mode: PbrAlphaMode::Blend,
            ..PbrMaterialData::default()
        },
    );
    let cube = geometry(&mut client, &MeshData::cube(0.5));
    let plane = geometry(&mut client, &MeshData::plane(1.0, 1.0));
    spawn(
        &mut client,
        cube,
        ground,
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(200.0, 1.0, 200.0),
    );
    spawn(
        &mut client,
        plane,
        glass,
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::ONE,
    );
    let down = Vec3::new(0.3, -1.0, 0.2).normalize_or_zero();
    client
        .features
        .world()
        .unwrap()
        .lighting
        .set_light(1, LightDesc::directional(down, 80_000.0));
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 3.5, 0.001)),
        WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        50f32.to_radians(),
    );
    let rgba = settle(&mut client, &camera, 12);
    let centre = pixel(&rgba, W / 2, H / 2);
    let open = pixel(&rgba, 4, 4);
    // Redder than the grey ground, but not the opaque card's saturated red.
    assert!(
        centre[0] > centre[1] * 1.3 && centre[0] > centre[2] * 1.3,
        "the card tints: {centre:?}"
    );
    assert!(
        centre[1] > 0.15 * open[1],
        "the ground shows through: {centre:?} vs open {open:?}"
    );
}
