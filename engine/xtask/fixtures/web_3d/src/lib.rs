//! The browser smoke's 3D fixture (VER-32): a small lit scene on the `deferred` pipeline, so
//! the WebGPU path through the GPU scene, culling, materials, lighting and shadows, skinning,
//! the sky and post runs in a page. On a dark ground stand a red box, a blue sphere and a
//! pale green box, with a skinned two-joint bar between them bent at its middle joint, under a
//! mid-morning sun. The camera is fixed and nothing moves, so once the temporal passes settle
//! the frame is the same on every frame and every machine with the same adapter.
//!
//! Once the renderer's pipelines are ready it logs `euc: pipelines ready (frame <n>)`, drops every
//! temporal history and draws [`SETTLE_FRAMES`] frames so exposure, TAA and the rest settle, then
//! checks its own frame (VER-40) at [`CHECK_POINTS`], logging `euc: frame check settled ...`. It
//! holds that frame on the canvas for [`HOLD_S`] for the screenshot. The browser smoke judges each
//! point against [`NATIVE_COLOURS`], the colour the same frame has natively on lavapipe
//! (`tests/scene.rs` keeps that table true), within [`COLOUR_TOLERANCE`]; the points in
//! [`KNOWN_BAD`] are reported, not failed, until their fix lands. It then times [`TIMED_FRAMES`]
//! frames and logs `euc: frame time <median> ms median, <p95> ms p95 over <n> frames`, then `euc:
//! validation errors <n>` and each error. Natively, with a screenshot path, it draws one settled
//! frame offscreen instead, as the starter scene does.

use std::path::PathBuf;

use euc_char_render::{CharacterDesc, SkinProfile};
use euc_client::{Camera, Client, Game, InputDesc};
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{DVec3, Mat4, Quat, Transform, Vec3, WorldPos};
use euc_reflect::settings::{SettingValue, PRESET_KEY};
use euc_renderer::{InstanceDesc, MaterialId, MeshData};

// The tables the browser smoke judges by: xtask includes the same file (`xtask/src/web_3d.rs`).
mod table;
pub use table::{CHECK_POINTS, COLOUR_TOLERANCE, KNOWN_BAD, NATIVE_COLOURS, SIZE, TIMED_FRAMES};

/// The frames the page draws before the one it checks, so exposure, TAA and the other temporal passes
/// have settled. They count from the frame the page dropped every history at. A page draws off
/// screen, into another view with its own history, until every pipeline is ready, and how many
/// frames that takes depends on how far the GPU is behind; so frames counted from the renderer's
/// first left the window a history of another length each run, down to seven frames (VER-77).
pub const SETTLE_FRAMES: u32 = 23;
/// TAA's jitter follows the renderer's own frame number and repeats after this many frames at the
/// Low preset's render scale (236 of 360 lines). The page drops its histories at a multiple of it,
/// so the checked frame has the same jitter and the same history in every run.
pub const JITTER_PHASES: u32 = 19;
/// The renderer frame it drops them at, a multiple of [`JITTER_PHASES`]. The lighting's own noise
/// follows the frame number too, with other periods, so the frame is fixed. The off-screen frames
/// are over by then (about 33 on a fast page); if they are not, the next multiple is taken.
pub const RESET_FRAME: u32 = 2 * JITTER_PHASES;
/// The frames the native shot draws.
pub const NATIVE_FRAMES: u32 = 40;
/// How long the checked frame stays on the canvas after its colours are logged, in seconds, so the
/// smoke's screenshot shows it and not a later one with another jitter: several of the smoke's
/// looks at the console. The colours arrive once the GPU has drawn the frame, however far behind
/// it was.
pub const HOLD_S: f64 = 20.0;
/// How often it logs the frames drawn while settling: SwiftShader draws a frame in seconds.
pub const PROGRESS_EVERY: u32 = 10;
/// Mid-morning sun, in lux, its colour and the direction its light travels.
const SUN_LUX: f32 = 80_000.0;
const SUN_COLOR: [f32; 3] = [1.0, 0.96, 0.9];

