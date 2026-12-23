//! The cloth scenes PHYS-12a's gallery, bench and allocation test share. Motion is plain
//! arithmetic (no sines), so a scene is the same bits on every platform.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    ClothAttachment, ClothCollider, ClothDesc, ClothMesh, ClothQuality, ClothShape, ClothSim,
};

pub const DT: f32 = 1.0 / 60.0;

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Holds the whole top row of a sheet of `columns`.
pub fn top_row(columns: u32) -> Vec<ClothAttachment> {
    (0..columns).map(ClothAttachment::at_rest).collect()
}

/// A wave of period 1 between -1 and 1, smooth enough for a stride: parabolas, not a sine.
pub fn wave(t: f32) -> f32 {
    let t = (t - t.floor()) * 2.0;
    if t < 1.0 {
        4.0 * t * (1.0 - t)
    } else {
        -4.0 * (t - 1.0) * (2.0 - t)
    }
}

/// A 600-particle cape (20 × 30) on the shoulders of a character facing -z.
pub fn cape() -> ClothDesc {
    // Off the back by more than the torso's radius and the cloth's thickness.
    let mut mesh = ClothMesh::sheet(0.7, 1.1, 20, 30);
    for p in &mut mesh.positions {
        p.x *= 1.0 - 0.35 * p.y;
        p.z = 0.22 - 0.12 * p.y;
    }
    ClothDesc::new(mesh, top_row(20))
}

/// A walking character's proxies about `at` (the shoulders, 1.45 m up), `t` seconds into its
/// walk at `velocity`: torso, hips, head, two arms and two legs.
pub fn walker(at: WorldPos, velocity: Vec3, t: f32) -> [ClothCollider; 7] {
    let swing = wave(t * 1.8);
    let limb = |x: f32, y: f32, z: f32, half: f32, radius: f32, tilt: f32| ClothCollider {
        shape: ClothShape::Capsule {
            half_height: half,
            radius,
        },
        position: at.offset(v(x, y, z)),
        rotation: Quat {
            x: tilt,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        }
        .normalize_or_identity(),
        velocity,
    };
    [
        limb(0.0, -0.25, 0.0, 0.2, 0.17, 0.0),
        limb(0.0, -0.5, 0.0, 0.05, 0.18, 0.0),
        ClothCollider {
            velocity,
            ..ClothCollider::new(
                ClothShape::Sphere { radius: 0.12 },
                at.offset(v(0.0, 0.25, 0.0)),
            )
        },
        limb(-0.25, -0.3, 0.12 * swing, 0.25, 0.06, 0.15 * swing),
        limb(0.25, -0.3, -0.12 * swing, 0.25, 0.06, -0.15 * swing),
        limb(-0.1, -1.0, -0.25 * swing, 0.38, 0.08, -0.3 * swing),
        limb(0.1, -1.0, 0.25 * swing, 0.38, 0.08, 0.3 * swing),
    ]
}

/// One gallery scene: `drive` moves the frame, the wind and the colliders of each tick.
pub struct Scene {
    pub name: &'static str,
    pub mesh: ClothMesh,
    pub sim: ClothSim,
    pub ticks: u32,
    pub drive: fn(&mut ClothSim, u32) -> (Vec3, Vec<ClothCollider>),
}

impl Scene {
    pub fn tick(&mut self, tick: u32) {
        let (wind, colliders) = (self.drive)(&mut self.sim, tick);
        self.sim.step(DT, wind, &colliders).unwrap();
    }
}

fn scene(
    name: &'static str,
    desc: ClothDesc,
    ticks: u32,
    drive: fn(&mut ClothSim, u32) -> (Vec3, Vec<ClothCollider>),
) -> Scene {
    Scene {
        name,
        sim: ClothSim::new(&desc).unwrap(),
        mesh: desc.mesh,
        ticks,
        drive,
    }
}

fn flat(size: f32, n: u32, y: f64) -> ClothDesc {
    let mut mesh = ClothMesh::sheet(size, size, n, n);
    for p in &mut mesh.positions {
        *p = v(p.x, 0.0, -p.y - 0.5 * size);
    }
    ClothDesc {
        position: wp(0.0, y, 0.0),
        self_collision: true,
        ..ClothDesc::new(mesh, Vec::new())
    }
}

/// The gallery's last scene, with and without keeping out of itself.
pub fn sheet_on_box(self_collision: bool) -> Scene {
    let desc = ClothDesc {
        self_collision,
        ..flat(1.6, 28, 1.2)
    };
    scene("sheet_on_box", desc, 180, |_, _| {
        (
            Vec3::ZERO,
            vec![
                ClothCollider::new(ClothShape::cuboid(v(0.45, 0.3, 0.3)), wp(0.0, 0.6, 0.0)),
                ClothCollider::new(ClothShape::ground(), wp(0.0, 0.0, 0.0)),
            ],
        )
    })
}

