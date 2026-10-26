//! Ribbons, beams and mesh particles (VFX-06) on whatever adapter is present (lavapipe here):
//! a golden per renderer against the CPU twin (`euc_vfx::renderers::twin`), each pixel the
//! twin's triangles composited in draw order, drawn with a material that shows the stage's uvs;
//! a lit mesh golden against the forward-lighting twin; the overdraw view covering every drawn
//! pixel; registration at load; and every renderer drawing lit, with its default material and
//! in the overdraw view. Each test returns early when there is no adapter.

mod common;

use std::collections::BTreeSet;

use common::capture::{neighbourhood_edge, within};
use common::rig::{
    at, published, sprite_camera, vertex_colour_material, ForwardFixture, Published, Rig,
};
use euc_materials::particle::twin::{over, shade};
use euc_materials::{
    MaterialDomain, MaterialGraph, MaterialInstance, NodeOp, ParticleBlend, ParticleLighting,
    ParticleOptions,
};
use euc_math::{Mat4, Vec3, WorldPos};
use euc_renderer::forward_light::twin::{probe_sh, ForwardInputs};
use euc_renderer::{ForwardLight, View};
use euc_vfx::renderers::twin::{beam_corners, mesh_triangles, ribbon_corners};
use euc_vfx::sprite::twin::{corner_lighting, SpriteCamera, CORNERS};
use euc_vfx::{
    ribbon_key, sort_key, MeshShape, ParticleSample, SpawnVfx, VfxDebugView, VfxFeature,
    VfxInstanceId, VfxSeed, VfxSystem,
};

const UNLIT: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::Unlit,
    blend: ParticleBlend::Alpha,
};
const LIT: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::Lit,
    blend: ParticleBlend::Alpha,
};
/// Colour over life: from `YOUNG` at birth to `OLD` at death.
const YOUNG: [f32; 4] = [1.0, 0.8, 0.2, 0.75];
const OLD: [f32; 4] = [0.2, 0.3, 1.0, 0.6];

fn colour_at(t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| YOUNG[i] + (OLD[i] - YOUNG[i]) * t)
}

fn t_of(s: &ParticleSample) -> f32 {
    (s.age / s.lifetime.max(1e-6)).clamp(0.0, 1.0)
}

/// What `test.uv` draws at a corner: `(u, v, colour.b)` at the colour's alpha.
fn uv_colour(uv: [f32; 2], colour: [f32; 4]) -> [f32; 4] {
    [uv[0], uv[1], colour[2], colour[3]]
}

/// The uv the beam and ribbon stages write at quad corner `c` (x along, y across), as
/// `(c.x·0.5 + 0.5, 0.5 − c.y·0.5)`.
fn quad_uv(c: [f32; 2]) -> [f32; 2] {
    [c[0] * 0.5 + 0.5, 0.5 - c[1] * 0.5]
}

/// One twin triangle: corners, vertex colours, the lighting at each corner for a lit
/// material, where it draws (descending key, then its place in the particle's vertices) and
/// the face it belongs to.
#[derive(Clone, Copy, Debug)]
struct Tri {
    p: [Vec3; 3],
    c: [[f32; 4]; 3],
    l: Option<[[f32; 3]; 3]>,
    key: u32,
    seq: u32,
    face: (usize, u32),
}

/// The two triangles of a quad in `vfx_quad` order, corners in `CORNERS` order.
fn quad(p: [Vec3; 4], c: [[f32; 4]; 4], key: u32, face: usize) -> [Tri; 2] {
    [[0, 1, 2], [0, 2, 3]].map(|k| Tri {
        p: k.map(|i| p[i]),
        c: k.map(|i| c[i]),
        l: None,
        key,
        seq: if k[1] == 1 { 0 } else { 1 },
        face: (face, 0),
    })
}

/// A face id for a mesh triangle: triangles of one face share their normal exactly.
fn normal_id(n: Vec3) -> u32 {
    n.x.to_bits() ^ n.y.to_bits().rotate_left(11) ^ n.z.to_bits().rotate_left(22)
}

