//! GPU tests of weather particles (VFX-12) on whatever adapter is present (lavapipe here):
//! the `Wind` and `WrapVolume` modules against their CPU references, the wind volume, the
//! spawn scale, and the weather controller on the example effects. Each test returns early
//! when there is no adapter.

mod common;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{FrameInput, Renderer, View, ViewId};
use euc_rhi::{Device, Format, TextureDesc, TextureDimension, TextureRegion, TextureUsage};
use euc_vfx::{
    terminal_velocity, wind_response, wrap_volume, ParticleSample, SpawnVfx, Vfx, VfxGraph,
    VfxInstanceId, VfxSeed, VfxSystem, VfxSystemId, VfxWind, WeatherDrive, WeatherEffects,
    WeatherLayer, WeatherVfx, WindVolumeRef, EXAMPLE_RAIN_EFFECT, EXAMPLE_SNOW_EFFECT,
};

const SIZE: u32 = 64;
const DT: f32 = 1.0 / 60.0;
const GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn setup() -> Option<(Renderer, Vfx, Device)> {
    let (mut r, runtime, feature) = common::renderer()?;
    let vfx = common::add_vfx(&mut r, &runtime, feature);
    let device = r.device().clone();
    Some((r, vfx, device))
}

/// A camera four metres south of `target`, looking at it.
fn camera(target: WorldPos) -> View {
    let eye = target.offset(Vec3::new(0.0, 0.0, 4.0));
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(target)
}

fn frame(r: &mut Renderer, view: &View, step: u32) {
    r.render(&FrameInput {
        views: std::slice::from_ref(view),
        time: step as f32 / 60.0,
    })
    .expect("frame");
}

fn load(vfx: &Vfx, modules: &str, max_particles: u32) -> VfxSystemId {
    let text = format!(
        "(version: 1, name: \"probe\", category: Weather, bounds_m: 30.0, emitters: [(name: \
         \"e\", max_particles: {max_particles}, modules: [{modules}])])"
    );
    vfx.load(&VfxSystem::from_ron(&text).expect("asset"))
        .expect("load")
}

fn by_serial(vfx: &Vfx, device: &Device, id: VfxInstanceId) -> Vec<ParticleSample> {
    let mut particles = vfx.read_particles(device, id).expect("particles");
    particles.sort_by_key(|p| p.serial);
    particles
}

#[test]
fn particles_in_wind_follow_the_cpu_response_and_settle_at_terminal_velocity() {
    for fused in [false, true] {
        let Some((mut r, vfx, device)) = setup() else {
            return;
        };
        vfx.set_fused_kernels(fused);
        let wind = Vec3::new(3.0, 0.0, -1.0);
        vfx.set_wind(VfxWind::uniform(wind)).unwrap();
        let system = load(
            &vfx,
            "SpawnBurst(at_s: 0.0, count: 200), Lifetime(min_s: 60.0, max_s: 60.0), \
             ShapeBox(half_extents_m: (1.0, 1.0, 1.0)), \
             Gravity(acceleration: (0.0, -9.81, 0.0)), Wind(response_per_s: 1.2)",
            1024,
        );
        let id = vfx
            .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(5)))
            .unwrap();
        let view = camera(WorldPos::ORIGIN);
        // The burst spawns in step 1 and first moves in step 2.
        frame(&mut r, &view, 1);
        let start = by_serial(&vfx, &device, id);
        assert_eq!(start.len(), 200);
        assert!(start.iter().all(|p| p.velocity == Vec3::ZERO));

        let mut velocity = Vec3::ZERO;
        let mut moved = Vec3::ZERO;
        let mut step = 1;
        for until in [2, 31, 240] {
            while step < until {
                step += 1;
                frame(&mut r, &view, step);
                velocity = wind_response(velocity + GRAVITY * DT, wind, 1.2, DT);
                moved += velocity * DT;
            }
            let now = by_serial(&vfx, &device, id);
            assert_eq!(now.len(), 200);
            for (a, b) in start.iter().zip(&now) {
                assert_eq!(a.serial, b.serial);
                let dv = (b.velocity - velocity).length();
                let dx = (b.position - a.position - moved).length();
                assert!(
                    dv < 2e-4 * until as f32 && dx < 2e-4 * until as f32,
                    "step {until}, fused {fused}: velocity off by {dv}, position by {dx}"
                );
            }
        }
        // Four seconds in, the particles drift with the wind and fall at the terminal speed.
        let terminal = terminal_velocity(GRAVITY, wind, 1.2);
        assert!(
            (velocity - terminal).length() < 0.1,
            "{velocity:?} {terminal:?}"
        );
        let stats = vfx.kernel_stats();
        assert_eq!(stats.fused_groups > 0, fused, "{stats:?}");
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        assert!(device.take_validation_errors().is_empty());
    }
}

