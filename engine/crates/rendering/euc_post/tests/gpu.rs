//! GPU tests of the post feature on whatever adapter is present (lavapipe in CI). Each test
//! renders offscreen, reads results back and checks values; it returns early without an
//! adapter. Most tests feed a known HDR image into `scene.hdr` with a copy, so post sees exactly
//! that; the TAA tests draw real boxes so depth and motion are real.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_post::color::{bake_lut, grade_color, lut_encode, srgb_decode, srgb_encode};
use euc_post::exposure::{ev100_from_luminance, exposure_from_ev100};
use euc_post::{
    cas_sharpen, cas_sharpen_hdr, taa_history_bytes, taa_history_format, AccessSettings,
    ColorGrade, ColorLimit, ColorVision, CubeLut, DofQuality, ExposureMode, HdrOutput, LutSpace,
    OutputMode, PhysicalCamera, PostDebug, PostFeature, PostHandle, PostOverrides, PostProfile,
    PostStack, PostVolume, Stage, Tonemapper, VolumeShape, WorkingSpace, TAA_AUX,
    TAA_COMPACT_FORMAT, TAA_HISTORY, TAA_LOCK, TAA_LOCK_NATIVE,
};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, GeometryId, GraphTextureDesc, InsertionPoint, InstanceDesc,
    InstanceId, MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, Renderer, RendererDesc, TextureRead, TextureWrite, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

const SIZE: u32 = 64;

type Image = Arc<Mutex<Option<Vec<[f32; 4]>>>>;

/// Copies a CPU image into `scene.hdr` after lighting, so post reads exactly it.
struct HdrSource {
    image: Image,
    texture: Option<Texture>,
    size: [u32; 2],
}

impl RenderFeature for HdrSource {
    fn name(&self) -> &'static str {
        "test.hdr_source"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.hdr_source",
            self.size[0],
            self.size[1],
            Format::Rgba16Float,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let pending = self.image.lock().ok().and_then(|mut i| i.take());
        if let (Some(texels), Some(texture)) = (pending, self.texture) {
            let [w, h] = self.size;
            let bytes: Vec<u8> = texels
                .iter()
                .flat_map(|t| t.iter().flat_map(|v| euc_rhi::f32_to_f16(*v).to_le_bytes()))
                .collect();
            ctx.device
                .write_texture(texture, &TextureRegion::full(w, h), &bytes, None)?;
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(source) = self.texture else { return };
        let [w, h] = self.size;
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
                        let region = TextureRegion::full(w, h);
                        ctx.encoder.copy_texture(source, &region, dst, &region);
                    }
                })
            },
        );
    }
}

/// Where [`AuxReadback`] keeps its copy.
type AuxCopy = Arc<Mutex<Option<Texture>>>;

/// Copies a graph texture out after post, into a texture it makes at that texture's size, for a
/// test to read: by default TAA's aux history (`TAA_AUX`: the view distance, then the history
/// length and the thin-feature lock packed as `taa_history_alpha`; POST-23).
struct AuxReadback {
    copies: Vec<(String, AuxCopy)>,
}

impl AuxReadback {
    /// TAA's aux history.
    fn aux(texture: AuxCopy) -> Self {
        Self::of(vec![(format!("{}.current", euc_post::TAA_AUX), texture)])
    }

    /// Each named graph texture, into its copy.
    fn of(copies: Vec<(String, AuxCopy)>) -> Self {
        Self { copies }
    }
}

impl RenderFeature for AuxReadback {
    fn name(&self) -> &'static str {
        "test.aux_readback"
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        for (name, out) in &self.copies {
            let (name, out) = (name.clone(), out.clone());
            graph.add_pass(
                &format!("test.readback.{name}"),
                InsertionPoint::Post,
                PassKind::Copy,
                move |pass| {
                    // It writes outside the graph only.
                    pass.side_effect();
                    let aux = pass
                        .texture(&name)
                        .map(|t| pass.read_texture(t, TextureRead::Copy));
                    Box::new(move |ctx| {
                        let Some(src) = aux.and_then(|t| ctx.texture(t)) else {
                            return;
                        };
                        let Some(desc) = ctx.device.texture_desc(src) else {
                            return;
                        };
                        let mut slot = out.lock().unwrap();
                        let fits = slot.is_some_and(|t| {
                            ctx.device
                                .texture_desc(t)
                                .is_some_and(|d| d.extent == desc.extent && d.format == desc.format)
                        });
                        if !fits {
                            if let Some(old) = slot.take() {
                                ctx.device.destroy_texture(old);
                            }
                            let Ok(t) = ctx.device.create_texture(&TextureDesc::d2(
                                "test.aux_readback",
                                desc.extent[0],
                                desc.extent[1],
                                desc.format,
                                TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
                            )) else {
                                return;
                            };
                            *slot = Some(t);
                        }
                        if let Some(dst) = *slot {
                            let region = TextureRegion::full(desc.extent[0], desc.extent[1]);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    })
                },
            );
        }
    }
}

struct Rig {
    r: Renderer,
    post: PostHandle,
    image: Image,
    cube: GeometryId,
    time: f32,
    /// The copy of TAA's aux history ([`AuxReadback`]) where the rig has one.
    aux: Option<AuxCopy>,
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
        Self::with_features(source, stack, Vec::new(), Vec::new())
    }

    /// As [`Rig::new`], with features added before post and after it.
    fn with_features(
        source: bool,
        stack: PostStack,
        before: Vec<Box<dyn RenderFeature>>,
        after: Vec<Box<dyn RenderFeature>>,
    ) -> Option<Self> {
        Self::build(source, stack, before, after, RendererDesc::default())
    }

    /// As [`Rig::new`], with the view's output in `format`.
    fn with_format(source: bool, stack: PostStack, format: Format) -> Option<Self> {
        let desc = RendererDesc {
            output_format: format,
            ..RendererDesc::default()
        };
        Self::build(source, stack, Vec::new(), Vec::new(), desc)
    }

    fn build(
        source: bool,
        stack: PostStack,
        before: Vec<Box<dyn RenderFeature>>,
        after: Vec<Box<dyn RenderFeature>>,
        desc: RendererDesc,
    ) -> Option<Self> {
        Self::build_on(
            Device::headless_for_test()?,
            source,
            stack,
            before,
            after,
            desc,
        )
    }

    /// As [`Rig::build`], on `device`.
    fn build_on(
        device: Device,
        source: bool,
        stack: PostStack,
        before: Vec<Box<dyn RenderFeature>>,
        after: Vec<Box<dyn RenderFeature>>,
        desc: RendererDesc,
    ) -> Option<Self> {
        let mut r = Renderer::new(&device, desc).expect("renderer");
        let image: Image = Arc::default();
        if source {
            r.add_feature(Box::new(HdrSource {
                image: image.clone(),
                texture: None,
                size: [SIZE, SIZE],
            }))
            .expect("source");
        }
        for f in before {
            r.add_feature(f).expect("feature");
        }
        let feature = PostFeature::new();
        let post = feature.handle();
        post.set_stack(stack);
        r.add_feature(Box::new(feature)).expect("post");
        for f in after {
            r.add_feature(f).expect("feature");
        }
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
            aux: None,
        })
    }

    /// TAA's aux history after the last frame (`TAA_AUX`: the view distance, then the packed
    /// history length and lock), for a rig made with [`AuxReadback`].
    fn read_aux(&self) -> Vec<[f32; 4]> {
        let copy = self.aux.as_ref().expect("a rig with the aux readback");
        let texture = copy.lock().unwrap().expect("aux readback texture");
        self.r.device().read_texture_f32(texture).expect("aux")
    }

    /// The history length TAA kept at a pixel of a `SIZE` view (POST-23: in the aux history).
    fn history_len(&self, x: u32, y: u32) -> f32 {
        let steps = euc_post::taa_history_step(euc_post::TaaSettings::default().max_history);
        euc_post::taa_history_decode(px(&self.read_aux(), x, y)[1]).0 / steps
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
        self.add_rotated_box(center, size, color, Quat::IDENTITY)
    }

    fn add_rotated_box(
        &mut self,
        center: Vec3,
        size: Vec3,
        color: f32,
        rotation: Quat,
    ) -> InstanceId {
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
        desc.rotation = rotation;
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance")
    }

    fn render(&mut self, frames: u32, dt: f32) {
        self.render_view(&view(), frames, dt);
    }

    fn render_view(&mut self, v: &View, frames: u32, dt: f32) {
        for _ in 0..frames {
            self.time += dt;
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(v),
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
    a_bright_pixel_spreads(false);
}

/// POST-36: a phone's bloom keeps the energy and the falloff, from a chain a level shorter.
#[test]
fn light_bloom_spreads_a_bright_pixel() {
    a_bright_pixel_spreads(true);
}

/// POST-36: the glow of a small highlight holds its brightness as the highlight moves, so it does not
/// pulse. (A 13-tap first level and one composite tap swung by up to 180%.)
#[test]
fn light_bloom_holds_as_a_highlight_moves() {
    let mut stack = manual(3.0);
    stack.bloom.enabled = true;
    stack.bloom.light = true;
    stack.bloom.intensity = 1.0;
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    for size in [1, 2, 4] {
        let peaks: Vec<f32> = (0..4)
            .map(|step| {
                let on = 28 + step..28 + step + size;
                rig.show(|x, y| {
                    if on.contains(&x) && (30..30 + size).contains(&y) {
                        [500.0; 3]
                    } else {
                        [0.0; 3]
                    }
                });
                rig.render(1, 1.0 / 60.0);
                let image = rig.read(Stage::PreGrade);
                image.iter().map(|c| c[1]).fold(0.0, f32::max)
            })
            .collect();
        let (low, high) = peaks
            .iter()
            .fold((f32::MAX, 0.0f32), |(l, h), p| (l.min(*p), h.max(*p)));
        assert!(low > 0.0 && high / low < 1.3, "size {size}: {peaks:?}");
    }
}

/// POST-36: the glow around a small highlight also holds on a canvas whose sides 4 does not divide,
/// far from its top left corner, as the highlight moves by whole pixels either way. (Stretching the
/// first level over the whole canvas let its taps drift off the pixels' corners there.)
#[test]
fn light_bloom_holds_on_a_canvas_4_does_not_divide() {
    const W: u32 = 183;
    const H: u32 = 203;
    let mut stack = manual(3.0);
    stack.bloom.enabled = true;
    stack.bloom.light = true;
    stack.bloom.intensity = 1.0;
    let image: Image = Arc::default();
    let source = HdrSource {
        image: image.clone(),
        texture: None,
        size: [W, H],
    };
    let Some(mut rig) = Rig::with_features(false, stack, vec![Box::new(source)], Vec::new()) else {
        return;
    };
    let view =
        View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, W, H).looking_at(at(0.0, 0.0, -1.0));
    // The mean glow from 4 to 9 pixels out of a 3 by 3 highlight at `x`, `y`.
    let mut glow = |x: u32, y: u32| {
        let lit = |px: u32, py: u32| (x..x + 3).contains(&px) && (y..y + 3).contains(&py);
        let texel = |i: u32| match lit(i % W, i / W) {
            true => [500.0, 500.0, 500.0, 1.0],
            false => [0.0, 0.0, 0.0, 1.0],
        };
        *image.lock().unwrap() = Some((0..W * H).map(texel).collect());
        rig.render_view(&view, 1, 1.0 / 60.0);
        let read = rig.read(Stage::PreGrade);
        let (mut sum, mut count) = (0.0f32, 0);
        for i in 0..W * H {
            let (dx, dy) = (
                (i % W) as f32 - (x + 1) as f32,
                (i / W) as f32 - (y + 1) as f32,
            );
            if (4.0..9.0).contains(&dx.hypot(dy)) {
                sum += read[i as usize][1];
                count += 1;
            }
        }
        sum / count as f32
    };
    let (x, y) = (W - 40, H - 40);
    let across: Vec<f32> = (0..8).map(|step| glow(x + step, y)).collect();
    let down: Vec<f32> = (0..8).map(|step| glow(x, y + step)).collect();
    for glows in [across, down] {
        let (low, high) = glows
            .iter()
            .fold((f32::MAX, 0.0f32), |(l, h), g| (l.min(*g), h.max(*g)));
        assert!(low > 0.0 && high / low < 1.1, "{glows:?}");
    }
}

/// POST-36: the flare is as bright from a light chain as from a full one, to the difference in the
/// two blurs' shapes. Dividing the light chain by the full one's levels would double it here.
#[test]
fn light_bloom_leaves_the_flare_as_bright() {
    let ghost = |light: bool| {
        let mut stack = manual(3.0);
        stack.bloom.light = light;
        stack.lens.flare = true;
        stack.lens.flare_intensity = 1.0;
        stack.lens.flare_ghosts = 1;
        stack.lens.flare_threshold = 0.0;
        let (_, image) = lens_image(stack, |x, y| {
            if (8..24).contains(&x) && (8..24).contains(&y) {
                [4000.0; 3]
            } else {
                [0.0; 3]
            }
        })?;
        let ghost = (40..56).flat_map(|y| (40..56).map(move |x| (x, y)));
        Some(ghost.map(|(x, y)| px(&image, x, y)[1]).sum::<f32>())
    };
    let (Some(full), Some(light)) = (ghost(false), ghost(true)) else {
        return;
    };
    assert!(
        (light / full - 1.0).abs() < 0.2,
        "light {light}, full {full}"
    );
}

fn a_bright_pixel_spreads(light: bool) {
    let mut stack = manual(3.0);
    stack.bloom.enabled = true;
    stack.bloom.light = light;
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
    taa_rig_with(stack, Vec::new())
}

/// As [`taa_rig`], with TAA's aux history copied out for [`Rig::history_len`].
fn taa_rig_aux(stack: PostStack) -> Option<(Rig, f32)> {
    let aux = AuxCopy::default();
    let (mut rig, coverage) = taa_rig_with(stack, vec![Box::new(AuxReadback::aux(aux.clone()))])?;
    rig.aux = Some(aux);
    Some((rig, coverage))
}

fn taa_rig_with(stack: PostStack, after: Vec<Box<dyn RenderFeature>>) -> Option<(Rig, f32)> {
    let mut rig = Rig::with_features(false, stack, Vec::new(), after)?;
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
    let Some((mut rig, _)) = taa_rig_aux(stack) else {
        return;
    };
    rig.render(32, 1.0 / 60.0);
    let taa = rig.read(Stage::PostUpscale);
    let edge = px(&taa, 32, 32)[1];
    let share = (edge - sky) / (wall - sky);
    assert!((share - coverage).abs() < 0.13, "share {share}");
    // Flat areas stay put and keep a full history.
    assert!(
        (px(&taa, 48, 32)[1] - wall).abs() < 0.01 * wall.abs().max(1e-3),
        "flat {:?} wall {wall}",
        px(&taa, 48, 32)
    );
    assert_eq!(rig.history_len(48, 32), 16.0);
}

#[test]
fn taa_drops_history_where_a_surface_is_uncovered() {
    let mut stack = manual(10.0);
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig_aux(stack) else {
        return;
    };
    let blocker = rig.add_box(Vec3::new(1.1, 0.0, -5.0), Vec3::new(2.0, 2.0, 2.0), 0.1);
    rig.render(20, 1.0 / 60.0);
    let before = rig.read(Stage::PostUpscale);
    // The box covers the wall at pixel (48, 32).
    let covered = px(&before, 48, 32);
    assert_eq!(rig.history_len(48, 32), 16.0, "{covered:?}");
    rig.r.scene_mut().despawn(blocker);
    rig.render(1, 1.0 / 60.0);
    let after = rig.read(Stage::PostUpscale);
    let hdr = rig.read(Stage::PreUpscale);
    let revealed = px(&after, 48, 32);
    assert_eq!(
        rig.history_len(48, 32),
        1.0,
        "history kept where the wall was hidden: {revealed:?}"
    );
    // This frame's value, to within half a step of a compact colour history (POST-23).
    let current = px(&hdr, 48, 32)[1];
    assert!(
        (revealed[1] - current).abs() < (current.abs() / 128.0).max(1e-3),
        "{revealed:?}"
    );
    // The wall that stayed visible keeps its history.
    assert_eq!(rig.history_len(60, 5), 16.0);
    // A camera cut resets everything.
    rig.post.reset_history();
    rig.render(1, 1.0 / 60.0);
    assert_eq!(rig.history_len(60, 5), 1.0);
    assert!(rig.post.stats().history_resets >= 1);
    rig.post.update(|s| s.debug = PostDebug::History);
    rig.render(1, 1.0 / 60.0);
}

/// POST-24: a still camera on a seam between a dark and a light grey wall at pixel x = 32.3, with
/// a nearer, thin grey card in front of the light wall whose edge falls in pixel 33, half covered.
/// The masked card's edges in one rig: the seam pixels are aliased, the card's edge comes and goes
/// from pixel 32's 3x3 with the jitter, and every colour is grey, so the clip box is thin in
/// chroma. Returns the largest variance of any seam pixel's output over frames 8 to 11, in sRGB
/// codes squared and in the channel that varies most, and pixel 32's history length at frame 11.
fn seam_variance(full_history: bool) -> Option<(f32, f32)> {
    let build = |rig: &mut Rig| {
        let p = view().projection_matrix();
        let x_at = |pixel: f32, d: f32| (pixel / SIZE as f32 * 2.0 - 1.0) * d / p.at(0, 0);
        let seam = x_at(32.3, 10.0);
        rig.add_box(
            Vec3::new(seam - 20.0, 0.0, -10.5),
            Vec3::new(40.0, 40.0, 1.0),
            0.1,
        );
        rig.add_box(
            Vec3::new(seam + 20.0, 0.0, -10.5),
            Vec3::new(40.0, 40.0, 1.0),
            0.8,
        );
        // Thin, so no side face shows; as light as the wall, so pixel 32 is no ridge to lock.
        let card = x_at(33.5, 5.0);
        rig.add_box(
            Vec3::new(card + 10.0, 0.0, -5.01),
            Vec3::new(20.0, 40.0, 0.02),
            0.8,
        );
    };
    let mut rig = Rig::new(false, quiet())?;
    build(&mut rig);
    rig.render(1, 1.0 / 60.0);
    let brightest = rig
        .read(Stage::PreUpscale)
        .iter()
        .map(|p| p[1])
        .fold(0.0f32, f32::max);
    let mut stack = manual(ev100_from_luminance(brightest * 2.0));
    stack.taa.enabled = true;
    let aux = AuxCopy::default();
    let readback: Vec<Box<dyn RenderFeature>> = vec![Box::new(AuxReadback::aux(aux.clone()))];
    let mut rig = Rig::with_features(false, stack, Vec::new(), readback)?;
    rig.aux = Some(aux);
    rig.post.force_full_taa_history(full_history);
    build(&mut rig);
    let mut frames = Vec::new();
    for frame in 0..12 {
        rig.render(1, 1.0 / 60.0);
        if frame >= 8 {
            frames.push(rig.read(Stage::Final));
        }
    }
    let mut most = 0.0f32;
    for y in 8..SIZE - 8 {
        for x in 28..38 {
            for c in 0..3 {
                let codes: Vec<f32> = frames.iter().map(|f| px(f, x, y)[c] * 255.0).collect();
                let mean = codes.iter().sum::<f32>() / codes.len() as f32;
                let variance =
                    codes.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / codes.len() as f32;
                most = most.max(variance);
            }
        }
    }
    Some((most, rig.history_len(32, 32)))
}

#[test]
fn taa_settles_a_seam_beside_a_jittered_edge() {
    for full in [false, true] {
        let Some((variance, n)) = seam_variance(full) else {
            return;
        };
        eprintln!("seam: variance over frames 8 to 11 {variance}, history {n}, full {full}");
        // The card's edge leaving the 3x3 is not a disocclusion: the history is kept.
        assert_eq!(n, 12.0, "full history {full}");
        assert!(variance <= SEAM_VARIANCE, "full history {full}: {variance}");
    }
}

// Measured on lavapipe (POST-24), as the largest variance of a seam pixel over frames 8 to 11 in
// sRGB codes squared, compact and Rgba16Float history: before, 1042 and 1015 (the history dropped
// every few frames, history length 2 at frame 11); with only the history kept, 74 and 2.2 (the
// steep clip onto a box thin in chroma, compact only); with both changes 2.2 and 2.2. The bound
// is the measurement plus about 30%, for a person to approve.
const SEAM_VARIANCE: f32 = 3.0;

/// POST-44: a thing swapped for another drops its own history and no more.
#[test]
fn a_dropped_history_starts_again_only_in_its_ball() {
    let mut stack = manual(3.0);
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig_aux(stack) else {
        return;
    };
    rig.render(32, 1.0 / 60.0);
    assert_eq!(rig.history_len(48, 32), 16.0);
    // Where pixel (48, 32) sees the wall, ten metres away.
    let x = (48.5 / SIZE as f32 * 2.0 - 1.0) * 10.0 / view().projection_matrix().at(0, 0);
    // Behind the wall by more than its radius: nothing there is seen.
    rig.post.drop_history(at(f64::from(x), 0.0, -12.0), 1.0);
    rig.render(1, 1.0 / 60.0);
    assert_eq!(rig.history_len(48, 32), 16.0);
    rig.post.drop_history(at(f64::from(x), 0.0, -10.0), 1.0);
    rig.render(1, 1.0 / 60.0);
    assert_eq!(rig.history_len(48, 32), 1.0);
    assert_eq!(rig.history_len(48, 5), 16.0, "above the ball");
    assert_eq!(rig.history_len(62, 32), 16.0, "beside it");
    // Only for that frame.
    rig.render(3, 1.0 / 60.0);
    assert_eq!(rig.history_len(48, 32), 4.0);
}

