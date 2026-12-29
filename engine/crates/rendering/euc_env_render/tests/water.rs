//! GPU tests of the drawn lakes and pools (ENV-38, ENV-39) on whatever adapter is present (lavapipe in
//! CI): the depth against `WaterQuery`, the light against Beer-Lambert, Fresnel and lighting's
//! own lamps, the sky they mirror, how several bodies settle, and what must not change without
//! one. The triangles, the ripples and the 2 cm rule alone are the unit tests of `src/water.rs`.
//! Each test returns early without an adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test water golden` and review the PNGs.

mod common;

use common::*;

use euc_env_render::{
    AnalyticSky, DistanceFog, FogSettings, HeightFog, OceanLook, Ripples, SkyBrightness,
    SkyGradient, WaterLook, OCEAN_COPY_PASS, WATER_PASS,
};
use euc_env_water::{
    OceanSettings, OceanWind, RiverPoint, WaterBody, WaterBodyId, WaterQuery, WaterShape,
    WaterWorld,
};
use euc_lighting::{GpuLight, LightDesc, SkyCubemap, SkyLight};
use euc_math::{Quat, Vec2, Vec3, Vec4};
use euc_renderer::forward_light::twin::{env_brdf, local};
use euc_renderer::{
    BuildContext, ForwardLocalLight, FrameReport, InstanceDesc, MaterialId, MaterialParams,
    MeshData, Projection, RenderFeature, RenderGraph, View, ViewId, VIEW_KEEP_FRAMES,
};
use euc_rhi::{
    Device, Format, TextureAspect, TextureDesc, TextureDimension, TextureRegion, TextureUsage,
};

const LAKE: WaterBodyId = WaterBodyId(1);
const POND: WaterBodyId = WaterBodyId(2);
const TICK: u64 = 4_321;

// ----- the water -----

/// A square `2 * half` metres across about `(x, z)`.
fn square(x: f64, z: f64, half: f64) -> Vec<[f64; 2]> {
    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
        .map(|[a, b]| [x + a * half, z + b * half])
        .to_vec()
}

/// A bay-shaped shore about `(x, z)`: every third corner is pulled in.
fn shore(x: f64, z: f64, reach: f64) -> Vec<[f64; 2]> {
    (0..24)
        .map(|i| {
            let a = f64::from(i) / 24.0 * std::f64::consts::TAU;
            let r = if i % 3 == 0 { 0.55 * reach } else { reach };
            [x + r * a.cos(), z + r * a.sin()]
        })
        .collect()
}

fn world(bodies: impl IntoIterator<Item = (WaterBodyId, WaterBody)>) -> WaterWorld {
    let mut world = WaterWorld::new(60).unwrap();
    for (id, body) in bodies {
        world.insert(id, body).unwrap();
    }
    world
}

/// One lake 400 m across with its surface at `level_m`.
fn wide_lake(level_m: f64) -> WaterWorld {
    let lake = WaterBody::lake(square(0.0, 0.0, 200.0), level_m, 5.0);
    world([(LAKE, lake)])
}

fn still(look: WaterLook) -> WaterLook {
    WaterLook {
        ripples: Ripples {
            slope: 0.0,
            ..look.ripples
        },
        ..look
    }
}

/// Still water that nothing comes back out of, so what is seen of it is reflected.
fn mirror() -> WaterLook {
    WaterLook {
        absorption_per_m: [1e4; 3],
        scattering_per_m: [0.0; 3],
        ..still(WaterLook::lake())
    }
}

fn water_passes(report: &FrameReport, view: ViewId) -> usize {
    [OCEAN_COPY_PASS, WATER_PASS]
        .iter()
        .filter(|p| report.passes.contains(&format!("view{}/{p}", view.0)))
        .count()
}

/// The same view, `height_m` of the world high whatever the distance.
fn flat(view: &View, height_m: f32) -> View {
    View {
        projection: Projection::Orthographic {
            height: height_m,
            near: 0.1,
            far: 400.0,
        },
        ..view.clone()
    }
}

/// Where the eye's ray through pixel `i` meets the height `level_m`, in the world.
fn on_level(view: &View, i: usize, level_m: f64) -> Option<[f64; 2]> {
    let d = pixel_dir(view, i);
    let eye = view.position.0;
    let far = (level_m - eye.y) / f64::from(d.y);
    (far > 0.0).then(|| [eye.x + f64::from(d.x) * far, eye.z + f64::from(d.z) * far])
}

// ----- where it is -----

#[test]
fn the_drawn_lake_is_the_queried_lake() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // It rises by 2 m in half a second about the tick shown.
    let rise = |x: f64, z: f64| {
        let mut water = world([(LAKE, WaterBody::lake(shore(x, z, 30.0), 1.25, 3.0))]);
        water.set_level(LAKE, 3.25, TICK - 15, 30).unwrap();
        water
    };
    let calm = |x: f64, z: f64| world([(LAKE, WaterBody::lake(shore(x, z, 30.0), 1.25, 3.0))]);
    for (name, water, alpha, [x, z]) in [
        ("still", calm(0.0, 0.0), 0.0, [0.0; 2]),
        ("half way through a rise", rise(0.0, 0.0), 0.5, [0.0; 2]),
        (
            "90 km out",
            rise(90_000.0, -45_000.0),
            0.5,
            [90_000.0, -45_000.0],
        ),
    ] {
        rig.env.draw_water(&water, TICK, alpha);
        // What a query says at the frame's own moment, between two ticks.
        let level = |p: [f64; 2]| {
            let at = |tick| Some(water.sample(at(p[0], 0.0, p[1]), tick)?.surface_height_m);
            Some((1.0 - alpha) * at(TICK)? + alpha * at(TICK + 1)?)
        };
        let middle = level([x, z]).expect("water");
        for (eye, target) in [
            ([4.0, 3.0, 38.0], [0.0, 0.0, 0.0]),
            ([0.0, 45.0, 1.0], [0.0, 0.0, 0.0]),
            ([-20.0, 9.0, 25.0], [5.0, 0.0, -5.0]),
        ] {
            let place = |p: [f64; 3]| at(x + p[0], middle + p[1], z + p[2]);
            let view = camera(place(eye), place(target));
            let frame = rig.settle(&view);
            let wet = |i: usize| on_level(&view, i, middle).is_some_and(|p| level(p).is_some());
            let (mut checked, mut worst, mut edge) = (0, 0.0f64, 0);
            for i in 0..frame.depth.len() {
                let seen = seen_at(&view, &frame, i);
                if seen.is_some() != wet(i) {
                    // A pixel off at most: a neighbour is on the other side of the outline.
                    let (px, py) = (i as u32 % SIZE, i as u32 / SIZE);
                    let near = (px.saturating_sub(1)..=(px + 1).min(SIZE - 1))
                        .flat_map(|x| {
                            (py.saturating_sub(1)..=(py + 1).min(SIZE - 1)).map(move |y| (x, y))
                        })
                        .any(|(x, y)| wet((y * SIZE + x) as usize) != wet(i));
                    assert!(near, "{name}: ({px}, {py}) is drawn: {}", seen.is_some());
                    edge += 1;
                    continue;
                }
                let Some(p) = seen.filter(|p| length(*p) <= 60.0) else {
                    continue;
                };
                checked += 1;
                worst = worst.max((view.position.0.y + p[1] - middle).abs());
            }
            println!("{name}: {checked} pixels within {worst:.2e} m, {edge} on the outline");
            assert!(checked > 1_000, "{name}: {checked}");
            assert!(worst <= 1e-3, "{name}: {worst}");
        }
    }
}

#[test]
fn the_far_lake_is_still() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    under_the_sky(&mut rig, 35.0, 60.0);
    let water = world([(
        LAKE,
        WaterBody::lake(square(0.0, -900.0, 1_000.0), 0.0, 5.0),
    )]);
    let bed = rig.material(MaterialParams {
        base_color: [0.3, 0.25, 0.15, 1.0],
        ..MaterialParams::default()
    });
    rig.add_box(at(0.0, -5.0, -900.0), Vec3::new(2_400.0, 2.0, 2_400.0), bed);
    let view = View::perspective(ViewId(0), at(0.0, 1.7, 0.0), 0.9, 1_280, 720)
        .looking_at(at(0.0, 1.7, -10.0));
    rig.env.draw_water(&water, TICK, 0.0);
    let first = shoot(&mut rig, &view);
    rig.env.draw_water(&water, TICK + 20, 0.0);
    let second = rig.settle(&view);
    let (mut far, mut near) = ((0, 0.0f32), 0.0f32);
    for i in 0..first.depth.len() {
        let Some(p) = seen_at(&view, &first, i) else {
            continue;
        };
        let off = (0..3)
            .map(|c| (second.hdr[i][c] / first.hdr[i][c] - 1.0).abs())
            .fold(0.0, f32::max);
        if length(p) > 200.0 {
            far = (far.0 + 1, far.1.max(off));
        } else if length(p) < 20.0 {
            near = near.max(off);
        }
    }
    println!(
        "past 200 m {} pixels change by at most {:.3}%; within 20 m by {:.1}%",
        far.0,
        100.0 * far.1,
        100.0 * near
    );
    assert!(far.0 > 1_000 && near > 0.05, "the ripples run");
    assert!(far.1 <= 0.005, "{}", far.1);
}

// ----- its light -----

#[test]
fn a_flat_lake_follows_beer_lambert_and_fresnel() {
    follows_beer_lambert_and_fresnel("high");
}

#[test]
fn a_flat_lake_on_a_phone_follows_them_too() {
    follows_beer_lambert_and_fresnel("low");
}

