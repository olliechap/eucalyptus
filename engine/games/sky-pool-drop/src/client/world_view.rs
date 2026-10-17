//! The greybox on the GPU: every scene piece as a box, the mast and jib as lattices, the
//! ladders as rails and rungs, Troy and the crowd as figures, and the light of each round: its
//! sun and lamps, the sky and haze `mer_env_render` draws, and the exposure `mer_post` meters.

use std::path::Path;

use mer_env_render::{AnalyticSky, EnvironmentHandle, FogSettings, HeightFog, SkyBrightness};
use mer_gameplay::camera::quat_mul;
use mer_lighting::{LightDesc, LightingHandle};
use mer_materials::material::EMISSIVE_FACTOR;
use mer_materials::{ParameterValue, PbrMaterialData, SharedRuntime};
use mer_math::{DVec3, Quat, Vec3, WorldPos};
use mer_physics::WorldTransform;
use mer_post::exposure::exposure_from_ev100;
use mer_post::{ExposureMode, ExposureSettings, PostHandle};
use mer_renderer::{
    GeometryId, InstanceDesc, InstanceId, MaterialId, MeshData, Renderer, FLAG_CAST_SHADOW,
    FLAG_HIDDEN,
};

use mer_char_render::{CharacterDesc, CharacterId, CharacterMeshId, Characters};

use super::anim::{Animator, Rig};
use super::figure::{load_figure, srgb, FigurePart, Pose, Tint};
use crate::clips::{loops, state_for, ClipMap, CrowdClipMap};
use crate::crowd::Mood;
use crate::round::{Phase, Round};
use crate::scene::{Piece, Shape, Surface};
use crate::session::Session;

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(v.x as f64, v.y as f64, v.z as f64))
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

/// Rotation that turns +X onto `dir`.
fn rotation_to(dir: Vec3) -> Quat {
    let d = dir.normalize_or_zero();
    let horizontal = (d.x * d.x + d.z * d.z).sqrt();
    let yaw = Quat::from_axis_angle(Vec3::UP, (-d.z).atan2(d.x));
    let pitch = Quat::from_axis_angle(Vec3::Z, d.y.atan2(horizontal));
    quat_mul(yaw, pitch)
}

/// A box placement: centre, rotation and full size.
#[derive(Clone, Copy, Debug)]
struct Placed {
    centre: Vec3,
    rotation: Quat,
    size: Vec3,
}

/// A bar of square section `thick` from `a` to `b`.
fn bar(a: Vec3, b: Vec3, thick: f32) -> Placed {
    let d = b - a;
    Placed {
        centre: a + d * 0.5,
        rotation: rotation_to(d),
        size: Vec3::new(d.length(), thick, thick),
    }
}

/// The material names the greybox uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Mat {
    Crane,
    CraneDark,
    Concrete,
    ConcreteDark,
    Asphalt,
    Deck,
    Tile,
    Water,
    Grating,
    Steel,
    Cab,
    Counterweight,
    Couch,
    Wood,
    White,
    Rebar,
    Crowd(u8),
    Card,
    Lamp,
    Neon,
    Ground,
}

/// Linear colour, roughness, metallic, and emitted radiance as a share of the round's white.
fn look(m: Mat) -> ([f32; 4], f32, f32, f32) {
    match m {
        Mat::Crane => (srgb(0xe8b417), 0.55, 0.2, 0.0),
        Mat::CraneDark => (srgb(0x8a6c10), 0.6, 0.2, 0.0),
        Mat::Concrete => (srgb(0x9a9a96), 0.9, 0.0, 0.0),
        Mat::ConcreteDark => (srgb(0x858580), 0.95, 0.0, 0.0),
        Mat::Asphalt => (srgb(0x3b3d40), 0.95, 0.0, 0.0),
        Mat::Ground => (srgb(0x706d64), 1.0, 0.0, 0.0),
        Mat::Deck => (srgb(0xd9d0bf), 0.7, 0.0, 0.0),
        Mat::Tile => (srgb(0xf2f4f5), 0.3, 0.0, 0.0),
        Mat::Water => (srgb(0x3fd0d4), 0.05, 0.0, 0.25),
        Mat::Grating => (srgb(0x707478), 0.6, 0.6, 0.0),
        Mat::Steel => (srgb(0x55595e), 0.5, 0.8, 0.0),
        Mat::Cab => (srgb(0xf0f0ee), 0.5, 0.0, 0.0),
        Mat::Counterweight => (srgb(0x1c1c1c), 0.8, 0.0, 0.0),
        Mat::Couch => (srgb(0x6b7c8f), 0.9, 0.0, 0.0),
        Mat::Wood => (srgb(0x8a6a4a), 0.7, 0.0, 0.0),
        Mat::White => (srgb(0xf4f4f4), 0.4, 0.0, 0.0),
        Mat::Rebar => (srgb(0x7a4a2a), 0.8, 0.4, 0.0),
        Mat::Crowd(i) => {
            const SHIRTS: [u32; 6] = [0xc0392b, 0x2e86c1, 0x27ae60, 0xf1c40f, 0x8e44ad, 0xecf0f1];
            (srgb(SHIRTS[i as usize % SHIRTS.len()]), 0.8, 0.0, 0.0)
        }
        Mat::Card => (srgb(0xffffff), 0.6, 0.0, 0.05),
        Mat::Lamp => (srgb(0xfff2cc), 0.5, 0.0, 0.6),
        Mat::Neon => (srgb(0xff3fa4), 0.5, 0.0, 1.0),
    }
}

fn piece_mat(piece: &Piece) -> Mat {
    let n = piece.name.as_str();
    let has = |t: &str| piece.has_tag(t);
    match piece.surface {
        Surface::Water => Mat::Water,
        _ if n == "street" => Mat::Asphalt,
        _ if has("counterweight") => Mat::Counterweight,
        _ if has("cab") => Mat::Cab,
        _ if has("trolley") => Mat::CraneDark,
        _ if has("hoist") => Mat::Grating,
        _ if has("rest") || has("grating") || has("landing") => Mat::Grating,
        _ if has("pendant") => Mat::Steel,
        _ if has("crane") => Mat::Crane,
        _ if has("rebar") => Mat::Rebar,
        _ if has("basin") || has("coping") || has("board") => Mat::Tile,
        _ if n == "unit.couch" => Mat::Couch,
        _ if n == "unit.lamp" => Mat::Lamp,
        _ if has("furniture") => Mat::White,
        _ if has("bar") => Mat::Wood,
        _ if has("deck") && !has("frame") => Mat::Deck,
        _ if has("core") => Mat::ConcreteDark,
        _ => Mat::Concrete,
    }
}

