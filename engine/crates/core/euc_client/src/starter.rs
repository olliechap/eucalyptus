//! An empty lit scene: what a new game's window shows until the game draws its own. A ground
//! to stand on, a one-metre box for scale, the sun, the sky and haze, and a camera that circles
//! slowly. Esc, or Start on a gamepad, quits.

use std::path::PathBuf;

use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
#[cfg(feature = "world")]
use euc_lighting::LightDesc;
#[cfg(feature = "world")]
use euc_materials::PbrMaterialData;
#[cfg(feature = "world")]
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_platform::{KeyCode, PadButton};
#[cfg(feature = "world")]
use euc_renderer::{InstanceDesc, MaterialId, MeshData};

#[cfg(feature = "world")]
use crate::client::Camera;
use crate::client::Client;
use crate::input::{InputDesc, PLAYER};
use crate::run::Game;

/// Quits the empty scene.
pub const QUIT: InputAction = InputAction::button("starter.quit");

/// Frames drawn before a screenshot, so the temporal passes settle.
pub const SHOT_WARM_FRAMES: usize = 10;

/// What both starter scenes read from input: Esc and the gamepad's Start quit.
fn quit_input() -> InputDesc {
    let quit = |control| Binding::new(QUIT.id, control, Trigger::Down);
    InputDesc {
        actions: vec![QUIT],
        contexts: vec![InputContext::new("starter", 10)
            .bind(quit(Control::Key(KeyCode::Escape)))
            .bind(quit(Control::Gamepad(PadButton::Start)))],
    }
}

/// Mid-morning sun, in lux, and the direction its light travels.
#[cfg(feature = "world")]
const SUN_LUX: f32 = 80_000.0;
#[cfg(feature = "world")]
const SUN_COLOR: [f32; 3] = [1.0, 0.96, 0.9];

#[cfg(feature = "world")]
fn sun_direction() -> Vec3 {
    // 38 degrees up, from the east-south-east; the light travels away from the sun.
    let (e, a) = (38f32.to_radians(), 110f32.to_radians());
    Vec3::new(-e.cos() * a.sin(), -e.sin(), e.cos() * a.cos())
}

/// The empty lit scene, as a [`Game`]. With a screenshot path it draws one settled frame
/// offscreen, saves it and quits. It needs the `world` feature.
#[cfg(feature = "world")]
pub struct EmptyScene {
    shot: Option<PathBuf>,
}

#[cfg(feature = "world")]
impl EmptyScene {
    /// What the scene reads from input: Esc and the gamepad's Start quit.
    pub fn input() -> InputDesc {
        quit_input()
    }

    /// Builds the scene in `client`: the ground, the box and the sun. The sky, haze and auto
    /// exposure are the environment's and post's defaults.
    pub fn new(client: &mut Client) -> Result<Self, String> {
        let world = client.features.world()?.clone();
        let renderer = &mut client.renderer;
        let device = renderer.device().clone();
        let mesh = renderer
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .map_err(|e| e.to_string())?;
        let cube = renderer
            .scene_mut()
            .meshes_mut()
            .single(mesh)
            .map_err(|e| e.to_string())?;
        let mut material = |name: &str, color: [f32; 4], roughness: f32| {
            let data = PbrMaterialData {
                name: format!("starter.{name}"),
                base_color: color,
                metallic: 0.0,
                roughness,
                ..PbrMaterialData::default()
            };
            let instance = data.to_instance().map_err(|e| e.to_string())?;
            let mut runtime = world.materials.lock().map_err(|e| e.to_string())?;
            runtime
                .add_instance(renderer.scene_mut(), instance)
                .map_err(|e| e.to_string())
        };
        let ground = material("ground", [0.18, 0.18, 0.17, 1.0], 0.95)?;
        let block = material("box", [0.55, 0.52, 0.48, 1.0], 0.6)?;
        let mut spawn = |centre: Vec3, size: Vec3, material: MaterialId| {
            let mut desc = InstanceDesc::new(cube, at(centre));
            desc.rotation = Quat::IDENTITY;
            desc.scale = size;
            desc.material = material;
            renderer
                .scene_mut()
                .spawn(desc)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        spawn(
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(400.0, 1.0, 400.0),
            ground,
        )?;
        spawn(Vec3::new(0.0, 0.5, 0.0), Vec3::new(1.0, 1.0, 1.0), block)?;
        world.lighting.set_light(
            1,
            LightDesc::directional(sun_direction(), SUN_LUX).with_color(SUN_COLOR),
        );
        Ok(Self { shot: None })
    }

    /// Draws one settled frame offscreen to `path` and quits, when `path` is given. The client
    /// must be offscreen.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// The camera at `time` seconds: circling the box at 8 m, 3 m up.
    pub fn camera(time: f32) -> Camera {
        let t = f64::from(time) * 0.1;
        let eye = WorldPos(DVec3::new(8.0 * t.cos(), 3.0, 8.0 * t.sin()));
        Camera::looking_at(eye, at(Vec3::new(0.0, 0.5, 0.0)), 60f32.to_radians())
    }
}

#[cfg(feature = "world")]
impl Game for EmptyScene {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            let dt = 1.0 / 60.0;
            client.shot(&path, SHOT_WARM_FRAMES, dt, |client, capture| {
                client.render(&Self::camera(client.time), capture)
            })?;
            return Ok(false);
        }
        client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        client.render(&Self::camera(client.time), None)?;
        Ok(true)
    }
}

