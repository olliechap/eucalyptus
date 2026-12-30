//! The decal domain (MAT-07) on the GPU: the floor-and-box scene against the CPU twin
//! (`euc_materials::decal::twin`), channel write masks, receivers that opt out, ordering,
//! pending and invalid decals, removal and an origin rebase. Each test returns early when there
//! is no adapter.

mod common;

use common::capture::Frame;
use common::rig::{
    at, bits, constant, down, graph_a, hit, neighbourhood_edge, oct_decode, pixel_of, ray,
    settings, srgb_decode, srgb_encode, swizzle, view, Scene, SIZE,
};
use euc_materials::decal::twin::{self, Sample, Texel};
use euc_materials::{
    standard_material, DecalChannels, DecalDesc, DecalReceiver, InstanceStatus, Material,
    MaterialDomain, MaterialError, MaterialGraph, MaterialInstance, NodeOp, ParameterValue,
    STANDARD_OPAQUE,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::{InstanceId, MaterialId, View, FLAG_CAST_SHADOW, FLAG_NO_DECALS};

// ---- Graphs ----

/// A's graph term for term: base, tangent normal, roughness, metallic, emissive, opacity.
fn eval_a(uv: [f32; 2]) -> (Vec3, Vec3, f32, f32, Vec3, f32) {
    let [u, v] = uv;
    let lerp = |a: f32, b: f32| a + (b - a) * u;
    let base = Vec3::new(lerp(0.9, 0.1), lerp(0.2, 0.3), lerp(0.1, 0.9));
    let (cx, cy) = (u - 0.5, v - 0.5);
    let normal = Vec3::new(cx * 0.8, cy * 0.8, 1.0).normalize_or_zero();
    let emissive = Vec3::new(0.5 * v, 0.2 * v, 0.0);
    let opacity = ((0.5 - (cx * cx + cy * cy).sqrt()) * 8.0).clamp(0.0, 1.0);
    (base, normal, 0.2, 0.7, emissive, opacity)
}

/// A constant decal: `base`, flat normal, `roughness`, metallic 0, no emission, `opacity`.
fn flat_graph(base: [f32; 3], roughness: f32, opacity: f32) -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    let c = constant(&mut g, &base);
    g.connect_output(c, "out", "base_color");
    let r = constant(&mut g, &[roughness]);
    g.connect_output(r, "out", "roughness");
    let m = constant(&mut g, &[0.0]);
    g.connect_output(m, "out", "metallic");
    let o = constant(&mut g, &[opacity]);
    g.connect_output(o, "out", "opacity");
    g
}

fn decal_material(name: &str, graph: MaterialGraph, channels: DecalChannels) -> Material {
    let mut material = Material::new(name, graph);
    material.decal.channels = channels;
    material
}

// ---- The floor and box ----

struct FloorAndBox {
    s: Scene,
    view: View,
    floor: InstanceId,
    box_: InstanceId,
}

/// Closer than the design's (0, 2.5, 3.0) looking at (0, 0, −0.2), which gave 49 floor pixels
/// under A, none on the box face and none under both decals at 64 × 64.
fn eye() -> WorldPos {
    at(-0.5, 1.0, 0.9)
}

fn target() -> WorldPos {
    at(0.3, 0.1, -0.1)
}

/// The standard grey material instance for both surfaces.
fn grey(name: &str, parent: &str) -> MaterialInstance {
    MaterialInstance::new(name, parent)
        .with(
            "base_color_factor",
            ParameterValue::Vec4([0.8, 0.8, 0.8, 1.0]),
        )
        .with("roughness_factor", ParameterValue::Float(0.5))
        .with("metallic_factor", ParameterValue::Float(0.0))
}

fn floor_and_box() -> Option<FloorAndBox> {
    let mut s = Scene::new(settings(), false, |_| Vec::new())?;
    let id = {
        let mut rt = s.runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.add_instance(s.r.scene_mut(), grey("grey", STANDARD_OPAQUE))
            .unwrap()
    };
    let floor = s.spawn_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0), id);
    let box_ = s.spawn_box(Vec3::new(0.6, 0.5, -0.4), Vec3::ONE, id);
    Some(FloorAndBox {
        s,
        view: view(eye(), target()),
        floor,
        box_,
    })
}

