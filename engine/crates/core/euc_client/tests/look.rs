//! The look features a game's art relies on, drawn by the client's standard world features on a
//! headless GPU device: alpha-cut (masked) materials and their shadows, double-sided cards,
//! blended cards and full-resolution offscreen shots.

#![cfg(feature = "world")]

use euc_client::{Camera, Client, ClientDesc};
use euc_lighting::LightDesc;
use euc_materials::{
    Material, MaterialDomain, MaterialGraph, MaterialInstance, NodeOp, PbrAlphaMode,
    PbrMaterialData, ShadingModelId, TextureOptions,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    decode_model_word, GeometryId, InstanceDesc, MaterialId, MeshData, GBUFFER_EMISSIVE,
    GBUFFER_NORMAL,
};

static DUMPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const W: u32 = 128;
const H: u32 = 128;

fn client() -> Client {
    let mut desc = ClientDesc::new("Look", "look");
    desc.width = W;
    desc.height = H;
    Client::headless_for_test(desc).unwrap()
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

/// Compares a settled image with `tests/goldens/{name}.png` by FLIP on a software driver, with
/// a mean of at most `bound` ([`GOLDEN_FLIP`], unless a test measured its own);
/// `EUC_LOOK_BLESS=1` rewrites the golden after a deliberate change to the look, from a run
/// held to [`GOLDEN_FLIP`] only: a run with a bound of its own is compared, never blessed.
fn against_golden(client: &Client, name: &str, rgba: &[u8], bound: f32) {
    use euc_verify::image::{flip, Image, DEFAULT_PPD};
    if !client.renderer.device().info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let image = Image::new(W, H, rgba.to_vec()).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"));
    if std::env::var_os("EUC_LOOK_BLESS").is_some() && bound == GOLDEN_FLIP {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with EUC_LOOK_BLESS=1", path.display()));
    let result = flip(&golden, &image, DEFAULT_PPD, &[]).expect("flip");
    // The margin, so a near miss shows in the log before it fails.
    eprintln!(
        "{name}: FLIP mean {} of {bound} allowed ({:.0}% of the bound), p99 {}, max {}",
        result.mean,
        result.mean / bound * 100.0,
        result.p99,
        result.max
    );
    assert!(
        result.mean <= bound,
        "{name}: FLIP mean {} against the golden, {bound} allowed (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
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

/// The largest variance of any pixel's channel over `frames` (RGBA8 images), in codes squared.
fn most_variance(frames: &[Vec<u8>]) -> f32 {
    let n = frames.len() as f32;
    (0..frames[0].len())
        .filter(|i| i % 4 != 3)
        .map(|i| {
            let mean = frames.iter().map(|f| f32::from(f[i])).sum::<f32>() / n;
            frames
                .iter()
                .map(|f| (f32::from(f[i]) - mean).powi(2))
                .sum::<f32>()
                / n
        })
        .fold(0.0, f32::max)
}

// POST-24: the most any pixel of the masked card's image varies over frames 8 to 11, in sRGB
// codes squared, all on the edges of the card and its shadow. Measured on lavapipe with the
// compact and the Rgba16Float history: before, 1745 and 1866 (p99 44 and 20; a dropped history
// and the steep clip onto a box thin in chroma); after, 153 and 153 (p99 8.3 and 8.2), what is
// left being the jitter's own sawtooth on a history of at most 16 frames. The bound is the
// measurement plus about 30%, for a person to approve.
const MASKED_EDGE_VARIANCE: f32 = 200.0;

/// A masked card shows the ground through its cut-out cells, and its shadow has the same
/// holes: the ground seen through a hole is as bright as the open ground beside the card. Its
/// edges settle, and the image matches the golden, with either TAA colour history (POST-24).
#[test]
fn masked_cards_cut_holes_in_themselves_and_their_shadows() {
    for full_history in [false, true] {
        masked_card_with_history(full_history);
    }
}

fn masked_card_with_history(full_history: bool) {
    let mut client = masked_scene(false);
    client
        .features
        .world()
        .unwrap()
        .post
        .force_full_taa_history(full_history);
    // Straight down from 3.5 m: the card fills the middle of the image.
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 3.5, 0.001)),
        WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        50f32.to_radians(),
    );
    client.features.wait_for_materials();
    let mut last = Vec::new();
    for _ in 0..8 {
        client.time += 1.0 / 60.0;
        client.render(&camera, None).unwrap();
    }
    for _ in 8..12 {
        client.time += 1.0 / 60.0;
        client.render(&camera, None).unwrap();
        last.push(client.capture().unwrap().2);
    }
    let variance = most_variance(&last);
    eprintln!(
        "masked_card: full history {full_history}, edge variance over frames 8 to 11 {variance}"
    );
    assert!(
        variance <= MASKED_EDGE_VARIANCE,
        "full history {full_history}: a pixel varies by {variance} codes squared over frames 8 to 11"
    );
    let rgba = last.pop().unwrap();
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
    // One golden, from the compact history players get (POST-26). The Rgba16Float history
    // differs from it by rounding noise (6 and 5 mantissa bits in the compact one; any lag
    // under 0.1 code), so it is held to its own measured bound. The bound follows the format
    // the run used, so a forced full history that fell back to the compact one fails here.
    let full_used = full_history_used(&client);
    if full_history {
        assert!(full_used, "the forced Rgba16Float history was not used");
    } else {
        assert!(
            !full_used,
            "this driver cannot draw to Rg11b10Ufloat, so the compact history the golden \
             holds was not used"
        );
    }
    let bound = if full_used {
        MASKED_CARD_FULL_HISTORY_FLIP
    } else {
        GOLDEN_FLIP
    };
    against_golden(&client, "masked_card", &rgba, bound);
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

/// The verification spec's default bound on a golden's FLIP mean.
const GOLDEN_FLIP: f32 = 0.01;

/// True when the last frame's TAA colour history was Rgba16Float, false when it was the compact
/// Rg11b10Ufloat one, by the bytes of the `post.taa` pair; any other size fails.
fn full_history_used(client: &Client) -> bool {
    let bytes = client.renderer.pool().history_bytes()[euc_post::TAA_HISTORY];
    let pair = |format| {
        euc_post::taa_history_bytes([W, H], false, format)[0]
            .1
            .unwrap()
    };
    let (compact, full) = (
        pair(euc_post::TAA_COMPACT_FORMAT),
        pair(euc_rhi::Format::Rgba16Float),
    );
    assert!(
        bytes == compact || bytes == full,
        "post.taa holds {bytes} bytes: neither the compact ({compact}) nor the full ({full}) pair"
    );
    bytes == full
}

// Measured on lavapipe, 2026-12-23 (ENV-31, which re-blessed the golden; 0.0142 at POST-26): the
// Rgba16Float run's FLIP mean against `masked_card.png`, the compact history's golden, is 0.0148
// (p99 0.045, max 0.048; re-measured 2026-12-29 at ENV-46, which re-blessed the golden again), and the
// compact run's is 0. The gap is rounding noise of the compact history (6 and 5 mantissa bits); any
// lag is under 0.1 code. The bound is POST-26's measurement times 1.3, rounded up at two
// significant figures (reviews/post26-golden-ruling.md C2); re-measure it when either history
// path moves (C9).
const MASKED_CARD_FULL_HISTORY_FLIP: f32 = 0.019;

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
    let client = Client::headless_for_test(desc).unwrap();
    assert_eq!(client.features.world().unwrap().post.render_scale(), 0.5);
    // `None` keeps the settings.
    let mut desc = ClientDesc::new("Look", "look");
    desc.shot_scale = None;
    let client = Client::headless_for_test(desc).unwrap();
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

/// Mean absolute difference between horizontally neighbouring pixels' luma over `rows`: high
/// where a texture shimmers into moiré, low where it has filtered to a smooth tone.
fn roughness(rgba: &[u8], rows: std::ops::Range<u32>) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0);
    for y in rows {
        for x in 1..W {
            sum += (luma(pixel(rgba, x, y)) - luma(pixel(rgba, x - 1, y))).abs();
            n += 1.0;
        }
    }
    sum / n
}