/// POST-43: the pass that tells how fast the chip runs is timed without waiting for the GPU.
#[test]
fn the_gpu_pace_is_timed_only_when_asked() {
    let Some((mut rig, _)) = taa_rig(PostStack::default()) else {
        return;
    };
    rig.render(6, 1.0 / 60.0);
    assert_eq!(rig.post.gpu_pace(), None);
    rig.post.time_gpu_pace(true);
    for _ in 0..4 {
        rig.render(4, 1.0 / 60.0);
        rig.r.device().wait_idle().unwrap();
    }
    let pace = rig.post.gpu_pace();
    if !rig.r.device().caps().timestamps_in_encoders {
        assert_eq!(pace, None);
        return;
    }
    let pace = pace.expect("a time");
    assert!(pace.frame > 0);
    assert!(pace.frame_ms > 0.0 && pace.fixed_ms > 0.0, "{pace:?}");
    rig.post.time_gpu_pace(false);
    assert_eq!(rig.post.gpu_pace(), None);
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
    // Left, a warm red; right, a saturated green the deutan correction pushes below 0 in blue,
    // so the range step runs.
    rig.show(|x, _| {
        if x < SIZE / 2 {
            [2.0, 0.3, 0.3]
        } else {
            [0.05, 3.0, 0.02]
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
    let f = AccessSettings {
        filter: ColorVision::Deutan,
        ..AccessSettings::default()
    }
    .color_filter();
    let right = decode(px(&plain, 50, 40));
    assert!(
        f.unfitted(right).iter().any(|v| *v < 0.0),
        "the green leaves the range: {:?}",
        f.unfitted(right)
    );
    for (x, y) in [(5, 5), (50, 40)] {
        let want = f.apply(decode(px(&plain, x, y)));
        let got = px(&filtered, x, y);
        for c in 0..3 {
            let w = srgb_encode(want[c]);
            assert!((got[c] - w).abs() < 0.01, "({x}, {y}) {got:?} vs {want:?}");
        }
    }
    // Brettel's tritan simulation at half severity: the two halves fall on its two planes.
    rig.r.apply_settings(&|key| match key {
        "r.post.colorblind_simulation" => Some(SettingValue::Text("tritan".into())),
        "r.post.colorblind_simulation_severity" => Some(SettingValue::Float(0.5)),
        _ => None,
    });
    rig.render(1, 1.0 / 60.0);
    let simulated = rig.read(Stage::Final);
    let f = AccessSettings {
        filter: ColorVision::Deutan,
        simulation: ColorVision::Tritan,
        simulation_severity: 0.5,
        ..AccessSettings::default()
    }
    .color_filter();
    let sides: Vec<bool> = [(5, 5), (50, 40)]
        .iter()
        .map(|(x, y)| {
            let c = decode(px(&plain, *x, *y));
            (0..3).map(|j| f.separation[j] * c[j]).sum::<f32>() < 0.0
        })
        .collect();
    assert_ne!(sides[0], sides[1], "one pixel on each plane");
    for (x, y) in [(5, 5), (50, 40)] {
        let want = f.apply(decode(px(&plain, x, y)));
        let got = px(&simulated, x, y);
        for c in 0..3 {
            let w = srgb_encode(want[c]);
            assert!(
                (got[c] - w).abs() < 0.01,
                "tritan ({x}, {y}) {got:?} vs {want:?}"
            );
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

/// The flash limiter's mean each frame for a full-screen square wave between a dark and a bright
/// field at `hz`, drawn at `fps` for `seconds`.
fn flash_means(rig: &mut Rig, hz: f32, fps: f32, seconds: f32) -> Vec<f32> {
    (0..(fps * seconds) as u32)
        .map(|n| {
            let bright = (n as f32 * hz / fps).fract() < 0.5;
            let level = if bright { 3.0 } else { 0.2 };
            rig.show(move |_, _| [level; 3]);
            rig.render(1, 1.0 / fps);
            rig.post
                .exposure(rig.r.device(), ViewId(0))
                .expect("exposure")
                .flash_mean
        })
        .collect()
}

/// The most changes of at least `euc_post::FLASH_MIN_CHANGE` in any one second of `means`, after
/// the first, counted apart from the limiter.
fn most_changes_a_second(means: &[f32], fps: f32) -> usize {
    let ratio = 1.0 + euc_post::FLASH_MIN_CHANGE;
    let (mut peak, mut trough, mut dir, mut at) = (means[0], means[0], 0, Vec::new());
    for (n, &v) in means.iter().enumerate() {
        if dir >= 0 {
            peak = peak.max(v);
            if v * ratio < peak || (dir == 0 && v > trough * ratio) {
                dir = if v * ratio < peak { -1 } else { 1 };
                (peak, trough) = (v, v);
                at.push(n);
            }
        } else {
            trough = trough.min(v);
            if v > trough * ratio {
                dir = 1;
                (peak, trough) = (v, v);
                at.push(n);
            }
        }
    }
    let window = fps as usize;
    at.iter()
        .filter(|n| **n >= window)
        .map(|n| at.iter().filter(|m| **m <= *n && *m + window > *n).count())
        .max()
        .unwrap_or(0)
}

#[test]
fn the_gpu_flash_limiter_holds_at_every_frame_rate() {
    let rig = |limit: bool| {
        let mut stack = manual(3.0);
        stack.access.sharpen = 0.0;
        stack.access.flash_limiter = limit;
        Rig::new(true, stack)
    };
    let Some(mut free) = rig(false) else {
        return;
    };
    // At 240 fps a 3 Hz wave swings 15:1 with the limiter off. Limited per frame it was not
    // dimmed at all; limited per sixtieth of a second it swings about 2.6:1, as at 60 fps.
    let swing = |means: &[f32], fps: f32| {
        let settled = &means[(fps * 1.0) as usize..];
        let max = settled.iter().copied().fold(0.0, f32::max);
        let min = settled.iter().copied().fold(f32::MAX, f32::min);
        max / min
    };
    let open = flash_means(&mut free, 3.0, 240.0, 2.0);
    assert!(
        swing(&open, 240.0) > 10.0,
        "the wave itself: {}",
        swing(&open, 240.0)
    );
    for fps in [60.0, 240.0] {
        let mut limited = rig(true).expect("an adapter");
        let means = flash_means(&mut limited, 3.0, fps, 2.0);
        let s = swing(&means, fps);
        assert!((2.3..2.9).contains(&s), "3 Hz at {fps} fps swings {s}:1");
    }
    // A 10 Hz wave: at most three flashes (six changes) in any second.
    for fps in [60.0, 240.0] {
        let mut limited = rig(true).expect("an adapter");
        let means = flash_means(&mut limited, 10.0, fps, 2.5);
        let most = most_changes_a_second(&means, fps);
        assert!(most <= 6, "10 Hz at {fps} fps: {most} changes in a second");
    }
}

fn flash_rig() -> Option<Rig> {
    let mut stack = manual(3.0);
    stack.access.sharpen = 0.0;
    Rig::new(true, stack)
}

fn flash_mean(rig: &Rig) -> f32 {
    rig.post
        .exposure(rig.r.device(), ViewId(0))
        .expect("exposure")
        .flash_mean
}

#[test]
fn the_gpu_flash_limiter_allows_no_rise_without_time() {
    // POST-16 review F3: as `FlashLimiter::step` with a `dt` of 0.
    let Some(mut rig) = flash_rig() else {
        return;
    };
    rig.show(|_, _| [0.2; 3]);
    rig.render(3, 1.0 / 60.0);
    let dark = flash_mean(&rig);
    rig.show(|_, _| [3.0; 3]);
    rig.render(1, 0.0);
    let same_time = flash_mean(&rig);
    assert!(
        same_time <= dark * 1.0001,
        "a frame at the same time rose from {dark} to {same_time}"
    );
    rig.render(1, 1.0 / 60.0);
    let next = flash_mean(&rig);
    assert!(
        next > dark * 1.05 && next <= dark * 1.1001,
        "{dark} then {next}"
    );
}

#[test]
fn the_gpu_flash_count_survives_time_going_back_and_cuts() {
    // POST-16 review F4 and F8: a view clock that goes back, and camera cuts, keep the count.
    let Some(mut rig) = flash_rig() else {
        return;
    };
    // A 10 Hz wave, the view clock jumping back 5 s in the middle of it. The count must carry
    // across the jump: three flashes a second over the whole run.
    let mut means = flash_means(&mut rig, 10.0, 60.0, 1.5);
    rig.time -= 5.0;
    means.extend(flash_means(&mut rig, 10.0, 60.0, 1.5));
    let most = most_changes_a_second(&means, 60.0);
    assert!(
        most <= 6,
        "across the clock going back: {most} changes in a second"
    );
    // Cutting back and forth between a dark and a bright view, 5 Hz: still three a second.
    let Some(mut rig) = flash_rig() else {
        return;
    };
    let means: Vec<f32> = (0..150)
        .map(|n| {
            let level = if (n / 6) % 2 == 0 { 3.0 } else { 0.2 };
            rig.show(move |_, _| [level; 3]);
            rig.post.reset_history();
            rig.render(1, 1.0 / 60.0);
            flash_mean(&rig)
        })
        .collect();
    let most = most_changes_a_second(&means, 60.0);
    assert!(most <= 6, "cuts at 5 Hz: {most} changes in a second");
    assert!(
        means.iter().any(|m| *m > means[1] * 5.0) || means[0] > means[6] * 5.0,
        "a cut the count allows is shown in full: {:?}",
        &means[..13]
    );
}

#[test]
fn the_gpu_flash_limiter_is_never_looser_than_ten_percent_a_frame() {
    // POST-16 review F6: at 30 fps a frame may still rise only 10%.
    let Some(mut rig) = flash_rig() else {
        return;
    };
    rig.show(|_, _| [0.2; 3]);
    rig.render(3, 1.0 / 30.0);
    let dark = flash_mean(&rig);
    rig.show(|_, _| [3.0; 3]);
    rig.render(1, 1.0 / 30.0);
    let next = flash_mean(&rig);
    assert!(next <= dark * 1.1001, "30 fps: {dark} then {next}");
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

// Render scale (POST-03). The quality tests compare against a 16x supersample of each scored
// pose: rendered at 512x512 with TAA off and no jitter, then box-filtered to the 128x128 output.

const OUT: u32 = 128;
const SUPERSAMPLE: u32 = 4;
/// Frames at the end of a run that the quality tests score, each against its own pose: one
/// pose would score how the checker happens to line up with the render grid.
const SCORED: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene {
    /// Bright wires 0.3 to 0.8 output pixels wide, upright, flat and slanted, and a checker of
    /// 1.5 pixel squares, on a dark wall. The camera stays still.
    ThinWires,
    /// The same lines painted on the wall: next to no depth between them and it.
    PaintedLines,
    /// [`Scene::ThinWires`], with the camera panning a quarter of an output pixel each frame.
    Pan,
    /// A wire half an output pixel wide and a box about six wide, both moving one output pixel a
    /// frame over the wall, with the camera still: what a lock left behind would trail.
    MovingWire,
    /// Bright posts several output pixels wide on the dark wall, upright and very slightly
    /// turned, like a table's legs: long straight edges that should be smooth (POST-39).
    Posts,
    /// Legs a few output pixels wide going past in front of a patterned floor at different speeds,
    /// each in its own lane, some standing well clear of the floor and some close to it, with the
    /// camera still: the floor each has just uncovered should not keep a trail (POST-41).
    Walkers,
    /// [`Scene::Walkers`] over a dark floor strewn with bright specks about a pixel wide: a single
    /// sample of one should not stand out on the floor a leg has just uncovered (POST-47).
    Specks,
}

impl Scene {
    fn has_walkers(self) -> bool {
        matches!(self, Scene::Walkers | Scene::Specks)
    }
}

/// The lanes of [`Scene::Walkers`]: how far a leg goes each frame in output pixels, and its
/// distance from the camera (the floor is at 10).
const LANES: [(f32, f32); 8] = [
    (0.3, 8.0),
    (0.7, 8.0),
    (1.3, 8.0),
    (2.6, 8.0),
    (0.3, 9.8),
    (0.7, 9.8),
    (1.3, 9.8),
    (2.6, 9.8),
];

/// A leg of [`Scene::Walkers`] in lane `i` at `frame`: where it is and its size. The lanes share
/// the picture's height, each with two legs.
fn walker(i: usize, frame: u32) -> (Vec3, Vec3) {
    let (speed, depth) = LANES[i / 2];
    // The picture is `2 depth tan(fov / 2)` wide: one output pixel is this wide there.
    let pixel = 2.0 * depth * 0.5f32.tan() / OUT as f32;
    let y = (OUT as f32 / 2.0 - 8.0 - 16.0 * (i / 2) as f32) * pixel;
    let across = OUT as f32 - 16.0;
    let x = (speed * frame as f32 + 11.0 + 0.5 * across * (i % 2) as f32) % across;
    let centre = Vec3::new((x - 0.5 * across) * pixel, y, -depth);
    (centre, Vec3::new(4.0 * pixel, 12.0 * pixel, 0.02))
}

const WIRE: Vec3 = Vec3::new(0.035, 8.0, 0.035);
const MOVING_BOX: Vec3 = Vec3::new(0.4, 1.0, 0.4);

impl Scene {
    /// Builds the scene; returns the instances that move.
    fn build(self, rig: &mut Rig) -> Vec<InstanceId> {
        rig.add_box(Vec3::new(0.0, 0.0, -10.5), Vec3::new(60.0, 60.0, 1.0), 0.15);
        if self == Scene::MovingWire {
            return vec![
                rig.add_box(Vec3::new(-2.0, 0.0, -8.0), WIRE, 0.9),
                rig.add_box(Vec3::new(-2.6, -2.0, -8.0), MOVING_BOX, 0.7),
            ];
        }
        if self == Scene::Specks {
            // One output pixel is 0.085 wide on the floor. The places are scattered, not a grid,
            // which could line up with the samples.
            for i in 0..700u32 {
                let part = |step: f32| (i as f32 * step).fract();
                let x = 10.8 * part(0.754_877_7) - 5.4;
                let y = 10.8 * part(0.569_840_3) - 5.4;
                let wide = 0.05 + 0.08 * part(0.618_034);
                rig.add_box(Vec3::new(x, y, -10.0), Vec3::new(wide, wide, 0.002), 0.9);
            }
        }
        if self == Scene::Walkers {
            // Slabs of the floor, light and dark in turn, a few pixels wide.
            for i in 0..22 {
                let x = -5.5 + 0.5 * i as f32;
                rig.add_box(Vec3::new(x, 0.0, -10.0), Vec3::new(0.25, 12.0, 0.002), 0.25);
            }
        }
        if self.has_walkers() {
            return (0..2 * LANES.len())
                .map(|i| {
                    let (centre, size) = walker(i, 0);
                    rig.add_box(centre, size, 0.9)
                })
                .collect();
        }
        if self == Scene::Posts {
            for i in 0..5 {
                let i = i as f32;
                let turn = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 0.004 * i);
                let size = Vec3::new(0.3, 12.0, 0.3);
                rig.add_rotated_box(Vec3::new(-2.4 + 1.213 * i, 0.0, -8.0), size, 0.9, turn);
            }
            return Vec::new();
        }
        // One output pixel is about 0.068 wide at depth 8.
        let painted = self == Scene::PaintedLines;
        // The wall's face is at depth 10.
        let z_at = if painted { -10.0 } else { -8.0 };
        let thick = |depth: f32| if painted { 0.002 } else { depth };
        let z = Vec3::new(0.0, 0.0, 1.0);
        for (i, width) in [0.02, 0.035, 0.055].into_iter().enumerate() {
            let i = i as f32;
            let size = Vec3::new(width, 8.0, thick(width));
            rig.add_box(Vec3::new(-3.0 + i * 0.6, 0.0, z_at), size, 0.9);
            let size = Vec3::new(3.0, width, thick(width));
            rig.add_box(Vec3::new(1.5, -0.6 - i * 0.6, z_at), size, 0.9);
            let slant = Quat::from_axis_angle(z, 0.35 + i * 0.3);
            let size = Vec3::new(width, 2.5, thick(width));
            rig.add_rotated_box(Vec3::new(0.6 + i * 0.7, 2.0, z_at), size, 0.9, slant);
        }
        let cell = 0.1;
        for y in 0..12 {
            for x in 0..12 {
                if (x + y) % 2 == 0 {
                    let centre = Vec3::new(0.3 + x as f32 * cell, 0.1 + y as f32 * cell, z_at);
                    rig.add_box(centre, Vec3::new(cell, cell, thick(0.05)), 0.7);
                }
            }
        }
        Vec::new()
    }

    /// Puts the scene at `frame`'s pose and returns the view for it.
    fn pose(self, rig: &mut Rig, movers: &[InstanceId], size: u32, frame: u32) -> View {
        let x = match self {
            Scene::Pan => f64::from(frame) * 0.017,
            Scene::ThinWires
            | Scene::PaintedLines
            | Scene::MovingWire
            | Scene::Posts
            | Scene::Walkers
            | Scene::Specks => 0.0,
        };
        if self.has_walkers() {
            for (i, &leg) in movers.iter().enumerate() {
                let (c, size) = walker(i, frame);
                rig.r
                    .scene_mut()
                    .set_transform(
                        leg,
                        at(c.x.into(), c.y.into(), c.z.into()),
                        Quat::IDENTITY,
                        size,
                    )
                    .expect("leg");
            }
        }
        if let [wire, cube] = *movers {
            let step = -2.0 + f64::from(frame) * 0.068;
            let scene = rig.r.scene_mut();
            scene
                .set_transform(wire, at(step, 0.0, -8.0), Quat::IDENTITY, WIRE)
                .expect("wire");
            scene
                .set_transform(cube, at(step - 0.6, -2.0, -8.0), Quat::IDENTITY, MOVING_BOX)
                .expect("box");
        }
        View::perspective(ViewId(0), at(x, 0.0, 0.0), 1.0, size, size).looking_at(at(x, 0.0, -1.0))
    }
}

/// Renders `scene` at `size` with `stack` and returns the scored frames box-filtered to the
/// output. With `warm`, every frame from the first is rendered; without (the TAA-off
/// references), only the scored ones.
fn run(scene: Scene, stack: PostStack, size: u32, frames: u32, warm: bool) -> Option<Vec<Image8>> {
    let mut rig = Rig::new(false, stack)?;
    let movers = scene.build(&mut rig);
    let ss = size / OUT;
    let n = (ss * ss) as f32;
    let mut out = Vec::new();
    let first = if warm { 0 } else { frames - SCORED };
    for frame in first..frames {
        let v = scene.pose(&mut rig, &movers, size, frame);
        rig.render_view(&v, 1, 1.0 / 60.0);
        if frame + SCORED >= frames {
            let image: Vec<[f32; 3]> = rig.read(Stage::Final).into_iter().map(decode).collect();
            let mut small = vec![[0.0f32; 3]; (OUT * OUT) as usize];
            for (i, p) in image.iter().enumerate() {
                let (x, y) = (i as u32 % size / ss, i as u32 / size / ss);
                let o = &mut small[(y * OUT + x) as usize];
                for k in 0..3 {
                    o[k] += p[k] / n;
                }
            }
            out.push(to_image(&small, OUT));
        }
    }
    Some(out)
}

type Image8 = euc_verify::image::Image;

/// The exposure that keeps the scene's brightest surface well under white.
fn scene_exposure(scene: Scene) -> Option<f32> {
    let mut rig = Rig::new(false, quiet())?;
    let movers = scene.build(&mut rig);
    let v = scene.pose(&mut rig, &movers, OUT, 0);
    rig.render_view(&v, 1, 1.0 / 60.0);
    let brightest = rig
        .read(Stage::PreUpscale)
        .iter()
        .map(|p| p[1])
        .fold(0.0f32, f32::max);
    Some(ev100_from_luminance(brightest * 2.0))
}

fn to_image(linear: &[[f32; 3]], size: u32) -> Image8 {
    let rgba = linear
        .iter()
        .flat_map(|p| {
            let [r, g, b] = p.map(|v| (srgb_encode(v).clamp(0.0, 1.0) * 255.0).round() as u8);
            [r, g, b, 255]
        })
        .collect();
    Image8::new(size, size, rgba).expect("image")
}

/// Rec. 709 luma of an 8-bit sRGB pixel, in 0..1.
fn luma8(image: &Image8, i: usize) -> f32 {
    let p = &image.rgba[i * 4..i * 4 + 3];
    (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0
}

/// How an upscale's scored frames compare with the references.
#[derive(Clone, Copy, Debug)]
struct Scores {
    /// Mean FLIP over the scored frames.
    flip: f32,
    /// Mean change in luma between consecutive frames that the reference's own change does not
    /// explain. With a still camera and scene it is plain flicker.
    temporal: f32,
    /// Share of pixels more than 0.1 luma from the reference: the spec's ghost-trail measure.
    ghost: f32,
}

fn score(images: &[Image8], goldens: &[Image8]) -> Scores {
    let pixels = (OUT * OUT) as usize;
    let flip = goldens
        .iter()
        .zip(images)
        .map(|(golden, image)| {
            euc_verify::image::flip(golden, image, euc_verify::image::DEFAULT_PPD, &[])
                .expect("flip")
                .mean
        })
        .sum::<f32>()
        / images.len() as f32;
    let mut temporal = 0.0f64;
    for t in 1..images.len() {
        for i in 0..pixels {
            let change = luma8(&images[t], i) - luma8(&images[t - 1], i);
            let truth = luma8(&goldens[t], i) - luma8(&goldens[t - 1], i);
            temporal += f64::from((change - truth).abs());
        }
    }
    let mut ghost = 0usize;
    for (image, golden) in images.iter().zip(goldens) {
        ghost += (0..pixels)
            .filter(|&i| (luma8(image, i) - luma8(golden, i)).abs() > 0.1)
            .count();
    }
    Scores {
        flip,
        temporal: (temporal / ((images.len() - 1) * pixels) as f64) as f32,
        ghost: ghost as f32 / (images.len() * pixels) as f32,
    }
}

/// Scores TAAU and the bilinear fallback at `scale` after `frames` frames.
fn upscale_scores(scene: Scene, scale: f32, frames: u32) -> Option<(Scores, Scores)> {
    let ev = scene_exposure(scene)?;
    let goldens = run(scene, manual(ev), OUT * SUPERSAMPLE, frames, false)?;
    let scores = |taa: bool| -> Option<Scores> {
        let mut stack = manual(ev);
        stack.taa.enabled = taa;
        stack.upscale.scale = scale;
        Some(score(&run(scene, stack, OUT, frames, true)?, &goldens))
    };
    let (taau, bilinear) = (scores(true)?, scores(false)?);
    eprintln!("{scene:?} at {scale}: TAAU {taau:?}, bilinear {bilinear:?}");
    Some((taau, bilinear))
}

/// POST-17: the pool's TAA history pairs are what `taa_history_bytes` says, and with
/// `r.post.taa_lock_native` off a native view makes no lock pair while a scaled one keeps it.
#[test]
fn taa_history_memory_matches_its_budget_and_the_lock_can_be_left_out() {
    let color = std::cell::Cell::new(Format::Rgba16Float);
    let history = |stack: PostStack| -> Option<std::collections::BTreeMap<String, u64>> {
        let (mut rig, _) = taa_rig(stack)?;
        rig.render(4, 1.0 / 60.0);
        color.set(taa_history_format(rig.r.device().caps(), false));
        Some(rig.r.pool().history_bytes())
    };
    let Some(native) = ({
        let mut stack = manual(10.0);
        stack.taa.enabled = true;
        history(stack)
    }) else {
        return;
    };
    let expected = |lock: bool| {
        taa_history_bytes([SIZE, SIZE], lock, color.get())
            .into_iter()
            .filter_map(|(name, bytes)| Some((name.to_string(), bytes?)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let mut stack = manual(10.0);
    stack.taa.enabled = true;
    let taa = |m: &std::collections::BTreeMap<String, u64>| {
        m.iter()
            .filter(|(name, _)| name.starts_with("post.taa"))
            .map(|(n, b)| (n.clone(), *b))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(taa(&native), expected(true), "the lock is kept by default");
    // A 64x64 Rg16Float pair is 32 KiB (POST-22; Rgba16Float before), and so is the aux pair
    // and a compact colour pair (POST-23).
    assert_eq!(native[TAA_LOCK], 2 * 64 * 64 * 4);
    assert_eq!(native[TAA_AUX], 2 * 64 * 64 * 4);
    if color.get() == TAA_COMPACT_FORMAT {
        assert_eq!(native[TAA_HISTORY], 2 * 64 * 64 * 4);
    }

    let mut off = stack.clone();
    assert!(off.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Bool(false)));
    let without = history(off.clone()).expect("rig");
    assert_eq!(
        taa(&without),
        expected(false),
        "no lock pair at native size"
    );
    assert!(!without.contains_key(TAA_LOCK));

    // Under render scale the lock is kept whatever the setting says.
    assert!(off.apply_setting("r.post.scale", &SettingValue::Float(0.5)));
    let scaled = history(off).expect("rig");
    assert_eq!(scaled.get(TAA_LOCK), expected(true).get(TAA_LOCK));

    // The history-length debug view keeps a Rgba16Float colour history, whose alpha it reads.
    let mut debug = stack;
    debug.debug = PostDebug::History;
    let with_debug = history(debug).expect("rig");
    assert_eq!(
        with_debug[TAA_HISTORY],
        taa_history_bytes([SIZE, SIZE], true, Format::Rgba16Float)[0]
            .1
            .expect("colour")
    );
}

/// Post's GPU memory at one output size, read from the pool, the compiled graph and the RHI
/// (POST-22).
#[derive(Debug)]
struct PostMemory {
    /// Each `post.*` history pair, both halves (the pool).
    history: std::collections::BTreeMap<String, u64>,
    /// The physical textures the graph aliases post's transients into, at their aliased peak:
    /// every slot that holds a `post.*` texture, counted whole even when a renderer texture
    /// shares it.
    transients: u64,
    /// Slots post shares with a renderer texture (counted whole in `transients`).
    shared_slots: usize,
    /// The bytes of those shared slots: memory the renderer holds anyway, so not post's own.
    shared_bytes: u64,
    /// Post's transient buffers (the histogram).
    transient_buffers: u64,
    /// Textures and buffers post made itself (the grading and look LUTs, the exposure state,
    /// uniforms, the dummy and the lens dirt), by their `post.` labels in the RHI.
    owned: u64,
    /// The TAA colour history's format on this device (POST-23).
    color: Format,
}

impl PostMemory {
    fn total(&self) -> u64 {
        self.history.values().sum::<u64>() + self.transients + self.transient_buffers + self.owned
    }

    /// The whole-slot total less the slots a renderer texture shares: what post adds.
    fn added(&self) -> u64 {
        self.total() - self.shared_bytes
    }

    fn report(&self, case: &str) {
        let mb = |b: u64| b as f64 / 1e6;
        let pairs: Vec<String> = self
            .history
            .iter()
            .map(|(n, b)| format!("{n} {:.1}", mb(*b)))
            .collect();
        eprintln!(
            "post memory {case}: whole-slot total {:.1} MB, post-added total {:.1} MB = pairs [{}] + transients {:.1} ({} slots shared, {:.1} MB) + transient buffers {:.3} + owned {:.3}",
            mb(self.total()),
            mb(self.added()),
            pairs.join(", "),
            mb(self.transients),
            self.shared_slots,
            mb(self.shared_bytes),
            mb(self.transient_buffers),
            mb(self.owned),
        );
    }
}

/// The bytes of a graph JSON desc (`"3840x2160 Rgba16Float mips 1"`), as the RHI sizes it.
fn graph_desc_bytes(desc: &str) -> u64 {
    let parts: Vec<&str> = desc.split(' ').collect();
    let (w, h) = parts[0].split_once('x').expect("size");
    let formats = [
        Format::R8Unorm,
        Format::Rg8Unorm,
        Format::Rgba8Unorm,
        Format::Rgba8UnormSrgb,
        Format::Bgra8Unorm,
        Format::Bgra8UnormSrgb,
        Format::R16Uint,
        Format::R16Float,
        Format::Rg16Float,
        Format::Rgba16Float,
        Format::R32Uint,
        Format::Rg32Uint,
        Format::Rgba32Uint,
        Format::R32Float,
        Format::Rg32Float,
        Format::Rgba32Float,
        Format::Rgb10a2Unorm,
        Format::Rg11b10Ufloat,
        Format::Depth16Unorm,
        Format::Depth32Float,
        Format::Depth24PlusStencil8,
    ];
    let format = formats
        .into_iter()
        .find(|f| format!("{f:?}") == parts[1])
        .unwrap_or_else(|| panic!("format {desc}"));
    let mips: u16 = parts[3].parse().expect("mips");
    GraphTextureDesc::new(w.parse().unwrap(), h.parse().unwrap(), format)
        .with_mips(mips)
        .bytes()
}

/// Renders a wall in front of the sky at `output` with `stack` (no captures, so nothing but
/// post's own resources carries a `post.` label) and measures post's GPU memory.
fn post_memory(stack: PostStack, output: [u32; 2]) -> Option<PostMemory> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = PostFeature::new();
    feature.handle().set_stack(stack);
    r.add_feature(Box::new(feature)).expect("post");
    let mesh = r
        .scene_mut()
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .expect("mesh");
    let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
    let mut desc = InstanceDesc::new(cube, at(2.0, 0.0, -10.0));
    desc.scale = Vec3::new(8.0, 8.0, 1.0);
    r.scene_mut().spawn(desc).expect("instance");
    let v = View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, output[0], output[1])
        .looking_at(at(0.0, 0.0, -1.0));
    for frame in 0..3 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&v),
            time: frame as f32 / 60.0,
        })
        .expect("frame");
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
    let history = r
        .pool()
        .history_bytes()
        .into_iter()
        .filter(|(name, _)| name.starts_with("post."))
        .collect();
    let graph: serde_json::Value = serde_json::from_str(r.graph_json()?).expect("graph json");
    let mut slots: std::collections::BTreeMap<u64, (u64, bool, bool)> = Default::default();
    let mut transient_buffers = 0;
    for resource in graph["resources"].as_array().expect("resources") {
        let name = resource["name"].as_str().unwrap_or_default();
        let desc = resource["desc"].as_str().unwrap_or_default();
        // Graph names carry their view (`view0/post.color`).
        let is_post = name.rsplit('/').next().unwrap_or(name).starts_with("post.");
        if let Some(slot) = resource["slot"].as_u64() {
            let entry = slots.entry(slot).or_default();
            entry.0 = entry.0.max(graph_desc_bytes(desc));
            if is_post {
                entry.1 = true;
            } else {
                entry.2 = true;
            }
        } else if is_post && let Some(bytes) = desc.strip_prefix("buffer ") {
            transient_buffers += bytes
                .trim_end_matches(" bytes")
                .parse::<u64>()
                .expect("buffer size");
        }
    }
    let post_slots = slots.values().filter(|s| s.1);
    Some(PostMemory {
        history,
        transients: post_slots.clone().map(|s| s.0).sum(),
        shared_slots: post_slots.clone().filter(|s| s.2).count(),
        shared_bytes: post_slots.filter(|s| s.2).map(|s| s.0).sum(),
        transient_buffers,
        owned: r.device().labelled_bytes("post."),
        color: taa_history_format(r.device().caps(), false),
    })
}

/// POST-22: post's GPU memory at a 4K output, in the three cases the ruling names: native with
/// the thin-feature lock, native with the lock off (the Low preset's `r.post.taa_lock_native`),
/// and a render scale of 0.67 (the games' default), where the lock is always kept. The history
/// pairs must be what `taa_history_bytes` says. The totals are printed for the spec's budget
/// rows; the hard limit is not asserted here (POST-22 carries the gap, see the build spec).
#[test]
fn post_gpu_memory_at_4k() {
    const OUTPUT: [u32; 2] = [3840, 2160];
    let pairs = |lock: bool, color: Format| -> std::collections::BTreeMap<String, u64> {
        taa_history_bytes(OUTPUT, lock, color)
            .into_iter()
            .filter_map(|(name, bytes)| Some((name.to_string(), bytes?)))
            .collect()
    };
    let stack = PostStack::default();
    assert!(stack.taa.enabled && stack.bloom.enabled);
    let Some(native) = post_memory(stack.clone(), OUTPUT) else {
        return;
    };
    native.report("4K native, lock on");
    assert_eq!(native.history, pairs(true, native.color));
    let mut off = stack.clone();
    assert!(off.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Bool(false)));
    let without = post_memory(off, OUTPUT).expect("rig");
    without.report("4K native, lock off");
    assert_eq!(without.history, pairs(false, without.color));
    let mut scaled = stack;
    assert!(scaled.apply_setting("r.post.scale", &SettingValue::Float(0.67)));
    let scaled = post_memory(scaled, OUTPUT).expect("rig");
    scaled.report("4K at scale 0.67, lock on");
    assert_eq!(scaled.history, pairs(true, scaled.color));
    assert!(without.total() < native.total());
    // Within post's hard limit at 4K on a device with the compact colour history (POST-23),
    // whole-slot, the stricter accounting.
    if native.color == TAA_COMPACT_FORMAT {
        for (case, m) in [
            ("native", &native),
            ("lock off", &without),
            ("0.67", &scaled),
        ] {
            assert!(
                m.total() <= POST_MEMORY_4K_LIMIT,
                "{case}: {} bytes over the {POST_MEMORY_4K_LIMIT} limit",
                m.total()
            );
        }
    }
}

/// Post's GPU memory hard limit at a 4K output, from the module spec's Performance budgets
/// (POST-23).
const POST_MEMORY_4K_LIMIT: u64 = 300_000_000;

/// POST-17 (PR 710 review S8): turning `r.post.taa_lock_native` off on a running view frees its
/// lock pair within the pool's grace (8 frames), with no cut or resize; turning TAA off frees
/// every TAA pair; turning the lock back on makes it again.
#[test]
fn a_live_taa_toggle_frees_its_history() {
    let mut stack = manual(10.0);
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    rig.render(4, 1.0 / 60.0);
    let held = |rig: &Rig| {
        rig.r
            .pool()
            .history_bytes()
            .into_keys()
            .filter(|n| n.starts_with("post.taa"))
            .collect::<Vec<_>>()
    };
    assert_eq!(held(&rig).len(), 3, "{:?}", held(&rig));
    assert!(held(&rig).contains(&TAA_LOCK.to_string()));
    rig.post
        .update(|s| assert!(s.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Bool(false))));
    rig.render(10, 1.0 / 60.0);
    assert!(
        !held(&rig).contains(&TAA_LOCK.to_string()),
        "{:?}",
        held(&rig)
    );
    assert_eq!(held(&rig).len(), 2);
    rig.post
        .update(|s| assert!(s.apply_setting(TAA_LOCK_NATIVE, &SettingValue::Bool(true))));
    rig.render(1, 1.0 / 60.0);
    assert!(held(&rig).contains(&TAA_LOCK.to_string()));
    rig.post.update(|s| s.taa.enabled = false);
    rig.render(10, 1.0 / 60.0);
    assert!(held(&rig).is_empty(), "{:?}", held(&rig));
}

#[test]
fn scale_one_matches_native_taa() {
    let mut stack = manual(10.0);
    stack.taa.enabled = true;
    let mut scaled = stack.clone();
    assert!(scaled.apply_setting("r.post.scale", &SettingValue::Float(1.0)));
    let (Some((mut plain, _)), Some((mut one, _))) = (taa_rig(stack), taa_rig(scaled)) else {
        return;
    };
    plain.render(16, 1.0 / 60.0);
    one.render(16, 1.0 / 60.0);
    assert_eq!(
        plain.read(Stage::Final),
        one.read(Stage::Final),
        "a scale of 1 is the native path"
    );
    let json = one.r.graph_json().expect("graph").to_string();
    for (name, desc) in graph_textures(&json) {
        if !name.contains("bloom") {
            assert!(desc.starts_with("64x64"), "{name} is {desc}");
        }
    }
    assert!(
        !json.contains("post.upscaled"),
        "no upscale pass at native size"
    );
    // The hook does not answer at 1, and jitter cycles through the base 8 phases.
    let mut feature = PostFeature::new();
    feature.handle().set_stack(one.post.stack());
    let v = view();
    assert_eq!(feature.render_scale(&v, 0), None);
    assert_eq!(phases(&mut feature, &v), 8);
}

/// Each texture in the graph JSON with its description, which starts with its size.
fn graph_textures(json: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(start) = rest.find("\"name\":\"") {
        rest = &rest[start + 8..];
        let name = rest[..rest.find('"').unwrap()].to_string();
        let Some(desc) = rest.find("\"desc\":\"") else {
            break;
        };
        let next_name = rest.find("\"name\":\"").unwrap_or(usize::MAX);
        if desc < next_name {
            let d = &rest[desc + 8..];
            let d = &d[..d.find('"').unwrap()];
            // Textures start with their size; buffers and imports do not.
            if d.split(' ').next().is_some_and(|size| {
                size.split_once('x')
                    .is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok())
            }) {
                out.push((name, d.to_string()));
            }
        }
    }
    out
}

/// How many distinct jitter offsets the feature cycles through for `view`.
fn phases(feature: &mut PostFeature, view: &View) -> usize {
    let mut seen: Vec<[u32; 2]> = (0..128)
        .filter_map(|frame| feature.jitter(view, frame))
        .map(|j| j.map(f32::to_bits))
        .collect();
    seen.sort_unstable();
    seen.dedup();
    seen.len()
}

#[test]
fn jitter_phases_follow_the_render_scale() {
    let mut feature = PostFeature::new();
    let mut stack = PostStack::default();
    stack.taa.enabled = true;
    feature.handle().set_stack(stack);
    let mut v = view();
    v.width = 43;
    v.height = 43;
    // 64 to 43 is a ratio of 0.67: ceil(8 / 0.67²) = 18.
    assert_eq!(phases(&mut feature, &v), 18);
}

// The bounds are the lavapipe measurements (in the comments) plus about 30%; a person confirms
// them at review. The delegated Decision Maker (an agent) tightened those POST-39 improved. The
// spec's ceilings are 0.08 mean FLIP at 67% and 0.10 (proposed) at 50%.

#[test]
fn taau_quality_at_67_percent() {
    // Warm up for twice the 18 phases.
    let Some((wires, wires_bilinear)) = upscale_scores(Scene::ThinWires, 0.67, 36) else {
        return;
    };
    assert!(wires.flip <= 0.020, "{wires:?}"); // 0.0168 (POST-39)
    assert!(
        wires.flip <= 0.8 * wires_bilinear.flip,
        "{wires:?} {wires_bilinear:?}"
    ); // 0.46x (0.38x before POST-23)
       // The bilinear fallback has no jitter, so with a still camera it never flickers.
    assert!(wires.temporal <= 0.002, "{wires:?}"); // 0.0016 (POST-23; 0.0008 before)
    let Some((pan, pan_bilinear)) = upscale_scores(Scene::Pan, 0.67, 36) else {
        return;
    };
    assert!(pan.flip <= 0.034, "{pan:?}"); // 0.0261 (POST-39; 0.0293 before)
    assert!(
        pan.flip <= 0.8 * pan_bilinear.flip,
        "{pan:?} {pan_bilinear:?}"
    ); // 0.74x (0.68x before POST-23)
    assert!(
        pan.temporal <= 0.8 * pan_bilinear.temporal,
        "{pan:?} {pan_bilinear:?}"
    ); // 0.77x (0.70x before POST-23)
}

#[test]
fn taau_quality_at_50_percent() {
    // Warm up for twice the 32 phases.
    let Some((wires, wires_bilinear)) = upscale_scores(Scene::ThinWires, 0.5, 64) else {
        return;
    };
    assert!(wires.flip <= 0.030, "{wires:?}"); // 0.0230 (POST-39; 0.0307 before)
    assert!(
        wires.flip <= 0.8 * wires_bilinear.flip,
        "{wires:?} {wires_bilinear:?}"
    ); // 0.56x (0.49x before POST-23)
       // 0.0025 with the compact colour history (POST-23; 0.0009 before), plus about 30% for a
       // person to re-approve.
    assert!(wires.temporal <= 0.0033, "{wires:?}");
    let Some((pan, pan_bilinear)) = upscale_scores(Scene::Pan, 0.5, 64) else {
        return;
    };
    assert!(pan.flip <= 0.037, "{pan:?}"); // 0.0287 (POST-39; 0.0399 before)
    assert!(
        pan.flip <= 0.8 * pan_bilinear.flip,
        "{pan:?} {pan_bilinear:?}"
    ); // 0.74x (0.65x before POST-23)
    assert!(
        pan.temporal <= 0.8 * pan_bilinear.temporal,
        "{pan:?} {pan_bilinear:?}"
    ); // 0.69x (0.54x before POST-23)
}

/// How dotted the upright edges of [`Scene::Posts`] are: over the pixels on an edge, the mean of
/// how far each stands out from the pixels above and below it, counted only where its two
/// neighbours along the edge stand out the other way. A smooth edge, or the one step of a
/// slightly turned one, scores 0; a row of light and dark dots scores their contrast.
fn edge_dots(image: &Image8) -> f32 {
    let at = |x: u32, y: u32| luma8(image, (y * OUT + x) as usize);
    let out = |x: u32, y: u32| at(x, y) - 0.5 * (at(x, y - 1) + at(x, y + 1));
    let (mut sum, mut count) = (0.0f32, 0u32);
    for y in 2..OUT - 2 {
        for x in 1..OUT - 1 {
            if (at(x - 1, y) - at(x + 1, y)).abs() < 0.1 {
                continue;
            }
            count += 1;
            let (above, here, below) = (out(x, y - 1), out(x, y), out(x, y + 1));
            if above * here < 0.0 && below * here < 0.0 {
                sum += above.abs().min(here.abs()).min(below.abs());
            }
        }
    }
    sum / count.max(1) as f32
}

/// POST-39: under render scale the edges of a bright post are smooth, not rows of dots. The bounds
/// are the lavapipe measurements (0.0055, 0.000_51 and 0.000_064) plus about 30%, set by the
/// delegated Decision Maker; before POST-39 the first two measured 0.0093 and 0.000_95.
#[test]
fn taau_draws_straight_edges_without_dots() {
    let Some(ev) = scene_exposure(Scene::Posts) else {
        return;
    };
    for (scale, most) in [(0.5, 0.0072), (0.67, 0.000_66), (1.0, 0.000_1)] {
        let mut stack = manual(ev);
        stack.taa.enabled = true;
        stack.upscale.scale = scale;
        let images = run(Scene::Posts, stack, OUT, 40, true).expect("a device");
        let dots = edge_dots(images.last().expect("a frame"));
        assert!(dots <= most, "{scale}: {dots}");
    }
}

/// The share of pixels that are single bright dots which should not be there: brighter than all
/// eight around them, and than the reference, each by more than 0.06 luma.
fn single_dots(images: &[Image8], goldens: &[Image8]) -> f32 {
    let at = |image: &Image8, x: u32, y: u32| luma8(image, (y * OUT + x) as usize);
    let mut dots = 0u32;
    for (image, golden) in images.iter().zip(goldens) {
        for (x, y) in (1..OUT - 1).flat_map(|y| (1..OUT - 1).map(move |x| (x, y))) {
            let around = (y - 1..=y + 1)
                .flat_map(|v| (x - 1..=x + 1).map(move |u| (u, v)))
                .filter(|&other| other != (x, y))
                .map(|(u, v)| at(image, u, v))
                .fold(0.0, f32::max);
            let most = at(image, x, y) - 0.06;
            dots += u32::from(most > around && most > at(golden, x, y));
        }
    }
    dots as f32 / (images.len() as u32 * (OUT - 2) * (OUT - 2)) as f32
}

/// POST-47: a bright speck on ground just uncovered does not flash up as a single bright dot. The
/// bounds are the lavapipe measurements (0.039% of pixels at 0.5 and 0.012% at 0.67) plus about
/// 30%, set by the delegated Decision Maker; before POST-47 they were 0.104% and 0.043%.
#[test]
fn taau_shows_few_single_dots_on_uncovered_ground() {
    const FRAMES: u32 = 48;
    let Some(ev) = scene_exposure(Scene::Specks) else {
        return;
    };
    let size = OUT * SUPERSAMPLE;
    let goldens = run(Scene::Specks, manual(ev), size, FRAMES, false).expect("a device");
    for (scale, most) in [(0.5, 0.000_5), (0.67, 0.000_16)] {
        let mut stack = manual(ev);
        stack.taa.enabled = true;
        stack.upscale.scale = scale;
        let images = run(Scene::Specks, stack, OUT, FRAMES, true).expect("a device");
        let dots = single_dots(&images, &goldens);
        eprintln!("Specks at {scale}: {dots} {:?}", score(&images, &goldens));
        assert!(dots <= most, "{scale}: {dots}");
    }
}

/// POST-41: a leg that walks past leaves no trail on the floor it uncovers, whether it stands well
/// clear of the floor or close to it. The bounds are the lavapipe measurements (0.0330 mean FLIP at
/// 0.5 and 0.0360 at 0.67, 0.44% and 0.55% of pixels ghosted) plus about 15%, set by the delegated Decision Maker; before POST-41 they
/// were 0.0589 and 0.0554, 0.60% and 0.56%. FSR 1 measured 0.0756 and 0.0632.
#[test]
fn taau_leaves_no_trail_on_the_ground_a_walker_uncovers() {
    const FRAMES: u32 = 48;
    let Some(ev) = scene_exposure(Scene::Walkers) else {
        return;
    };
    let size = OUT * SUPERSAMPLE;
    let goldens = run(Scene::Walkers, manual(ev), size, FRAMES, false).expect("a device");
    for (scale, most, ghost) in [(0.5, 0.038, 0.0051), (0.67, 0.0415, 0.0064)] {
        let mut stack = manual(ev);
        stack.taa.enabled = true;
        stack.upscale.scale = scale;
        let images = run(Scene::Walkers, stack, OUT, FRAMES, true).expect("a device");
        let scores = score(&images, &goldens);
        eprintln!("Walkers at {scale}: {scores:?}");
        assert!(scores.flip <= most, "{scale}: {scores:?}");
        assert!(scores.ghost <= ghost, "{scale}: {scores:?}");
    }
}

#[test]
fn taau_does_not_trail_a_moving_thin_wire() {
    for (scale, frames) in [(0.67, 36), (0.5, 64)] {
        let Some((taau, bilinear)) = upscale_scores(Scene::MovingWire, scale, frames) else {
            return;
        };
        // The spec's ghosting bound; measured 0.0061 at 67% and 0.0039 at 50% (POST-23; 0.0069
        // and 0.0037 before).
        assert!(taau.ghost <= 0.01, "{scale}: {taau:?}");
        assert!(taau.flip < bilinear.flip, "{scale}: {taau:?} {bilinear:?}");
    }
}

// POST-34: TAAU at 33%, and TAAU, FSR 1 and the bilinear fallback scored on the same scenes, so
// POST-19's trigger and POST-10's evaluation have a standing measure. The bounds are lavapipe
// measurements (in the comments) plus about 30%; a person confirms them on a real GPU (VER-23).

/// One scene at one scale, every upscaler against the same supersampled reference.
#[derive(Clone, Copy, Debug)]
struct Compared {
    taau: Scores,
    /// FSR 1 (TAA at the render size, then EASU and RCAS), asked for the same scale.
    fsr: Scores,
    bilinear: Scores,
}

/// Renders `scene`'s supersampled reference once and scores TAAU, `fsr` and bilinear against it
/// at `scale` after `frames` frames.
fn compare_upscalers(scene: Scene, scale: f32, frames: u32) -> Option<Compared> {
    let ev = scene_exposure(scene)?;
    let goldens = run(scene, manual(ev), OUT * SUPERSAMPLE, frames, false)?;
    let scores = |taa: bool, upscaler: &str, scale: f32| -> Option<Scores> {
        let mut stack = manual(ev);
        stack.taa.enabled = taa;
        stack.upscale.scale = scale;
        let name = SettingValue::Text(upscaler.into());
        assert!(stack.apply_setting("r.post.upscaler", &name));
        Some(score(&run(scene, stack, OUT, frames, true)?, &goldens))
    };
    let compared = Compared {
        taau: scores(true, "taau", scale)?,
        fsr: scores(true, "fsr", scale)?,
        bilinear: scores(false, "taau", scale)?,
    };
    eprintln!("{scene:?} at {scale}: {compared:?}");
    Some(compared)
}

/// The comparison as a table, one row a scene and scale: mean FLIP, then the ghost share.
fn print_table(rows: &[(Scene, f32, Compared)]) {
    eprintln!("| Scene | Scale | TAAU | FSR 1 | Bilinear |");
    eprintln!("|---|---|---|---|---|");
    for (scene, scale, c) in rows {
        let cell = |s: &Scores| format!("{:.4}, ghost {:.2}%", s.flip, s.ghost * 100.0);
        let fsr = cell(&c.fsr);
        eprintln!(
            "| {scene:?} | {:.0}% | {} | {fsr} | {} |",
            scale * 100.0,
            cell(&c.taau),
            cell(&c.bilinear)
        );
    }
}

#[test]
fn taau_quality_at_33_percent() {
    // Warm up for twice the 32 phases (the most there are: four times the base).
    let mut rows = Vec::new();
    for scene in [Scene::ThinWires, Scene::Pan, Scene::MovingWire] {
        let Some(c) = compare_upscalers(scene, 0.33, 64) else {
            return;
        };
        rows.push((scene, 0.33, c));
    }
    print_table(&rows);
    let [(_, _, wires), (_, _, pan), (_, _, moving)] = rows[..] else {
        unreachable!("three scenes")
    };
    assert!(wires.taau.flip <= TAAU_33_WIRES_FLIP, "{wires:?}");
    assert!(wires.taau.flip <= 0.8 * wires.bilinear.flip, "{wires:?}"); // 0.28x
    assert!(pan.taau.flip <= TAAU_33_PAN_FLIP, "{pan:?}");
    assert!(pan.taau.flip <= 0.8 * pan.bilinear.flip, "{pan:?}"); // 0.46x
                                                                  // The spec's ghosting bound; measured 0.74%.
    assert!(moving.taau.ghost <= 0.01, "{moving:?}");
    // FSR 1 past the two times it is made for: little worse than at 50% (POST-45).
    assert!(wires.fsr.flip <= FSR_33_WIRES_FLIP, "{wires:?}");
    assert!(wires.fsr.flip <= 0.8 * wires.bilinear.flip, "{wires:?}"); // 0.40x
    assert!(pan.fsr.flip <= FSR_33_PAN_FLIP, "{pan:?}");
    assert!(pan.fsr.flip <= 0.8 * pan.bilinear.flip, "{pan:?}"); // 0.57x
    assert!(moving.fsr.ghost <= 0.01, "{moving:?}"); // 0.78%
                                                     // Not better than bilinear here (0.0087 against 0.0085): a moving feature thinner than a
                                                     // render pixel fades in TAAU, the known thin-feature limit, and at 33% the wire is a sixth
                                                     // of a render pixel wide.
    assert!(moving.taau.flip <= 1.1 * moving.bilinear.flip, "{moving:?}");
}

#[test]
fn upscalers_compared_on_the_quality_scenes() {
    let mut rows = Vec::new();
    // Twice each scale's jitter phases (18 and 32).
    for (scale, frames) in [(0.67, 36), (0.5, 64)] {
        for scene in [Scene::ThinWires, Scene::Pan, Scene::MovingWire] {
            let Some(c) = compare_upscalers(scene, scale, frames) else {
                return;
            };
            rows.push((scene, scale, c));
        }
    }
    print_table(&rows);
    for (scene, scale, c) in &rows {
        let (fsr, bilinear) = (c.fsr, c.bilinear);
        match scene {
            Scene::ThinWires
            | Scene::PaintedLines
            | Scene::Pan
            | Scene::Posts
            | Scene::Walkers
            | Scene::Specks => {
                let bound = match (scene, *scale == 0.67) {
                    (Scene::ThinWires, true) => FSR_67_WIRES_FLIP,
                    (Scene::ThinWires, false) => FSR_50_WIRES_FLIP,
                    (_, true) => FSR_67_PAN_FLIP,
                    (_, false) => FSR_50_PAN_FLIP,
                };
                assert!(fsr.flip <= bound, "{scene:?} at {scale}: {c:?}");
                assert!(
                    fsr.flip <= 0.8 * bilinear.flip,
                    "{scene:?} at {scale}: {c:?}"
                );
            }
            // The spec's ghosting bound; measured 0.73% at 67% and 0.27% at 50%. Its FLIP is
            // not bounded against bilinear: at 50% FSR 1 scores worse than bilinear on the
            // moving wire (0.0129 against 0.0084), recorded in POST-34 for a person to weigh.
            Scene::MovingWire => assert!(fsr.ghost <= 0.01, "{scale}: {c:?}"),
        }
    }
}

// TAAU at 33%: thin wires 0.0248 and pan 0.0358 (POST-39; 0.0434 and 0.0422 before). The spec sets no ceiling at 33%; both
// stay under its 0.10 one at 50%.
const TAAU_33_WIRES_FLIP: f32 = 0.032;
const TAAU_33_PAN_FLIP: f32 = 0.047;
// FSR 1, TAA at the render size: thin wires 0.0178 at 67% and 0.0336 at 50%, pan 0.0298 and
// 0.0404 (POST-34). TAAU measured 0.0159, 0.0246, 0.0289 and 0.0332 in the same runs.
const FSR_67_WIRES_FLIP: f32 = 0.023;
const FSR_50_WIRES_FLIP: f32 = 0.044;
const FSR_67_PAN_FLIP: f32 = 0.039;
const FSR_50_PAN_FLIP: f32 = 0.053;
// At 33%, thin wires 0.0347 and pan 0.0447 (POST-45).
const FSR_33_WIRES_FLIP: f32 = 0.045;
const FSR_33_PAN_FLIP: f32 = 0.058;

#[test]
fn competitive_floor_holds_on_render_scale() {
    let mut stack = PostStack::default();
    stack.upscale.scale = 0.5;
    stack.set_profile(PostProfile::Competitive);
    assert_eq!(stack.upscale.scale, 0.67, "pulled up to the floor");
    let err = stack
        .try_setting("r.post.scale", &SettingValue::Float(0.5))
        .unwrap_err();
    assert_eq!(err.key, "r.post.scale");
    assert!(stack
        .try_setting("r.post.scale", &SettingValue::Float(0.67))
        .is_ok());
    let mut calm = stack.clone();
    calm.set_reduced_motion(true);
    assert!(calm
        .try_setting("r.post.scale", &SettingValue::Float(0.5))
        .is_err());
    assert!(calm
        .rules
        .as_ref()
        .is_some_and(|r| r.keys().contains(&"r.post.drs_min_scale")));
    assert!(stack.apply_setting("r.post.scale", &SettingValue::Float(0.8)));
    assert_eq!(stack.upscale.scale, 0.8);
    // The hook answers the floor, never less.
    let mut feature = PostFeature::new();
    let mut floor = stack.clone();
    floor.upscale.scale = 0.2;
    floor.enforce();
    feature.handle().set_stack(floor);
    assert_eq!(feature.render_scale(&view(), 0), Some(0.67));
    // On the GPU the scene renders at the floor, not below it.
    let Some(mut rig) = Rig::new(false, stack) else {
        return;
    };
    let applied = rig.r.apply_settings(&|key| match key {
        "r.post.scale" => Some(SettingValue::Float(0.4)),
        _ => None,
    });
    assert!(!applied.iter().any(|k| k == "r.post.scale"), "{applied:?}");
    let v = View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, OUT, OUT)
        .looking_at(at(0.0, 0.0, -1.0));
    rig.render_view(&v, 1, 1.0 / 60.0);
    let json = rig.r.graph_json().expect("graph").to_string();
    assert!(
        json.contains("\"name\":\"view0/scene.hdr\",\"desc\":\"102x102"),
        "{json}"
    );
}

/// Mean over pixels of the spread (largest less smallest) of each pixel's luma across `images`.
fn luma_spread(images: &[Image8]) -> f32 {
    let pixels = (OUT * OUT) as usize;
    let mut sum = 0.0f64;
    for i in 0..pixels {
        let lumas = images.iter().map(|image| luma8(image, i));
        let (lo, hi) = lumas.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        sum += f64::from(hi - lo);
    }
    (sum / pixels as f64) as f32
}

// Native TAA runs the nearer-surface rule and the thin-feature lock too (POST-14). The bounds are
// the lavapipe measurements in the comments plus about 30%; a person confirms them at review.

#[test]
fn native_taa_keeps_thin_wires_stable() {
    // The spec's temporal-stability test: a still camera, 30 frames to settle, then the spread
    // of each pixel's luminance over the next frames.
    let frames = 30 + SCORED;
    let Some(ev) = scene_exposure(Scene::ThinWires) else {
        return;
    };
    let Some(goldens) = run(
        Scene::ThinWires,
        manual(ev),
        OUT * SUPERSAMPLE,
        frames,
        false,
    ) else {
        return;
    };
    let mut stack = manual(ev);
    stack.taa.enabled = true;
    let Some(images) = run(Scene::ThinWires, stack, OUT, frames, true) else {
        return;
    };
    let scores = score(&images, &goldens);
    let spread = luma_spread(&images);
    eprintln!("native thin wires: {scores:?}, luma spread {spread}");
    assert!(scores.flip <= NATIVE_WIRES_FLIP, "{scores:?}");
    assert!(scores.temporal <= NATIVE_WIRES_TEMPORAL, "{scores:?}");
    assert!(spread <= NATIVE_WIRES_SPREAD, "{spread}");
}

/// POST-38: lines painted on a wall keep the thin-feature lock, though no depth tells them from it.
#[test]
fn taa_keeps_thin_painted_lines() {
    // Measured on lavapipe: 0.0137 at full scale and 0.0174 at half; 0.0270 and 0.0339 where only
    // depth marks a thin feature.
    for (scale, frames, bound) in [(1.0, 30 + SCORED, 0.018), (0.5, 64, 0.023)] {
        let Some((taa, plain)) = upscale_scores(Scene::PaintedLines, scale, frames) else {
            return;
        };
        assert!(taa.flip <= bound, "{scale}: {taa:?}");
        assert!(taa.flip < plain.flip, "{scale}: {taa:?} {plain:?}");
    }
}

#[test]
fn native_taa_does_not_trail_a_moving_thin_wire() {
    let Some((taa, plain)) = upscale_scores(Scene::MovingWire, 1.0, 36) else {
        return;
    };
    assert!(taa.ghost <= NATIVE_MOVING_GHOST, "{taa:?}");
    assert!(taa.flip <= NATIVE_MOVING_FLIP, "{taa:?}");
    // No worse than no anti-aliasing to within 5%: the compact colour history's rounding
    // (POST-23) costs a moving wire 0.0075 FLIP against 0.0073 without TAA (0.0070 before), for
    // a person to re-approve.
    assert!(taa.flip <= 1.05 * plain.flip, "{taa:?} {plain:?}");
}

#[test]
fn native_taa_pan_stays_within_its_bound() {
    let Some((taa, plain)) = upscale_scores(Scene::Pan, 1.0, 36) else {
        return;
    };
    assert!(taa.flip <= NATIVE_PAN_FLIP, "{taa:?}");
    assert!(taa.flip < plain.flip, "{taa:?} {plain:?}");
}

/// Writes `post.reactive_mask` before post: `value` in the left half of the view, 0 in the
/// right.
struct ReactiveMask {
    value: Arc<Mutex<f32>>,
    texture: Option<Texture>,
    written: Option<f32>,
}

impl RenderFeature for ReactiveMask {
    fn name(&self) -> &'static str {
        "test.reactive_mask"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.reactive_mask",
            OUT,
            OUT,
            Format::Rgba16Float,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let value = *self.value.lock().unwrap();
        if let (Some(texture), true) = (self.texture, self.written != Some(value)) {
            let bytes: Vec<u8> = (0..OUT * OUT)
                .flat_map(|i| {
                    let r = if i % OUT < OUT / 2 { value } else { 0.0 };
                    [r, 0.0, 0.0, 1.0].map(|v| euc_rhi::f32_to_f16(v).to_le_bytes())
                })
                .flatten()
                .collect();
            ctx.device
                .write_texture(texture, &TextureRegion::full(OUT, OUT), &bytes, None)?;
            self.written = Some(value);
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(source) = self.texture else { return };
        let mask = graph.create_texture(
            euc_post::REACTIVE_MASK,
            GraphTextureDesc::new(OUT, OUT, Format::Rgba16Float),
        );
        graph.add_pass(
            "test.reactive_mask",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let target = pass.write_texture(mask, TextureWrite::Copy);
                Box::new(move |ctx| {
                    if let Some(dst) = ctx.texture(target) {
                        let region = TextureRegion::full(OUT, OUT);
                        ctx.encoder.copy_texture(source, &region, dst, &region);
                    }
                })
            },
        );
    }
}