impl FloorAndBox {
    fn settle(&mut self) -> Frame {
        let view = self.view.clone();
        self.s.settle(&view)
    }

    fn add_material(&mut self, material: Material) -> MaterialId {
        let name = material.name.clone();
        let mut rt = self.s.runtime.lock().unwrap();
        rt.add_material(material).unwrap();
        rt.add_instance(
            self.s.r.scene_mut(),
            MaterialInstance::new(format!("{name}.i"), name),
        )
        .unwrap()
    }
}

/// Decal A: down with a 20° tilt about Z, 1.2 × 1.2 m.
fn desc_a(material: MaterialId) -> DecalDesc {
    let tilt = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 20f32.to_radians());
    let mut d = DecalDesc::new(material, at(0.3, 0.0, -0.2), tilt * down());
    d.size_m = Vec3::new(1.2, 1.2, 1.0);
    d
}

/// Decal B: straight down, 0.5 × 0.5 × 0.6 m, drawn over A.
fn desc_b(material: MaterialId) -> DecalDesc {
    let mut d = DecalDesc::new(material, at(0.5, 0.0, 0.0), down());
    d.size_m = Vec3::new(0.5, 0.5, 0.6);
    d.sort = 1;
    d
}

fn texel(frame: &Frame, i: usize) -> Texel {
    let a = frame.albedo[i];
    let n = frame.normal[i];
    let e = frame.emissive[i];
    Texel {
        albedo: Vec3::new(srgb_decode(a[0]), srgb_decode(a[1]), srgb_decode(a[2])),
        occlusion: f32::from(a[3]) / 255.0,
        normal: oct_decode([n[0], n[1]]),
        roughness: n[2],
        metallic: n[3],
        emissive: Vec3::new(e[0], e[1], e[2]),
    }
}

/// A decal's sample at a world point, or `None` outside its box. Also returns the local point.
fn sample(
    desc: &DecalDesc,
    channels: DecalChannels,
    eval: impl Fn([f32; 2]) -> (Vec3, Vec3, f32, f32, Vec3, f32),
    point: Vec3,
    n_s: Vec3,
) -> Option<(Sample, Vec3, f32)> {
    let local = twin::to_local(desc, WorldPos::ORIGIN, point);
    if local.x.abs() > 0.5 || local.y.abs() > 0.5 || local.z.abs() > 0.5 {
        return None;
    }
    let uv = twin::decal_uv(local);
    let (base, tangent, roughness, metallic, emissive, opacity) = eval(uv);
    let angle = twin::angle_fade(desc, n_s);
    let alpha = opacity.clamp(0.0, 1.0) * desc.fade * angle;
    Some((
        Sample {
            channels,
            alpha,
            normals_allowed: true,
            base_color: base,
            normal: twin::reorient(desc, n_s, tangent),
            roughness,
            metallic,
            emissive,
        },
        local,
        angle,
    ))
}

fn in_band(local: Vec3) -> bool {
    [local.x, local.y, local.z]
        .iter()
        .any(|c| (0.49..=0.51).contains(&c.abs()))
}

