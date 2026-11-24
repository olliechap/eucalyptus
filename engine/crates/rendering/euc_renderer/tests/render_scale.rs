//! Render scale (POST-03): a feature answers `render_scale`, the scene is drawn at the render
//! size and the output keeps the view's size. GPU tests return early when there is no adapter.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    BuildContext, CanvasFrame, CanvasQuad, FrameInput, InstanceDesc, MaterialParams, MeshData,
    RenderFeature, RenderGraph, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

/// Answers a fixed render scale and records the views it is built for.
struct Scaler {
    scale: Option<f32>,
    seen: Arc<Mutex<Vec<View>>>,
}

impl RenderFeature for Scaler {
    fn name(&self) -> &'static str {
        "test.scaler"
    }

    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        self.scale
    }

    fn build(&mut self, view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        self.seen.lock().unwrap().push(view.clone());
    }
}

fn setup(scale: Option<f32>) -> Option<(Renderer, Arc<Mutex<Vec<View>>>)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let seen = Arc::new(Mutex::new(Vec::new()));
    r.add_feature(Box::new(Scaler {
        scale,
        seen: seen.clone(),
    }))
    .unwrap();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams {
        base_color: [0.8, 0.2, 0.2, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
    desc.material = material;
    scene.spawn(desc).unwrap();
    Some((r, seen))
}

fn camera() -> View {
    View::perspective(ViewId(0), WorldPos(DVec3::new(1.2, 0.8, 1.6)), 1.0, 64, 48)
        .looking_at(WorldPos::ORIGIN)
}

fn desc_of<'a>(json: &'a str, name: &str) -> &'a str {
    let key = format!("\"name\":\"view0/{name}\",\"desc\":\"");
    let start = json
        .find(&key)
        .unwrap_or_else(|| panic!("{name} not in graph"))
        + key.len();
    let end = json[start..].find(' ').unwrap() + start;
    &json[start..end]
}

#[test]
fn render_scale_sizes_scene_textures_and_keeps_the_output() {
    let Some((mut r, seen)) = setup(Some(0.5)) else {
        return;
    };
    let image = r.render_and_capture(&[camera()], ViewId(0)).unwrap();
    assert_eq!((image.width, image.height), (64, 48));
    let json = r.graph_json().unwrap();
    assert_eq!(desc_of(json, "scene.hdr"), "32x24");
    assert_eq!(desc_of(json, "gbuffer.depth"), "32x24");
    assert_eq!(desc_of(json, "scene.output"), "64x48");
    let view = seen.lock().unwrap()[0].clone();
    assert_eq!((view.width, view.height), (32, 24));
    assert_eq!(view.output_size(), [64, 48]);
    assert_eq!(view.render_ratio(), [0.5, 0.5]);
}

#[test]
fn no_answer_renders_native() {
    let Some((mut r, seen)) = setup(None) else {
        return;
    };
    r.render_and_capture(&[camera()], ViewId(0)).unwrap();
    assert_eq!(desc_of(r.graph_json().unwrap(), "scene.hdr"), "64x48");
    let view = seen.lock().unwrap()[0].clone();
    assert_eq!((view.width, view.height), (64, 48));
    assert_eq!(view.output_size(), [64, 48]);
}

/// Which quadrants of the image have anything brighter than black in them.
fn quadrants_written(image: &[u8], w: u32, h: u32) -> [bool; 4] {
    let mut written = [false; 4];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            if image[i] > 4 || image[i + 1] > 4 || image[i + 2] > 4 {
                written[(x >= w / 2) as usize + 2 * (y >= h / 2) as usize] = true;
            }
        }
    }
    written
}

#[test]
fn fallback_tonemap_covers_the_output_at_any_scale() {
    // Deferred without post: the fallback tonemap reads the half-size HDR across the whole
    // output, so the cube lands in the same place at both scales.
    let (Some((mut native, _)), Some((mut half, _))) = (setup(None), setup(Some(0.5))) else {
        return;
    };
    // A wide view where the cube covers the centre: compare where it lands.
    let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, 0.0, 1.4)), 1.2, 64, 48)
        .looking_at(WorldPos::ORIGIN);
    let a = native
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    let b = half
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    assert_eq!(quadrants_written(&a, 64, 48), [true; 4]);
    assert_eq!(quadrants_written(&b, 64, 48), [true; 4]);
    // Pixels agree away from edges: the half-size frame is stretched, not cropped.
    let mut far = 0;
    for i in (0..a.len()).step_by(4) {
        let d = (0..3)
            .map(|k| a[i + k].abs_diff(b[i + k]) as u32)
            .max()
            .unwrap();
        far += (d > 48) as u32;
    }
    assert!(far < 64 * 48 / 10, "{far} pixels differ");
}

