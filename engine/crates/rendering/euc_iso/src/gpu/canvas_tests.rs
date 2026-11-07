//! ISO-07c: a GPU frame shown through the canvas pass against the same scene drawn on the CPU
//! and streamed into the canvas (REND-27). GPU tests run on whatever adapter is present
//! (lavapipe in CI) and return early, saying so, when there is none.

use std::sync::Arc;

use euc_math::{Vec2, WorldPos};
use euc_renderer::{
    BitmapFont, Canvas2d, Canvas2dFeature, CanvasFrame, CanvasLight, CanvasLighting, CanvasQuad,
    CanvasTexture, PipelineKind, Renderer, RendererDesc, RendererSettings, View, ViewId,
};
use euc_rhi::Device;

use crate::frame_tests::{person, scene};
use crate::tests::STRICT;
use crate::{Draw, IsoFrame, IsoGpu, IsoGpuCanvas, IsoProjection, Paint, Prim};

const W: u32 = 160;
const H: u32 = 90;
/// ISO-07a's tolerance: at most 0.2% of the canvas may differ.
const MAX_DIFFERING: f64 = 0.002;

fn device() -> Option<Device> {
    match Device::headless() {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("euc_iso GPU test skipped: no GPU adapter ({e})");
            None
        }
    }
}

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(W as f32 * 0.5, H as f32 * 0.5),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

/// A forward2d renderer with a canvas, drawing at 2x into a `2W` by `2H` output.
struct Rig {
    renderer: Renderer,
    canvas: Canvas2d,
    view: View,
    /// The CPU frame's streaming texture and the GPU frame's painted one.
    cpu: CanvasTexture,
    gpu: IsoGpuCanvas,
}

impl Rig {
    fn new(device: &Device, draws: &[Draw<'_>]) -> Self {
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline: PipelineKind::Forward2d,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut renderer = Renderer::new(device, desc).expect("renderer");
        let feature = Canvas2dFeature::new();
        let canvas = feature.canvas();
        renderer.add_feature(Box::new(feature)).expect("canvas");
        let mut frame = IsoFrame::new(W, H);
        frame.draw(&proj(), draws);
        let cpu = canvas.create_streaming_texture(W, H).expect("stream");
        frame.upload(&canvas, cpu).expect("upload");
        let iso = Arc::new(IsoGpu::new(device).expect("pipeline"));
        let gpu = IsoGpuCanvas::new(iso, &canvas, W, H).expect("iso canvas");
        let report = gpu.draw(&proj(), draws).expect("draw");
        assert_eq!(report.skipped_sprites, 0);
        Self {
            renderer,
            canvas,
            view: View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, W * 2, H * 2),
            cpu,
            gpu,
        }
    }

    /// Captures `frame` with the iso picture from `texture` drawn first.
    fn capture(
        &mut self,
        texture: CanvasTexture,
        frame: &dyn Fn(CanvasQuad) -> CanvasFrame,
    ) -> Vec<u8> {
        self.canvas
            .submit(frame(CanvasQuad::new(texture, [0, 0, W, H], [0, 0])));
        self.renderer
            .render_and_capture(std::slice::from_ref(&self.view), ViewId(0))
            .expect("frame")
            .to_rgba8()
            .expect("rgba8")
    }
}

/// The scene without its sprite (ISO-07b), with one ramp paint so the unshaded black shows.
fn draws(img: &crate::IsoImage) -> Vec<Draw<'_>> {
    let mut draws = scene(img);
    draws.retain(|d| !matches!(d.prim, Prim::Sprite { .. }));
    draws[2].paint = Paint::Ramp(3);
    draws
}

/// Output pixels whose RGB differs between `a` and `b`.
fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x[..3] != y[..3])
        .count()
}

fn check(name: &str, cpu: &[u8], gpu: &[u8]) {
    let pixels = cpu.len() / 4;
    let n = differing(cpu, gpu);
    eprintln!(
        "{name}: {n} of {pixels} output pixels differ ({:.4}%)",
        n as f64 / pixels as f64 * 100.0
    );
    assert!(
        n as f64 / pixels as f64 <= MAX_DIFFERING,
        "{name}: {n} of {pixels} differ"
    );
}

fn plain(quad: CanvasQuad) -> CanvasFrame {
    let mut frame = CanvasFrame::new(W, H);
    frame.clear = [0.1, 0.2, 0.3, 1.0];
    frame.push(quad);
    frame
}