/// The ray through pixel point (x, y), in pixels from the top-left.
fn ray(view: &View, x: f32, y: f32) -> (Vec3, Vec3) {
    let inv: Mat4 = view.view_proj(WorldPos::ORIGIN).inverse().unwrap();
    let ndc_x = x / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - y / view.height as f32 * 2.0;
    let far = inv.project_point(Vec3::new(ndc_x, ndc_y, 0.5));
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    (eye, (far - eye).normalize_or_zero())
}

/// Möller–Trumbore: the barycentric weights of the hit, corner by corner.
fn hit(t: &Tri, o: Vec3, d: Vec3) -> Option<[f32; 3]> {
    let (e1, e2) = (t.p[1] - t.p[0], t.p[2] - t.p[0]);
    let h = d.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-9 {
        return None;
    }
    let s = o - t.p[0];
    let u = s.dot(h) / a;
    let q = s.cross(e1);
    let v = d.dot(q) / a;
    let dist = e2.dot(q) / a;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && dist > 0.0).then_some([1.0 - u - v, u, v])
}

/// The faces covering a pixel point.
fn faces(tris: &[Tri], o: Vec3, d: Vec3) -> BTreeSet<(usize, u32)> {
    tris.iter()
        .filter(|t| hit(t, o, d).is_some())
        .map(|t| t.face)
        .collect()
}

/// Pixel `i` as the twin draws it over `pre`, or `None` when a cover's edge is within a third
/// of a pixel or two covers tie on their key (the sort is not stable). Returns the colour and
/// how many faces cover it.
fn twin_pixel(view: &View, tris: &[Tri], pre: [f32; 4], i: usize) -> Option<([f32; 4], usize)> {
    let (x, y) = (
        (i as u32 % view.width) as f32,
        (i as u32 / view.width) as f32,
    );
    let (o, d) = ray(view, x + 0.5, y + 0.5);
    let centre = faces(tris, o, d);
    for (dx, dy) in [(0.17, 0.5), (0.83, 0.5), (0.5, 0.17), (0.5, 0.83)] {
        let (o, d) = ray(view, x + dx, y + dy);
        if faces(tris, o, d) != centre {
            return None;
        }
    }
    let mut covers: Vec<(&Tri, [f32; 3])> = Vec::new();
    for t in tris {
        if let Some(w) = hit(t, o, d)
            && !covers.iter().any(|(c, _)| c.face == t.face)
        {
            covers.push((t, w));
        }
    }
    covers.sort_by_key(|(t, _)| (std::cmp::Reverse(t.key), t.face.0, t.seq));
    let keyed: Vec<(u32, usize)> = covers.iter().map(|(t, _)| (t.key, t.face.0)).collect();
    if keyed
        .windows(2)
        .any(|w| w[0].0 == w[1].0 && w[0].1 != w[1].1)
    {
        return None;
    }
    let mut out = pre;
    for (t, w) in &covers {
        let c: [f32; 4] = std::array::from_fn(|k| (0..3).map(|n| t.c[n][k] * w[n]).sum());
        let (options, lighting) = match t.l {
            Some(l) => (
                LIT,
                std::array::from_fn(|k| (0..3).map(|n| l[n][k] * w[n]).sum()),
            ),
            None => (UNLIT, [1.0; 3]),
        };
        out = over(
            out,
            shade(options, [c[0], c[1], c[2]], [0.0; 3], c[3], lighting, 1.0),
        );
    }
    Some((out, covers.len()))
}

/// Checks every pixel the twin is sure of, and that pixels no triangle comes near are
/// untouched. Returns the pixels compared and those with two or more covers.
fn compare(rig: &Rig, tris: &[Tri], pre: &[[f32; 4]]) -> (usize, usize) {
    let frame = rig.read();
    let (post, ids) = (frame.hdr(), frame.ids());
    let view = &rig.view;
    let (mut compared, mut overlapped) = (0, 0);
    for (i, &gpu) in post.iter().enumerate() {
        let (x, y) = (
            (i as u32 % view.width) as f32,
            (i as u32 / view.width) as f32,
        );
        let near = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)]
            .iter()
            .any(|(dx, dy)| {
                let (o, d) = ray(view, x + dx, y + dy);
                !faces(tris, o, d).is_empty()
            });
        if !near {
            assert_eq!(
                gpu.map(f32::to_bits),
                pre[i].map(f32::to_bits),
                "uncovered pixel {i} changed"
            );
            continue;
        }
        if neighbourhood_edge(&ids, view.width, view.height, i) {
            continue;
        }
        let Some((want, n)) = twin_pixel(view, tris, pre[i], i) else {
            continue;
        };
        if n == 0 {
            continue;
        }
        assert!(within(gpu, want), "pixel {i}: gpu {gpu:?} twin {want:?}");
        compared += 1;
        if n >= 2 {
            overlapped += 1;
        }
    }
    (compared, overlapped)
}

