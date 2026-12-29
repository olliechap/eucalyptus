//! GPU tests of the drawn rivers (ENV-08) on whatever adapter is present (lavapipe in CI): the
//! depth against `WaterQuery`, where a river is dry, what it runs into, how it stands with other
//! bodies, and what must not change without one. The strip, the current, and what the ripples do
//! over time are the unit tests of `src/river.rs` and `src/river_gpu.rs`. Each test returns early
//! without an adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test rivers golden` and review the PNGs.

mod common;

use common::*;

use euc_env_render::{
    AnalyticSky, Ripples, SkyBrightness, SkyGradient, WaterLook, OCEAN_COPY_PASS, WATER_PASS,
};
use euc_env_water::{
    OceanSettings, OceanWind, RiverPoint, RiverRock, RiverSection, WaterBody, WaterBodyId,
    WaterQuery, WaterShape, WaterWorld,
};
use euc_lighting::LightDesc;
use euc_math::{Quat, Vec2, Vec3, Vec4};
use euc_renderer::forward_light::twin::env_brdf;
use euc_renderer::{
    FrameReport, InstanceDesc, MaterialId, MaterialParams, MeshData, Projection, View, ViewId,
    VIEW_KEEP_FRAMES,
};

const RIVER: WaterBodyId = WaterBodyId(1);
const LAKE: WaterBodyId = WaterBodyId(2);
const TICK: u64 = 4_321;

// ----- the water -----

fn world(bodies: impl IntoIterator<Item = (WaterBodyId, WaterBody)>) -> WaterWorld {
    let mut world = WaterWorld::new(60).unwrap();
    for (id, body) in bodies {
        world.insert(id, body).unwrap();
    }
    world
}

/// A river through `[x, y, z]`, everywhere as wide, deep and quick.
fn river(points: &[[f64; 3]], width_m: f32, depth_m: f32, speed_mps: f32) -> WaterBody {
    let points = points.iter().map(|[x, y, z]| RiverPoint {
        pos: at(*x, *y, *z),
        width_m,
        depth_m,
        speed_mps,
    });
    WaterBody::new(WaterShape::River {
        points: points.collect(),
    })
}

fn sections(water: &WaterWorld, id: WaterBodyId) -> Vec<RiverSection> {
    let mut rivers = water.river_surfaces(TICK, 0.0);
    rivers.find(|r| r.id == id).unwrap().sections.to_vec()
}

/// 160 m of river 8 m wide along +x from `(-80, z)`, level at `y`.
fn straight(y: f64, z: f64, speed_mps: f32) -> WaterBody {
    river(
        &[[-80.0, y, z], [0.0, y, z], [80.0, y, z]],
        8.0,
        1.0,
        speed_mps,
    )
}

fn square(x: f64, z: f64, half: f64) -> Vec<[f64; 2]> {
    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
        .map(|[a, b]| [x + a * half, z + b * half])
        .to_vec()
}