fn angle_deg(a: Vec3, b: Vec3) -> f32 {
    a.dot(b).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Albedo alpha, emissive alpha, motion and ids are never written: bit-identical everywhere.
fn assert_unwritten_channels_match(pre: &Frame, post: &Frame) {
    for i in 0..pre.len() {
        assert_eq!(pre.albedo[i][3], post.albedo[i][3], "occlusion at {i}");
        assert_eq!(
            pre.emissive[i][3].to_bits(),
            post.emissive[i][3].to_bits(),
            "emissive alpha at {i}"
        );
        assert_eq!(
            pre.motion[i].map(f32::to_bits),
            post.motion[i].map(f32::to_bits),
            "motion at {i}"
        );
        assert_eq!(pre.ids[i], post.ids[i], "ids at {i}");
    }
}

fn assert_identical(pre: &Frame, post: &Frame, pixels: impl Iterator<Item = usize>) {
    for i in pixels {
        assert_eq!(pre.albedo[i], post.albedo[i], "albedo at {i}");
        assert_eq!(bits(pre.normal[i]), bits(post.normal[i]), "normal at {i}");
        assert_eq!(
            bits(pre.emissive[i]),
            bits(post.emissive[i]),
            "emissive at {i}"
        );
        assert_eq!(pre.ids[i], post.ids[i], "ids at {i}");
    }
}

#[test]
fn decal_golden_matches_the_cpu_twin() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let pre = fb.settle();
    let a = fb.add_material(decal_material("decal_a", graph_a(), DecalChannels::ALL));
    let b = fb.add_material(decal_material(
        "decal_b",
        flat_graph([0.1, 0.6, 0.9], 0.9, 0.6),
        DecalChannels::ALL,
    ));
    let (da, db) = (desc_a(a), desc_b(b));
    let decals = fb.s.runtime.lock().unwrap().decals();
    decals.add(da).unwrap();
    decals.add(db).unwrap();
    let post = fb.settle();
    assert_eq!(fb.s.runtime.lock().unwrap().counters().decals_drawn, 2);
    assert_unwritten_channels_match(&pre, &post);

    let box_slot = fb.s.slot(fb.box_);
    let floor_slot = fb.s.slot(fb.floor);
    let eval_b = |_: [f32; 2]| {
        (
            Vec3::new(0.1, 0.6, 0.9),
            Vec3::new(0.0, 0.0, 1.0),
            0.9,
            0.0,
            Vec3::ZERO,
            0.6,
        )
    };
    let (mut compared, mut floor_a, mut box_a, mut both) = (0, 0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let Some((_, point, _, _)) = hit(&fb.s.boxes, ray(&fb.view, WorldPos::ORIGIN, x, y))
            else {
                continue;
            };
            if neighbourhood_edge(&pre, x, y) {
                continue;
            }
            let before = texel(&pre, i);
            let n_s = before.normal;
            let sa = sample(&da, DecalChannels::ALL, eval_a, point, n_s);
            let sb = sample(&db, DecalChannels::ALL, eval_b, point, n_s);
            if [&sa, &sb]
                .iter()
                .any(|s| s.as_ref().is_some_and(|s| in_band(s.1)))
            {
                continue;
            }
            // The twin's box test runs on the analytic point; the GPU's on the depth-rebuilt
            // one. Points this close to a face may land either side.
            let samples: Vec<Sample> = [&sa, &sb].iter().filter_map(|s| s.map(|s| s.0)).collect();
            let want = twin::compose(before, &samples);
            let got = texel(&post, i);
            compared += 1;
            let alpha_a = sa.map_or(0.0, |s| s.0.alpha);
            if alpha_a > 0.1 {
                if pre.slot(i) == Some(floor_slot) {
                    floor_a += 1;
                }
                if sb.is_some_and(|s| s.0.alpha > 0.1) {
                    both += 1;
                }
            }
            if pre.slot(i) == Some(box_slot) && sa.is_some_and(|s| s.2 > 0.05 && s.2 < 0.95) {
                box_a += 1;
            }
            for c in 0..3 {
                let w = srgb_encode([want.albedo.x, want.albedo.y, want.albedo.z][c]);
                assert!(
                    post.albedo[i][c].abs_diff(w) <= 2,
                    "albedo at ({x}, {y}): {:?} want {w} (channel {c})",
                    post.albedo[i]
                );
            }
            let angle = angle_deg(got.normal, want.normal);
            assert!(angle <= 1.0, "normal at ({x}, {y}) is {angle}° off");
            assert!(
                (got.roughness - want.roughness).abs() <= 0.01,
                "roughness at ({x}, {y})"
            );
            assert!(
                (got.metallic - want.metallic).abs() <= 0.01,
                "metallic at ({x}, {y})"
            );
            for (g, w) in [
                (got.emissive.x, want.emissive.x),
                (got.emissive.y, want.emissive.y),
                (got.emissive.z, want.emissive.z),
            ] {
                assert!(
                    (g - w).abs() <= 1e-2 * w.abs().max(1.0),
                    "emissive at ({x}, {y}): {g} want {w}"
                );
            }
        }
    }
    println!("compared {compared}, floor under A {floor_a}, box face {box_a}, A and B {both}");
    assert!(floor_a >= 200, "{floor_a} floor pixels under A");
    assert!(box_a >= 20, "{box_a} box pixels in A's angle fade");
    assert!(both >= 40, "{both} pixels under A and B");
}

