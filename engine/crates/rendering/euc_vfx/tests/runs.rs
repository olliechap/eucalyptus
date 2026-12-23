//! Draw runs and sprite materials (VFX-07) on whatever adapter is present (lavapipe here):
//! emitters draw back to front by run, a missing material draws the default sprite, and the
//! PSO cook matches the runtime for the sprite stage. Each test returns early when there is no
//! adapter.

mod common;

use common::capture::{neighbourhood_edge, within};
use common::rig::{
    at, covers, differs, sprite_camera, sprites, vertex_colour_material, Rig, Sprite,
};
use euc_materials::particle::twin::{over, shade};
use euc_materials::{MaterialInstance, ParticleBlend, ParticleLighting, ParticleOptions, PsoCook};
use euc_math::Quat;
use euc_vfx::{
    default_sprite_materials, sprite_stage, SpawnVfx, VfxFeature, VfxInstanceId, VfxSeed, VfxSystem,
};

const UNLIT: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::Unlit,
    blend: ParticleBlend::Alpha,
};
const RED: [f32; 4] = [1.0, 0.1, 0.1, 0.5];
const GREEN: [f32; 4] = [0.1, 1.0, 0.1, 0.5];

/// A tight clump of four 1 m sprites in `color`, drawn with `material`.
fn clump(material: Option<&str>, color: [f32; 4]) -> VfxSystem {
    let material = material.map_or(String::new(), |m| format!(", material: Some(\"{m}\")"));
    let [r, g, b, a] = color;
    let text = format!(
        "(version: 1, name: \"clump\", category: Ambient, bounds_m: 1.0, emitters: [(name: \
         \"e\", max_particles: 8, modules: [SpawnBurst(at_s: 0.0, count: 4), \
         Lifetime(min_s: 100.0, max_s: 100.0), ShapeBox(half_extents_m: (0.05, 0.05, 0.05)), \
         InitSize(min_m: 1.0, max_m: 1.0), ColorOverLife(keys: [(0.0, ({r}, {g}, {b}, {a}))]), \
         Sprite(blend: Alpha, soft_m: 0.0{material})])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

/// The rig with unlit vertex-colour materials `test.a` and `test.b` and their `.0` instances.
fn runs_rig() -> Option<Rig> {
    let mut rig = Rig::new(Vec::new())?;
    rig.floor_and_wall();
    {
        let mut rt = rig.runtime.lock().unwrap();
        for name in ["test.a", "test.b"] {
            rt.add_material(vertex_colour_material(
                name,
                ParticleLighting::Unlit,
                ParticleBlend::Alpha,
            ))
            .unwrap();
            rt.add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new(format!("{name}.0"), name),
            )
            .unwrap();
        }
    }
    rig.wait();
    Some(rig)
}

fn spawn(rig: &Rig, system: &VfxSystem, x: f64, z: f64) -> VfxInstanceId {
    let id = rig.vfx.load(system).expect("load");
    rig.vfx
        .spawn(SpawnVfx::new(id, at(x, 0.9, z), VfxSeed(3)))
        .expect("spawn")
}

fn settle(rig: &mut Rig) {
    for k in 1..=3 {
        rig.frame(k);
    }
    rig.wait();
    rig.frame(4);
}

/// The red clump (`test.a`) at depth `red_z`, the green one (`test.b`) at `green_z`: checks the
/// GPU against the twin composited far to near and returns how many overlap pixels the twin in
/// the reverse run order gets wrong, and how many there are.
fn red_and_green(red_z: f64, green_z: f64) -> Option<(usize, usize)> {
    let mut rig = runs_rig()?;
    rig.frame(0);
    let pre = rig.read().hdr();
    let red = spawn(&rig, &clump(Some("test.a.0"), RED), -0.05, red_z);
    let green = spawn(&rig, &clump(Some("test.b.0"), GREEN), 0.05, green_z);
    settle(&mut rig);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 2);
    let frame = rig.read();
    let (post, ids) = (frame.hdr(), frame.ids());
    // Run 0 is the farther clump.
    let (red_slot, green_slot) = if red_z < green_z { (0, 1) } else { (1, 0) };
    let mut all: Vec<Sprite> = sprites(&rig.particles(red), red_slot, RED);
    all.extend(sprites(&rig.particles(green), green_slot, GREEN));
    let cam = sprite_camera(&rig.view);
    let composite = |i: usize, reverse: bool| -> Option<([f32; 4], usize)> {
        let mut covers = covers(&rig.view, &cam, &all, i)?;
        if covers.is_empty() {
            return None;
        }
        if reverse {
            // The other run first, each run's own order kept.
            covers.sort_by_key(|(k, _)| std::cmp::Reverse(all[*k].slot));
        }
        let mut out = pre[i];
        for &(k, _) in &covers {
            let c = all[k].color;
            out = over(
                out,
                shade(UNLIT, [c[0], c[1], c[2]], [0.0; 3], c[3], [1.0; 3], 1.0),
            );
        }
        let slots: std::collections::BTreeSet<u32> =
            covers.iter().map(|(k, _)| all[*k].slot).collect();
        Some((out, slots.len()))
    };
    let (mut overlap, mut wrong) = (0, 0);
    for (i, &gpu) in post.iter().enumerate() {
        if neighbourhood_edge(&ids, rig.view.width, rig.view.height, i) {
            continue;
        }
        let Some((want, runs)) = composite(i, false) else {
            continue;
        };
        assert!(within(gpu, want), "pixel {i}: gpu {gpu:?} twin {want:?}");
        if runs == 2 {
            overlap += 1;
            if differs(gpu, composite(i, true).unwrap().0, 0.02) {
                wrong += 1;
            }
        }
    }
    Some((wrong, overlap))
}

