//! What temporal anti-aliasing makes of a moving shadow's edge: the client's standard world
//! features on a headless GPU device, a walking shoe over a pavement under a low sun.

#![cfg(feature = "world")]

use euc_client::{Camera, Client, ClientDesc};
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{InstanceDesc, InstanceId, MaterialId, MeshData};

const SIZE: u32 = 256;

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(v.x.into(), v.y.into(), v.z.into()))
}

fn material(client: &mut Client, name: &str, colour: [f32; 3]) -> MaterialId {
    let world = client.features.world().unwrap().clone();
    let mut runtime = world.materials.lock().unwrap();
    let data = PbrMaterialData {
        name: name.into(),
        base_color: [colour[0], colour[1], colour[2], 1.0],
        metallic: 0.0,
        roughness: 0.9,
        ..PbrMaterialData::default()
    };
    runtime
        .add_instance(client.renderer.scene_mut(), data.to_instance().unwrap())
        .unwrap()
}

/// The slices of a shoe; a foot's part of this number is its leg.
const SLICES: usize = 28;
/// Metres a second.
const SPEED: f32 = 1.4;

/// Two red feet walking over a grey pavement, seen from behind by a camera that follows.
struct Walk {
    client: Client,
    /// Each part's instance, foot and number.
    parts: Vec<(InstanceId, usize, usize)>,
}

impl Walk {
    fn new(elevation: f32, azimuth: f32) -> Self {
        let mut desc = ClientDesc::new("Shadows", "shadows");
        desc.width = SIZE;
        desc.height = SIZE;
        let mut client = Client::headless_for_test(desc).unwrap();
        let ground = material(&mut client, "ground", [0.4; 3]);
        let shoe = material(&mut client, "shoe", [0.5, 0.02, 0.02]);
        let device = client.renderer.device().clone();
        let meshes = client.renderer.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let cube = meshes.single(mesh).unwrap();
        let scene = client.renderer.scene_mut();
        let mut spawn = |material, centre, scale| {
            let mut desc = InstanceDesc::new(cube, at(centre));
            desc.scale = scale;
            desc.material = material;
            scene.spawn(desc).unwrap()
        };
        spawn(
            ground,
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(200.0, 1.0, 200.0),
        );
        let mut parts = Vec::new();
        for foot in 0..2 {
            for i in 0..=SLICES {
                parts.push((spawn(shoe, Vec3::ZERO, Vec3::ONE), foot, i));
            }
        }
        let (e, az) = (elevation.to_radians(), azimuth.to_radians());
        let travel = Vec3::new(az.sin() * e.cos(), -e.sin(), -az.cos() * e.cos());
        client
            .features
            .world()
            .unwrap()
            .lighting
            .set_light(1, LightDesc::directional(travel, 60_000.0));
        Self { client, parts }
    }

    /// Poses the feet at `t` seconds and draws a frame.
    fn step(&mut self, t: f32) -> Vec<u8> {
        let body = -SPEED * t;
        let scene = self.client.renderer.scene_mut();
        for &(id, foot, i) in &self.parts {
            // A foot stands for half a second, then swings for half.
            let cycle = (t + 0.5 * foot as f32).fract();
            let (z, lift) = match cycle {
                c if c < 0.5 => (body - 0.35 + SPEED * c, 0.18 * (c / 0.5 - 0.5).max(0.0)),
                c => {
                    let s = (c - 0.5) / 0.5;
                    (
                        body + 0.35 - 0.7 * s,
                        0.09 * (1.0 - s) + 0.1 * (s * std::f32::consts::PI).sin(),
                    )
                }
            };
            let x = if foot == 0 { 0.1 } else { -0.1 };
            let (centre, size) = if i < SLICES {
                let a = i as f32 / (SLICES - 1) as f32;
                let up = lift * (0.2 + a);
                (
                    Vec3::new(x, 0.032 + up, z + 0.28 * a - 0.14),
                    Vec3::new(0.09 - 0.04 * (2.0 * a - 1.0).powi(4), 0.06, 0.012),
                )
            } else {
                (
                    Vec3::new(x, 0.5 + lift, z + 0.09),
                    Vec3::new(0.1, 0.84, 0.1),
                )
            };
            scene
                .set_transform(id, at(centre), Quat::IDENTITY, size)
                .unwrap();
        }
        let camera = Camera::looking_at(
            at(Vec3::new(0.4, 1.5, 2.8 + body)),
            at(Vec3::new(0.0, 0.1, body)),
            0.4,
        );
        self.client.time += 1.0 / 60.0;
        self.client.render(&camera, None).unwrap();
        self.client.capture().unwrap().2
    }
}

/// Less than this many sRGB codes is a gradient's rounding or dither, not a dot.
const UNSEEN: f32 = 6.0;

/// The lone light and dark pixels of the pavement, in sRGB codes: how far each stands out, past
/// [`UNSEEN`], from all but one of its four neighbours, where none of the five shows a foot.
fn speckle(rgba: &[u8]) -> f32 {
    let w = SIZE as usize;
    let pixel = |i: usize| [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2]].map(f32::from);
    let mut sum = 0.0;
    for y in 1..w - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let five = [i, i - 1, i + 1, i - w, i + w].map(pixel);
            if five.iter().any(|p| p[0] > 1.3 * p[1]) {
                continue;
            }
            let mut d = [1, 2, 3, 4].map(|n| five[n][1] - five[0][1]);
            d.sort_by(f32::total_cmp);
            sum += (d[1].max(-d[2]) - UNSEEN).max(0.0);
        }
    }
    sum
}

/// POST-38: TAA's thin-feature lock keeps what stands out in the surface, not in the light on it. A
/// moving shadow's ragged edge used to set it, and left a trail of dots on the pavement.
#[test]
fn a_moving_shadow_leaves_no_trail_of_dots() {
    // Measured on lavapipe: 158 and 157 at full scale and 309 and 334 at 0.67; 462, 369, 692 and
    // 674 with a lock on any ridge. With no lock at full scale: 158 and 160. The bounds are about 30% above the measurements.
    for (elevation, azimuth) in [(12.0, 40.0), (10.0, -120.0)] {
        for (scale, bound) in [(1.0, 210.0), (0.67, 430.0)] {
            let mut walk = Walk::new(elevation, azimuth);
            let post = walk.client.features.world().unwrap().post.clone();
            let mut stack = post.stack();
            stack.bloom.enabled = false;
            stack.exposure.mode = euc_post::ExposureMode::Manual { ev100: 12.0 };
            post.set_stack(stack);
            post.force_render_scale(Some(scale));
            walk.client.features.wait_for_materials();
            let mut dots = 0.0;
            for frame in 0..36 {
                let image = walk.step(frame as f32 / 60.0 + 0.2);
                if frame >= 20 && frame % 5 == 0 {
                    dots += speckle(&image) / 4.0;
                }
            }
            eprintln!("sun {elevation}° up at {azimuth}°, scale {scale}: {dots:.0}");
            assert!(dots <= bound, "{elevation} {azimuth} {scale}: {dots}");
        }
    }
}
