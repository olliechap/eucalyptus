//! Flipbook sprites (VFX-07) on whatever adapter is present (lavapipe here): frames of an atlas
//! picked per particle in the sprite stage and blended in the material, against the CPU twin
//! (`euc_vfx_graph::Flipbook::frame_at` and `euc_materials::particle::twin`). Returns early
//! when there is no adapter.

mod common;

use std::collections::BTreeSet;

use common::capture::neighbourhood_edge;
use common::rig::{at, covers, differs, sprite_camera, sprites, Rig, Sprite};
use euc_materials::particle::twin::{over, shade};
use euc_materials::{
    MaterialDomain, MaterialGraph, MaterialInstance, NodeOp, ParameterDecl, ParameterValue,
    ParticleBlend, ParticleLighting, ParticleOptions, TextureRef,
};
use euc_rhi::{Format, TextureDesc, TextureUsage};
use euc_vfx::{Flipbook, SpawnVfx, VfxSeed, VfxSystem};

/// A pixel's twin colour and the (a, b, blend) frames of its covers, far to near.
type Twin = ([f32; 4], Vec<(u32, u32, f32)>);

const UNLIT: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::Unlit,
    blend: ParticleBlend::Alpha,
};

/// Frame k's solid colour.
fn frame_colour(k: u32) -> [f32; 4] {
    [
        ((k + 1) * 28) as f32 / 255.0,
        (200 - 20 * k) as f32 / 255.0,
        ((37 * k) % 256) as f32 / 255.0,
        1.0,
    ]
}

/// 64 × 32, 4 × 2 frames of 16 px, frame k solid [`frame_colour`].
fn atlas() -> Vec<u8> {
    let mut out = Vec::with_capacity(64 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..64u32 {
            let k = (y / 16) * 4 + x / 16;
            out.extend(frame_colour(k).map(|c| (c * 255.0).round() as u8));
        }
    }
    out
}

/// `c = Lerp(Sample(map, TexCoord), Sample(map, TexCoord1), frame_blend)`,
/// `base = c.rgb · VertexColor.rgb`, `opacity = VertexColor.a`.
fn flip_material() -> euc_materials::Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    g.parameters = vec![ParameterDecl::texture(
        "map",
        TextureRef::Builtin(euc_materials::BuiltinTexture::White),
    )];
    let map = g.add(NodeOp::Parameter { name: "map".into() });
    let sample = |g: &mut MaterialGraph, uv: euc_materials::NodeId| {
        let node = g.add(NodeOp::TextureSample);
        g.connect(map, "out", node, "texture");
        g.connect(uv, "out", node, "uv");
        node
    };
    let uv0 = g.add(NodeOp::TexCoord);
    let uv1 = g.add(NodeOp::TexCoord1);
    let a = sample(&mut g, uv0);
    let b = sample(&mut g, uv1);
    let data = g.add(NodeOp::ParticleData);
    let c = g.add(NodeOp::Lerp);
    g.connect(a, "rgba", c, "a");
    g.connect(b, "rgba", c, "b");
    g.connect(data, "frame_blend", c, "t");
    let rgb = g.add(NodeOp::Swizzle { mask: "rgb".into() });
    g.connect(c, "out", rgb, "x");
    let colour = g.add(NodeOp::VertexColor);
    let base = g.add(NodeOp::Multiply);
    g.connect(rgb, "out", base, "a");
    g.connect(colour, "rgb", base, "b");
    g.connect_output(base, "out", "base_color");
    g.connect_output(colour, "a", "opacity");
    let mut material = euc_materials::Material::new("test.flip", g);
    material.particle = UNLIT;
    material
}

