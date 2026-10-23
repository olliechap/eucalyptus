//! GPU tests of the post feature on whatever adapter is present (lavapipe in CI). Each test
//! renders offscreen, reads results back and checks values; it returns early without an
//! adapter. Most tests feed a known HDR image into `scene.hdr` with a copy, so post sees exactly
//! that; the TAA tests draw real boxes so depth and motion are real.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, Vec3, WorldPos};
use euc_post::color::{grade_color, srgb_decode, srgb_encode};
use euc_post::exposure::{ev100_from_luminance, exposure_from_ev100};
use euc_post::{
    cas_sharpen, cas_sharpen_hdr, AccessSettings, ColorGrade, ColorVision, CubeLut, ExposureMode,
    PostDebug, PostFeature, PostHandle, PostProfile, PostStack, Stage, Tonemapper,
};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, GeometryId, InsertionPoint, InstanceDesc, InstanceId, MaterialParams,
    MeshData, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer,
    RendererDesc, TextureWrite, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

const SIZE: u32 = 64;

type Image = Arc<Mutex<Option<Vec<[f32; 4]>>>>;

/// Copies a CPU image into `scene.hdr` after lighting, so post reads exactly it.
struct HdrSource {
    image: Image,
    texture: Option<Texture>,
}

impl RenderFeature for HdrSource {
    fn name(&self) -> &'static str {
        "test.hdr_source"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.hdr_source",
            SIZE,
            SIZE,
            Format::Rgba16Float,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let pending = self.image.lock().ok().and_then(|mut i| i.take());
        if let (Some(texels), Some(texture)) = (pending, self.texture) {
            let bytes: Vec<u8> = texels
                .iter()
                .flat_map(|t| t.iter().flat_map(|v| euc_rhi::f32_to_f16(*v).to_le_bytes()))
                .collect();
            ctx.device
                .write_texture(texture, &TextureRegion::full(SIZE, SIZE), &bytes, None)?;
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(source) = self.texture else { return };
        graph.add_pass(
            "test.hdr_source",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let target = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = target.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(source, &region, dst, &region);
                    }
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    post: PostHandle,
    image: Image,
    cube: GeometryId,
    time: f32,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn view() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, SIZE, SIZE).looking_at(at(0.0, 0.0, -1.0))
}

impl Rig {
    /// A renderer with post; with `source`, `scene.hdr` is replaced by [`Rig::show`]'s image.
    fn new(source: bool, stack: PostStack) -> Option<Self> {
        let device = Device::headless().ok()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let image: Image = Arc::default();
        if source {
            r.add_feature(Box::new(HdrSource {
                image: image.clone(),
                texture: None,
            }))
            .expect("source");
        }
        let feature = PostFeature::new();
        let post = feature.handle();
        post.set_stack(stack);
        r.add_feature(Box::new(feature)).expect("post");
        post.request_capture(&[
            Stage::PreUpscale,
            Stage::PostUpscale,
            Stage::PreGrade,
            Stage::Final,
        ]);
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        Some(Self {
            r,
            post,
            image,
            cube,
            time: 0.0,
        })
    }

    fn show(&self, f: impl Fn(u32, u32) -> [f32; 3]) {
        let texels = (0..SIZE * SIZE)
            .map(|i| {
                let c = f(i % SIZE, i / SIZE);
                [c[0], c[1], c[2], 1.0]
            })
            .collect();
        *self.image.lock().unwrap() = Some(texels);
    }

    fn add_box(&mut self, center: Vec3, size: Vec3, color: f32) -> InstanceId {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [color, color, color, 1.0],
            roughness: 1.0,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance")
    }

    fn render(&mut self, frames: u32, dt: f32) {
        let v = view();
        for _ in 0..frames {
            self.time += dt;
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&v),
                    time: self.time,
                })
                .expect("frame");
        }
    }

    fn read(&self, stage: Stage) -> Vec<[f32; 4]> {
        self.post
            .read_capture(self.r.device(), ViewId(0), stage)
            .expect("capture")
            .to_f32()
            .expect("texels")
    }
}