#[test]
fn emitters_draw_back_to_front_by_material_run() {
    for (red_z, green_z) in [(-1.0, -0.4), (-0.4, -1.0)] {
        let Some((wrong, overlap)) = red_and_green(red_z, green_z) else {
            return;
        };
        assert!(overlap >= 100, "{overlap} overlap pixels");
        assert!(
            wrong as f32 >= 0.9 * overlap as f32,
            "{wrong} of {overlap} differ in the reverse order"
        );
    }

    // A, B, A' far to near are three runs; A' next to A merges them.
    let Some(mut rig) = runs_rig() else {
        return;
    };
    let a = clump(Some("test.a.0"), RED);
    spawn(&rig, &a, -0.3, -1.4);
    spawn(&rig, &clump(Some("test.b.0"), GREEN), 0.0, -1.0);
    let near = spawn(&rig, &a, 0.3, -0.4);
    settle(&mut rig);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 3);
    rig.vfx
        .set_transform(near, at(0.3, 0.9, -1.3), Quat::IDENTITY);
    rig.frame(5);
    rig.frame(6);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 2);
}

#[test]
fn missing_material_draws_the_default_sprite() {
    let shot = |material: Option<&str>| -> Option<(Rig, Vec<[f32; 4]>)> {
        let mut rig = runs_rig()?;
        spawn(&rig, &clump(material, RED), 0.0, -0.6);
        settle(&mut rig);
        let hdr = rig.read().hdr();
        Some((rig, hdr))
    };
    let Some((mut rig, missing)) = shot(Some("nope")) else {
        return;
    };
    let (plain_rig, plain) = shot(None).expect("second renderer");
    for (i, (a, b)) in missing.iter().zip(&plain).enumerate() {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "pixel {i}");
    }
    assert_eq!(rig.vfx.stats().material_missing, 1);
    assert_eq!(plain_rig.vfx.stats().material_missing, 0);

    // A Particle instance named `nope` draws from the next frame: a flat quad, not the dot.
    {
        let mut rt = rig.runtime.lock().unwrap();
        rt.add_instance(rig.r.scene_mut(), MaterialInstance::new("nope", "test.a"))
            .unwrap();
    }
    rig.wait();
    rig.frame(5);
    assert_eq!(rig.vfx.stats().material_missing, 0);
    let named = rig.read().hdr();
    let changed = named
        .iter()
        .zip(&missing)
        .filter(|(a, b)| differs(**a, **b, 0.02))
        .count();
    assert!(changed >= 20, "{changed} pixels changed");
}