#[test]
fn the_reactive_mask_ends_thin_feature_locks() {
    let Some(ev) = scene_exposure(Scene::ThinWires) else {
        return;
    };
    let value = Arc::new(Mutex::new(0.0f32));
    let lock_out = AuxCopy::default();
    let mut stack = manual(ev);
    stack.taa.enabled = true;
    let Some(mut rig) = Rig::with_features(
        false,
        stack,
        vec![Box::new(ReactiveMask {
            value: value.clone(),
            texture: None,
            written: None,
        })],
        vec![Box::new(AuxReadback::aux(lock_out.clone()))],
    ) else {
        return;
    };
    let movers = Scene::ThinWires.build(&mut rig);
    let v = Scene::ThinWires.pose(&mut rig, &movers, OUT, 0);
    let locked = |rig: &Rig| -> (usize, usize) {
        let texture = lock_out.lock().unwrap().expect("readback texture");
        let texels = rig.r.device().read_texture_f32(texture).expect("lock");
        let half = |left: bool| {
            texels
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    (*i as u32 % OUT < OUT / 2) == left
                        && euc_post::taa_history_decode(t[1]).1 > 0.0
                })
                .count()
        };
        (half(true), half(false))
    };
    // With no mask, the wires lock pixels on both sides of the view.
    rig.render_view(&v, 16, 1.0 / 60.0);
    let (left, right) = locked(&rig);
    assert!(left > 0 && right > 0, "locks: {left} left, {right} right");
    // Masked on the left, the locks there end at once and none are set; the right keeps its own.
    *value.lock().unwrap() = 0.5;
    rig.render_view(&v, 1, 1.0 / 60.0);
    let (masked, kept) = locked(&rig);
    assert_eq!(masked, 0, "a lock survived the reactive mask");
    assert!(kept > 0);
    rig.render_view(&v, 8, 1.0 / 60.0);
    assert_eq!(locked(&rig).0, 0);
    // Without the mask they come back.
    *value.lock().unwrap() = 0.0;
    rig.render_view(&v, 8, 1.0 / 60.0);
    assert!(locked(&rig).0 > 0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// Measured on lavapipe with the compact colour history (POST-23): thin wires FLIP 0.0186,
// flicker 0.0013 and luma spread 0.0040; moving wire FLIP 0.0075 with 0.44% ghosted pixels; pan
// FLIP 0.0228. With the Rgba16Float history (POST-14 to POST-22) they were 0.0157, 0.00067 and
// 0.0021; 0.0070 and 0.54%; 0.0207 (the probe before POST-14 measured 0.0285 and 0.0066
// flicker). The flicker and spread bounds are the POST-23 measurements plus about 30%, for a
// person to re-approve.
const NATIVE_WIRES_FLIP: f32 = 0.020;
const NATIVE_WIRES_TEMPORAL: f32 = 0.0017;
const NATIVE_WIRES_SPREAD: f32 = 0.0052;
// The spec's ghosting bound.
const NATIVE_MOVING_GHOST: f32 = 0.01;
const NATIVE_MOVING_FLIP: f32 = 0.0091;
const NATIVE_PAN_FLIP: f32 = 0.027;

// ---------------------------------------------------------------------------------------------
// Camera effects (POST-07): depth of field, motion blur and the lens effects. Each test checks
// measured properties of the image, not a stored picture; the bounds are lavapipe measurements
// with a margin, for a person to confirm at review.

/// A fast portrait lens, so a 64 pixel view shows a clear circle of confusion.
fn dof_stack(focus_m: f32, aperture_f: f32) -> PostStack {
    let mut stack = manual(3.0);
    stack.dof.enabled = true;
    stack.dof.focus_distance_m = focus_m;
    stack.dof.camera = PhysicalCamera {
        aperture_f,
        focal_length_mm: 85.0,
        sensor_mm: [36.0, 24.0],
        ..PhysicalCamera::default()
    };
    stack.dof.max_coc = 0.25;
    stack
}

const DOF_NEAR_M: f32 = 2.0;
const DOF_FAR_M: f32 = 20.0;

/// A box whose front face is `DOF_NEAR_M` away over the left half of the view, and a wall
/// `DOF_FAR_M` away behind everything. Colour comes from [`Rig::show`]; these give the depth.
fn dof_rig(stack: PostStack) -> Option<Rig> {
    let mut rig = Rig::new(true, stack)?;
    rig.add_box(
        Vec3::new(0.0, 0.0, -DOF_FAR_M - 0.5),
        Vec3::new(200.0, 200.0, 1.0),
        0.5,
    );
    rig.add_box(
        Vec3::new(-10.0, 0.0, -DOF_NEAR_M - 0.5),
        Vec3::new(20.0, 40.0, 1.0),
        0.5,
    );
    Some(rig)
}

/// Stripes two pixels wide, so a blur of a few pixels flattens them.
fn stripes(x: u32, _y: u32) -> [f32; 3] {
    if x % 4 < 2 {
        [1.0; 3]
    } else {
        [0.0; 3]
    }
}

/// How much of the stripes' contrast is left in columns `x0..x1` (rows 20 to 44): 1 for the
/// stripes as drawn, 0 for flat grey.
fn stripe_contrast(image: &[[f32; 4]], x0: u32, x1: u32) -> f32 {
    let mut sum = 0.0;
    let mut n = 0.0;
    for y in 20..44 {
        for x in x0..x1 {
            sum += (px(image, x, y)[1] - px(image, x + 2, y)[1]).abs();
            n += 1.0;
        }
    }
    sum / n
}

fn mean_green(image: &[[f32; 4]], x0: u32, x1: u32) -> f32 {
    let mut sum = 0.0;
    for y in 20..44 {
        for x in x0..x1 {
            sum += px(image, x, y)[1];
        }
    }
    sum / ((x1 - x0) * 24) as f32
}

fn dof_image(stack: PostStack, pattern: fn(u32, u32) -> [f32; 3]) -> Option<Vec<[f32; 4]>> {
    let mut rig = dof_rig(stack)?;
    rig.show(pattern);
    rig.render(1, 1.0 / 60.0);
    Some(rig.read(Stage::PreGrade))
}

// Lavapipe: 1.000 in focus on either side; 0.030 (the wall) and 0.017 (the box) out of focus at
// f/1.2.
const DOF_SHARP_CONTRAST: f32 = 0.98;
const DOF_BLURRED_CONTRAST: f32 = 0.08;

#[test]
fn dof_blurs_what_is_out_of_focus_and_keeps_the_focus_plane() {
    // Focused on the near box: the box's stripes are untouched and the wall's are flattened.
    let Some(near) = dof_image(dof_stack(DOF_NEAR_M, 1.2), stripes) else {
        return;
    };
    let (box_c, wall_c) = (
        stripe_contrast(&near, 6, 22),
        stripe_contrast(&near, 40, 56),
    );
    assert!(box_c > DOF_SHARP_CONTRAST, "box in focus {box_c}");
    assert!(wall_c < DOF_BLURRED_CONTRAST, "wall out of focus {wall_c}");
    // The blur keeps the wall's mean: stripes become grey, not darker or brighter.
    let wall_mean = mean_green(&near, 40, 56);
    assert!((wall_mean - 0.5).abs() < 0.06, "{wall_mean}");
    // Focused on the wall: the other way round.
    let far = dof_image(dof_stack(DOF_FAR_M, 1.2), stripes).unwrap();
    let (box_c, wall_c) = (stripe_contrast(&far, 6, 22), stripe_contrast(&far, 40, 56));
    assert!(box_c < DOF_BLURRED_CONTRAST, "box out of focus {box_c}");
    assert!(wall_c > DOF_SHARP_CONTRAST, "wall in focus {wall_c}");
    // Off: the image is the source, texel for texel.
    let mut off = dof_stack(DOF_NEAR_M, 1.2);
    off.dof.enabled = false;
    let off = dof_image(off, stripes).unwrap();
    for (i, p) in off.iter().enumerate() {
        let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
        assert_eq!(p[1], stripes(x, y)[1], "({x}, {y})");
    }
}

#[test]
fn dof_blur_follows_the_aperture_and_every_quality_blurs() {
    // A smaller aperture (a larger f-number) leaves more of the wall's stripes.
    let mut contrasts = Vec::new();
    for f in [1.2, 2.8, 8.0] {
        let Some(image) = dof_image(dof_stack(DOF_NEAR_M, f), stripes) else {
            return;
        };
        contrasts.push(stripe_contrast(&image, 40, 56));
    }
    assert!(
        contrasts[0] + 0.1 < contrasts[1] && contrasts[1] + 0.1 < contrasts[2],
        "{contrasts:?}"
    );
    assert!(contrasts[2] > 0.8, "f/8 is nearly sharp: {contrasts:?}");
    // One ring, two rings, and three with bokeh weights: each flattens the stripes and keeps
    // their mean.
    for quality in [DofQuality::Gaussian, DofQuality::Gather, DofQuality::Bokeh] {
        let mut stack = dof_stack(DOF_NEAR_M, 1.2);
        stack.dof.quality = quality;
        let image = dof_image(stack, stripes).unwrap();
        let contrast = stripe_contrast(&image, 40, 56);
        let mean = mean_green(&image, 40, 56);
        assert!(contrast < DOF_GAUSSIAN_CONTRAST, "{quality:?} {contrast}");
        assert!((mean - 0.5).abs() < 0.08, "{quality:?} mean {mean}");
    }
}

// Lavapipe: one ring leaves 0.064 of the contrast, two 0.030 and three with bokeh weights 0.012;
// f/1.2, f/2.8 and f/8 leave 0.030, 0.238 and 0.996.
const DOF_GAUSSIAN_CONTRAST: f32 = 0.12;

/// The left half (the near box) bright, the wall black.
fn bright_box(x: u32, _y: u32) -> [f32; 3] {
    if x < SIZE / 2 {
        [1.0; 3]
    } else {
        [0.0; 3]
    }
}

#[test]
fn dof_spreads_a_blurred_foreground_but_not_a_sharp_one() {
    // In focus, the bright box stays inside its edge: two pixels into the blurred wall there
    // is none of it. (The first wall pixel shares a half-resolution texel's filter with it.)
    let Some(sharp) = dof_image(dof_stack(DOF_NEAR_M, 1.2), bright_box) else {
        return;
    };
    for x in 34..SIZE {
        assert!(
            px(&sharp, x, 32)[1] < 0.02,
            "x {x}: {}",
            px(&sharp, x, 32)[1]
        );
    }
    assert_eq!(px(&sharp, 20, 32)[1], 1.0, "the box itself is untouched");
    // Out of focus, its blur spreads over the sharp wall behind it, and only as far as its
    // circle of confusion (about 3.6 pixels of radius here).
    let soft = dof_image(dof_stack(DOF_FAR_M, 1.2), bright_box).unwrap();
    // Lavapipe: 0.59 one pixel past the edge, 0.71 one pixel inside it.
    let spread = px(&soft, 33, 32)[1];
    assert!(spread > 0.3, "{spread}");
    for x in 40..SIZE {
        assert!(px(&soft, x, 32)[1] < 0.02, "x {x}: {}", px(&soft, x, 32)[1]);
    }
    // And the box's own edge is soft: a few pixels inside it is no longer full.
    let inside = px(&soft, 30, 32)[1];
    assert!(inside < 0.95 && inside > 0.4, "{inside}");
}

/// A dark wall and a bright box in front of it; returns the rig and the box.
fn motion_rig(stack: PostStack) -> Option<(Rig, InstanceId)> {
    let mut rig = Rig::new(false, stack)?;
    rig.add_box(Vec3::new(0.0, 0.0, -10.5), Vec3::new(60.0, 60.0, 1.0), 0.02);
    let cube = rig.add_box(Vec3::new(-1.5, 0.0, -8.0), MOTION_BOX, 0.9);
    Some((rig, cube))
}

const MOTION_BOX: Vec3 = Vec3::new(2.0, 2.0, 0.2);
/// World units the box moves a frame: about 8 output pixels at its depth.
const MOTION_STEP: f64 = 1.08;

fn motion_stack(shutter_angle_deg: f32) -> PostStack {
    let mut stack = quiet();
    stack.motion_blur.enabled = true;
    stack.motion_blur.shutter_angle_deg = shutter_angle_deg;
    stack.motion_blur.max_blur = 0.25;
    stack.motion_blur.samples = 16;
    stack
}

/// Renders the box at rest and then one frame after a step to the right (or with no step);
/// returns the second frame before grading.
fn moved_frame(stack: PostStack, step: f64) -> Option<Vec<[f32; 4]>> {
    let (mut rig, cube) = motion_rig(stack)?;
    rig.render(1, 1.0 / 60.0);
    rig.r
        .scene_mut()
        .set_transform(cube, at(-1.5 + step, 0.0, -8.0), Quat::IDENTITY, MOTION_BOX)
        .expect("box");
    rig.render(1, 1.0 / 60.0);
    Some(rig.read(Stage::PreGrade))
}

/// Pixels along a line whose green is between the darkest and brightest of the line, by more
/// than a tenth of their difference: the width of its soft edges.
fn soft_pixels(values: &[f32]) -> usize {
    let lo = values.iter().copied().fold(f32::MAX, f32::min);
    let hi = values.iter().copied().fold(f32::MIN, f32::max);
    let band = (hi - lo) * 0.1;
    values
        .iter()
        .filter(|v| **v > lo + band && **v < hi - band)
        .count()
}

fn row(image: &[[f32; 4]], y: u32) -> Vec<f32> {
    (0..SIZE).map(|x| px(image, x, y)[1]).collect()
}

fn column(image: &[[f32; 4]], x: u32) -> Vec<f32> {
    (0..SIZE).map(|y| px(image, x, y)[1]).collect()
}

/// The column through the middle of the bright box in `image`'s middle row.
fn box_centre(image: &[[f32; 4]]) -> u32 {
    let r = row(image, SIZE / 2);
    let hi = r.iter().copied().fold(f32::MIN, f32::max);
    let lit: Vec<u32> = (0..SIZE).filter(|x| r[*x as usize] > hi * 0.9).collect();
    (lit[0] + lit[lit.len() - 1]) / 2
}

#[test]
fn motion_blur_smears_along_the_motion_only() {
    let mut off = motion_stack(360.0);
    off.motion_blur.enabled = false;
    let Some(sharp) = moved_frame(off, MOTION_STEP) else {
        return;
    };
    let blurred = moved_frame(motion_stack(360.0), MOTION_STEP).unwrap();
    // Along the motion the box's two edges go from hard to several pixels wide each.
    let (hard, soft) = (
        soft_pixels(&row(&sharp, SIZE / 2)),
        soft_pixels(&row(&blurred, SIZE / 2)),
    );
    // Lavapipe: 0 soft pixels without blur, 8 by the tenth-of-the-range measure with it (the
    // ramps are about 8 pixels long at each edge).
    assert!(hard <= 2, "without blur the edges are hard: {hard}");
    assert!(soft >= 6, "with blur they are soft: {soft}");
    // Across the motion (the box's top and bottom edges) nothing changes.
    let x = box_centre(&sharp);
    // (To a half-float step: the blur pass writes the texel through another target.)
    for (y, (a, b)) in column(&sharp, x)
        .iter()
        .zip(column(&blurred, x))
        .enumerate()
    {
        assert!((a - b).abs() < 1e-3, "column {x}, row {y}: {a} against {b}");
    }
    // The blur moves light and makes little: a bright box smeared over a dark wall gains 11%
    // at a fully open shutter on lavapipe (the gather weighs a nearer tap by its own motion),
    // 4% at 180 degrees.
    let total = |image: &[[f32; 4]]| image.iter().map(|p| p[1]).sum::<f32>();
    let (a, b) = (total(&sharp), total(&blurred));
    assert!((a - b).abs() < 0.15 * a, "{a} {b}");
}

#[test]
fn motion_blur_follows_the_shutter_and_leaves_a_still_scene_alone() {
    let width = |angle: f32| {
        moved_frame(motion_stack(angle), MOTION_STEP).map(|i| soft_pixels(&row(&i, SIZE / 2)))
    };
    let Some(full) = width(360.0) else { return };
    let half = width(180.0).unwrap();
    let closed = width(0.0).unwrap();
    assert!(
        closed <= 2 && closed < half && half < full,
        "{closed} {half} {full}"
    );
    // Nothing moved: the image is the unblurred one, texel for texel.
    let mut off = motion_stack(360.0);
    off.motion_blur.enabled = false;
    let still_off = moved_frame(off, 0.0).unwrap();
    let still_on = moved_frame(motion_stack(360.0), 0.0).unwrap();
    assert_eq!(still_off, still_on);
    // Objects' share turned off: the moving box is not blurred either.
    let mut camera_only = motion_stack(360.0);
    camera_only.motion_blur.object_scale = 0.0;
    let moved = moved_frame(camera_only, MOTION_STEP).unwrap();
    assert!(soft_pixels(&row(&moved, SIZE / 2)) <= 2);
}

#[test]
fn motion_blur_separates_the_cameras_motion_from_objects() {
    // The camera steps sideways past a still box.
    let pan = |stack: PostStack| -> Option<Vec<[f32; 4]>> {
        let (mut rig, _) = motion_rig(stack)?;
        let v = |x: f64| {
            View::perspective(ViewId(0), at(x, 0.0, 0.0), 1.0, SIZE, SIZE)
                .looking_at(at(x, 0.0, -1.0))
        };
        rig.render_view(&v(0.0), 1, 1.0 / 60.0);
        rig.render_view(&v(-MOTION_STEP), 1, 1.0 / 60.0);
        Some(rig.read(Stage::PreGrade))
    };
    let mut off = motion_stack(360.0);
    off.motion_blur.enabled = false;
    let Some(sharp) = pan(off) else { return };
    let blurred = pan(motion_stack(360.0)).unwrap();
    assert!(soft_pixels(&row(&sharp, SIZE / 2)) <= 2);
    assert!(soft_pixels(&row(&blurred, SIZE / 2)) >= 6);
    // With the camera's share off, a still world under a moving camera is not blurred.
    let mut objects_only = motion_stack(360.0);
    objects_only.motion_blur.camera_scale = 0.0;
    let image = pan(objects_only).unwrap();
    assert!(soft_pixels(&row(&image, SIZE / 2)) <= 2);
}

fn lens_image(
    stack: PostStack,
    pattern: impl Fn(u32, u32) -> [f32; 3],
) -> Option<(Rig, Vec<[f32; 4]>)> {
    let mut rig = Rig::new(true, stack)?;
    rig.show(pattern);
    rig.render(1, 1.0 / 60.0);
    let image = rig.read(Stage::PreGrade);
    Some((rig, image))
}

#[test]
fn the_vignette_matches_its_cpu_reference() {
    let mut stack = manual(3.0);
    stack.lens.vignette = true;
    stack.lens.vignette_intensity = 0.6;
    let lens = stack.lens;
    let Some((_, image)) = lens_image(stack, |_, _| [2.0; 3]) else {
        return;
    };
    for (x, y) in [(32, 32), (0, 0), (63, 63), (63, 0), (10, 40), (50, 31)] {
        let uv = [
            (x as f32 + 0.5) / SIZE as f32,
            (y as f32 + 0.5) / SIZE as f32,
        ];
        let want = 2.0 * lens.vignette_gain(uv);
        let got = px(&image, x, y)[1];
        assert!(
            (got - want).abs() < 2e-3,
            "({x}, {y}): {got} against {want}"
        );
    }
    assert!(px(&image, 0, 0)[1] < px(&image, 16, 16)[1]);
    assert!(px(&image, 16, 16)[1] < px(&image, 32, 32)[1]);
}

#[test]
fn chromatic_aberration_parts_red_and_blue_and_leaves_green() {
    let bar = |x: u32, _: u32| {
        if (46..50).contains(&x) {
            [1.0; 3]
        } else {
            [0.0; 3]
        }
    };
    let mut stack = manual(3.0);
    stack.lens.chromatic_aberration = true;
    stack.lens.chromatic_strength = 0.06;
    let Some((_, image)) = lens_image(stack, bar) else {
        return;
    };
    // Where each channel's light sits along the middle row.
    let centroid = |channel: usize| {
        let (mut sum, mut weight) = (0.0, 0.0);
        for x in 0..SIZE {
            let v = px(&image, x, 32)[channel];
            sum += v * (x as f32 + 0.5);
            weight += v;
        }
        sum / weight
    };
    let (r, g, b) = (centroid(0), centroid(1), centroid(2));
    assert_eq!(g, 48.0, "green is where it was");
    // The bar is a quarter of the view right of centre: 0.25 × 2 × 0.06 × 64 = 1.9 pixels.
    assert!((r - g - 1.9).abs() < 0.3, "red moved out by {}", r - g);
    assert!((g - b - 1.9).abs() < 0.3, "blue moved in by {}", g - b);
    for x in 0..SIZE {
        assert_eq!(px(&image, x, 32)[1], bar(x, 32)[1]);
    }
}

#[test]
fn flare_ghosts_mirror_a_bright_area_through_the_centre() {
    let spot = |x: u32, y: u32| {
        if (12..18).contains(&x) && (12..18).contains(&y) {
            [4000.0; 3]
        } else {
            [0.0; 3]
        }
    };
    let mut stack = manual(3.0);
    stack.lens.flare = true;
    stack.lens.flare_intensity = 1.0;
    stack.lens.flare_ghosts = 1;
    let Some((rig, image)) = lens_image(stack.clone(), spot) else {
        return;
    };
    // The flare builds the bloom chain for its blur even with bloom off.
    assert!(rig.post.stats().bloom_levels >= 2);
    // The spot is centred on (15, 15); its mirror image is centred on (49, 49).
    let ghost = px(&image, 49, 49)[1];
    assert!(ghost > 1.0, "{ghost}");
    // Away from the line through the centre there is far less.
    let aside = px(&image, 49, 15)[1].max(px(&image, 15, 49)[1]);
    assert!(ghost > 4.0 * aside, "ghost {ghost}, aside {aside}");
    // The spot itself is still there, and nothing is drawn without the flare.
    assert!(px(&image, 15, 15)[1] >= 4000.0);
    stack.lens.flare = false;
    let (rig, off) = lens_image(stack.clone(), spot).unwrap();
    assert_eq!(rig.post.stats().bloom_levels, 0);
    assert_eq!(px(&off, 49, 49)[1], 0.0);
    // Under the threshold nothing flares.
    stack.lens.flare = true;
    stack.lens.flare_threshold = 1.0e9;
    let (_, dim) = lens_image(stack, spot).unwrap();
    assert_eq!(px(&dim, 49, 49)[1], 0.0);
}

#[test]
fn lens_dirt_lights_up_where_the_mask_is_marked() {
    let mut stack = manual(3.0);
    stack.lens.dirt = true;
    stack.lens.dirt_intensity = 1.0;
    stack.lens.flare_threshold = 0.0;
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    // The left half of the glass is dirty, the right half clean.
    let mask: Vec<u8> = (0..64 * 64)
        .map(|i| if i % 64 < 32 { 255 } else { 0 })
        .collect();
    assert!(rig.post.set_lens_dirt(64, 64, mask.clone()).is_ok());
    assert!(rig.post.set_lens_dirt(64, 63, mask).is_err());
    assert!(rig.post.set_lens_dirt(0, 0, Vec::new()).is_err());
    rig.show(|_, _| [100.0; 3]);
    rig.render(1, 1.0 / 60.0);
    let image = rig.read(Stage::PreGrade);
    let (dirty, clean) = (px(&image, 12, 32)[1], px(&image, 52, 32)[1]);
    assert!(
        (clean - 100.0).abs() < 0.5,
        "clean glass adds nothing: {clean}"
    );
    // A flat image blurs to itself, so full dirt adds about the image again.
    assert!((dirty - 200.0).abs() < 20.0, "{dirty}");
}

#[test]
fn grain_matches_its_cpu_reference_and_changes_every_frame() {
    let mut stack = manual(3.0);
    stack.lens.grain = true;
    stack.lens.grain_intensity = 0.1;
    let Some(mut rig) = Rig::new(true, stack) else {
        return;
    };
    // A ramp, so the grain is seen from near black to near white.
    let ramp = |x: u32, _: u32| [0.05 * 1.12f32.powi(x as i32); 3];
    rig.show(ramp);
    rig.render(1, 1.0 / 60.0);
    let first: Vec<[f32; 3]> = rig.read(Stage::Final).into_iter().map(decode).collect();
    rig.render(1, 1.0 / 60.0);
    let second: Vec<[f32; 3]> = rig.read(Stage::Final).into_iter().map(decode).collect();
    rig.post.update(|s| s.lens.grain = false);
    rig.render(1, 1.0 / 60.0);
    let clean: Vec<[f32; 3]> = rig.read(Stage::Final).into_iter().map(decode).collect();
    // The first two frames are frames 1 and 2 of the feature.
    for (frame, image) in [(1u32, &first), (2, &second)] {
        let mut worst = 0.0f32;
        for (i, (got, base)) in image.iter().zip(&clean).enumerate() {
            let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
            let want = euc_post::apply_grain(*base, euc_post::grain_noise(x, y, frame), 0.1);
            worst = worst.max((got[1] - want[1]).abs());
        }
        // The output is 8 bits a channel, so the clean image is only known to a step.
        assert!(worst < 0.02, "frame {frame}: {worst}");
    }
    let changed = first.iter().zip(&second).filter(|(a, b)| a != b).count();
    assert!(changed > first.len() / 2, "{changed}");
    // The grain averages out: the mean of the image stays where it was.
    let mean = |image: &[[f32; 3]]| image.iter().map(|p| p[1]).sum::<f32>() / image.len() as f32;
    assert!((mean(&first) - mean(&clean)).abs() < 0.004);
}

#[test]
fn camera_effects_add_passes_only_when_on() {
    let Some(mut rig) = Rig::new(false, quiet()) else {
        return;
    };
    rig.add_box(Vec3::new(0.0, 0.0, -10.5), Vec3::new(60.0, 60.0, 1.0), 0.5);
    let textures = |rig: &mut Rig| -> Vec<(String, String)> {
        rig.render(1, 1.0 / 60.0);
        graph_textures(rig.r.graph_json().expect("graph"))
    };
    let effect = |name: &str| {
        ["post.dof", "post.mblur", "post.lens"]
            .iter()
            .any(|p| name.contains(p))
    };
    assert!(!textures(&mut rig).iter().any(|(name, _)| effect(name)));
    rig.post.update(|s| {
        s.dof.enabled = true;
        s.motion_blur.enabled = true;
        s.lens.vignette = true;
    });
    let on = textures(&mut rig);
    let size = |name: &str| {
        on.iter()
            .find(|(n, _)| n.ends_with(name))
            .map(|(_, desc)| desc.split(' ').next().unwrap_or_default().to_string())
    };
    assert_eq!(size("/post.dof.half").as_deref(), Some("32x32"));
    assert_eq!(size("/post.dof").as_deref(), Some("64x64"));
    assert_eq!(size("/post.mblur.tiles").as_deref(), Some("4x4"));
    assert_eq!(size("/post.mblur").as_deref(), Some("64x64"));
    assert_eq!(size("/post.lens").as_deref(), Some("64x64"));
    // The competitive profile turns every one of them off again.
    rig.post.update(|s| s.set_profile(PostProfile::Competitive));
    assert!(!textures(&mut rig).iter().any(|(name, _)| effect(name)));
}

// ---------------------------------------------------------------------------------------------
// HDR output, the GPU LUT bake, log LUTs and the wide working space (POST-08).

/// A `.cube` LUT of `n` texels a side from a function of its input coordinate.
fn cube_from(n: u32, f: impl Fn([f32; 3]) -> [f32; 3]) -> Arc<CubeLut> {
    let mut text = format!("LUT_3D_SIZE {n}\n");
    let at = |i: u32| i as f32 / (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let out = f([at(r), at(g), at(b)]);
                text.push_str(&format!("{} {} {}\n", out[0], out[1], out[2]));
            }
        }
    }
    Arc::new(CubeLut::parse(&text).unwrap())
}

