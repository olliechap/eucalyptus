//! An empty lit scene: what a new game's window shows until the game draws its own. A ground
//! to stand on, a one-metre box for scale, the sun, the sky and haze, and a camera that circles
//! slowly. Esc, or Start on a gamepad, quits.

use std::path::PathBuf;

use mer_input::{Binding, Control, InputAction, InputContext, Trigger};
use mer_lighting::LightDesc;
use mer_materials::PbrMaterialData;
use mer_math::{DVec3, Quat, Vec3, WorldPos};
use mer_platform::{KeyCode, PadButton};
use mer_renderer::{InstanceDesc, MaterialId, MeshData};

use crate::client::{Camera, Client};
use crate::input::{InputDesc, PLAYER};
use crate::run::Game;

/// Quits the empty scene.
pub const QUIT: InputAction = InputAction::button("starter.quit");

/// Frames drawn before a screenshot, so the temporal passes settle.
pub const SHOT_WARM_FRAMES: usize = 10;

/// Mid-morning sun, in lux, and the direction its light travels.
const SUN_LUX: f32 = 80_000.0;
const SUN_COLOR: [f32; 3] = [1.0, 0.96, 0.9];

fn sun_direction() -> Vec3 {
    // 38 degrees up, from the east-south-east; the light travels away from the sun.
    let (e, a) = (38f32.to_radians(), 110f32.to_radians());
    Vec3::new(-e.cos() * a.sin(), -e.sin(), e.cos() * a.cos())
}

/// The empty lit scene, as a [`Game`]. With a screenshot path it draws one settled frame
/// offscreen, saves it and quits.
pub struct EmptyScene {
    shot: Option<PathBuf>,
}

impl EmptyScene {
    /// What the scene reads from input: Esc and the gamepad's Start quit.
    pub fn input() -> InputDesc {
        let quit = |control| Binding::new(QUIT.id, control, Trigger::Down);
        InputDesc {
            actions: vec![QUIT],
            contexts: vec![InputContext::new("starter", 10)
                .bind(quit(Control::Key(KeyCode::Escape)))
                .bind(quit(Control::Gamepad(PadButton::Start)))],
        }
    }

    /// Builds the scene in `client`: the ground, the box and the sun. The sky, haze and auto
    /// exposure are the environment's and post's defaults.
    pub fn new(client: &mut Client) -> Result<Self, String> {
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
            let mut runtime = client
                .features
                .materials
                .lock()
                .map_err(|e| e.to_string())?;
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
        client.features.lighting.set_light(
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

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z)))
}