#[test]
fn the_cook_matches_the_runtime_for_the_sprite_stage() {
    let Some(rig) = Rig::new(Vec::new()) else {
        return;
    };
    let from_runtime = rig.runtime.lock().unwrap().pso_manifest().unwrap();
    let mut cook = PsoCook::new(euc_materials::MaterialSettings::default());
    for material in default_sprite_materials() {
        cook.add_material(material).unwrap();
    }
    cook.add_particle_stage(sprite_stage()).unwrap();
    let from_cook = cook.manifest().unwrap();
    let labels = |m: &euc_materials::PsoManifest| -> Vec<String> {
        m.records.iter().map(|r| r.label.clone()).collect()
    };
    assert_eq!(labels(&from_cook), labels(&from_runtime));
    for (a, b) in from_cook.records.iter().zip(&from_runtime.records) {
        assert_eq!(a, b);
    }
    assert!(labels(&from_cook)
        .iter()
        .any(|l| l == "materials.vfx.sprite.alpha.particle.vfx_sprite"));
}

/// VFX-17: no standard material is lit at each pixel, so the sprite stage's pixel part adds no
/// record and changes no module: the cook of the standard library is, record for record, the
/// cook of the stages without one.
#[test]
fn the_pixel_part_leaves_the_standard_cook_as_it_was() {
    let cook = |pixel: bool| {
        let settings = euc_materials::MaterialSettings::default();
        let mut cook = PsoCook::new(settings);
        for material in euc_materials::MaterialLibrary::standard(settings).materials() {
            cook.add_material(material.clone()).unwrap();
        }
        let renderers = euc_vfx::VfxRenderer::ALL;
        for material in default_sprite_materials().into_iter().chain(
            renderers
                .map(euc_vfx::renderers::default_materials)
                .concat(),
        ) {
            cook.add_material(material).unwrap();
        }
        for mut stage in euc_vfx::particle_stages() {
            if !pixel {
                stage.pixel = None;
            }
            cook.add_particle_stage(stage).unwrap();
        }
        cook.manifest().unwrap()
    };
    let (with, without) = (cook(true), cook(false));
    assert!(with.records.len() > 60, "{}", with.records.len());
    assert_eq!(with.records, without.records);
    assert!(with.records.iter().all(|r| !r.label.ends_with("_pixel")));
}

#[test]
fn the_cook_takes_every_renderer_stage() {
    let mut cook = PsoCook::new(euc_materials::MaterialSettings::default());
    for material in default_sprite_materials() {
        cook.add_material(material).unwrap();
    }
    for renderer in euc_vfx::VfxRenderer::ALL {
        for material in euc_vfx::renderers::default_materials(renderer) {
            cook.add_material(material).unwrap();
        }
    }
    for stage in euc_vfx::particle_stages() {
        cook.add_particle_stage(stage).unwrap();
    }
    let labels: Vec<String> = cook
        .manifest()
        .unwrap()
        .records
        .iter()
        .map(|r| r.label.clone())
        .collect();
    for label in [
        "materials.vfx.sprite.alpha.particle.vfx_beam",
        "materials.vfx.ribbon.additive.particle.vfx_ribbon",
        "materials.vfx.mesh.solid.particle.vfx_mesh",
    ] {
        assert!(labels.iter().any(|l| l == label), "{label}: {labels:?}");
    }
}