/// Draws the same frame again in the overdraw view: every pixel the twin is sure of gains the
/// heat colour, at the corners of quads and faces as much as in their middles.
fn assert_overdraw_covers(rig: &mut Rig, tris: &[Tri], pre: &[[f32; 4]], step: u32) {
    let ids = rig.read().ids();
    rig.vfx.set_debug_view(VfxDebugView::Overdraw);
    rig.frame(step);
    let heat = rig.read().hdr();
    rig.vfx.set_debug_view(VfxDebugView::Off);
    let view = &rig.view;
    let mut covered = 0;
    for i in 0..heat.len() {
        if neighbourhood_edge(&ids, view.width, view.height, i) {
            continue;
        }
        let Some((_, n)) = twin_pixel(view, tris, pre[i], i) else {
            continue;
        };
        if n == 0 {
            continue;
        }
        assert!(
            heat[i][0] - pre[i][0] > 0.05,
            "pixel {i}: overdraw {:?} over {:?}",
            heat[i],
            pre[i]
        );
        covered += 1;
    }
    assert!(covered >= 60, "{covered} covered pixels");
}

/// The rig with the unlit vertex-colour material `test.c` and its instance `test.c.0`, the
/// lit one `test.lit` with `test.lit.0`, and `test.uv` with `test.uv.0`.
fn rig_with_materials(extra: Vec<Box<dyn euc_renderer::RenderFeature>>) -> Option<Rig> {
    let mut rig = Rig::new(extra)?;
    rig.floor_and_wall();
    {
        let mut rt = rig.runtime.lock().unwrap();
        for (name, lighting) in [
            ("test.c", ParticleLighting::Unlit),
            ("test.lit", ParticleLighting::Lit),
        ] {
            rt.add_material(vertex_colour_material(name, lighting, ParticleBlend::Alpha))
                .unwrap();
            rt.add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new(format!("{name}.0"), name),
            )
            .unwrap();
        }
        rt.add_material(uv_material()).unwrap();
        rt.add_instance(
            rig.r.scene_mut(),
            MaterialInstance::new("test.uv.0", "test.uv"),
        )
        .unwrap();
    }
    rig.wait();
    Some(rig)
}

/// `test.uv`: `base = (TexCoord.x, TexCoord.y, VertexColor.b)`, `opacity = VertexColor.a`;
/// unlit, alpha.
fn uv_material() -> euc_materials::Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let uv = g.add(NodeOp::TexCoord);
    let colour = g.add(NodeOp::VertexColor);
    let pick = |g: &mut MaterialGraph, from: euc_materials::NodeId, pin: &str, mask: &str| {
        let n = g.add(NodeOp::Swizzle { mask: mask.into() });
        g.connect(from, pin, n, "x");
        n
    };
    let u = pick(&mut g, uv, "out", "x");
    let v = pick(&mut g, uv, "out", "y");
    let b = pick(&mut g, colour, "rgba", "b");
    let base = g.add(NodeOp::Combine);
    g.connect(u, "out", base, "x");
    g.connect(v, "out", base, "y");
    g.connect(b, "out", base, "z");
    g.connect_output(base, "out", "base_color");
    g.connect_output(colour, "a", "opacity");
    let mut material = euc_materials::Material::new("test.uv", g);
    material.particle = UNLIT;
    material
}

/// An effect of one emitter of `modules` and `render`, coloured `YOUNG` to `OLD`.
fn effect(modules: &str, render: &str) -> VfxSystem {
    let [a, b] = [YOUNG, OLD].map(|c| format!("({}, {}, {}, {})", c[0], c[1], c[2], c[3]));
    let text = format!(
        "(version: 1, name: \"r\", category: Weapons, bounds_m: 3.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [{modules}, ColorOverLife(keys: [(0.0, {a}), (1.0, {b})]), \
         {render}])])"
    );
    VfxSystem::from_ron(&text).unwrap_or_else(|e| panic!("{render}: {e}"))
}