/// Colours from deep shadow to four stops over middle grey, in several hues: what the image
/// holds in nits at EV100 3 (an exposure of 0.18).
fn swatches(x: u32, y: u32) -> [f32; 3] {
    let level = 0.05 * 1.1f32.powi(x as i32);
    match y / 16 {
        0 => [level; 3],
        1 => [level, level * 0.5, level * 0.15],
        2 => [level * 0.2, level, level * 0.4],
        _ => [level * 0.3, level * 0.3, level],
    }
}

// Against the same table baked on the CPU and sampled the same way, in sRGB, on an 8-bit
// output.
const BAKE_TOLERANCE: f32 = 0.01;

#[test]
fn the_gpu_bake_matches_the_cpu_grade() {
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    rig.show(swatches);
    let stop = 1.0 / 16.5;
    let grades = [
        ColorGrade::default(),
        ColorGrade {
            tonemapper: Tonemapper::AcesFitted,
            contrast: 1.2,
            saturation: 0.8,
            white_balance_k: 4500.0,
            tint: 0.3,
            ..ColorGrade::default()
        },
        ColorGrade {
            tonemapper: Tonemapper::Neutral,
            lift: [0.02, 0.0, 0.0, 0.01],
            gamma: [1.0, 1.3, 1.0, 0.9],
            gain: [1.0, 1.0, 0.8, 0.95],
            ..ColorGrade::default()
        },
        // A display LUT that swaps red and blue, at half weight.
        ColorGrade {
            lut: Some(cube_from(2, |c| [c[2], c[1], c[0]])),
            lut_weight: 0.5,
            ..ColorGrade::default()
        },
        // A log LUT that lifts scene light a stop and tints it.
        ColorGrade {
            lut: Some(cube_from(17, |c| {
                [(c[0] + stop).min(1.0), c[1], (c[2] - stop).max(0.0)]
            })),
            lut_space: LutSpace::Log,
            ..ColorGrade::default()
        },
        ColorGrade {
            working_space: WorkingSpace::Rec2020,
            saturation: 1.5,
            contrast: 1.1,
            ..ColorGrade::default()
        },
    ];
    let mut bakes = rig.post.stats().lut_bakes;
    for grade in grades {
        rig.post.update(|s| s.grade = grade.clone());
        rig.render(1, 1.0 / 60.0);
        bakes += 1;
        assert_eq!(rig.post.stats().lut_bakes, bakes, "one bake a change");
        let image = rig.read(Stage::Final);
        // The reference is the CPU bake of the same table: the test is of the bake, not of how
        // closely 33 texels a side follow the grade (`baked_lut_matches_direct_evaluation`).
        let table = bake_lut(&grade, 33);
        let mut worst = 0.0f32;
        for y in (4..SIZE).step_by(8) {
            for x in 0..SIZE {
                let exposed = swatches(x, y).map(|c| c * 0.18);
                let want = table.sample(exposed.map(lut_encode)).map(srgb_encode);
                let got = px(&image, x, y);
                for i in 0..3 {
                    worst = worst.max((got[i] - want[i]).abs());
                }
            }
        }
        assert!(worst < BAKE_TOLERANCE, "{grade:?}: worst {worst}");
    }
}

