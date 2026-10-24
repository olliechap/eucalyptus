//! The path-traced reference (LGT-03, extended by LGT-04): the furnace tests, convergence, GGX
//! materials and point lights against closed forms, and the GPU tracer against the CPU oracle.
//! GPU tests return early when there is no adapter.

use euc_lighting::reference::{
    trace_cpu, Bvh, PathTracer, RefCamera, RefImage, RefMaterial, RefPoint, RefScene, RefSun,
};
use euc_lighting::units::{brdf_cos, point_intensity_cd, SurfaceParams};
use euc_math::Vec3;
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

/// Traces `scene` on the CPU and, when there is an adapter, the GPU, and runs `check` on each.
fn both(scene: &RefScene, camera: &RefCamera, samples: u32, check: impl Fn(&str, &RefImage)) {
    check(
        "cpu",
        &trace_cpu(scene, &Bvh::build(scene), camera, samples, 5),
    );
    if let Some(device) = gpu() {
        let image = PathTracer::new(&device, scene)
            .unwrap()
            .render(camera, samples, 5)
            .unwrap();
        check("gpu", &image);
    }
}

/// Where the ray through the centre of pixel `(x, y)` meets the plane y = 0, and the unit
/// direction back to the eye.
fn on_ground(camera: &RefCamera, x: u32, y: u32) -> Option<(Vec3, Vec3)> {
    let v = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    let (forward, up) = (v(camera.forward), v(camera.up));
    let tan = (camera.fov_y * 0.5).tan();
    let aspect = camera.width as f32 / camera.height as f32;
    let right = forward.cross(up).normalize_or_zero() * (tan * aspect);
    let nx = (x as f32 + 0.5) / camera.width as f32 * 2.0 - 1.0;
    let ny = 1.0 - (y as f32 + 0.5) / camera.height as f32 * 2.0;
    let dir = (forward + right * nx + up * (ny * tan)).normalize_or_zero();
    let origin = v(camera.position);
    let t = -origin.y / dir.y;
    (t > 0.0).then(|| (origin + dir * t, dir * -1.0))
}

/// A ground plane of `material` 100 m across at y = 0.
fn ground(scene: &mut RefScene, material: RefMaterial) {
    let m = scene.material(material);
    let s = 50.0;
    scene.quad([[-s, 0.0, -s], [-s, 0.0, s], [s, 0.0, s], [s, 0.0, -s]], m);
}

#[test]
fn point_light_on_a_plane_is_inverse_square() {
    let mut scene = RefScene::default();
    ground(&mut scene, RefMaterial::diffuse([0.5; 3]));
    let intensity = 100.0;
    let lamp = Vec3::new(0.0, 1.0, 0.0);
    scene.points.push(RefPoint {
        position: [lamp.x, lamp.y, lamp.z],
        intensity: [intensity; 3],
    });
    let camera = RefCamera::looking_at([0.0, 3.0, 1.0], [0.0; 3], 0.8, 24, 24);
    // Enough samples that the jitter inside each pixel averages out against its centre.
    both(&scene, &camera, 64, |who, image| {
        for y in 4..20 {
            for x in 4..20 {
                let (p, _) = on_ground(&camera, x, y).unwrap();
                let to = lamp - p;
                let cos = to.y / to.length();
                let expected = 0.5 / std::f32::consts::PI * intensity * cos / to.dot(to);
                let got = image.pixel(x, y)[0];
                assert!(
                    within(got, expected, 0.02),
                    "{who} {x},{y}: {got} {expected}"
                );
            }
        }
    });
}

#[test]
fn ggx_under_the_sun_matches_the_brdf() {
    let mut scene = RefScene::default();
    ground(&mut scene, RefMaterial::surface([0.5; 3], 0.5, 0.0));
    let elevation = 40f32.to_radians();
    let lux = 10_000.0;
    let l = Vec3::new(0.0, elevation.sin(), -elevation.cos());
    scene.sun = Some(RefSun {
        direction: [l.x, l.y, l.z],
        illuminance: [lux; 3],
    });
    // Looking towards the sun, so the specular highlight is in view.
    let camera = RefCamera::looking_at([0.0, 2.0, 3.0], [0.0, 0.0, -1.0], 0.6, 24, 24);
    let surface = SurfaceParams {
        base_color: [0.5; 3],
        roughness: 0.5,
        metallic: 0.0,
    };
    both(&scene, &camera, 8, |who, image| {
        for y in 4..20 {
            for x in 4..20 {
                let (_, v) = on_ground(&camera, x, y).unwrap();
                let expected = brdf_cos(Vec3::Y, v, l, &surface)[0] * lux;
                let got = image.pixel(x, y)[0];
                assert!(
                    within(got, expected, 0.02),
                    "{who} {x},{y}: {got} {expected}"
                );
            }
        }
    });
}