fn sun_direction() -> Vec3 {
    let (e, a) = (38f32.to_radians(), 140f32.to_radians());
    Vec3::new(-e.cos() * a.sin(), -e.sin(), e.cos() * a.cos())
}

/// A UV sphere, the same as `euc_renderer::test_scene::uv_sphere` (whose feature is test-only,
/// so a game's normal dependency may not turn it on): outward winding, no degenerate triangles.
fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
    let (rings, segments) = (rings.max(2), segments.max(3));
    let mut mesh = MeshData::default();
    for i in 0..=rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let phi = std::f32::consts::TAU * j as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            mesh.positions
                .push([n.x * radius, n.y * radius, n.z * radius]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs
                .push([j as f32 / segments as f32, i as f32 / rings as f32]);
        }
    }
    let row = segments + 1;
    let p = |k: u32| {
        let v = mesh.positions[k as usize];
        Vec3::new(v[0], v[1], v[2])
    };
    let mut indices = Vec::new();
    for i in 0..rings {
        for j in 0..segments {
            let a = i * row + j;
            let (b, c, d) = (a + row, a + row + 1, a + 1);
            for tri in [[a, b, c], [a, c, d]] {
                let (p0, p1, p2) = (p(tri[0]), p(tri[1]), p(tri[2]));
                let n = (p1 - p0).cross(p2 - p0);
                if n.length() < 1e-9 {
                    continue;
                }
                if n.dot(p0 + p1 + p2) < 0.0 {
                    indices.extend([tri[0], tri[2], tri[1]]);
                } else {
                    indices.extend(tri);
                }
            }
        }
    }
    mesh.indices = indices;
    mesh
}

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)))
}

/// The fixed camera: 7 m back, 2.5 m up, looking at the middle of the scene.
pub fn camera() -> Camera {
    Camera::looking_at(
        at(Vec3::new(0.0, 2.5, 7.0)),
        at(Vec3::new(0.0, 0.8, 0.0)),
        50f32.to_radians(),
    )
}

/// A square bar 2 m tall skinned to two joints: the lower half on joint 0, the upper on joint
/// 1, blended over the middle.
pub fn two_joint_bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 7] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.875, [0, 1, 0, 0], [0.75, 0.25, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.125, [0, 1, 0, 0], [0.25, 0.75, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.15, -0.15), (0.15, -0.15), (0.15, 0.15), (-0.15, 0.15)] {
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
    mesh
}

/// The bar's pose: joint 0 still, joint 1 turned 40 degrees about the middle, toward the
/// camera's right.
pub fn bent_pose() -> [Mat4; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, -40f32.to_radians());
    let lower = Transform::default();
    let upper = Transform {
        translation: pivot - rotation.rotate(pivot),
        rotation,
        scale: Vec3::ONE,
    };
    [lower, upper].map(|t| euc_renderer::math::instance_matrix(&t, Vec3::ZERO))
}

/// The scene, as a [`Game`].
pub struct Fixture {
    shot: Option<PathBuf>,
    drawn: u32,
    /// The renderer's pipelines have been ready.
    ready: bool,
    /// The renderer frame the page dropped its histories at.
    settle_from: Option<u32>,
    /// The settled frame has been drawn.
    checked: bool,
    timer: Option<euc_platform::Timer>,
    frame_ms: Vec<f64>,
    /// Since the last frame began, for the progress lines.
    since_last: Option<euc_platform::Timer>,
    last_ms: f64,
    /// Since the checked frame's colours were logged, while it is held.
    held: Option<euc_platform::Timer>,
    done: bool,
}

impl Fixture {
    /// The fixture reads no input.
    pub fn input() -> InputDesc {
        InputDesc::default()
    }