#[test]
fn the_lut_is_baked_only_when_the_grade_changes() {
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    rig.show(|_, _| [1.0; 3]);
    let baked = |rig: &mut Rig| -> bool {
        let v = view();
        let report = rig
            .r
            .render(&FrameInput {
                views: std::slice::from_ref(&v),
                time: 1.0,
            })
            .expect("frame");
        report.passes.iter().any(|p| p.ends_with("post.lut_bake"))
    };
    assert!(baked(&mut rig), "the first frame bakes");
    assert!(
        !baked(&mut rig) && !baked(&mut rig),
        "a steady grade does not"
    );
    assert_eq!(rig.post.stats().lut_bakes, 1);
    rig.post.update(|s| s.grade.saturation = 1.2);
    assert!(baked(&mut rig));
    assert!(!baked(&mut rig));
    // A new size is a new LUT.
    rig.post.update(|s| s.lut_size = 65);
    assert!(baked(&mut rig));
    assert_eq!(rig.post.stats().lut_bakes, 3);
    // Something that is not the grade changes nothing.
    rig.post.update(|s| s.bloom.enabled = true);
    assert!(!baked(&mut rig));
}

fn hdr_stack(mode: OutputMode) -> PostStack {
    let mut stack = manual(3.0);
    stack.output = HdrOutput {
        mode,
        peak_nits: 1000.0,
        paper_white_nits: 200.0,
        ..HdrOutput::default()
    };
    stack
}

