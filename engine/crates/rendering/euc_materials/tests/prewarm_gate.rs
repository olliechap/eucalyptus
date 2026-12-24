//! The prewarm gate on a 3D slice (MAT-06). A level's materials (opaque, two-sided, masked,
//! translucent, a material with static switches, a decal and a particle material on a stage)
//! are cooked with no GPU, as a build machine writes a package's payload. A fresh device warms
//! the payload, then a headless recording plays: the level loads, props spawn while the camera
//! walks through it, a decal lands, particles draw, a prop is removed and spawned again. The
//! gate counts every fallback draw and every compile after the warm-up.

mod common;

use std::path::PathBuf;

use common::rig::{at, down, settings, test_quads, view, Scene};
use euc_materials::{
    standard_decal_material, standard_material, standard_particle_material, DecalDesc, Material,
    MaterialDomain, MaterialGraph, MaterialInstance, NodeOp, PrewarmGate, PsoCook, PsoManifest,
    PsoPrewarmer, StaticSwitchDecl, STANDARD_DECAL, STANDARD_MASKED, STANDARD_OPAQUE,
    STANDARD_PARTICLE, STANDARD_TRANSLUCENT,
};
use euc_math::Vec3;
use euc_renderer::MaterialId;

/// A Surface material whose base colour takes the `worn` switch and whose roughness takes
/// `wet`: four permutations.
fn switched_surface() -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.static_switches = ["worn", "wet"]
        .map(|name| StaticSwitchDecl {
            name: name.into(),
            default: false,
        })
        .to_vec();
    for (switch, on, off, pin) in [
        (
            "worn",
            vec![0.5, 0.4, 0.3],
            vec![0.8, 0.8, 0.8],
            "base_color",
        ),
        ("wet", vec![0.1], vec![0.7], "roughness"),
    ] {
        let on = g.add(NodeOp::Constant { value: on });
        let off = g.add(NodeOp::Constant { value: off });
        let s = g.add(NodeOp::StaticSwitch {
            name: switch.into(),
        });
        g.connect(on, "out", s, "on");
        g.connect(off, "out", s, "off");
        g.connect_output(s, "out", pin);
    }
    Material::new("slice.switched", g)
}

/// The level's materials.
fn materials() -> Vec<Material> {
    vec![
        standard_material(MaterialDomain::Surface),
        standard_material(MaterialDomain::Masked),
        standard_material(MaterialDomain::Translucent),
        switched_surface(),
        standard_decal_material(),
        standard_particle_material(),
    ]
}

/// The payload the level's package carries, cooked with no device.
fn cook(dir: &std::path::Path) -> PsoManifest {
    let mut cook = PsoCook::new(settings());
    for material in materials() {
        cook.add_material(material).unwrap();
    }
    // The level draws some props two-sided.
    cook.add_cull(STANDARD_OPAQUE, true).unwrap();
    cook.add_cull(STANDARD_TRANSLUCENT, true).unwrap();
    cook.add_particle_stage(test_quads()).unwrap();
    cook.cook(dir).unwrap()
}

/// What happens on one frame of the recording.
#[derive(Clone, Debug)]
enum Event {
    /// A prop: an instance of `parent` with its switches and cull, on a box at `x`.
    Spawn {
        name: &'static str,
        parent: &'static str,
        switches: &'static [(&'static str, bool)],
        two_sided: bool,
        x: f32,
    },
    Remove(&'static str),
    /// A decal of `standard.decal` on the floor at `x`.
    Decal {
        x: f32,
    },
    /// From now on, particles of `standard.particle` draw every frame.
    Particles,
}

const FRAMES: u32 = 96;