/// A ground of one-texel black and white checks tiled to the horizon: with mips (the default)
/// the far ground filters to grey; with `TextureOptions::no_mips` it is noise.
#[test]
fn mipmapped_textures_stay_smooth_into_the_distance() {
    let far = |options: TextureOptions| {
        let mut client = client();
        let size = 64u32;
        let mut rgba = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        {
            let world = client.features.world().unwrap().clone();
            let mut runtime = world.materials.lock().unwrap();
            runtime
                .upload_texture_with("look.fine", size, size, &rgba, true, options)
                .unwrap();
        }
        let ground = material(
            &mut client,
            &PbrMaterialData {
                name: "look.fine".into(),
                base_color_texture: Some("look.fine".into()),
                metallic: 0.0,
                roughness: 0.9,
                ..PbrMaterialData::default()
            },
        );
        // 400 m of ground with the texture repeated every 2 m.
        let mut mesh = MeshData::plane(200.0, 200.0);
        for uv in &mut mesh.uvs {
            *uv = uv.map(|v| v * 200.0);
        }
        let plane = geometry(&mut client, &mesh);
        spawn(&mut client, plane, ground, Vec3::ZERO, Vec3::ONE);
        let world = client.features.world().unwrap();
        let sun = Vec3::new(0.3, -0.8, 0.2).normalize_or_zero();
        world
            .lighting
            .set_light(1, LightDesc::directional(sun, 80_000.0));
        let camera = Camera::looking_at(
            WorldPos(DVec3::new(0.0, 1.7, 0.0)),
            WorldPos(DVec3::new(0.0, 0.0, -40.0)),
            60f32.to_radians(),
        );
        let rgba = settle(&mut client, &camera, 8);
        // The ground from about 20 m out to the horizon.
        roughness(&rgba, H / 2 + 2..H / 2 + 14)
    };
    let (mipped, raw) = (
        far(TextureOptions::default()),
        far(TextureOptions::no_mips()),
    );
    assert!(
        mipped < raw * 0.5,
        "far ground roughness: mipped {mipped}, without mips {raw}"
    );
}