fn follows_beer_lambert_and_fresnel(quality: &str) {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality(quality);
    let look = still(WaterLook::lake());
    let bed = rig.glowing([900.0, 1_000.0, 1_100.0]);
    let bed = rig.add_box(at(0.0, -1.0, 0.0), Vec3::new(60.0, 2.0, 60.0), bed);
    let down = down_from(0.0, 30.0, 0.0);
    let fresnel = env_brdf([WATER_F0; 3], look.roughness, 1.0)[0];
    rig.env.set_water_look(LAKE, Some(look));
    for (name, view) in [
        ("perspective", down.clone()),
        ("parallel", flat(&down, 20.0)),
    ] {
        let i = centre(&view);
        rig.env.stop_drawing_water();
        let dry = rig.settle(&view).hdr[i];
        for depth_m in [0.5f32, 2.0, 6.0] {
            rig.env
                .draw_water(&wide_lake(f64::from(depth_m)), TICK, 0.0);
            let got = rig.settle(&view).hdr[i];
            let off = [0, 1, 2].map(|c| {
                let sigma = look.absorption_per_m[c] + look.scattering_per_m[c];
                let want = (1.0 - fresnel) * (-sigma * depth_m).exp();
                got[c] / dry[c] / want - 1.0
            });
            println!("{name}, {depth_m} m: transmitted light off by {off:?}");
            assert!(off.iter().all(|o| o.abs() <= 0.02), "{name}: {off:?}");
        }
    }

    // What it reflects, straight down and low.
    rig.r.scene_mut().despawn(bed);
    rig.even_sky([1_000.0; 3]);
    rig.env.stop_drawing_water();
    let up = camera(at(0.0, 10.0, 0.0), at(0.0, 20.0, -5.0));
    let sky = rig.settle(&up).hdr[centre(&up)][1];
    rig.env.set_water_look(LAKE, Some(mirror()));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let far = 10.0 * f64::from(85.0f32.to_radians().tan());
    let low = camera(at(0.0, 10.0, 0.0), at(0.0, 0.0, -far));
    for (angle, view) in [
        (0.0f32, down_from(0.0, 10.0, 0.0)),
        (85.0, low.clone()),
        (0.0, flat(&down_from(0.0, 10.0, 0.0), 20.0)),
        (85.0, flat(&low, 6.0)),
    ] {
        let i = centre(&view);
        // Every ray of a parallel view runs as its middle one.
        let forward = view.rotation.rotate(Vec3::FORWARD);
        let cos = match view.projection {
            Projection::Orthographic { .. } => -forward.y,
            _ => -pixel_dir(&view, i).y,
        };
        assert!((cos.acos().to_degrees() - angle).abs() < 0.5);
        let got = rig.settle(&view).hdr[i][1] / sky;
        let fit = env_brdf([WATER_F0; 3], mirror().roughness, cos)[1];
        println!("{angle} degrees: reflects {got:.4}, the fit {fit:.4}");
        assert!((got - fit).abs() <= 0.002, "{got} against {fit}");
    }
}

/// A film of water mirrors nothing yet: its reflection grows with its depth over the first 2 cm, or
/// a shore would be a hard bright line.
#[test]
fn a_shore_fades_in_over_2_cm() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([1_000.0; 3]);
    let bed = rig.glowing([0.0; 3]);
    rig.add_box(at(0.0, -1.0, 0.0), Vec3::new(60.0, 2.0, 60.0), bed);
    rig.env.set_water_look(LAKE, Some(mirror()));
    let view = down_from(0.0, 3.0, 0.0);
    let i = centre(&view);
    let mut mirrors = |depth_m: f64| {
        rig.env.draw_water(&wide_lake(depth_m), TICK, 0.0);
        rig.settle(&view).hdr[i][1]
    };
    let whole = mirrors(0.5);
    assert!(whole > 10.0, "{whole}");
    for (depth_m, want) in [
        (0.005, 0.25),
        (0.01, 0.5),
        (0.015, 0.75),
        (0.025, 1.0),
        (0.1, 1.0),
    ] {
        let got = mirrors(depth_m) / whole;
        println!("{depth_m} m deep: {got:.4} of the reflection, {want} wanted");
        assert!((got - want).abs() <= 0.01, "{depth_m} m: {got}");
    }
}

/// Upscaling and motion blur carry last frame's picture over by the motion the lake wrote.
#[test]
fn a_lake_moves_as_the_camera_does() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let before = camera(at(0.0, 5.0, 0.0), at(0.0, 0.0, -8.0));
    let after = camera(at(0.3, 5.2, -0.4), at(0.6, 0.0, -8.0));
    rig.settle(&before);
    rig.frame(std::slice::from_ref(&after));
    let frame = rig.read(after.id);
    let (mut checked, mut worst, mut most) = (0, 0.0f32, 0.0f32);
    for i in 0..frame.depth.len() {
        let Some(p) = seen_at(&after, &frame, i).filter(|p| length(*p) < 100.0) else {
            continue;
        };
        // The same place on the water, on the screen in each of the two frames.
        let on_screen = |view: &View| {
            let moved = after.position.relative_to(view.position);
            let q = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) + moved;
            let q = Vec4::new(q.x, q.y, q.z, 1.0);
            let c = view.view_proj(view.position).mul_vec4(q);
            [0.5 * c.x / c.w, -0.5 * c.y / c.w]
        };
        let (now, then) = (on_screen(&after), on_screen(&before));
        for a in 0..2 {
            let want = now[a] - then[a];
            most = most.max(want.abs());
            worst = worst.max((frame.motion[i][a] - want).abs());
        }
        checked += 1;
    }
    println!("{checked} pixels move by up to {most:.4} of the screen, within {worst:.2e}");
    assert!(checked > 1_000 && most > 0.02, "{checked}, {most}");
    assert!(worst <= 1e-4, "{worst}");
}

#[test]
fn deep_water_has_its_tint() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let sun = Vec3::new(-0.5, -0.8, 0.3).normalize_or_zero();
    rig.lighting
        .set_light(1, LightDesc::directional(sun, 80_000.0));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let view = down_from(0.0, 20.0, 0.0);
    let i = centre(&view);
    for color in [[0.10, 0.20, 0.16], [0.15, 0.40, 0.45], [0.7, 0.3, 0.05]] {
        let look = still(WaterLook::tinted(color, 4.0));
        let clear = WaterLook {
            scattering_per_m: [0.0; 3],
            ..look
        };
        let [whole, reflected] = [look, clear].map(|look| {
            rig.env.set_water_look(LAKE, Some(look));
            rig.settle(&view).hdr[i]
        });
        let deep = [0, 1, 2].map(|c| whole[c] - reflected[c]);
        let off = [0, 1, 2].map(|c| (deep[c] / deep[1]) / (color[c] / color[1]) - 1.0);
        println!("{color:?}: {deep:?} nits, the ratios off by {off:?}");
        assert!(deep[1] > 1.0 && off.iter().all(|o| o.abs() <= 0.02));
    }
}

#[test]
fn a_lamp_glints_where_it_should() {
    glints_where_it_should("high");
}

#[test]
fn a_lamp_glints_there_on_a_phone_too() {
    glints_where_it_should("low");
}

fn glints_where_it_should(quality: &str) {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality(quality);
    let look = WaterLook {
        roughness: 0.15,
        ..mirror()
    };
    rig.env.set_water_look(LAKE, Some(look));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let (lamp, range) = (at(1.0, 3.0, -9.0), 9.0f32);
    let light = LightDesc::point(lamp, 4_000.0, range);
    let view = camera(at(0.0, 2.5, 0.0), at(0.5, 0.0, -5.0));
    let dark = rig.settle(&view);
    assert!(dark.hdr.iter().all(|p| luma(*p) == 0.0), "a dark lake");
    rig.lighting.set_light(1, light);
    let frame = rig.settle(&view);

    // The mirror point is on the line from the eye to the lamp's image.
    let eye = view.position.0;
    let share = eye.y / (eye.y + lamp.0.y);
    let mirror_point = Vec3::new(
        (share * (lamp.0.x - eye.x)) as f32,
        -eye.y as f32,
        (share * (lamp.0.z - eye.z)) as f32,
    );
    let clip = view.view_proj(view.position).mul_vec4(Vec4::new(
        mirror_point.x,
        mirror_point.y,
        mirror_point.z,
        1.0,
    ));
    let want = [
        (0.5 + 0.5 * clip.x / clip.w) * SIZE as f32 - 0.5,
        (0.5 - 0.5 * clip.y / clip.w) * SIZE as f32 - 0.5,
    ];
    let brightest = (0..frame.hdr.len())
        .max_by(|a, b| luma(frame.hdr[*a]).total_cmp(&luma(frame.hdr[*b])))
        .unwrap();
    let got = [brightest as u32 % SIZE, brightest as u32 / SIZE].map(|v| v as f32);
    let off = (got[0] - want[0]).hypot(got[1] - want[1]);
    println!("the glint is at {got:?}, the mirror point at {want:?}");
    assert!(off <= 1.5, "{off} pixels");

    let packed = ForwardLocalLight::from(GpuLight::pack(&light, view.position).unwrap());
    let (mut checked, mut past, mut worst) = (0, 0, 0.0f32);
    for i in 0..frame.hdr.len() {
        let Some(p) = seen_at(&view, &frame, i) else {
            continue;
        };
        let p = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32);
        let from_lamp = (p - lamp.relative_to(view.position)).length();
        let got = frame.hdr[i][1];
        if from_lamp > range {
            past += 1;
            assert_eq!(got, 0.0, "{from_lamp} m from the lamp");
            continue;
        }
        let v = (p * -1.0).normalize_or_zero();
        let (_, want) = local(&packed, p, Vec3::Y, v, [WATER_F0; 3], look.roughness, 1.0);
        // What a half float still holds to a percent.
        if want[1] > 0.01 {
            checked += 1;
            worst = worst.max((got / want[1] - 1.0).abs());
        }
    }
    println!(
        "{checked} pixels within {:.2}% of the twin, {past} past the range",
        100.0 * worst
    );
    assert!(checked > 500 && past > 500, "{checked}, {past}");
    assert!(worst <= 0.02, "{worst}");

    // Over ripples, seen 10 degrees low, the glint is a streak toward the eye.
    let rough = WaterLook {
        ripples: WaterLook::lake().ripples,
        ..mirror()
    };
    rig.env.set_water_look(LAKE, Some(rough));
    let lamp = LightDesc::point(at(0.0, 4.0, -40.0), 40_000.0, 80.0);
    rig.lighting.set_light(1, lamp);
    let eye = at(0.0, 3.0, 0.0);
    // The mirror point is 3 parts in 7 of the way, 10 degrees down from this eye.
    let view = View::perspective(ViewId(1), eye, 0.6, 384, 384).looking_at(at(0.0, 0.0, -17.0));
    let down = -pixel_dir(&view, centre(&view)).y.asin().to_degrees();
    assert!((down - 10.0).abs() < 0.2, "{down} degrees");
    let (mut sum, mut mean, mut square) = (0.0f64, [0.0f64; 2], [0.0f64; 2]);
    // Over a second, so that no one crest decides.
    for tick in (0..60).step_by(10) {
        rig.env.draw_water(&wide_lake(0.0), TICK + tick, 0.0);
        let frame = rig.settle(&view);
        for (i, p) in frame.hdr.iter().enumerate() {
            let w = f64::from(luma(*p));
            let at = [i as u32 % view.width, i as u32 / view.width].map(f64::from);
            sum += w;
            for a in 0..2 {
                mean[a] += w * at[a];
                square[a] += w * at[a] * at[a];
            }
        }
    }
    let spread = [0, 1].map(|a| (square[a] / sum - (mean[a] / sum).powi(2)).sqrt());
    println!("the streak spreads {spread:?} pixels across and along");
    assert!(spread[1] >= 2.0 * spread[0], "{spread:?}");
}