/// The light of one round.
#[derive(Clone, Copy, Debug)]
pub struct RoundLight {
    /// Direction the sun's (or moon's) light travels.
    pub sun_dir: Vec3,
    pub sun_lux: f32,
    pub sun_color: [f32; 3],
    /// The drawn sky's average luminance over the upper hemisphere, cosine-weighted, in nits.
    pub sky_nits: f32,
    /// How blue the drawn sky is: the share of the way from white to [`PALETTE_SKY`].
    pub sky_blue: f32,
    /// The sky that lights the scene: its average luminance in nits, which sets how bright the
    /// shade is. It has a real clear sky's colour, [`LIGHT_SKY_BLUE`] of the way to the palette's.
    pub ambient_nits: f32,
    /// The average below the horizon: the ground's bounce light and the far ground, in nits.
    pub ground_nits: f32,
    /// Height-fog extinction per metre at street level, thinning with height.
    pub haze: f32,
    /// The round's key exposure in EV100. Auto exposure meters within `ev_below` stops under it
    /// and `ev_above` over it; glows and particles are set against it.
    pub ev100: f32,
    pub ev_below: f32,
    pub ev_above: f32,
    /// The grade's white balance in kelvin: 6500 is neutral, lower is cooler.
    pub white_balance_k: f32,
    pub night: bool,
}

impl RoundLight {
    /// The exposure multiplier at the key EV: `1 / exposure()` nits read as white.
    pub fn exposure(&self) -> f32 {
        exposure_from_ev100(self.ev100, 0.0)
    }

    /// The sky `mer_env_render` draws, blue above the horizon and the ground's grey below, and
    /// the plainer, dimmer sky it hands lighting as ambient.
    pub fn sky(&self) -> AnalyticSky {
        let scaled = |tint: [f32; 3], nits: f32| tint.map(|c| c * nits.max(0.0));
        let lower = scaled(at_luminance(GROUND_TINT), self.ground_nits);
        AnalyticSky {
            brightness: SkyBrightness::Hemispheres {
                upper: scaled(sky_tint(self.sky_blue), self.sky_nits),
                lower,
            },
            ambient: Some(SkyBrightness::Hemispheres {
                upper: scaled(sky_tint(LIGHT_SKY_BLUE), self.ambient_nits),
                lower,
            }),
            ..AnalyticSky::default()
        }
    }

    /// Haze from the street up, lit like the shade rather than like the drawn sky.
    pub fn fog(&self) -> FogSettings {
        FogSettings {
            enabled: self.haze > 0.0,
            height_fog: HeightFog {
                density: self.haze,
                height: 0.0,
            },
            inscatter: (self.ambient_nits / self.sky_nits.max(1e-6)).clamp(0.0, 1.0),
            ..FogSettings::default()
        }
    }

    /// Auto exposure held near the key EV, so the night stays dark and noon stays bright.
    pub fn exposure_settings(&self) -> ExposureSettings {
        ExposureSettings {
            mode: ExposureMode::Auto {
                min_ev100: self.ev100 - self.ev_below,
                max_ev100: self.ev100 + self.ev_above,
                speed_up: 3.0,
                speed_down: 1.0,
            },
            ..ExposureSettings::default()
        }
    }
}

/// Rec. 709 luminance of a linear colour.
fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `c` scaled to luminance 1.
fn at_luminance(c: [f32; 3]) -> [f32; 3] {
    let l = luminance(c).max(1e-6);
    c.map(|v| v / l)
}

/// The exposed scene colour, at luminance 1, that AgX and the round grade show as the
/// palette's sky blue #8EC5F0 (`07-look.md`) at 1.86 stops over middle grey. It is bluer than
/// any real sky because AgX pulls bright colours toward white.
pub const PALETTE_SKY: [f32; 3] = [0.2086, 0.9969, 3.3613];

/// How blue the sky that lights the scene is, of the way to [`PALETTE_SKY`]: about a real
/// clear sky's linear colour, so shade is cool without turning blue.
pub const LIGHT_SKY_BLUE: f32 = 0.2;

/// The far ground and the street's bounce: a warm grey.
const GROUND_TINT: [f32; 3] = [1.04, 1.0, 0.93];

/// A sky colour at luminance 1, `blue` of the way from white to [`PALETTE_SKY`].
pub fn sky_tint(blue: f32) -> [f32; 3] {
    let blue = blue.clamp(0.0, 1.0);
    at_luminance([0, 1, 2].map(|i| 1.0 + (PALETTE_SKY[i] - 1.0) * blue))
}

/// Mid-morning, midday with haze, late gold afternoon, and night.
pub fn round_light(round: Option<Round>) -> RoundLight {
    let sun = |elev_deg: f32, az_deg: f32| {
        // Azimuth from north, clockwise; the light travels away from the sun.
        let (e, a) = (elev_deg.to_radians(), az_deg.to_radians());
        let to_sun = Vec3::new(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos());
        to_sun * -1.0
    };
    match round {
        Some(Round::TierTwo) => RoundLight {
            sun_dir: sun(68.0, 160.0),
            sun_lux: 100_000.0,
            sun_color: [1.0, 0.98, 0.95],
            sky_nits: 28_000.0,
            sky_blue: 0.9,
            ambient_nits: 8000.0,
            ground_nits: 4000.0,
            haze: 0.008,
            ev100: 15.5,
            ev_below: 1.0,
            ev_above: 0.5,
            white_balance_k: 6500.0,
            night: false,
        },
        Some(Round::TierThree) => RoundLight {
            sun_dir: sun(14.0, 285.0),
            sun_lux: 40_000.0,
            sun_color: [1.0, 0.72, 0.45],
            sky_nits: 9000.0,
            sky_blue: 0.6,
            ambient_nits: 3500.0,
            ground_nits: 1500.0,
            haze: 0.006,
            ev100: 14.25,
            ev_below: 1.0,
            ev_above: 0.5,
            white_balance_k: 6500.0,
            night: false,
        },
        Some(Round::NightRun) => RoundLight {
            sun_dir: sun(40.0, 200.0),
            sun_lux: 0.3,
            sun_color: [0.7, 0.8, 1.0],
            sky_nits: 1.2,
            sky_blue: 0.6,
            ambient_nits: 1.2,
            ground_nits: 0.3,
            haze: 0.005,
            // Never brighter than the key, so the dark stays dark; the lights can stop it down.
            ev100: 5.85,
            ev_below: 0.0,
            ev_above: 3.0,
            white_balance_k: 5000.0,
            night: true,
        },
        // Tier one and the menus: mid-morning, soft and clear.
        _ => RoundLight {
            sun_dir: sun(38.0, 110.0),
            sun_lux: 80_000.0,
            sun_color: [1.0, 0.96, 0.9],
            sky_nits: 20_000.0,
            sky_blue: 0.9,
            ambient_nits: 6500.0,
            ground_nits: 3200.0,
            haze: 0.004,
            ev100: 15.25,
            ev_below: 1.0,
            ev_above: 0.5,
            white_balance_k: 6500.0,
            night: false,
        },
    }
}

/// Contrast and saturation of the grade in every round: the analytic sky and AgX read flat
/// and grey without a little of each.
const GRADE_CONTRAST: f32 = 1.1;
const GRADE_SATURATION: f32 = 1.2;

/// The handles that set a round's look: lights, the sky and fog, and post.
pub struct Look {
    pub lighting: LightingHandle,
    pub environment: EnvironmentHandle,
    pub post: PostHandle,
}