fn spawn(rig: &Rig, system: &VfxSystem, x: f64, y: f64, z: f64, seed: u64) -> VfxInstanceId {
    let id = rig.vfx.load(system).expect("load");
    rig.vfx
        .spawn(SpawnVfx::new(id, at(x, y, z), VfxSeed(seed)))
        .expect("spawn")
}

/// Runs to step `steps`, at most eight a frame, then waits for any pipeline still compiling
/// and draws the last frame again.
fn run(rig: &mut Rig, steps: u32) {
    let mut k = 0;
    while k < steps {
        k = (k + 8).min(steps);
        rig.frame(k);
    }
    rig.wait();
    rig.frame(steps);
}

fn camera(rig: &Rig) -> SpriteCamera {
    sprite_camera(&rig.view)
}

/// Each effect's run slot when every effect is a run of its own: far to near by the centre of
/// its emitter's bounds, as `plan_runs` orders them.
fn slots(cam: &SpriteCamera, effects: &[(Vec3, &VfxSystem)]) -> Vec<u32> {
    let distance = |(at, system): &(Vec3, &VfxSystem)| {
        let (min, max) = system.compile().unwrap().emitters[0].local_bounds();
        let mid = Vec3::new(
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        );
        (*at + mid - cam.position).length()
    };
    effects
        .iter()
        .map(|e| {
            let me = distance(e);
            effects.iter().filter(|o| distance(o) > me).count() as u32
        })
        .collect()
}

#[test]
fn beam_golden_matches_the_cpu_twin() {
    let Some(mut rig) = rig_with_materials(Vec::new()) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    let system = effect(
        "SpawnBurst(at_s: 0.0, count: 10), Lifetime(min_s: 2.0, max_s: 2.0), \
         ShapeBox(half_extents_m: (0.9, 0.35, 0.3)), VelocityCone(direction: (1.0, 0.4, 0.0), \
         angle_deg: 70.0, min_mps: 0.3, max_mps: 0.6), InitSize(min_m: 0.18, max_m: 0.18)",
        "Beam(blend: Alpha, material: Some(\"test.uv.0\"), length_s: 1.2)",
    );
    let length_s = 1.2;
    let id = spawn(&rig, &system, -0.2, 0.8, -0.6, 11);
    run(&mut rig, 30);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    let cam = camera(&rig);
    let samples = rig.particles(id);
    assert_eq!(samples.len(), 10);
    let mut tris = Vec::new();
    for (k, s) in samples.iter().enumerate() {
        let corners = beam_corners(&cam, s.position, s.velocity, s.size, length_s);
        let c = colour_at(t_of(s));
        let key = sort_key(0, (s.position - cam.position).length());
        tris.extend(quad(
            corners,
            CORNERS.map(|q| uv_colour(quad_uv(q), c)),
            key,
            k,
        ));
    }
    // A still beam is one width long, along the camera's up.
    let still = beam_corners(&cam, Vec3::ZERO, Vec3::ZERO, 0.2, 1.0);
    assert!(((still[1] - still[0]).length() - 0.2).abs() < 1e-5);
    assert!((still[1] - still[0]).normalize_or_zero().dot(cam.up) > 0.999);
    let (compared, overlapped) = compare(&rig, &tris, &pre);
    assert!(compared >= 80, "{compared} compared pixels");
    assert!(overlapped >= 3, "{overlapped} overlapping pixels");
    assert_overdraw_covers(&mut rig, &tris, &pre, 30);
}