#[test]
fn scrgb_output_puts_white_at_paper_white_and_highlights_at_the_peak() {
    let stack = hdr_stack(OutputMode::ScRgb);
    let hdr = stack.output;
    let Some(mut rig) = Rig::with_format(true, stack, Format::Rgba16Float) else {
        return;
    };
    rig.show(swatches);
    rig.render(1, 1.0 / 60.0);
    let image = rig.read(Stage::Final);
    let grade = ColorGrade::default();
    let mut brightest = 0.0f32;
    for y in (4..SIZE).step_by(8) {
        for x in 0..SIZE {
            let graded = grade_color(&grade, swatches(x, y).map(|c| c * 0.18));
            let want = hdr.encode(OutputMode::ScRgb, graded);
            let got = px(&image, x, y);
            for i in 0..3 {
                // The LUT's error in the graded image, carried through the expansion.
                assert!(
                    (got[i] - want[i]).abs() < 0.03 + 0.06 * want[i],
                    "({x}, {y}): {got:?} against {want:?}"
                );
                brightest = brightest.max(got[i]);
            }
        }
    }
    // Paper white is 200 / 80 = 2.5 in scRGB and the peak 12.5: the brightest swatches are well
    // over paper white and none is over the peak.
    assert!(brightest > 5.0 && brightest <= 12.5 + 0.1, "{brightest}");
    // The same target in SDR mode holds the graded image, linear, within 0..1.
    rig.post.update(|s| s.output.mode = OutputMode::Sdr);
    rig.render(1, 1.0 / 60.0);
    let sdr = rig.read(Stage::Final);
    let top = sdr
        .iter()
        .flat_map(|p| p[..3].to_vec())
        .fold(0.0f32, f32::max);
    assert!(top <= 1.0 && top > 0.8, "{top}");
    // Mid-tones are the SDR image at paper white: a mid swatch differs by the 2.5 only.
    let (x, y) = (14, 4);
    let ratio = px(&image, x, y)[1] / px(&sdr, x, y)[1];
    assert!((ratio - 2.5).abs() < 0.05, "{ratio}");
}

/// The three 10-bit channels of an `Rgb10a2Unorm` texel, 0..1.
fn unpack_10(bytes: &[u8], x: u32, y: u32) -> [f32; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    let word = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    [0, 10, 20].map(|shift| ((word >> shift) & 0x3ff) as f32 / 1023.0)
}

#[test]
fn hdr10_output_is_rec2020_with_the_pq_curve() {
    let stack = hdr_stack(OutputMode::Hdr10Pq);
    let hdr = stack.output;
    let Some(mut rig) = Rig::with_format(true, stack, Format::Rgb10a2Unorm) else {
        return;
    };
    rig.show(swatches);
    rig.render(1, 1.0 / 60.0);
    let data = rig
        .post
        .read_capture(rig.r.device(), ViewId(0), Stage::Final)
        .expect("capture");
    assert_eq!(data.format, Format::Rgb10a2Unorm);
    let grade = ColorGrade::default();
    let mut top = 0.0f32;
    for y in (4..SIZE).step_by(8) {
        for x in 0..SIZE {
            let graded = grade_color(&grade, swatches(x, y).map(|c| c * 0.18));
            let want = hdr.encode(OutputMode::Hdr10Pq, graded);
            let got = unpack_10(&data.bytes, x, y);
            for i in 0..3 {
                assert!(
                    (got[i] - want[i]).abs() < 0.02,
                    "({x}, {y}): {got:?} against {want:?}"
                );
                top = top.max(got[i]);
            }
        }
    }
    // The brightest signal is near the 1000 nit peak's (0.752) and far over SDR white's
    // (0.58 for 200 nits).
    assert!(top > 0.68 && top < 0.76, "{top}");
    // A scRGB request does not fit a 10-bit target: the image is the SDR one, sRGB encoded.
    rig.post.update(|s| s.output.mode = OutputMode::ScRgb);
    rig.render(1, 1.0 / 60.0);
    let data = rig
        .post
        .read_capture(rig.r.device(), ViewId(0), Stage::Final)
        .expect("capture");
    let (x, y) = (30, 4);
    let want = grade_color(&grade, swatches(x, y).map(|c| c * 0.18)).map(srgb_encode);
    let got = unpack_10(&data.bytes, x, y);
    assert!((got[1] - want[1]).abs() < 0.02, "{got:?} against {want:?}");
}

#[test]
fn hdr_asked_for_on_an_sdr_target_changes_nothing() {
    let image = |mode: OutputMode| -> Option<Vec<[f32; 4]>> {
        let mut rig = Rig::new(true, hdr_stack(mode))?;
        rig.show(swatches);
        rig.render(1, 1.0 / 60.0);
        Some(rig.read(Stage::Final))
    };
    let Some(sdr) = image(OutputMode::Sdr) else {
        return;
    };
    assert_eq!(image(OutputMode::ScRgb).unwrap(), sdr);
    assert_eq!(image(OutputMode::Hdr10Pq).unwrap(), sdr);
    // And the settings path reaches the stack.
    let mut rig = Rig::new(true, manual(3.0)).unwrap();
    let applied = rig.r.apply_settings(&|key| match key {
        "r.post.hdr_mode" => Some(SettingValue::Text("scrgb".into())),
        "r.post.hdr_peak_nits" => Some(SettingValue::Float(800.0)),
        "r.post.paper_white" => Some(SettingValue::Float(250.0)),
        _ => None,
    });
    for key in [
        "r.post.hdr_mode",
        "r.post.hdr_peak_nits",
        "r.post.paper_white",
    ] {
        assert!(applied.iter().any(|k| k == key), "{key}: {applied:?}");
    }
    let output = rig.post.stack().output;
    assert_eq!(output.mode, OutputMode::ScRgb);
    assert_eq!((output.peak(), output.paper_white()), (800.0, 250.0));
}

// ---------------------------------------------------------------------------------------------
// Post volumes and per-camera overrides (POST-09).

/// A view with id `id` standing at `x`, looking down -z.
fn view_at(id: u32, x: f64) -> View {
    View::perspective(ViewId(id), at(x, 0.0, 0.0), 1.0, SIZE, SIZE).looking_at(at(x, 0.0, -1.0))
}

/// A volume around the origin that drains the colour: full inside 5 m, fading out to 15 m.
fn grey_volume() -> PostVolume {
    PostVolume {
        blend_distance_m: 10.0,
        ..PostVolume::new(
            VolumeShape::Sphere {
                center: at(0.0, 0.0, 0.0),
                radius_m: 5.0,
            },
            PostOverrides {
                saturation: Some(0.0),
                ..PostOverrides::default()
            },
        )
    }
}

/// How coloured the middle of `view`'s output is: its largest channel less its smallest.
fn chroma(rig: &Rig, view: u32) -> f32 {
    let image = rig
        .post
        .read_capture(rig.r.device(), ViewId(view), Stage::Final)
        .expect("capture")
        .to_f32()
        .expect("texels");
    let p = px(&image, 32, 32);
    p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])
}

#[test]
fn a_volume_blends_in_as_the_camera_enters_it() {
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    rig.show(|_, _| [2.0, 1.0, 0.25]);
    rig.post.set_volumes(vec![grey_volume()]);
    let at_x = |rig: &mut Rig, x: f64| -> (f32, u64) {
        rig.render_view(&view_at(0, x), 1, 1.0 / 60.0);
        (chroma(rig, 0), rig.post.stats().lut_bakes)
    };
    // Outside the volume's reach the image is the base stack's; the first frame bakes its LUT.
    let (outside, bakes) = at_x(&mut rig, 100.0);
    assert!(outside > 0.2, "{outside}");
    assert_eq!(bakes, 1);
    assert_eq!(at_x(&mut rig, 100.0).1, 1, "a still camera bakes nothing");
    assert_eq!(
        at_x(&mut rig, 60.0).1,
        1,
        "nor one that moves outside the reach"
    );
    // Half way through the blend distance the colour is partly drained, and the grade was
    // baked again for the new weight.
    let (halfway, bakes) = at_x(&mut rig, 10.0);
    assert!(
        halfway < outside * 0.8 && halfway > outside * 0.2,
        "{halfway}"
    );
    assert_eq!(bakes, 2);
    let stack = rig.post.view_stack(ViewId(0)).expect("the view's stack");
    assert!((stack.grade.saturation - 0.5).abs() < 1e-4);
    // Inside it is grey, and moving about inside changes nothing.
    let (inside, bakes) = at_x(&mut rig, 2.0);
    assert!(inside < 0.01, "{inside}");
    assert_eq!(bakes, 3);
    assert_eq!(at_x(&mut rig, -3.0).1, 3);
    // The base stack is untouched, and leaving restores it.
    assert_eq!(rig.post.stack().grade.saturation, 1.0);
    let (back, _) = at_x(&mut rig, 100.0);
    assert!((back - outside).abs() < 0.01, "{back} against {outside}");
    // No volumes: the base stack again, wherever the camera is.
    rig.post.set_volumes(Vec::new());
    assert!((at_x(&mut rig, 0.0).0 - outside).abs() < 0.01);
}

#[test]
fn two_views_in_one_frame_keep_their_own_stacks() {
    let Some(mut rig) = Rig::new(true, manual(3.0)) else {
        return;
    };
    rig.show(|_, _| [2.0, 1.0, 0.25]);
    rig.post.set_volumes(vec![grey_volume()]);
    // One camera inside the volume and one far outside it, drawn in the same frame.
    let views = [view_at(0, 0.0), view_at(1, 100.0)];
    let frame = |rig: &mut Rig| {
        rig.time += 1.0 / 60.0;
        rig.r
            .render(&FrameInput {
                views: &views,
                time: rig.time,
            })
            .expect("frame");
    };
    frame(&mut rig);
    let (inside, outside) = (chroma(&rig, 0), chroma(&rig, 1));
    assert!(inside < 0.01 && outside > 0.2, "{inside} {outside}");
    assert_eq!(
        rig.post.view_stack(ViewId(0)).unwrap().grade.saturation,
        0.0
    );
    assert_eq!(
        rig.post.view_stack(ViewId(1)).unwrap().grade.saturation,
        1.0
    );
    assert_eq!(rig.post.stats().lut_bakes, 2, "one LUT a view");
    frame(&mut rig);
    assert_eq!(rig.post.stats().lut_bakes, 2, "and neither is baked again");

    // A camera's own overrides reach its view only, after the volume.
    rig.post.set_view_overrides(
        ViewId(1),
        Some(PostOverrides {
            saturation: Some(0.0),
            vignette_intensity: Some(0.8),
            ..PostOverrides::default()
        }),
    );
    frame(&mut rig);
    assert!(chroma(&rig, 1) < 0.01);
    let corner = |rig: &Rig, view: u32| {
        let image = rig
            .post
            .read_capture(rig.r.device(), ViewId(view), Stage::Final)
            .unwrap()
            .to_f32()
            .unwrap();
        px(&image, 0, 0)[1] / px(&image, 32, 32)[1]
    };
    assert!(corner(&rig, 1) < 0.8, "{}", corner(&rig, 1));
    assert!(corner(&rig, 0) > 0.99, "the other view has no vignette");
    assert!(rig.post.view_stack(ViewId(1)).unwrap().lens.vignette);
    assert!(!rig.post.view_stack(ViewId(0)).unwrap().lens.vignette);
    // Cleared, the view is the volumes' again.
    rig.post.set_view_overrides(ViewId(1), None);
    frame(&mut rig);
    assert!(chroma(&rig, 1) > 0.2 && corner(&rig, 1) > 0.99);
}

#[test]
fn a_volume_cannot_turn_on_what_the_profile_forbids() {
    let mut stack = quiet();
    stack.set_profile(PostProfile::Competitive);
    let Some(mut rig) = Rig::new(false, stack) else {
        return;
    };
    rig.add_box(Vec3::new(0.0, 0.0, -10.5), Vec3::new(60.0, 60.0, 1.0), 0.5);
    let mut cinematic = PostVolume::new(
        VolumeShape::Sphere {
            center: at(0.0, 0.0, 0.0),
            radius_m: 5.0,
        },
        PostOverrides {
            dof_enabled: Some(true),
            motion_blur_enabled: Some(true),
            vignette_intensity: Some(0.5),
            saturation: Some(0.5),
            ..PostOverrides::default()
        },
    );
    cinematic.unbounded = true;
    rig.post.set_volumes(vec![cinematic.clone()]);
    let textures = |rig: &mut Rig| -> Vec<String> {
        rig.render(1, 1.0 / 60.0);
        graph_textures(rig.r.graph_json().expect("graph"))
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    let effect = |name: &String| {
        ["post.dof", "post.mblur", "post.lens"]
            .iter()
            .any(|p| name.contains(p))
    };
    assert!(!textures(&mut rig).iter().any(effect));
    let drawn = rig.post.view_stack(ViewId(0)).unwrap();
    assert!(!drawn.dof.enabled && !drawn.motion_blur.enabled && !drawn.lens.vignette);
    assert_eq!(drawn.grade.saturation, 0.5, "the grade is not ruled");
    // In single player the same volume adds its passes.
    rig.post
        .update(|s| s.set_profile(PostProfile::SinglePlayer));
    let on = textures(&mut rig);
    for pass in ["/post.dof", "/post.mblur", "/post.lens"] {
        assert!(on.iter().any(|n| n.ends_with(pass)), "{pass}: {on:?}");
    }
}

/// Renders one frame and waits for its whole-frame GPU time, so the next frame's dynamic
/// resolution sees it: on lavapipe the controller then gets a timing every frame, one frame
/// late.
fn drs_frame(rig: &mut Rig) -> u32 {
    rig.render(1, 1.0 / 60.0);
    rig.r.wait_gpu_frame_time();
    rig.post
        .read_capture(rig.r.device(), ViewId(0), Stage::PreUpscale)
        .expect("capture")
        .width
}

fn drs_stack(target_gpu_ms: f32) -> PostStack {
    let mut stack = PostStack::default();
    for (key, value) in [
        ("r.post.drs", SettingValue::Bool(true)),
        (
            "r.post.drs_target_ms",
            SettingValue::Float(f64::from(target_gpu_ms)),
        ),
        ("r.post.drs_min_scale", SettingValue::Float(0.5)),
        ("r.post.drs_max_scale", SettingValue::Float(1.0)),
    ] {
        assert!(stack.apply_setting(key, &value), "{key}");
    }
    stack.drs.target_gpu_ms = target_gpu_ms;
    stack
}

#[test]
fn dynamic_resolution_follows_the_gpu_frame_time() {
    // A target no frame can meet drives the scale to its lowest; one every frame meets brings
    // it back to native.
    let Some((mut rig, _)) = taa_rig(drs_stack(0.1)) else {
        return;
    };
    if !rig.r.device().caps().timestamps_in_encoders {
        // No timings: the scale stays where it started.
        assert_eq!(drs_frame(&mut rig), SIZE);
        assert!(!rig.r.timing_frames());
        return;
    }
    assert!(
        rig.r.timing_frames(),
        "post asks for the frame time while DRS is on"
    );
    let widths: Vec<u32> = (0..12).map(|_| drs_frame(&mut rig)).collect();
    eprintln!("render widths under an impossible target: {widths:?}");
    assert_eq!(widths[0], SIZE, "the first frame has no timing yet");
    assert_eq!(*widths.last().unwrap(), SIZE / 2, "the lowest scale");
    assert!(widths.windows(2).all(|w| w[1] <= w[0]), "{widths:?}");
    // It reacts on the first frame its timing reaches: frame 0's time lands for frame 1.
    assert!(widths[1] < SIZE, "{widths:?}");
    let report = rig.post.drs_report();
    assert!(
        report
            .samples
            .iter()
            .filter(|s| s.measured.is_some())
            .count()
            >= 10
    );
    assert!(
        report.longest_over_budget_run >= 10,
        "every frame is over a 0.11 ms budget"
    );
    // Room to spare: back up to native in steps, never past it.
    rig.post.update(|s| s.drs.target_gpu_ms = 1000.0);
    let widths: Vec<u32> = (0..40).map(|_| drs_frame(&mut rig)).collect();
    eprintln!("render widths with room to spare: {widths:?}");
    assert!(widths.windows(2).all(|w| w[1] >= w[0]), "{widths:?}");
    assert_eq!(*widths.last().unwrap(), SIZE);
    assert_eq!(rig.post.drs_report().scale, 1.0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn dynamic_resolution_at_full_scale_draws_what_native_draws() {
    // With room to spare and the highest scale at 1, the view is never scaled, so the output
    // is native TAA's texel for texel.
    let mut drs = drs_stack(1000.0);
    drs.taa.enabled = true;
    let mut native = drs.clone();
    native.drs.enabled = false;
    let mut finals = Vec::new();
    for stack in [drs, native] {
        let Some((mut rig, _)) = taa_rig(stack) else {
            return;
        };
        for _ in 0..6 {
            drs_frame(&mut rig);
        }
        finals.push(rig.read(Stage::Final));
    }
    assert_eq!(finals[0], finals[1]);
}

#[test]
fn the_competitive_profile_keeps_dynamic_resolution_at_67_percent() {
    let mut stack = drs_stack(0.1);
    stack.set_profile(PostProfile::Competitive);
    assert_eq!(stack.drs.bounds().0, 0.67);
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    let widths: Vec<u32> = (0..12).map(|_| drs_frame(&mut rig)).collect();
    let lowest = euc_renderer::scaled_size([SIZE, SIZE], 0.67)[0];
    assert!(widths.iter().all(|w| *w >= lowest), "{widths:?}");
    if rig.r.device().caps().timestamps_in_encoders {
        assert_eq!(*widths.last().unwrap(), lowest, "{widths:?}");
    }
}

// ---- Upscaler plugins and FSR (POST-06) ----

const HALF: u32 = SIZE / 2;

/// Copies a CPU image of the render size (half the output) into `scene.hdr`.
struct HalfSource {
    image: Image,
    texture: Option<Texture>,
}

impl RenderFeature for HalfSource {
    fn name(&self) -> &'static str {
        "test.half_source"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.half_source",
            HALF,
            HALF,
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
                .write_texture(texture, &TextureRegion::full(HALF, HALF), &bytes, None)?;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(source) = self.texture else { return };
        if (view.width, view.height) != (HALF, HALF) {
            return;
        }
        graph.add_pass(
            "test.half_source",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let target = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = target.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(HALF, HALF);
                        ctx.encoder.copy_texture(source, &region, dst, &region);
                    }
                })
            },
        );
    }
}

/// A rig at half render scale whose `scene.hdr` is `image` (HALF² texels, row by row).
fn half_rig(mut stack: PostStack, image: &[[f32; 3]]) -> Option<Rig> {
    stack.upscale.scale = 0.5;
    let texels: Vec<[f32; 4]> = image.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
    let shared: Image = Arc::new(Mutex::new(Some(texels)));
    let source = HalfSource {
        image: shared,
        texture: None,
    };
    Rig::with_features(false, stack, vec![Box::new(source)], Vec::new())
}

/// An HDR image with edges in every direction and fine detail: a disc, stripes and a ramp.
fn edges(size: u32) -> Vec<[f32; 3]> {
    let n = size as f32;
    (0..size * size)
        .map(|i| {
            let (x, y) = ((i % size) as f32 + 0.5, (i / size) as f32 + 0.5);
            let (u, v) = (x / n, y / n);
            let disc = ((u - 0.35).powi(2) + (v - 0.4).powi(2)).sqrt() < 0.22;
            let stripes = (u * 2.0 + v * 7.0).fract() < 0.5 && u > 0.6;
            let base = 0.1 + 0.3 * u;
            let lit = if disc {
                1.6
            } else if stripes {
                1.1
            } else {
                base
            };
            [lit, lit * 0.8, lit * 0.5]
        })
        .collect()
}