/// The gallery, in a fixed order.
pub fn gallery() -> Vec<Scene> {
    vec![
        scene(
            "curtain",
            ClothDesc {
                self_collision: true,
                ..ClothDesc::new(
                    ClothMesh::sheet(1.5, 1.5, 25, 25),
                    (0..25).step_by(4).map(ClothAttachment::at_rest).collect(),
                )
            },
            240,
            draw_curtain,
        ),
        scene(
            "flag_8mps",
            {
                // The pole is on the left, the wind blows along the flag.
                let mesh = ClothMesh::sheet(1.8, 1.2, 28, 19);
                let pole = (0..19).map(|r| ClothAttachment::at_rest(r * 28)).collect();
                ClothDesc {
                    density: 0.15,
                    ..ClothDesc::new(mesh, pole)
                }
            },
            240,
            |_, t| (v(8.0, 0.0, 1.5 * wave(t as f32 * DT * 0.7)), Vec::new()),
        ),
        scene(
            "cape_walk",
            ClothDesc {
                position: wp(0.0, 1.45, 0.0),
                ..cape()
            },
            180,
            |sim, t| go(sim, t, 1.6),
        ),
        scene(
            "cape_run",
            ClothDesc {
                position: wp(0.0, 1.45, 0.0),
                ..cape()
            },
            180,
            |sim, t| go(sim, t, 6.0),
        ),
        scene("sheet_on_sphere", flat(1.6, 28, 1.2), 180, |_, _| {
            (
                Vec3::ZERO,
                vec![
                    ClothCollider::new(ClothShape::Sphere { radius: 0.4 }, wp(0.0, 0.6, 0.0)),
                    ClothCollider::new(ClothShape::ground(), wp(0.0, 0.0, 0.0)),
                ],
            )
        }),
        sheet_on_box(true),
    ]
}

/// Draws the curtain's seven hooks together over a second, every other one to the front, so it
/// hangs in pleats.
fn draw_curtain(sim: &mut ClothSim, t: u32) -> (Vec3, Vec<ClothCollider>) {
    let drawn = ((t + 1) as f32 * DT).min(1.0);
    for i in 0..7u32 {
        let side = if i % 2 == 0 { 0.06 } else { -0.06 };
        let x = (i as f32 / 6.0 - 0.5) * (1.5 - 0.4 * drawn);
        sim.set_attachment(i as usize, v(x, 0.0, side * drawn))
            .unwrap();
    }
    (Vec3::ZERO, Vec::new())
}

/// Moves a caped walker's frame and gives its proxies for tick `t` at `speed` along -z.
pub fn go(sim: &mut ClothSim, t: u32, speed: f32) -> (Vec3, Vec<ClothCollider>) {
    let seconds = (t + 1) as f32 * DT;
    // Up to speed over half a second.
    let (ramp, travelled) = if seconds < 0.5 {
        (seconds * 2.0, seconds * seconds)
    } else {
        (1.0, seconds - 0.25)
    };
    let at = wp(0.0, 1.45, f64::from(-speed * travelled));
    sim.set_frame(at, Quat::IDENTITY).unwrap();
    let colliders = walker(at, v(0.0, 0.0, -speed * ramp), seconds).to_vec();
    (v(0.5, 0.0, 0.0), colliders)
}

/// `bench_cloth_40`'s forty capes on walkers, at Medium.
pub fn forty() -> Vec<(ClothSim, WorldPos)> {
    (0..40)
        .map(|i| {
            let at = wp(f64::from(i % 8) * 2.0, 1.45, f64::from(i / 8) * 2.0);
            let mut sim = ClothSim::new(&ClothDesc {
                position: at,
                ..cape()
            })
            .unwrap();
            sim.set_quality(ClothQuality::Medium);
            (sim, at)
        })
        .collect()
}

/// Steps one of [`forty`]: character `i` walks on at 1.6 m/s.
pub fn step_one(sim: &mut ClothSim, start: WorldPos, i: usize, tick: u32) {
    let velocity = v(0.0, 0.0, -1.6);
    let t = tick as f32 * DT + i as f32 * 0.07;
    let at = start.offset(velocity * (tick as f32 * DT));
    sim.set_frame(at, Quat::IDENTITY).unwrap();
    sim.step(DT, v(3.0, 0.0, 1.0), &walker(at, velocity, t))
        .unwrap();
}