/// Water without ripples that nothing comes back out of, so what is seen of it is reflected.
fn mirror() -> WaterLook {
    let look = WaterLook::river();
    WaterLook {
        absorption_per_m: [1e4; 3],
        scattering_per_m: [0.0; 3],
        ripples: Ripples {
            slope: 0.0,
            ..look.ripples
        },
        ..look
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

// ----- where it is -----

/// Down 1 in 10 through a bend twice as wide in radius as the river: still, risen, far out, and
/// fallen so that its banks are dry.
#[test]
fn the_drawn_river_is_the_queried_river() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let bend = |x: f64, z: f64| {
        let points: Vec<_> = (0..=20)
            .map(|i| (f64::from(i) - 10.0) * 0.14)
            .map(|a| {
                [
                    x + 16.0 * a.cos() - 16.0,
                    30.0 - 1.6 * a,
                    z + 16.0 * a.sin(),
                ]
            })
            .collect();
        world([(RIVER, river(&points, 8.0, 2.0, 1.5))])
    };
    for (name, rise_m, [x, z]) in [
        ("still", 0.0, [0.0; 2]),
        ("risen", 1.0, [0.0; 2]),
        ("fallen", -1.2, [0.0; 2]),
        ("90 km out", 0.37, [90_000.0, -45_000.0]),
    ] {
        let mut water = bend(x, z);
        if rise_m != 0.0 {
            // Half way there at the frame's moment, between two ticks.
            let twice = 2.0 * rise_m;
            water.set_rise(RIVER, twice, TICK - 15, 31).unwrap();
        }
        let alpha = 0.5;
        rig.env.draw_water(&water, TICK, alpha);
        let level = |p: [f64; 2]| {
            let at = |tick| Some(water.sample(at(p[0], 0.0, p[1]), tick)?.surface_height_m);
            Some((1.0 - alpha) * at(TICK)? + alpha * at(TICK + 1)?)
        };
        let middle = level([x, z]).expect("water");
        let (mut off, mut wet, mut dry) = (Vec::new(), 0, 0);
        for (eye, target) in [
            ([-7.0, 4.0, 1.0], [0.5, 0.0, -6.0]),
            ([0.0, 45.0, 1.0], [-3.0, 0.0, 0.0]),
            ([12.0, 7.0, 14.0], [-1.0, 0.0, -2.0]),
        ] {
            let place = |p: [f64; 3]| at(x + p[0], middle + p[1], z + p[2]);
            let view = camera(place(eye), place(target));
            let frame = rig.settle(&view);
            for i in 0..frame.depth.len() {
                if let Some(p) = seen_at(&view, &frame, i).filter(|p| length(*p) < 60.0) {
                    let eye = view.position.0;
                    let ground = [eye.x + p[0], eye.z + p[2]];
                    wet += 1;
                    if let Some(want) = level(ground) {
                        off.push((eye.y + p[1] - want).abs());
                        continue;
                    }
                    // Off the edge of the queried water by no more than a pixel.
                    let size =
                        1.4 * length(p) / f64::from(SIZE) / f64::from(-pixel_dir(&view, i).y);
                    let near = (0..16).any(|n| {
                        let a = f64::from(n) / 16.0 * std::f64::consts::TAU;
                        level([ground[0] + size * a.cos(), ground[1] + size * a.sin()]).is_some()
                    });
                    assert!(near, "{name}: water at {ground:?}, and none is there");
                }
            }
            // And none is missing: from above every queried point is drawn.
            if eye[1] > 40.0 {
                for i in 0..frame.depth.len() {
                    let d = pixel_dir(&view, i);
                    let eye = view.position.0;
                    let far = 45.0 / f64::from(-d.y);
                    let ground = [eye.x + f64::from(d.x) * far, eye.z + f64::from(d.z) * far];
                    // Well inside: the surface is up to 4 m off the middle's height.
                    let inside = (0..8).all(|n| {
                        let a = f64::from(n) / 8.0 * std::f64::consts::TAU;
                        level([ground[0] + 1.5 * a.cos(), ground[1] + 1.5 * a.sin()]).is_some()
                    });
                    if inside {
                        dry += u32::from(frame.depth[i] <= 0.0);
                    }
                }
            }
        }
        off.sort_by(f64::total_cmp);
        let (p99, most) = (off[off.len() * 99 / 100], off[off.len() - 1]);
        println!("{name}: {wet} pixels, {p99:.4} m off at p99, {most:.4} at most");
        assert!(wet > 5_000 && dry == 0, "{name}: {wet}, {dry} missing");
        assert!(p99 <= 0.15 && most <= 0.25, "{name}: {p99}, {most}");
    }
}

/// What a player sees move, against what a float does: the ripples in two pictures a fifteenth of
/// a second apart are the same ones, as far down the river as the current takes a float, on the
/// centre line and half way to the bank.
#[test]
fn the_ripples_run_as_a_float_does() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // Brighter toward the horizon, so that a leaning ripple shows.
    rig.env.set_sky(AnalyticSky {
        brightness: SkyBrightness::Hemispheres {
            upper: [1_000.0; 3],
            lower: [1_000.0; 3],
        },
        sun_disc: false,
        gradient: Some(SkyGradient {
            zenith: [0.1; 3],
            horizon: [4.0; 3],
            horizon_sun: [4.0; 3],
            glow: 0.0,
            ..SkyGradient::default()
        }),
        ..AnalyticSky::default()
    });
    let look = WaterLook {
        ripples: WaterLook::river().ripples,
        ..mirror()
    };
    rig.env.set_water_look(RIVER, Some(look));
    for (speed, half) in [(1.5f32, 2), (-1.0, 2), (0.4, 2)] {
        let water = world([(RIVER, straight(0.0, 0.0, speed))]);
        // One copy of the ripples is all there is half way through its time.
        let period = 0.6 * 4.0 / f64::from(speed.abs());
        let middle = ((800.5 * period) * 60.0).round() as u64;
        for z in [0.0, 2.0] {
            // Across the river and not straight down, where a ripple is as bright whichever way it
            // leans, and the pattern would stay with the picture's middle.
            let mut view = camera(at(0.0, 3.0, z + 3.0), at(0.0, 0.0, z));
            (view.width, view.height) = (256, 256);
            let [before, after] = [middle - half, middle + half].map(|tick| {
                rig.env.draw_water(&water, tick, 0.0);
                rig.settle(&view)
            });
            let light = |frame: &Frame, x: i32, y: i32| luma(frame.hdr[(y * 256 + x) as usize]);
            // How alike the two are when the second is read `shift` pixels on.
            let alike = |shift: i32| {
                let (mut ab, mut aa, mut bb, mut a, mut b, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                for y in 118..138 {
                    for x in 30..226 {
                        let (p, q) = (light(&before, x, y), light(&after, x + shift, y));
                        let (p, q) = (f64::from(p), f64::from(q));
                        (ab, aa, bb) = (ab + p * q, aa + p * p, bb + q * q);
                        (a, b, n) = (a + p, b + q, n + 1.0);
                    }
                }
                (ab - a * b / n) / ((aa - a * a / n) * (bb - b * b / n)).sqrt()
            };
            let all: Vec<_> = (-24..=24).map(|s| (s, alike(s))).collect();
            let best = all.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            let [l, m, r] = [best.0 - 1, best.0, best.0 + 1].map(alike);
            let shift = f64::from(best.0) + 0.5 * (l - r) / (l - 2.0 * m + r);
            // Metres a pixel on the water, along the picture's middle row.
            let [a, b] = [127, 128].map(|x| {
                let d = pixel_dir(&view, 128 * 256 + x);
                3.0 * f64::from(d.x / -d.y)
            });
            let pixel = b - a;
            let flow = water.sample(at(0.0, 0.0, z), middle).unwrap().flow_mps;
            let (got, want) = (shift * pixel, f64::from(flow.x) * (2 * half) as f64 / 60.0);
            println!("{speed} m/s, {z} m out: {got:.3} m on, a float {want:.3}; {m:.2} alike");
            assert!(m > 0.5, "{m}");
            assert!((got - want).abs() <= 0.1 * want.abs(), "{got} for {want}");
        }
    }
}

// ----- what it runs into -----

/// Seen from the side, the light along a river that ends in a lake changes from a column of pixels
/// to the next no more than twice what it does along the lake by itself.
#[test]
fn a_river_meets_a_lake() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // No sun, whose glints change more from a column to the next than any edge would.
    rig.even_sky([2_600.0, 4_300.0, 7_600.0]);
    let sand = rig.glowing([5_000.0, 4_000.0, 2_600.0]);
    rig.add_box(at(0.0, -3.0, 0.0), Vec3::new(300.0, 3.0, 300.0), sand);
    // The river ends 4 m past the lake's shore, at its level.
    let course = river(
        &[[-70.0, 0.3, 0.0], [-30.0, 0.06, 0.0], [4.0, 0.0, 0.0]],
        8.0,
        1.5,
        1.2,
    );
    let basin = [[0.0, -60.0], [90.0, -60.0], [90.0, 60.0], [0.0, 60.0]];
    let lake = |x: f64| {
        let outline = basin.map(|p| [if p[0] > 0.0 { p[0] } else { x }, p[1]]);
        WaterBody::lake(outline.to_vec(), 0.0, 1.5)
    };
    let both = world([(RIVER, course), (LAKE, lake(0.0))]);
    let alone = world([(LAKE, lake(-90.0))]);
    let eye = at(-4.0, 9.0, 17.0);
    let view = View::perspective(ViewId(0), eye, 0.9, 256, 128).looking_at(at(-4.0, 0.0, 0.0));
    let jumps = |rig: &mut Rig, water: &WaterWorld| {
        rig.env.draw_water(water, TICK, 0.0);
        let frame = rig.settle(&view);
        // Water on the middle of the river, and not the ground under it past its banks.
        let column = |x: usize| {
            let rows = (0..frame.hdr.len()).skip(x).step_by(256);
            mean(rows.filter_map(|i| {
                let p = seen_at(&view, &frame, i)?;
                let on = eye.0.y + p[1] > -0.1 && (eye.0.z + p[2]).abs() < 2.5;
                on.then(|| luma(frame.hdr[i]))
            }))
        };
        let columns: Vec<f32> = (0..256).map(column).collect();
        let most = |f: fn(f32, f32) -> f32| {
            let jumps = columns.windows(2).map(|c| f(c[0], c[1]).abs());
            jumps.fold(0.0, f32::max)
        };
        // In nits, and as a share of the light there, which is half as much in the river.
        [most(|a, b| b - a), most(|a, b| 100.0 * (b / a - 1.0))]
    };
    let (lake, mouth) = (jumps(&mut rig, &alone), jumps(&mut rig, &both));
    println!(
        "a column to the next: {:.1} nits or {:.2}% at most in the lake, {:.1} or {:.2}% across \
         the mouth",
        lake[0], lake[1], mouth[0], mouth[1]
    );
    assert!(
        lake[0] > 0.0 && mouth[0] <= 2.0 * lake[0],
        "{mouth:?} for {lake:?}"
    );
}

/// The light along a river, in half metres of the way down it, each the mean over one strip along
/// it and over eight seconds. By the banks the ripples stand until they are put back, every 2 s in
/// eight places in turn, and those of one moment would hide a line.
struct Along {
    /// On the middle of the river, `|z|` up to 2.5 m, and along its banks, from there to 4 m.
    strips: [Vec<f32>; 2],
}

impl Along {
    /// The river runs along x at z 0, and `x` is the middle of what is looked at. `river` has no
    /// other water, and `level_m` is the lake's.
    fn new(rig: &mut Rig, water: &WaterWorld, river: &WaterWorld, x: f64, level_m: f64) -> Self {
        const HALF_M: f64 = 14.0;
        let eye = at(x, level_m + 13.0, 13.0);
        let view = View::perspective(ViewId(0), eye, 0.9, 512, 256).looking_at(at(x, level_m, 0.0));
        // By lanes 25 cm wide, as the light changes across the river too and a sloping one's edge
        // is one row of pixels here and the next there.
        let mut sums = vec![[(0.0f32, 0.0f32); 32]; 4 * HALF_M as usize];
        for part in 0..12 {
            rig.env.draw_water(water, TICK + 40 * part, 0.0);
            let frame = rig.settle(&view);
            for i in 0..frame.hdr.len() {
                let Some(p) = seen_at(&view, &frame, i) else {
                    continue;
                };
                let z = eye.0.z + p[2];
                if z.abs() > 3.95 || p[0].abs() >= HALF_M {
                    continue;
                }
                // The upper water there, and not the lake or the ground seen under the river's edge.
                let river = river.sample(at(x + p[0], 0.0, z), TICK);
                let top = river.map_or(level_m, |r| r.surface_height_m.max(level_m));
                if (eye.0.y + p[1] - top).abs() > 0.03 {
                    continue;
                }
                // Shared by the two nearest lanes.
                let lane = 4.0 * (z + 4.0) - 0.5;
                let share = lane - lane.floor();
                for (lane, share) in [(lane.floor(), 1.0 - share), (lane.floor() + 1.0, share)] {
                    if (0.0..32.0).contains(&lane) {
                        let sum = &mut sums[(2.0 * (p[0] + HALF_M)) as usize][lane as usize];
                        let share = share as f32;
                        *sum = (sum.0 + share * luma(frame.hdr[i]), sum.1 + share);
                    }
                }
            }
        }
        let strip = |banks: bool| {
            let light = |lanes: &[(f32, f32); 32]| {
                let of = |lane: &usize| !(6..26).contains(lane) == banks;
                mean((0..32).filter(of).map(|l| lanes[l].0 / lanes[l].1))
            };
            sums.iter().map(light).collect()
        };
        Self {
            strips: [strip(false), strip(true)],
        }
    }

