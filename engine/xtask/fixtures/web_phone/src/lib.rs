//! The phone measurement (VER-75): a small 3D scene timed on a real phone, or in headless
//! Chromium to check the page itself. A town of [`HOUSES`] houses, trees and a lamp stands still
//! under a slanted sun while [`WALKERS`] boxes and [`CHARACTERS`] skinned characters move
//! through it and the camera circles, so it has what a small 3D game has: many still shadow
//! casters and a few moving ones.
//!
//! It plays the [`PHASES`] in turn. Each sets a preset and a setting or two, waits until the
//! pipelines are ready and the frames have settled, then times its frames and logs one line,
//! `euc: phone {...}`, with a JSON object. `euc: phone done` ends the run. The page
//! (`page.html`) shows the lines as a table.

use std::path::PathBuf;

use euc_char_render::{CharacterDesc, CharacterId, SkinProfile};
use euc_client::{Camera, Client, ClientDesc, Game, InputDesc, WorldFeatures};
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_platform::Timer;
use euc_reflect::settings::{SettingValue, Values};
use euc_renderer::{GeometryId, InstanceDesc, InstanceId, MaterialId, MeshData};
use euc_settings::{Tier, AUTO_QUALITY_KEY};
use web_smoke_3d::{bent_pose, median_p95, two_joint_bar};

/// Houses along each side of the town.
const SIDE: i32 = 12;
pub const HOUSES: i32 = SIDE * SIDE;
pub const WALKERS: usize = 24;
pub const CHARACTERS: usize = 6;
/// Metres between houses.
const BLOCK_M: f32 = 9.0;
/// Frames drawn, and seconds passed, after the pipelines are ready and before a phase is timed.
const SETTLE_FRAMES: u32 = 4;
const SETTLE_S: f64 = 1.5;
/// Frames a phase times at least, so a very slow machine still gives a median.
const MIN_FRAMES: usize = 3;
/// What each result line starts with, and the last line.
pub const RESULT_LINE: &str = "euc: phone {";
pub const DONE_LINE: &str = "euc: phone done";

/// One part of the run.
#[derive(Clone, Copy, Debug)]
pub struct Phase {
    pub name: &'static str,
    pub tier: Tier,
    /// `r.shadow.keep_still`.
    pub keep_still: bool,
    /// `settings.auto_quality`.
    pub auto: bool,
    pub seconds: f64,
}

/// The run, in order. The first is what a game gives a phone with nothing saved, automatic
/// quality aside, so its numbers are of one quality; the last lets the steps act.
pub const PHASES: [Phase; 5] = [
    phase("phone", Tier::Phone, true, false, 10.0),
    phase("phone, all shadows redrawn", Tier::Phone, false, false, 8.0),
    phase("low", Tier::Low, false, false, 8.0),
    phase("medium", Tier::Medium, false, false, 8.0),
    phase("phone, automatic quality", Tier::Phone, true, true, 20.0),
];

const fn phase(
    name: &'static str,
    tier: Tier,
    keep_still: bool,
    auto: bool,
    seconds: f64,
) -> Phase {
    Phase {
        name,
        tier,
        keep_still,
        auto,
        seconds,
    }
}