/// A 4 × 2 × 4 wind volume over 40 × 20 × 40 m: +5 m/s along x in its western half, -5 in its
/// eastern.
fn split_wind(device: &Device, min_corner: WorldPos) -> WindVolumeRef {
    let size = [4u32, 2, 4];
    let mut desc = TextureDesc::d2(
        "test.wind",
        size[0],
        size[1],
        Format::Rgba32Float,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    desc.dimension = TextureDimension::D3;
    desc.extent[2] = size[2];
    let texture = device.create_texture(&desc).expect("texture");
    let mut bytes = Vec::new();
    for _z in 0..size[2] {
        for _y in 0..size[1] {
            for x in 0..size[0] {
                let wind = if x < 2 { 5.0f32 } else { -5.0 };
                for v in [wind, 0.0, 0.0, 0.0] {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    let mut region = TextureRegion::full(size[0], size[1]);
    region.extent[2] = size[2];
    device
        .write_texture(texture, &region, &bytes, None)
        .expect("upload");
    WindVolumeRef {
        texture,
        min_corner,
        extent_m: Vec3::new(40.0, 20.0, 40.0),
    }
}

#[test]
fn a_wind_volume_blows_each_place_its_own_way() {
    let Some((mut r, vfx, device)) = setup() else {
        return;
    };
    // Far from the world's origin, so the volume's corner has to follow the render origin.
    let centre = at(5_000.0, 30.0, -2_000.0);
    let corner = centre.offset(Vec3::new(-20.0, -10.0, -20.0));
    vfx.set_wind(VfxWind {
        // The volume is read in place of this.
        velocity_m_s: Vec3::new(0.0, 50.0, 0.0),
        volume: Some(split_wind(&device, corner)),
    })
    .unwrap();
    // A very quick response: after a step a particle moves with the wind where it is.
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 20), Lifetime(min_s: 10.0, max_s: 10.0), \
         ShapeSphere(radius_m: 0.05), Wind(response_per_s: 600.0)",
        1024,
    );
    // Texel centres are at x = -15, -5, 5, 15 from the centre.
    let places = [
        (-15.0, 5.0),
        (-19.5, 5.0),
        (-5.0, 5.0),
        (-2.0, 2.0),
        (0.0, 0.0),
        (3.0, -3.0),
        (15.0, -5.0),
        (40.0, -5.0),
    ];
    let ids: Vec<VfxInstanceId> = places
        .iter()
        .map(|(x, _)| {
            let spawn = SpawnVfx::new(system, centre.offset(Vec3::new(*x, 0.0, 0.0)), VfxSeed(9));
            vfx.spawn(spawn).unwrap()
        })
        .collect();
    let view = camera(centre);
    frame(&mut r, &view, 1);
    frame(&mut r, &view, 2);
    for ((x, want), id) in places.iter().zip(&ids) {
        let particles = vfx.read_particles(&device, *id).unwrap();
        assert_eq!(particles.len(), 20);
        for p in &particles {
            // The particles sit within 5 cm of the place: a 5 cm step across the blend
            // between two texels changes the wind by 0.05 m/s.
            assert!(
                (p.velocity.x - want).abs() < 0.08 && p.velocity.y.abs() < 1e-3,
                "at {x}: {:?}, want {want}",
                p.velocity
            );
        }
    }
    // Without the volume the one velocity is the wind.
    vfx.set_wind(VfxWind::uniform(Vec3::new(0.0, 2.0, 0.0)))
        .unwrap();
    frame(&mut r, &view, 3);
    let particles = vfx.read_particles(&device, ids[0]).unwrap();
    assert!(particles.iter().all(|p| (p.velocity.y - 2.0).abs() < 1e-3));
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn a_wrapped_effect_keeps_its_particles_in_its_box_while_it_moves() {
    for fused in [false, true] {
        let Some((mut r, vfx, device)) = setup() else {
            return;
        };
        vfx.set_fused_kernels(fused);
        vfx.set_wind(VfxWind::uniform(Vec3::new(6.0, 0.0, 2.0)))
            .unwrap();
        let half = Vec3::new(6.0, 4.0, 6.0);
        let system = load(
            &vfx,
            "SpawnBurst(at_s: 0.0, count: 500), Lifetime(min_s: 60.0, max_s: 60.0), \
             ShapeBox(half_extents_m: (6.0, 4.0, 6.0)), \
             Gravity(acceleration: (0.0, -9.81, 0.0)), Wind(response_per_s: 1.2), \
             WrapVolume(half_extents_m: (6.0, 4.0, 6.0))",
            1024,
        );
        let mut centre = at(0.0, 10.0, 0.0);
        let id = vfx
            .spawn(SpawnVfx::new(system, centre, VfxSeed(3)))
            .unwrap();
        frame(&mut r, &camera(centre), 1);
        let mut last = by_serial(&vfx, &device, id);
        assert_eq!(last.len(), 500);
        // The box, and the camera with it, moves two metres a step: 120 m/s, 200 m in all.
        for step in 2..=101 {
            centre = centre.offset(Vec3::new(2.0, 0.0, 0.0));
            vfx.set_transform(id, centre, Quat::IDENTITY);
            let view = camera(centre);
            frame(&mut r, &view, step);
            if step % 20 != 1 && step != 2 {
                continue;
            }
            // Positions come back relative to the render origin.
            let local = centre.relative_to(r.scene().origin());
            let now = by_serial(&vfx, &device, id);
            assert_eq!(now.len(), 500, "step {step}: none lost");
            let (mut low, mut high) = (0, 0);
            for p in &now {
                let d = p.position - local;
                assert!(
                    d.x.abs() <= half.x + 1e-3
                        && d.y.abs() <= half.y + 1e-3
                        && d.z.abs() <= half.z + 1e-3,
                    "step {step}, fused {fused}: {d:?} is outside the box"
                );
                low += u32::from(d.y < 0.0);
                high += u32::from(d.y >= 0.0);
            }
            // Still spread through the box, not piled on a face.
            assert!(
                low > 150 && high > 150,
                "step {step}: {low} low, {high} high"
            );
            last = now;
        }
        // One more step by hand: where the wrap puts a particle is where the reference does.
        let before = last;
        let view = camera(centre);
        frame(&mut r, &view, 102);
        let after = by_serial(&vfx, &device, id);
        let local = centre.relative_to(r.scene().origin());
        let mut worst = 0.0f32;
        for (a, b) in before.iter().zip(&after) {
            let v = wind_response(a.velocity + GRAVITY * DT, Vec3::new(6.0, 0.0, 2.0), 1.2, DT);
            let want = wrap_volume(a.position + v * DT, local, half);
            // A particle within a hair of a face may wrap on one side and not the other.
            let d = (b.position - want).length();
            if d < 1.0 {
                worst = worst.max(d);
            }
        }
        assert!(worst < 1e-3, "fused {fused}: worst {worst}");
        assert!(device.take_validation_errors().is_empty());
    }
}

#[test]
fn spawn_scale_turns_a_running_effect_up_and_down() {
    let Some((mut r, vfx, device)) = setup() else {
        return;
    };
    let system = load(
        &vfx,
        "SpawnRate(per_second: 600.0), Lifetime(min_s: 1.0, max_s: 1.0), \
         ShapeBox(half_extents_m: (1.0, 1.0, 1.0))",
        2048,
    );
    let id = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1)))
        .unwrap();
    let view = camera(WorldPos::ORIGIN);
    let mut step = 0;
    let mut alive_after = |r: &mut Renderer, seconds: u32| {
        for _ in 0..seconds * 60 {
            step += 1;
            frame(r, &view, step);
        }
        vfx.read_alive(&device, id).expect("alive")[0] as i32
    };
    // Ten a step, each living sixty steps.
    let full = alive_after(&mut r, 2);
    assert!((full - 600).abs() <= 10, "{full}");
    vfx.set_spawn_scale(id, 0.5).unwrap();
    let half = alive_after(&mut r, 2);
    assert!((half - 300).abs() <= 5, "{half}");
    vfx.set_spawn_scale(id, 2.0).unwrap();
    let double = alive_after(&mut r, 2);
    assert!((double - 1_200).abs() <= 20, "{double}");
    vfx.set_spawn_scale(id, 0.0).unwrap();
    assert_eq!(alive_after(&mut r, 2), 0);
    // It is still running, and comes back.
    vfx.set_spawn_scale(id, 1.0).unwrap();
    let back = alive_after(&mut r, 2);
    assert!((back - 600).abs() <= 10, "{back}");
    assert!(device.take_validation_errors().is_empty());
}

/// Runs an example weather effect for a second and a half and reads its particles, sorted.
fn run_example(effect: &str, fused: bool, fps: u32) -> Option<Vec<ParticleSample>> {
    let (mut r, vfx, device) = setup()?;
    vfx.set_fused_kernels(fused);
    vfx.set_wind(VfxWind::uniform(Vec3::new(4.0, 0.0, -2.0)))
        .unwrap();
    let system = vfx
        .load_graph(&VfxGraph::from_ron(effect).expect("graph"))
        .expect("load");
    let centre = at(0.0, 5.0, 0.0);
    let id = vfx
        .spawn(SpawnVfx::new(system, centre, VfxSeed(11)))
        .unwrap();
    let view = camera(centre);
    for k in 1..=fps * 3 / 2 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: k as f32 / fps as f32,
        })
        .expect("frame");
    }
    let particles = by_serial(&vfx, &device, id);
    assert!(device.take_validation_errors().is_empty());
    Some(particles)
}