#[test]
fn decal_writes_only_selected_channels() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let pre = fb.settle();
    let decals = fb.s.runtime.lock().unwrap().decals();
    let runs = [
        ("only_base", DecalChannels::BASE_COLOR),
        ("only_normal", DecalChannels::NORMAL),
        ("only_rm", DecalChannels::ROUGHNESS_METALLIC),
        ("only_emissive", DecalChannels::EMISSIVE),
        (
            "base_emissive",
            DecalChannels::BASE_COLOR.union(DecalChannels::EMISSIVE),
        ),
    ];
    for (name, channels) in runs {
        let id = fb.add_material(decal_material(name, graph_a(), channels));
        let decal = decals.add(desc_a(id)).unwrap();
        let post = fb.settle();
        assert_unwritten_channels_match(&pre, &post);
        let mut changed = [0usize; 4];
        for i in 0..pre.len() {
            let (a, b) = (pre.albedo[i], post.albedo[i]);
            if a[..3] != b[..3] {
                assert!(channels.base_color, "{name}: albedo at {i}");
                changed[0] += 1;
            }
            let (na, nb) = (bits(pre.normal[i]), bits(post.normal[i]));
            if na[..2] != nb[..2] {
                assert!(channels.normal, "{name}: normal at {i}");
                changed[1] += 1;
            }
            if na[2..] != nb[2..] {
                assert!(channels.roughness_metallic, "{name}: roughness at {i}");
                changed[2] += 1;
            }
            if bits(pre.emissive[i]) != bits(post.emissive[i]) {
                assert!(channels.emissive, "{name}: emissive at {i}");
                changed[3] += 1;
            }
        }
        println!("{name}: changed {changed:?}");
        let selected = [
            channels.base_color,
            channels.normal,
            channels.roughness_metallic,
            channels.emissive,
        ];
        for (on, n) in selected.iter().zip(changed) {
            if *on {
                assert!(n >= 50, "{name}: {changed:?}");
            }
        }
        decals.remove(decal).unwrap();
    }
    // Fade 0 changes nothing at all.
    let id = fb.add_material(decal_material("faded", graph_a(), DecalChannels::ALL));
    let mut faded = desc_a(id);
    faded.fade = 0.0;
    decals.add(faded).unwrap();
    let post = fb.settle();
    assert_unwritten_channels_match(&pre, &post);
    assert_identical(&pre, &post, 0..pre.len());
}

#[test]
fn decals_skip_surfaces_that_opt_out() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let a = fb.add_material(decal_material("decal_a", graph_a(), DecalChannels::ALL));
    let decals = fb.s.runtime.lock().unwrap().decals();
    let floor_slot = fb.s.slot(fb.floor);
    let box_slot = fb.s.slot(fb.box_);

    // (a) The box opts out by instance flag.
    fb.s.r
        .scene_mut()
        .set_flags(fb.box_, FLAG_CAST_SHADOW | FLAG_NO_DECALS)
        .unwrap();
    let pre = fb.settle();
    let decal = decals.add(desc_a(a)).unwrap();
    let post = fb.settle();
    assert_identical(
        &pre,
        &post,
        (0..pre.len()).filter(|&i| pre.slot(i) == Some(box_slot)),
    );
    let floor_changed = (0..pre.len())
        .filter(|&i| pre.slot(i) == Some(floor_slot) && pre.albedo[i] != post.albedo[i])
        .count();
    assert!(floor_changed >= 50, "{floor_changed} floor pixels changed");
    decals.remove(decal).unwrap();
    fb.s.r
        .scene_mut()
        .set_flags(fb.box_, FLAG_CAST_SHADOW)
        .unwrap();

    // (b) and (c): the floor's material takes no normals, then no decals.
    for (name, receiver) in [
        ("no_normals", DecalReceiver::NoNormals),
        ("no_decals", DecalReceiver::None),
    ] {
        let id = {
            let mut rt = fb.s.runtime.lock().unwrap();
            let mut material = standard_material(MaterialDomain::Surface);
            material.name = format!("opaque.{name}");
            material.decal_receiver = receiver;
            rt.add_material(material).unwrap();
            rt.add_instance(
                fb.s.r.scene_mut(),
                grey(&format!("floor.{name}"), &format!("opaque.{name}")),
            )
            .unwrap()
        };
        fb.s.r.scene_mut().set_material(fb.floor, id).unwrap();
        let pre = fb.settle();
        let decal = decals.add(desc_a(a)).unwrap();
        let post = fb.settle();
        let floor: Vec<usize> = (0..pre.len())
            .filter(|&i| pre.slot(i) == Some(floor_slot))
            .collect();
        match receiver {
            DecalReceiver::NoNormals => {
                for &i in &floor {
                    assert_eq!(
                        bits(pre.normal[i])[..2],
                        bits(post.normal[i])[..2],
                        "floor normal at {i}"
                    );
                }
                let changed = floor
                    .iter()
                    .filter(|&&i| pre.albedo[i][..3] != post.albedo[i][..3])
                    .count();
                assert!(changed >= 50, "{changed} floor albedo pixels changed");
            }
            _ => assert_identical(&pre, &post, floor.iter().copied()),
        }
        decals.remove(decal).unwrap();
    }
}