/// A sky cubemap of one radiance, in nits.
fn even_cube(device: &Device, nits: f32) -> SkyCubemap {
    let (size, mips) = (16u32, 5u32);
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
    let mut desc = TextureDesc::d2("test.sky_cube", size, size, Format::Rgba16Float, usage)
        .with_mips(mips as u16);
    desc.dimension = TextureDimension::Cube;
    desc.array_layers = 6;
    let texture = device.create_texture(&desc).expect("cube");
    // A power of two as a half float is its exponent alone.
    let exponent = nits.log2();
    assert_eq!(exponent.fract(), 0.0);
    let half = ((exponent as u16 + 15) << 10).to_le_bytes();
    for (face, mip) in (0..6).flat_map(|f| (0..mips).map(move |m| (f, m))) {
        let n = size >> mip;
        let region = TextureRegion {
            mip,
            origin: [0, 0, face],
            extent: [n, n, 1],
            aspect: TextureAspect::All,
        };
        let texels = half.repeat((4 * n * n) as usize);
        device
            .write_texture(texture, &region, &texels, None)
            .expect("upload");
    }
    SkyCubemap { texture, mips }
}

/// What still water at height 0 mirrors at the middle of `view`, in nits: the lake, then the sea.
fn mirrored(rig: &mut Rig, view: &View, sky: f32) -> [[f32; 3]; 2] {
    let look = WaterLook { sky, ..mirror() };
    rig.env.set_water_look(LAKE, Some(look));
    rig.env.set_ocean_look(OceanLook {
        underside: 0.0,
        absorption_per_m: look.absorption_per_m,
        scattering_per_m: look.scattering_per_m,
        roughness: look.roughness,
    });
    let mut sea = world([(LAKE, WaterBody::new(WaterShape::Ocean))]);
    sea.set_ocean(OceanSettings::calm(0.0), 0, 0).unwrap();
    let i = centre(view);
    let reflects = env_brdf([WATER_F0; 3], look.roughness, -pixel_dir(view, i).y);
    [wide_lake(0.0), sea].map(|water| {
        rig.env.draw_water(&water, TICK, 0.0);
        let got = rig.settle(view).hdr[i];
        [0, 1, 2].map(|c| got[c] / reflects[c])
    })
}

fn assert_near(name: &str, got: [f32; 3], want: [f32; 3]) {
    let off = [0, 1, 2].map(|c| got[c] / want[c] - 1.0);
    println!("{name}: {got:?} nits for {want:?}");
    assert!(off.iter().all(|o| o.abs() <= 0.02), "{name}: {off:?}");
}

#[test]
fn water_mirrors_the_sky_there_is() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let view = camera(at(0.0, 5.0, 0.0), at(0.0, 0.0, -8.0));
    // The way the middle pixel mirrors.
    let d = pixel_dir(&view, centre(&view));
    let back = Vec3::new(d.x, -d.y, d.z);
    let up = {
        let far = back * 100.0;
        camera(
            at(0.0, 5.0, 0.0),
            at(f64::from(far.x), 5.0 + f64::from(far.y), f64::from(far.z)),
        )
    };
    let hemispheres =
        |upper: [f32; 3], lower: [f32; 3]| SkyBrightness::Hemispheres { upper, lower };
    let plain = AnalyticSky {
        brightness: hemispheres([900.0, 1_500.0, 4_000.0], [300.0; 3]),
        sun_disc: false,
        ..AnalyticSky::default()
    };
    // A gradient, then none: the sky a game has without an atmosphere.
    let gradient = AnalyticSky {
        gradient: Some(SkyGradient::default()),
        ..plain
    };
    for (name, sky) in [("a gradient", gradient), ("a plain sky", plain)] {
        rig.env.set_sky(sky);
        rig.env.stop_drawing_water();
        let i = centre(&up);
        let seen = rig.settle(&up).hdr[i];
        let [lake, sea] = mirrored(&mut rig, &view, 1.0);
        let want = [seen[0], seen[1], seen[2]];
        assert_near(&format!("{name}, lake"), lake, want);
        assert_near(&format!("{name}, sea"), sea, want);
    }

    // With the sky off the environment leaves lighting its own.
    rig.env.show_sky(false);
    let own = [40.0, 60.0, 90.0];
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: own,
        lower_hemisphere_color: [5.0; 3],
    });
    let [lake, sea] = mirrored(&mut rig, &view, 1.0);
    assert_near("no sky, lake", lake, own);
    assert_near("no sky, sea", sea, own);

    // A game's own cubemap goes before the analytic sky, shown or not.
    let cube = even_cube(rig.r.device(), 2_048.0);
    rig.lighting.set_sky_cubemap(Some(cube));
    for shown in [false, true] {
        rig.env.show_sky(shown);
        let [lake, sea] = mirrored(&mut rig, &view, 1.0);
        assert_near("a game's cubemap, lake", lake, [2_048.0; 3]);
        assert_near("a game's cubemap, sea", sea, [2_048.0; 3]);
    }

    // A pool indoors takes none of the sky; half and half between.
    rig.env.show_sky(false);
    let [none, sea] = mirrored(&mut rig, &view, 0.0);
    assert_near("none of the sky", none, own);
    assert_near("the sea takes no share", sea, [2_048.0; 3]);
    let [half, _] = mirrored(&mut rig, &view, 0.5);
    assert_near("half", half, own.map(|c| 0.5 * (c + 2_048.0)));
}

// ----- several bodies -----

#[test]
fn overlapping_lakes_settle_by_height() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    let pair = |second_level: f64| {
        world([
            (LAKE, WaterBody::lake(square(-4.0, 0.0, 10.0), 0.0, 4.0)),
            (
                POND,
                WaterBody::lake(square(4.0, 0.0, 10.0), second_level, 4.0),
            ),
        ])
    };
    // A metre apart: the higher hides the lower, and beside it the lower shows.
    rig.env.draw_water(&pair(1.0), TICK, 0.0);
    let view = down_from(0.0, 30.0, 0.0);
    let frame = rig.settle(&view);
    let mut counts = [0; 2];
    for i in 0..frame.depth.len() {
        let Some(p) = seen_at(&view, &frame, i) else {
            continue;
        };
        let (x, z) = (p[0], p[2]);
        // Clear of the edges by a pixel.
        if z.abs() > 9.5 || (x + 6.0).abs() < 0.5 || x.abs() > 13.0 {
            continue;
        }
        let want = if x > -6.0 { 1.0 } else { 0.0 };
        counts[usize::from(want > 0.0)] += 1;
        let height = 30.0 + p[1];
        assert!((height - want).abs() < 1e-3, "({x}, {z}): {height}");
    }
    assert!(counts.iter().all(|c| *c > 100), "{counts:?}");

    // Within 2 cm: the one a query answers for, at every pixel both cover, wherever the eye is.
    for second_level in [0.0, 0.012, -0.012] {
        let water = pair(second_level);
        rig.env.draw_water(&water, TICK, 0.0);
        let winner = water.sample(at(0.0, 0.0, 0.0), TICK).unwrap();
        let mut checked = 0;
        for n in 0..30 {
            let a = 0.21 * f64::from(n);
            let eye = at(24.0 * a.cos(), 3.0 + 0.3 * f64::from(n), 24.0 * a.sin());
            let view = camera(eye, at(0.0, 0.0, 0.0));
            rig.frame(std::slice::from_ref(&view));
            let frame = rig.read(view.id);
            for i in 0..frame.depth.len() {
                let Some(p) = seen_at(&view, &frame, i) else {
                    continue;
                };
                let (x, z) = (eye.0.x + p[0], eye.0.z + p[2]);
                if x.abs() > 5.0 || z.abs() > 9.0 {
                    continue;
                }
                checked += 1;
                let height = eye.0.y + p[1];
                assert!(
                    (height - winner.surface_height_m).abs() < 5e-3,
                    "{second_level}, frame {n}: {height} for {}",
                    winner.surface_height_m
                );
            }
        }
        println!("{second_level} m apart: {checked} pixels all the query's lake");
        assert!(checked > 5_000);
    }
}

#[test]
fn a_view_draws_its_nearest_64_bodies() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    let place = |i: u32| [(i % 10) as f64 * 6.0 - 27.0, (i / 10) as f64 * 6.0 - 27.0];
    let water = world((0..100).map(|i| {
        let [x, z] = place(i);
        (WaterBodyId(i), WaterBody::pool(square(x, z, 2.0), 0.0, 1.0))
    }));
    rig.env.draw_water(&water, TICK, 0.0);
    let eye = at(-22.3, 70.0, -20.1);
    let view = View {
        rotation: down_from(0.0, 70.0, 0.0).rotation,
        ..camera(eye, at(0.0, 0.0, 0.0))
    };
    // Wide enough for them all.
    let view = View {
        projection: Projection::Perspective {
            fov_y: 1.6,
            near: 0.1,
            far: None,
        },
        ..view
    };
    let frame = rig.settle(&view);
    // How far the eye is from the nearest point of each.
    let away = |i: u32| {
        let [x, z] = place(i);
        let off = |a: f64| (a.abs() - 2.0).max(0.0);
        off(x - eye.0.x).hypot(off(z - eye.0.z))
    };
    let mut order: Vec<u32> = (0..100).collect();
    order.sort_by(|a, b| away(*a).total_cmp(&away(*b)));
    let mut far: Vec<_> = order[64..].iter().map(|i| WaterBodyId(*i)).collect();
    far.sort();
    let undrawn = rig.env.undrawn_water();
    assert!(undrawn.iter().all(|(_, why)| *why == undrawn[0].1));
    println!("{} undrawn: {}", undrawn.len(), undrawn[0].1);
    assert_eq!(undrawn.iter().map(|u| u.0).collect::<Vec<_>>(), far);
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..frame.depth.len() {
        if let Some(p) = seen_at(&view, &frame, i) {
            let cell = |v: f64| ((v + 30.0) / 6.0).floor() as u32;
            seen.insert(cell(eye.0.z + p[2]) * 10 + cell(eye.0.x + p[0]));
        }
    }
    let mut near = order[..64].to_vec();
    near.sort_unstable();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), near);
}

#[test]
fn what_cannot_be_drawn_is_named() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let crossed = vec![[0.0, 0.0], [10.0, 10.0], [12.0, 0.0], [0.0, 7.0]];
    let river = WaterShape::River {
        points: [0.0, 20.0]
            .map(|x| RiverPoint {
                pos: at(x, 0.0, 30.0),
                width_m: 6.0,
                depth_m: 1.0,
                speed_mps: 1.0,
            })
            .to_vec(),
    };
    let water = world([
        (LAKE, WaterBody::lake(crossed, 0.0, 2.0)),
        (POND, WaterBody::pool(square(0.0, -20.0, 5.0), 0.0, 2.0)),
        (WaterBodyId(3), WaterBody::new(river)),
    ]);
    rig.env.draw_water(&water, TICK, 0.0);
    let view = down_from(0.0, 40.0, -20.0);
    let frame = rig.settle(&view);
    assert!(frame.depth[centre(&view)] > 0.0, "the pool is drawn");
    let undrawn = rig.env.undrawn_water();
    println!("{undrawn:?}");
    assert_eq!(undrawn, vec![(LAKE, "its outline crosses itself")]);
}