    /// The hardest line across each strip: how far a half metre's light is from the mean of the two
    /// beside it, as a share of it. An even turn from one look to another has next to none.
    fn lines(&self) -> [f32; 2] {
        [0, 1].map(|strip| {
            let lines = self.strips[strip]
                .windows(3)
                .map(|l| (l[1] - 0.5 * (l[0] + l[2])).abs() / l[1]);
            lines.fold(0.0f32, |most, line| {
                assert!(line.is_finite());
                most.max(line)
            })
        })
    }
}

/// The light along a river that ends in a lake has no line across it, on its middle or along its
/// banks: where the lake is at the river's end, and where it has risen over the last of a river
/// that slopes. Were the look to turn by the river's end alone, the risen metre would make one of 49%.
#[test]
fn no_line_crosses_a_rivers_mouth() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // No sun, whose glints change more over half a metre than any edge would.
    rig.even_sky([2_600.0, 4_300.0, 7_600.0]);
    let sand = rig.glowing([5_000.0, 4_000.0, 2_600.0]);
    rig.add_box(at(0.0, -3.0, 0.0), Vec3::new(300.0, 3.0, 300.0), sand);
    let lake = |x: f64| {
        let outline = vec![[90.0, -60.0], [90.0, 60.0], [x, 60.0], [x, -60.0]];
        WaterBody::lake(outline, 0.0, 1.5)
    };
    // Both end 4 m past the lake's shore, at its first level: one all but level, one down 1 in 25.
    let gentle = [[-70.0, 0.3, 0.0], [-30.0, 0.06, 0.0], [4.0, 0.0, 0.0]];
    let sloping = [[-71.0, 3.0, 0.0], [-21.0, 1.0, 0.0], [4.0, 0.0, 0.0]];
    let mut failed = Vec::new();
    for (name, course, shore, level_m, x) in [
        ("level", gentle, 0.0, 0.0, -4.0),
        ("sloping", sloping, 0.0, 0.0, -4.0),
        ("risen 10 cm", sloping, -60.0, 0.1, -1.0),
        ("risen 1 m", sloping, -60.0, 1.0, -22.0),
    ] {
        let course = river(&course, 8.0, 1.5, 1.2);
        let river = world([(RIVER, course.clone())]);
        let mut water = world([(RIVER, course), (LAKE, lake(shore))]);
        water.set_level(LAKE, level_m, 0, 0).unwrap();
        let along = Along::new(&mut rig, &water, &river, x, level_m);
        let lines = along.lines();
        println!(
            "{name}: {:.2}% and {:.2}% along the banks; from {:.0} nits to {:.0}",
            100.0 * lines[0],
            100.0 * lines[1],
            along.strips[0][0],
            along.strips[0][along.strips[0].len() - 1]
        );
        if lines.iter().any(|line| *line > 0.015) {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "a line across: {failed:?}");
}

/// A river that ends well over a lake is a fall: it keeps its own look to the end. One that ends in
/// the lake has the lake's.
#[test]
fn a_fall_keeps_the_rivers_look() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([1_000.0; 3]);
    // Deep, so that each has its own colour.
    let look = |color| WaterLook {
        ripples: mirror().ripples,
        ..WaterLook::tinted(color, 1.0)
    };
    let red = look([0.6, 0.1, 0.1]);
    rig.env.set_water_look(RIVER, Some(red));
    rig.env.set_water_look(LAKE, Some(look([0.1, 0.1, 0.6])));
    let ends = |y: f64| {
        let course = [[-60.0, y + 0.5, 0.0], [-20.0, y, 0.0], [2.0, y, 0.0]];
        let lake = WaterBody::lake(square(30.0, 0.0, 30.0), 0.0, 5.0);
        world([(RIVER, river(&course, 6.0, 1.0, 2.0)), (LAKE, lake)])
    };
    let mut redness = |y: f64| {
        rig.env.draw_water(&ends(y), TICK, 0.0);
        // On the river, a hand short of its end, and out in the lake.
        [1.7, 20.0].map(|x| {
            let view = down_from(x, y + 5.0, 0.0);
            let p = rig.settle(&view).hdr[centre(&view)];
            p[0] / p[2]
        })
    };
    let ([fall, _], [into, lake]) = (redness(3.0), redness(0.0));
    println!(
        "red over blue: {fall:.2} at a fall's edge, {into:.2} at the mouth, {lake:.2} in the lake"
    );
    assert!(fall > 2.0 && (into / lake - 1.0).abs() < 0.05);
}

/// Where the river last shows before the sea covers it, it has the sea's look already.
#[test]
fn a_river_has_the_seas_look_where_it_ends() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([1_000.0; 3]);
    let red = WaterLook::tinted([0.6, 0.1, 0.1], 1.0);
    rig.env.set_water_look(RIVER, Some(red));
    let course = [[-80.0, 1.0, 0.0], [-20.0, 0.5, 0.0], [6.0, -0.15, 0.0]];
    let wind = OceanWind {
        direction: Vec2::new(1.0, 0.2),
        speed_mps: 2.0,
    };
    let course = river(&course, 6.0, 3.0, 1.0);
    let ocean = || (LAKE, WaterBody::new(WaterShape::Ocean));
    let alone = world([(RIVER, course.clone())]);
    let [sea, water] = [vec![ocean()], vec![(RIVER, course), ocean()]].map(|bodies| {
        let mut water = world(bodies);
        let waves = OceanSettings::wind_sea(0.0, 5, wind);
        water.set_ocean(waves, 0, 0).unwrap();
        water
    });
    let shows = |x: f64| {
        let of = |water: &WaterWorld| water.sample(at(x, 0.0, 0.0), TICK);
        of(&alone).map(|s| s.surface_height_m) > of(&sea).map(|s| s.surface_height_m)
    };
    let last = (-600..100)
        .map(|i| 0.1 * f64::from(i))
        .filter(|x| shows(*x));
    let last = last.fold(f64::MIN, f64::max) - 0.5;
    let [far, end, sea] = [-60.0, last, 40.0].map(|x| {
        rig.env.draw_water(&water, TICK, 0.0);
        let view = down_from(x, 6.0, 0.0);
        let hdr = rig.settle(&view).hdr;
        // Over 80 cm, for the sky in the waves.
        let near = |i: &usize| (i / 128).abs_diff(64).max((i % 128).abs_diff(64)) < 9;
        let sum = |c: usize| (0..hdr.len()).filter(near).map(|i| hdr[i][c]).sum::<f32>();
        sum(0) / sum(2)
    });
    println!("red over blue: {far:.2} up the river, {end:.3} at x {last:.1}, {sea:.3} at sea");
    // The sea's waves mirror a little more of the sky than a level river.
    assert!(far > 2.0 && (end - sea).abs() < 0.02 * (far - sea));
}

/// The guide's example: what stands between the two marks below is the text of the guide's page.
#[test]
fn the_guides_river_draws() {
    let guide = include_str!("../../../../../docs/guide/water.md");
    let (_, code) = include_str!("rivers.rs")
        .split_once("// The guide's river.\n")
        .unwrap();
    let (code, _) = code.split_once("        // Its end.\n").unwrap();
    let lines = code
        .lines()
        .map(|l| l.strip_prefix("        ").unwrap_or(l));
    let block = format!("```rust\n{}\n```\n", lines.collect::<Vec<_>>().join("\n"));
    assert!(guide.contains(&block), "the guide does not have\n{block}");

    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([1_000.0; 3]);
    let env = &rig.env;
    let (tick, alpha) = (TICK, 0.0);
    let mut water = world([(LAKE, WaterBody::lake(square(0.0, 30.0, 30.0), 1.5, 3.0))]);
    let mut example = || -> Result<(), euc_env_water::WaterError> {
        // The guide's river.
        use euc_env_render::WaterLook;
        use euc_env_water::{RiverPoint, WaterBody, WaterBodyId, WaterShape};
        use euc_math::{DVec3, WorldPos};

        const RIVER: WaterBodyId = WaterBodyId(1); // a number no other body has

        // Once, when the place loads. `y` is the height of the water there.
        let point = |x: f64, y: f64, z: f64| RiverPoint {
            pos: WorldPos(DVec3::new(x, y, z)),
            width_m: 8.0,
            depth_m: 1.2,
            speed_mps: 1.5,
        };
        let points = vec![
            point(0.0, 4.0, -60.0),
            point(12.0, 2.5, -30.0),
            point(0.0, 1.5, 4.0),
        ];
        water.insert(RIVER, WaterBody::new(WaterShape::River { points }))?;
        // Optional.
        env.set_water_look(RIVER, Some(WaterLook::tinted([0.14, 0.17, 0.12], 2.0)));

        // Every frame: the same call as for a lake.
        env.draw_water(&water, tick, alpha);
        // Its end.
        Ok(())
    };
    example().expect("the guide's river");
    let view = down_from(12.0, 9.0, -30.0);
    let frame = rig.settle(&view);
    let there = seen_at(&view, &frame, centre(&view)).expect("the river");
    assert!((there[1] + 6.5).abs() < 0.01, "{there:?}");
    assert!(rig.env.undrawn_water().is_empty());
}

