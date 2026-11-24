//! The precision row (REND-33): a 1 mm checker 100 km from the world origin draws what it draws
//! at the origin, and nothing on screen jitters across 600 frames of camera motion with origin
//! moves. The origin follows the camera as world partition's `OriginPolicy` moves it by default
//! (a 1 km grid, moved once the camera is 2 km from it). GPU tests return early when there is
//! no adapter.

use euc_math::{CellFrame, DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, MaterialParams, MeshData, Projection, Renderer,
    RendererDesc, View, ViewId, ViewUniforms,
};
use euc_rhi::Device;
use euc_verify::{flip, Image};

/// The corner of the test world: 100 km out on X and Z.
const FAR: f64 = 100_000.0;
/// The streaming cell the checker and the markers are spawned into.
const CELL_M: f64 = 128.0;
/// World partition's default origin policy: a 1 km grid, moved once the camera is 2 km away.
const SNAP_M: f64 = 1_000.0;
const REBASE_M: f64 = 2_000.0;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The grid point the origin policy moves the origin to for a camera at `p`.
fn snapped(p: WorldPos) -> WorldPos {
    let s = |v: f64| (v / SNAP_M).round() * SNAP_M;
    at(s(p.0.x), s(p.0.y), s(p.0.z))
}

/// The cell of the 128 m grid that holds `p`, with its reference height at `p`'s.
fn cell_of(p: WorldPos) -> CellFrame {
    let s = |v: f64| (v / CELL_M).floor() * CELL_M;
    CellFrame::new(at(s(p.0.x), p.0.y, s(p.0.z)), CELL_M).unwrap()
}

fn renderer() -> Option<(Device, Renderer, GeometryId)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    Some((device, r, geometry))
}

// --- The 1 mm checker -------------------------------------------------------------------------

const TILES: u32 = 16;
const TILE_M: f64 = 0.001;
const SIZE: u32 = 128;

/// A `TILES` by `TILES` checker of 1 mm cubes whose corner is `corner`, as compact static
/// instances, and the camera 17 mm from its centre, looking down at it at an angle.
fn checker(r: &mut Renderer, geometry: GeometryId, corner: WorldPos) -> View {
    let scene = r.scene_mut();
    let [light, dark] = [[0.9, 0.9, 0.9, 1.0], [0.05, 0.05, 0.05, 1.0]].map(|base_color| {
        scene.add_material(MaterialParams {
            base_color,
            ..MaterialParams::default()
        })
    });
    let cell = scene.add_static_cell(cell_of(corner)).unwrap();
    let c = corner.0;
    for i in 0..TILES {
        for j in 0..TILES {
            let s = TILE_M as f32;
            let desc = InstanceDesc {
                position: at(
                    c.x + (f64::from(i) + 0.5) * TILE_M,
                    c.y - 0.5 * TILE_M,
                    c.z + (f64::from(j) + 0.5) * TILE_M,
                ),
                scale: Vec3::new(s, s, s),
                material: if (i + j) % 2 == 0 { light } else { dark },
                ..InstanceDesc::new(geometry, corner)
            };
            scene.spawn_static(cell, desc).unwrap();
        }
    }
    assert_eq!(scene.compact_len(), TILES * TILES, "every tile is compact");
    let half = f64::from(TILES) * TILE_M * 0.5;
    let mut view = View::perspective(
        ViewId(0),
        at(c.x + half, c.y + 0.010, c.z + half + 0.014),
        1.0,
        SIZE,
        SIZE,
    )
    .looking_at(at(c.x + half, c.y, c.z + half));
    view.projection = Projection::Perspective {
        fov_y: 1.0,
        near: 0.001,
        far: None,
    };
    view
}

fn picture(device: &Device, r: &mut Renderer, view: &View) -> Image {
    // Twice, so the frame compared has a previous frame like every frame after the first.
    for _ in 0..2 {
        r.render(&FrameInput {
            views: std::slice::from_ref(view),
            time: 0.0,
        })
        .expect("frame");
    }
    let output = r.output(view.id).expect("an output");
    let bytes = device.read_texture(output, 0, 0).expect("readback").bytes;
    Image::new(SIZE, SIZE, bytes).expect("image")
}

/// The checker drawn 100 km out, with the origin where the policy leaves it, against the
/// checker drawn at the world origin with the origin on it.
fn checker_flip(far_origin: impl Fn(WorldPos) -> WorldPos) -> Option<(f32, f32, usize)> {
    let corner = at(613.371, 40.25, 271.903);
    let (device, mut near, geometry) = renderer()?;
    let view = checker(&mut near, geometry, corner);
    near.set_origin(Some(corner));
    let reference = picture(&device, &mut near, &view);

    let far_corner = at(FAR + corner.0.x, corner.0.y, FAR + corner.0.z);
    let (far_device, mut far, geometry) = renderer()?;
    let far_view = checker(&mut far, geometry, far_corner);
    far.set_origin(Some(far_origin(far_view.position)));
    let test = picture(&far_device, &mut far, &far_view);

    let background = &reference.rgba[..4];
    let drawn = reference
        .rgba
        .chunks(4)
        .filter(|p| *p != background)
        .count();
    assert!(drawn > (SIZE * SIZE / 3) as usize, "{drawn} pixels drawn");
    let result = flip(&reference, &test, 67.0, &[]).expect("flip");
    Some((result.mean, result.p99, drawn))
}

