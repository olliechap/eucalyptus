//! A game's own last word on the picture (POST-42): a feature that asks for `POST_GRADED` gets
//! the finished picture and writes the output itself, in a window as well as offscreen. The
//! feature here also uses the instance flags kept for the game (REND-69). Each test returns
//! early without an adapter.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, WorldPos};
use euc_post::{PostFeature, PostHandle, LENS_COLOR, POST_COLOR, POST_GRADED, POST_LIGHT};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, SCENE_WGSL, USER_FLAGS_WGSL, VIEW_WGSL};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, InstanceDesc, InstanceId, MaterialId, MaterialParams,
    MeshData, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer,
    RendererDesc, ResourceUse, TextureRead, UseKind, View, ViewId, ViewTarget, FLAG_USER_0,
    FLAG_USER_1, FLAG_USER_2, GBUFFER_IDS, OUTPUT, SCENE_HDR,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle,
    ShaderStages, StoreOp, Texture, TextureDesc, TextureUsage,
};

const W: u32 = 96;
const H: u32 = 64;

/// Turns the pixels of instances with a game flag to their negative, and copies the rest.
const NEGATIVE_WGSL: &str = r#"
@group(2) @binding(0) var picture: texture_2d<f32>;
@group(2) @binding(1) var ids: texture_2d<u32>;

@fragment
fn fs_negative(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(pos.xy), 0);
    // The G-buffer is at the render size, which `r.post.scale` makes smaller than the output.
    let uv = pos.xy / vec2<f32>(textureDimensions(picture));
    let last = vec2<i32>(u_view.viewport.xy) - vec2<i32>(1);
    let px = min(vec2<i32>(uv * u_view.viewport.xy), last);
    let id = textureLoad(ids, px, 0).x & SLOT_MASK;
    if (id != 0u && user_flags(id - 1u) == INSTANCE_USER_1) {
        return vec4<f32>(1.0 - c.rgb, c.a);
    }
    return c;
}
"#;

/// What the feature saw of the graph while it built.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    output: Option<(u32, u32, Format)>,
    graded: Option<(u32, u32, Format)>,
    /// The texture `POST_LIGHT` names.
    light: Option<&'static str>,
}

#[derive(Default)]
struct Shared {
    seen: Seen,
    /// Read the picture but draw nothing.
    idle: bool,
}

struct Negative {
    shared: Arc<Mutex<Shared>>,
    gpu: Option<(PipelineHandle, BindGroupLayout)>,
}