/// How close a lattice bar's centre line may come to the camera before it is hidden, metres.
const LATTICE_CLEAR_M: f32 = 0.6;
/// How close a lattice bar's centre line may come to the camera's sight of Troy, metres.
const SIGHT_CLEAR_M: f32 = 0.3;
/// The sight lines stop this far short of Troy, so the bars he stands beside stay.
const SIGHT_STOP_M: f32 = 0.5;
/// Heights on Troy the camera keeps a clear sight of: head and hips.
const SIGHT_HEIGHTS_M: [f32; 2] = [1.6, 0.8];

/// One drawn bar of a lattice, for clearing it from in front of the camera.
struct LatticeBar {
    id: InstanceId,
    a: Vec3,
    b: Vec3,
    hidden: bool,
}

/// The closest distance between the segments `p1`..`q1` and `p2`..`q2` (Ericson, *Real-Time
/// Collision Detection*, 5.1.9).
fn segment_gap(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> f32 {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let eps = 1e-8;
    let (s, t) = if a <= eps && e <= eps {
        (0.0, 0.0)
    } else if a <= eps {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= eps {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let s = if denom > eps {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let t = (b * s + f) / e;
            if t < 0.0 {
                ((-c / a).clamp(0.0, 1.0), 0.0)
            } else if t > 1.0 {
                (((b - c) / a).clamp(0.0, 1.0), 1.0)
            } else {
                (s, t)
            }
        }
    };
    ((p1 + d1 * s) - (p2 + d2 * t)).length()
}

struct Figure {
    parts: Vec<InstanceId>,
    /// A box standing in for a model that did not load.
    boxed: bool,
    /// GPU-skinned instead: one character per part, posed by an animator on `rigs[rig]`.
    skinned: Option<SkinnedFigure>,
}

struct SkinnedFigure {
    chars: Vec<CharacterId>,
    rig: usize,
    anim: Animator,
    /// The model's lowest point in the bind pose, lifted to the feet.
    feet_y: f32,
}

/// A skinned model loaded once: its rig, parts on the GPU and lowest point.
struct SkinnedModel {
    rig: usize,
    parts: Vec<(CharacterMeshId, MaterialId)>,
    feet_y: f32,
}

/// Instances, materials and lights for one session.
pub struct WorldView {
    cube: GeometryId,
    materials: Vec<(Mat, MaterialId)>,
    /// Instances of pieces the game moves, with the piece's half-size.
    movers: Vec<(usize, InstanceId, Vec3)>,
    troy: Figure,
    troy_parts_capsule: bool,
    crowd: Vec<(Figure, InstanceId)>,
    characters: Option<Characters>,
    rigs: Vec<Rig>,
    lattice: Vec<LatticeBar>,
    /// How faded Troy is now, 0 solid to 1 gone.
    troy_fade: f32,
    troy_clips: ClipMap,
    crowd_clips: CrowdClipMap,
    pub light: RoundLight,
    shown_round: Option<Option<Round>>,
    runtime: SharedRuntime,
    names: usize,
}

/// A view error: a renderer or material failure, as text.
pub type ViewError = String;

fn err(e: impl std::fmt::Display) -> ViewError {
    e.to_string()
}

impl WorldView {
    /// Builds the scene's instances. `content` is the game's content folder.
    pub fn new(
        r: &mut Renderer,
        runtime: SharedRuntime,
        characters: Option<Characters>,
        s: &Session,
        content: &Path,
    ) -> Result<Self, ViewError> {
        let device = r.device().clone();
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .map_err(err)?;
        let cube = r.scene_mut().meshes_mut().single(mesh).map_err(err)?;
        let mut view = Self {
            cube,
            materials: Vec::new(),
            movers: Vec::new(),
            troy: Figure {
                parts: Vec::new(),
                boxed: false,
                skinned: None,
            },
            troy_parts_capsule: false,
            crowd: Vec::new(),
            characters,
            rigs: Vec::new(),
            lattice: Vec::new(),
            troy_fade: 0.0,
            troy_clips: ClipMap::shipped()?,
            crowd_clips: CrowdClipMap::shipped()?,
            light: round_light(None),
            shown_round: None,
            runtime,
            names: 0,
        };
        let light = view.light;
        for m in [
            Mat::Crane,
            Mat::CraneDark,
            Mat::Concrete,
            Mat::ConcreteDark,
            Mat::Asphalt,
            Mat::Ground,
            Mat::Deck,
            Mat::Tile,
            Mat::Water,
            Mat::Grating,
            Mat::Steel,
            Mat::Cab,
            Mat::Counterweight,
            Mat::Couch,
            Mat::Wood,
            Mat::White,
            Mat::Rebar,
            Mat::Card,
            Mat::Lamp,
            Mat::Neon,
        ]
        .into_iter()
        .chain((0..6).map(Mat::Crowd))
        {
            let id = view.add_pbr(r, mat_name(m), material(m, &light))?;
            view.materials.push((m, id));
        }
        view.build_scene(r, s).map_err(err)?;
        view.build_troy(r, content)?;
        view.build_crowd(r, s, content)?;
        Ok(view)
    }

    /// Adds a standard material instance and returns its renderer material.
    fn add_pbr(
        &mut self,
        r: &mut Renderer,
        name: String,
        mut data: PbrMaterialData,
    ) -> Result<MaterialId, ViewError> {
        self.names += 1;
        data.name = format!("spd.{}.{name}", self.names);
        let instance = data.to_instance().map_err(err)?;
        let mut rt = self.runtime.lock().map_err(err)?;
        rt.add_instance(r.scene_mut(), instance).map_err(err)
    }

    /// Fades Troy out as the camera comes within `near` metres of his body, gone at `gone`,
    /// should a wall ever push it that close.
    pub fn fade_troy(&mut self, camera: WorldPos, feet: Option<WorldPos>, near: f32, gone: f32) {
        let v = |p: WorldPos| Vec3::new(p.0.x as f32, p.0.y as f32, p.0.z as f32);
        let fade = feet.map_or(0.0, |feet| {
            let feet = v(feet);
            let d = segment_gap(
                v(camera),
                v(camera),
                feet + Vec3::UP * 0.3,
                feet + Vec3::UP * 1.7,
            );
            ((near - d) / (near - gone).max(1e-3)).clamp(0.0, 1.0)
        });
        if fade == self.troy_fade {
            return;
        }
        self.troy_fade = fade;
        if let (Some(characters), Some(figure)) = (&self.characters, &self.troy.skinned) {
            for id in &figure.chars {
                let _ = characters.set_fade(*id, fade);
            }
        }
    }

    /// Waits for every material pipeline, for captures.
    pub fn wait_for_materials(&self) {
        if let Ok(mut rt) = self.runtime.lock() {
            rt.wait_idle(std::time::Duration::from_secs(300));
        }
    }

    fn mat(&self, m: Mat) -> MaterialId {
        self.materials
            .iter()
            .find(|(k, _)| *k == m)
            .map_or(MaterialId::DEFAULT, |(_, id)| *id)
    }

    fn spawn(
        &self,
        r: &mut Renderer,
        p: Placed,
        m: Mat,
    ) -> Result<InstanceId, mer_renderer::RenderError> {
        let mut desc = InstanceDesc::new(self.cube, at(p.centre));
        desc.rotation = p.rotation;
        desc.scale = p.size;
        desc.material = self.mat(m);
        r.scene_mut().spawn(desc)
    }

    fn build_scene(
        &mut self,
        r: &mut Renderer,
        s: &Session,
    ) -> Result<(), mer_renderer::RenderError> {
        // A wide ground past the street's edge.
        self.spawn(
            r,
            Placed {
                centre: Vec3::new(0.0, -1.05, 0.0),
                rotation: Quat::IDENTITY,
                size: Vec3::new(4000.0, 2.0, 4000.0),
            },
            Mat::Ground,
        )?;
        for (i, piece) in s.scene.pieces.iter().enumerate() {
            match piece.surface {
                Surface::Checkpoint => continue,
                Surface::Ladder => {
                    self.ladder(r, piece)?;
                    continue;
                }
                _ if piece.has_tag("lattice") => {
                    self.lattice(r, piece)?;
                    continue;
                }
                Surface::Water => {
                    if let Shape::Box { min, max } = piece.shape {
                        // The surface only, a hand's depth below the deck.
                        let (min, max) = (v3(min), v3(max));
                        let top = max.y - 0.02;
                        self.spawn(
                            r,
                            Placed {
                                centre: Vec3::new(
                                    (min.x + max.x) * 0.5,
                                    top - 0.05,
                                    (min.z + max.z) * 0.5,
                                ),
                                rotation: Quat::IDENTITY,
                                size: Vec3::new(max.x - min.x, 0.1, max.z - min.z),
                            },
                            Mat::Water,
                        )?;
                    }
                    continue;
                }
                _ => {}
            }
            let (centre, rotation, size) = piece_box(piece);
            let id = self.spawn(
                r,
                Placed {
                    centre,
                    rotation,
                    size,
                },
                piece_mat(piece),
            )?;
            if piece.mover.is_some() {
                self.movers.push((i, id, size));
            }
            if piece.name == "jib.top_chord" {
                self.jib_lattice(r, piece)?;
            }
        }
        Ok(())
    }

    /// A lattice box such as the mast: four corner posts with rings and diagonals on each face,
    /// a bay at a time so the bays next to the camera can be cleared.
    fn lattice(
        &mut self,
        r: &mut Renderer,
        piece: &Piece,
    ) -> Result<(), mer_renderer::RenderError> {
        let Shape::Box { min, max } = piece.shape else {
            return Ok(());
        };
        let (min, max) = (v3(min), v3(max));
        let post = 0.16;
        let inset = post * 0.5;
        let corners = [
            Vec3::new(min.x + inset, 0.0, min.z + inset),
            Vec3::new(max.x - inset, 0.0, min.z + inset),
            Vec3::new(max.x - inset, 0.0, max.z - inset),
            Vec3::new(min.x + inset, 0.0, max.z - inset),
        ];
        let step = 2.2;
        let mut y = min.y;
        while y < max.y - 1e-3 {
            let top = (y + step).min(max.y);
            for c in corners {
                let (a, b) = (Vec3::new(c.x, y, c.z), Vec3::new(c.x, top, c.z));
                let placed = Placed {
                    centre: (a + b) * 0.5,
                    rotation: Quat::IDENTITY,
                    size: Vec3::new(post, top - y, post),
                };
                self.spawn_lattice_bar(r, placed, a, b)?;
            }
            y = top;
        }
        let mut y = min.y;
        let mut flip = false;
        while y + step <= max.y + 0.01 {
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                let lift = |p: Vec3, dy: f32| Vec3::new(p.x, y + dy, p.z);
                let (ring_a, ring_b) = (lift(a, step), lift(b, step));
                self.spawn_lattice_bar(r, bar(ring_a, ring_b, 0.08), ring_a, ring_b)?;
                let (from, to) = if flip { (a, b) } else { (b, a) };
                let (diag_a, diag_b) = (lift(from, 0.0), lift(to, step));
                self.spawn_lattice_bar(r, bar(diag_a, diag_b, 0.06), diag_a, diag_b)?;
            }
            flip = !flip;
            y += step;
        }
        Ok(())
    }

    fn spawn_lattice_bar(
        &mut self,
        r: &mut Renderer,
        placed: Placed,
        a: Vec3,
        b: Vec3,
    ) -> Result<(), mer_renderer::RenderError> {
        let id = self.spawn(r, placed, Mat::Crane)?;
        self.lattice.push(LatticeBar {
            id,
            a,
            b,
            hidden: false,
        });
        Ok(())
    }

    /// Hides the lattice bars within arm's reach of the camera and those across its sight of
    /// Troy at `target` (his feet). The camera passes through the mast's lattice, and a post at
    /// arm's length would fill the frame or stand in front of him.
    pub fn clear_lattice(&mut self, r: &mut Renderer, camera: WorldPos, target: Option<WorldPos>) {
        let v = |p: WorldPos| Vec3::new(p.0.x as f32, p.0.y as f32, p.0.z as f32);
        let eye = v(camera);
        let sights = target.map(|feet| {
            SIGHT_HEIGHTS_M.map(|h| {
                let d = v(feet) + Vec3::UP * h - eye;
                let len = d.length();
                let keep = ((len - SIGHT_STOP_M) / len.max(1e-6)).max(0.0);
                eye + d * keep
            })
        });
        for bar in &mut self.lattice {
            let near = segment_gap(eye, eye, bar.a, bar.b) < LATTICE_CLEAR_M
                || sights.is_some_and(|ends| {
                    ends.iter()
                        .any(|end| segment_gap(eye, *end, bar.a, bar.b) < SIGHT_CLEAR_M)
                });
            if near != bar.hidden {
                bar.hidden = near;
                let flags = if near { FLAG_HIDDEN } else { FLAG_CAST_SHADOW };
                let _ = r.scene_mut().set_flags(bar.id, flags);
            }
        }
    }

    /// Diagonals from the jib's top chord to its two bottom chords, and cross bars.
    fn jib_lattice(
        &mut self,
        r: &mut Renderer,
        piece: &Piece,
    ) -> Result<(), mer_renderer::RenderError> {
        let Some(top) = piece.beam_top() else {
            return Ok(());
        };
        let (from, to) = (top.from.0, top.to.0);
        let y_top = from.y as f32 - 0.4;
        let y_bottom = 169.2 + 0.15;
        let mut x = from.x as f32 + 1.0;
        let end = (to.x as f32 - 2.0).min(60.0);
        let mut flip = false;
        while x + 2.0 <= end {
            for z in [-1.0f32, 1.0] {
                let (a, b) = if flip {
                    (Vec3::new(x, y_top, 0.0), Vec3::new(x + 2.0, y_bottom, z))
                } else {
                    (Vec3::new(x, y_bottom, z), Vec3::new(x + 2.0, y_top, 0.0))
                };
                self.spawn(r, bar(a, b, 0.07), Mat::Crane)?;
            }
            self.spawn(
                r,
                bar(
                    Vec3::new(x, y_bottom, -1.0),
                    Vec3::new(x, y_bottom, 1.0),
                    0.07,
                ),
                Mat::Crane,
            )?;
            flip = !flip;
            x += 2.0;
        }
        Ok(())
    }

    /// A ladder volume as two rails and rungs every 0.3 m on its face.
    fn ladder(&mut self, r: &mut Renderer, piece: &Piece) -> Result<(), mer_renderer::RenderError> {
        let Shape::Box { min, max } = piece.shape else {
            return Ok(());
        };
        let (min, max) = (v3(min), v3(max));
        let z = (min.z + max.z) * 0.5;
        let h = max.y - min.y;
        for x in [min.x + 0.05, max.x - 0.05] {
            self.spawn(
                r,
                Placed {
                    centre: Vec3::new(x, min.y + h * 0.5, z),
                    rotation: Quat::IDENTITY,
                    size: Vec3::new(0.06, h, 0.06),
                },
                Mat::Steel,
            )?;
        }
        let mut y = min.y + 0.3;
        while y < max.y {
            self.spawn(
                r,
                bar(
                    Vec3::new(min.x + 0.05, y, z),
                    Vec3::new(max.x - 0.05, y, z),
                    0.035,
                ),
                Mat::Steel,
            )?;
            y += 0.3;
        }
        Ok(())
    }

    fn figure_parts(
        &mut self,
        r: &mut Renderer,
        parts: &[FigurePart],
    ) -> Result<Vec<(GeometryId, MaterialId)>, ViewError> {
        let device = r.device().clone();
        let mut out = Vec::new();
        for part in parts {
            let mesh = r
                .scene_mut()
                .meshes_mut()
                .upload(&device, &part.mesh)
                .map_err(err)?;
            let geometry = r.scene_mut().meshes_mut().single(mesh).map_err(err)?;
            let material = self.add_pbr(r, part.name.clone(), part.material.clone())?;
            out.push((geometry, material));
        }
        Ok(out)
    }

    /// Loads a model for GPU skinning: its rig with `clips`, and each part as a character mesh.
    fn skinned_model<'a>(
        &mut self,
        r: &mut Renderer,
        path: &Path,
        tint: Tint,
        clips: impl IntoIterator<Item = &'a str>,
    ) -> Result<SkinnedModel, ViewError> {
        let characters = self.characters.clone().ok_or("no character feature")?;
        let rig = Rig::load(path, clips)?;
        let runtime = self.runtime.clone();
        let (parts, feet_y) = load_figure(path, tint, Pose::Skinned, &runtime).map_err(err)?;
        let device = r.device().clone();
        let mut out = Vec::new();
        for part in parts {
            let mesh = characters
                .add_mesh(&device, r.scene_mut(), &part.mesh)
                .map_err(err)?;
            let material = self.add_pbr(r, part.name.clone(), part.material.clone())?;
            out.push((mesh, material));
        }
        self.rigs.push(rig);
        Ok(SkinnedModel {
            rig: self.rigs.len() - 1,
            parts: out,
            feet_y,
        })
    }

    /// One posed figure of a skinned model, hidden until placed.
    fn spawn_skinned(
        &mut self,
        r: &mut Renderer,
        model: &SkinnedModel,
    ) -> Result<SkinnedFigure, ViewError> {
        let characters = self.characters.clone().ok_or("no character feature")?;
        let mut chars = Vec::new();
        for (mesh, material) in &model.parts {
            let mut desc = CharacterDesc::new(*mesh, *material, WorldPos::ORIGIN);
            desc.scale = Vec3::ZERO;
            chars.push(characters.spawn(r.scene_mut(), desc).map_err(err)?);
        }
        Ok(SkinnedFigure {
            chars,
            rig: model.rig,
            anim: Animator::new(&self.rigs[model.rig]),
            feet_y: model.feet_y,
        })
    }

    fn build_troy(&mut self, r: &mut Renderer, content: &Path) -> Result<(), ViewError> {
        let path = content.join("meshes/troy/troy_standin.glb");
        if self.characters.is_some() {
            let map = self.troy_clips.clone();
            let clips = map
                .states
                .keys()
                .filter_map(|state| map.clip(state))
                .chain([PROCEDURAL_STAND_IN]);
            match self.skinned_model(r, &path, Tint::Troy, clips) {
                Ok(model) => {
                    self.troy.skinned = Some(self.spawn_skinned(r, &model)?);
                    return Ok(());
                }
                Err(e) => {
                    eprintln!("sky-pool-drop: Troy does not animate ({e}); drawing him still")
                }
            }
        }
        let runtime = self.runtime.clone();
        match load_figure(&path, Tint::Troy, Pose::Standing, &runtime) {
            Ok((parts, _)) => {
                for (geometry, material) in self.figure_parts(r, &parts)? {
                    let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
                    desc.material = material;
                    self.troy
                        .parts
                        .push(r.scene_mut().spawn(desc).map_err(err)?);
                }
            }
            Err(e) => {
                eprintln!("sky-pool-drop: Troy's model did not load ({e}); drawing a capsule");
                self.troy_parts_capsule = true;
                let hi_vis = self.add_pbr(
                    r,
                    "troy.capsule".into(),
                    tint(srgb(super::figure::HI_VIS), 0.8),
                )?;
                let mut desc = InstanceDesc::new(self.cube, WorldPos::ORIGIN);
                desc.material = hi_vis;
                self.troy
                    .parts
                    .push(r.scene_mut().spawn(desc).map_err(err)?);
            }
        }
        Ok(())
    }

    fn build_crowd(
        &mut self,
        r: &mut Renderer,
        s: &Session,
        content: &Path,
    ) -> Result<(), ViewError> {
        const FILES: [&str; 8] = [
            "crowd_m_casual",
            "crowd_w_casual",
            "crowd_m_hoodie",
            "crowd_w_dress",
            "crowd_m_beach",
            "crowd_w_punk",
            "crowd_m_suit",
            "crowd_w_suit",
        ];
        // Each model is skinned when it can be, else drawn still, else a box.
        enum Model {
            Skinned(SkinnedModel),
            Still(Vec<(GeometryId, MaterialId)>),
            Boxed,
        }
        let clip_names: Vec<String> = self.crowd_clips.clips().map(str::to_string).collect();
        let mut models = Vec::new();
        for file in FILES {
            let path = content.join(format!("meshes/crowd/{file}.glb"));
            if self.characters.is_some() {
                let clips = clip_names.iter().map(String::as_str);
                match self.skinned_model(r, &path, Tint::Materials, clips) {
                    Ok(model) => {
                        models.push(Model::Skinned(model));
                        continue;
                    }
                    Err(e) => eprintln!("sky-pool-drop: {file} does not animate ({e})"),
                }
            }
            let runtime = self.runtime.clone();
            models.push(
                match load_figure(&path, Tint::Materials, Pose::Standing, &runtime) {
                    Ok((parts, _)) => Model::Still(self.figure_parts(r, &parts)?),
                    Err(e) => {
                        eprintln!("sky-pool-drop: {file} did not load ({e}); drawing a box");
                        Model::Boxed
                    }
                },
            );
        }
        // As many figures as the night crowd can hold; hidden until placed.
        let most = (s.tuning.crowd.night_people as usize).max(s.crowd.people.len());
        for i in 0..most {
            let mut figure = Figure {
                parts: Vec::new(),
                boxed: false,
                skinned: None,
            };
            match &models[i % models.len()] {
                Model::Skinned(model) => figure.skinned = Some(self.spawn_skinned(r, model)?),
                Model::Still(parts) => {
                    for (geometry, material) in parts {
                        let mut desc = InstanceDesc::new(*geometry, WorldPos::ORIGIN);
                        desc.material = *material;
                        desc.flags |= FLAG_HIDDEN;
                        figure.parts.push(r.scene_mut().spawn(desc).map_err(err)?);
                    }
                }
                Model::Boxed => {
                    let mut desc = InstanceDesc::new(self.cube, WorldPos::ORIGIN);
                    desc.material = self.mat(Mat::Crowd(i as u8));
                    desc.flags |= FLAG_HIDDEN;
                    figure.boxed = true;
                    figure.parts.push(r.scene_mut().spawn(desc).map_err(err)?);
                }
            }
            let mut card = InstanceDesc::new(self.cube, WorldPos::ORIGIN);
            card.material = self.mat(Mat::Card);
            card.flags |= FLAG_HIDDEN;
            let card = r.scene_mut().spawn(card).map_err(err)?;
            self.crowd.push((figure, card));
        }
        Ok(())
    }

    /// Sets the sun, sky, fog, exposure and night lights for `round`, once per change.
    pub fn set_round(&mut self, look: &Look, s: &Session) {
        let round = s.round;
        if self.shown_round == Some(round) {
            return;
        }
        self.shown_round = Some(round);
        let light = round_light(round);
        self.light = light;
        // Emission is set against the exposure, so glows change with the round.
        if let Ok(mut rt) = self.runtime.lock() {
            let mut set = |index: usize, data: PbrMaterialData| {
                let name = format!("spd.{index}.{}", data.name);
                let _ =
                    rt.set_parameter(&name, EMISSIVE_FACTOR, ParameterValue::Vec3(data.emissive));
            };
            for (k, (m, _)) in self.materials.clone().into_iter().enumerate() {
                let mut data = material(m, &light);
                data.name = mat_name(m);
                set(k + 1, data);
            }
        }
        let lighting = &look.lighting;
        lighting.clear_lights();
        lighting.set_light(
            1,
            LightDesc::directional(light.sun_dir, light.sun_lux).with_color(light.sun_color),
        );
        // The environment draws the sky and haze and hands lighting the sky's ambient.
        look.environment.set_sky(light.sky());
        look.environment.set_fog(light.fog());
        look.post.update(|stack| {
            stack.exposure = light.exposure_settings();
            stack.grade.white_balance_k = light.white_balance_k;
            stack.grade.contrast = GRADE_CONTRAST;
            stack.grade.saturation = GRADE_SATURATION;
        });
        // A new round is a cut: exposure starts at its target and TAA drops its history.
        look.post.reset_history();
        if light.night {
            let pool = s
                .scene
                .marker("pool.centre")
                .map(|m| v3(m.pos))
                .unwrap_or(Vec3::new(32.0, 127.7, 0.0));
            // The pool glows from inside.
            lighting.set_light(
                10,
                LightDesc::point(at(pool + Vec3::new(0.0, -0.6, 0.0)), 6000.0, 14.0)
                    .with_color([0.25, 0.85, 0.9]),
            );
            // String lights over the deck.
            for (k, x) in [24.0f32, 29.0, 35.0, 41.0].into_iter().enumerate() {
                for (j, z) in [-7.0f32, 6.0].into_iter().enumerate() {
                    lighting.set_light(
                        20 + (k * 2 + j) as u64,
                        LightDesc::point(at(Vec3::new(x, 130.6, z)), 900.0, 9.0)
                            .with_color([1.0, 0.85, 0.6]),
                    );
                }
            }
            // Work lights on the crane: down the mast, along the jib and over the platform.
            lighting.set_light(
                40,
                LightDesc::spot(
                    at(Vec3::new(1.5, 172.5, 0.0)),
                    Vec3::new(1.0, -0.35, 0.0),
                    5_000.0,
                    70.0,
                    0.35,
                    0.6,
                )
                .with_color([1.0, 0.95, 0.85])
                .with_shadows(true),
            );
            lighting.set_light(
                41,
                LightDesc::spot(
                    at(Vec3::new(0.0, 172.5, 2.0)),
                    Vec3::new(0.0, -1.0, 0.15),
                    4_000.0,
                    40.0,
                    0.5,
                    0.9,
                )
                .with_color([1.0, 0.95, 0.85]),
            );
            // A lamp on the trolley lights the far half of the walk.
            lighting.set_light(
                42,
                LightDesc::spot(
                    at(Vec3::new(30.0, 173.0, 0.0)),
                    Vec3::new(0.0, -1.0, 0.0),
                    4_000.0,
                    30.0,
                    0.6,
                    1.1,
                )
                .with_color([1.0, 0.95, 0.85]),
            );
            lighting.set_light(
                42,
                LightDesc::point(at(Vec3::new(-2.6, 149.5, 3.6)), 3000.0, 12.0)
                    .with_color([1.0, 0.9, 0.7]),
            );
            lighting.set_light(
                43,
                LightDesc::point(at(Vec3::new(2.6, 136.5, 3.0)), 3000.0, 12.0)
                    .with_color([1.0, 0.9, 0.7]),
            );
            // Neon Dirt's glow a few blocks south.
            if let Ok(neon) = s.scene.marker("neon_dirt") {
                lighting.set_light(
                    50,
                    LightDesc::point(at(v3(neon.pos)), 4.0e6, 380.0).with_color([1.0, 0.25, 0.64]),
                );
            }
        }
    }

    /// Moves what moves: the hoist and trolley, Troy, and the crowd.
    pub fn sync(&mut self, r: &mut Renderer, s: &Session) {
        for (i, id, size) in &self.movers {
            let Some(e) = s.loaded.entities.get(*i) else {
                continue;
            };
            if let Some(t) = s.world.get::<WorldTransform>(*e) {
                let _ = r
                    .scene_mut()
                    .set_transform(*id, t.position, t.rotation, *size);
            }
        }
        self.sync_troy(r, s);
        self.sync_crowd(r, s);
    }

    fn sync_troy(&mut self, r: &mut Renderer, s: &Session) {
        let feet = s.feet();
        let m = s.movement();
        let yaw = m.map_or(0.0, |m| m.facing_yaw);
        let crouched = m.is_some_and(|m| m.crouched);
        // The model faces +z; yaw 0 faces -z.
        let mut rotation = Quat::from_axis_angle(Vec3::UP, yaw + std::f32::consts::PI);
        if let Some(fall) = s.fall.filter(|_| matches!(s.phase, Phase::Falling)) {
            let dir = fall.tilt_dir;
            if dir.length() > 0.1 && fall.tilt_deg.abs() > 0.5 {
                let axis = Vec3::UP.cross(dir).normalize_or_zero();
                rotation = quat_mul(
                    Quat::from_axis_angle(axis, fall.tilt_deg.to_radians()),
                    rotation,
                );
            }
        }
        let hidden = matches!(s.phase, Phase::Landed { .. }) || s.round.is_none();
        if let Some(fig) = self.troy.skinned.as_mut() {
            let state = state_for(s.phase, m);
            let clip = self.troy_clips.clip(state).unwrap_or(PROCEDURAL_STAND_IN);
            fig.anim
                .play(&self.rigs[fig.rig], clip, loops(clip), game_time(s), 0.0);
            let scale = if hidden { Vec3::ZERO } else { Vec3::ONE };
            let pos = feet.offset(Vec3::new(0.0, -fig.feet_y, 0.0));
            pose_figure(r, self.characters.as_ref(), fig, pos, rotation, scale);
            return;
        }
        let (pos, scale) = if self.troy_parts_capsule {
            let h = if crouched { 1.2 } else { 1.8 };
            (
                feet.offset(Vec3::new(0.0, h * 0.5, 0.0)),
                Vec3::new(0.55, h, 0.4),
            )
        } else {
            let squash = if crouched { 0.7 } else { 1.0 };
            (feet, Vec3::new(1.0, squash, 1.0))
        };
        for id in &self.troy.parts {
            let _ = r.scene_mut().set_transform(*id, pos, rotation, scale);
            let _ = r.scene_mut().set_flags(
                *id,
                if hidden {
                    FLAG_HIDDEN
                } else {
                    mer_renderer::FLAG_CAST_SHADOW
                },
            );
        }
    }

    fn sync_crowd(&mut self, r: &mut Renderer, s: &Session) {
        let show = s.round.is_some();
        let night = s.round == Some(Round::NightRun);
        let now = game_time(s);
        for (i, (figure, card)) in self.crowd.iter_mut().enumerate() {
            let person = s.crowd.people.get(i).filter(|_| show);
            let Some(p) = person else {
                for id in figure.parts.iter().chain(std::iter::once(&*card)) {
                    let _ = r.scene_mut().set_flags(*id, FLAG_HIDDEN);
                }
                if let Some(fig) = figure.skinned.as_mut() {
                    let rig = &self.rigs[fig.rig];
                    fig.anim.play(rig, "", false, now, 0.0);
                    pose_figure(
                        r,
                        self.characters.as_ref(),
                        fig,
                        WorldPos::ORIGIN,
                        Quat::IDENTITY,
                        Vec3::ZERO,
                    );
                }
                continue;
            };
            let rot = Quat::from_axis_angle(Vec3::UP, p.facing_yaw + std::f32::consts::PI);
            if let Some(fig) = figure.skinned.as_mut() {
                let clip = self.crowd_clips.clip(p.mood, p.card.is_some(), night, i);
                let rig = &self.rigs[fig.rig];
                fig.anim.play(rig, clip, true, now, i as f32 * 0.37);
                let pos = p.position.offset(Vec3::new(0.0, -fig.feet_y, 0.0));
                pose_figure(r, self.characters.as_ref(), fig, pos, rot, Vec3::ONE);
            } else {
                let hop = if p.mood == Mood::Cheering {
                    ((s.tick as f32 * 0.25 + i as f32).sin().abs()) * 0.12
                } else {
                    0.0
                };
                let pos = p.position.offset(Vec3::new(0.0, hop, 0.0));
                for id in &figure.parts {
                    let (at, scale) = if figure.boxed {
                        (
                            pos.offset(Vec3::new(0.0, 0.85, 0.0)),
                            Vec3::new(0.5, 1.7, 0.35),
                        )
                    } else {
                        (pos, Vec3::ONE)
                    };
                    let _ = r.scene_mut().set_transform(*id, at, rot, scale);
                    let _ = r.scene_mut().set_flags(*id, mer_renderer::FLAG_CAST_SHADOW);
                }
            }
            // A judge holds a card over their head after a landing.
            match p.card {
                Some(_) => {
                    let fwd = rot.rotate(Vec3::new(0.0, 0.0, 1.0));
                    let at = p.position.offset(Vec3::new(0.0, 2.15, 0.0) + fwd * 0.1);
                    let _ =
                        r.scene_mut()
                            .set_transform(*card, at, rot, Vec3::new(0.45, 0.35, 0.03));
                    let _ = r.scene_mut().set_flags(*card, 0);
                }
                None => {
                    let _ = r.scene_mut().set_flags(*card, FLAG_HIDDEN);
                }
            }
        }
    }
}