#[test]
fn decals_follow_sort_then_material_then_age() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let red = fb.add_material(decal_material(
        "red",
        flat_graph([1.0, 0.0, 0.0], 0.5, 1.0),
        DecalChannels::BASE_COLOR,
    ));
    let blue = fb.add_material(decal_material(
        "blue",
        flat_graph([0.0, 0.0, 1.0], 0.5, 1.0),
        DecalChannels::BASE_COLOR,
    ));
    let decals = fb.s.runtime.lock().unwrap().decals();
    // On the floor in front of the box, at the view's centre.
    let place = |material: MaterialId, sort: i8| {
        let mut d = DecalDesc::new(material, at(-0.6, 0.0, 0.3), down());
        d.size_m = Vec3::new(0.8, 0.8, 0.6);
        d.sort = sort;
        d
    };
    decals.add(place(red, 1)).unwrap();
    let y = decals.add(place(blue, 0)).unwrap();
    let (cx, cy) = pixel_of(&fb.view, Vec3::new(-0.6, 0.0, 0.3));
    let i = (cy * SIZE + cx) as usize;
    let frame = fb.settle();
    let c = frame.albedo[i];
    assert!(c[0] > 200 && c[2] < 30, "red over blue: {c:?}");
    decals.set(y, place(blue, 2)).unwrap();
    let frame = fb.settle();
    let c = frame.albedo[i];
    assert!(c[2] > 200 && c[0] < 30, "blue over red: {c:?}");
    decals.clear();

    // Same sort and material: the later decal wins. The graph is its UV, so the two boxes'
    // sizes tell them apart.
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    let uv = g.add(NodeOp::TexCoord);
    let zero = constant(&mut g, &[0.0]);
    let u = swizzle(&mut g, uv, "x");
    let v = swizzle(&mut g, uv, "y");
    let rgb = g.add(NodeOp::Combine);
    g.connect(u, "out", rgb, "x");
    g.connect(v, "out", rgb, "y");
    g.connect(zero, "out", rgb, "z");
    g.connect_output(rgb, "out", "base_color");
    let uv_id = fb.add_material(decal_material("uv", g, DecalChannels::BASE_COLOR));
    let small = place(uv_id, 0);
    let mut big = small;
    big.size_m = Vec3::new(1.6, 1.6, 0.6);
    decals.add(small).unwrap();
    decals.add(big).unwrap();
    let frame = fb.settle();
    let (mut closer, mut checked) = (0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let Some((_, point, _, _)) = hit(&fb.s.boxes, ray(&fb.view, WorldPos::ORIGIN, x, y))
            else {
                continue;
            };
            let ls = twin::to_local(&small, WorldPos::ORIGIN, point);
            if ls.x.abs() > 0.45 || ls.y.abs() > 0.45 || ls.z.abs() > 0.45 {
                continue;
            }
            let lb = twin::to_local(&big, WorldPos::ORIGIN, point);
            let us = srgb_encode(twin::decal_uv(ls)[0]);
            let ub = srgb_encode(twin::decal_uv(lb)[0]);
            if us.abs_diff(ub) < 10 {
                continue;
            }
            checked += 1;
            let got = frame.albedo[i][0];
            if got.abs_diff(ub) < got.abs_diff(us) {
                closer += 1;
            }
        }
    }
    assert!(checked >= 20, "{checked} pixels tell the decals apart");
    assert_eq!(closer, checked, "the later decal wins everywhere");
}