#[test]
fn an_eye_under_a_lake_draws_without_a_hole_or_a_nan() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([3_000.0, 4_000.0, 6_000.0]);
    let sun = Vec3::new(-0.3, -0.8, 0.5).normalize_or_zero();
    rig.lighting
        .set_light(1, LightDesc::directional(sun, 80_000.0));
    let water = wide_lake(0.0);
    rig.env.draw_water(&water, TICK, 0.0);
    for under in [3.0, 0.1, 0.0, -0.1] {
        let eye = at(5.0, -under, 5.0);
        for rise in [1.0, 0.3, 0.0, -0.5] {
            let view = camera(eye, at(5.0, eye.0.y + rise, 4.0));
            let frame = rig.settle(&view);
            for (i, p) in frame.hdr.iter().enumerate() {
                assert!(
                    p[..3].iter().all(|c| c.is_finite() && *c >= 0.0),
                    "{under} m under, pixel {i}: {p:?}"
                );
                // The lake's far shore is 195 m off.
                if under == 3.0 && pixel_dir(&view, i).y > 0.05 {
                    assert!(frame.depth[i] > 0.0, "a hole at {i}");
                    assert!(luma(*p) > 0.0, "black at {i}");
                }
            }
        }
    }
}

// ----- without any -----

#[test]
fn no_water_draws_the_same_bits() {
    let view = camera(at(0.0, 4.0, 9.0), at(0.0, 0.0, 0.0));
    let scene = |prepare: &dyn Fn(&mut Rig)| {
        let mut rig = Rig::new()?;
        rig.even_sky([800.0, 900.0, 1_100.0]);
        let sun = Vec3::new(-0.3, -0.8, -0.5).normalize_or_zero();
        rig.lighting
            .set_light(1, LightDesc::directional(sun, 50_000.0));
        let grey = rig.material(MaterialParams::default());
        rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(30.0, 2.0, 30.0), grey);
        prepare(&mut rig);
        // One frame each, so every case is read at the same frame's noise.
        let drawn = water_passes(&rig.frame(std::slice::from_ref(&view)), view.id);
        rig.env.stop_drawing_water();
        // Histories forget what was drawn before.
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(&[]);
        }
        let frame = rig.settle(&view);
        let report = rig.frame(std::slice::from_ref(&view));
        assert_eq!(water_passes(&report, view.id), 0);
        Some((drawn, frame.bytes))
    };
    let Some(never) = scene(&|_| {}) else {
        return;
    };
    assert_eq!(never.0, 0);
    let hidden = WaterLook {
        visible: false,
        ..WaterLook::lake()
    };
    let drained = {
        let mut water = wide_lake(0.0);
        water.set_level(LAKE, -6.0, 0, 0).unwrap();
        water
    };
    let behind = world([(LAKE, WaterBody::lake(square(0.0, 60.0, 20.0), 0.0, 5.0))]);
    type Case<'a> = (&'a str, usize, &'a dyn Fn(&mut Rig));
    let cases: [Case<'_>; 5] = [
        ("an empty world", 0, &|rig| {
            rig.env.draw_water(&world([]), TICK, 0.0);
        }),
        ("a hidden lake", 0, &|rig| {
            rig.env.set_water_look(LAKE, Some(hidden));
            rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        }),
        ("a drained lake", 0, &|rig| {
            rig.env.draw_water(&drained, TICK, 0.0)
        }),
        ("a lake behind the eye", 0, &|rig| {
            rig.env.draw_water(&behind, TICK, 0.0);
        }),
        ("a lake that was", 2, &|rig| {
            rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        }),
    ];
    for (name, passes, prepare) in cases {
        let (drawn, bytes) = scene(prepare).expect("a device");
        assert_eq!(drawn, passes, "{name}");
        assert!(bytes == never.1, "{name}");
    }
}

#[test]
fn what_is_gone_is_freed() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let view = camera(at(0.0, 5.0, 4.0), at(0.0, 0.0, 0.0));
    let mut second = view.clone();
    second.id = ViewId(7);
    let both = [view.clone(), second];
    let settle = |rig: &mut Rig| {
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(std::slice::from_ref(&view));
        }
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        [
            "env.water_view0",
            "env.water_view7",
            "env.water_points",
            "env.water_indices",
        ]
        .map(|label| device.labelled_bytes(label))
    };
    let mut water = wide_lake(0.0);
    let pond = WaterBody::pool(square(0.0, 0.0, 3.0), 0.5, 1.0);
    water.insert(POND, pond).unwrap();
    rig.env.draw_water(&water, TICK, 0.0);
    rig.frame(&both);
    assert!(rig.r.device().labelled_bytes("env.water_view7") > 0);
    let [own, other, points, indices] = settle(&mut rig);
    assert!(own > 0 && points > 0 && indices > 0);
    assert_eq!(other, 0, "a view that is gone");
    // Moving a level makes nothing new.
    water.set_level(LAKE, 0.2, TICK, 0).unwrap();
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points, indices]);
    // Drained or hidden, a body may come back: its triangles are kept.
    water.set_level(LAKE, -9.0, TICK, 0).unwrap();
    let hidden = WaterLook {
        visible: false,
        ..WaterLook::pool()
    };
    rig.env.set_water_look(POND, Some(hidden));
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [0, 0, points, indices]);
    water.set_level(LAKE, 0.2, TICK, 0).unwrap();
    rig.env.set_water_look(POND, None);
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points, indices]);
    // One body of two, each a square.
    water.remove(POND).unwrap();
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points / 2, indices / 2]);
    rig.env.stop_drawing_water();
    assert_eq!(settle(&mut rig), [0; 4]);
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points / 2, indices / 2]);
    let device = rig.r.device().clone();
    rig.no_errors();
    drop(rig);
    assert_eq!(device.labelled_bytes("env.water"), 0);
}

// ----- the scene in it, and phones -----

/// Where the point `p` of the world is in the picture, in pixels.
fn pixel_of(view: &View, p: [f64; 3]) -> [f32; 2] {
    let eye = view.position.0;
    let q = [p[0] - eye.x, p[1] - eye.y, p[2] - eye.z].map(|v| v as f32);
    let clip = view
        .view_proj(view.position)
        .mul_vec4(Vec4::new(q[0], q[1], q[2], 1.0));
    [
        (0.5 + 0.5 * clip.x / clip.w) * view.width as f32 - 0.5,
        (0.5 - 0.5 * clip.y / clip.w) * view.height as f32 - 0.5,
    ]
}

/// A glowing box 2 m wide on the far bank of [`mirror`] water, its middle `up` metres high and its
/// front 20 m from the eye's foot.
fn box_over_a_mirror(rig: &mut Rig, up: f64) -> (WaterWorld, [f32; 3]) {
    let nits = [900.0, 600.0, 300.0];
    let glow = rig.glowing(nits);
    rig.add_box(at(1.5, up, -21.0), Vec3::new(2.0, 2.0, 2.0), glow);
    rig.env.set_water_look(LAKE, Some(mirror()));
    (wide_lake(0.0), nits)
}

#[test]
fn a_box_on_the_far_bank_is_mirrored_in_its_place() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let (water, nits) = box_over_a_mirror(&mut rig, 3.0);
    rig.env.draw_water(&water, TICK, 0.0);
    let level = camera(at(0.0, 4.0, 0.0), at(0.5, 0.0, -14.0));
    for (name, view) in [
        ("perspective", level.clone()),
        (
            "to one side",
            camera(at(0.0, 4.0, 0.0), at(8.5, 0.0, -14.0)),
        ),
        ("parallel", flat(&level, 14.0)),
    ] {
        let frame = rig.settle(&view);
        // The front's image under the water, and what of the picture is that water.
        let want = pixel_of(&view, [1.5, -3.0, -20.0]);
        let (mut sum, mut mean) = (0.0f32, [0.0f32; 2]);
        for i in 0..frame.hdr.len() {
            let wet =
                seen_at(&view, &frame, i).is_some_and(|p| (view.position.0.y + p[1]).abs() < 1e-3);
            // Of the box's front, not of its underside, which the picture has not got.
            let p = [i as u32 % view.width, i as u32 / view.width].map(|v| v as f32);
            if wet && p[1] >= pixel_of(&view, [1.5, -2.0, -20.0])[1] {
                let w = luma(frame.hdr[i]);
                sum += w;
                mean = [mean[0] + w * p[0], mean[1] + w * p[1]];
            }
        }
        let got = mean.map(|m| m / sum);
        let off = (got[0] - want[0]).hypot(got[1] - want[1]);
        let i = want[1].round() as usize * view.width as usize + want[0].round() as usize;
        // Every ray of a parallel view runs as its middle one.
        let ray = if name == "parallel" { centre(&view) } else { i };
        let cos = match view.projection {
            Projection::Orthographic { .. } => -view.rotation.rotate(Vec3::FORWARD).y,
            _ => -pixel_dir(&view, ray).y,
        };
        let fit = env_brdf([WATER_F0; 3], mirror().roughness, cos)[1];
        let light = [0, 1, 2].map(|c| frame.hdr[i][c] / (fit * nits[c]) - 1.0);
        println!("{name}: {off:.2} pixels from {want:?}, its light off by {light:?}");
        assert!(sum > 20.0, "{name}: {sum}");
        assert!(off <= 1.5, "{name}: {got:?} for {want:?}");
        assert!(light.iter().all(|l| l.abs() <= 0.05), "{name}: {light:?}");
    }

    // Through haze it is as dim as the whole way is long.
    let view = level;
    let i = {
        let p = pixel_of(&view, [1.5, -3.0, -20.0]).map(|v| v.round() as usize);
        p[1] * view.width as usize + p[0]
    };
    let clear = rig.settle(&view);
    let near = length(seen_at(&view, &clear, i).expect("the water"));
    let whole = {
        // To the box's image, straight on.
        let d = pixel_dir(&view, i);
        20.0 / f64::from(-d.z)
    };
    let density = 0.03f32;
    rig.env.set_fog(FogSettings {
        enabled: true,
        height_fog: HeightFog {
            density: 0.0,
            ..FogSettings::default().height_fog
        },
        distance: Some(DistanceFog {
            start_m: 0.0,
            density,
            sky_fade_deg: 90.0,
            max_opacity: 1.0,
        }),
        ..FogSettings::default()
    });
    let hazy = rig.settle(&view);
    let got = hazy.hdr[i][1] / clear.hdr[i][1];
    let want = (-density * whole as f32).exp();
    println!("{near:.1} m to the water, {whole:.1} m in all: {got:.4} left, {want:.4} wanted");
    assert!((got / want - 1.0).abs() <= 0.02, "{got} for {want}");
}