// ----- its light -----

/// A box on the far bank is in the river at `high`, in its place, and at `medium` the sky is.
#[test]
fn a_box_on_the_far_bank_is_mirrored_in_the_river() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let nits = [900.0, 600.0, 300.0];
    let glow = rig.glowing(nits);
    rig.add_box(at(1.5, 3.0, -21.0), Vec3::new(2.0, 2.0, 2.0), glow);
    rig.env.set_water_look(RIVER, Some(mirror()));
    let course = [[-80.0, 0.0, -9.0], [0.0, 0.0, -9.0], [80.0, 0.0, -9.0]];
    let water = world([(RIVER, river(&course, 20.0, 2.0, 1.0))]);
    rig.env.draw_water(&water, TICK, 0.0);
    let view = camera(at(0.0, 4.0, 0.0), at(0.5, 0.0, -14.0));
    // The box's image is under the water as deep as the box is over it.
    let d = [1.5, -3.0 - 4.0, -20.0].map(|v| v as f32);
    let clip = view
        .view_proj(view.position)
        .mul_vec4(Vec4::new(d[0], d[1], d[2], 1.0));
    let x = (0.5 + 0.5 * clip.x / clip.w) * SIZE as f32;
    let y = (0.5 - 0.5 * clip.y / clip.w) * SIZE as f32;
    let i = (y as u32 * SIZE + x as u32) as usize;
    let fit = env_brdf([WATER_F0; 3], mirror().roughness, -pixel_dir(&view, i).y)[1];
    for (quality, share) in [("high", 1.0), ("medium", 0.0), ("low", 0.0)] {
        rig.quality(quality);
        let p = rig.settle(&view).hdr[i];
        let got = [0, 1, 2].map(|c| p[c] / (fit * nits[c]));
        println!("{quality}: {got:?} of the box's light");
        assert!(got.iter().all(|g| (g - share).abs() <= 0.05), "{got:?}");
    }
}

/// On a phone the copy of the scene is held to the water's part of the picture. A pond far down a
/// corner takes that to the whole picture, and no pixel of the river changes.
#[test]
fn a_phones_river_reads_its_own_part_of_the_picture() {
    if Rig::new().is_none() {
        return;
    }
    let course = [
        [-9.0, 2.5, -14.0],
        [3.0, 1.0, -5.0],
        [-3.0, 0.0, 6.0],
        [4.0, -0.5, 16.0],
    ];
    let body = || (RIVER, river(&course, 6.0, 1.5, 1.5));
    let ponds = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let ponds = ponds.iter().enumerate().map(|(i, [x, z])| {
        let pond = WaterBody::pool(square(x * 31.0, z * 31.0, 3.0), -2.0, 1.0);
        (WaterBodyId(10 + i as u32), pond)
    });
    let view = down_from(0.0, 60.0, 0.0);
    let [part, whole] = [world([body()]), world(ponds.chain([body()]))].map(|water| {
        // Each from its first frame, so that both have the same noise.
        let mut rig = Rig::new().expect("a device");
        rig.quality("low");
        rig.even_sky([500.0, 700.0, 900.0]);
        let sand = rig.glowing([900.0, 800.0, 500.0]);
        rig.add_box(at(0.0, -4.5, 0.0), Vec3::new(300.0, 2.0, 300.0), sand);
        rig.env.draw_water(&water, TICK, 0.0);
        rig.settle(&view)
    });
    let mut wet = 0;
    for i in 0..part.depth.len() {
        let p = seen_at(&view, &part, i).expect("the ground");
        if part.depth[i] == whole.depth[i] && 60.0 + p[1] > -3.0 {
            wet += 1;
            assert_eq!(part.hdr[i], whole.hdr[i], "{i}");
        }
    }
    println!("{wet} pixels of the river are the same bits");
    assert!(wet > 500);
}

#[test]
fn an_eye_under_a_river_draws_without_a_nan() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([3_000.0, 4_000.0, 6_000.0]);
    let sun = Vec3::new(-0.3, -0.8, 0.5).normalize_or_zero();
    rig.lighting
        .set_light(1, LightDesc::directional(sun, 80_000.0));
    let water = world([(
        RIVER,
        river(&[[-60.0, 6.0, 0.0], [60.0, -6.0, 0.0]], 30.0, 5.0, 3.0),
    )]);
    rig.env.draw_water(&water, TICK, 0.0);
    for under in [2.0, 0.05, 0.0, -0.05] {
        for (x, y) in [(1.0, 1.0), (1.0, -0.1), (-1.0, 0.1), (-1.0, -0.5)] {
            let eye = at(0.0, -under, 1.0);
            let view = camera(eye, at(x, eye.0.y + y, 1.0));
            let frame = rig.settle(&view);
            for (i, p) in frame.hdr.iter().enumerate() {
                let sound = p[..3].iter().all(|c| c.is_finite() && *c >= 0.0);
                assert!(sound, "{under} m under, pixel {i}: {p:?}");
            }
            // Over it, looking down the slope along it, the water is no hole.
            if under == 2.0 && y == 1.0 {
                assert!(frame.depth[centre(&view)] > 0.0 && luma(frame.hdr[centre(&view)]) > 0.0);
            }
        }
    }
}

// ----- with others -----

/// Where a river and a lake, or two rivers, are one height, the one a query names shows at every
/// pixel both cover, wherever the eye is.
#[test]
fn a_river_at_the_height_of_another_does_not_flicker() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let colors = [(RIVER, [900.0, 0.0, 0.0]), (LAKE, [0.0, 900.0, 0.0])];
    // Each scatters its own colour and nothing mirrors, so a pixel says whose it is.
    rig.even_sky([1_000.0; 3]);
    for (id, color) in colors {
        let look = WaterLook {
            absorption_per_m: color.map(|c| if c > 0.0 { 0.01 } else { 1e4 }),
            scattering_per_m: color.map(|c| if c > 0.0 { 50.0 } else { 0.0 }),
            sky: 0.0,
            ..mirror()
        };
        rig.env.set_water_look(id, Some(look));
    }
    let lake = |level| WaterBody::lake(square(0.0, 0.0, 12.0), level, 4.0);
    let below = |mut body: WaterBody| {
        body.priority = -1;
        body
    };
    // Through the lake and out, so the river's mouth is not in it.
    let across = |y| {
        river(
            &[[0.0, y, -80.0], [0.0, y, 0.0], [0.0, y, 80.0]],
            10.0,
            2.0,
            1.0,
        )
    };
    for (name, water, winner) in [
        (
            "a river",
            world([(RIVER, straight(0.0, 0.0, 1.0)), (LAKE, lake(0.0))]),
            RIVER,
        ),
        (
            "just under",
            world([(RIVER, straight(-0.015, 0.0, 1.0)), (LAKE, lake(0.0))]),
            RIVER,
        ),
        (
            "a lake",
            world([(RIVER, below(straight(0.01, 0.0, 1.0))), (LAKE, lake(0.0))]),
            LAKE,
        ),
        (
            "two rivers",
            world([(RIVER, straight(0.0, 0.0, 1.0)), (LAKE, across(0.0))]),
            LAKE,
        ),
    ] {
        let asked = water.sample(at(0.0, 0.0, 0.0), TICK).unwrap();
        assert_eq!(asked.body, Some(winner), "{name}");
        rig.env.draw_water(&water, TICK, 0.0);
        rig.settle(&camera(at(0.0, 9.0, 9.0), at(0.0, 0.0, 0.0)));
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
                if x.abs() > 4.0 || z.abs() > 3.5 {
                    continue;
                }
                checked += 1;
                let [r, g, ..] = frame.hdr[i];
                assert_eq!(r > g, winner == RIVER, "{name}, frame {n}: {r}, {g}");
                let off = (eye.0.y + p[1] - asked.surface_height_m).abs();
                assert!(off < 5e-3, "{name}: {off}");
            }
        }
        println!("{name}: {checked} pixels all the query's");
        assert!(checked > 5_000);
    }
}