    /// Builds the scene in `client`.
    pub fn new(client: &mut Client) -> Result<Self, String> {
        // A page ranks its GPU over its first frames and then moves to the preset that suits it
        // (SET-14), on another frame each run. The page starts on the one SwiftShader is given,
        // Low, and stays there, so every run settles for as long. The native shot keeps the
        // defaults until VER-62.
        if cfg!(target_arch = "wasm32") {
            client
                .settings
                .apply(PRESET_KEY, SettingValue::Text("low".into()))
                .map_err(|e| e.to_string())?;
            client.apply_settings();
        }
        let world = client.features.world()?.clone();
        let renderer = &mut client.renderer;
        let device = renderer.device().clone();
        // The device's capabilities, once, so a page's run can be compared with the native web
        // profile's (POST-30 step 1).
        euc_client::console_line(&format!("euc: device caps {:?}", device.caps()));
        let mut single = |mesh: &MeshData| {
            let meshes = renderer.scene_mut().meshes_mut();
            let handle = meshes.upload(&device, mesh).map_err(|e| e.to_string())?;
            meshes.single(handle).map_err(|e| e.to_string())
        };
        let cube = single(&MeshData::cube(0.5))?;
        let sphere = single(&uv_sphere(0.6, 16, 32))?;
        let mut material = |name: &str, color: [f32; 4], metallic: f32, roughness: f32| {
            let data = PbrMaterialData {
                name: format!("web_smoke_3d.{name}"),
                base_color: color,
                metallic,
                roughness,
                ..PbrMaterialData::default()
            };
            let instance = data.to_instance().map_err(|e| e.to_string())?;
            let mut runtime = world.materials.lock().map_err(|e| e.to_string())?;
            runtime
                .add_instance(renderer.scene_mut(), instance)
                .map_err(|e| e.to_string())
        };
        let ground = material("ground", [0.16, 0.16, 0.15, 1.0], 0.0, 0.95)?;
        let red = material("red", [0.7, 0.08, 0.06, 1.0], 0.0, 0.5)?;
        let blue = material("blue", [0.08, 0.2, 0.75, 1.0], 0.3, 0.35)?;
        let green = material("green", [0.45, 0.65, 0.4, 1.0], 0.0, 0.8)?;
        let mut spawn = |mesh, centre: Vec3, rotation: Quat, size: Vec3, material: MaterialId| {
            let mut desc = InstanceDesc::new(mesh, at(centre));
            desc.rotation = rotation;
            desc.scale = size;
            desc.material = material;
            renderer
                .scene_mut()
                .spawn(desc)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        let flat = Quat::IDENTITY;
        spawn(
            cube,
            Vec3::new(0.0, -0.5, 0.0),
            flat,
            Vec3::new(60.0, 1.0, 60.0),
            ground,
        )?;
        let turned = Quat::from_axis_angle(Vec3::Y, 30f32.to_radians());
        spawn(
            cube,
            Vec3::new(-2.0, 0.6, 0.5),
            turned,
            Vec3::new(1.2, 1.2, 1.2),
            red,
        )?;
        spawn(sphere, Vec3::new(2.0, 0.6, 0.5), flat, Vec3::ONE, blue)?;
        spawn(
            cube,
            Vec3::new(0.0, 0.9, -2.5),
            flat,
            Vec3::new(3.0, 1.8, 0.6),
            green,
        )?;
        // The skinned character: geometry's skinning pass and the character draw.
        let characters = &world.characters;
        let scene = renderer.scene_mut();
        let mesh = characters
            .add_mesh(&device, scene, &two_joint_bar())
            .map_err(|e| e.to_string())?;
        let skin =
            scene.add_material(SkinProfile::with_albedo([0.62, 0.45, 0.38]).standard_material());
        let id = characters
            .spawn(
                scene,
                CharacterDesc::new(mesh, skin, at(Vec3::new(0.0, 0.0, 0.8))),
            )
            .map_err(|e| e.to_string())?;
        characters
            .set_pose(scene, id, &bent_pose())
            .map_err(|e| e.to_string())?;
        world.lighting.set_light(
            1,
            LightDesc::directional(sun_direction(), SUN_LUX).with_color(SUN_COLOR),
        );
        Ok(Self {
            shot: None,
            drawn: 0,
            ready: false,
            settle_from: None,
            checked: false,
            timer: None,
            frame_ms: Vec::with_capacity(TIMED_FRAMES),
            since_last: None,
            last_ms: 0.0,
            held: None,
            done: false,
        })
    }

    /// Draws one settled frame offscreen to `path` and quits, when `path` is given.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// The check's points in window pixels for a window `size`.
    pub fn check_points(size: (u32, u32)) -> Vec<(&'static str, [u32; 2])> {
        let (w, h) = size;
        CHECK_POINTS
            .iter()
            .map(|(name, [x, y])| {
                let px = ((x * w as f32) as u32).min(w.saturating_sub(1));
                let py = ((y * h as f32) as u32).min(h.saturating_sub(1));
                (*name, [px, py])
            })
            .collect()
    }
}

/// Whether the renderer has no feature still making or replacing its pipelines.
fn renderer_ready(client: &Client) -> bool {
    let report = client.renderer.last_report();
    client.renderer.pending_features().is_empty()
        && report.pending_features.is_empty()
        && report.rebuilding_features.is_empty()
}

/// The median and 95th percentile of `samples`, in their unit.
pub fn median_p95(samples: &[f64]) -> (f64, f64) {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let pick = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
    (pick(0.5), pick(0.95))
}

impl Game for Fixture {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            let dt = 1.0 / 60.0;
            client.shot(&path, NATIVE_FRAMES as usize, dt, |client, capture| {
                client.render(&camera(), capture)
            })?;
            return Ok(false);
        }
        if self.done {
            return Ok(true);
        }
        if let Some(held) = &mut self.held {
            if client.frame_check_pending() {
                *held = euc_platform::Timer::start();
                return Ok(true);
            }
            if held.elapsed_secs() < HOLD_S {
                return Ok(true);
            }
            self.held = None;
        }
        if let Some(t) = self.since_last.replace(euc_platform::Timer::start()) {
            self.last_ms = t.elapsed_secs() * 1000.0;
        }
        client.begin_frame();
        client.input.sample(false);
        if !self.ready && renderer_ready(client) {
            self.ready = true;
            euc_client::console_line(&format!("euc: pipelines ready (frame {})", self.drawn));
        }
        // The frame the renderer draws next.
        let frame = client.renderer.frame() as u32;
        if self.settle_from.is_none()
            && client.renderer.settled()
            && frame >= RESET_FRAME
            && frame.is_multiple_of(JITTER_PHASES)
        {
            client.renderer.reset_history();
            client.features.world()?.post.reset_history();
            self.settle_from = Some(frame);
            // Another frame than `RESET_FRAME` draws another picture, so the log names it.
            euc_client::console_line(&format!(
                "euc: histories dropped at renderer frame {frame}"
            ));
        }
        let settle_frames = self
            .settle_from
            .map_or(0, |from| frame.saturating_sub(from));
        let checking = !self.checked && settle_frames >= SETTLE_FRAMES;
        if checking {
            let points = Self::check_points(client.size());
            client.check_frame("settled", &points);
        }
        if let Some(timer) = self.timer.take() {
            self.frame_ms.push(timer.elapsed_secs() * 1000.0);
        }
        if self.checked {
            self.timer = Some(euc_platform::Timer::start());
        }
        client.render(&camera(), None)?;
        self.drawn += 1;
        // A render may draw nothing (no swapchain image): then the next frame is checked instead.
        if checking && client.renderer.frame() as u32 > frame {
            self.checked = true;
            self.held = Some(euc_platform::Timer::start());
        }
        // Before the check, a line every few frames, so a page that does not settle in time
        // shows how far it got and how slowly.
        if self.drawn.is_multiple_of(PROGRESS_EVERY) && !self.checked {
            euc_client::console_line(&format!(
                "euc: progress frame {}, settle frames {settle_frames}, last frame {:.0} ms",
                self.drawn, self.last_ms
            ));
        }
        if self.frame_ms.len() == TIMED_FRAMES {
            let (median, p95) = median_p95(&self.frame_ms);
            euc_client::console_line(&format!(
                "euc: frame time {median:.2} ms median, {p95:.2} ms p95 over {TIMED_FRAMES} frames"
            ));
            let device = client.renderer.device();
            euc_client::console_line(&format!(
                "euc: validation errors {}",
                device.validation_error_count()
            ));
            for error in device.take_validation_errors() {
                euc_client::console_line(&format!("euc: validation error: {error:?}"));
            }
            self.done = true;
        }
        Ok(true)
    }
}