#[test]
fn ribbon_golden_matches_the_cpu_twin() {
    let Some(mut rig) = rig_with_materials(Vec::new()) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    let arc = |lifetime: &str| {
        effect(
            &format!(
                "SpawnRate(per_second: 15.0), Lifetime({lifetime}), \
                 VelocityCone(direction: (1.0, 1.1, 0.2), angle_deg: 0.0, min_mps: 1.6, \
                 max_mps: 1.6), Gravity(acceleration: (0.0, -2.6, 0.0)), \
                 InitSize(min_m: 0.32, max_m: 0.32)"
            ),
            "Ribbon(blend: Alpha, material: Some(\"test.uv.0\"))",
        )
    };
    let even = arc("min_s: 1.2, max_s: 1.2");
    // Mixed lifetimes: particles die mid-trail and the ribbon joins the survivors.
    let mixed = arc("min_s: 0.5, max_s: 1.2");
    // Two running ribbons of one effect, each joined only to its own particles, and one of
    // the mixed effect.
    let places = [
        (Vec3::new(-1.0, 0.45, -0.9), &even, 5),
        (Vec3::new(-0.6, 0.35, -0.2), &even, 6),
        (Vec3::new(-1.3, 1.05, -1.4), &mixed, 7),
    ];
    let ids: Vec<VfxInstanceId> = places
        .iter()
        .map(|(p, system, seed)| spawn(&rig, system, p.x as f64, p.y as f64, p.z as f64, *seed))
        .collect();
    run(&mut rig, 54);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 3);
    let cam = camera(&rig);
    let effects: Vec<(Vec3, &VfxSystem)> = places.iter().map(|(p, s, _)| (*p, *s)).collect();
    let slots = slots(&cam, &effects);
    let mut tris = Vec::new();
    let (mut joined, mut gaps) = (0, 0);
    for (r, id) in ids.iter().enumerate() {
        let mut samples = rig.particles(*id);
        samples.sort_by_key(|s| s.serial);
        assert!(samples.len() >= 6, "{} particles", samples.len());
        gaps += samples
            .windows(2)
            .filter(|w| w[1].serial != w[0].serial + 1)
            .count();
        let next = samples.last().unwrap().serial + 1;
        let points: Vec<(Vec3, f32)> = samples.iter().map(|s| (s.position, s.size)).collect();
        for s in 0..points.len() - 1 {
            let corners = ribbon_corners(&cam, &points, s);
            // The stage's uv: u the point's normalised age, v across.
            let (a, b) = (&samples[s], &samples[s + 1]);
            let colours = CORNERS.map(|q| {
                let p = if q[0] < 0.0 { a } else { b };
                uv_colour([t_of(p), 0.5 - q[1] * 0.5], colour_at(t_of(p)))
            });
            let key = ribbon_key(slots[r], a.serial, next);
            tris.extend(quad(corners, colours, key, r * 1000 + s));
            joined += 1;
        }
    }
    assert!(joined >= 30, "{joined} segments");
    assert!(gaps >= 1, "no particle died mid-trail");
    let (compared, _) = compare(&rig, &tris, &pre);
    assert!(compared >= 120, "{compared} compared pixels");
}

/// Box and prism effects drawn with `material`, run 40 steps: the twin's triangles, each
/// corner coloured by `colour(uv, colour, corner, normal)` and lit by `light` when given.
type Corner<'a> = &'a dyn Fn([f32; 2], [f32; 4]) -> [f32; 4];
type Light<'a> = Option<&'a dyn Fn(Vec3, Vec3) -> [f32; 3]>;

fn mesh_scene(
    rig: &mut Rig,
    material: &str,
    colour: Corner<'_>,
    light: Light<'_>,
) -> (Vec<Tri>, usize) {
    let shapes = [
        (MeshShape::Box, "Box", 0.4),
        (MeshShape::Prism, "Prism", -0.5),
    ];
    let mut spawned = Vec::new();
    for (shape, name, x) in shapes {
        let system = effect(
            "SpawnBurst(at_s: 0.0, count: 6), Lifetime(min_s: 3.0, max_s: 3.0), \
             ShapeBox(half_extents_m: (0.45, 0.3, 0.2)), VelocityCone(direction: (0.3, 1.0, \
             0.5), angle_deg: 60.0, min_mps: 0.1, max_mps: 0.3), \
             InitSize(min_m: 0.32, max_m: 0.32)",
            &format!(
                "Mesh(shape: {name}, material: Some(\"{material}\"), stretch: 1.6, \
                 spin_rps: 0.4)"
            ),
        );
        spawned.push((spawn(rig, &system, x, 0.85, -0.7, 21), shape));
    }
    run(rig, 40);
    // Both effects draw with one pipeline and group: one run, slot 0.
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    let cam = camera(rig);
    let mut tris = Vec::new();
    let mut back_faces = 0;
    for (e, (id, shape)) in spawned.iter().enumerate() {
        let samples = rig.particles(*id);
        assert_eq!(samples.len(), 6);
        for (k, s) in samples.iter().enumerate() {
            let front = mesh_triangles(
                cam.position,
                *shape,
                s.position,
                s.velocity,
                s.size,
                1.6,
                0.4,
                s.age,
                s.random,
            );
            let total = if *shape == MeshShape::Box { 12 } else { 20 };
            back_faces += total - front.len();
            let c = colour_at(t_of(s));
            let key = sort_key(0, (s.position - cam.position).length());
            for t in front {
                tris.push(Tri {
                    p: t.corners,
                    c: [0, 1, 2].map(|n| colour(t.uvs[n], c)),
                    l: light.map(|f| [0, 1, 2].map(|n| f(t.corners[n], t.normal))),
                    key,
                    seq: t.index as u32,
                    face: (e * 1000 + k, normal_id(t.normal)),
                });
            }
        }
    }
    (tris, back_faces)
}