/// Rivers and pools together: the nearest 64 are drawn, and the rest are named.
#[test]
fn rivers_count_among_the_nearest_64() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    let water = world((0..90).map(|i| {
        // One behind another, every third a river.
        let z = -4.0 * f64::from(i);
        let body = if i % 3 == 0 {
            river(&[[-6.0, 0.0, z], [6.0, 0.0, z]], 2.0, 1.0, 1.0)
        } else {
            WaterBody::pool(square(0.0, z, 1.0), 0.0, 1.0)
        };
        (WaterBodyId(i), body)
    }));
    rig.env.draw_water(&water, TICK, 0.0);
    let view = camera(at(0.0, 9.0, 12.0), at(0.0, 0.0, -20.0));
    let frame = rig.settle(&view);
    let undrawn = rig.env.undrawn_water();
    let ids: Vec<_> = undrawn.iter().map(|(id, _)| id.0).collect();
    println!("{} undrawn: {}", undrawn.len(), undrawn[0].1);
    assert_eq!(ids, (64..90).collect::<Vec<_>>());
    // Beside the pools only a river shows: at 4.5 m, the first.
    let on = |z: f64| {
        let d = [4.5, -9.0, z - 12.0].map(|v| v as f32);
        let matrix = view.view_proj(view.position);
        let c = matrix.mul_vec4(Vec4::new(d[0], d[1], d[2], 1.0));
        let x = ((0.5 + 0.5 * c.x / c.w) * SIZE as f32) as u32;
        let y = ((0.5 - 0.5 * c.y / c.w) * SIZE as f32) as u32;
        frame.depth[(y * SIZE + x) as usize] > 0.0
    };
    assert!(on(0.0) && on(-12.0) && !on(-6.0));
}

/// Nothing is drawn, and no bit changes, for a river that is hidden, dry or behind the eye, and
/// after one is gone.
#[test]
fn no_river_draws_the_same_bits() {
    let view = camera(at(0.0, 4.0, 9.0), at(0.0, 0.0, 0.0));
    let scene = |prepare: &dyn Fn(&mut Rig)| {
        let mut rig = Rig::new()?;
        rig.even_sky([800.0, 900.0, 1_100.0]);
        let grey = rig.material(MaterialParams::default());
        rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(30.0, 2.0, 30.0), grey);
        prepare(&mut rig);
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
    let here = || world([(RIVER, straight(0.0, 0.0, 1.0))]);
    type Case<'a> = (&'a str, usize, &'a dyn Fn(&mut Rig));
    let cases: [Case<'_>; 4] = [
        ("hidden", 0, &|rig| {
            let hidden = WaterLook {
                visible: false,
                ..WaterLook::river()
            };
            rig.env.set_water_look(RIVER, Some(hidden));
            rig.env.draw_water(&here(), TICK, 0.0);
        }),
        ("dry", 0, &|rig| {
            let mut water = here();
            water.set_rise(RIVER, -1.0, 0, 0).unwrap();
            rig.env.draw_water(&water, TICK, 0.0);
        }),
        ("behind the eye", 0, &|rig| {
            let water = world([(RIVER, straight(0.0, 60.0, 1.0))]);
            rig.env.draw_water(&water, TICK, 0.0);
        }),
        ("one that was", 2, &|rig| {
            rig.env.draw_water(&here(), TICK, 0.0)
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
            "env.river_view0",
            "env.river_view7",
            "env.river_points",
            "env.river_indices",
        ]
        .map(|label| device.labelled_bytes(label))
    };
    let mut water = world([
        (RIVER, straight(0.0, 0.0, 1.0)),
        (LAKE, straight(1.0, 3.0, 1.0)),
    ]);
    rig.env.draw_water(&water, TICK, 0.0);
    rig.frame(&both);
    assert!(rig.r.device().labelled_bytes("env.river_view7") > 0);
    let [own, other, points, indices] = settle(&mut rig);
    assert!(own > 0 && points > 0 && indices > 0);
    assert_eq!(other, 0, "a view that is gone");
    // Moving one makes nothing new.
    water.set_rise(RIVER, 0.2, TICK, 0).unwrap();
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points, indices]);
    // Dry or hidden, one may come back: its strip is kept.
    water.set_rise(LAKE, -5.0, TICK, 0).unwrap();
    let hidden = WaterLook {
        visible: false,
        ..WaterLook::river()
    };
    rig.env.set_water_look(RIVER, Some(hidden));
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [0, 0, points, indices]);
    water.set_rise(LAKE, 0.0, TICK, 0).unwrap();
    rig.env.set_water_look(RIVER, None);
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points, indices]);
    water.remove(LAKE).unwrap();
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points / 2, indices / 2]);
    rig.env.stop_drawing_water();
    assert_eq!(settle(&mut rig), [0; 4]);
    rig.env.draw_water(&water, TICK, 0.0);
    assert_eq!(settle(&mut rig), [own, 0, points / 2, indices / 2]);
    let device = rig.r.device().clone();
    rig.no_errors();
    drop(rig);
    assert_eq!(device.labelled_bytes("env.river"), 0);
}

/// An id that was a lake and is a river, or the other way, stands with the rest as a body that is new
/// does, and what the old one had is freed.
#[test]
fn an_id_that_changes_its_kind_starts_anew() {
    if Rig::new().is_none() {
        return;
    }
    let through = || (RIVER, straight(0.0, 0.0, 1.0));
    // A lake the river runs through at its level, and a river that crosses it, also there.
    let lake = || {
        world([
            through(),
            (LAKE, WaterBody::lake(square(0.0, 0.0, 12.0), 0.0, 3.0)),
        ])
    };
    let points = [[-70.0, 0.0, -20.0], [0.0, 0.0, 0.0], [70.0, 0.0, 20.0]];
    let other = || world([through(), (LAKE, river(&points, 8.0, 1.0, 1.0))]);
    let view = camera(at(3.0, 9.0, 14.0), at(0.0, 0.0, 0.0));
    let depth = |frames: &[&WaterWorld]| {
        let mut rig = Rig::new().expect("a device");
        rig.even_sky([500.0; 3]);
        for water in frames {
            rig.env.draw_water(water, TICK, 0.0);
            rig.settle(&view);
        }
        let device = rig.r.device().clone();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let held = ["env.water_points", "env.river_points"].map(|l| device.labelled_bytes(l));
        (rig.settle(&view).depth, held)
    };
    for (first, second) in [(lake(), other()), (other(), lake())] {
        let (changed, fresh) = (depth(&[&first, &second]), depth(&[&second]));
        assert_eq!(changed.1, fresh.1);
        assert!(changed.0 == fresh.0);
        assert!(depth(&[&first]).0 != fresh.0);
    }
}

/// Both projections draw it alike.
#[test]
fn a_parallel_view_draws_the_river_too() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([500.0; 3]);
    rig.env
        .draw_water(&world([(RIVER, straight(0.0, 0.0, 1.0))]), TICK, 0.0);
    let view = flat(&down_from(0.0, 30.0, 0.0), 20.0);
    let frame = rig.settle(&view);
    // 8 m of the 20 m that show.
    let column = (0..SIZE).map(|y| frame.depth[(y * SIZE + SIZE / 2) as usize]);
    let wet = column.filter(|d| *d > 0.0).count();
    assert!((50..=52).contains(&wet), "{wet}");
}