fn px(image: &[[f32; 4]], x: u32, y: u32) -> [f32; 4] {
    image[(y * SIZE + x) as usize]
}

fn quiet() -> PostStack {
    let mut stack = PostStack::default();
    stack.taa.enabled = false;
    stack.bloom.enabled = false;
    stack
}

fn manual(ev100: f32) -> PostStack {
    let mut stack = quiet();
    stack.exposure.mode = ExposureMode::Manual { ev100 };
    stack
}

#[test]
fn exposure_adapts_toward_the_metered_target() {
    let Some(mut rig) = Rig::new(true, quiet()) else {
        return;
    };
    let device_ev = |rig: &Rig| {
        rig.post
            .exposure(rig.r.device(), ViewId(0))
            .expect("exposure")
    };
    // A dim room: the first frame snaps to it.
    rig.show(|_, _| [10.0; 3]);
    rig.render(2, 0.1);
    let dim = device_ev(&rig);
    let dim_target = ev100_from_luminance(10.0);
    assert!(
        (dim.ev100 - dim_target).abs() < 0.1,
        "{dim:?} vs {dim_target}"
    );
    // Step outside: one 0.1 s frame moves 1 - e^(-0.3) of the way at 3 stops per second.
    rig.show(|_, _| [1000.0; 3]);
    rig.render(1, 0.1);
    let step = device_ev(&rig);
    let target = ev100_from_luminance(1000.0);
    let expected = dim.ev100 + (step.target_ev100 - dim.ev100) * (1.0 - (-0.3f32).exp());
    assert!((step.target_ev100 - target).abs() < 0.1, "{step:?}");
    assert!(
        (step.ev100 - expected).abs() < 0.05,
        "{step:?} expected {expected}"
    );
    // Converged after four seconds: middle grey out.
    rig.render(40, 0.1);
    let bright = device_ev(&rig);
    assert!(
        (bright.ev100 - bright.target_ev100).abs() < 0.01,
        "{bright:?}"
    );
    assert!(
        (bright.exposure - exposure_from_ev100(bright.ev100, 0.0)).abs() / bright.exposure < 1e-3
    );
    let final_px = px(&rig.read(Stage::Final), 10, 10);
    let want = srgb_encode(grade_color(&ColorGrade::default(), [bright.exposure * 1000.0; 3])[1]);
    assert!((final_px[1] - want).abs() < 0.02, "{final_px:?} vs {want}");
    // Going back into the dark is slower (one stop per second).
    rig.show(|_, _| [10.0; 3]);
    rig.render(1, 0.1);
    let back = device_ev(&rig);
    let moved_down = bright.ev100 - back.ev100;
    let moved_up = step.ev100 - dim.ev100;
    assert!(
        moved_down > 0.0 && moved_down < moved_up * 0.5,
        "{moved_down} {moved_up}"
    );
    // Compensation through the setting: +1 stop doubles exposure.
    let applied = rig.r.apply_settings(&|key| {
        (key == "r.post.exposure_compensation").then_some(SettingValue::Float(1.0))
    });
    assert!(
        applied.iter().any(|k| k == "r.post.exposure_compensation"),
        "{applied:?}"
    );
    rig.render(1, 0.1);
    let comp = device_ev(&rig);
    let ratio = comp.exposure / exposure_from_ev100(comp.ev100, 0.0);
    assert!((ratio - 2.0).abs() < 1e-3, "{ratio}");
}