/// `image` (size² texels) box-filtered to half size: what an anti-aliased render at half
/// resolution sees.
fn box_half(image: &[[f32; 3]], size: u32) -> Vec<[f32; 3]> {
    let h = size / 2;
    (0..h * h)
        .map(|i| {
            let (x, y) = (i % h * 2, i / h * 2);
            let mut c = [0.0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = image[((y + dy) * size + x + dx) as usize];
                for k in 0..3 {
                    c[k] += p[k] / 4.0;
                }
            }
            c
        })
        .collect()
}

fn fsr_stack(sharpen: f32) -> PostStack {
    let mut stack = manual(0.0);
    stack.access.sharpen = sharpen;
    stack.access.flash_limiter = false;
    assert!(stack.apply_setting("r.post.upscaler", &SettingValue::Text("fsr".into())));
    stack
}

#[test]
fn fsr_matches_its_cpu_reference() {
    let image: Vec<[f32; 3]> = box_half(&edges(SIZE), SIZE)
        .iter()
        .map(|c| c.map(|v| v * 4.0))
        .collect();
    for sharpen in [0.0, 0.6] {
        let Some(mut rig) = half_rig(fsr_stack(sharpen), &image) else {
            return;
        };
        rig.render(2, 1.0 / 60.0);
        assert_eq!(rig.post.active_upscaler(), "fsr");
        let report = rig.r.last_report().clone();
        assert!(report.passes.iter().any(|p| p.ends_with("post.fsr.easu")));
        assert_eq!(
            report.passes.iter().any(|p| p.ends_with("post.fsr.rcas")),
            sharpen > 0.0,
            "{:?}",
            report.passes
        );
        let exposure = rig
            .post
            .exposure(rig.r.device(), ViewId(0))
            .expect("exposure")
            .exposure;
        let cpu = euc_post::fsr_upscale(&image, [HALF, HALF], [SIZE, SIZE], exposure, sharpen);
        let gpu = rig.read(Stage::PostUpscale);
        assert_eq!(gpu.len(), cpu.len());
        let mut worst = 0.0f32;
        for (g, c) in gpu.iter().zip(&cpu) {
            for k in 0..3 {
                // A half-float step of the stored value, plus 1% for the hardware's arithmetic.
                let err = (g[k] - c[k]).abs() / (c[k].abs() * 0.01 + 2e-3 * c[k].abs().max(1.0));
                worst = worst.max(err);
            }
        }
        eprintln!("fsr sharpen {sharpen}: worst error {worst:.3} of its bound");
        assert!(worst <= 1.0, "worst {worst}");
    }
}

#[test]
fn fsr_beats_bilinear_against_the_full_resolution_image() {
    let full = edges(SIZE);
    let half = box_half(&full, SIZE);
    let mut bilinear = manual(0.0);
    bilinear.access.sharpen = 0.0;
    bilinear.access.flash_limiter = false;
    let mut scores = Vec::new();
    for stack in [fsr_stack(0.0), bilinear] {
        let Some(mut rig) = half_rig(stack, &half) else {
            return;
        };
        rig.render(2, 1.0 / 60.0);
        let exposure = rig
            .post
            .exposure(rig.r.device(), ViewId(0))
            .expect("exposure")
            .exposure;
        let shown = |img: &[[f32; 3]]| -> Vec<[f32; 3]> {
            img.iter().map(|c| c.map(|v| v * exposure)).collect()
        };
        let up: Vec<[f32; 3]> = rig
            .read(Stage::PostUpscale)
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        let flip = euc_verify::image::flip(
            &to_image(&shown(&full), SIZE),
            &to_image(&shown(&up), SIZE),
            euc_verify::image::DEFAULT_PPD,
            &[],
        )
        .expect("flip")
        .mean;
        scores.push(flip);
    }
    eprintln!(
        "FLIP against full resolution: fsr {:.4}, bilinear {:.4}",
        scores[0], scores[1]
    );
    assert!(scores[0] < scores[1], "{scores:?}");
}

#[test]
fn fsr_at_full_scale_is_native_taa() {
    let mut finals = Vec::new();
    for upscaler in ["fsr", "auto"] {
        let mut stack = PostStack::default();
        stack.taa.enabled = true;
        assert!(stack.apply_setting("r.post.upscaler", &SettingValue::Text(upscaler.into())));
        let Some((mut rig, _)) = taa_rig(stack) else {
            return;
        };
        rig.render(6, 1.0 / 60.0);
        assert!(!rig
            .r
            .last_report()
            .passes
            .iter()
            .any(|p| p.contains("post.fsr")));
        finals.push(rig.read(Stage::Final));
    }
    assert_eq!(finals[0], finals[1]);
}

#[test]
fn fsr_runs_taa_at_the_render_size_and_keeps_the_scale_in_range() {
    let mut stack = fsr_stack(0.2);
    stack.taa.enabled = true;
    stack.upscale.scale = 0.2;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    rig.render(3, 1.0 / 60.0);
    // FSR's floor: 33%, not 20% (POST-45).
    let pre = rig
        .post
        .read_capture(rig.r.device(), ViewId(0), Stage::PreUpscale)
        .expect("capture");
    let third = (SIZE as f32 * 0.33).round() as u32;
    assert_eq!((pre.width, pre.height), (third, third));
    let passes = rig.r.last_report().passes.clone();
    let at = |name: &str| passes.iter().position(|p| p.ends_with(name));
    let (taa, easu, rcas) = (at("post.taa"), at("post.fsr.easu"), at("post.fsr.rcas"));
    assert!(taa.is_some() && taa < easu && easu < rcas, "{passes:?}");
    let up = rig
        .post
        .read_capture(rig.r.device(), ViewId(0), Stage::PostUpscale)
        .expect("capture");
    assert_eq!((up.width, up.height), (SIZE, SIZE));
    // The list: TAAU built in, FSR available.
    let names: Vec<_> = rig
        .post
        .upscalers()
        .iter()
        .map(|u| (u.name, u.available))
        .collect();
    assert_eq!(
        names,
        vec![
            ("taau", true),
            ("nearest", true),
            ("bilinear", true),
            ("fsr", true)
        ]
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// [`manual`] with `r.post.upscaler` set, and the sharpening and TAA a game's settings turn on.
fn plain_stack(upscaler: &str) -> PostStack {
    let mut stack = manual(0.0);
    stack.taa.enabled = true;
    stack.access.sharpen = 1.0;
    stack.access.flash_limiter = false;
    assert!(stack.apply_setting("r.post.upscaler", &SettingValue::Text(upscaler.into())));
    stack
}

/// POST-35: `nearest` repeats each render pixel as a block, unchanged; `bilinear` blends them.
/// Neither runs TAA nor sharpens, whatever the settings say.
#[test]
fn plain_upscalers_only_enlarge() {
    let image = box_half(&edges(SIZE), SIZE);
    for name in ["nearest", "bilinear"] {
        let Some(mut rig) = half_rig(plain_stack(name), &image) else {
            return;
        };
        rig.render(3, 1.0 / 60.0);
        assert_eq!(rig.post.active_upscaler(), name);
        let passes = rig.r.last_report().passes.clone();
        assert!(
            !passes.iter().any(|p| p.ends_with("post.taa")),
            "{passes:?}"
        );
        let up = rig.read(Stage::PostUpscale);
        let shown = rig.read(Stage::Final);
        let (mut blended, mut blocks) = (0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let want = image[(y / 2 * HALF + x / 2) as usize];
                let got = px(&up, x, y);
                let same = (0..3).all(|k| (got[k] - want[k]).abs() <= 1e-3 * want[k].max(1.0));
                blended += u32::from(!same);
                let corner = px(&shown, x / 2 * 2, y / 2 * 2);
                blocks += u32::from(px(&shown, x, y) == corner);
            }
        }
        if name == "nearest" {
            assert_eq!(
                (blended, blocks),
                (0, SIZE * SIZE),
                "every block is one pixel"
            );
        } else {
            assert!(blended > 200, "{blended} pixels differ from their nearest");
        }
        assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    }
}

/// POST-35: the camera does not jitter with a plain upscaler, below the output size or at it.
#[test]
fn plain_upscalers_draw_an_edge_the_same_every_frame() {
    for (name, scale) in [("nearest", 0.5), ("bilinear", 0.5), ("nearest", 1.0)] {
        let mut stack = plain_stack(name);
        stack.upscale.scale = scale;
        let Some((mut rig, _)) = taa_rig(stack) else {
            return;
        };
        rig.render(1, 1.0 / 60.0);
        let first = rig.read(Stage::Final);
        for _ in 0..5 {
            rig.render(1, 1.0 / 60.0);
            assert_eq!(rig.read(Stage::Final), first, "{name} at {scale}");
        }
    }
    // A forced scale holds a smaller picture than `r.post.scale` allows.
    let Some((mut rig, _)) = taa_rig(plain_stack("nearest")) else {
        return;
    };
    rig.post.force_render_scale(Some(0.125));
    rig.render(1, 1.0 / 60.0);
    let pre = rig
        .post
        .read_capture(rig.r.device(), ViewId(0), Stage::PreUpscale)
        .expect("capture");
    assert_eq!((pre.width, pre.height), (SIZE / 8, SIZE / 8));
}

/// POST-35: the colour limit matches its CPU reference, by render pixel under `nearest`.
#[test]
fn the_colour_limit_matches_its_cpu_reference() {
    let ramp = |size: u32| -> Vec<[f32; 3]> {
        (0..size * size)
            .map(|i| {
                let (x, y) = ((i % size) as f32, (i / size) as f32);
                [x / size as f32, y / size as f32, 0.4]
            })
            .collect()
    };
    let limit = ColorLimit {
        levels: 6,
        dither: 0.7,
    };
    for name in ["nearest", "bilinear"] {
        let mut finals = Vec::new();
        for limit in [ColorLimit::default(), limit] {
            let mut stack = plain_stack(name);
            stack.color_limit = limit;
            let Some(mut rig) = half_rig(stack, &ramp(HALF)) else {
                return;
            };
            rig.render(1, 1.0 / 60.0);
            finals.push(rig.read(Stage::Final));
        }
        let mut shades: Vec<i32> = Vec::new();
        let mut wrong = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let free = decode(px(&finals[0], x, y));
                let got = decode(px(&finals[1], x, y));
                let (dx, dy) = if name == "nearest" {
                    (x / 2, y / 2)
                } else {
                    (x, y)
                };
                let want = limit.apply(free, dx, dy);
                for k in 0..3 {
                    let (g, w) = (srgb_encode(got[k]), srgb_encode(want[k]));
                    shades.push((g * 255.0).round() as i32);
                    // The free picture is 8-bit, so a value on a step's edge may fall either way.
                    wrong += u32::from((g - w).abs() > 2.0 / 255.0);
                }
            }
        }
        shades.sort_unstable();
        shades.dedup();
        assert!(shades.len() <= 6 && shades.len() >= 4, "{name}: {shades:?}");
        assert!(wrong * 50 < SIZE * SIZE * 3, "{name}: {wrong} channels");
    }
}

/// POST-37: what a game forces draws the same as the same stack, and stays when the player's
/// settings are applied over it; cleared, the player's choice draws again.
#[test]
fn a_forced_look_outlives_the_players_settings() {
    let image = edges(HALF);
    let limit = ColorLimit {
        levels: 6,
        dither: 0.7,
    };
    let draw = |stack: PostStack, force: bool| {
        let mut rig = half_rig(stack, &image)?;
        if force {
            rig.post.force_upscaler(Some("nearest"));
            rig.post.force_color_limit(Some(limit));
        }
        // What a client does with the player's settings after the game has started.
        for (key, value) in [
            ("r.post.upscaler", SettingValue::Text("bilinear".into())),
            ("r.post.color_levels", SettingValue::Int(0)),
        ] {
            if force {
                rig.post
                    .update(|s| assert!(s.apply_setting(key, &value), "{key}"));
            }
        }
        rig.render(1, 1.0 / 60.0);
        Some((rig.read(Stage::Final), rig))
    };
    let mut styled = plain_stack("nearest");
    styled.color_limit = limit;
    let Some((want, _)) = draw(styled, false) else {
        return;
    };
    let (got, mut rig) = draw(plain_stack("bilinear"), true).unwrap();
    assert_eq!(got, want);
    assert_eq!(rig.post.active_upscaler(), "nearest");
    assert_eq!(rig.post.stack().upscale.upscaler, "bilinear");
    assert_eq!(rig.post.view_stack(ViewId(0)).unwrap().color_limit, limit);

    rig.post.force_upscaler(None);
    rig.post.force_color_limit(None);
    rig.render(1, 1.0 / 60.0);
    let (plain, _) = draw(plain_stack("bilinear"), false).unwrap();
    assert_eq!(rig.read(Stage::Final), plain);
    assert_eq!(rig.post.active_upscaler(), "bilinear");
}

#[test]
fn unknown_upscalers_fall_back_to_taau() {
    for name in ["dlss", "xess"] {
        let mut stack = PostStack::default();
        stack.taa.enabled = true;
        stack.upscale.scale = 0.5;
        assert!(stack.apply_setting("r.post.upscaler", &SettingValue::Text(name.into())));
        let Some((mut rig, _)) = taa_rig(stack) else {
            return;
        };
        rig.render(2, 1.0 / 60.0);
        assert_eq!(rig.post.active_upscaler(), "taau");
        let passes = &rig.r.last_report().passes;
        assert!(passes.iter().any(|p| p.ends_with("post.taa")));
        assert!(!passes.iter().any(|p| p.contains("post.fsr")));
        // TAAU resolves at the output size.
        let up = rig
            .post
            .read_capture(rig.r.device(), ViewId(0), Stage::PostUpscale)
            .expect("capture");
        assert_eq!(up.width, SIZE);
    }
}

// ---- Dynamic resolution without reallocation (POST-18) ----

/// DRS on with a target no frame meets, so the scale sits on its lowest bound: setting
/// `drs.min_scale` scripts the scale. A rise takes effect on the next frame; a drop when the
/// GPU timing of a frame lands, so the tests need an adapter with timestamps.
fn scripted(mut stack: PostStack) -> PostStack {
    for (key, value) in [
        ("r.post.drs", SettingValue::Bool(true)),
        ("r.post.drs_min_scale", SettingValue::Float(1.0)),
        ("r.post.drs_max_scale", SettingValue::Float(1.0)),
    ] {
        assert!(stack.apply_setting(key, &value), "{key}");
    }
    // The setting holds the target at 1 ms or more, and a 64x64 frame on lavapipe takes
    // about that on a loaded machine, so the scale would hover instead of dropping. The
    // controller's own floor, 0.1 ms, is a target no frame meets.
    stack.drs.target_gpu_ms = 0.1;
    stack.upscale.scale = 0.5;
    stack
}

/// Draws frames until one is drawn at `scale` (a drop waits for a timing to land) and returns
/// its render width.
fn frame_at(rig: &mut Rig, scale: f32) -> u32 {
    rig.post.update(|s| s.drs.min_scale = scale);
    let want = euc_renderer::scaled_size([SIZE, SIZE], scale)[0];
    for _ in 0..32 {
        let width = drs_frame(rig);
        if width == want {
            return width;
        }
    }
    panic!("the scale never reached {scale}");
}

/// Whether frames are timed here; without timings DRS cannot drop, so the sweeps skip.
fn timed(rig: &Rig) -> bool {
    rig.r.device().caps().timestamps_in_encoders
}

/// Every 1/32 step from 1 down to 0.5 and back up.
fn drs_steps() -> Vec<f32> {
    let down: Vec<f32> = (16..=32).rev().map(|k| k as f32 / 32.0).collect();
    let mut all = down.clone();
    all.extend(down.iter().rev().skip(1));
    all
}

/// Graph pool textures and buffers, and the device's textures and buffers, made so far.
fn made(rig: &Rig) -> [u64; 4] {
    let memory = rig.r.device().memory_report();
    [
        rig.r.pool().created(),
        rig.r.pool().buffers_created(),
        memory.textures_created,
        memory.buffers_created,
    ]
}

/// Sweeps every step three times; the counts after each pass.
fn sweep(rig: &mut Rig) -> Vec<[u64; 4]> {
    let mut after = Vec::new();
    for _ in 0..3 {
        for s in drs_steps() {
            let width = frame_at(rig, s);
            assert_eq!(
                width,
                euc_renderer::scaled_size([SIZE, SIZE], s)[0],
                "at {s}"
            );
        }
        after.push(made(rig));
    }
    after
}

#[test]
fn dynamic_resolution_sweeps_without_allocating() {
    // TAA at the output size, TAAU between: post, the scene and the captures keep their
    // textures and buffers through every step.
    let mut stack = scripted(PostStack::default());
    stack.taa.enabled = true;
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    if !timed(&rig) {
        return;
    }
    let after = sweep(&mut rig);
    eprintln!("made after each pass: {after:?}");
    assert_eq!(after[0], after[1], "nothing allocated in the second pass");
    assert_eq!(after[1], after[2], "nor the third");
    assert!(
        rig.post.stats().history_resets <= 1,
        "only the first frame starts TAA's history; no step restarts it"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn dynamic_resolution_sweeps_a_spatial_upscaler_without_allocating() {
    // Before FSR, TAA resolves at the render size into a render-size history: it too is
    // allocated once and read through last frame's rectangle.
    let mut stack = scripted(PostStack::default());
    stack.taa.enabled = true;
    assert!(stack.apply_setting("r.post.upscaler", &SettingValue::Text("fsr".into())));
    let Some((mut rig, _)) = taa_rig(stack) else {
        return;
    };
    if !timed(&rig) {
        return;
    }
    let after = sweep(&mut rig);
    eprintln!("made after each pass: {after:?}");
    assert_eq!(rig.post.active_upscaler(), "fsr");
    assert_eq!(after[0], after[1]);
    assert_eq!(after[1], after[2]);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_drs_frame_is_the_same_reached_by_a_sweep_or_set() {
    // Without TAA (no history) and with a fixed exposure, the frame at a scale depends only
    // on that scale: a sweep that drew larger frames first leaves nothing past the rectangle
    // that reaches the bilinear upscale.
    let target = 24.0 / 32.0;
    let Some((mut swept, _)) = taa_rig(scripted(manual(9.0))) else {
        return;
    };
    if !timed(&swept) {
        return;
    }
    for s in drs_steps().into_iter().chain([1.0, 0.5, target]) {
        frame_at(&mut swept, s);
    }
    let Some((mut set, _)) = taa_rig(scripted(manual(9.0))) else {
        return;
    };
    frame_at(&mut set, target);
    let [w, h] = euc_renderer::scaled_size([SIZE, SIZE], target);
    assert_eq!(swept.read(Stage::PreUpscale).len(), (w * h) as usize);
    assert_eq!(swept.read(Stage::PreUpscale), set.read(Stage::PreUpscale));
    assert_eq!(swept.read(Stage::Final), set.read(Stage::Final));
}

/// Runs `COMPACT_ROUND_WGSL`'s `compact_round` on the GPU over `values` (each as red, green and
/// blue), in place in a storage buffer.
fn gpu_compact_round(device: &Device, values: &[f32]) -> Vec<f32> {
    gpu_map(
        device,
        "compact round",
        euc_post::shaders::COMPACT_ROUND_WGSL,
        "compact_round",
        values,
    )
}

/// Runs the WGSL function `call` (vec3 to vec3, defined in `wgsl`) on each of `values` as a grey
/// colour in a compute pipeline labelled `label`, returning four floats a value (the result,
/// then 0).
fn gpu_map(device: &Device, label: &str, wgsl: &str, call: &str, values: &[f32]) -> Vec<f32> {
    use euc_rhi::{
        BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
        BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, PipelineDesc, ShaderLibrary,
        ShaderStages,
    };
    let source = format!(
        "{wgsl}
@group(0) @binding(0) var<storage, read_write> data: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    data[id.x] = vec4<f32>({call}(data[id.x].xyz), 0.0);
}}
"
    );
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            label,
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: label.into(),
            shader: library.stage(&source, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|v| [*v, *v, *v, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    let size = bytes.len() as u64;
    let data = device
        .create_buffer_init(
            &BufferDesc::new(
                format!("{label} data"),
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
            ),
            &bytes,
        )
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            label,
            layout,
            vec![BindingResource::buffer(data)],
        ))
        .unwrap();
    device.submit_with(label, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new(label));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(values.len() as u32, 1, 1);
        encoder.end_compute_pass();
    });
    device
        .read_buffer(data, 0, size)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// The bits `Rg11b10Ufloat` stores a channel's `v` as, with `mantissa_bits` (6 or 5), or None
/// when the format cannot hold `v` exactly.
fn ufloat_bits(v: f32, mantissa_bits: i32) -> Option<u32> {
    if v == 0.0 {
        return Some(0);
    }
    if v.is_nan() || v < 0.0 || !v.is_finite() {
        return None;
    }
    let scale = (1u32 << mantissa_bits) as f32;
    let e = (((v.to_bits() >> 23) & 0xff) as i32 - 127).max(-14);
    let pow2 = |e: i32| f32::from_bits(((e + 127) as u32) << 23);
    let fraction = v * pow2(-e);
    let (exponent, mantissa) = if fraction < 1.0 {
        (0, fraction * scale)
    } else {
        (e + 15, (fraction - 1.0) * scale)
    };
    (mantissa.fract() == 0.0 && (0..31).contains(&exponent))
        .then(|| ((exponent as u32) << mantissa_bits) | mantissa as u32)
}