/// Troy's procedural states (the ladder climb and the hang) hold this clip until they are
/// posed by code: his hands forward on a rail reads as holding the rungs.
const PROCEDURAL_STAND_IN: &str = "Idle_Rail_Loop";

/// Game time for animation, from the session's fixed ticks.
fn game_time(s: &Session) -> f64 {
    s.tick as f64 * f64::from(s.dt)
}

/// Uploads a skinned figure's pose and places each of its parts.
fn pose_figure(
    r: &mut Renderer,
    characters: Option<&Characters>,
    fig: &SkinnedFigure,
    pos: WorldPos,
    rotation: Quat,
    scale: Vec3,
) {
    let Some(characters) = characters else {
        return;
    };
    for id in &fig.chars {
        let _ = characters.set_pose_rows(r.scene_mut(), *id, &fig.anim.rows);
        let _ = characters.set_transform(r.scene_mut(), *id, pos, rotation, scale);
    }
}

/// A flat tint as a standard material.
pub fn tint(color: [f32; 4], roughness: f32) -> PbrMaterialData {
    PbrMaterialData {
        base_color: color,
        metallic: 0.0,
        roughness,
        ..PbrMaterialData::default()
    }
}

fn mat_name(m: Mat) -> String {
    format!("{m:?}")
        .to_ascii_lowercase()
        .replace(['(', ')'], "")
}