#[test]
fn grading_lut_and_tonemapper_change_colours_as_the_cpu_grade_says() {
    // EV100 3 meters 1 nit, so exposure is 0.18 and the image below exposes to 0.36/0.18/0.045.
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    let color = [2.0, 1.0, 0.25];
    rig.show(|_, _| color);
    rig.render(2, 1.0 / 60.0);
    let exposure = rig
        .post
        .exposure(rig.r.device(), ViewId(0))
        .unwrap()
        .exposure;
    assert!((exposure - 0.18).abs() < 1e-4, "{exposure}");
    let exposed = color.map(|c| c * exposure);
    let check = |rig: &Rig, grade: &ColorGrade| {
        let got = px(&rig.read(Stage::Final), 20, 20);
        let want = grade_color(grade, exposed).map(srgb_encode);
        for i in 0..3 {
            assert!(
                (got[i] - want[i]).abs() < 0.02,
                "{grade:?}: {got:?} vs {want:?}"
            );
        }
        [got[0], got[1], got[2]]
    };
    let plain = check(&rig, &ColorGrade::default());
    // Post's tonemap replaces the renderer's: its write to the output culls the simple one.
    let v = view();
    let report = rig
        .r
        .render(&FrameInput {
            views: std::slice::from_ref(&v),
            time: 1.0,
        })
        .expect("frame");
    assert!(
        report
            .culled
            .iter()
            .any(|p| p.ends_with("renderer.tonemap")),
        "{report:?}"
    );
    assert!(report.passes.iter().any(|p| p.ends_with("post.tonemap")));
    assert!(plain[0] > plain[1] && plain[1] > plain[2]);

    // An authored LUT that swaps red and blue.
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                text.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    let lut = Arc::new(CubeLut::parse(&text).unwrap());
    let swapped = ColorGrade {
        lut: Some(lut),
        ..ColorGrade::default()
    };
    rig.post.update(|s| s.grade = swapped.clone());
    rig.render(1, 1.0 / 60.0);
    let got = check(&rig, &swapped);
    assert!((got[0] - plain[2]).abs() < 0.02 && (got[2] - plain[0]).abs() < 0.02);

    // Warmer white balance and lift/gamma/gain.
    let warm = ColorGrade {
        white_balance_k: 4000.0,
        gain: [1.0, 1.0, 1.0, 0.8],
        lift: [0.0, 0.0, 0.0, 0.02],
        ..ColorGrade::default()
    };
    rig.post.update(|s| s.grade = warm.clone());
    rig.render(1, 1.0 / 60.0);
    check(&rig, &warm);

    // The tonemapper setting picks ACES.
    rig.post.update(|s| s.grade = ColorGrade::default());
    rig.r.apply_settings(&|key| {
        (key == "r.post.tonemapper").then(|| SettingValue::Text("aces".into()))
    });
    assert_eq!(rig.post.stack().grade.tonemapper, Tonemapper::AcesFitted);
    rig.render(1, 1.0 / 60.0);
    check(
        &rig,
        &ColorGrade {
            tonemapper: Tonemapper::AcesFitted,
            ..ColorGrade::default()
        },
    );
    assert!(rig.post.stats().lut_bakes >= 4);
}

#[test]
fn bloom_spreads_a_bright_pixel() {
    let mut stack = manual(3.0);
    stack.bloom.enabled = true;
    stack.bloom.intensity = 0.2;
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    let (cx, cy) = (32, 32);
    rig.show(|x, y| {
        if (x, y) == (cx, cy) {
            [500.0; 3]
        } else {
            [0.0; 3]
        }
    });
    rig.render(1, 1.0 / 60.0);
    assert!(rig.post.stats().bloom_levels >= 2);
    let image = rig.read(Stage::PreGrade);
    let near = px(&image, cx + 3, cy)[1];
    let far = px(&image, cx + 12, cy)[1];
    assert!(
        near > 0.0 && far >= 0.0 && near > far,
        "near {near} far {far}"
    );
    assert!(px(&image, cx, cy)[1] < 500.0 && px(&image, cx, cy)[1] > 300.0);
    // Threshold 0 blends toward the blur, so energy stays about the same.
    let total: f32 = image.iter().map(|c| c[1]).sum();
    assert!((total - 500.0).abs() < 100.0, "total {total}");
    // Without bloom the neighbour stays black.
    rig.post.update(|s| s.bloom.enabled = false);
    rig.render(1, 1.0 / 60.0);
    let off = rig.read(Stage::PreGrade);
    assert_eq!(px(&off, cx + 3, cy)[1], 0.0);
}