/// A box on the ground, its visible face away from the sun: with an AO bake against the ground
/// its foot is darker than its top, and its vertex colour tints it.
#[test]
fn baked_vertex_occlusion_darkens_contact_edges_and_colours_tint() {
    use euc_renderer::bake::{ambient_occlusion, AoBakeOptions};
    let shade = |bake: bool| {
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
        let white = material(
            &mut client,
            &PbrMaterialData {
                name: "look.box".into(),
                base_color: [0.9, 0.9, 0.9, 1.0],
                metallic: 0.0,
                roughness: 0.9,
                ..PbrMaterialData::default()
            },
        );
        let mut cube = MeshData::cube(0.5);
        if bake {
            let options = AoBakeOptions {
                max_distance: 2.0,
                ..AoBakeOptions::default().with_ground(-0.501, 20.0)
            };
            let ao = ambient_occlusion(&cube, &options).unwrap();
            cube.colors = vec![[1.0, 0.6, 0.6, 1.0]; cube.positions.len()];
            cube.set_occlusion(&ao);
        }
        let box_geometry = geometry(&mut client, &cube);
        let plane = geometry(&mut client, &MeshData::plane(50.0, 50.0));
        spawn(&mut client, plane, ground, Vec3::ZERO, Vec3::ONE);
        spawn(
            &mut client,
            box_geometry,
            white,
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::ONE,
        );
        // The sun behind the box, so the face the camera sees is lit by the sky alone.
        let sun = Vec3::new(0.0, -0.6, 0.8).normalize_or_zero();
        let world = client.features.world().unwrap();
        world
            .lighting
            .set_light(1, LightDesc::directional(sun, 80_000.0));
        let camera = Camera::looking_at(
            WorldPos(DVec3::new(0.0, 0.5, 2.2)),
            WorldPos(DVec3::new(0.0, 0.5, 0.0)),
            60f32.to_radians(),
        );
        let rgba = settle(&mut client, &camera, 8);
        // The face spans about the middle of the image: compare its top and foot bands.
        let band = |rows: std::ops::Range<u32>| {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for y in rows {
                for x in W * 2 / 5..W * 3 / 5 {
                    let p = pixel(&rgba, x, y);
                    for c in 0..3 {
                        sum[c] += p[c];
                    }
                    n += 1.0;
                }
            }
            sum.map(|v| v / n)
        };
        (band(H * 3 / 10..H * 4 / 10), band(H * 6 / 10..H * 7 / 10))
    };
    let (plain_top, plain_foot) = shade(false);
    let (baked_top, baked_foot) = shade(true);
    let ratio = |top: [f32; 3], foot: [f32; 3]| luma(foot) / luma(top).max(1.0);
    assert!(
        ratio(baked_top, baked_foot) < ratio(plain_top, plain_foot) * 0.85,
        "foot over top: plain {plain_top:?} {plain_foot:?}, baked {baked_top:?} {baked_foot:?}"
    );
    // The vertex colour tints the face red.
    assert!(
        baked_top[0] > baked_top[1] * 1.2 && plain_top[0] < plain_top[1] * 1.1,
        "plain {plain_top:?} baked {baked_top:?}"
    );
}