#[test]
fn smooth_metal_reflects_the_sky_by_schlick() {
    let mut scene = RefScene {
        sky: [1.0; 3],
        ..RefScene::default()
    };
    ground(&mut scene, RefMaterial::surface([0.9; 3], 0.045, 1.0));
    let camera = RefCamera::looking_at([0.0, 1.0, 2.0], [0.0, 0.0, -2.0], 0.8, 24, 24);
    both(&scene, &camera, 16, |who, image| {
        // Rows of the ground: each one sees it at one angle, so its mean is Schlick's Fresnel.
        for y in 14..24 {
            let (_, v) = on_ground(&camera, 12, y).unwrap();
            let expected = 0.9 + 0.1 * (1.0 - v.y).powi(5);
            let got = image.mean_in(8, y, 16, y + 1)[0];
            assert!(
                within(got, expected, 0.02),
                "{who} row {y}: {got} {expected}"
            );
        }
    });
}

#[test]
fn ggx_furnace_never_gains_energy() {
    // A metal sphere of base colour 1 under a sky of 1 reflects at most the sky: single-scatter
    // GGX loses energy as roughness grows and never gains it.
    let camera = furnace_camera(32);
    for (roughness, low, high) in [
        (0.045, 0.97, 1.01),
        (0.1, 0.0, 1.01),
        (0.5, 0.0, 1.01),
        (1.0, 0.0, 1.01),
    ] {
        let mut scene = RefScene {
            sky: [1.0; 3],
            ..RefScene::default()
        };
        let m = scene.material(RefMaterial::surface([1.0; 3], roughness, 1.0));
        scene.sphere([0.0; 3], 1.0, 12, m);
        let image = trace_cpu(&scene, &Bvh::build(&scene), &camera, 64, 6);
        // The middle of the image is all sphere.
        let mean = image.mean_in(8, 8, 24, 24)[0];
        assert!(
            (low..=high).contains(&mean),
            "roughness {roughness}: {mean}"
        );
    }
}

/// LGT-04's wet night street: a wet ground, a wall with two signs, a bollard and a lamp.
fn wet_street() -> RefScene {
    let mut scene = RefScene {
        sky: [0.005; 3],
        ..RefScene::default()
    };
    let wet = scene.material(RefMaterial::surface([0.05; 3], 0.12, 0.0));
    let wall = scene.material(RefMaterial::surface([0.3; 3], 0.8, 0.0));
    let bollard = scene.material(RefMaterial::surface([0.4; 3], 0.6, 0.0));
    let warm = scene.material(RefMaterial::emissive([8.0, 2.0, 1.5]));
    let cool = scene.material(RefMaterial::emissive([1.0, 4.0, 8.0]));
    scene.cuboid([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], wet);
    scene.cuboid([-10.0, 0.0, -12.5], [10.0, 6.0, -11.5], wall);
    scene.cuboid([-3.5, 1.6, -11.5], [-0.5, 2.4, -11.4], warm);
    scene.cuboid([2.25, 0.45, -11.5], [3.75, 1.95, -11.4], cool);
    scene.cuboid([-1.15, 0.0, -4.15], [-0.85, 0.9, -3.85], bollard);
    scene.points.push(RefPoint {
        position: [1.5, 4.0, -6.0],
        intensity: [point_intensity_cd(4000.0); 3],
    });
    scene
}

#[test]
fn gpu_matches_the_cpu_oracle_on_the_wet_street() {
    let Some(device) = gpu() else {
        return;
    };
    let scene = wet_street();
    let camera = RefCamera::looking_at([0.0, 1.7, 4.0], [0.0, 0.8, -10.0], 1.0, 32, 32);
    let cpu = trace_cpu(&scene, &Bvh::build(&scene), &camera, 64, 7);
    let tracer = PathTracer::new(&device, &scene).unwrap();
    let gpu = tracer.render(&camera, 64, 7).unwrap();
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
    assert_eq!(
        tracer.render(&camera, 16, 9).unwrap(),
        tracer.render(&camera, 16, 9).unwrap()
    );
}