/// A wall 10 m away and, optionally, a nearer box over the centre; returns the rig and the box.
fn taa_rig(stack: PostStack) -> Option<(Rig, f32)> {
    let mut rig = Rig::new(false, stack)?;
    let v = view();
    // The wall's left edge lands at pixel x = 32.3: pixel 32 is 70% covered.
    let p = v.projection_matrix();
    let d = 10.0;
    let ndc_x = 32.3 / SIZE as f32 * 2.0 - 1.0;
    let edge = ndc_x * d / p.at(0, 0);
    rig.add_box(
        Vec3::new(edge + 20.0, 0.0, -d - 0.5),
        Vec3::new(40.0, 40.0, 1.0),
        0.8,
    );
    Some((rig, 0.7))
}

#[test]
fn taa_converges_a_jittered_edge_to_its_coverage() {
    // Without TAA the edge pixel is all wall or all background.
    let Some((mut rig, coverage)) = taa_rig(quiet()) else {
        return;
    };
    rig.render(1, 1.0 / 60.0);
    let hdr = rig.read(Stage::PreUpscale);
    let (wall, sky) = (px(&hdr, 48, 32)[1], px(&hdr, 10, 32)[1]);
    assert!((wall - sky).abs() > 1e-3, "wall {wall} sky {sky}");
    let edge = px(&hdr, 32, 32)[1];
    assert!(
        (edge - wall).abs() < 1e-3 * wall.abs().max(1.0) || (edge - sky).abs() < 1e-3,
        "{edge}"
    );
    // Exposed well under white so anti-flicker weighting stays out of the way.
    let mut stack = manual(ev100_from_luminance(wall.max(sky) * 4.0));
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    rig.render(32, 1.0 / 60.0);
    let taa = rig.read(Stage::PostUpscale);
    let edge = px(&taa, 32, 32)[1];
    let share = (edge - sky) / (wall - sky);
    assert!((share - coverage).abs() < 0.13, "share {share}");
    // Flat areas stay put and keep a full history.
    assert!((px(&taa, 48, 32)[1] - wall).abs() < 0.01 * wall.abs().max(1e-3));
    assert_eq!(px(&taa, 48, 32)[3], 16.0);
}

#[test]
fn taa_drops_history_where_a_surface_is_uncovered() {
    let mut stack = manual(10.0);
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    let blocker = rig.add_box(Vec3::new(1.1, 0.0, -5.0), Vec3::new(2.0, 2.0, 2.0), 0.1);
    rig.render(20, 1.0 / 60.0);
    let before = rig.read(Stage::PostUpscale);
    // The box covers the wall at pixel (48, 32).
    let covered = px(&before, 48, 32);
    assert_eq!(covered[3], 16.0, "{covered:?}");
    rig.r.scene_mut().despawn(blocker);
    rig.render(1, 1.0 / 60.0);
    let after = rig.read(Stage::PostUpscale);
    let hdr = rig.read(Stage::PreUpscale);
    let revealed = px(&after, 48, 32);
    assert_eq!(
        revealed[3], 1.0,
        "history kept where the wall was hidden: {revealed:?}"
    );
    assert!(
        (revealed[1] - px(&hdr, 48, 32)[1]).abs() < 1e-3,
        "{revealed:?}"
    );
    // The wall that stayed visible keeps its history.
    assert_eq!(px(&after, 60, 5)[3], 16.0);
    // A camera cut resets everything.
    rig.post.reset_history();
    rig.render(1, 1.0 / 60.0);
    assert_eq!(px(&rig.read(Stage::PostUpscale), 60, 5)[3], 1.0);
    assert!(rig.post.stats().history_resets >= 1);
    rig.post.update(|s| s.debug = PostDebug::History);
    rig.render(1, 1.0 / 60.0);
}