// ----- white water (ENV-40) -----

/// The even sky's light, in nits, that white water is held against.
const EVEN: f32 = 1_000.0;

/// 160 m of river along +x at height `y`, 30 m wide.
fn wide(y: f64, depth_m: f32, speed_mps: f32) -> WaterBody {
    river(
        &[[-80.0, y, 0.0], [0.0, y, 0.0], [80.0, y, 0.0]],
        30.0,
        depth_m,
        speed_mps,
    )
}

fn without_foam(look: WaterLook) -> WaterLook {
    WaterLook { foam: 0.0, ..look }
}

#[test]
fn slow_rivers_keep_their_bits() {
    let looks = [WaterLook::river(), without_foam(WaterLook::river())];
    // A renderer each: lighting takes many frames to settle to the bit.
    let shots = looks.map(|look| {
        let mut rig = Rig::new()?;
        day(&mut rig);
        let water = valley(&mut rig);
        rig.env.set_water_look(RIVER, Some(look));
        rig.env.draw_water(&water, TICK, 0.0);
        let view = shot_from(at(9.5, 3.6, -5.5), at(13.0, 1.8, -28.0));
        Some(rig.settle(&view).hdr)
    });
    // The brook runs at under half the speed of its waves.
    assert!(shots[0] == shots[1]);
}

#[test]
fn rapids_are_white() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([EVEN; 3]);
    let water = world([(RIVER, wide(0.0, 0.3, 3.0))]);
    let view = camera(at(0.0, 5.0, 5.0), at(0.0, 0.0, 0.0));
    let mut light = |look| {
        rig.env.set_water_look(RIVER, Some(look));
        rig.env.draw_water(&water, TICK, 0.0);
        let frame = rig.settle(&view);
        let mut middle: Vec<f32> = (0..frame.hdr.len())
            .filter(|i| seen_at(&view, &frame, *i).is_some_and(|p| (p[2] + 5.0).abs() < 3.0))
            .map(|i| luma(frame.hdr[i]))
            .collect();
        middle.sort_by(f32::total_cmp);
        let tenth = mean(middle[middle.len() * 9 / 10..].iter().copied());
        (tenth, middle[middle.len() - 1])
    };
    let white = light(WaterLook::river());
    let plain = light(without_foam(WaterLook::river()));
    println!("the brightest tenth and the brightest: {white:?} nits, {plain:?} without foam");
    assert!((white.0 / 800.0 - 1.0).abs() <= 0.05, "{white:?}");
    assert!(white.1 <= EVEN && plain.0 < 400.0);
}

/// The white patches of a quick river half a second either side of the moment one copy of the
/// pattern is all there is: the same ones, as far on as the current goes.
#[test]
fn foam_goes_with_the_river() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([EVEN; 3]);
    let speed = 3.0f64;
    // Near 1 for its Froude number, so half of it is white.
    let water = world([(RIVER, wide(0.0, 0.9, speed as f32))]);
    rig.env.set_water_look(
        RIVER,
        Some(WaterLook {
            ripples: mirror().ripples,
            ..WaterLook::river()
        }),
    );
    let period = 0.6 * 15.0 / speed;
    let middle = ((800.5 * period) * 60.0).round() as u64;
    let mut view = down_from(0.0, 12.0, 0.0);
    (view.width, view.height) = (256, 256);
    let [before, after] = [middle - 30, middle + 30].map(|tick| {
        rig.env.draw_water(&water, tick, 0.0);
        rig.settle(&view)
    });
    let light = |f: &Frame, x: i32, y: i32| f64::from(luma(f.hdr[(y * 256 + x) as usize]));
    let place = |x: usize| {
        let d = pixel_dir(&view, 128 * 256 + x);
        12.0 * f64::from(d.x / -d.y)
    };
    let pixel = place(129) - place(128);
    let alike = |shift: i32| {
        let (mut ab, mut aa, mut bb, mut a, mut b, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for y in 108..148 {
            for x in shift.max(0)..256 + shift.min(0) {
                let (p, q) = (light(&before, x - shift, y), light(&after, x, y));
                (ab, aa, bb) = (ab + p * q, aa + p * p, bb + q * q);
                (a, b, n) = (a + p, b + q, n + 1.0);
            }
        }
        (ab - a * b / n) / ((aa - a * a / n) * (bb - b * b / n)).sqrt()
    };
    let most = (5.0 / pixel.abs()) as i32;
    let best = (-most..=most).max_by(|a, b| alike(*a).total_cmp(&alike(*b)));
    let best = best.unwrap();
    let on = f64::from(best) * pixel;
    println!(
        "the foam is {on:.2} m on after a second at {speed} m/s, {:.2} alike",
        alike(best)
    );
    assert!(alike(best) > 0.5 && (on - speed).abs() <= 0.3, "{on}");
}

/// A river along +x at `z` that ends at x 0, `drop` metres over height 0.
fn falls_into(drop: f64, z: f64) -> WaterBody {
    river(
        &[[-30.0, drop + 0.2, z], [-10.0, drop, z], [0.0, drop, z]],
        4.0,
        1.0,
        1.0,
    )
}

#[test]
fn the_foot_of_a_fall_is_white() {
    is_white_under_a_fall(|| WaterBody::lake(square(20.0, 0.0, 40.0), 0.0, 5.0));
}

/// The sea takes the falls that lakes do (ENV-32).
#[test]
fn the_sea_is_white_under_a_fall_too() {
    is_white_under_a_fall(|| WaterBody::new(WaterShape::Ocean));
}

fn is_white_under_a_fall(lake: impl Fn() -> WaterBody) {
    let view = down_from(3.0, 12.0, 0.0);
    // A renderer each: lighting takes many frames to settle to the bit.
    let shoot = |water: &WaterWorld| {
        let mut rig = Rig::new()?;
        rig.even_sky([EVEN; 3]);
        let look = WaterLook {
            ripples: mirror().ripples,
            ..WaterLook::lake()
        };
        rig.env.set_water_look(LAKE, Some(look));
        rig.env.draw_water(water, TICK, 0.0);
        Some(rig.settle(&view))
    };
    let Some(none) = shoot(&world([(LAKE, lake())])) else {
        return;
    };
    let calm = luma(none.hdr[centre(&view)]);
    let mut whites = Vec::new();
    for drop in [0.05, 0.3, 2.0] {
        let with = shoot(&world([(RIVER, falls_into(drop, 0.0)), (LAKE, lake())])).unwrap();
        let radius = 2.0 + 0.5 * drop;
        let (mut middle, mut far) = (Vec::new(), 0);
        for i in 0..with.hdr.len() {
            let Some(p) = seen_at(&view, &with, i) else {
                continue;
            };
            let (x, z) = (3.0 + p[0], p[2]);
            // Off the river itself, which ends at 0.
            if x > 0.6 && x.hypot(z) < 0.4 * radius {
                middle.push(luma(with.hdr[i]));
                assert_eq!(with.hdr[i] == none.hdr[i], drop < 0.1, "a drop of {drop} m");
            } else if x > 0.6 && x.hypot(z) > 1.1 * radius {
                far += 1;
                assert_eq!(with.hdr[i], none.hdr[i], "the water {} m off", x.hypot(z));
            }
        }
        assert!(middle.len() > 3 && far > 500, "{} and {far}", middle.len());
        whites.push(mean(middle.into_iter()));
    }
    println!("under drops of 0.05, 0.3 and 2 m: {whites:?} nits; the water alone {calm}");
    assert!(whites[1] > 1.2 * calm && whites[2] > 2.0 * calm && whites[2] > whites[1]);
}