#[test]
fn the_gpu_frame_in_the_canvas_pass_matches_the_cpu_upload() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let img = person();
    let draws = draws(&img);
    let mut rig = Rig::new(&device, &draws);
    let cpu = rig.capture(rig.cpu, &plain);
    let gpu = rig.capture(rig.gpu.texture(), &plain);
    check("scene through the canvas", &cpu, &gpu);
    // The scene is there: most of the canvas is not the background.
    let background = rig.capture(rig.cpu, &|_| plain_empty());
    assert!(differing(&cpu, &background) > cpu.len() / 4 / 10);
    // A second frame shows the GPU picture again (the painter copies every frame).
    let again = rig.capture(rig.gpu.texture(), &plain);
    assert_eq!(again, gpu);
    assert!(rig
        .renderer
        .graph_json()
        .unwrap()
        .contains(Canvas2dFeature::PAINT));
    assert!(device.take_validation_errors().is_empty());
}

fn plain_empty() -> CanvasFrame {
    let mut frame = CanvasFrame::new(W, H);
    frame.clear = [0.1, 0.2, 0.3, 1.0];
    frame
}

#[test]
fn hud_text_and_a_canvas_light_draw_over_the_gpu_frame_as_over_the_upload() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let img = person();
    let draws = draws(&img);
    let mut rig = Rig::new(&device, &draws);
    let font = BitmapFont::small(&rig.canvas).expect("font");
    let text = font.quads("HP 12", 4, 4, [1.0, 1.0, 0.4, 1.0]);
    let lit = |quad: CanvasQuad| {
        let mut frame = plain(quad);
        frame.lighting = Some(CanvasLighting {
            ambient: [0.3; 3],
            lights: vec![CanvasLight::new([100.0, 50.0], 40.0, [1.0, 0.8, 0.5])],
        });
        frame.begin_hud();
        for q in &text {
            frame.push(*q);
        }
        frame
    };
    let cpu = rig.capture(rig.cpu, &lit);
    let gpu = rig.capture(rig.gpu.texture(), &lit);
    check("scene lit with HUD text", &cpu, &gpu);
    // The light and the text both changed the picture.
    let unlit = rig.capture(rig.gpu.texture(), &plain);
    let changed = differing(&gpu, &unlit);
    assert!(
        changed > (W * H) as usize,
        "{changed} pixels lit or written"
    );
    let hud_corner = |image: &[u8]| -> Vec<u8> {
        (0..16u32)
            .flat_map(|y| (0..64u32).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let i = ((y * W * 2 + x) * 4) as usize;
                image[i..i + 3].to_vec()
            })
            .collect()
    };
    // Full red and green only where the unlit text is: the light leaves the scene dimmer.
    let text_pixels = hud_corner(&gpu)
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|c| c[0] == 255 && c[1] == 255)
        .count();
    assert!(text_pixels > 0, "the HUD text is drawn unlit");
    assert_eq!(hud_corner(&cpu), hud_corner(&gpu));
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn a_removed_iso_canvas_frees_its_texture() {
    let Some(device) = device() else {
        return;
    };
    let canvas = Canvas2d::default();
    let iso = Arc::new(IsoGpu::new(&device).expect("pipeline"));
    let layer = IsoGpuCanvas::new(iso.clone(), &canvas, 8, 4).expect("iso canvas");
    assert_eq!((layer.width(), layer.height()), (8, 4));
    let tex = layer.texture();
    assert!(canvas.is_painted(tex));
    assert_eq!(canvas.texture_size(tex), Some((8, 4)));
    let ball = [Draw {
        prim: Prim::Sphere {
            center: euc_math::Vec3::ZERO,
            radius: 1.0,
        },
        paint: Paint::Flat(crate::frame_tests::BLUE),
    }];
    let p = IsoProjection {
        origin: Vec2::new(4.0, 2.0),
        ..IsoProjection::dimetric_2to1(2.0)
    };
    layer.draw(&p, &ball).expect("draw");
    assert!(layer
        .read_texels()
        .unwrap()
        .iter()
        .any(|t| t.color == crate::frame_tests::BLUE));
    layer.remove(&canvas);
    assert!(!canvas.is_painted(tex));
    assert_eq!(canvas.texture_size(tex), None);
    assert!(IsoGpuCanvas::new(iso, &canvas, 0, 4).is_err());
}