#[test]
fn pending_and_invalid_decals_are_counted_not_drawn() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let pre = fb.settle();
    let decals = fb.s.runtime.lock().unwrap().decals();
    let id = {
        let mut rt = fb.s.runtime.lock().unwrap();
        assert!(rt.settings().uber_fallback);
        rt.add_material(decal_material("late", graph_a(), DecalChannels::ALL))
            .unwrap();
        rt.add_instance(fb.s.r.scene_mut(), MaterialInstance::new("late.i", "late"))
            .unwrap()
    };
    decals.add(desc_a(id)).unwrap();
    let view = fb.view.clone();
    fb.s.render(&view);
    let counters = fb.s.runtime.lock().unwrap().counters();
    assert_eq!((counters.decals, counters.decals_pending), (1, 1));
    assert_eq!(counters.decals_drawn, 0);
    let frame = fb.s.read();
    assert_identical(&pre, &frame, 0..pre.len());
    fb.settle();
    assert_eq!(fb.s.runtime.lock().unwrap().counters().decals_drawn, 1);
    decals.clear();

    // A decal naming a Surface-domain instance is not drawn.
    let surface = fb.s.runtime.lock().unwrap().material_id("grey").unwrap();
    decals.add(desc_a(surface)).unwrap();
    let frame = fb.settle();
    let counters = fb.s.runtime.lock().unwrap().counters();
    assert_eq!((counters.decals_invalid, counters.decals_drawn), (1, 0));
    assert_identical(&pre, &frame, 0..pre.len());
    let status = fb.s.runtime.lock().unwrap().status("late.i");
    assert_eq!(status, Some(InstanceStatus::Ready));
}

#[test]
fn a_material_in_use_by_a_decal_is_not_removed() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    fb.s.runtime.lock().unwrap().set_resolve(true);
    let mut material = decal_material("decal_a", graph_a(), DecalChannels::ALL);
    material.two_sided = true;
    let id = fb.add_material(material);
    let decals = fb.s.runtime.lock().unwrap().decals();
    let decal = decals.add(desc_a(id)).unwrap();
    // A two-sided particle instance, for the flags below.
    let particle = {
        let mut rt = fb.s.runtime.lock().unwrap();
        let mut material = euc_materials::standard_particle_material();
        material.name = "sparks".into();
        material.two_sided = true;
        rt.add_material(material).unwrap();
        rt.add_instance(
            fb.s.r.scene_mut(),
            MaterialInstance::new("sparks.i", "sparks"),
        )
        .unwrap()
    };
    fb.settle();
    {
        let mut rt = fb.s.runtime.lock().unwrap();
        let err = rt
            .remove_instance(fb.s.r.scene_mut(), "decal_a.i")
            .unwrap_err();
        assert_eq!(
            err,
            MaterialError::InUse {
                name: "decal_a.i".into(),
                by: "a decal".into()
            }
        );
    }
    // Decal and particle instances never claim mesh draws, the resolve or no-cull.
    for material in [id, particle] {
        let flags = fb.s.r.scene().material_flags(material);
        assert_eq!(
            flags
                & (euc_renderer::MATERIAL_FLAG_FEATURE_DRAWN
                    | euc_renderer::MATERIAL_FLAG_RESOLVED
                    | euc_renderer::MATERIAL_FLAG_TWO_SIDED),
            0,
            "flags {flags:#x}"
        );
    }
    decals.remove(decal).unwrap();
    let mut rt = fb.s.runtime.lock().unwrap();
    rt.remove_instance(fb.s.r.scene_mut(), "decal_a.i").unwrap();
}