#[test]
fn the_nearest_sixteen_falls() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([EVEN; 3]);
    // Twenty brooks over one shore, 5 m apart.
    let lake = |id| (id, WaterBody::lake(square(140.0, 100.0, 150.0), 0.0, 5.0));
    let brooks = (0..20).map(|i| (WaterBodyId(10 + i), falls_into(1.0, 5.0 * f64::from(i))));
    let water = world(brooks.chain([lake(LAKE)]));
    let plain = world([lake(LAKE)]);
    let mut view = camera(at(90.0, 70.0, 20.0), at(0.0, 0.0, 47.0));
    (view.width, view.height) = (256, 256);
    let [with, none] = [&water, &plain].map(|water| {
        rig.env.draw_water(water, TICK, 0.0);
        rig.settle(&view)
    });
    let mut white = [0; 20];
    for i in 0..with.hdr.len() {
        let Some(p) = seen_at(&view, &with, i) else {
            continue;
        };
        let (x, z) = (90.0 + p[0], 20.0 + p[2]);
        let brook = (z / 5.0).round();
        if x > 0.5 && x < 2.0 && (z - 5.0 * brook).abs() < 1.0 && (0.0..20.0).contains(&brook) {
            white[brook as usize] += u32::from(with.hdr[i] != none.hdr[i]);
        }
    }
    println!("changed pixels at each fall's foot: {white:?}");
    // The eye is by the fifth.
    assert!(white[..16].iter().all(|n| *n > 0) && white[16..].iter().all(|n| *n == 0));
    assert!(rig.env.undrawn_water().is_empty());
}

// ----- rocks (ENV-41) -----

fn with_rocks(mut water: WaterWorld, id: WaterBodyId, rocks: &[RiverRock]) -> WaterWorld {
    water.set_rocks(id, rocks).unwrap();
    water
}

/// White before a rock and behind it, in a river too deep to break by itself; past the rock's
/// reach the river has the bits it has with no list.
#[test]
fn a_rock_wears_foam() {
    let rock = RiverRock {
        x: 0.0,
        z: 0.0,
        radius_m: 1.0,
    };
    let brisk = || world([(RIVER, wide(0.0, 3.0, 1.5))]);
    let view = down_from(2.0, 14.0, 0.0);
    // A renderer each: lighting takes many frames to settle to the bit.
    let shoot = |water: WaterWorld| {
        let mut rig = Rig::new()?;
        rig.even_sky([EVEN; 3]);
        rig.env.set_water_look(RIVER, Some(WaterLook::river()));
        rig.env.draw_water(&water, TICK, 0.0);
        Some(rig.settle(&view))
    };
    let Some(none) = shoot(brisk()) else {
        return;
    };
    let with = shoot(with_rocks(brisk(), RIVER, &[rock])).unwrap();
    let (mut collar, mut slack, mut river, mut past) = (vec![], vec![], vec![], 0);
    for i in 0..with.hdr.len() {
        let Some(p) = seen_at(&view, &with, i) else {
            continue;
        };
        let (x, z) = (2.0 + p[0], p[2]);
        let r = x.hypot(z);
        if x < -0.5 * r && (1.0..1.15).contains(&r) {
            collar.push(luma(with.hdr[i]));
        } else if z.abs() < 0.4 && (1.2..2.2).contains(&x) {
            slack.push(luma(with.hdr[i]));
        } else if r > 6.1 {
            past += 1;
            river.push(luma(with.hdr[i]));
            assert_eq!(with.hdr[i], none.hdr[i], "{r} m from the rock");
        }
    }
    assert!(collar.len() > 10 && slack.len() > 10 && past > 500);
    let [collar, slack, river] = [collar, slack, river].map(|v| mean(v.into_iter()));
    println!("before the rock {collar} nits, behind it {slack}, the river {river}");
    assert!(collar > 1.5 * river && slack > 1.2 * river);
}

#[test]
fn the_nearest_sixty_four_rocks() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([EVEN; 3]);
    // Two rivers of 40 rocks each, 3 m apart, side by side.
    let two = || {
        let [a, b] = [-18.0, 18.0].map(|z| {
            river(
                &[[-70.0, 0.0, z], [0.0, 0.0, z], [70.0, 0.0, z]],
                30.0,
                3.0,
                1.5,
            )
        });
        world([(RIVER, a), (WaterBodyId(7), b)])
    };
    let place = |i: i32| 3.0 * f64::from(i) - 58.5;
    let row = |z| -> Vec<_> {
        let rock = |i| RiverRock {
            x: place(i),
            z,
            radius_m: 0.6,
        };
        (0..40).map(rock).collect()
    };
    let mut water = with_rocks(two(), RIVER, &row(-18.0));
    water.set_rocks(WaterBodyId(7), &row(18.0)).unwrap();
    let mut view = camera(at(-70.0, 60.0, 0.0), at(0.0, 0.0, 0.0));
    (view.width, view.height) = (384, 384);
    let [with, none] = [&water, &two()].map(|water| {
        rig.env.draw_water(water, TICK, 0.0);
        rig.settle(&view)
    });
    let mut white = [[0; 40]; 2];
    for i in 0..with.hdr.len() {
        let Some(p) = seen_at(&view, &with, i) else {
            continue;
        };
        let (x, z) = (p[0] - 70.0, p[2]);
        let rock = ((x + 58.5) / 3.0).round();
        let near = (x - (3.0 * rock - 58.5)).hypot(z.abs() - 18.0) < 0.8;
        if near && (0.0..40.0).contains(&rock) && luma(with.hdr[i]) > 1.2 * luma(none.hdr[i]) {
            white[usize::from(z > 0.0)][rock as usize] += 1;
        }
    }
    println!("whiter pixels at each rock: {white:?}");
    for row in white {
        // The first four are under the edge of the picture.
        let (seen, not) = (&row[4..36], [&row[..4], &row[36..]].concat());
        assert!(seen.iter().all(|n| *n > 0) && not.iter().all(|n| *n == 0));
    }
    assert!(rig.env.undrawn_water().is_empty());
}

// ----- the country -----

/// A brook that comes down 1 in 14 through two bends and runs into a lake at height 0.
fn brook() -> WaterBody {
    river(
        &[
            [-34.0, 7.6, -84.0],
            [-8.0, 5.4, -60.0],
            [15.0, 3.2, -40.0],
            [14.0, 1.5, -17.0],
            [-6.0, 0.5, -1.0],
            [-9.0, 0.08, 16.0],
            [0.0, 0.0, 31.0],
        ],
        7.0,
        1.1,
        1.4,
    )
}

fn round(x: f64, z: f64, reach: f64) -> Vec<[f64; 2]> {
    (0..48)
        .map(|i| f64::from(i) / 48.0 * std::f64::consts::TAU)
        .map(|a| [x + reach * a.cos(), z + reach * a.sin()])
        .collect()
}

/// The ground about a river: `open` country with the river's bed cut into it, its banks rising 1
/// in 2 from just inside the water's edge.
struct Country {
    sections: Vec<RiverSection>,
    open: fn(f64, f64) -> f64,
}

impl Country {
    fn height(&self, x: f64, z: f64) -> f64 {
        self.ground(x, z)[0]
    }