fn effect(flipbook: &str) -> VfxSystem {
    let text = format!(
        "(version: 1, name: \"flip\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [SpawnRate(per_second: 30.0), SpawnDuration(seconds: 1.0), \
         Lifetime(min_s: 2.0, max_s: 2.0), ShapeBox(half_extents_m: (1.2, 0.3, 0.1)), \
         InitSize(min_m: 0.35, max_m: 0.35), ColorOverLife(keys: [(0.0, (1.0, 1.0, 1.0, 0.8))]), \
         Sprite(blend: Alpha, soft_m: 0.0, material: Some(\"test.flip.0\")), {flipbook}])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

#[test]
fn flipbook_golden_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(Vec::new()) else {
        return;
    };
    rig.floor_and_wall();
    {
        let device = rig.r.device().clone();
        let desc = TextureDesc::d2(
            "test.flipbook",
            64,
            32,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        let bytes = atlas();
        let texture = device
            .create_texture_with_levels(&desc, &[bytes.as_slice()])
            .unwrap();
        let mut rt = rig.runtime.lock().unwrap();
        rt.add_texture("test.flipbook", texture);
        rt.add_material(flip_material()).unwrap();
        rt.add_instance(
            rig.r.scene_mut(),
            MaterialInstance::new("test.flip.0", "test.flip").with(
                "map",
                ParameterValue::Texture(TextureRef::Named("test.flipbook".into())),
            ),
        )
        .unwrap();
    }
    rig.wait();
    rig.frame(0);
    let pre = rig.read().hdr();
    let systems = [
        effect(
            "Flipbook(columns: 4, rows: 2, frames: 7, mode: OverLife, end: Hold, \
             random_start: true)",
        ),
        effect("Flipbook(columns: 4, rows: 2, frames: 7, mode: Rate, fps: 12.0, end: Loop)"),
    ];
    let mut spawned = Vec::new();
    for (system, y) in systems.iter().zip([1.25, 0.55]) {
        let id = rig.vfx.load(system).unwrap();
        let instance = rig
            .vfx
            .spawn(SpawnVfx::new(id, at(0.0, y, -0.6), VfxSeed(7)))
            .unwrap();
        let flipbook = system.compile().unwrap().emitters[0].flipbook.unwrap();
        spawned.push((instance, flipbook));
    }
    // 1.5 s, at most eight steps a frame.
    let mut k = 0;
    while k < 90 {
        k = (k + 8).min(90);
        rig.frame(k);
    }
    let frame = rig.read();
    let (post, ids) = (frame.hdr(), frame.ids());
    let mut all: Vec<Sprite> = Vec::new();
    let mut books: Vec<Flipbook> = Vec::new();
    for (instance, flipbook) in &spawned {
        let s = sprites(&rig.particles(*instance), 0, [1.0, 1.0, 1.0, 0.8]);
        assert!(s.len() >= 20, "{} particles", s.len());
        books.extend(std::iter::repeat_n(*flipbook, s.len()));
        all.extend(s);
    }
    assert_eq!(rig.counter(euc_vfx::VfxFeature::NAME, "draw_runs"), 1);
    let cam = sprite_camera(&rig.view);
    common::rig::assert_uncovered_unchanged(&rig.view, &cam, &all, &pre, &post);

    // The twin, and the twin with the blend forced to 0.
    let twin = |i: usize, blend_on: bool| -> Option<Twin> {
        let covers = covers(&rig.view, &cam, &all, i)?;
        if covers.is_empty() || covers.iter().any(|(_, c)| c.iter().any(|v| v.abs() > 0.8)) {
            return None;
        }
        let mut out = pre[i];
        let mut frames = Vec::new();
        for &(k, _) in &covers {
            let s = &all[k];
            let f = books[k].frame_at(s.sample.age, s.sample.lifetime, s.sample.random);
            let t = if blend_on { f.blend } else { 0.0 };
            let (a, b) = (frame_colour(f.a), frame_colour(f.b));
            let rgb: [f32; 3] = std::array::from_fn(|n| a[n] + (b[n] - a[n]) * t);
            out = over(out, shade(UNLIT, rgb, [0.0; 3], s.color[3], [1.0; 3], 1.0));
            frames.push((f.a, f.b, f.blend));
        }
        Some((out, frames))
    };
    let (mut compared, mut blended, mut control) = (0, 0, 0);
    let mut pairs = BTreeSet::new();
    for (i, &gpu) in post.iter().enumerate() {
        if neighbourhood_edge(&ids, rig.view.width, rig.view.height, i) {
            continue;
        }
        let Some((want, frames)) = twin(i, true) else {
            continue;
        };
        assert!(
            common::capture::within(gpu, want),
            "pixel {i}: gpu {gpu:?} twin {want:?} frames {frames:?}"
        );
        compared += 1;
        pairs.extend(frames.iter().map(|(a, b, _)| (*a, *b)));
        // The nearest cover blends: nothing in front hides the blend.
        if frames
            .last()
            .is_some_and(|(_, _, t)| (0.2..=0.8).contains(t))
        {
            blended += 1;
            if differs(gpu, twin(i, false).unwrap().0, 0.02) {
                control += 1;
            }
        }
    }
    assert!(compared >= 200, "{compared} compared pixels");
    assert!(pairs.len() >= 4, "{pairs:?}");
    assert!(blended >= 30, "{blended} blended pixels");
    assert!(
        control as f32 >= 0.9 * blended as f32,
        "{control} of {blended}"
    );
}