impl RenderFeature for Negative {
    fn name(&self) -> &'static str {
        "test.negative"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Post, POST_GRADED, UseKind::Read),
            ResourceUse::new(InsertionPoint::Post, POST_LIGHT, UseKind::Read),
            ResourceUse::new(InsertionPoint::Post, OUTPUT, UseKind::Write),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let entries = [
            BindingType::TEXTURE_2D_UNFILTERED,
            BindingType::TEXTURE_2D_UINT,
        ];
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.negative",
                entries
                    .into_iter()
                    .zip(0..)
                    .map(|(ty, slot)| BindGroupLayoutEntry::new(slot, ShaderStages::FRAGMENT, ty))
                    .collect(),
            ))?;
        let source =
            format!("{VIEW_WGSL}{SCENE_WGSL}{USER_FLAGS_WGSL}{FULLSCREEN_WGSL}{NEGATIVE_WGSL}");
        let vertex = ctx.shaders.stage(&source, "vs_fullscreen");
        let mut desc = GraphicsPipelineDesc::new("test.negative", vertex);
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_negative"));
        desc.color_targets = vec![ColorTarget::new(ctx.output_format)];
        desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        self.gpu = Some((pipeline, layout));
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let desc = |name: &str| graph.texture(name).and_then(|t| graph.texture_desc(t));
        let mut shared = self.shared.lock().unwrap();
        shared.seen = Seen {
            output: desc(OUTPUT).map(|d| (d.width, d.height, d.format)),
            graded: desc(POST_GRADED).map(|d| (d.width, d.height, d.format)),
            light: [LENS_COLOR, POST_COLOR, SCENE_HDR]
                .into_iter()
                .find(|name| {
                    let light = graph.texture(POST_LIGHT);
                    light.is_some() && graph.texture(name) == light
                }),
        };
        let Some((pipeline, layout)) = self.gpu.filter(|_| !shared.idle) else {
            return;
        };
        // Without post's picture, leave the output to whoever else draws it.
        if graph.texture(POST_GRADED).is_none() {
            return;
        }
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        graph.add_pass(
            "test.negative",
            InsertionPoint::Post,
            PassKind::Raster,
            move |pass| {
                let [picture, ids] = [POST_GRADED, GBUFFER_IDS].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                if let Some(out) = pass.texture(OUTPUT) {
                    pass.color_target(0, out, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(picture), Some(ids), Some(view)) = (
                        picture.and_then(|t| ctx.texture(t)),
                        ids.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "test.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        "test.negative",
                        layout,
                        [picture, ids].map(BindingResource::Texture),
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    post: PostHandle,
    shared: Arc<Mutex<Shared>>,
    /// A picture the test owns, as a window's is.
    window: Texture,
    material: MaterialId,
    left: InstanceId,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

impl Rig {
    /// Two glowing cubes side by side, and the feature when `asks`, added before post.
    fn new(asks: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let shared = Arc::<Mutex<Shared>>::default();
        if asks {
            r.add_feature(Box::new(Negative {
                shared: shared.clone(),
                gpu: None,
            }))
            .expect("negative");
        }
        let feature = PostFeature::new();
        let post = feature.handle();
        post.update(|stack| stack.taa.enabled = false);
        r.add_feature(Box::new(feature)).expect("post");
        let desc = TextureDesc::d2(
            "test.window",
            W,
            H,
            RendererDesc::default().output_format,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        );
        let window = device.create_texture(&desc).expect("window");
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.7))
            .expect("mesh");
        let cube = scene.meshes_mut().single(mesh).expect("cube");
        let mut glow = |emissive| {
            let params = MaterialParams {
                base_color: [0.0, 0.0, 0.0, 1.0],
                emissive,
                ..MaterialParams::default()
            };
            scene.add_material(params)
        };
        let (red, blue) = (glow([0.6, 0.1, 0.1]), glow([0.1, 0.1, 0.6]));
        let mut cube_at = |x: f64, material| {
            let mut desc = InstanceDesc::new(cube, at(x, 0.0, -4.0));
            desc.material = material;
            scene.spawn(desc).expect("cube")
        };
        let left = cube_at(-1.6, red);
        cube_at(1.6, blue);
        Some(Self {
            r,
            post,
            shared,
            window,
            material: blue,
            left,
        })
    }

    fn picture(&mut self, windowed: bool) -> Vec<u8> {
        let view = View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, W, H);
        let mut view = view.looking_at(at(0.0, 0.0, -1.0));
        if windowed {
            view = view.with_target(ViewTarget::Texture(self.window));
        }
        let input = FrameInput {
            views: &[view],
            time: 0.0,
        };
        self.r.render(&input).expect("frame");
        if windowed {
            return self.r.device().read_texture_rgba8(self.window).unwrap();
        }
        self.r.capture(ViewId(0)).unwrap().to_rgba8().unwrap()
    }

    fn ran(&self, pass: &str) -> bool {
        let passes = &self.r.last_report().passes;
        passes.iter().any(|p| p == &format!("view0/{pass}"))
    }
}

/// The picture's colour in the middle of the left cube, then of the right one.
fn middles(picture: &[u8]) -> [[u8; 3]; 2] {
    [W / 4, W * 3 / 4].map(|x| {
        let i = ((H / 2 * W + x) * 4) as usize;
        [picture[i], picture[i + 1], picture[i + 2]]
    })
}

/// What the shader's `1 - c` makes of a stored colour: the output's format is sRGB, which a
/// read and a write convert.
fn negative(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| {
        let v = f32::from(v) / 255.0;
        let light = if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
        let dark = 1.0 - light;
        let back = if dark <= 0.003_130_8 {
            dark * 12.92
        } else {
            1.055 * dark.powf(1.0 / 2.4) - 0.055
        };
        (back * 255.0).round() as u8
    })
}

fn near(got: [[u8; 3]; 2], want: [[u8; 3]; 2]) {
    let off = got.iter().flatten().zip(want.iter().flatten());
    let worst = off.map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(worst <= 2, "got {got:?}, want {want:?}");
}