#[test]
fn what_is_out_of_the_picture_leaves_the_sky() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let sky = [500.0, 700.0, 900.0];
    rig.even_sky(sky);
    // Over the top of the picture, where the still water would mirror it at its middle.
    let (water, _) = box_over_a_mirror(&mut rig, 12.0);
    rig.env.draw_water(&water, TICK, 0.0);
    let view = camera(at(0.0, 4.0, 0.0), at(0.5, 0.0, -5.0));
    let [medium, high] = ["medium", "high"].map(|quality| {
        rig.quality(quality);
        rig.settle(&view)
    });
    assert!(pixel_of(&view, [1.5, 11.0, -20.0])[1] < 0.0);
    let image = pixel_of(&view, [1.5, -12.0, -20.0]);
    assert!(image.iter().all(|v| (0.0..SIZE as f32).contains(v)));
    for (a, b) in medium.hdr.iter().zip(&high.hdr) {
        assert!(b[..3].iter().all(|c| c.is_finite()), "{b:?}");
        assert_eq!(a, b);
    }
}

/// The far shore is mirrored to the very sides of the picture, and a thing before it leaves no
/// hole of sky: what the look off the water meets behind it is out of sight, but is no sky.
#[test]
fn the_mirrored_shore_has_no_holes() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([2_000.0; 3]);
    let dim = rig.glowing([100.0; 3]);
    // A bank 5 m high across the whole view, and boards that hang before it, up over its top.
    rig.add_box(at(0.0, 2.0, -45.0), Vec3::new(200.0, 6.0, 10.0), dim);
    for x in [-9.0, 0.0, 9.0] {
        rig.add_box(at(x, 5.0, -32.0), Vec3::new(4.0, 6.0, 0.3), dim);
    }
    rig.env.set_water_look(LAKE, Some(mirror()));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    for (turn, lean) in [(0.0, 0.0), (6.0, 0.0), (-9.0, -1.0), (3.0, 1.0)] {
        let eye = at(0.0, 2.2, 0.0);
        let view = View::perspective(ViewId(0), eye, 0.9, 512, 320).looking_at(at(
            turn,
            1.0 + lean,
            -30.0,
        ));
        let frame = rig.settle(&view);
        let (mut holes, mut checked, mut sides) = (0, 0, [0; 2]);
        for i in 0..frame.hdr.len() {
            let Some(p) = seen_at(&view, &frame, i) else {
                continue;
            };
            // Where the bank stands behind the whole of the pixel's mirrored look.
            let d = pixel_dir(&view, i);
            let far = (40.0 / f64::from(-d.z)) * f64::from(-d.y) - 2.2;
            if (eye.0.y + p[1]).abs() > 1e-3 || !(0.1..4.8).contains(&far) {
                continue;
            }
            checked += 1;
            let fit = env_brdf([WATER_F0; 3], mirror().roughness, -d.y)[1];
            holes += u32::from(frame.hdr[i][1] > fit * 1_000.0);
            sides[0] += u32::from((i as u32).is_multiple_of(view.width));
            sides[1] += u32::from((i as u32 + 1).is_multiple_of(view.width));
        }
        println!("turned to {turn}: {holes} holes in {checked} pixels, {sides:?} at the sides");
        assert!(checked > 5_000 && sides.iter().all(|s| *s > 5));
        assert_eq!(holes, 0);
    }
}

/// A deck, a roof or a pontoon seen from just over it goes metres further off from one pixel to
/// the next, and is still one thing: a look off the water that passes under it does not end on its
/// top. What the water mirrors is held to the scene as the eye's own mirror image sees it, from
/// under the surface.
#[test]
fn a_deck_does_not_hide_what_is_behind_it() {
    let sky = [300.0, 400.0, 600.0];
    let [deck, post, bank] = [
        [900.0, 500.0, 100.0],
        [20.0, 20.0, 20.0],
        [100.0, 900.0, 100.0],
    ];
    // Its middle and size, and where its posts stand: a jetty, and a wide raft on legs far off.
    let near = ([-3.5, 0.75, -11.0], [9.0, 0.15, 2.2], [-7.0f64, -3.5, 0.0]);
    let far = ([-1.0, 1.05, -30.0], [18.0, 0.12, 9.0], [-9.0f64, -1.0, 7.0]);
    for (name, (middle, size, posts)) in [("near", near), ("far", far)] {
        let build = |rig: &mut Rig| {
            let [deck, post, bank] = [deck, post, bank].map(|nits| rig.glowing(nits));
            let [x, y, z] = middle;
            rig.add_box(at(x, y, z), Vec3::new(size[0], size[1], size[2]), deck);
            for x in posts {
                rig.add_box(at(x, -0.5, z), Vec3::new(0.2, 2.4, 0.2), post);
            }
            rig.add_box(at(0.0, 0.5, -70.0), Vec3::new(400.0, 9.0, 20.0), bank);
            rig.even_sky(sky);
        };
        let (Some(mut wet), Some(mut dry)) = (Rig::new(), Rig::new()) else {
            return;
        };
        build(&mut wet);
        build(&mut dry);
        wet.env.set_water_look(LAKE, Some(mirror()));
        wet.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        let from = |up: f64| {
            let eye = at(1.0, up * 1.7, 0.0);
            View::perspective(ViewId(0), eye, 0.9, 640, 360).looking_at(at(0.0, up * 0.4, -30.0))
        };
        let view = from(1.0);
        let got = wet.settle(&view);
        let want = dry.settle(&from(-1.0));
        // The deck's light where it is not mirrored; the bank, and how much of it is there.
        let (mut wrong, mut banks, mut right) = (0, 0, 0);
        for i in 0..got.hdr.len() {
            if seen_at(&view, &got, i).is_none_or(|p| (1.7 + p[1]).abs() > 2e-3) {
                continue;
            }
            let (x, y) = (i as u32 % view.width, i as u32 / view.width);
            let there = want.hdr[((view.height - 1 - y) * view.width + x) as usize];
            let fit = env_brdf([WATER_F0; 3], mirror().roughness, -pixel_dir(&view, i).y);
            let here = [0, 1, 2].map(|c| got.hdr[i][c] / fit[c]);
            let is = |light: [f32; 3], what: [f32; 3]| {
                (0..3).map(|c| (light[c] - what[c]).abs()).sum::<f32>() < 250.0
            };
            let there = [there[0], there[1], there[2]];
            wrong += u32::from(is(here, deck) && !is(there, deck));
            banks += u32::from(is(there, bank));
            right += u32::from(is(there, bank) && is(here, bank));
        }
        println!("{name}: {wrong} pixels of a false deck, the bank at {right} of {banks}");
        assert!(banks > 5_000, "{name}: {banks}");
        assert!(wrong <= 150, "{name}: {wrong}");
        assert!(
            f64::from(right) >= 0.95 * f64::from(banks),
            "{name}: {right} of {banks}"
        );
    }
}

/// A bulb a few pixels wide leaves no single white pixels in rippled water, where its lamp's glint
/// is drawn by lighting. A lit window keeps its light.
#[test]
fn small_lamps_do_not_sparkle() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([200.0; 3]);
    let dark = rig.glowing([20.0; 3]);
    rig.add_box(at(0.0, 3.0, -75.0), Vec3::new(300.0, 7.0, 30.0), dark);
    let pane = rig.glowing([3_000.0; 3]);
    rig.add_box(at(12.0, 3.4, -59.9), Vec3::new(1.2, 1.2, 0.1), pane);
    let view = |step: u32| {
        let s = 0.06 * f64::from(step);
        let eye = at(1.0 + s, 1.7, 2.0 - s);
        View::perspective(ViewId(0), eye, 0.9, 960, 540).looking_at(at(s, 0.2, -30.0))
    };
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    // The window in still water, at its middle, and in ripples, its brightest.
    rig.env.set_water_look(LAKE, Some(mirror()));
    let still = rig.settle(&view(0));
    let middle = pixel_of(&view(0), [12.0, -3.4, -59.85]).map(|v| v.round() as usize);
    let i = middle[1] * 960 + middle[0];
    let fit = env_brdf([WATER_F0; 3], mirror().roughness, -pixel_dir(&view(0), i).y)[1];
    let kept = still.hdr[i][1] / (fit * 3_000.0);
    println!("{kept:.3} of the window's light");
    assert!((kept - 1.0).abs() <= 0.05, "{kept}");

    let brightest = |rig: &mut Rig| {
        let mut most = 0.0f32;
        for step in 0..6 {
            let view = view(step);
            let frame = rig.settle(&view);
            for i in 0..frame.hdr.len() {
                let wet = seen_at(&view, &frame, i).is_some_and(|p| (1.7 + p[1]).abs() < 2e-3);
                most = most.max(if wet { luma(frame.hdr[i]) } else { 0.0 });
            }
        }
        most
    };
    rig.env.set_water_look(LAKE, Some(WaterLook::lake()));
    let windows = brightest(&mut rig);
    let bulb = rig.glowing([40_000.0; 3]);
    for x in [-24.0, -8.0, 8.0, 24.0] {
        rig.add_box(at(x, 4.2, -37.0), Vec3::ONE * 0.15, bulb);
    }
    let both = brightest(&mut rig);
    println!("at most {windows:.0} nits with the window, {both:.0} with the bulbs too");
    assert!(windows > 500.0, "{windows}");
    assert!(both <= 1.1 * windows, "{both} for {windows}");
}

/// The scene leaves the mirror between the roughnesses 0.25 and 0.4, in a straight line.
#[test]
fn rough_water_lets_the_scene_go() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let glow = rig.glowing([1_000.0; 3]);
    rig.add_box(at(0.0, 10.0, -21.0), Vec3::new(200.0, 40.0, 2.0), glow);
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let view = camera(at(0.0, 4.0, 0.0), at(0.0, 2.0, -20.0));
    let i = {
        let p = pixel_of(&view, [0.0, 0.0, -14.0]).map(|v| v.round() as usize);
        p[1] * view.width as usize + p[0]
    };
    for (roughness, want) in [
        (0.2, 1.0),
        (0.25, 1.0),
        (0.325, 0.5),
        (0.37, 0.2),
        (0.4, 0.0),
    ] {
        let look = WaterLook {
            roughness,
            ..mirror()
        };
        rig.env.set_water_look(LAKE, Some(look));
        let got = rig.settle(&view).hdr[i][1];
        let fit = env_brdf([WATER_F0; 3], roughness, -pixel_dir(&view, i).y)[1];
        let share = got / (fit * 1_000.0);
        println!("at {roughness}: {share:.3} of the scene, {want} wanted");
        assert!((share - want).abs() <= 0.02, "{roughness}: {share}");
    }
}

/// One jitter in every frame, so that nothing but the pattern changes.
struct Jitter;

impl RenderFeature for Jitter {
    fn name(&self) -> &'static str {
        "test.jitter"
    }

    fn jitter(&mut self, _view: &View, _frame: u64) -> Option<[f32; 2]> {
        Some([0.01, 0.0])
    }

    fn build(&mut self, _: &View, _: &mut RenderGraph, _: &BuildContext<'_>) {}
}

