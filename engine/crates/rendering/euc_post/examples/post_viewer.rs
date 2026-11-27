//! A viewer for the post effects a person has to look at: depth of field, motion blur and the
//! lens effects (POST-07), and the SDR, scRGB and HDR10 output (POST-08). Its scene is drawn in
//! code only: a checker floor, thin bars at several depths, a spinning cube and bar, and bright
//! emissive points. It loads no files.
//!
//! ```text
//! cargo run --release -p euc_post --example post_viewer
//! cargo run --release -p euc_post --example post_viewer -- --time-4k [--frames N]
//! ```
//!
//! In the window: `D` depth of field, `M` motion blur, `C` chromatic aberration, `V` vignette,
//! `G` grain, `F` flare, `L` lens dirt, `A` every effect on or off, `O` the next output mode
//! (SDR, scRGB, HDR10), `P` pans the camera (camera motion blur), `Space` pauses the spin, `Esc`
//! quits. The window title shows which effects are on and the output mode. An output mode the
//! display does not offer falls back to SDR and the reason is printed.
//!
//! `--time-4k` opens no window: it renders the scene offscreen at 3840x2160 with depth of field
//! (bokeh, the cinematic tier) and motion blur on, for `--frames` frames (120, at most 1000)
//! after two untimed ones, and prints the median and 95th percentile GPU milliseconds of the
//! depth of field passes (`post.dof.*`) against 0.8 ms and of the motion blur passes
//! (`post.mblur.*`) against 1.2 ms, the lens pass for reference, and `PASS` or `FAIL`. On a
//! software adapter the times say nothing about a frame budget.

use std::sync::Arc;
use std::time::Instant;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_post::{DofQuality, OutputMode, PostFeature, PostHandle, PostProfile, PostStack};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId, ViewTarget,
};
use euc_rhi::{
    Device, DeviceDesc, DeviceType, Format, Instance, InstanceDesc as RhiInstanceDesc, Swapchain,
    SwapchainDesc,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// The 4K budgets the timing run checks, in GPU milliseconds.
const DOF_BUDGET_MS: f64 = 0.8;
const MBLUR_BUDGET_MS: f64 = 1.2;
/// The camera's distance to the spinning cube (camera at z = +2, cube at z = -5, 0.6 m lower),
/// so depth of field keeps the cube sharp.
const FOCUS_M: f32 = 7.0;
/// The most frames `--time-4k` renders.
const MAX_FRAMES: usize = 1000;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The procedural scene, and the two instances that spin.
struct Scene {
    cube: InstanceId,
    bar: InstanceId,
}

fn material(r: &mut Renderer, color: [f32; 3], emissive: f32) -> euc_renderer::MaterialId {
    r.scene_mut().add_material(MaterialParams {
        base_color: [color[0], color[1], color[2], 1.0],
        emissive: [
            color[0] * emissive,
            color[1] * emissive,
            color[2] * emissive,
        ],
        ..MaterialParams::default()
    })
}

fn spawn(
    r: &mut Renderer,
    geometry: GeometryId,
    material: euc_renderer::MaterialId,
    position: WorldPos,
    scale: Vec3,
) -> Result<InstanceId, String> {
    let mut desc = InstanceDesc::new(geometry, position);
    desc.material = material;
    desc.scale = scale;
    r.scene_mut().spawn(desc).map_err(|e| e.to_string())
}

impl Scene {
    fn build(r: &mut Renderer) -> Result<Self, String> {
        let device = r.device().clone();
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .map_err(|e| e.to_string())?;
        let cube = r
            .scene_mut()
            .meshes_mut()
            .single(mesh)
            .map_err(|e| e.to_string())?;
        // A checker floor of 1 m tiles, 24 by 40, from 2 m in front of the camera back to 42 m.
        let light = material(r, [0.8, 0.8, 0.8], 0.0);
        let dark = material(r, [0.08, 0.08, 0.08], 0.0);
        for x in -12..12 {
            for z in 0..40 {
                let m = if (x + z) % 2 == 0 { light } else { dark };
                let position = at(f64::from(x) + 0.5, -0.05, -f64::from(z) + 0.5);
                spawn(r, cube, m, position, Vec3::new(1.0, 0.1, 1.0))?;
            }
        }
        // Thin bars at several depths: sharp edges to see the circle of confusion grow.
        let bars = [
            material(r, [0.9, 0.2, 0.1], 0.0),
            material(r, [0.1, 0.7, 0.2], 0.0),
            material(r, [0.1, 0.3, 0.9], 0.0),
        ];
        for (i, depth) in [1.5, 3.0, 5.0, 9.0, 16.0, 30.0].into_iter().enumerate() {
            for side in [-1.0, 1.0] {
                let x = side * (0.5 + 0.4 * i as f64);
                spawn(
                    r,
                    cube,
                    bars[i % bars.len()],
                    at(x, 1.0, -depth),
                    Vec3::new(0.04, 2.0, 0.04),
                )?;
            }
        }
        // Bright emissive points, near and far, for bokeh, flare and dirt.
        let colors = [[1.0, 0.9, 0.7], [0.6, 0.8, 1.0], [1.0, 0.4, 0.3]];
        let points: Vec<_> = colors.iter().map(|&c| material(r, c, 60.0)).collect();
        for i in 0..18 {
            let depth = 2.0 + i as f64 * 1.7;
            let x = ((i * 7) % 11) as f64 * 0.5 - 2.5;
            let y = 0.4 + ((i * 5) % 7) as f64 * 0.3;
            spawn(
                r,
                cube,
                points[i as usize % points.len()],
                at(x, y, -depth),
                Vec3::new(0.06, 0.06, 0.06),
            )?;
        }
        // The spinning cube and bar, at the focus distance (`FOCUS_M`, about 7 m from the camera).
        let white = material(r, [0.9, 0.9, 0.9], 0.0);
        let glow = material(r, [1.0, 0.8, 0.3], 8.0);
        let cube_id = spawn(r, cube, white, at(0.0, 1.0, -5.0), Vec3::new(0.6, 0.6, 0.6))?;
        let bar_id = spawn(
            r,
            cube,
            glow,
            at(0.0, 1.0, -4.6),
            Vec3::new(2.4, 0.08, 0.08),
        )?;
        Ok(Self {
            cube: cube_id,
            bar: bar_id,
        })
    }

    /// Spins the cube and bar to angle `t` (radians).
    fn spin(&self, r: &mut Renderer, t: f32) -> Result<(), String> {
        let scene = r.scene_mut();
        scene
            .set_transform(
                self.cube,
                at(0.0, 1.0, -5.0),
                Quat::from_axis_angle(Vec3::new(0.5, 0.8, 0.33), t),
                Vec3::new(0.6, 0.6, 0.6),
            )
            .map_err(|e| e.to_string())?;
        scene
            .set_transform(
                self.bar,
                at(0.0, 1.0, -4.6),
                Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), t * 2.0),
                Vec3::new(2.4, 0.08, 0.08),
            )
            .map_err(|e| e.to_string())
    }
}