#[test]
fn the_example_effects_run_the_same_fused_shared_and_at_any_frame_rate() {
    for effect in [EXAMPLE_RAIN_EFFECT, EXAMPLE_SNOW_EFFECT] {
        let Some(shared) = run_example(effect, false, 60) else {
            return;
        };
        let fused = run_example(effect, true, 60).unwrap();
        assert!(shared.len() > 1_000, "{} particles", shared.len());
        assert_eq!(shared.len(), fused.len());
        let mut off = 0;
        for (a, b) in shared.iter().zip(&fused) {
            assert_eq!(a.serial, b.serial);
            assert_eq!(a.age.to_bits(), b.age.to_bits());
            // A particle a hair from a face of its box may wrap in one kernel and not the
            // other; everything else agrees to a tenth of a millimetre.
            if (a.position - b.position).length() > 1e-3
                || (a.velocity - b.velocity).length() > 1e-3
            {
                off += 1;
            }
        }
        assert!(off <= 2, "{off} of {} particles differ", shared.len());
        // The same seed gives the same particles at 144 fps: the steps are the same steps.
        let fast = run_example(effect, true, 144).unwrap();
        assert_eq!(fast.len(), fused.len());
        for (a, b) in fused.iter().zip(&fast) {
            assert_eq!(a.serial, b.serial);
            assert_eq!(a.position, b.position);
            assert_eq!(a.velocity, b.velocity);
        }
    }
}