/// The places rough water takes the image from make a grain. Without temporal anti-aliasing it
/// stands still. With it, which the view's jitter tells, it is another each frame and evens out.
#[test]
fn the_grain_changes_only_for_temporal_anti_aliasing() {
    let frames = |features: Vec<Box<dyn RenderFeature>>| {
        let mut rig = Rig::with(features)?;
        rig.even_sky([1_000.0; 3]);
        let dark = rig.glowing([0.0; 3]);
        rig.add_box(at(0.0, 1.0, -31.0), Vec3::new(200.0, 5.0, 2.0), dark);
        let look = WaterLook {
            roughness: 0.2,
            ..mirror()
        };
        rig.env.set_water_look(LAKE, Some(look));
        rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        let view = camera(at(0.0, 3.0, 0.0), at(0.0, 0.0, -12.0));
        rig.settle(&view);
        let green = |c: &[f32; 4]| c[1];
        let frames = (0..16).map(|_| {
            rig.frame(std::slice::from_ref(&view));
            rig.read(view.id).hdr.iter().map(green).collect()
        });
        Some(frames.collect::<Vec<Vec<f32>>>())
    };
    let (Some(still), Some(moving)) = (frames(Vec::new()), frames(vec![Box::new(Jitter)])) else {
        return;
    };
    // The rows where the box and the sky over it are in the water, but for the darkest. Lighting
    // still settles by a last bit or two.
    let rows = 36..64;
    let pixels = rows.start * SIZE as usize..rows.end * SIZE as usize;
    let change = |frames: &[Vec<f32>]| {
        let mut most = 0.0f32;
        for i in pixels.clone() {
            for pair in frames.windows(2).filter(|_| still[0][i] > 5.0) {
                most = most.max((pair[1][i] / pair[0][i] - 1.0).abs());
            }
        }
        most
    };
    let changes = [change(&still), change(&moving)];
    // How far off its row's mean a pixel is: the scene is all but the same along a row's middle.
    let grain = |frame: &[f32]| {
        let rows = frame[pixels.clone()].chunks(SIZE as usize);
        mean(rows.map(|row| {
            let middle = &row[56..72];
            let level = mean(middle.iter().copied());
            mean(middle.iter().map(|v| (v - level).abs())) / level
        }))
    };
    let one = grain(&moving[0]);
    let all: Vec<f32> = (0..moving[0].len())
        .map(|i| mean(moving.iter().map(|frame| frame[i])))
        .collect();
    let all = grain(&all);
    println!("from a frame to the next a pixel changes by {changes:?}, without and with it");
    println!("the grain is {one:.4} in a frame and {all:.4} in the mean of 16");
    assert!(changes[0] <= 0.003 && changes[1] > 0.02, "{changes:?}");
    assert!(one > 0.01 && all <= 0.4 * one, "{all} for {one}");
}

/// The sun's cascades darken the light in the water at `medium` and `high`; `low` leaves them out.
#[test]
fn a_phones_lake_has_no_shadow_in_it() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let black = rig.glowing([0.0; 3]);
    rig.add_box(at(0.0, -6.0, 0.0), Vec3::new(200.0, 2.0, 200.0), black);
    // A roof over a part of the water that is seen past its side.
    rig.add_box(at(-3.0, 3.0, 0.0), Vec3::new(5.0, 0.2, 5.0), black);
    let sun = LightDesc::directional(Vec3::new(0.7, -0.7, 0.0).normalize_or_zero(), 50_000.0);
    rig.lighting.set_light(1, sun.with_shadows(true));
    let milk = WaterLook {
        absorption_per_m: [0.5; 3],
        scattering_per_m: [1.0; 3],
        ..still(WaterLook::lake())
    };
    rig.env.set_water_look(LAKE, Some(milk));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let view = down_from(1.0, 14.0, 0.0);
    let light = |frame: &Frame, x: f64| {
        let p = pixel_of(&view, [x, 0.0, 0.0]).map(|v| v.round() as usize);
        frame.hdr[p[1] * view.width as usize + p[0]][1]
    };
    let shares = ["low", "medium", "high"].map(|quality| {
        rig.quality(quality);
        let frame = rig.settle(&view);
        // Under the sun's way through the roof, 3 m on, and out of it.
        light(&frame, 1.0) / light(&frame, 5.5)
    });
    println!("in the shadow, of the light out of it: {shares:?} at low, medium and high");
    assert!((shares[0] - 1.0).abs() <= 0.02, "{shares:?}");
    assert!(shares[1] < 0.3 && shares[2] < 0.3, "{shares:?}");
}

#[test]
fn the_sea_mirrors_no_scene() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0, 700.0, 900.0]);
    let glow = rig.glowing([5_000.0; 3]);
    rig.add_box(at(0.0, 3.0, -21.0), Vec3::new(4.0, 6.0, 2.0), glow);
    let wind = OceanWind {
        direction: Vec2::new(0.8, 0.6),
        speed_mps: 4.0,
    };
    let mut sea = world([(LAKE, WaterBody::new(WaterShape::Ocean))]);
    sea.set_ocean(OceanSettings::wind_sea(0.0, 5, wind), 0, 0)
        .unwrap();
    rig.env.draw_water(&sea, TICK, 0.0);
    let view = camera(at(0.0, 4.0, 0.0), at(0.5, 0.0, -14.0));
    let [medium, high] = ["medium", "high"].map(|quality| {
        rig.quality(quality);
        rig.settle(&view).bytes
    });
    assert!(medium == high);
}

/// On a phone the way to a flat bed is exact however low the look, and the copy of the scene is
/// held to the water's part of the picture, which no pixel of the water shows.
#[test]
fn a_phones_lake_is_still_a_lake() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("low");
    let glow = rig.glowing([1_000.0; 3]);
    rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(300.0, 2.0, 300.0), glow);
    let ruler = ruler();
    let look = WaterLook {
        absorption_per_m: ruler.absorption_per_m,
        scattering_per_m: ruler.scattering_per_m,
        ..still(WaterLook::lake())
    };
    rig.env.set_water_look(LAKE, Some(look));
    rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 0.0, -4.0));
    let frame = rig.settle(&view);
    let (mut checked, mut worst) = (0, 0.0f64);
    for i in 0..frame.hdr.len() {
        let d = pixel_dir(&view, i);
        if d.y > -0.1 {
            continue;
        }
        let want = -1.0 / bent_down(d)[1];
        checked += 1;
        worst = worst.max((ruled(frame.hdr[i]) / want - 1.0).abs());
    }
    println!(
        "{checked} pixels, the way through off by at most {:.2}%",
        100.0 * worst
    );
    assert!(checked > 5_000 && worst <= 0.02, "{checked}, {worst}");

    // One lake in the middle, then with ponds that take the rectangle to the picture's corners.
    let view = down_from(0.0, 60.0, 0.0);
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    // 5 m over the ground there, so that they show.
    let ponds = corners.iter().enumerate().map(|(i, [x, z])| {
        let pond = WaterBody::pool(square(x * 26.0, z * 26.0, 3.0), 8.0, 1.0);
        (WaterBodyId(10 + i as u32), pond)
    });
    let lake = || (LAKE, WaterBody::lake(square(0.0, 0.0, 14.0), 0.0, 3.0));
    let one = world([lake()]);
    let many = world(std::iter::once(lake()).chain(ponds));
    // Each from its first frame, so that both have the same noise.
    let [alone, among] = [one, many].map(|water| {
        let mut rig = Rig::new().expect("a device");
        rig.quality("low");
        valley(&mut rig);
        let sky = SkyBrightness::Hemispheres {
            upper: [2_600.0, 4_300.0, 7_600.0],
            lower: [1_300.0; 3],
        };
        rig.env.set_sky(AnalyticSky {
            brightness: sky,
            ambient: Some(sky),
            ..AnalyticSky::default()
        });
        rig.env.draw_water(&water, TICK, 0.0);
        rig.settle(&view)
    });
    let (mut wet, mut ponds) = (0, 0);
    for i in 0..alone.hdr.len() {
        let height = |frame: &Frame| seen_at(&view, frame, i).map(|p| 60.0 + p[1]);
        ponds += u32::from(height(&among).is_some_and(|h| (h - 8.0).abs() < 1e-3));
        let on = on_level(&view, i, 0.0).is_some_and(|p| p.iter().all(|v| v.abs() < 13.9));
        if on && height(&alone).is_some_and(|h| h.abs() < 1e-3) {
            wet += 1;
            assert_eq!(alone.hdr[i], among.hdr[i], "pixel {i}");
        }
    }
    println!("{wet} pixels of the lake are the same bits, {ponds} are ponds");
    assert!(wet > 1_000 && ponds > 50);
}

// ----- in a valley -----

/// The height of a hollow about 90 m by 60 m whose shore is pushed in and out, in rising ground.
fn hollow(x: f64, z: f64) -> f64 {
    let a = z.atan2(x);
    let shore = 1.0 + 0.10 * (3.0 * a + 0.6).sin() + 0.06 * (5.0 * a + 2.0).sin();
    let r = (x / 45.0).hypot(z / 30.0) * shore;
    let bowl = 3.2 * (r * r - 1.0);
    let bowl = if bowl > 0.0 {
        5.0 * (bowl / 6.0).tanh()
    } else {
        bowl
    };
    bowl + 0.10 * (0.9 * x + 0.4 * z).sin() * (0.7 * z - 0.2 * x).cos()
}

/// The hollow as a mesh of 60 cm squares: `sand` below 40 cm over the water, `grass` above.
fn add_hollow(rig: &mut Rig, sand: MaterialId, grass: MaterialId) {
    const SIDE: u32 = 300;
    let place = |i: u32| 0.6 * (f64::from(i) - 0.5 * f64::from(SIDE));
    let (mut points, mut normals) = (Vec::new(), Vec::new());
    for (i, j) in (0..=SIDE).flat_map(|j| (0..=SIDE).map(move |i| (i, j))) {
        let (x, z) = (place(i), place(j));
        points.push([x as f32, hollow(x, z) as f32, z as f32]);
        let slope = [
            hollow(x + 0.1, z) - hollow(x - 0.1, z),
            hollow(x, z + 0.1) - hollow(x, z - 0.1),
        ];
        let n = Vec3::new(-slope[0] as f32, 0.2, -slope[1] as f32).normalize_or_zero();
        normals.push([n.x, n.y, n.z]);
    }
    let mut parts = [Vec::new(), Vec::new()];
    for (i, j) in (0..SIDE).flat_map(|j| (0..SIDE).map(move |i| (i, j))) {
        let a = j * (SIDE + 1) + i;
        let b = a + SIDE + 1;
        for t in [[a, b, a + 1], [a + 1, b, b + 1]] {
            let height = t.map(|v| points[v as usize][1]).iter().sum::<f32>() / 3.0;
            parts[usize::from(height > 0.4)].extend(t);
        }
    }
    let device = rig.r.device().clone();
    for (indices, material) in parts.into_iter().zip([sand, grass]) {
        let mut mesh = MeshData::new(points.clone(), indices);
        mesh.normals = normals.clone();
        let meshes = rig.r.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &mesh).expect("mesh");
        let geometry = meshes.single(mesh).expect("geometry");
        let mut desc = InstanceDesc::new(geometry, at(0.0, 0.0, 0.0));
        desc.material = material;
        rig.r.scene_mut().spawn(desc).expect("the ground");
    }
}