/// The recording: what happens on which frame. The camera walks along the level every frame.
fn recording() -> Vec<(u32, Event)> {
    use Event::*;
    let prop = |name, parent, x| Spawn {
        name,
        parent,
        switches: &[],
        two_sided: false,
        x,
    };
    vec![
        (0, prop("floor", STANDARD_OPAQUE, 0.0)),
        (4, prop("crate", STANDARD_OPAQUE, -2.0)),
        (
            8,
            Spawn {
                name: "banner",
                parent: STANDARD_OPAQUE,
                switches: &[],
                two_sided: true,
                x: -1.0,
            },
        ),
        (12, prop("fence", STANDARD_MASKED, 0.0)),
        (16, prop("window", STANDARD_TRANSLUCENT, 1.0)),
        (
            20,
            Spawn {
                name: "glass_sheet",
                parent: STANDARD_TRANSLUCENT,
                switches: &[],
                two_sided: true,
                x: 1.5,
            },
        ),
        (24, prop("wall", "slice.switched", 2.0)),
        (
            28,
            Spawn {
                name: "worn_wall",
                parent: "slice.switched",
                switches: &[("worn", true)],
                two_sided: false,
                x: 2.5,
            },
        ),
        (
            32,
            Spawn {
                name: "wet_worn_wall",
                parent: "slice.switched",
                switches: &[("worn", true), ("wet", true)],
                two_sided: false,
                x: 3.0,
            },
        ),
        (
            36,
            Spawn {
                name: "wet_wall",
                parent: "slice.switched",
                switches: &[("wet", true)],
                two_sided: false,
                x: 3.5,
            },
        ),
        (40, Decal { x: 0.5 }),
        (44, Particles),
        (60, Remove("crate")),
        (64, prop("crate_again", STANDARD_OPAQUE, -2.0)),
        (72, Decal { x: -0.5 }),
    ]
}

/// The level's runtime state as the recording plays.
struct Player {
    s: Scene,
    decal: Option<MaterialId>,
    particles: Option<MaterialId>,
    stage: euc_materials::ParticleStageId,
    props: Vec<(&'static str, euc_renderer::InstanceId)>,
}

impl Player {
    /// Loads the level: its materials and the particle stage.
    fn load(s: Scene) -> Self {
        let stage = {
            let mut rt = s.runtime.lock().unwrap();
            for material in materials() {
                rt.add_material(material).unwrap();
            }
            rt.add_particle_stage(test_quads()).unwrap()
        };
        Self {
            s,
            decal: None,
            particles: None,
            stage,
            props: Vec::new(),
        }
    }

    fn apply(&mut self, event: &Event) {
        match event {
            Event::Spawn {
                name,
                parent,
                switches,
                two_sided,
                x,
            } => {
                let instance = MaterialInstance {
                    static_switches: switches.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
                    two_sided: Some(*two_sided),
                    ..MaterialInstance::new(*name, *parent)
                };
                let id = {
                    let mut rt = self.s.runtime.lock().unwrap();
                    rt.add_instance(self.s.r.scene_mut(), instance).unwrap()
                };
                let (centre, scale) = if *name == "floor" {
                    (Vec3::new(0.0, -0.6, 0.0), Vec3::new(8.0, 0.2, 4.0))
                } else {
                    (Vec3::new(*x, 0.0, 0.0), Vec3::new(0.4, 0.4, 0.4))
                };
                let box_id = self.s.spawn_box(centre, scale, id);
                self.props.push((name, box_id));
            }
            Event::Remove(name) => {
                let index = self.props.iter().position(|(n, _)| n == name).unwrap();
                let (_, box_id) = self.props.remove(index);
                self.s.r.scene_mut().despawn(box_id);
                let mut rt = self.s.runtime.lock().unwrap();
                rt.remove_instance(self.s.r.scene_mut(), name).unwrap();
            }
            Event::Decal { x } => {
                let id = match self.decal {
                    Some(id) => id,
                    None => {
                        let mut rt = self.s.runtime.lock().unwrap();
                        let id = rt
                            .add_instance(
                                self.s.r.scene_mut(),
                                MaterialInstance::new("scorch", STANDARD_DECAL),
                            )
                            .unwrap();
                        self.decal = Some(id);
                        id
                    }
                };
                let decals = self.s.runtime.lock().unwrap().decals();
                decals
                    .add(DecalDesc::new(id, at(f64::from(*x), -0.5, 0.0), down()))
                    .unwrap();
            }
            Event::Particles => {
                let mut rt = self.s.runtime.lock().unwrap();
                let id = rt
                    .add_instance(
                        self.s.r.scene_mut(),
                        MaterialInstance::new("sparks", STANDARD_PARTICLE),
                    )
                    .unwrap();
                self.particles = Some(id);
            }
        }
    }