#[test]
fn the_weather_controller_drives_rain_from_the_rain_rate_and_the_wind() {
    let Some((mut r, vfx, device)) = setup() else {
        return;
    };
    let effects = WeatherEffects::examples(&vfx).expect("examples");
    let mut weather = WeatherVfx::new(effects, VfxSeed(2026));
    let mut centre = at(0.0, 2.0, 0.0);
    let wind = Vec3::new(5.0, 0.0, 0.0);
    let mut step = 0;
    let mut run = |r: &mut Renderer,
                   weather: &mut WeatherVfx,
                   centre: &mut WorldPos,
                   drive: WeatherDrive,
                   seconds: u32| {
        for _ in 0..seconds * 60 {
            step += 1;
            // The camera walks; the weather comes along.
            *centre = centre.offset(Vec3::new(0.05, 0.0, 0.0));
            let view = camera(*centre);
            weather.update(&vfx, view.position, &drive).expect("update");
            frame(r, &view, step);
        }
    };
    // Clear: nothing runs.
    run(
        &mut r,
        &mut weather,
        &mut centre,
        WeatherDrive::default(),
        1,
    );
    assert_eq!(vfx.stats().running, 0);

    // A downpour: 4 000 streaks a second, each in the air for 1.6 to 2 seconds.
    let downpour = WeatherDrive {
        rain_mm_per_h: 50.0,
        wind_m_s: wind,
        ..WeatherDrive::default()
    };
    run(&mut r, &mut weather, &mut centre, downpour, 3);
    let rain = weather.instance(WeatherLayer::Rain).expect("rain");
    let heavy = vfx.read_alive(&device, rain).unwrap()[0] as f32;
    assert!((heavy - 7_200.0).abs() < 200.0, "{heavy} streaks");
    // They fall at the terminal speed and lean with the wind.
    let particles = vfx.read_particles(&device, rain).unwrap();
    let mean = particles
        .iter()
        .filter(|p| p.age > 1.0)
        .fold((Vec3::ZERO, 0.0f32), |(sum, n), p| {
            (sum + p.velocity, n + 1.0)
        });
    let mean = mean.0 * (1.0 / mean.1);
    let terminal = terminal_velocity(GRAVITY, wind, 1.2);
    assert!(
        (mean.y - terminal.y).abs() < 0.3 && mean.x > 3.0 && mean.x < 5.0,
        "{mean:?} against {terminal:?}"
    );
    assert!(r.last_report().passes.iter().any(|p| p == "view0/vfx.draw"));

    // Steady rain, 8 mm/h: two fifths of the streaks, from the same running effect.
    let steady = WeatherDrive {
        rain_mm_per_h: 8.0,
        wind_m_s: wind,
        ..WeatherDrive::default()
    };
    run(&mut r, &mut weather, &mut centre, steady, 3);
    assert_eq!(weather.instance(WeatherLayer::Rain), Some(rain));
    let light = vfx.read_alive(&device, rain).unwrap()[0] as f32;
    assert!((light - 2_880.0).abs() < 100.0, "{light} streaks");

    // The rain turns to snow: the rain's last streaks fall out and its effect ends.
    let snowfall = WeatherDrive {
        snow_mm_per_h: 10.0,
        wind_m_s: wind,
        ..WeatherDrive::default()
    };
    run(&mut r, &mut weather, &mut centre, snowfall, 3);
    assert!(weather.instance(WeatherLayer::Rain).is_none());
    assert!(vfx
        .instance(rain)
        .is_none_or(|i| i.state == euc_vfx::VfxState::Finished));
    let snow = weather.instance(WeatherLayer::Snow).expect("snow");
    let flakes = vfx.read_alive(&device, snow).unwrap()[0] as f32;
    assert!((flakes - 3_000.0).abs() < 100.0, "{flakes} flakes");
    // Every flake is in the box about the camera, 150 steps of walking later.
    let local = camera(centre).position.relative_to(r.scene().origin());
    for p in vfx.read_particles(&device, snow).unwrap() {
        let d = p.position - local;
        assert!(
            d.x.abs() <= 10.01 && d.y.abs() <= 6.01 && d.z.abs() <= 10.01,
            "{d:?}"
        );
    }
    weather.stop(&vfx);
    run(
        &mut r,
        &mut weather,
        &mut centre,
        WeatherDrive::default(),
        8,
    );
    assert_eq!(vfx.stats().running, 0);
    assert!(device.take_validation_errors().is_empty());
}
