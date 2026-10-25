//! Times one launch's pipeline compiles with the on-disk pipeline cache (RHI-05), for the
//! measurement RHI-05 needs before `done`: on a real Vulkan driver, a launch with the driver
//! blob against one without it. Run it once per launch you want to time:
//!
//! ```text
//! cargo run --release -p euc_materials --example pso_cache_timing -- --cache <file.mpso>
//! ```
//!
//! It cooks the PSO payload of the standard material library (every material in both cull
//! states, as a game's install-time warm-up gets it), opens a Vulkan device with `--cache` as
//! `rhi.pso_cache_path` (omit `--cache` for no on-disk cache), prewarms every pipeline of the
//! payload, saves the cache, and prints one line of `key=value` results. Only the prewarm is in
//! `compile_ms`; the cook happens before the clock starts.

use std::path::PathBuf;
use std::time::Instant;

use euc_materials::{MaterialLibrary, MaterialSettings, PsoCook, PsoPrewarmer};
use euc_rhi::{BackendPreference, DeviceDesc, Instance, InstanceDesc};

fn main() {
    let mut cache = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cache" => cache = args.next().map(PathBuf::from),
            other => {
                eprintln!("unknown argument {other}; usage: pso_cache_timing [--cache <file>]");
                std::process::exit(2);
            }
        }
    }
    let settings = MaterialSettings::default();
    let mut cook = PsoCook::new(settings);
    let mut materials = 0;
    for material in MaterialLibrary::standard(settings).materials() {
        cook.add_material_both_sides(material.clone())
            .expect("standard material");
        materials += 1;
    }
    let payload = std::env::temp_dir().join(format!("pso_cache_timing_{}", std::process::id()));
    let manifest = cook.cook(&payload).expect("cook the payload");

    let start = Instant::now();
    let instance = Instance::new(&InstanceDesc {
        backend: BackendPreference::Vulkan,
        ..InstanceDesc::default()
    })
    .expect("a Vulkan instance");
    let adapter = instance.best_adapter().expect("a Vulkan adapter");
    let info = instance
        .adapters()
        .into_iter()
        .find(|a| a.id == adapter)
        .map(|a| {
            format!(
                "{} ({:?}, driver {})",
                a.name, a.device_type, a.driver_version
            )
        })
        .unwrap_or_default();
    let device = instance
        .create_device(
            adapter,
            &DeviceDesc {
                pso_cache: cache.clone(),
                ..DeviceDesc::default()
            },
        )
        .expect("device");
    let device_ms = start.elapsed().as_secs_f64() * 1e3;
    let report = device.pipeline_cache().disk_report();

    let compile_start = Instant::now();
    let prewarmer = PsoPrewarmer::from_payload(&device, &payload).expect("payload");
    let (_, errors) = prewarmer.prewarm_all(&manifest);
    for error in &errors {
        eprintln!("prewarm error: {error}");
    }
    let compile_ms = compile_start.elapsed().as_secs_f64() * 1e3;
    let stats = device.pipeline_cache().stats();
    let saved = device.pipeline_cache().save_to_disk().unwrap_or(0);
    let _ = std::fs::remove_dir_all(&payload);

    eprintln!("adapter: {info}");
    if let Some(report) = &report {
        eprintln!("disk cache: {report:?}");
    }
    println!(
        "device_ms={device_ms:.1} compile_ms={compile_ms:.1} materials={materials} \
         pipelines={} ready={} failed={} disk_hits={} disk_misses={} \
         blocking_compiles={} background_compiles={} compile_micros={} blob_in_bytes={} \
         driver_cache={} cache_bytes_saved={saved}",
        stats.entries,
        stats.ready,
        stats.failed,
        stats.disk_hits,
        stats.disk_misses,
        stats.blocking_compiles,
        stats.background_compiles,
        stats.compile_micros,
        report.as_ref().map_or(0, |r| r.blob_bytes),
        report.as_ref().is_some_and(|r| r.driver_cache),
    );
}