    /// The ground's height, and how far that is over the river's or the still water's.
    fn ground(&self, x: f64, z: f64) -> [f64; 2] {
        let open = (self.open)(x, z);
        let mut best = (f64::INFINITY, 0.0, 0.0);
        for s in self.sections.windows(2) {
            let (a, b) = (&s[0], &s[1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let u = ((x - a.x) * ex + (z - a.z) * ez) / (ex * ex + ez * ez);
            let u = u.clamp(0.0, 1.0);
            let off = (a.x + ex * u - x).hypot(a.z + ez * u - z);
            if off < best.0 {
                let half = 0.93 * a.half_width_m;
                let across = off / half;
                // The bed comes up before the shore, so that no bar of ground crosses the mouth.
                let deep = f64::from(a.depth_m) * (0.1 + 0.6 * open).clamp(0.0, 1.0);
                let bed = if across < 1.0 {
                    -deep * (1.0 - across * across)
                } else {
                    0.5 * (off - half)
                };
                let y = a.y + (b.y - a.y) * u;
                best = (off, y + bed, y.max(0.0));
            }
        }
        let rough = 0.05 * (1.3 * x + 0.4 * z).sin() * (1.1 * z - 0.5 * x).cos();
        let ground = best.1.min(open) + rough;
        let far = best.0 > 9.0;
        [ground, ground - if far { 0.0 } else { best.2 }]
    }

    /// 60 cm squares over 180 m: `sand` up to half a metre over the water, `grass` elsewhere.
    fn add(&self, rig: &mut Rig, [x0, z0]: [f64; 2], sand: MaterialId, grass: MaterialId) {
        const SIDE: u32 = 300;
        let place = |i: u32| 0.6 * (f64::from(i) - 0.5 * f64::from(SIDE));
        let mut points = Vec::new();
        for (i, j) in (0..=SIDE).flat_map(|j| (0..=SIDE).map(move |i| (i, j))) {
            let (x, z) = (x0 + place(i), z0 + place(j));
            points.push([x as f32, self.height(x, z) as f32, z as f32]);
        }
        let mut normals = vec![[0.0f32; 3]; points.len()];
        let mut parts = [Vec::new(), Vec::new()];
        for (i, j) in (0..SIDE).flat_map(|j| (0..SIDE).map(move |i| (i, j))) {
            let a = j * (SIDE + 1) + i;
            let b = a + SIDE + 1;
            for t in [[a, b, a + 1], [a + 1, b, b + 1]] {
                let [p, q, r] = t.map(|v| v3(points[v as usize]));
                let n = (q - p).cross(r - p);
                for v in t {
                    let sum = &mut normals[v as usize];
                    *sum = [sum[0] + n.x, sum[1] + n.y, sum[2] + n.z];
                }
                let over = self.ground(x0 + place(i), z0 + place(j))[1];
                parts[usize::from(over > 0.5)].extend(t);
            }
        }
        for n in &mut normals {
            let unit = v3(*n).normalize_or_zero();
            *n = [unit.x, unit.y, unit.z];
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
}

fn v3([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn matt(rig: &mut Rig, [r, g, b]: [f32; 3]) -> MaterialId {
    rig.material(MaterialParams {
        base_color: [r, g, b, 1.0],
        roughness: 0.95,
        ..MaterialParams::default()
    })
}

/// The brook's valley and lake by day, with firs along the banks and stones in the water.
fn valley(rig: &mut Rig) -> WaterWorld {
    let water = world([
        (RIVER, brook()),
        (LAKE, WaterBody::lake(round(4.0, 52.0, 40.0), 0.0, 3.0)),
    ]);
    // Rising to the north, with the lake's basin in the south.
    fn open(x: f64, z: f64) -> f64 {
        let hill = 1.6 + 0.085 * (20.0 - z).max(0.0) + 0.6 * (0.07 * x).sin() * (0.05 * z).cos();
        let r = (x - 4.0).hypot(z - 52.0) / 28.0;
        hill.min(3.0 * (r * r - 1.0))
    }
    let country = Country {
        sections: sections(&water, RIVER),
        open,
    };
    let sand = matt(rig, [0.33, 0.27, 0.18]);
    let grass = matt(rig, [0.09, 0.15, 0.045]);
    country.add(rig, [0.0, 0.0], sand, grass);
    let rock = matt(rig, [0.2, 0.19, 0.18]);
    for (x, z, size) in [
        (12.5, -26.0, 1.3f32),
        (14.6, -23.5, 0.9),
        (-5.0, 3.0, 1.1),
        (-11.5, 9.0, 1.2),
    ] {
        let axis = Vec3::new(0.3, 0.9, 0.2).normalize_or_zero();
        let turn = Quat::from_axis_angle(axis, size);
        let place = at(x, country.height(x, z) + 0.35 * f64::from(size), z);
        rig.add_turned_box(place, Vec3::ONE * size, turn, rock);
    }
    let bark = matt(rig, [0.10, 0.07, 0.05]);
    let leaf = matt(rig, [0.03, 0.07, 0.025]);
    for (x, z, tall) in [
        (3.0, -45.0, 8.0),
        (24.0, -30.0, 7.0),
        (4.0, -22.0, 6.5),
        (23.0, -8.0, 7.5),
        (-16.0, -8.0, 8.0),
        (-19.0, 6.0, 6.5),
        (4.0, 8.0, 6.0),
        (-10.0, -48.0, 9.0),
    ] {
        let foot = country.height(x, z) - 0.2;
        let trunk = Vec3::new(0.35, 0.8 * tall as f32, 0.35);
        rig.add_box(at(x, foot + 0.4 * tall, z), trunk, bark);
        for i in 0..5 {
            let up = 0.22 + 0.17 * f64::from(i);
            let wide = 0.42 * tall as f32 * (1.0 - 0.18 * i as f32);
            let turn = Quat::from_axis_angle(Vec3::Y, 0.7 * i as f32 + x as f32);
            let layer = Vec3::new(wide, 0.16 * tall as f32, wide);
            rig.add_turned_box(at(x, foot + up * tall, z), layer, turn, leaf);
        }
    }
    water
}

/// The plain sky every game has, and a sun.
fn day(rig: &mut Rig) {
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
}

// ----- the pictures -----

/// Standing at the inner bank of a bend, looking up it. At `high`, the default, so that what the
/// player sees is what is held.
#[test]
fn river_bend_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("high");
    day(&mut rig);
    let water = valley(&mut rig);
    rig.env.draw_water(&water, TICK, 0.0);
    let view = shot_from(at(9.5, 3.6, -5.5), at(13.0, 1.8, -28.0));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 5_000.0);
    against_golden(rig.r.device(), "river_bend", &image);
}

/// Over the lake, looking at the river's mouth.
#[test]
fn river_mouth_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("high");
    day(&mut rig);
    let water = valley(&mut rig);
    rig.env.draw_water(&water, TICK, 0.0);
    let view = shot_from(at(-9.0, 2.4, 40.0), at(-5.5, 0.0, 20.0));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 5_000.0);
    against_golden(rig.r.device(), "river_mouth", &image);
}

/// Beside rapids that end in a fall of a metre and a half, looking down them (ENV-40).
#[test]
fn river_rapids_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.quality("high");
    day(&mut rig);
    let reach = [
        ([-20.0, 6.4, -62.0], 7.0, 1.2, 1.2),
        ([-6.0, 5.8, -42.0], 6.0, 0.8, 2.0),
        ([5.0, 4.0, -26.0], 5.0, 0.45, 2.7),
        ([5.5, 3.0, -12.0], 6.0, 0.7, 2.4),
        ([2.0, 1.9, 2.0], 5.0, 0.5, 2.6),
        ([1.0, 1.5, 13.0], 5.0, 0.6, 2.6),
    ];
    let points = reach.map(|([x, y, z], width_m, depth_m, speed_mps)| RiverPoint {
        pos: at(x, y, z),
        width_m,
        depth_m,
        speed_mps,
    });
    let course = WaterBody::new(WaterShape::River {
        points: points.to_vec(),
    });
    let lake = WaterBody::lake(round(2.0, 32.0, 21.0), 0.0, 3.0);
    let water = world([(RIVER, course), (LAKE, lake)]);
    fn open(x: f64, z: f64) -> f64 {
        let hill = 2.2 + 0.075 * (13.0 - z).max(0.0) + 0.5 * (0.09 * x).sin() * (0.07 * z).cos();
        // The lake's basin, with a cliff for a shore.
        let r = (x - 2.0).hypot(z - 32.0) / 20.0;
        hill.min(24.0 * (r - 1.0)).max(-3.0)
    }
    let country = Country {
        sections: sections(&water, RIVER),
        open,
    };
    let sand = matt(&mut rig, [0.24, 0.21, 0.17]);
    let grass = matt(&mut rig, [0.09, 0.15, 0.045]);
    country.add(&mut rig, [0.0, 0.0], sand, grass);
    let rock = matt(&mut rig, [0.2, 0.19, 0.18]);
    for (x, z, size) in [
        (4.0, -22.0, 1.3f32),
        (6.4, -17.5, 1.0),
        (3.8, -6.5, 1.2),
        (5.0, -3.5, 0.8),
        (0.6, 4.0, 1.1),
        (2.7, 9.0, 0.9),
        (-2.6, 15.5, 1.6),
        (5.0, 15.0, 1.4),
    ] {
        let axis = Vec3::new(0.3, 0.9, 0.2).normalize_or_zero();
        let turn = Quat::from_axis_angle(axis, size);
        let place = at(x, country.height(x, z) + 0.3 * f64::from(size), z);
        rig.add_turned_box(place, Vec3::ONE * size, turn, rock);
    }
    rig.env.draw_water(&water, TICK, 0.0);
    let view = shot_from(at(8.8, 4.6, 1.0), at(0.6, 0.2, 13.5));
    let frame = rig.settle(&view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 5_000.0);
    against_golden(rig.r.device(), "river_rapids", &image);
}