/// A material graph that names the cloth model (CHAR-44) draws as cloth in a game's client: its
/// metallic output is the sheen's amount, and the parameter is 0.
#[test]
fn a_material_graph_draws_as_cloth() {
    let mut client = client();
    let world = client.features.world().unwrap().clone();
    world
        .lighting
        .request_capture(&[GBUFFER_NORMAL, GBUFFER_EMISSIVE]);
    let mut graph = MaterialGraph::new(MaterialDomain::Surface);
    graph.shading_model = ShadingModelId(euc_char_render::CLOTH_MODEL_ID);
    let amount = graph.add(NodeOp::Constant { value: vec![0.6] });
    graph.connect_output(amount, "out", "metallic");
    let felt = {
        let mut runtime = world.materials.lock().unwrap();
        runtime.add_material(Material::new("felt", graph)).unwrap();
        runtime
            .add_instance(
                client.renderer.scene_mut(),
                MaterialInstance::new("felt.grey", "felt"),
            )
            .unwrap()
    };
    let cube = geometry(&mut client, &MeshData::cube(0.5));
    spawn(
        &mut client,
        cube,
        felt,
        Vec3::ZERO,
        Vec3::new(1.0, 1.0, 1.0),
    );
    let camera = Camera::looking_at(WorldPos(DVec3::new(0.3, 0.4, 2.0)), WorldPos::ORIGIN, 1.0);
    settle(&mut client, &camera, 2);
    let device = client.renderer.device();
    let centre = (H / 2 * W + W / 2) as usize;
    let read = |name: &str| {
        let image = world
            .lighting
            .read_capture(device, euc_client::OFFSCREEN_VIEW, name);
        image.expect(name).to_f32().unwrap()[centre]
    };
    assert_eq!(
        decode_model_word(read(GBUFFER_EMISSIVE)[3]),
        (euc_char_render::CLOTH_MODEL_ID, 0)
    );
    let slot = read(GBUFFER_NORMAL)[3];
    assert!((slot - 0.6).abs() < 1e-3, "slot {slot}");
}
