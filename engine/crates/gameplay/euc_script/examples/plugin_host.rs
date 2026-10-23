//! A host for the plugin hot reload test: loads the first library, plays, swaps to the second,
//! plays, then tries the third, which must be refused with the second still running. Prints
//! one line per step for the test to read.
//!
//! `cargo run -p euc_script --example plugin_host -- V1 V2 BAD`

use std::path::PathBuf;

use euc_ecs::{World, WorldDesc};
use euc_script::ScriptHost;

fn scores(world: &World) -> String {
    let snap = world.snapshot_ron().unwrap_or_default();
    let mut out = Vec::new();
    let mut rest = snap.as_str();
    while let Some(at) = rest.find("points:") {
        rest = &rest[at + 7..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        out.push(rest[..end].to_string());
    }
    out.join(",")
}

fn main() {
    let paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let [v1, v2, bad] = paths.as_slice() else {
        eprintln!("usage: plugin_host V1 V2 BAD");
        std::process::exit(2);
    };
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    let r = host.load_plugin(v1, &mut world).expect("load v1");
    println!("load {} v{}", r.name, r.version);
    for _ in 0..4 {
        world.run_schedule();
    }
    println!("scores {}", scores(&world));
    let r = host.swap_plugin(v2, &mut world).expect("swap to v2");
    println!(
        "swap v{} restored={} dropped={} entities={} load_us={} swap_us={}",
        r.version,
        r.types_restored,
        r.types_dropped.join("+"),
        r.entities,
        r.load_us,
        r.swap_us
    );
    world.run_schedule();
    println!("scores {}", scores(&world));
    match host.swap_plugin(bad, &mut world) {
        Ok(r) => println!("bad accepted v{}", r.version),
        Err(err) => println!("bad refused: {err}"),
    }
    let (name, version) = host.plugin().expect("a plugin runs");
    println!("running {name} v{version}");
    world.run_schedule();
    println!("scores {}", scores(&world));
    host.unload_plugin(&mut world).expect("unload");
    println!("unloaded {}", host.plugin().is_none());
}