/// The page's client: silent, with no rows of its own.
pub fn desc() -> ClientDesc {
    let mut desc = ClientDesc::new("Phone test", "web-phone");
    desc.input = InputDesc::default();
    desc.silent = true;
    desc
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// A share of 0 to 1 for item `i`, the same on every run.
fn share(i: u32, salt: u32) -> f32 {
    let n = i
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(salt.wrapping_mul(0x85EB_CA6B));
    let n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
    ((n ^ (n >> 12)) >> 16) as f32 / 65_535.0
}

/// A pitched roof over a unit square: its ridge along x, half a metre high.
fn roof() -> MeshData {
    let faces: [&[[f32; 3]]; 4] = [
        &[
            [-0.5, 0.0, 0.5],
            [0.5, 0.0, 0.5],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
        &[
            [0.5, 0.0, -0.5],
            [-0.5, 0.0, -0.5],
            [-0.5, 0.5, 0.0],
            [0.5, 0.5, 0.0],
        ],
        &[[0.5, 0.0, 0.5], [0.5, 0.0, -0.5], [0.5, 0.5, 0.0]],
        &[[-0.5, 0.0, -0.5], [-0.5, 0.0, 0.5], [-0.5, 0.5, 0.0]],
    ];
    let mut mesh = MeshData::default();
    for face in faces {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend(face);
        mesh.uvs.extend(face.iter().map(|p| [p[0], p[2]]));
        for i in 1..face.len() as u32 - 1 {
            mesh.indices.extend([first, first + i, first + i + 1]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// A tree's crown: an eight-sided cone, one unit high and wide.
fn cone() -> MeshData {
    let mut mesh = MeshData::default();
    let rim = |i: u32| {
        let a = std::f32::consts::TAU * i as f32 / 8.0;
        [0.5 * a.cos(), 0.0, -0.5 * a.sin()]
    };
    for i in 0..8 {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend([rim(i), rim(i + 1), [0.0, 1.0, 0.0]]);
        mesh.uvs.extend([[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]);
        mesh.indices.extend([first, first + 1, first + 2]);
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// The frames of the phase being timed.
#[derive(Default)]
struct Run {
    ready_frames: u32,
    ready_for: Option<Timer>,
    timed: Option<Timer>,
    /// Between the starts of frames, and the work each did on the CPU, in ms.
    intervals: Vec<f64>,
    cpu: Vec<f64>,
    gpu: Vec<f64>,
}

/// The scene and its run, as a [`Game`].
pub struct Town {
    shot: Option<PathBuf>,
    walkers: Vec<InstanceId>,
    characters: Vec<CharacterId>,
    /// The preset the client chose for itself, before the run sets its own.
    chosen: Tier,
    phases: Vec<Phase>,
    current: usize,
    started: bool,
    run: Run,
    since_last: Option<Timer>,
    time: f32,
    results: Vec<String>,
}

impl Town {
    pub fn new(client: &mut Client) -> Result<Self, String> {
        let world = client.features.world()?.clone();
        let renderer = &mut client.renderer;
        let mut town = Builder::new(renderer, &world)?;
        let ground = town.material("ground", [0.23, 0.3, 0.14], 0.95)?;
        let road = town.material("road", [0.2, 0.19, 0.18], 0.9)?;
        let walls = [
            town.material("plaster", [0.72, 0.66, 0.55], 0.85)?,
            town.material("brick", [0.45, 0.2, 0.14], 0.8)?,
            town.material("wood", [0.35, 0.24, 0.15], 0.8)?,
        ];
        let tiles = town.material("tiles", [0.4, 0.16, 0.1], 0.7)?;
        let leaves = town.material("leaves", [0.1, 0.25, 0.08], 0.9)?;
        let cloth = town.material("cloth", [0.15, 0.25, 0.55], 0.8)?;
        let (cube, roof, cone) = (town.cube, town.roof, town.cone);
        let size = SIDE as f32 * BLOCK_M;
        town.add(
            cube,
            at(0.0, -0.5, 0.0),
            [size * 2.0, 1.0, size * 2.0],
            ground,
        )?;
        for lane in 0..=SIDE {
            let x = (lane as f32 - SIDE as f32 * 0.5) * BLOCK_M;
            town.add(cube, at(x, 0.0, 0.0), [2.4, 0.04, size], road)?;
        }
        for i in 0..HOUSES as u32 {
            let (col, row) = ((i as i32 % SIDE) as f32, (i as i32 / SIDE) as f32);
            let x = (col - SIDE as f32 * 0.5 + 0.5) * BLOCK_M;
            let z = (row - SIDE as f32 * 0.5 + 0.5) * BLOCK_M;
            let (w, d) = (3.5 + share(i, 1), 4.0 + 1.5 * share(i, 2));
            let h = 2.8 + 2.5 * share(i, 3).round();
            let wall = walls[(share(i, 4) * 2.99) as usize];
            town.add(cube, at(x, h * 0.5, z), [w, h, d], wall)?;
            town.add(roof, at(x, h, z), [w + 0.5, 3.0, d + 0.5], tiles)?;
            town.add(
                cube,
                at(x + 0.8, h + 1.1, z + 0.6),
                [0.5, 1.4, 0.5],
                walls[1],
            )?;
            if share(i, 5) > 0.4 {
                let (tx, tz) = (x + 3.0, z + 3.2);
                let height = 2.5 + 2.0 * share(i, 6);
                town.add(cube, at(tx, 0.6, tz), [0.25, 1.2, 0.25], walls[2])?;
                town.add(cone, at(tx, 1.0, tz), [2.0, height, 2.0], leaves)?;
            }
        }
        let walkers = (0..WALKERS)
            .map(|_| town.add(cube, at(0.0, 0.9, 0.0), [0.5, 1.7, 0.35], cloth))
            .collect::<Result<_, _>>()?;
        let characters = &world.characters;
        let device = renderer.device().clone();
        let scene = renderer.scene_mut();
        let mesh = characters
            .add_mesh(&device, scene, &two_joint_bar())
            .map_err(|e| e.to_string())?;
        let skin =
            scene.add_material(SkinProfile::with_albedo([0.62, 0.45, 0.38]).standard_material());
        let characters = (0..CHARACTERS)
            .map(|_| {
                let desc = CharacterDesc::new(mesh, skin, WorldPos::ORIGIN);
                let id = characters.spawn(scene, desc)?;
                characters.set_pose(scene, id, &bent_pose())?;
                Ok(id)
            })
            .collect::<Result<_, euc_char_render::CharacterError>>()
            .map_err(|e| e.to_string())?;
        world.lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(-0.55, -0.75, -0.35), 80_000.0)
                .with_color([1.0, 0.95, 0.88]),
        );
        let lamp = at(0.0, 5.0, 4.5);
        world.lighting.set_light(
            2,
            LightDesc::spot(lamp, Vec3::new(0.0, -1.0, 0.0), 60_000.0, 14.0, 0.5, 0.8)
                .with_shadows(true),
        );
        Ok(Self {
            shot: None,
            walkers,
            characters,
            chosen: client.settings.quality(),
            phases: PHASES.to_vec(),
            current: 0,
            started: false,
            run: Run::default(),
            since_last: None,
            time: 0.0,
            results: Vec::new(),
        })
    }

    /// Draws one settled frame of the first phase offscreen to `path` and quits, when `path` is
    /// given.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// Times each phase for `seconds` instead of its own length, for a test.
    pub fn lasting(mut self, seconds: f64) -> Self {
        for phase in &mut self.phases {
            phase.seconds = seconds;
        }
        self
    }

    /// The JSON objects logged so far.
    pub fn results(&self) -> &[String] {
        &self.results
    }

    fn camera(&self) -> Camera {
        let a = self.time * 0.12;
        Camera::looking_at(
            at(26.0 * a.sin(), 9.0, 26.0 * a.cos()),
            at(0.0, 1.5, 0.0),
            55f32.to_radians(),
        )
    }

    /// Walks everyone along the lanes.
    fn walk(&mut self, client: &mut Client) -> Result<(), String> {
        let world = client.features.world()?.clone();
        let scene = client.renderer.scene_mut();
        let place = |i: usize, time: f32| {
            let lane = (i % 5) as f32 - 2.0;
            let way = if i.is_multiple_of(2) { 1.0 } else { -1.0 };
            let along = (share(i as u32, 9) * 48.0 + time * 1.4).rem_euclid(48.0) - 24.0;
            (lane * BLOCK_M + 0.6 * way, along * way)
        };
        for (i, id) in self.walkers.iter().enumerate() {
            let (x, z) = place(i, self.time);
            let size = Vec3::new(0.5, 1.7, 0.35);
            scene
                .set_transform(*id, at(x, 0.87, z), Quat::IDENTITY, size)
                .map_err(|e| e.to_string())?;
        }
        for (i, id) in self.characters.iter().enumerate() {
            let (x, z) = place(i + 40, self.time);
            world
                .characters
                .set_transform(scene, *id, at(x, 0.02, z), Quat::IDENTITY, Vec3::ONE)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Puts phase `phase`'s settings in force.
    fn begin(&mut self, client: &mut Client, phase: Phase) -> Result<(), String> {
        let store = &mut client.settings.store;
        let mut game = Values::new();
        game.set("r.shadow.keep_still", SettingValue::Bool(phase.keep_still));
        let problems = store.set_game_values(&game);
        if !problems.is_empty() {
            return Err(format!("{problems:?}"));
        }
        store.apply_preset(phase.tier).map_err(|e| e.to_string())?;
        store
            .set(AUTO_QUALITY_KEY, SettingValue::Bool(phase.auto))
            .map_err(|e| e.to_string())?;
        client.apply_settings();
        client.renderer.set_frame_timing(true);
        self.run = Run::default();
        self.started = true;
        euc_client::console_line(&format!("euc: phone phase {}", phase.name));
        Ok(())
    }

    fn result(&self, client: &Client, phase: Phase, world: &WorldFeatures) -> String {
        let (interval, p95) = median_p95(&self.run.intervals);
        let (cpu, _) = median_p95(&self.run.cpu);
        let gpu = match self.run.gpu.is_empty() {
            true => "null".to_string(),
            false => format!("{:.2}", median_p95(&self.run.gpu).0),
        };
        let mean = self.run.intervals.iter().sum::<f64>() / self.run.intervals.len() as f64;
        let (w, h) = client.size();
        let stats = world.lighting.stats();
        format!(
            "{{\"phase\":\"{}\",\"fps\":{:.1},\"frame_ms\":{interval:.2},\"p95_ms\":{p95:.2},\"cpu_ms\":{cpu:.2},\"gpu_ms\":{gpu},\"frames\":{},\"width\":{w},\"height\":{h},\"scale\":{:.2},\"shadow_draws\":{},\"maps_idle\":{},\"steps\":{},\"indirect_draws\":{},\"lean\":{},\"chosen\":\"{}\"}}",
            phase.name,
            1000.0 / mean,
            self.run.intervals.len(),
            world.post.render_scale(),
            stats.shadow_draws,
            stats.shadow_maps_idle,
            client.auto_quality().level(),
            client.renderer.last_report().indirect_draws,
            u8::from(stats.lean_resolve),
            self.chosen.as_str(),
        )
    }
}

/// Makes the town's parts.
struct Builder<'a> {
    renderer: &'a mut euc_renderer::Renderer,
    world: &'a WorldFeatures,
    cube: GeometryId,
    roof: GeometryId,
    cone: GeometryId,
}

impl<'a> Builder<'a> {
    fn new(
        renderer: &'a mut euc_renderer::Renderer,
        world: &'a WorldFeatures,
    ) -> Result<Self, String> {
        let device = renderer.device().clone();
        let mut geometry = |mesh: &MeshData| {
            let meshes = renderer.scene_mut().meshes_mut();
            let handle = meshes.upload(&device, mesh).map_err(|e| e.to_string())?;
            meshes.single(handle).map_err(|e| e.to_string())
        };
        let (cube, roof, cone) = (
            geometry(&MeshData::cube(0.5))?,
            geometry(&roof())?,
            geometry(&cone())?,
        );
        Ok(Self {
            renderer,
            world,
            cube,
            roof,
            cone,
        })
    }

    fn material(
        &mut self,
        name: &str,
        [r, g, b]: [f32; 3],
        rough: f32,
    ) -> Result<MaterialId, String> {
        let data = PbrMaterialData {
            name: format!("web_phone.{name}"),
            base_color: [r, g, b, 1.0],
            metallic: 0.0,
            roughness: rough,
            ..PbrMaterialData::default()
        };
        let instance = data.to_instance().map_err(|e| e.to_string())?;
        let mut runtime = self.world.materials.lock().map_err(|e| e.to_string())?;
        runtime
            .add_instance(self.renderer.scene_mut(), instance)
            .map_err(|e| e.to_string())
    }

    fn add(
        &mut self,
        mesh: GeometryId,
        position: WorldPos,
        size: [f32; 3],
        material: MaterialId,
    ) -> Result<InstanceId, String> {
        let mut desc = InstanceDesc::new(mesh, position);
        desc.scale = Vec3::new(size[0], size[1], size[2]);
        desc.material = material;
        self.renderer
            .scene_mut()
            .spawn(desc)
            .map_err(|e| e.to_string())
    }
}

/// Whether the renderer has no feature still making or replacing its pipelines.
fn renderer_ready(client: &Client) -> bool {
    let report = client.renderer.last_report();
    client.renderer.pending_features().is_empty()
        && report.pending_features.is_empty()
        && report.rebuilding_features.is_empty()
}

impl Game for Town {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            self.begin(client, PHASES[0])?;
            self.walk(client)?;
            let camera = self.camera();
            client.shot(&path, 40, 1.0 / 60.0, |client, capture| {
                client.render(&camera, capture)
            })?;
            return Ok(false);
        }
        let Some(phase) = self.phases.get(self.current).copied() else {
            return Ok(true);
        };
        if !self.started {
            self.begin(client, phase)?;
        }
        let interval_ms = self
            .since_last
            .replace(Timer::start())
            .map(|t| t.elapsed_secs() * 1000.0);
        let work = Timer::start();
        self.time += client.begin_frame().min(0.1);
        client.input.sample(false);
        self.walk(client)?;
        let camera = self.camera();
        client.render(&camera, None)?;
        let world = client.features.world()?.clone();
        let run = &mut self.run;
        if let Some(timed) = &run.timed {
            run.intervals.extend(interval_ms);
            run.cpu.push(work.elapsed_secs() * 1000.0);
            run.gpu
                .extend(client.renderer.gpu_frame_time().map(|t| t.gpu_ms));
            if timed.elapsed_secs() >= phase.seconds && run.intervals.len() >= MIN_FRAMES {
                let line = self.result(client, phase, &world);
                euc_client::console_line(&format!("euc: phone {line}"));
                self.results.push(line);
                (self.current, self.started) = (self.current + 1, false);
                if self.current == self.phases.len() {
                    let errors = client.renderer.device().validation_error_count();
                    euc_client::console_line(&format!("euc: validation errors {errors}"));
                    euc_client::console_line(DONE_LINE);
                }
            }
        } else if renderer_ready(client) {
            run.ready_frames += 1;
            let since = run.ready_for.get_or_insert_with(Timer::start);
            if run.ready_frames >= SETTLE_FRAMES && since.elapsed_secs() >= SETTLE_S {
                run.timed = Some(Timer::start());
            }
        }
        Ok(true)
    }
}