#[test]
fn pass_timings_are_reported_where_supported() {
    let mut stack = PostStack::default();
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    rig.render(3, 1.0 / 60.0);
    let timings = rig.post.pass_timings(rig.r.device());
    for (name, ms) in &timings {
        eprintln!("post pass {name}: {ms:.3} ms");
    }
    // Where the adapter writes timestamps inside encoders, the tonemap pass is always timed.
    if rig.r.device().caps().timestamps_in_encoders {
        assert!(
            timings.iter().any(|(n, _)| n.ends_with("post.tonemap")),
            "{timings:?}"
        );
    }
    if !timings.is_empty() {
        assert!(timings.iter().any(|(n, _)| n.ends_with("post.tonemap")));
        assert!(timings.iter().all(|(_, ms)| ms.is_finite() && *ms >= 0.0));
    }
}

fn decode(p: [f32; 4]) -> [f32; 3] {
    [srgb_decode(p[0]), srgb_decode(p[1]), srgb_decode(p[2])]
}

#[test]
fn sharpening_before_the_grade_matches_its_cpu_reference() {
    let mut stack = manual(3.0);
    stack.access.sharpen = 0.0;
    stack.access.flash_limiter = false;
    let grade = stack.grade.clone();
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    // A vertical edge and a soft ramp.
    let scene = |x: u32, y: u32| {
        let base = if x < SIZE / 2 { 0.4 } else { 2.0 };
        [base, base * (1.0 + y as f32 / SIZE as f32), 0.3]
    };
    rig.show(scene);
    rig.render(2, 1.0 / 60.0);
    let plain = rig.read(Stage::Final);
    rig.post.update(|s| s.access.sharpen = 1.0);
    rig.render(1, 1.0 / 60.0);
    let sharp = rig.read(Stage::Final);
    // The CPU reference: sharpen the exposed image, then grade it once.
    let exposure = exposure_from_ev100(3.0, 0.0);
    let exposed: Vec<[f32; 3]> = (0..SIZE * SIZE)
        .map(|i| scene(i % SIZE, i / SIZE).map(|c| c * exposure))
        .collect();
    let want = cas_sharpen_hdr(&exposed, SIZE, SIZE, 1.0);
    let (mut worst, mut worst_plain) = (0.0f32, 0.0f32);
    for ((got, want), (plain, exposed)) in sharp.iter().zip(&want).zip(plain.iter().zip(&exposed)) {
        let graded = grade_color(&grade, *want);
        let unsharpened = grade_color(&grade, *exposed);
        for c in 0..3 {
            worst = worst.max((got[c] - srgb_encode(graded[c])).abs());
            worst_plain = worst_plain.max((plain[c] - srgb_encode(unsharpened[c])).abs());
        }
    }
    eprintln!("GPU vs CPU: sharpened worst {worst}, unsharpened worst {worst_plain}");
    assert!(
        worst < worst_plain + 0.005,
        "GPU vs CPU sharpening: worst {worst}"
    );
    // The old order, sharpening the graded display image, gives nearly the same picture.
    let display: Vec<[f32; 3]> = plain.iter().map(|p| decode(*p)).collect();
    let after = cas_sharpen(&display, SIZE, SIZE, 1.0);
    let mut moved = 0.0f32;
    for (got, old) in sharp.iter().zip(&after) {
        for c in 0..3 {
            moved = moved.max((got[c] - srgb_encode(old[c])).abs());
        }
    }
    eprintln!("sharpening before the grade vs after it: worst {moved}");
    assert!(moved < 0.06, "before vs after the grade: worst {moved}");
    let edge = SIZE / 2;
    assert!(
        px(&sharp, edge - 1, 10)[0] < px(&plain, edge - 1, 10)[0],
        "dark side darker"
    );
    assert!(
        px(&sharp, edge, 10)[0] > px(&plain, edge, 10)[0],
        "bright side brighter"
    );
}