fn material(m: Mat, light: &RoundLight) -> PbrMaterialData {
    let (color, roughness, metallic, glow) = look(m);
    // Emission is a share of what reads as white at this round's exposure.
    let white = 1.0 / light.exposure().max(1e-9);
    let glow = if light.night && matches!(m, Mat::Lamp | Mat::Water | Mat::Neon) {
        glow * 1.6
    } else {
        glow
    };
    let mut emissive = [
        color[0] * glow * white,
        color[1] * glow * white,
        color[2] * glow * white,
    ];
    // At night the city below glows a dim sodium orange, so the ground is not a black void.
    if light.night && matches!(m, Mat::Ground | Mat::Asphalt) {
        let city = [1.0, 0.55, 0.22];
        let share = if m == Mat::Ground { 0.012 } else { 0.008 };
        emissive = city.map(|c| c * share * white);
    }
    PbrMaterialData {
        base_color: color,
        emissive,
        roughness,
        metallic,
        ..PbrMaterialData::default()
    }
}

/// A piece's box for drawing: centre, rotation and full size.
fn piece_box(piece: &Piece) -> (Vec3, Quat, Vec3) {
    match &piece.shape {
        Shape::Box { min, max } => {
            let (min, max) = (v3(*min), v3(*max));
            (
                (min + max) * 0.5,
                Quat::from_axis_angle(Vec3::UP, piece.yaw_deg.to_radians()),
                max - min,
            )
        }
        Shape::Capsule { a, b, radius } => {
            let (a, b) = (v3(*a), v3(*b));
            let p = bar(a, b, radius * 2.0);
            (
                p.centre,
                p.rotation,
                p.size + Vec3::new(radius * 2.0, 0.0, 0.0),
            )
        }
        Shape::Beam {
            from,
            to,
            width,
            depth,
        } => {
            let (from, to) = (v3(*from), v3(*to));
            let d = to - from;
            let rot = rotation_to(d);
            let down = rot.rotate(Vec3::UP) * (-0.5 * depth);
            (
                from + d * 0.5 + down,
                rot,
                Vec3::new(d.length(), *depth, *width),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_gaps() {
        let v = Vec3::new;
        let o = Vec3::ZERO;
        // A point and a segment.
        assert!(
            (segment_gap(
                v(0.0, 1.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(-1.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0)
            ) - 1.0)
                .abs()
                < 1e-6
        );
        // Past the segment's end.
        assert!(
            (segment_gap(v(3.0, 0.0, 0.0), v(3.0, 0.0, 0.0), o, v(1.0, 0.0, 0.0)) - 2.0).abs()
                < 1e-6
        );
        // Crossing segments 0.5 apart.
        assert!(
            (segment_gap(
                v(-1.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0),
                v(0.0, -1.0, 0.5),
                v(0.0, 1.0, 0.5)
            ) - 0.5)
                .abs()
                < 1e-6
        );
        // Parallel segments.
        assert!(
            (segment_gap(o, v(1.0, 0.0, 0.0), v(0.5, 0.3, 0.0), v(2.0, 0.3, 0.0)) - 0.3).abs()
                < 1e-6
        );
        // Skew, closest at an end.
        assert!(
            (segment_gap(o, v(1.0, 0.0, 0.0), v(2.0, -1.0, 0.0), v(2.0, 1.0, 0.0)) - 1.0).abs()
                < 1e-6
        );
    }

    #[test]
    fn auto_exposure_stays_near_each_rounds_key() {
        for round in [None].into_iter().chain(Round::ALL.map(Some)) {
            let light = round_light(round);
            let ExposureMode::Auto {
                min_ev100,
                max_ev100,
                ..
            } = light.exposure_settings().mode
            else {
                panic!("{round:?} is not on auto exposure");
            };
            assert!(min_ev100 <= light.ev100 && light.ev100 <= max_ev100);
            assert!(
                max_ev100 - min_ev100 <= 3.0 + 1e-4,
                "{round:?} drifts too far"
            );
        }
        let night = round_light(Some(Round::NightRun));
        let ExposureMode::Auto { min_ev100, .. } = night.exposure_settings().mode else {
            unreachable!()
        };
        // The night is never metered brighter than its key, so it stays dark.
        assert_eq!(min_ev100, night.ev100);
        assert!(night.white_balance_k < 6500.0);
        // Glows are set against the key: white at noon is tens of thousands of nits.
        let noon = round_light(Some(Round::TierTwo));
        assert!(1.0 / noon.exposure() > 30_000.0);
        assert!(1.0 / night.exposure() < 100.0);
        assert!(noon.fog().height_fog.density > round_light(None).fog().height_fog.density);
    }

    /// What the client shows for `nits` of scene light at `ev100` through the round's grade,
    /// as sRGB bytes.
    fn shown(light: &RoundLight, ev100: f32, nits: [f32; 3]) -> [u8; 3] {
        use mer_post::color::{grade_color, srgb_encode, ColorGrade};
        let grade = ColorGrade {
            white_balance_k: light.white_balance_k,
            contrast: GRADE_CONTRAST,
            saturation: GRADE_SATURATION,
            ..ColorGrade::default()
        };
        let k = exposure_from_ev100(ev100, 0.0);
        grade_color(&grade, nits.map(|v| v * k)).map(|v| (srgb_encode(v) * 255.0 + 0.5) as u8)
    }

    fn sun_of(light: &RoundLight) -> mer_env_render::Sun {
        mer_env_render::Sun {
            to_sun: light.sun_dir * -1.0,
            color: light.sun_color,
            illuminance_lux: light.sun_lux,
            ..mer_env_render::Sun::default()
        }
    }

    #[test]
    fn the_midday_sky_reads_as_the_palettes_blue_and_lights_the_scene_plainer() {
        use mer_env_render::{composite, sky_ambient};
        let noon = round_light(Some(Round::TierTwo));
        let sun = sun_of(&noon);
        let away = Vec3::new(-sun.to_sun.x, 0.0, -sun.to_sun.z).normalize_or_zero();
        // A view full of sky meters to the top of the round's range.
        let ev = noon.ev100 + noon.ev_above;
        for elevation in [8.0f32, 20.0, 40.0] {
            let e = elevation.to_radians();
            let dir = away * e.cos() + Vec3::UP * e.sin();
            let sky = composite(&noon.sky(), &sun, &noon.fog(), 157.0, dir, None);
            let got = shown(&noon, ev, sky);
            for (c, want) in [0x8E, 0xC5, 0xF0].into_iter().enumerate() {
                assert!(
                    got[c].abs_diff(want) <= 24,
                    "{elevation} degrees up shows {got:02X?}"
                );
            }
        }
        // The sky that lights the scene is dimmer and plainer than the drawn one, so shade is
        // cool, not blue.
        for round in Round::ALL {
            let light = round_light(Some(round));
            let sky = light.sky();
            let drawn = sky_ambient(
                &AnalyticSky {
                    ambient: None,
                    ..sky
                },
                &sun_of(&light),
            )
            .0;
            let lights = sky_ambient(&sky, &sun_of(&light)).0;
            assert!(luminance(lights) <= luminance(drawn) * 1.001, "{round:?}");
            assert!(lights[2] / lights[0] < drawn[2] / drawn[0], "{round:?}");
            assert!(lights[2] / lights[0] < 2.0, "{round:?}'s shade turns blue");
        }
    }

    #[test]
    fn the_haze_is_light_over_the_drop_and_shows_in_the_distance() {
        use mer_env_render::fog_amount_ray;
        for round in Round::ALL {
            let light = round_light(Some(round));
            let fog = light.fog();
            // From the top of the tier, 160 m up, down to the street at the jump camera's 55
            // degrees: the street, the pool and the slab keep almost all of their light.
            let down = (-55.0f32).to_radians().sin();
            let street = fog_amount_ray(fog.height_fog, 160.0, down, 160.0 / -down);
            assert!(street < 0.06, "{round:?} veils the street by {street}");
            // The sky at the horizon still sits behind a light haze.
            let far = fog_amount_ray(fog.height_fog, 160.0, 0.0, fog.sky_distance_m);
            assert!(
                far > 0.02 && far < 0.2,
                "{round:?} has {far} haze at the horizon"
            );
        }
    }
}