#[test]
fn mesh_golden_matches_the_cpu_twin() {
    let Some(mut rig) = rig_with_materials(Vec::new()) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    let (tris, back_faces) = mesh_scene(&mut rig, "test.uv.0", &uv_colour, None);
    // About half of every solid faces away and is not drawn.
    assert!(back_faces >= 6 * 6 + 6 * 10 - 12, "{back_faces} back faces");
    let (compared, _) = compare(&rig, &tris, &pre);
    assert!(compared >= 80, "{compared} compared pixels");
    assert_overdraw_covers(&mut rig, &tris, &pre, 40);
}

fn published_inputs<'a>(data: &'a Published) -> impl Fn(Vec3) -> ForwardInputs<'a> + 'a {
    move |p| ForwardInputs {
        position: p,
        locals: &data.lights,
        sun_visibility: 1.0,
        probe: probe_sh(&data.view, &data.probes, p),
    }
}

#[test]
fn lit_mesh_matches_the_cpu_twin() {
    let Some(mut rig) = rig_with_materials(vec![Box::new(ForwardFixture::default())]) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    let data = published(rig.r.scene().origin());
    let inputs = published_inputs(&data);
    let forward: ForwardLight = rig.r.scene().forward_light().clone();
    let eye = rig.view.position.relative_to(WorldPos::ORIGIN);
    // vfx_light: the corner lit along its face's normal, seen from the camera.
    let light =
        |p: Vec3, n: Vec3| corner_lighting(&forward, &inputs(p), n, (eye - p).normalize_or_zero());
    let plain = |_: [f32; 2], c: [f32; 4]| c;
    let (tris, _) = mesh_scene(&mut rig, "test.lit.0", &plain, Some(&light));
    assert!(rig.counter(VfxFeature::NAME, "lit_runs") >= 1);
    let (compared, _) = compare(&rig, &tris, &pre);
    assert!(compared >= 80, "{compared} compared pixels");
    // Faces turned from the point light are compared too.
    let point = Vec3::new(
        data.lights[0].pos_range[0],
        data.lights[0].pos_range[1],
        data.lights[0].pos_range[2],
    );
    let ids = rig.read().ids();
    let view = &rig.view;
    let away = (0..pre.len())
        .filter(|&i| !neighbourhood_edge(&ids, view.width, view.height, i))
        .filter(|&i| twin_pixel(view, &tris, pre[i], i).is_some_and(|(_, n)| n >= 1))
        .filter(|&i| {
            let (x, y) = (
                (i as u32 % view.width) as f32,
                (i as u32 / view.width) as f32,
            );
            let (o, d) = ray(view, x + 0.5, y + 0.5);
            tris.iter()
                .filter(|t| hit(t, o, d).is_some())
                .max_by_key(|t| (t.key, std::cmp::Reverse(t.seq)))
                .is_some_and(|t| {
                    let n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]);
                    n.dot(point - t.p[0]) < 0.0
                })
        })
        .count();
    assert!(away >= 20, "{away} pixels on faces turned from the light");
}