/// The camera: 1.6 m up looking down the floor, panning sideways when `pan` is not 0.
fn camera(width: u32, height: u32, pan: f64) -> View {
    let x = pan.sin() * 1.5;
    View::perspective(ViewId(0), at(x, 1.6, 2.0), 0.9, width, height).looking_at(at(
        x * 0.5,
        1.0,
        -5.0,
    ))
}

/// A renderer with the post feature and the scene.
fn renderer(device: &Device, output: Format) -> Result<(Renderer, PostHandle, Scene), String> {
    let mut r = Renderer::new(
        device,
        RendererDesc {
            output_format: output,
            ..RendererDesc::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let feature = PostFeature::new();
    let post = feature.handle();
    r.add_feature(Box::new(feature))
        .map_err(|e| e.to_string())?;
    let scene = Scene::build(&mut r)?;
    Ok((r, post, scene))
}

/// What the keys turn on.
#[derive(Clone, Copy)]
struct Effects {
    dof: bool,
    mblur: bool,
    chromatic: bool,
    vignette: bool,
    grain: bool,
    flare: bool,
    dirt: bool,
    output: OutputMode,
}

impl Effects {
    fn apply(&self, s: &mut PostStack) {
        s.dof.enabled = self.dof;
        s.dof.focus_distance_m = FOCUS_M;
        s.motion_blur.enabled = self.mblur;
        s.lens.chromatic_aberration = self.chromatic;
        s.lens.vignette = self.vignette;
        s.lens.grain = self.grain;
        s.lens.flare = self.flare;
        s.lens.dirt = self.dirt;
        s.output.mode = self.output;
    }

    fn all_on(&self) -> bool {
        self.dof
            && self.mblur
            && self.chromatic
            && self.vignette
            && self.grain
            && self.flare
            && self.dirt
    }

    fn set_all(&mut self, on: bool) {
        self.dof = on;
        self.mblur = on;
        self.chromatic = on;
        self.vignette = on;
        self.grain = on;
        self.flare = on;
        self.dirt = on;
    }

    fn title(&self, used: OutputMode) -> String {
        let flag = |on: bool, name: &str| {
            if on {
                format!("[{name}]")
            } else {
                format!(" {} ", name.to_lowercase())
            }
        };
        let output = if used == self.output {
            used.key().to_string()
        } else {
            format!("{} (asked {})", used.key(), self.output.key())
        };
        format!(
            "post_viewer  {} {} {} {} {} {} {}  output {output}  (D M C V G F L A, O output, P pan, Space pause)",
            flag(self.dof, "DoF"),
            flag(self.mblur, "MBlur"),
            flag(self.chromatic, "CA"),
            flag(self.vignette, "Vignette"),
            flag(self.grain, "Grain"),
            flag(self.flare, "Flare"),
            flag(self.dirt, "Dirt"),
        )
    }
}

/// The swapchain format each output mode asks for.
fn format_for(mode: OutputMode) -> Option<Format> {
    match mode {
        OutputMode::Sdr => None,
        OutputMode::ScRgb => Some(Format::Rgba16Float),
        OutputMode::Hdr10Pq => Some(Format::Rgb10a2Unorm),
    }
}

struct Gpu {
    device: Device,
    instance: Instance,
    swapchain: Option<Swapchain>,
    renderer: Renderer,
    post: PostHandle,
    scene: Scene,
}

struct Viewer {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    effects: Effects,
    used: OutputMode,
    start: Instant,
    paused_at: Option<f32>,
    spin_offset: f32,
    pan: bool,
    pan_t: f64,
    last: Instant,
    error: Option<String>,
}

impl Viewer {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            window: None,
            gpu: None,
            effects: Effects {
                dof: true,
                mblur: true,
                chromatic: false,
                vignette: false,
                grain: false,
                flare: false,
                dirt: false,
                output: OutputMode::Sdr,
            },
            used: OutputMode::Sdr,
            start: now,
            paused_at: None,
            spin_offset: 0.0,
            pan: false,
            pan_t: 0.0,
            last: now,
            error: None,
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, err: String) {
        eprintln!("post_viewer: {err}");
        self.error = Some(err);
        event_loop.exit();
    }

    /// Opens the device on first use, then (re)builds the swapchain and renderer for the output
    /// mode asked for.
    fn rebuild(&mut self) -> Result<(), String> {
        let window = self.window.clone().ok_or("no window")?;
        let size = window.inner_size();
        let extent = [size.width.max(1), size.height.max(1)];
        let (instance, device) = match self.gpu.take() {
            Some(gpu) => {
                // The old swapchain owns the surface; drop it before making a new one.
                drop(gpu.swapchain);
                drop(gpu.renderer);
                (gpu.instance, gpu.device)
            }
            None => {
                let mut instance =
                    Instance::new(&RhiInstanceDesc::default()).map_err(|e| e.to_string())?;
                let surface = instance
                    .create_surface(window.clone())
                    .map_err(|e| e.to_string())?;
                let adapter = instance
                    .adapter_for_surface(&surface)
                    .or_else(|| instance.best_adapter())
                    .ok_or("no adapter")?;
                let device = instance
                    .create_device(adapter, &DeviceDesc::default())
                    .map_err(|e| e.to_string())?;
                let info = device.info();
                println!(
                    "adapter: {} ({:?}, {:?})",
                    info.name, info.backend, info.device_type
                );
                drop(surface);
                (instance, device)
            }
        };
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let wanted = self.effects.output;
        let desc = SwapchainDesc {
            format: format_for(wanted),
            ..SwapchainDesc::new(extent)
        };
        let swapchain = device
            .create_swapchain(surface, &desc)
            .map_err(|e| e.to_string())?;
        let format = swapchain.format();
        self.used = if wanted.fits(format) {
            wanted
        } else {
            OutputMode::Sdr
        };
        if self.used != wanted {
            println!(
                "output {}: the display offers no {:?} swapchain here (got {format:?}); showing SDR",
                wanted.key(),
                desc.format.unwrap_or(format)
            );
        } else {
            println!("output {}: swapchain {format:?}", wanted.key());
        }
        let (renderer, post, scene) = renderer(&device, format)?;
        self.gpu = Some(Gpu {
            device,
            instance,
            swapchain: Some(swapchain),
            renderer,
            post,
            scene,
        });
        self.apply();
        Ok(())
    }

    fn apply(&mut self) {
        let (effects, used) = (self.effects, self.used);
        if let Some(gpu) = &self.gpu {
            gpu.post.update(|s| {
                effects.apply(s);
                s.output.mode = used;
            });
        }
        if let Some(window) = &self.window {
            window.set_title(&self.effects.title(self.used));
        }
    }

    fn spin_angle(&self) -> f32 {
        self.paused_at
            .unwrap_or_else(|| self.start.elapsed().as_secs_f32() - self.spin_offset)
    }

    fn draw(&mut self) -> Result<(), String> {
        let now = Instant::now();
        if self.pan {
            self.pan_t += (now - self.last).as_secs_f64() * 1.2;
        }
        self.last = now;
        let angle = self.spin_angle() * 1.5;
        let time = self.start.elapsed().as_secs_f32();
        let pan_t = self.pan_t;
        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(());
        };
        gpu.scene.spin(&mut gpu.renderer, angle)?;
        let Some(swapchain) = gpu.swapchain.as_mut() else {
            return Ok(());
        };
        let [w, h] = swapchain.extent();
        match swapchain.acquire() {
            Ok(Some(image)) => {
                let view = camera(w, h, pan_t).with_target(ViewTarget::Texture(image.texture()));
                gpu.renderer
                    .render(&FrameInput {
                        views: std::slice::from_ref(&view),
                        time,
                    })
                    .map_err(|e| e.to_string())?;
                swapchain.present(image);
            }
            Ok(None) => {}
            Err(e) => eprintln!("post_viewer: swapchain: {e}"),
        }
        Ok(())
    }

    fn key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) {
        let e = &mut self.effects;
        match code {
            KeyCode::Escape => return event_loop.exit(),
            KeyCode::KeyD => e.dof = !e.dof,
            KeyCode::KeyM => e.mblur = !e.mblur,
            KeyCode::KeyC => e.chromatic = !e.chromatic,
            KeyCode::KeyV => e.vignette = !e.vignette,
            KeyCode::KeyG => e.grain = !e.grain,
            KeyCode::KeyF => e.flare = !e.flare,
            KeyCode::KeyL => e.dirt = !e.dirt,
            KeyCode::KeyA => {
                let on = !e.all_on();
                e.set_all(on);
            }
            KeyCode::KeyP => self.pan = !self.pan,
            KeyCode::Space => match self.paused_at.take() {
                Some(at) => {
                    self.spin_offset = self.start.elapsed().as_secs_f32() - at;
                }
                None => self.paused_at = Some(self.spin_angle()),
            },
            KeyCode::KeyO => {
                e.output = match e.output {
                    OutputMode::Sdr => OutputMode::ScRgb,
                    OutputMode::ScRgb => OutputMode::Hdr10Pq,
                    OutputMode::Hdr10Pq => OutputMode::Sdr,
                };
                if let Err(err) = self.rebuild() {
                    return self.fail(event_loop, err);
                }
                return;
            }
            _ => return,
        }
        self.apply();
    }
}

