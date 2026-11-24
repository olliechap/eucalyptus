//! REND-30: once nothing changes, `MaterialRuntime::begin_frame` walks the instances and chooses
//! the frame's decal runs without a heap allocation: `update_decals` refills lists kept on the
//! runtime, and `update_instances` keeps the instances' names instead of cloning them.
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

mod common;

use common::rig::{at, constant, down, settings, view, Scene};
use euc_materials::{
    standard_material, DecalChannels, DecalDesc, Material, MaterialDomain, MaterialGraph,
    MaterialInstance, ParameterValue, STANDARD_OPAQUE,
};
use euc_math::Vec3;
use euc_memory::CountingAllocator;
use euc_renderer::MaterialId;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn decal(name: &str, base: [f32; 3]) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    let c = constant(&mut g, &base);
    g.connect_output(c, "out", "base_color");
    let mut material = Material::new(name, g);
    material.decal.channels = DecalChannels::BASE_COLOR;
    material
}

fn main() {
    let Some(mut s) = Scene::new(settings(), false, |_| Vec::new()) else {
        println!("decal steady state: no adapter, skipped");
        return;
    };
    let (grey, red, blue): (MaterialId, MaterialId, MaterialId) = {
        let mut rt = s.runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        let grey = rt
            .add_instance(
                s.r.scene_mut(),
                MaterialInstance::new("grey", STANDARD_OPAQUE)
                    .with("roughness_factor", ParameterValue::Float(0.5)),
            )
            .unwrap();
        rt.add_material(decal("red", [1.0, 0.0, 0.0])).unwrap();
        rt.add_material(decal("blue", [0.0, 0.0, 1.0])).unwrap();
        let red = rt
            .add_instance(s.r.scene_mut(), MaterialInstance::new("red.i", "red"))
            .unwrap();
        let blue = rt
            .add_instance(s.r.scene_mut(), MaterialInstance::new("blue.i", "blue"))
            .unwrap();
        (grey, red, blue)
    };
    s.spawn_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0), grey);
    let decals = s.runtime.lock().unwrap().decals();
    // Decals of two materials, and one naming a surface instance that is counted invalid.
    for (i, material) in [red, red, blue, blue, red, grey].into_iter().enumerate() {
        let mut d = DecalDesc::new(material, at(i as f64 * 0.3 - 0.8, 0.0, 0.0), down());
        d.size_m = Vec3::new(0.4, 0.4, 0.6);
        decals.add(d).unwrap();
    }
    s.settle(&view(at(0.0, 2.0, 2.0), at(0.0, 0.0, 0.0)));
    let mut rt = s.runtime.lock().unwrap();
    // The decal order and records upload on the first frame after a change.
    for _ in 0..3 {
        rt.begin_frame(s.r.scene_mut()).unwrap();
    }
    let counters = rt.counters();
    assert_eq!(
        (counters.decals_drawn, counters.decals_invalid),
        (5, 1),
        "the decals are drawn and counted"
    );
    let runs = rt.frame_decals().len();
    // Decals order by sort, then material, then age: one run per material.
    assert_eq!(runs, 2, "a run of red and one of blue");
    let before = GLOBAL.report().allocations;
    for _ in 0..100 {
        rt.begin_frame(s.r.scene_mut()).unwrap();
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(rt.frame_decals().len(), runs);
    assert_eq!(
        allocated, 0,
        "100 steady frames of decals allocated {allocated} times"
    );
    println!("decal steady state: 100 frames of decals allocate nothing");
}