/// A lake in the hollow, its outline well past its shore: the ground cuts it.
fn hollow_lake() -> WaterWorld {
    let outline = (0..48)
        .map(|i| f64::from(i) / 48.0 * std::f64::consts::TAU)
        .map(|a| [62.0 * a.cos(), 44.0 * a.sin()])
        .collect();
    world([(LAKE, WaterBody::lake(outline, 0.0, 3.2))])
}

/// The hollow by day or night, with a jetty and a few rocks.
fn valley(rig: &mut Rig) {
    let mut matt = |base_color: [f32; 3]| {
        let [r, g, b] = base_color;
        rig.material(MaterialParams {
            base_color: [r, g, b, 1.0],
            roughness: 0.95,
            ..MaterialParams::default()
        })
    };
    let sand = matt([0.36, 0.29, 0.18]);
    let grass = matt([0.09, 0.15, 0.045]);
    let wood = matt([0.22, 0.13, 0.07]);
    let rock = matt([0.2, 0.19, 0.18]);
    add_hollow(rig, sand, grass);
    for i in 0..6 {
        let z = 28.0 - 2.0 * f64::from(i);
        rig.add_box(at(-14.0, 0.55, z), Vec3::new(1.6, 0.12, 1.9), wood);
        for side in [-0.7, 0.7] {
            let post = at(-14.0 + side, -0.7, z);
            rig.add_box(post, Vec3::new(0.16, 2.6, 0.16), wood);
        }
    }
    for (x, z, size) in [(-1.5, 26.0, 1.4f32), (-4.2, 25.2, 0.7), (-3.0, -25.0, 2.5)] {
        let axis = Vec3::new(0.3, 0.9, 0.2).normalize_or_zero();
        let turn = Quat::from_axis_angle(axis, size);
        let place = at(x, hollow(x, z) + 0.3 * f64::from(size), z);
        rig.add_turned_box(place, Vec3::ONE * size, turn, rock);
    }
}

/// As the camera turns, the bent look at the water by the picture's edge leaves the picture
/// before it meets the bed (ENV-36's known miss). How long the way is there is a guess, but it
/// changes little from a pixel to the next, so no line shows.
#[test]
fn no_line_shows_where_the_bent_look_leaves_the_view() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // Without the glowing shore mirrored in it: the light is to tell the way through the water.
    rig.quality("medium");
    let glow = rig.glowing([1_000.0; 3]);
    add_hollow(&mut rig, glow, glow);
    let ruler = ruler();
    let look = WaterLook {
        absorption_per_m: ruler.absorption_per_m,
        scattering_per_m: ruler.scattering_per_m,
        ..still(WaterLook::lake())
    };
    rig.env.set_water_look(LAKE, Some(look));
    rig.env.draw_water(&hollow_lake(), TICK, 0.0);
    let (mut worst, mut checked) = ((0.0f64, String::new()), 0);
    for (up, height) in [("standing", 1.7), ("6 m up", 6.0)] {
        let (mut wrong, mut wet) = (0, 0);
        for turn in -6..=6 {
            let a = 0.2 * f64::from(turn);
            let eye = at(2.0, hollow(2.0, 31.0) + height, 31.0);
            let target = at(2.0 + 31.0 * a.sin(), 0.0, 31.0 - 31.0 * a.cos());
            let view = View::perspective(ViewId(0), eye, 0.9, 640, 360).looking_at(target);
            let frame = rig.settle(&view);
            // How far off the way at a pixel is, as a logarithm, and the way.
            let off = |i: usize| {
                let p = seen_at(&view, &frame, i)?;
                let mut q = [eye.0.x + p[0], eye.0.y + p[1], eye.0.z + p[2]];
                if q[1].abs() > 0.01 || hollow(q[0], q[2]) > -0.4 {
                    return None;
                }
                let t = bent_down(pixel_dir(&view, i));
                let mut exact = 0.0;
                while hollow(q[0], q[2]) < q[1] && exact < 40.0 {
                    exact += 0.02;
                    q = [0, 1, 2].map(|c| q[c] + 0.02 * t[c]);
                }
                Some(((ruled(frame.hdr[i]) / exact).ln(), exact))
            };
            // The lower part, where the bent look may leave the view: a third of the way down
            // from the horizon and on.
            let width = view.width as usize;
            let offs: Vec<_> = (width * 220..width * 360).map(off).collect();
            for (i, here) in offs.iter().enumerate() {
                let Some((here, exact)) = here else {
                    continue;
                };
                wet += 1;
                wrong += u32::from(here.abs() > 0.1);
                let beside = offs.get(i + 1).filter(|_| (i + 1) % width > 0);
                for (next, _) in [beside, offs.get(i + width)]
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    checked += 1;
                    let step = (here - next).abs();
                    if step > worst.0 {
                        let at = [i % width, 220 + i / width];
                        worst = (step, format!("{up}, turn {turn}, {at:?}, {exact:.2} m"));
                    }
                }
            }
        }
        let share = 100.0 * f64::from(wrong) / f64::from(wet);
        println!("{up}: the way is over 10% wrong at {share:.1}% of the lower water");
    }
    println!("of {checked} neighbours the most apart in how far off they are: {worst:?}");
    assert!(checked > 500_000, "{checked}");
    assert!(worst.0 <= 0.06, "{worst:?}");
}

/// With the eye turned along the shore of a pond with a level floor, the look at one lower corner
/// leaves the picture over the floor and meets the near side, which only the rest of the picture
/// shows.
#[test]
fn a_side_out_of_the_picture_is_still_found() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // Without the glowing bed mirrored in it: the light is to tell the way through the water.
    rig.quality("medium");
    let pond = Basin::pond(200.0, 3.0, 6.0);
    let glow = rig.glowing([1_000.0; 3]);
    pond.build(&mut rig, glow);
    let ruler = ruler();
    let look = WaterLook {
        absorption_per_m: ruler.absorption_per_m,
        scattering_per_m: ruler.scattering_per_m,
        ..still(WaterLook::lake())
    };
    rig.env.set_water_look(LAKE, Some(look));
    let lake = WaterBody::lake(square(0.0, 0.0, 130.0), 0.0, 6.0);
    rig.env.draw_water(&world([(LAKE, lake)]), TICK, 0.0);
    for (up, degrees) in [(1.7, 20.0f64), (1.7, 35.0), (1.7, 50.0), (6.0, 35.0)] {
        let a = degrees.to_radians();
        let target = at(100.0 * a.sin(), 0.0, 100.0 - 100.0 * a.cos());
        let view =
            View::perspective(ViewId(0), at(0.0, up, 100.0), 0.9, 640, 360).looking_at(target);
        let frame = rig.settle(&view);
        let (mut wet, mut wrong) = (0, 0);
        for i in 0..frame.hdr.len() {
            let Some(p) = seen_at(&view, &frame, i) else {
                continue;
            };
            let q = [p[0], up + p[1], 100.0 + p[2]];
            if q[1].abs() > 0.01 || pond.bed(q[0], q[2]) > -0.1 {
                continue;
            }
            let exact = pond.reach(q, bent_down(pixel_dir(&view, i)));
            wet += 1;
            wrong += u32::from((ruled(frame.hdr[i]) / exact - 1.0).abs() > 0.1);
        }
        let share = 100.0 * f64::from(wrong) / f64::from(wet);
        println!("{up} m up, turned {degrees}: {share:.2}% of {wet} pixels over 10% wrong");
        assert!(wet > 50_000 && share <= 0.5, "{wet}, {share}");
    }
}

/// What lies at the picture's lower edge is not drawn out up the picture, though looks from well
/// above it would meet the bed below the edge.
#[test]
fn the_edge_of_the_picture_does_not_smear() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let clear = WaterLook {
        absorption_per_m: [0.0; 3],
        scattering_per_m: [0.0; 3],
        ..still(WaterLook::lake())
    };
    rig.env.set_water_look(LAKE, Some(clear));
    let dark = rig.glowing([10.0; 3]);
    rig.add_box(at(0.0, -2.5, 0.0), Vec3::new(80.0, 2.0, 80.0), dark);
    let bright = rig.glowing([1_000.0; 3]);
    rig.add_box(at(0.0, -1.5, -5.0), Vec3::new(80.0, 0.02, 0.15), bright);
    // The camera tilts up, so that the bar on the bed goes out at the lower edge.
    let mut most = [0; 2];
    for tilt in 0..12 {
        let target = at(0.0, 0.9 + 0.03 * f64::from(tilt), -5.0);
        let view = View::perspective(ViewId(0), at(0.0, 1.7, 0.0), 0.9, 96, 360).looking_at(target);
        let rows = |rig: &mut Rig| {
            let frame = rig.settle(&view);
            let column = (0..360).map(|y| frame.hdr[(y * view.width + 48) as usize]);
            column.filter(|c| luma(*c) > 100.0).count()
        };
        rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        most[0] = most[0].max(rows(&mut rig));
        rig.env.stop_drawing_water();
        most[1] = most[1].max(rows(&mut rig));
    }
    println!(
        "the bar covers at most {} rows, and {} without water",
        most[0], most[1]
    );
    assert!(most[1] > 2 && most[0] <= 4 * most[1], "{most:?}");
}

/// The guide's example (`docs/guide/water.md`), as it is written there.
#[test]
fn the_guides_lake_draws() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    let env = rig.env.clone();
    let (tick, alpha) = (1_200u64, 0.25);
    let example = || -> Result<(), euc_env_water::WaterError> {
        let outline = vec![
            [-30.0, -20.0],
            [10.0, -30.0],
            [35.0, 0.0],
            [15.0, 25.0],
            [-25.0, 20.0],
        ];
        let mut water = WaterWorld::new(60)?;
        water.insert(LAKE, WaterBody::lake(outline, 1.5, 3.0))?;
        env.set_water_look(LAKE, Some(WaterLook::tinted([0.10, 0.16, 0.12], 2.5)));
        water.set_level(LAKE, 3.0, tick, 20 * 60)?;
        env.draw_water(&water, tick, alpha);
        Ok(())
    };
    example().expect("the guide's lake");
    let view = down_from(0.0, 10.0, 0.0);
    let frame = rig.settle(&view);
    let p = seen_at(&view, &frame, centre(&view)).expect("a lake");
    assert!((10.0 + p[1] - 1.5).abs() < 1e-3, "{p:?}");
    assert_eq!(rig.env.undrawn_water(), Vec::new());
}

// ----- the pictures -----

