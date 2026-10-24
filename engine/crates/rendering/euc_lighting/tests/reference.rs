//! The path-traced reference (LGT-03): the furnace tests, convergence, and the GPU tracer
//! against the CPU oracle. GPU tests return early when there is no adapter.

use euc_lighting::reference::{
    trace_cpu, Bvh, PathTracer, RefCamera, RefMaterial, RefScene, RefSun,
};
use euc_rhi::Device;

fn gpu() -> Option<Device> {
    let device = Device::headless().ok();
    if device.is_none() {
        eprintln!("no adapter: GPU checks skipped");
    }
    device
}

/// Inside the closed furnace's box, looking at a corner.
fn inside_camera(size: u32) -> RefCamera {
    RefCamera::looking_at([0.1, -0.2, 0.3], [1.0, 1.0, 1.0], 1.2, size, size)
}

fn furnace_camera(size: u32) -> RefCamera {
    RefCamera::looking_at([0.0, 0.0, 4.0], [0.0; 3], 0.6, size, size)
}

fn within(value: f32, expected: f32, fraction: f32) -> bool {
    (value - expected).abs() <= expected.abs() * fraction
}

#[test]
fn white_furnace_returns_the_sky() {
    // A convex Lambertian sphere under a uniform sky of 1 reflects `albedo` of it.
    for albedo in [1.0, 0.5] {
        let scene = RefScene::white_furnace(albedo);
        let bvh = Bvh::build(&scene);
        let camera = furnace_camera(24);
        let image = trace_cpu(&scene, &bvh, &camera, 8, 1);
        // The centre pixel sees the sphere; the corner sees the sky.
        let centre = image.pixel(12, 12);
        assert!(within(centre[1], albedo, 0.02), "{albedo}: {centre:?}");
        assert!(within(image.pixel(0, 0)[1], 1.0, 1e-6));
        if albedo == 1.0 {
            // The sphere vanishes: every pixel is the sky.
            assert!(image.rms_from(1.0) < 0.02, "{}", image.rms_from(1.0));
        }
        if let Some(device) = gpu() {
            let traced = PathTracer::new(&device, &scene)
                .unwrap()
                .render(&camera, 8, 1)
                .unwrap();
            assert!(within(traced.pixel(12, 12)[1], albedo, 0.02));
            if albedo == 1.0 {
                assert!(traced.rms_from(1.0) < 0.02, "{}", traced.rms_from(1.0));
            }
        }
    }
}

#[test]
fn closed_furnace_converges_to_emission_over_one_minus_albedo() {
    // Every wall emits 1 and reflects 0.5, so radiance is 2 everywhere inside, and only Russian
    // roulette adds noise: the error falls as samples grow.
    let scene = RefScene::closed_furnace(0.5, 1.0);
    let bvh = Bvh::build(&scene);
    let camera = inside_camera(16);
    let coarse = trace_cpu(&scene, &bvh, &camera, 16, 2);
    let fine = trace_cpu(&scene, &bvh, &camera, 256, 2);
    let mean = fine.mean()[0];
    assert!(within(mean, 2.0, 0.02), "{mean}");
    let (rms16, rms256) = (coarse.rms_from(2.0), fine.rms_from(2.0));
    // Sixteen times the samples is a quarter of the error; allow for noise in the estimate.
    assert!(rms256 < rms16 / 3.0, "{rms16} {rms256}");
    if let Some(device) = gpu() {
        let tracer = PathTracer::new(&device, &scene).unwrap();
        let camera = inside_camera(32);
        let image = tracer.render(&camera, 256, 2).unwrap();
        assert!(within(image.mean()[0], 2.0, 0.02), "{:?}", image.mean());
        let coarse = tracer.render(&camera, 16, 2).unwrap();
        assert!(image.rms_from(2.0) < coarse.rms_from(2.0) / 3.0);
    }
}