/// The size of [`EmptyCanvas`]'s canvas, in its own pixels.
pub const EMPTY_CANVAS_SIZE: (u32, u32) = (320, 180);

/// The empty 2D scene, as a [`Game`]: what a new 2D game's window shows until the game draws
/// its own. A checked floor of 16-pixel tiles on the pixel canvas and a square that circles,
/// scaled to the window by whole pixels. Esc, or Start on a gamepad, quits.
pub struct EmptyCanvas {
    shot: Option<PathBuf>,
    tiles: euc_renderer::CanvasTexture,
}

impl EmptyCanvas {
    /// What the scene reads from input: Esc and the gamepad's Start quit.
    pub fn input() -> InputDesc {
        quit_input()
    }

    /// Uploads the scene's one texture: a light tile, a dark tile and the square.
    pub fn new(client: &mut Client) -> Result<Self, String> {
        let canvas = client.features.canvas()?;
        let mut rgba = Vec::with_capacity(48 * 16 * 4);
        for _y in 0..16 {
            for x in 0..48 {
                let c: [u8; 4] = match x / 16 {
                    0 => [96, 104, 92, 255],
                    1 => [80, 88, 78, 255],
                    _ => [232, 196, 120, 255],
                };
                rgba.extend_from_slice(&c);
            }
        }
        let tiles = canvas.add_texture(48, 16, rgba)?;
        Ok(Self { shot: None, tiles })
    }

    /// Draws one frame offscreen to `path` and quits, when `path` is given. The client must be
    /// offscreen.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// The canvas at `time` seconds.
    pub fn frame_at(&self, time: f32) -> euc_renderer::CanvasFrame {
        use euc_renderer::{CanvasFrame, CanvasQuad};
        let (w, h) = EMPTY_CANVAS_SIZE;
        let mut frame = CanvasFrame::new(w, h);
        for row in 0..h.div_ceil(16) {
            for col in 0..w.div_ceil(16) {
                let src = [((row + col) % 2) * 16, 0, 16, 16];
                frame.push(CanvasQuad::new(
                    self.tiles,
                    src,
                    [(col * 16) as i32, (row * 16) as i32],
                ));
            }
        }
        let t = time * 0.8;
        let x = (w as f32 / 2.0 + 60.0 * t.cos()).round() as i32 - 8;
        let y = (h as f32 / 2.0 + 40.0 * t.sin()).round() as i32 - 8;
        frame.push(CanvasQuad::new(self.tiles, [32, 0, 16, 16], [x, y]));
        frame
    }
}

impl Game for EmptyCanvas {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let canvas = client.features.canvas()?.clone();
        if let Some(path) = self.shot.take() {
            canvas.submit(self.frame_at(client.time));
            client.render_2d(Some(&path))?;
            println!("shot {}", path.display());
            return Ok(false);
        }
        client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        canvas.submit(self.frame_at(client.time));
        client.render_2d(None)?;
        Ok(true)
    }
}

#[cfg(feature = "world")]
fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)))
}