impl ApplicationHandler for Viewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("post_viewer")
            .with_inner_size(PhysicalSize::new(1600, 900));
        match event_loop.create_window(attributes) {
            Ok(window) => self.window = Some(Arc::new(window)),
            Err(err) => return self.fail(event_loop, format!("could not open a window: {err}")),
        }
        if let Err(err) = self.rebuild() {
            self.fail(event_loop, err);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(swapchain) = self.gpu.as_mut().and_then(|g| g.swapchain.as_mut())
                    && let Err(e) = swapchain.resize([size.width.max(1), size.height.max(1)])
                {
                    eprintln!("post_viewer: resize: {e}");
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && let PhysicalKey::Code(code) = event.physical_key
                {
                    self.key(code, event_loop);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(err) = self.draw() {
                    self.fail(event_loop, err);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// The median and 95th percentile of `samples`.
fn stats(samples: &mut [f64]) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    let pick = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    (pick(0.5), pick(0.95))
}

/// `--time-4k`: offscreen 3840x2160 with depth of field and motion blur on.
fn time_4k(frames: usize) -> Result<bool, String> {
    let device = Device::headless().map_err(|e| e.to_string())?;
    let info = device.info();
    println!(
        "adapter: {} ({:?}, {:?}, driver {})",
        info.name, info.backend, info.device_type, info.driver_version
    );
    if !device.caps().timestamps_in_encoders {
        println!("this adapter has no timestamps inside encoders, so post cannot time its passes");
        println!("FAIL: no GPU timestamps");
        return Ok(false);
    }
    let (mut r, post, scene) = renderer(&device, RendererDesc::default().output_format)?;
    post.update(|s| {
        s.set_profile(PostProfile::Cinematic);
        s.dof.enabled = true;
        s.dof.quality = DofQuality::Bokeh;
        s.dof.focus_distance_m = FOCUS_M;
        s.motion_blur.enabled = true;
        s.lens.chromatic_aberration = true;
        s.lens.vignette = true;
        s.lens.flare = true;
        s.lens.dirt = true;
    });
    let (mut dof, mut mblur, mut lens) = (Vec::new(), Vec::new(), Vec::new());
    let mut last = Vec::new();
    let started = Instant::now();
    for frame in 0..frames + 2 {
        let t = frame as f32 / 60.0;
        scene.spin(&mut r, t * 1.5)?;
        let view = camera(3840, 2160, f64::from(t) * 1.2);
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: t,
        })
        .map_err(|e| e.to_string())?;
        let timings = post.pass_timings(&device);
        if frame < 2 {
            continue;
        }
        let sum = |part: &str| -> f64 {
            timings
                .iter()
                .filter(|(name, _)| name.contains(part))
                .map(|(_, ms)| ms)
                .sum()
        };
        dof.push(sum("post.dof"));
        mblur.push(sum("post.mblur"));
        lens.push(sum("post.lens"));
        last = timings;
    }
    println!("post passes of the last frame:");
    for (name, ms) in &last {
        println!("  {name}: {ms:.3} ms");
    }
    let (dof_med, dof_p95) = stats(&mut dof);
    let (mblur_med, mblur_p95) = stats(&mut mblur);
    let (lens_med, lens_p95) = stats(&mut lens);
    println!(
        "{frames} frames at 3840x2160 in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    println!(
        "depth of field (post.dof.*, bokeh): median {dof_med:.3} ms, p95 {dof_p95:.3} ms, budget {DOF_BUDGET_MS} ms (spec target)"
    );
    println!(
        "motion blur (post.mblur.*): median {mblur_med:.3} ms, p95 {mblur_p95:.3} ms, budget {MBLUR_BUDGET_MS} ms (ruling D2; the spec has no motion blur row)"
    );
    println!("lens (post.lens, no budget): median {lens_med:.3} ms, p95 {lens_p95:.3} ms");
    if dof_med == 0.0 || mblur_med == 0.0 {
        println!("FAIL: a pass recorded no time; the effect did not run");
        return Ok(false);
    }
    let mut over = Vec::new();
    if dof_med > DOF_BUDGET_MS {
        over.push(format!(
            "depth of field {dof_med:.3} ms > {DOF_BUDGET_MS} ms"
        ));
    }
    if mblur_med > MBLUR_BUDGET_MS {
        over.push(format!(
            "motion blur {mblur_med:.3} ms > {MBLUR_BUDGET_MS} ms"
        ));
    }
    if info.device_type == DeviceType::Cpu {
        println!("note: a software adapter; these times say nothing about the budget");
    }
    if over.is_empty() {
        println!("PASS");
        Ok(true)
    } else {
        println!("FAIL: {}", over.join("; "));
        Ok(false)
    }
}

fn usage() -> ! {
    eprintln!("usage: post_viewer [--time-4k [--frames N]]   (N at most {MAX_FRAMES})");
    std::process::exit(2);
}

fn main() {
    let mut timing = false;
    let mut frames = 120;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--time-4k" => timing = true,
            "--frames" => {
                frames = args
                    .next()
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or_else(|| usage())
                    .clamp(1, MAX_FRAMES);
            }
            _ => usage(),
        }
    }
    if timing {
        // The verdict is in the output; the run itself succeeded.
        if let Err(err) = time_4k(frames) {
            eprintln!("post_viewer: {err}");
            std::process::exit(1);
        }
        return;
    }
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!("post_viewer: could not start the event loop: {err}");
            std::process::exit(2);
        }
    };
    let mut viewer = Viewer::new();
    if let Err(err) = event_loop.run_app(&mut viewer) {
        eprintln!("post_viewer: event loop: {err}");
        std::process::exit(1);
    }
    if viewer.error.is_some() {
        std::process::exit(1);
    }
}