#[test]
fn canvas_lays_out_at_the_output_size() {
    let (Some((mut native, _)), Some((mut half, _))) = (setup(None), setup(Some(0.5))) else {
        return;
    };
    let draw = |r: &mut Renderer| {
        let feature = euc_renderer::Canvas2dFeature::over_world();
        let canvas = feature.canvas();
        r.add_feature(Box::new(feature)).unwrap();
        let green = canvas.add_texture(1, 1, vec![0, 255, 0, 255]).unwrap();
        let mut frame = CanvasFrame::new(64, 48).over_world();
        let mut quad = CanvasQuad::new(green, [0, 0, 1, 1], [4, 4]);
        quad.size = [20, 10];
        frame.push(quad);
        canvas.submit(frame);
        r.render_and_capture(&[camera()], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap()
    };
    let (a, b) = (draw(&mut native), draw(&mut half));
    let green = |img: &[u8], x: u32, y: u32| {
        let i = ((y * 64 + x) * 4) as usize;
        img[i + 1] > 200 && img[i] < 40
    };
    for (x, y) in [(5, 5), (22, 12), (14, 8)] {
        assert!(green(&a, x, y) && green(&b, x, y), "({x}, {y})");
    }
    assert!(!green(&b, 26, 16));
}

// ---- Dynamic resolution without reallocation (POST-18) ----

/// Answers a scripted render scale and a fixed largest scale, as dynamic resolution does.
struct Sweeper {
    scale: Arc<Mutex<f32>>,
    max: Option<f32>,
}

impl RenderFeature for Sweeper {
    fn name(&self) -> &'static str {
        "test.sweeper"
    }

    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(*self.scale.lock().unwrap())
    }

    fn max_render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        self.max
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}
}

fn sweeper(max: Option<f32>, start: f32) -> Option<(Renderer, Arc<Mutex<f32>>)> {
    let (mut r, _) = setup(None)?;
    let scale = Arc::new(Mutex::new(start));
    r.add_feature(Box::new(Sweeper {
        scale: scale.clone(),
        max,
    }))
    .unwrap();
    Some((r, scale))
}

/// Every 1/32 step from 1 down to 0.5 and back up.
fn steps() -> Vec<f32> {
    let down: Vec<f32> = (16..=32).rev().map(|k| k as f32 / 32.0).collect();
    let mut all = down.clone();
    all.extend(down.iter().rev().skip(1));
    all
}

/// Graph pool textures and buffers, and the device's textures and buffers, made so far.
fn made(r: &Renderer) -> [u64; 4] {
    let memory = r.device().memory_report();
    [
        r.pool().created(),
        r.pool().buffers_created(),
        memory.textures_created,
        memory.buffers_created,
    ]
}

#[test]
fn a_scale_sweep_allocates_nothing_after_the_first_pass() {
    let Some((mut r, scale)) = sweeper(Some(1.0), 1.0) else {
        return;
    };
    let view = camera();
    let mut widths = Vec::new();
    let mut after = Vec::new();
    for _ in 0..3 {
        for s in steps() {
            *scale.lock().unwrap() = s;
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .unwrap();
            widths.push(desc_of(r.graph_json().unwrap(), "scene.hdr").to_string());
        }
        after.push(made(&r));
    }
    eprintln!("made after each pass: {after:?}");
    assert_eq!(after[0], after[1], "nothing allocated in the second pass");
    assert_eq!(after[1], after[2], "nor the third");
    assert!(
        widths.iter().all(|d| d == "64x48"),
        "scene textures stay at the allocation: {widths:?}"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn without_a_largest_scale_each_step_takes_its_own_size() {
    // The fixed render scale of POST-03 is unchanged: no answer allocates at the render size.
    let Some((mut r, _)) = sweeper(None, 0.5) else {
        return;
    };
    r.render_and_capture(&[camera()], ViewId(0)).unwrap();
    assert_eq!(desc_of(r.graph_json().unwrap(), "scene.hdr"), "32x24");
    // So the same sweep allocates again on every pass: the control for the test above.
    let Some((mut r, scale)) = sweeper(None, 1.0) else {
        return;
    };
    let view = camera();
    let mut after = Vec::new();
    for _ in 0..2 {
        for s in steps() {
            *scale.lock().unwrap() = s;
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .unwrap();
        }
        after.push(made(&r));
    }
    assert!(after[1][0] > after[0][0], "{after:?}");
}

#[test]
fn a_scale_reached_by_a_sweep_draws_what_it_draws_when_set() {
    let target = 24.0 / 32.0;
    let Some((mut swept, scale)) = sweeper(Some(1.0), 1.0) else {
        return;
    };
    let view = camera();
    for s in steps().into_iter().chain([0.5, 0.875, target]) {
        *scale.lock().unwrap() = s;
        swept
            .render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .unwrap();
    }
    let swept_image = swept
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap();
    assert_eq!(desc_of(swept.graph_json().unwrap(), "scene.hdr"), "64x48");
    // Set from the start, in a rectangle of the same allocation and in a texture of its own.
    for max in [Some(1.0), None] {
        let Some((mut set, _)) = sweeper(max, target) else {
            return;
        };
        let image = set
            .render_and_capture(std::slice::from_ref(&view), ViewId(0))
            .unwrap();
        assert_eq!(
            image.bytes, swept_image.bytes,
            "the same frame at {target} (largest scale {max:?})"
        );
    }
}