#[test]
fn a_feature_changes_the_finished_picture_in_a_window_and_offscreen() {
    let (Some(mut plain), Some(mut rig)) = (Rig::new(false), Rig::new(true)) else {
        eprintln!("no adapter: skipped");
        return;
    };
    let format = RendererDesc::default().output_format;
    for windowed in [false, true] {
        let want = plain.picture(windowed);
        assert!(plain.ran("post.tonemap"));
        assert!(!plain.ran("post.tonemap_graded"), "nobody asked for it");
        let report = plain.r.last_report();
        assert!(!report.culled.iter().any(|p| p.contains("post.tonemap")));
        let [left, right] = middles(&want);
        assert!(left[0] > 60 && right[2] > 60, "{left:?} {right:?}");

        // Nothing is flagged, so the feature writes back what it read, byte for byte.
        scene_flags(&mut rig, 0);
        rig.r
            .scene_mut()
            .set_material_user_flags(rig.material, 0)
            .unwrap();
        assert!(rig.picture(windowed) == want, "windowed: {windowed}");
        assert!(rig.ran("post.tonemap_graded") && rig.ran("test.negative"));
        assert!(!rig.ran("post.tonemap"), "its picture was never seen");
        let seen = rig.shared.lock().unwrap().seen;
        assert_eq!(seen.output, Some((W, H, format)), "windowed: {windowed}");
        assert_eq!(seen.graded, seen.output);

        // The game's flag on the left cube itself, then on the right cube's material.
        rig.r
            .scene_mut()
            .set_user_flags(rig.left, FLAG_USER_1)
            .unwrap();
        near(middles(&rig.picture(windowed)), [negative(left), right]);
        let scene = rig.r.scene_mut();
        scene.set_user_flags(rig.left, FLAG_USER_0).unwrap();
        scene
            .set_material_user_flags(rig.material, FLAG_USER_1)
            .unwrap();
        near(middles(&rig.picture(windowed)), [left, negative(right)]);
        // A shader sees an instance's flags and its material's together.
        scene_flags(&mut rig, FLAG_USER_2);
        near(middles(&rig.picture(windowed)), [left, right]);

        // A frame in which the feature draws nothing still has a picture.
        rig.shared.lock().unwrap().idle = true;
        assert!(rig.picture(windowed) == want);
        assert!(rig.ran("post.tonemap") && !rig.ran("post.tonemap_graded"));
        rig.shared.lock().unwrap().idle = false;
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Flags every instance, so the right cube has `flags` beside its material's.
fn scene_flags(rig: &mut Rig, flags: u32) {
    let scene = rig.r.scene_mut();
    let ids: Vec<InstanceId> = (0..2)
        .filter_map(|slot| scene.slot_instance(slot))
        .collect();
    assert_eq!(ids.len(), 2);
    for id in ids {
        scene.set_user_flags(id, flags).unwrap();
    }
}

/// POST-43: the chip's clock runs in a game that takes over the output too.
#[test]
fn the_gpu_pace_is_timed_with_a_reader() {
    let Some(mut rig) = Rig::new(true) else {
        return;
    };
    rig.post.time_gpu_pace(true);
    for _ in 0..6 {
        rig.picture(false);
        rig.r.device().wait_idle().unwrap();
    }
    let timed = rig.r.device().caps().timestamps_in_encoders;
    assert_eq!(rig.post.gpu_pace().is_some(), timed);
}

#[test]
fn marks_stay_on_their_things_at_half_the_render_scale() {
    let (Some(mut plain), Some(mut rig)) = (Rig::new(false), Rig::new(true)) else {
        eprintln!("no adapter: skipped");
        return;
    };
    for r in [&plain, &rig] {
        r.post.force_render_scale(Some(0.5));
    }
    let [left, right] = middles(&plain.picture(true));
    let scene = rig.r.scene_mut();
    scene.set_user_flags(rig.left, FLAG_USER_1).unwrap();
    near(middles(&rig.picture(true)), [negative(left), right]);
    let scene = rig.r.scene_mut();
    scene.set_user_flags(rig.left, 0).unwrap();
    scene
        .set_material_user_flags(rig.material, FLAG_USER_1)
        .unwrap();
    near(middles(&rig.picture(true)), [left, negative(right)]);
}

#[test]
fn with_post_off_the_output_is_the_renderers_own() {
    let (Some(mut plain), Some(mut rig)) = (Rig::new(false), Rig::new(true)) else {
        eprintln!("no adapter: skipped");
        return;
    };
    for r in [&mut plain, &mut rig] {
        assert!(r.r.set_feature_enabled(PostFeature::NAME, false));
    }
    let want = plain.picture(true);
    assert!(middles(&want)[0][0] > 60);
    assert!(rig.picture(true) == want);
    assert!(rig.ran("renderer.tonemap") && !rig.ran("test.negative"));
}

#[test]
fn the_light_the_last_step_reads_has_one_name_whatever_is_on() {
    let Some(mut rig) = Rig::new(true) else {
        eprintln!("no adapter: skipped");
        return;
    };
    for (bloom, lens) in [(true, true), (true, false), (false, true), (false, false)] {
        rig.post.update(|stack| {
            stack.bloom.enabled = bloom;
            stack.lens.vignette = lens;
        });
        rig.picture(false);
        let want = match (lens, bloom) {
            (true, _) => LENS_COLOR,
            (_, true) => POST_COLOR,
            _ => SCENE_HDR,
        };
        let light = rig.shared.lock().unwrap().seen.light;
        assert_eq!(light, Some(want), "bloom {bloom}, lens {lens}");
    }
}