    /// Plays the recording and counts it with the gate, started after loading.
    fn play(mut self) -> PrewarmGate {
        let mut gate = PrewarmGate::start(&self.s.runtime.lock().unwrap().counters());
        let events = recording();
        for frame in 0..FRAMES {
            for (_, event) in events.iter().filter(|(f, _)| *f == frame) {
                self.apply(event);
            }
            // The camera walks along the level, looking at it.
            let x = -3.0 + 6.0 * f64::from(frame) / f64::from(FRAMES);
            self.s.render(&view(at(x, 1.0, 4.0), at(x, 0.0, 0.0)));
            let mut rt = self.s.runtime.lock().unwrap();
            // As a particle feature does each frame, after the material runtime's frame began.
            if let Some(id) = self.particles {
                assert!(rt.particle_draw(id, self.stage, true).is_some());
            }
            gate.frame(&rt.counters());
        }
        gate
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_materials_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn no_fallback_frames_after_warmup() {
    let dir = temp("prewarm_gate");
    let manifest = cook(&dir);
    let Some(s) = Scene::new(settings(), false, |_| Vec::new()) else {
        return;
    };
    // The install-time warm-up on the player's device.
    let prewarmer = PsoPrewarmer::from_payload(s.r.device(), &dir).unwrap();
    let (ready, errors) = prewarmer.prewarm_all(&manifest);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(ready, manifest.records.len());

    let gate = Player::load(s).play();
    assert_eq!(gate.frames, FRAMES);
    assert!(gate.passed(), "{gate:?}");
    // Every prop, from the frame it spawned, and both decals from theirs.
    assert!(gate.drawn > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_gate_sees_a_level_that_was_not_warmed() {
    let Some(s) = Scene::new(settings(), false, |_| Vec::new()) else {
        return;
    };
    // No warm-up: every pipeline the level draws compiles while it plays.
    let gate = Player::load(s).play();
    assert!(!gate.passed());
    assert!(gate.compiles > 0, "{gate:?}");
    assert!(gate.first_failure.is_some());
}

#[test]
fn a_payload_missing_a_material_fails_the_gate() {
    let dir = temp("prewarm_gate_missing");
    // The payload was cooked before the switched material was added to the level.
    let mut cook = PsoCook::new(settings());
    for material in materials()
        .into_iter()
        .filter(|m| m.name != "slice.switched")
    {
        cook.add_material(material).unwrap();
    }
    cook.add_cull(STANDARD_OPAQUE, true).unwrap();
    cook.add_cull(STANDARD_TRANSLUCENT, true).unwrap();
    cook.add_particle_stage(test_quads()).unwrap();
    let manifest = cook.cook(&dir).unwrap();
    let Some(s) = Scene::new(settings(), false, |_| Vec::new()) else {
        return;
    };
    let prewarmer = PsoPrewarmer::from_payload(s.r.device(), &dir).unwrap();
    assert!(prewarmer.prewarm_all(&manifest).1.is_empty());
    let gate = Player::load(s).play();
    assert!(!gate.passed());
    // Four permutations of the switched material, each in four draw bins.
    assert_eq!(gate.compiles, 16, "{gate:?}");
    // The first switched prop spawns on frame 24.
    assert_eq!(gate.first_failure, Some(24), "{gate:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