#[test]
fn decals_survive_an_origin_rebase() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let a = fb.add_material(decal_material("decal_a", graph_a(), DecalChannels::ALL));
    let decals = fb.s.runtime.lock().unwrap().decals();
    decals.add(desc_a(a)).unwrap();
    let before = fb.settle();
    fb.s.r.scene_mut().rebase(at(3.0, 0.0, 0.0));
    let after = fb.settle();
    let mut changed = 0;
    for i in 0..before.len() {
        for c in 0..3 {
            assert!(
                before.albedo[i][c].abs_diff(after.albedo[i][c]) <= 1,
                "albedo at {i}: {:?} then {:?}",
                before.albedo[i],
                after.albedo[i]
            );
        }
        changed += usize::from(before.albedo[i] != after.albedo[i]);
    }
    println!("{changed} pixels moved by one level");
}

/// A stand-in for a registered model that keeps its own scalar in the metallic slot (CHAR-02).
fn slot_model() -> euc_renderer::ShadingModelDesc {
    euc_renderer::ShadingModelDesc {
        id: 3,
        name: "test3".into(),
        uses_metallic_slot: true,
        param_bits: 0,
        lit_from_behind: false,
        weather: euc_renderer::ModelWeather::DRY,
        extra_gbuffer_bytes: 0,
        wgsl: "fn test3_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, \
               roughness: f32, slot: f32, param: u32) -> vec3<f32> { return vec3<f32>(0.0); }"
            .into(),
        direct_entry: "test3_direct".into(),
        resources: Vec::new(),
    }
}

#[test]
fn standard_pixels_write_word_zero() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let a = fb.add_material(decal_material("decal_a", graph_a(), DecalChannels::ALL));
    fb.s.runtime
        .lock()
        .unwrap()
        .decals()
        .add(desc_a(a))
        .unwrap();
    let frame = fb.settle();
    let covered = (0..frame.len())
        .filter(|&i| frame.slot(i).is_some())
        .count();
    assert!(covered > 1000, "{covered} pixels covered");
    for i in 0..frame.len() {
        assert_eq!(frame.emissive[i][3].to_bits(), 0, "model word at {i}");
    }
}

#[test]
fn decals_leave_the_metallic_slot_of_other_models() {
    let Some(mut fb) = floor_and_box() else {
        return;
    };
    let floor_slot = fb.s.slot(fb.floor);
    let id = {
        let mut rt = fb.s.runtime.lock().unwrap();
        rt.register_shading_model(slot_model()).unwrap();
        let mut g = MaterialGraph::new(MaterialDomain::Surface);
        let base = constant(&mut g, &[0.8, 0.8, 0.8]);
        g.connect_output(base, "out", "base_color");
        let r = constant(&mut g, &[0.5]);
        g.connect_output(r, "out", "roughness");
        let m = constant(&mut g, &[0.37]);
        g.connect_output(m, "out", "metallic");
        g.shading_model = euc_materials::ShadingModelId(3);
        rt.add_material(Material::new("model3", g)).unwrap();
        rt.add_instance(
            fb.s.r.scene_mut(),
            MaterialInstance::new("model3.i", "model3"),
        )
        .unwrap()
    };
    fb.s.r.scene_mut().set_material(fb.floor, id).unwrap();
    let pre = fb.settle();
    let floor: Vec<usize> = (0..pre.len())
        .filter(|&i| pre.slot(i) == Some(floor_slot))
        .collect();
    assert!(floor.len() > 500, "{} floor pixels", floor.len());
    for &i in &floor {
        let (id, _) = euc_renderer::decode_model_word(pre.emissive[i][3]);
        assert_eq!(id, 3, "model id at {i}");
        assert!((pre.normal[i][3] - 0.37).abs() < 1e-3, "slot at {i}");
    }
    let a = fb.add_material(decal_material("decal_a", graph_a(), DecalChannels::ALL));
    fb.s.runtime
        .lock()
        .unwrap()
        .decals()
        .add(desc_a(a))
        .unwrap();
    let post = fb.settle();
    assert_unwritten_channels_match(&pre, &post);
    let (mut normal, mut roughness) = (0, 0);
    for &i in &floor {
        let (na, nb) = (bits(pre.normal[i]), bits(post.normal[i]));
        assert_eq!(na[3], nb[3], "the model's slot at {i}");
        normal += usize::from(na[..2] != nb[..2]);
        roughness += usize::from(na[2] != nb[2]);
    }
    assert!(normal >= 50 && roughness >= 50, "{normal} {roughness}");
}