#[test]
fn colour_filters_apply_their_matrix_and_the_setting_turns_them_on() {
    let mut stack = manual(3.0);
    stack.access.sharpen = 0.0;
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    rig.show(|x, _| {
        if x < SIZE / 2 {
            [2.0, 0.3, 0.3]
        } else {
            [0.6, 1.2, 0.3]
        }
    });
    rig.render(2, 1.0 / 60.0);
    let plain = rig.read(Stage::Final);
    let applied = rig.r.apply_settings(&|key| match key {
        "r.post.colorblind_filter" => Some(SettingValue::Text("deutan".into())),
        "r.post.colorblind_strength" => Some(SettingValue::Float(1.0)),
        _ => None,
    });
    assert!(
        applied.iter().any(|k| k == "r.post.colorblind_filter"),
        "{applied:?}"
    );
    rig.render(1, 1.0 / 60.0);
    let filtered = rig.read(Stage::Final);
    let m = AccessSettings {
        filter: ColorVision::Deutan,
        ..AccessSettings::default()
    }
    .filter_matrix();
    for (x, y) in [(5, 5), (50, 40)] {
        let want = euc_post::access::apply(&m, decode(px(&plain, x, y)));
        let got = px(&filtered, x, y);
        for c in 0..3 {
            let w = srgb_encode(want[c].clamp(0.0, 1.0));
            assert!((got[c] - w).abs() < 0.01, "({x}, {y}) {got:?} vs {want:?}");
        }
    }
}

#[test]
fn the_flash_limiter_dims_a_sudden_flash() {
    let run = |limit: bool| -> Option<(f32, f32)> {
        let mut stack = manual(3.0);
        stack.access.sharpen = 0.0;
        stack.access.flash_limiter = limit;
        let mut rig = Rig::new(true, stack)?;
        rig.show(|_, _| [0.2; 3]);
        rig.render(3, 1.0 / 60.0);
        rig.show(|_, _| [3.0; 3]);
        rig.render(1, 1.0 / 60.0);
        let flash = decode(px(&rig.read(Stage::Final), 8, 8))[1];
        rig.render(60, 1.0 / 60.0);
        let later = decode(px(&rig.read(Stage::Final), 8, 8))[1];
        Some((flash, later))
    };
    let (Some((free, free_later)), Some((limited, limited_later))) = (run(false), run(true)) else {
        return;
    };
    assert!(
        limited < free * 0.5,
        "the flash frame is dimmed: {limited} vs {free}"
    );
    assert!(
        (limited_later - free_later).abs() < 0.01,
        "and recovers: {limited_later} vs {free_later}"
    );
}

#[test]
fn the_competitive_profile_refuses_forbidden_settings() {
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    rig.post.update(|s| {
        s.exposure.compensation_ev = 3.0;
        s.set_profile(PostProfile::Competitive);
    });
    assert_eq!(
        rig.post.stack().exposure.compensation_ev,
        1.0,
        "pulled into range"
    );
    let applied = rig.r.apply_settings(&|key| match key {
        "r.post.exposure_compensation" => Some(SettingValue::Float(4.0)),
        "r.post.sharpen" => Some(SettingValue::Float(0.5)),
        _ => None,
    });
    assert!(
        !applied.iter().any(|k| k == "r.post.exposure_compensation"),
        "{applied:?}"
    );
    assert!(
        applied.iter().any(|k| k == "r.post.sharpen"),
        "sharpening is allowed"
    );
    let mut stack = rig.post.stack();
    let err = stack
        .try_setting("r.post.exposure_compensation", &SettingValue::Float(-3.0))
        .unwrap_err();
    assert_eq!(err.key, "r.post.exposure_compensation");
    rig.render(1, 1.0 / 60.0);
}