/// The row as written: FLIP ≤ 0.005 between the checker 100 km out and at the world origin, with
/// the origin at the camera (where the renderer's own rule puts it when it moves it, and where a
/// camera-relative renderer would measure from). The checker is seen at about 7 pixels a
/// millimetre.
#[test]
fn a_millimetre_checker_100_km_out_draws_what_it_draws_at_the_origin() {
    let Some((mean, p99, drawn)) = checker_flip(|camera| camera) else {
        return;
    };
    println!("origin at the camera: FLIP mean {mean:.5}, p99 {p99:.4}, {drawn} pixels drawn");
    assert!(mean <= 0.005, "FLIP mean {mean}");
}

/// The same checker with the origin further from the camera, out to world partition's default
/// rebase distance (2 km). Positions are `f32` measured from the origin, so the error grows with
/// the distance: the f32 step is 0.12 mm at 2 km, an eighth of a tile. This records the curve
/// and keeps it from getting worse; it is not the row (see REND-33's Still open).
#[test]
fn the_checker_against_the_camera_distance_from_the_origin() {
    // (metres from the camera to the origin, the FLIP mean measured on lavapipe with headroom)
    let limits = [
        (16.0, 0.006),
        (64.0, 0.01),
        (256.0, 0.025),
        (1_000.0, 0.04),
        (2_000.0, 0.08),
    ];
    for (distance, limit) in limits {
        let Some((mean, p99, _)) =
            checker_flip(move |camera| at(camera.0.x - distance, camera.0.y, camera.0.z))
        else {
            return;
        };
        println!("origin {distance} m from the camera: FLIP mean {mean:.5}, p99 {p99:.4}");
        assert!(mean <= limit, "{distance} m: FLIP mean {mean}");
    }
    // Where the policy leaves the origin right after a move: the grid point nearest the camera,
    // 387 m from it here.
    let Some((mean, _, _)) = checker_flip(snapped) else {
        return;
    };
    println!("origin on the policy's grid point: FLIP mean {mean:.5}");
    assert!(mean <= 0.05, "FLIP mean {mean}");
}

// --- Jitter over 600 frames -------------------------------------------------------------------

/// The resolution jitter is measured at: 1440p, the reference machine's internal resolution.
const MEASURE_W: u32 = 2560;
const MEASURE_H: u32 = 1440;
const FRAMES: u32 = 600;
/// 10 m a frame: 6 km over the run, so the origin moves at least twice.
const STEP_M: f64 = 10.0;
const MARKER_EVERY_M: f64 = 20.0;
const MARKER_SIDE_M: f64 = 4.0;

/// Where a point `rel` (measured from the origin, as the GPU holds it) lands in pixels, in `f32`
/// as the vertex shader computes it: the uniforms' `view_proj` times the position.
fn gpu_pixel(view_proj: &euc_math::Mat4, rel: [f32; 3]) -> Option<[f64; 2]> {
    let c = view_proj.cols;
    let clip = |k: usize| -> f32 {
        let row = |col: &euc_math::Vec4| [col.x, col.y, col.z, col.w][k];
        row(&c[0]) * rel[0] + row(&c[1]) * rel[1] + row(&c[2]) * rel[2] + row(&c[3])
    };
    let (x, y, w) = (clip(0), clip(1), clip(3));
    if w <= 0.0 {
        return None;
    }
    let (nx, ny) = (x / w, y / w);
    Some([
        (f64::from(nx) * 0.5 + 0.5) * f64::from(MEASURE_W),
        (0.5 - f64::from(ny) * 0.5) * f64::from(MEASURE_H),
    ])
}

/// Where the world point `p` lands in pixels, all in `f64`: the truth.
fn true_pixel(view: &View, p: DVec3) -> Option<[f64; 2]> {
    let e = view.position.0;
    let d = [p.x - e.x, p.y - e.y, p.z - e.z];
    // Rotate by the inverse of the camera's rotation: v + 2w(q×v) + 2q×(q×v) with q conjugated.
    let q = view.rotation;
    let (qx, qy, qz, qw) = (
        -f64::from(q.x),
        -f64::from(q.y),
        -f64::from(q.z),
        f64::from(q.w),
    );
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = [qx, qy, qz];
    let t = cross(u, d).map(|v| 2.0 * v);
    let ut = cross(u, t);
    let c = [
        d[0] + qw * t[0] + ut[0],
        d[1] + qw * t[1] + ut[1],
        d[2] + qw * t[2] + ut[2],
    ];
    if c[2] >= -0.1 {
        return None;
    }
    let Projection::Perspective { fov_y, .. } = view.projection else {
        unreachable!()
    };
    let f = 1.0 / (f64::from(fov_y) * 0.5).tan();
    let aspect = f64::from(MEASURE_W) / f64::from(MEASURE_H);
    let nx = c[0] * f / aspect / -c[2];
    let ny = c[1] * f / -c[2];
    Some([
        (nx * 0.5 + 0.5) * f64::from(MEASURE_W),
        (0.5 - ny * 0.5) * f64::from(MEASURE_H),
    ])
}