/// POST-23 (PR 906 review C2): the TAA shader's rounding for a compact colour history matches its
/// CPU twin bit for bit, and every result is a value `Rg11b10Ufloat` holds exactly: the top of
/// the range clamps to 65024 (64512 in blue), Inf to the same, NaN, 0 and below to 0, a
/// denormal stays one, and a value half a step above a representable one rounds to the even.
#[test]
fn the_compact_history_rounding_matches_its_cpu_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut values = vec![
        0.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        65504.0,
        65280.0,
        65024.0,
        64600.0,
        64512.0,
        1.0,
        // Half a red step above 1, and one and a half: ties go to the even mantissa.
        1.0 + 0.5 / 64.0,
        1.0 + 1.5 / 64.0,
        // The same in blue's 5-bit steps.
        1.0 + 0.5 / 32.0,
        1.0 + 1.5 / 32.0,
        0.288_085_94,
        // Denormals of the format: 3 and 2.5 steps of 2^-20, and below half a step.
        3.0 * 2f32.powi(-20),
        2.5 * 2f32.powi(-20),
        0.4 * 2f32.powi(-20),
        2f32.powi(-14),
        f32::MIN_POSITIVE / 2.0,
    ];
    // A log sweep from 1e-7 to 1e5.
    values.extend((0..2400).map(|i| 10f32.powf(-7.0 + i as f32 / 200.0)));
    let gpu = gpu_compact_round(&device, &values);
    for (i, v) in values.iter().enumerate() {
        let cpu = euc_post::taa_compact_round([*v; 3]);
        let got = [gpu[i * 4], gpu[i * 4 + 1], gpu[i * 4 + 2]];
        assert_eq!(
            got.map(f32::to_bits),
            cpu.map(f32::to_bits),
            "{v}: gpu {got:?} cpu {cpu:?}"
        );
        for (c, bits) in [(cpu[0], 6), (cpu[1], 6), (cpu[2], 5)] {
            let stored = ufloat_bits(c, bits).unwrap_or_else(|| panic!("{v}: {c} not held"));
            assert_eq!(euc_rhi::ufloat_to_f32(stored, bits as u32), c, "{v}");
        }
    }
    let round = euc_post::taa_compact_round;
    assert_eq!(round([65504.0; 3]), [65024.0, 65024.0, 64512.0]);
    assert_eq!(round([f32::INFINITY; 3]), [65024.0, 65024.0, 64512.0]);
    assert_eq!(round([f32::NAN, -1.0, 0.0]), [0.0; 3]);
    assert_eq!(round([1.0 + 0.5 / 64.0; 3])[0], 1.0);
    assert_eq!(round([1.0 + 1.5 / 64.0; 3])[0], 1.0 + 2.0 / 64.0);
    assert_eq!(round([1.0 + 0.5 / 32.0; 3])[2], 1.0);
    assert_eq!(round([1.0 + 1.5 / 32.0; 3])[2], 1.0 + 2.0 / 32.0);
    assert_eq!(round([2.5 * 2f32.powi(-20); 3])[0], 2.0 * 2f32.powi(-20));
    assert_eq!(round([0.4 * 2f32.powi(-20); 3])[0], 0.0);
    // The wall lavapipe stored a step low before the shader rounded (POST-23).
    assert_eq!(round([0.288_085_94; 3])[1], 0.25 + 10.0 / 256.0);
}

/// REND-46: a view no longer drawn frees post's state for it (its exposure, uniforms, grading
/// LUTs and stage captures, and the upscaler's parameters) once the renderer says it is gone,
/// so two views then one returns the device to its one-view counts.
#[test]
fn an_undrawn_view_frees_posts_state() {
    let mut stack = fsr_stack(0.3);
    stack.upscale.scale = 0.5;
    let Some(mut rig) = Rig::new(false, stack) else {
        return;
    };
    rig.add_box(Vec3::new(0.0, 0.0, -3.0), Vec3::ONE, 0.5);
    let first = view();
    let second = View::perspective(ViewId(7), at(0.0, 0.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(at(1.0, 0.0, 0.0));
    let frame = |rig: &mut Rig, views: &[View]| {
        rig.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
    };
    let live = |rig: &Rig| {
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    let one = std::slice::from_ref(&first);
    for _ in 0..=euc_renderer::VIEW_KEEP_FRAMES + 1 {
        frame(&mut rig, one);
    }
    assert_eq!(rig.post.active_upscaler(), "fsr");
    let alone = live(&rig);
    for _ in 0..3 {
        frame(&mut rig, &[first.clone(), second.clone()]);
        let both = live(&rig);
        assert!(
            both.0 > alone.0 && both.1 > alone.1,
            "{both:?} against {alone:?}"
        );
        assert!(rig.post.view_stack(ViewId(7)).is_some());
        assert!(rig.r.device().labelled_bytes("post.fsr.params7") > 0);
        for _ in 0..euc_renderer::VIEW_KEEP_FRAMES + 2 {
            frame(&mut rig, one);
        }
        assert_eq!(live(&rig), alone, "back to the one-view counts");
        assert!(rig.post.view_stack(ViewId(7)).is_none());
        assert!(rig.post.exposure(rig.r.device(), ViewId(7)).is_err());
    }
    for label in [
        "post.fsr.params7",
        "post.exposure7",
        "post.params7",
        "post.flags7",
    ] {
        assert_eq!(rig.r.device().labelled_bytes(label), 0, "{label}");
    }
    assert!(rig.post.view_stack(ViewId(0)).is_some());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// POST-25: a nearer, light box sliding right over a dark wall, 1 render pixel a frame for
/// [`SLIDE_FRAMES`] frames and then 2. POST-24's `nearer_beside` keeps the history beside a
/// nearer edge, which is the case of the wall this edge reveals. Renders the slide at `scale`
/// with TAA, and a 4x supersampled reference of each pose without it, and returns the largest
/// and the mean error over the revealed band, as a share of the box's contrast with the wall, and
/// the largest error behind it, where the wall was revealed one or two frames before. A pixel is
/// in the band when the reference's box share fell by more than half this frame.
fn revealed_band_error(scale: f32) -> Option<(f32, f32, f32)> {
    const WALL: f32 = 0.05;
    const LIGHT: f32 = 0.8;
    let size = Vec3::new(1.0, 2.0, 0.2);
    let build = |rig: &mut Rig| {
        rig.add_box(Vec3::new(0.0, 0.0, -10.5), Vec3::new(60.0, 60.0, 1.0), WALL);
        rig.add_box(Vec3::new(-2.5, 0.0, -8.0), size, LIGHT)
    };
    let pose = |rig: &mut Rig, cube: InstanceId, frame: u32, pixels: u32| -> View {
        // One render pixel at the box's depth.
        let p = view().projection_matrix();
        let step = 2.0 * 8.0 / (p.at(0, 0) * SIZE as f32 * scale);
        let moved = if frame <= SLIDE_FRAMES {
            frame as f32
        } else {
            SLIDE_FRAMES as f32 + 2.0 * (frame - SLIDE_FRAMES) as f32
        };
        let x = -2.5 + f64::from(moved * step);
        rig.r
            .scene_mut()
            .set_transform(cube, at(x, 0.0, -8.0), Quat::IDENTITY, size)
            .expect("box");
        View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, pixels, pixels)
            .looking_at(at(0.0, 0.0, -1.0))
    };
    let frames = SLIDE_FRAMES * 2 + 1;

    // The exposure that keeps the box well under white.
    let mut rig = Rig::new(false, quiet())?;
    let cube = build(&mut rig);
    let v = pose(&mut rig, cube, 0, SIZE);
    rig.render_view(&v, 1, 1.0 / 60.0);
    let brightest = rig
        .read(Stage::PreUpscale)
        .iter()
        .map(|p| p[1])
        .fold(0.0f32, f32::max);
    let ev = ev100_from_luminance(brightest * 2.0);

    // The references: each pose alone, supersampled and box-filtered to `SIZE`.
    let ss = 4;
    let mut references = Vec::new();
    for frame in 0..frames {
        let mut rig = Rig::new(false, manual(ev))?;
        let cube = build(&mut rig);
        let v = pose(&mut rig, cube, frame, SIZE * ss);
        rig.render_view(&v, 1, 1.0 / 60.0);
        let big = rig
            .post
            .read_capture(rig.r.device(), ViewId(0), Stage::Final)
            .expect("capture")
            .to_f32()
            .expect("texels");
        let mut small = vec![0.0f32; (SIZE * SIZE) as usize];
        for (i, p) in big.iter().enumerate() {
            let (x, y) = (i as u32 % (SIZE * ss) / ss, i as u32 / (SIZE * ss) / ss);
            small[(y * SIZE + x) as usize] += decode(*p)[1] / (ss * ss) as f32;
        }
        references.push(small);
    }
    let (wall, light) = {
        let r = &references[0];
        let wall = r[(32 * SIZE + 60) as usize];
        let light = r.iter().copied().fold(0.0f32, f32::max);
        (wall, light)
    };
    assert!(light - wall > 0.05, "wall {wall} box {light}");
    let share = |g: f32| (g - wall) / (light - wall);

    let mut stack = manual(ev);
    stack.taa.enabled = true;
    stack.upscale.scale = scale;
    let mut rig = Rig::new(false, stack)?;
    let cube = build(&mut rig);
    let (mut most, mut sum, mut count, mut trail) = (0.0f32, 0.0f32, 0u32, 0.0f32);
    for frame in 0..frames {
        let v = pose(&mut rig, cube, frame, SIZE);
        rig.render_view(&v, 1, 1.0 / 60.0);
        if frame < 4 {
            continue;
        }
        let out = rig.read(Stage::Final);
        let now = &references[frame as usize];
        let (before, earlier) = (
            &references[frame as usize - 1],
            &references[frame as usize - 3],
        );
        // The box's middle rows, clear of its top and bottom edges.
        for y in 26..38 {
            for x in 0..SIZE {
                let i = (y * SIZE + x) as usize;
                let error = (share(decode(out[i])[1]) - share(now[i])).abs();
                if share(before[i]) - share(now[i]) > 0.5 {
                    most = most.max(error);
                    sum += error;
                    count += 1;
                } else if share(earlier[i]) - share(now[i]) > 0.5 {
                    trail = trail.max(error);
                }
            }
        }
    }
    assert!(count >= SLIDE_FRAMES, "the band was found: {count} pixels");
    Some((most, sum / count as f32, trail))
}

#[test]
fn taa_does_not_trail_a_slowly_moving_solid_edge() {
    for (scale, bound) in [(1.0, SLIDE_BAND_TAA), (0.67, SLIDE_BAND_TAAU)] {
        let Some((most, mean, trail)) = revealed_band_error(scale) else {
            return;
        };
        eprintln!(
            "slide at {scale}: revealed band error largest {most}, mean {mean}; behind it {trail}"
        );
        assert!(most <= bound, "scale {scale}: {most}");
        // Nothing trails: a frame or two later the wall is settled.
        assert!(trail <= SLIDE_TRAIL, "scale {scale}: {trail}");
    }
}

/// Frames the box moves 1 render pixel a frame before it moves 2.
const SLIDE_FRAMES: u32 = 8;
// Measured on lavapipe (POST-25), as errors of a pixel against the supersampled reference, as a
// share of the box's contrast with the wall. The band the edge revealed this frame: largest 0.175
// at TAA 1 and 0.269 at TAAU 0.67 (means 0.048 and 0.053), the jitter and reconstruction of an
// edge one pixel away, not history. Behind it, revealed one or two frames before: 0.013 and
// 0.010, so nothing trails. Each bound is the measurement plus about 30%, for a person to approve.
const SLIDE_BAND_TAA: f32 = 0.23;
const SLIDE_BAND_TAAU: f32 = 0.35;
const SLIDE_TRAIL: f32 = 0.02;

/// POST-30: post's entry rule runs the same on the GPU as its CPU twin: NaN to 0, an infinity or
/// anything past the largest finite half float to 65504 with its sign, the rest unchanged. The
/// rule reads the float's bits, so a compiler that assumes finite floats cannot drop it.
#[test]
fn the_hdr_entry_rule_matches_its_cpu_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut values = vec![
        0.0,
        -0.0,
        -1.0,
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        65504.0,
        65504.5,
        65520.0,
        -65520.0,
        1.0e6,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
        f32::MIN_POSITIVE / 2.0,
        1.0,
    ];
    values.extend((0..400).map(|i| 10f32.powf(-7.0 + i as f32 / 30.0)));
    let gpu = gpu_map(
        &device,
        "hdr finite",
        euc_post::shaders::HDR_FINITE_WGSL,
        "hdr_finite",
        &values,
    );
    for (i, v) in values.iter().enumerate() {
        let cpu = euc_post::hdr_finite([*v; 3]);
        let got = [gpu[i * 4], gpu[i * 4 + 1], gpu[i * 4 + 2]];
        // A denormal may flush to zero on the GPU (WGSL allows it).
        let flushed = v.is_finite() && v.abs() < f32::MIN_POSITIVE && got == [0.0; 3];
        assert!(
            flushed || got.map(f32::to_bits) == cpu.map(f32::to_bits) || (*v == 0.0 && got == cpu),
            "{v}: gpu {got:?} cpu {cpu:?}"
        );
        assert!(got.iter().all(|c| c.is_finite()), "{v}: {got:?}");
    }
    let rule = euc_post::hdr_finite;
    assert_eq!(
        rule([f32::INFINITY, f32::NAN, f32::NEG_INFINITY]),
        [65504.0, 0.0, -65504.0]
    );
    assert_eq!(rule([1.0e6, 65504.0, 3.0]), [65504.0, 65504.0, 3.0]);
}

/// The sunlit red the 3D web smoke drew teal (VER-32, POST-30): red past a half float's range,
/// which SwiftShader stores as +Inf, green and blue well inside it.
const PAST_RED: [f32; 3] = [f32::INFINITY, 9000.0, 8000.0];
/// The same red at the largest finite half float, as lavapipe stores it.
const TOP_RED: [f32; 3] = [65504.0, 9000.0, 8000.0];

/// POST-30, pinned to the cause: a channel post receives as +Inf keeps its hue to the output,
/// and draws as the same channel at the largest finite half float does, with TAA and bloom on
/// or off. Without the entry rule the quiet stack drew it teal (red 3 of 255) and TAA black.
#[test]
fn a_channel_past_a_half_float_keeps_its_hue() {
    for (name, stack) in [
        ("default", PostStack::default()),
        ("quiet", quiet()),
        ("manual", manual(14.0)),
    ] {
        let mut outs = Vec::new();
        for red in [PAST_RED, TOP_RED] {
            let Some(mut rig) = Rig::new(true, stack.clone()) else {
                return;
            };
            rig.show(|x, _| if x < 32 { red } else { [3000.0; 3] });
            rig.render(40, 1.0 / 60.0);
            outs.push(rig.read(Stage::Final));
        }
        let (past, top) = (px(&outs[0], 16, 32), px(&outs[1], 16, 32));
        assert!(
            past[0] > past[1] && past[0] > past[2],
            "{name}: +Inf red drew {past:?}, not red"
        );
        assert_close(
            &outs[0],
            &outs[1],
            &[],
            &format!("{name}: +Inf red against 65504"),
        );
        let _ = top;
    }
}

/// Every texel of `a` within 2 of 255 of `b`'s, except at `skip` (x, y).
fn assert_close(a: &[[f32; 4]], b: &[[f32; 4]], skip: &[(u32, u32)], what: &str) {
    for y in 0..SIZE {
        for x in 0..SIZE {
            if skip.contains(&(x, y)) {
                continue;
            }
            let (p, q) = (px(a, x, y), px(b, x, y));
            assert!(
                (0..3).all(|c| (p[c] - q[c]).abs() <= 2.0 / 255.0),
                "{what}: ({x}, {y}) drew {p:?}, against {q:?}"
            );
        }
    }
}

/// POST-30 (`reviews/ver32-webgpu-bug-ruling.md`): HDR values up to and beyond the largest finite
/// half float, and non-finite ones, go through the default stack (TAA past its history length,
/// bloom, auto exposure, AgX by the LUT) to a defined, hue-keeping output, on both TAA history
/// formats, on a device with a browser's WebGPU profile.
#[test]
fn bright_and_non_finite_hdr_keeps_its_hue_through_post() {
    // Three bands of log ramps from 0.5 to 65504 across x (red-dominant, blue-dominant, white),
    // then a band of faults in a grey surround: +Inf red at x 8..12 and a NaN green at (24, 56).
    // The reference is the same image with the +Inf at 65504 and the NaN at 0.
    const HUES: [[f32; 3]; 3] = [[1.0, 0.15, 0.12], [0.12, 0.2, 1.0], [1.0, 1.0, 1.0]];
    const NAN_AT: (u32, u32) = (24, 56);
    let ramp = |x: u32| 0.5 * (65504.0f32 / 0.5).powf(x as f32 / (SIZE - 1) as f32);
    let image = |faults: bool| {
        move |x: u32, y: u32| -> [f32; 3] {
            let band = (y / 16) as usize;
            if band < 3 {
                return HUES[band].map(|h| h * ramp(x));
            }
            match (x, y) {
                (8..12, 52..60) if faults => PAST_RED,
                (8..12, 52..60) => TOP_RED,
                p if p == NAN_AT => [2000.0, if faults { f32::NAN } else { 0.0 }, 2000.0],
                _ => [2000.0; 3],
            }
        }
    };
    let frames = euc_post::TAA_MAX_HISTORY as u32 + 8;
    for compact in [true, false] {
        let mut outs = Vec::new();
        for faults in [true, false] {
            let desc = euc_rhi::DeviceDesc {
                web_profile: true,
                rg11b10_renderable: compact,
                ..euc_rhi::DeviceDesc::for_test()
            };
            let Some(device) = Device::for_test(Device::headless_with(&desc)) else {
                return;
            };
            let format = taa_history_format(device.caps(), false);
            if compact != (format == TAA_COMPACT_FORMAT) {
                // The adapter cannot render the compact format; the other pass covers it.
                break;
            }
            let mut names = vec![
                format!("{TAA_HISTORY}.current"),
                format!("{TAA_AUX}.current"),
                euc_post::POST_COLOR.to_string(),
            ];
            names.extend((0..8).map(|i| format!("post.bloom.{i}")));
            let copies: Vec<(String, AuxCopy)> = names
                .iter()
                .map(|n| (n.clone(), AuxCopy::default()))
                .collect();
            let readback: Vec<Box<dyn RenderFeature>> =
                vec![Box::new(AuxReadback::of(copies.clone()))];
            let Some(mut rig) = Rig::build_on(
                device,
                true,
                PostStack::default(),
                Vec::new(),
                readback,
                RendererDesc::default(),
            ) else {
                return;
            };
            rig.show(image(faults));
            rig.render(frames, 1.0 / 60.0);
            let tag = format!("{format:?} history, faults {faults}");
            // Nothing post keeps or hands on holds a non-finite value: the history, aux, bloom
            // mips and composite, and each stage it captures after its input.
            let mut read = Vec::new();
            for (name, copy) in &copies {
                let Some(texture) = *copy.lock().unwrap() else {
                    continue;
                };
                read.push(name.as_str());
                let texels = rig.r.device().read_texture_f32(texture).expect(name);
                let bad = texels.iter().flatten().find(|v| !v.is_finite());
                assert!(bad.is_none(), "{tag}: {name} holds {bad:?}");
            }
            assert!(
                read.len() >= 5 && read.iter().any(|n| n.starts_with("post.bloom.")),
                "{tag}: read only {read:?}"
            );
            for stage in [Stage::PostUpscale, Stage::PreGrade, Stage::Final] {
                let texels = rig.read(stage);
                let bad = texels.iter().flatten().find(|v| !v.is_finite());
                assert!(bad.is_none(), "{tag}: {stage:?} holds {bad:?}");
            }
            outs.push(rig.read(Stage::Final));
        }
        let [faulty, reference] = outs.as_slice() else {
            continue;
        };
        let tag = if compact {
            "compact history"
        } else {
            "Rgba16Float history"
        };
        // Along each ramp the dominant channel stays dominant and the output does not darken.
        let luma = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for (band, hue) in HUES.iter().enumerate() {
            let y = band as u32 * 16 + 8;
            let dominant = (0..3).max_by(|a, b| hue[*a].total_cmp(&hue[*b])).unwrap();
            let mut brightest = 0.0f32;
            for x in 0..SIZE {
                let c = px(faulty, x, y);
                if hue[0] != hue[1] {
                    for other in (0..3).filter(|o| *o != dominant) {
                        assert!(
                            c[dominant] + 1.0 / 255.0 >= c[other],
                            "{tag}: band {band} at {x} drew {c:?}"
                        );
                    }
                }
                let l = luma(c);
                assert!(
                    l + 2.0 / 255.0 >= brightest,
                    "{tag}: band {band} darkened at {x}: {l} after {brightest}"
                );
                brightest = brightest.max(l);
            }
        }
        let past = px(faulty, 10, 56);
        assert!(
            past[0] > past[1] && past[0] > past[2],
            "{tag}: +Inf red drew {past:?}"
        );
        // +Inf draws as 65504 does, and the NaN as 0 does, everywhere outside TAA's 3x3
        // neighbourhood of the NaN.
        let (nx, ny) = NAN_AT;
        let near: Vec<(u32, u32)> = (ny - 1..=ny + 1)
            .flat_map(|y| (nx - 1..=nx + 1).map(move |x| (x, y)))
            .collect();
        assert_close(faulty, reference, &near, tag);
    }
}

/// POST-31: a field bright enough to saturate the bloom chain (the 3D web fixture's sunlit red
/// is about 26 000) leaves every bloom level finite and below the largest finite half float,
/// under the web profile. The chain holds an eighth of the bloom, so its sums stay in range;
/// before, the up passes' additive blending saturated `post.bloom.0` past 65504, which lavapipe
/// stores as 65504 and SwiftShader as +Inf. The strict bound is what fails without the change on
/// lavapipe, which never stores +Inf.
#[test]
fn a_bright_field_leaves_every_bloom_level_within_half_range() {
    let desc = euc_rhi::DeviceDesc {
        web_profile: true,
        ..euc_rhi::DeviceDesc::for_test()
    };
    let Some(device) = Device::for_test(Device::headless_with(&desc)) else {
        return;
    };
    let names: Vec<String> = (0..euc_post::BLOOM_MAX_LEVELS)
        .map(|i| format!("post.bloom.{i}"))
        .collect();
    let copies: Vec<(String, AuxCopy)> = names
        .iter()
        .map(|n| (n.clone(), AuxCopy::default()))
        .collect();
    let readback: Vec<Box<dyn RenderFeature>> = vec![Box::new(AuxReadback::of(copies.clone()))];
    let Some(mut rig) = Rig::build_on(
        device,
        true,
        PostStack::default(),
        Vec::new(),
        readback,
        RendererDesc::default(),
    ) else {
        return;
    };
    rig.show(|_, _| [60000.0, 26000.0, 20000.0]);
    rig.render(8, 1.0 / 60.0);
    let (mut levels, mut peak) = (0, 0.0f32);
    for (name, copy) in &copies {
        let Some(texture) = *copy.lock().unwrap() else {
            continue;
        };
        levels += 1;
        let texels = rig.r.device().read_texture_f32(texture).expect(name);
        for v in texels.iter().flatten() {
            assert!(
                v.is_finite() && v.abs() < 65504.0,
                "{name} holds {v}: a half float saturated"
            );
            peak = peak.max(*v);
        }
    }
    assert!(levels >= 3, "read only {levels} levels");
    // In the bloom's own units the field is past a half float's range: unscaled, the chain
    // would have saturated.
    assert!(
        peak * 8.0 > 65504.0,
        "the field is not bright enough: {peak}"
    );
}