#[test]
fn renderer_registers_when_its_effect_loads() {
    let Some(mut rig) = rig_with_materials(Vec::new()) else {
        return;
    };
    rig.frame(0);
    let stage = |rig: &Rig, name: &str| rig.runtime.lock().unwrap().particle_stage(name);
    assert!(stage(&rig, euc_vfx::BEAM_STAGE).is_none());
    let beam = effect(
        "SpawnBurst(at_s: 0.0, count: 1), Lifetime(min_s: 1.0, max_s: 1.0)",
        "Beam(blend: Alpha)",
    );
    rig.vfx.load(&beam).unwrap();
    rig.frame(1);
    // Loaded, never spawned: the beam's pipelines are ready before its first shot.
    assert!(stage(&rig, euc_vfx::BEAM_STAGE).is_some());
    assert!(stage(&rig, euc_vfx::RIBBON_STAGE).is_none());
    assert!(stage(&rig, euc_vfx::MESH_STAGE).is_none());
    assert_eq!(rig.vfx.stats().running, 0);
}

/// One effect per renderer, 0.6 m apart, drawn with `material` (or the defaults).
fn every_renderer(rig: &Rig, material: Option<&str>) -> Vec<VfxInstanceId> {
    let named = material.map_or(String::new(), |m| format!("material: Some(\"{m}\"), "));
    let modules = "SpawnRate(per_second: 20.0), Lifetime(min_s: 1.0, max_s: 1.0), \
         ShapeBox(half_extents_m: (0.15, 0.15, 0.1)), VelocityCone(direction: (0.2, 1.0, 0.0), \
         angle_deg: 20.0, min_mps: 0.4, max_mps: 0.6), InitSize(min_m: 0.15, max_m: 0.15)";
    [
        format!("Sprite(blend: Alpha, soft_m: 0.0, {named})"),
        format!("Ribbon(blend: Alpha, {named})"),
        format!("Beam(blend: Alpha, {named}length_s: 0.4)"),
        format!("Mesh({named}stretch: 2.0)"),
    ]
    .iter()
    .enumerate()
    .map(|(k, render)| {
        let render = render.replace(", )", ")").replace("(, ", "(");
        spawn(
            rig,
            &effect(modules, &render),
            -0.9 + 0.6 * k as f64,
            0.6,
            -0.6,
            k as u64,
        )
    })
    .collect()
}

fn changed(a: &[[f32; 4]], b: &[[f32; 4]]) -> usize {
    a.iter()
        .zip(b)
        .filter(|(x, y)| (0..3).any(|c| (x[c] - y[c]).abs() > 0.02))
        .count()
}

#[test]
fn every_renderer_draws_lit_with_its_default_and_in_the_overdraw_view() {
    // Lit, through a test publisher of the forward lighting.
    let Some(mut rig) = rig_with_materials(vec![Box::new(ForwardFixture::default())]) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    every_renderer(&rig, Some("test.lit.0"));
    run(&mut rig, 40);
    assert!(rig.counter(VfxFeature::NAME, "lit_runs") >= 4);
    let lit = rig.read().hdr();
    assert!(
        changed(&pre, &lit) >= 80,
        "{} lit pixels",
        changed(&pre, &lit)
    );
    // The overdraw view draws every renderer's particles as heat.
    rig.vfx.set_debug_view(VfxDebugView::Overdraw);
    rig.frame(41);
    let heat = rig.read().hdr();
    assert!(changed(&lit, &heat) >= 80, "{}", changed(&lit, &heat));

    // Without materials: the soft dot, the soft strip and the flat solid.
    let Some(mut rig) = rig_with_materials(Vec::new()) else {
        return;
    };
    rig.frame(0);
    let pre = rig.read().hdr();
    every_renderer(&rig, None);
    run(&mut rig, 40);
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 0);
    assert_eq!(rig.vfx.stats().material_missing, 0);
    let drawn = rig.read().hdr();
    // Each renderer's column, around where its effect is, changed.
    let view = rig.view.view_proj(WorldPos::ORIGIN);
    for k in 0..4 {
        let p = view.project_point(Vec3::new(-0.9 + 0.6 * k as f32, 0.8, -0.6));
        let column = ((p.x * 0.5 + 0.5) * rig.view.width as f32) as i32;
        let near: Vec<usize> = (0..drawn.len())
            .filter(|i| ((*i as u32 % rig.view.width) as i32 - column).abs() <= 4)
            .collect();
        let n = near
            .iter()
            .filter(|&&i| (0..3).any(|c| (drawn[i][c] - pre[i][c]).abs() > 0.02))
            .count();
        assert!(n >= 10, "renderer {k}: {n} pixels");
    }
}