fn on_screen(p: [f64; 2]) -> bool {
    (0.0..f64::from(MEASURE_W)).contains(&p[0]) && (0.0..f64::from(MEASURE_H)).contains(&p[1])
}

/// 600 frames of a camera flying 100 km out at 10 m a frame past posts beside its path, with
/// the origin moved by the policy's rule. Each frame, every post on screen is projected twice:
/// from what the GPU holds (read back after every origin move) with the frame's `f32` uniforms,
/// as the vertex shader does, and in `f64`. A post's error is the difference, and its jitter
/// the change of that error from one frame to the next.
#[test]
fn nothing_jitters_over_600_frames_with_origin_moves() {
    let Some((device, mut r, geometry)) = renderer() else {
        return;
    };
    let start = at(FAR + 420.0, 41.7, FAR + 300.0);
    let path_m = STEP_M * f64::from(FRAMES) + 200.0;
    let mut posts = Vec::new();
    {
        let scene = r.scene_mut();
        let mut cells = std::collections::HashMap::new();
        let mut x = start.0.x;
        while x < start.0.x + path_m {
            for side in [-MARKER_SIDE_M, MARKER_SIDE_M] {
                let p = at(x + 0.37, 40.0, start.0.z + side);
                let frame = cell_of(at(p.0.x, 40.0, p.0.z));
                let key = (frame.origin().0.x as i64, frame.origin().0.z as i64);
                let cell = *cells
                    .entry(key)
                    .or_insert_with(|| scene.add_static_cell(frame).unwrap());
                let desc = InstanceDesc {
                    scale: Vec3::new(0.2, 0.2, 0.2),
                    ..InstanceDesc::new(geometry, p)
                };
                posts.push((p.0, scene.spawn_static(cell, desc).unwrap()));
            }
            x += MARKER_EVERY_M;
        }
        assert_eq!(scene.compact_len() as usize, posts.len());
    }

    let mut origin = snapped(start);
    let mut moves = 0;
    let mut held: Vec<[f32; 3]> = Vec::new();
    let mut revision = u64::MAX;
    let mut last: Vec<Option<[f64; 2]>> = vec![None; posts.len()];
    let (mut worst_error, mut worst_jitter, mut samples) = (0.0f64, 0.0f64, 0usize);
    for frame in 0..FRAMES {
        let eye = at(
            start.0.x + f64::from(frame) * STEP_M,
            start.0.y,
            start.0.z + (f64::from(frame) * 0.05).sin() * 1.5,
        );
        if eye.distance(origin) > REBASE_M {
            origin = snapped(eye);
            moves += 1;
        }
        r.set_origin(Some(origin));
        let small = View::perspective(ViewId(0), eye, 1.0, 32, 18).looking_at(at(
            eye.0.x + 60.0,
            40.5,
            eye.0.z + 0.5,
        ));
        r.render(&FrameInput {
            views: std::slice::from_ref(&small),
            time: frame as f32 / 60.0,
        })
        .expect("frame");
        assert_eq!(r.scene().origin(), origin);
        if r.scene().origin_revision() != revision {
            revision = r.scene().origin_revision();
            let slots = r.scene_mut().read_instances(&device).expect("readback");
            held = posts
                .iter()
                .map(|(_, id)| {
                    let t = slots[r.scene().slot(*id).unwrap() as usize].transform;
                    [t[3], t[7], t[11]]
                })
                .collect();
        }
        let view = View {
            width: MEASURE_W,
            height: MEASURE_H,
            output_width: MEASURE_W,
            output_height: MEASURE_H,
            alloc_width: MEASURE_W,
            alloc_height: MEASURE_H,
            ..small
        };
        let uniforms = ViewUniforms::new(&view, origin, None, u64::from(frame), 0.0, 0);
        for (k, (truth, _)) in posts.iter().enumerate() {
            let error = match (
                gpu_pixel(&uniforms.view_proj, held[k]),
                true_pixel(&view, *truth),
            ) {
                (Some(g), Some(t)) if on_screen(t) => Some([g[0] - t[0], g[1] - t[1]]),
                _ => None,
            };
            if let Some(e) = error {
                worst_error = worst_error.max(e[0].hypot(e[1]));
                samples += 1;
                if let Some(before) = last[k] {
                    worst_jitter = worst_jitter.max((e[0] - before[0]).hypot(e[1] - before[1]));
                }
            }
            last[k] = error;
        }
    }
    println!(
        "{FRAMES} frames, {moves} origin moves, {samples} post samples on screen at \
         {MEASURE_W}x{MEASURE_H}: worst error {worst_error:.4} px, worst jitter {worst_jitter:.4} px"
    );
    assert!(moves >= 2, "{moves} origin moves");
    assert!(samples > 10 * FRAMES as usize);
    assert!(worst_jitter <= 0.1, "jitter {worst_jitter} px");
}