#[test]
fn sun_on_a_plane_is_lambert() {
    // A plane of albedo 0.5 under a sun 60 degrees up and a black sky: radiance is
    // albedo / pi * E * cos.
    let mut scene = RefScene::default();
    let m = scene.material(RefMaterial::diffuse([0.5; 3]));
    let s = 50.0;
    scene.quad([[-s, 0.0, -s], [-s, 0.0, s], [s, 0.0, s], [s, 0.0, -s]], m);
    let elevation = 60f32.to_radians();
    let lux = 10_000.0;
    scene.sun = Some(RefSun {
        direction: [elevation.cos(), elevation.sin(), 0.0],
        illuminance: [lux; 3],
    });
    let camera = RefCamera::looking_at([0.0, 2.0, 3.0], [0.0; 3], 0.5, 16, 16);
    let expected = 0.5 / std::f32::consts::PI * lux * elevation.sin();
    let image = trace_cpu(&scene, &Bvh::build(&scene), &camera, 4, 3);
    assert!(
        within(image.mean()[0], expected, 1e-3),
        "{:?} {expected}",
        image.mean()
    );
    if let Some(device) = gpu() {
        let traced = PathTracer::new(&device, &scene)
            .unwrap()
            .render(&camera, 4, 3)
            .unwrap();
        assert!(within(traced.mean()[0], expected, 1e-3));
    }
}

#[test]
fn bvh_finds_the_nearest_hit() {
    let mut scene = RefScene::default();
    let m = scene.material(RefMaterial::diffuse([0.5; 3]));
    // A seeded soup of small triangles.
    let mut state = 12345u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0 * 2.0 - 1.0
    };
    for _ in 0..300 {
        let c = [next() * 5.0, next() * 5.0, next() * 5.0];
        let corner =
            |n: &mut dyn FnMut() -> f32| [c[0] + n() * 0.5, c[1] + n() * 0.5, c[2] + n() * 0.5];
        let tri = [corner(&mut next), corner(&mut next), corner(&mut next)];
        scene.triangle(tri, m);
    }
    let bvh = Bvh::build(&scene);
    assert!(bvh.nodes.len() > 1);
    let mut sorted = bvh.triangles.clone();
    sorted.sort();
    assert_eq!(sorted, (0..300).collect::<Vec<_>>(), "each triangle once");
    let mut hits = 0;
    for k in 0..500 {
        let origin = [next() * 8.0, next() * 8.0, next() * 8.0];
        // Aim most rays at a triangle so most of them hit something.
        let aim = scene.triangles[k % 300][0];
        let dir = {
            let d = [aim[0] - origin[0], aim[1] - origin[1], aim[2] - origin[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            [d[0] / len, d[1] / len, d[2] / len]
        };
        // Brute force over every triangle with a one-leaf tree.
        let flat = Bvh {
            nodes: vec![euc_lighting::reference::BvhNode {
                min: [-1e9; 3],
                max: [1e9; 3],
                next: 0,
                count: 300,
            }],
            triangles: (0..300).collect(),
        };
        let expected = flat.intersect(&scene, origin, dir, f32::MAX);
        let got = bvh.intersect(&scene, origin, dir, f32::MAX);
        assert_eq!(got, expected);
        hits += got.is_some() as u32;
    }
    assert!(hits > 250, "{hits}");
}

#[test]
fn gpu_matches_the_cpu_oracle_on_the_cornell_box() {
    let Some(device) = gpu() else {
        return;
    };
    let scene = RefScene::cornell_box();
    let camera = RefScene::cornell_camera(32, 32);
    let cpu = trace_cpu(&scene, &Bvh::build(&scene), &camera, 128, 4);
    let tracer = PathTracer::new(&device, &scene).unwrap();
    let gpu = tracer.render(&camera, 128, 4).unwrap();
    // The same estimator: whole-image and per-quarter means agree.
    for (x0, y0) in [(0, 0), (16, 0), (0, 16), (16, 16)] {
        let (a, b) = (
            cpu.mean_in(x0, y0, x0 + 16, y0 + 16),
            gpu.mean_in(x0, y0, x0 + 16, y0 + 16),
        );
        for k in 0..3 {
            assert!(
                within(b[k], a[k], 0.05),
                "quarter {x0},{y0} channel {k}: {a:?} {b:?}"
            );
        }
    }
    // The red wall is on the left, the green on the right.
    let (left, right) = (gpu.mean_in(0, 8, 4, 24), gpu.mean_in(28, 8, 32, 24));
    assert!(
        left[0] > left[1] * 2.0 && right[1] > right[0] * 2.0,
        "{left:?} {right:?}"
    );
    // The same seed traces the same image.
    assert_eq!(
        tracer.render(&camera, 16, 9).unwrap(),
        tracer.render(&camera, 16, 9).unwrap()
    );
    assert_eq!(
        trace_cpu(&scene, &Bvh::build(&scene), &camera, 2, 9),
        trace_cpu(&scene, &Bvh::build(&scene), &camera, 2, 9)
    );
}