#[test]
fn lake_day_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("medium");
    // The plain sky every game has: no atmosphere, no captured cubemap.
    let to_sun = Vec3::new(0.62, 0.55, -0.56).normalize_or_zero();
    let day = SkyBrightness::Hemispheres {
        upper: [2_600.0, 4_300.0, 7_600.0],
        lower: [1_300.0, 1_400.0, 1_300.0],
    };
    rig.env.set_sky(AnalyticSky {
        brightness: day,
        ambient: Some(day),
        ..AnalyticSky::default()
    });
    let mut sun = LightDesc::directional(to_sun * -1.0, 75_000.0);
    sun.color = [1.05, 0.99, 0.90];
    rig.lighting.set_light(1, sun);
    valley(&mut rig);
    rig.env.draw_water(&hollow_lake(), TICK, 0.0);
    let eye = at(1.0, hollow(1.0, 32.5) + 1.7, 32.5);
    let view = shot_from(eye, at(-12.0, -0.9, 19.0));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 5_000.0);
    against_golden(rig.r.device(), "lake_day", &image);
}

#[test]
fn lake_lamps_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("medium");
    let night = SkyBrightness::Hemispheres {
        upper: [0.010, 0.016, 0.034],
        lower: [0.004, 0.005, 0.007],
    };
    rig.env.set_sky(AnalyticSky {
        brightness: night,
        ambient: Some(night),
        sun_disc: false,
        ..AnalyticSky::default()
    });
    valley(&mut rig);
    // One at the end of the jetty, two on the far shore; each reaches the water by the eye.
    let iron = rig.material(MaterialParams {
        base_color: [0.03, 0.03, 0.03, 1.0],
        ..MaterialParams::default()
    });
    for (key, (x, z, color)) in [
        (-14.0, 17.0, [1.0, 0.62, 0.28]),
        (3.0, -30.5, [1.0, 0.70, 0.38]),
        (17.0, -27.0, [0.55, 0.85, 1.0]),
    ]
    .into_iter()
    .enumerate()
    {
        let foot = hollow(x, z).max(0.6);
        rig.add_box(at(x, foot + 1.4, z), Vec3::new(0.1, 2.8, 0.1), iron);
        let bulb = rig.glowing(color.map(|c| 60.0 * c));
        rig.add_box(at(x, foot + 2.95, z), Vec3::new(0.3, 0.3, 0.3), bulb);
        let mut lamp = LightDesc::point(at(x, foot + 2.95, z), 900.0, 90.0);
        lamp.color = color;
        rig.lighting.set_light(key as u64 + 1, lamp);
    }
    rig.env.draw_water(&hollow_lake(), TICK, 0.0);
    let eye = at(1.0, hollow(1.0, 32.5) + 1.7, 32.5);
    let view = shot_from(eye, at(-4.5, -0.6, 10.0));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 0.05);
    against_golden(rig.r.device(), "lake_lamps", &image);
}

/// A house with lit windows, trees and a post on the hollow's far bank, at dusk.
fn far_shore(rig: &mut Rig) {
    let dusk = SkyBrightness::Hemispheres {
        upper: [22.0, 30.0, 52.0],
        lower: [7.0, 7.5, 8.0],
    };
    rig.env.set_sky(AnalyticSky {
        brightness: dusk,
        ambient: Some(dusk),
        sun_disc: false,
        ..AnalyticSky::default()
    });
    valley(rig);
    let mut matt = |base_color: [f32; 3]| {
        let [r, g, b] = base_color;
        rig.material(MaterialParams {
            base_color: [r, g, b, 1.0],
            roughness: 0.95,
            ..MaterialParams::default()
        })
    };
    let wall = matt([0.42, 0.34, 0.26]);
    let roof = matt([0.20, 0.06, 0.04]);
    let bark = matt([0.10, 0.07, 0.05]);
    let leaf = matt([0.03, 0.07, 0.025]);
    let window = rig.glowing([95.0, 58.0, 22.0]);
    // The house, its front to the water.
    let (x, z) = (5.0, -36.0);
    let foot = hollow(x, z) - 0.3;
    rig.add_box(at(x, foot + 1.9, z), Vec3::new(9.0, 3.8, 5.0), wall);
    let tilt = |a: f32| Quat::from_axis_angle(Vec3::X, a);
    for (side, a) in [(1.35, 0.6), (-1.35, -0.6)] {
        let slab = at(x, foot + 4.5, z + side);
        rig.add_turned_box(slab, Vec3::new(9.8, 0.2, 3.6), tilt(a), roof);
    }
    for i in [-3.0, -1.0, 3.0] {
        let pane = at(x + i, foot + 2.1, z + 2.5);
        rig.add_box(pane, Vec3::new(1.0, 1.2, 0.1), window);
    }
    rig.add_box(
        at(x + 1.0, foot + 1.3, z + 2.5),
        Vec3::new(1.0, 2.2, 0.1),
        roof,
    );
    // Firs: a trunk, and boxes turned on it that get smaller.
    for (x, z, tall) in [
        (-5.0, -37.0, 8.5),
        (-9.5, -35.5, 6.5),
        (-13.0, -38.0, 9.5),
        (15.0, -34.0, 7.5),
        (19.5, -35.0, 9.0),
        (-22.0, -31.0, 7.0),
        (27.0, -30.0, 6.5),
    ] {
        let foot = hollow(x, z) - 0.2;
        rig.add_box(
            at(x, foot + 0.4 * tall, z),
            Vec3::new(0.35, 0.8 * tall as f32, 0.35),
            bark,
        );
        for i in 0..5 {
            let up = 0.22 + 0.17 * f64::from(i);
            let wide = 0.42 * tall as f32 * (1.0 - 0.18 * i as f32);
            let turn = Quat::from_axis_angle(Vec3::Y, 0.7 * i as f32 + x as f32);
            let layer = Vec3::new(wide, 0.16 * tall as f32, wide);
            rig.add_turned_box(at(x, foot + up * tall, z), layer, turn, leaf);
        }
    }
}

#[test]
fn lake_far_shore_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("high");
    far_shore(&mut rig);
    let look = WaterLook {
        ripples: Ripples {
            slope: 0.02,
            ..WaterLook::lake().ripples
        },
        ..WaterLook::lake()
    };
    rig.env.set_water_look(LAKE, Some(look));
    rig.env.draw_water(&hollow_lake(), TICK, 0.0);
    let view = shot_from(at(4.0, 2.6, 31.0), at(-2.5, 0.0, 0.0));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 18.0);
    against_golden(rig.r.device(), "lake_far_shore", &image);
}

/// From under water, past the angle where the surface mirrors, it shows the water's own colour
/// instead of black: `WaterLook::underside`.
#[test]
fn the_underside_of_water_has_its_own_colour() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([3_000.0, 4_000.0, 6_000.0]);
    let sun = Vec3::new(-0.3, -0.8, 0.5).normalize_or_zero();
    rig.lighting
        .set_light(1, LightDesc::directional(sun, 80_000.0));
    // Looking a little up, well outside the window the sky shows through.
    let view = camera(at(5.0, -2.0, 5.0), at(5.0, -1.0, 2.0));
    let i = centre(&view);
    assert!((0.1..0.6).contains(&pixel_dir(&view, i).y));
    let mut seen = |underside: f32| {
        let look = WaterLook {
            underside,
            ..still(WaterLook::lake())
        };
        rig.env.set_water_look(LAKE, Some(look));
        rig.env.draw_water(&wide_lake(0.0), TICK, 0.0);
        rig.settle(&view).hdr[i]
    };
    let [none, some, twice] = [0.0, 0.1, 0.2].map(&mut seen);
    println!("underside 0: {none:?}, 0.1: {some:?}, 0.2: {twice:?}");
    for c in 0..3 {
        assert!(some[c] > none[c] + 50.0, "channel {c}");
        let (one, two) = (some[c] - none[c], twice[c] - none[c]);
        assert!(
            (two / one - 2.0).abs() < 0.05,
            "channel {c} is in proportion"
        );
    }
    // The lake's scattering is greener than it is red.
    assert!(some[1] - none[1] > some[0] - none[0]);
}

/// ENV-45: water writes no instance id, so the bed's share of the fog must not show through it.
#[test]
fn water_over_a_clear_bed_takes_all_of_the_fog() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let bed = rig.r.scene_mut().add_material(MaterialParams::default());
    rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(400.0, 2.0, 400.0), bed);
    rig.env.set_sky(AnalyticSky::default());
    rig.env.set_fog(FogSettings {
        height_fog: HeightFog {
            density: 0.2,
            height: 0.0,
        },
        ..FogSettings::default()
    });
    let view = camera(at(0.0, 10.0, 0.0), at(0.0, 0.0, -30.0));
    let i = centre(&view);
    let mut seen = |water: bool, share: f32| {
        rig.r.scene_mut().set_material_fog(bed, share).unwrap();
        let level_m = if water { 1.0 } else { -100.0 };
        rig.env.draw_water(&wide_lake(level_m), TICK, 0.0);
        rig.settle(&view).hdr[i]
    };
    let off = |a: [f32; 4], b: [f32; 4]| (a[2] / b[2] - 1.0).abs();
    let dry = off(seen(false, 0.0), seen(false, 1.0));
    assert!(dry > 0.15, "the bed itself is clear of the fog: {dry}");
    let wet = off(seen(true, 0.0), seen(true, 1.0));
    assert!(wet < 0.005, "the water over it is not: {wet}");
}

/// ENV-46: light by direction from a sky that has none is the flat pair's light, in what rough
/// surfaces reflect too, so nothing in it changes from one frame to the next.
#[test]
fn an_even_sky_lights_alike_from_everywhere() {
    let view = camera(at(0.0, 4.0, 9.0), at(0.0, 0.0, 0.0));
    let shot = |directional_ambient: bool| {
        let mut rig = Rig::new()?;
        rig.even_sky([1_000.0; 3]);
        let sky = rig.env.sky();
        rig.env.set_sky(AnalyticSky {
            directional_ambient,
            ..sky
        });
        let black = rig.material(MaterialParams {
            base_color: [0.0, 0.0, 0.0, 1.0],
            ..MaterialParams::default()
        });
        rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(60.0, 2.0, 60.0), black);
        rig.settle(&view);
        rig.frame(std::slice::from_ref(&view));
        let before = rig.read(view.id);
        assert_eq!(rig.lighting.sky_sh().is_some(), directional_ambient);
        rig.frame(std::slice::from_ref(&view));
        Some([before, rig.read(view.id)])
    };
    let Some(flat) = shot(false) else {
        return;
    };
    let by_direction = shot(true).expect("a device");
    let worst = |a: &Frame, b: &Frame| {
        let ground = (0..a.hdr.len()).filter(|i| a.depth[*i] > 0.0);
        let off = ground.map(|i| (a.hdr[i][0] / b.hdr[i][0] - 1.0).abs());
        off.fold(0.0f32, f32::max)
    };
    let (moved, apart) = (
        worst(&by_direction[0], &by_direction[1]),
        worst(&by_direction[1], &flat[1]),
    );
    println!("from a frame to the next {moved:.5}, from the flat pair's light {apart:.5}");
    assert!(moved < 0.005 && apart < 0.005, "{moved} {apart}");
}
