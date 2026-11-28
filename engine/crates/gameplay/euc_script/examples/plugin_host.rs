//! A host for the plugin hot reload test: loads the first library, plays, swaps to the second,
//! plays, then tries the third, which must be refused with the second still running. Prints
//! one line per step for the test to read, the swap's migration of the fixture's reflected `Lap`
//! (SCRIPT-16) included.
//!
//! `cargo run -p euc_script --example plugin_host -- V1 V2 BAD`
//!
//! With `--first-load LATE V1` it loads LATE first, a library whose `register` adds a component
//! and a system and then panics. The load must be refused with none of the library's code left
//! in the world: the world then runs, snapshots, takes V1 and drops after LATE has unloaded.
//!
//! `cargo run -p euc_script --example plugin_host -- --first-load LATE V1`
//!
//! With `--setup-panics LATE V1` (SCRIPT-14) the world setup panics while LATE's refusal
//! replaces the world, so the load unwinds with LATE's code still in the caller's world: the
//! library must be leaked, not unloaded, and the world must keep running. Then a host that
//! loaded V1 is dropped before its world, which must keep running too.
//!
//! With `--names V1` (SCRIPT-15) the host takes the names V1 registered from the world, unloads
//! V1 and then prints the names, which must still be readable.
//!
//! With `--type-info V1` (SCRIPT-17) the host takes the type info of V1's reflected `Lap`, the
//! nested type of one of its fields and the access names of V1's system from the world,
//! unloads V1, prints them, loads V1 again, unloads it again and prints them once more: they
//! are the world's own copies, so they must still be readable each time.

use std::path::{Path, PathBuf};

use euc_ecs::{ComponentId, World, WorldDesc};
use euc_platform::DynLib;
use euc_script::ScriptHost;

/// Whether the library at `path` is mapped now: `true`, `false` or `unknown` where the
/// platform cannot say.
fn mapped(path: &Path) -> String {
    DynLib::is_loaded(path).map_or_else(|| "unknown".into(), |loaded| loaded.to_string())
}

/// Each entity's reflected `Lap`, as `field=value` pairs, in entity order.
fn laps(world: &World) -> String {
    let mut out = Vec::new();
    for e in world.entities() {
        if let Ok(Some(euc_reflect::Value::Struct { fields, .. })) = world.get_value(e, "Lap") {
            let pairs: Vec<String> = fields
                .iter()
                .map(|(name, value)| match value {
                    euc_reflect::Value::I64(v) => format!("{name}={v}"),
                    euc_reflect::Value::I32(v) => format!("{name}={v}"),
                    euc_reflect::Value::Str(v) => format!("{name}={v}"),
                    other => format!("{name}={other:?}"),
                })
                .collect();
            out.push(pairs.join(" "));
        }
    }
    out.join(",")
}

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

/// A first load that is refused after the library registered a component and a system.
fn first_load(late: &Path, v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    let kept = world.spawn();
    match host.load_plugin(late, &mut world) {
        Ok(r) => println!("late accepted v{}", r.version),
        Err(err) => println!("late refused: {err}"),
    }
    println!("late mapped {}", mapped(late));
    println!("running {}", host.plugin().is_some());
    let systems: Vec<&str> = world.system_names().collect();
    println!("systems [{}]", systems.join(","));
    let names: Vec<&str> = world.snapshot_names().collect();
    println!("components [{}]", names.join(","));
    // The refused library has unloaded. Anything of it left in the world would be called here.
    for _ in 0..4 {
        world.run_schedule();
    }
    println!(
        "entities {} kept={}",
        world.alive_count(),
        world.is_alive(kept)
    );
    println!("scores [{}]", scores(&world));
    world.despawn(kept).expect("despawn");
    let r = host.load_plugin(v1, &mut world).expect("load v1");
    println!("load {} v{}", r.name, r.version);
    for _ in 0..4 {
        world.run_schedule();
    }
    println!("scores {}", scores(&world));
    host.unload_plugin(&mut world).expect("unload");
    drop(world);
    println!("dropped");
}

/// A load that unwinds out of the host after its library registered code, and a host dropped
/// before its world (SCRIPT-14).
fn setup_panics(late: &Path, v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| -> World { panic!("the world setup fails") });
    let mut world = World::new(WorldDesc::default());
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        host.load_plugin(late, &mut world)
    }));
    println!("load unwound {}", caught.is_err());
    println!("running {}", host.plugin().is_some());
    println!("late mapped {}", mapped(late));
    let systems: Vec<&str> = world.system_names().collect();
    println!("systems [{}]", systems.join(","));
    // The library's system is still in the world. Had the unwind unloaded it, this would call
    // into unmapped memory.
    for _ in 0..4 {
        world.run_schedule();
    }
    println!("scores {}", scores(&world));
    drop(host);
    let mut host = ScriptHost::new();
    let mut other = World::new(WorldDesc::default());
    host.load_plugin(v1, &mut other).expect("load v1");
    drop(host);
    println!("v1 mapped {}", mapped(v1));
    for _ in 0..4 {
        other.run_schedule();
    }
    println!("scores {}", scores(&other));
    drop(other);
    drop(world);
    println!("dropped");
}

/// Names taken from a library plugin's world, read after the library is unloaded (SCRIPT-15).
fn names(v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    host.load_plugin(v1, &mut world).expect("load v1");
    world.run_schedule();
    let system: &'static str = world.system_names().next().expect("a system");
    let timed: &'static str = world.system_timings()[0].0;
    let components: Vec<&'static str> = (0..u16::MAX)
        .map_while(|id| world.component_name(ComponentId(id)))
        .collect();
    let reflected: Vec<&'static str> = world.reflected_names().collect();
    host.unload_plugin(&mut world).expect("unload");
    drop(world);
    println!("v1 mapped {}", mapped(v1));
    // Were these still pointers into V1, they would read unmapped memory here.
    println!("system {system} timed {timed}");
    println!("components [{}]", components.join(","));
    println!("reflected [{}]", reflected.join(","));
}

/// One line describing a type: its path, kind, version and each field with its type name, the
/// nested type's path and its attributes.
fn describe(info: &euc_reflect::TypeInfo) -> String {
    let fields: Vec<String> = info
        .fields
        .iter()
        .map(|field| {
            let nested = field.field_type().map_or("-", |nested| nested.path);
            format!("{}:{}={nested}", field.name, field.type_name)
        })
        .collect();
    format!(
        "{} {:?} v{} [{}]",
        info.path,
        info.kind,
        info.version,
        fields.join(",")
    )
}

/// Type info and system access taken from a library plugin's world, read after the library
/// is unloaded, and again after it has been loaded and unloaded once more (SCRIPT-17).
fn type_info(v1: &Path) {
    let take = |host: &mut ScriptHost| {
        let mut world = World::new(WorldDesc::default());
        host.load_plugin(v1, &mut world).expect("load v1");
        world.run_schedule();
        let info = world.reflected_info("Lap").expect("Lap is reflected");
        let desc = world
            .system_desc("fixture.play")
            .expect("the fixture's system");
        (world, info, desc)
    };
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let (mut world, info, desc) = take(&mut host);
    let nested = info
        .field("label")
        .and_then(euc_reflect::FieldInfo::field_type)
        .expect("label's type is recorded");
    host.unload_plugin(&mut world).expect("unload");
    drop(world);
    println!("v1 mapped {}", mapped(v1));
    // Were these still pointers into V1, they would read unmapped memory here.
    let print = |when: &str| {
        println!("{when} type {}", describe(info));
        println!("{when} nested {}", describe(nested));
        println!(
            "{when} access {} reads [{}] writes [{}]",
            desc.name,
            desc.reads.join(","),
            desc.writes.join(",")
        );
    };
    print("unloaded");
    let (mut again, info_again, _) = take(&mut host);
    // A library carries its own copy of the copies' set, so a new load makes a new copy.
    println!("reloaded {}", describe(info_again));
    host.unload_plugin(&mut again).expect("unload again");
    drop(again);
    println!("v1 mapped {}", mapped(v1));
    print("unloaded again");
}

fn main() {
    let paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    if let [flag, late, v1] = paths.as_slice()
        && flag.as_os_str() == "--first-load"
    {
        return first_load(late, v1);
    }
    if let [flag, late, v1] = paths.as_slice()
        && flag.as_os_str() == "--setup-panics"
    {
        return setup_panics(late, v1);
    }
    if let [flag, v1] = paths.as_slice()
        && flag.as_os_str() == "--names"
    {
        return names(v1);
    }
    if let [flag, v1] = paths.as_slice()
        && flag.as_os_str() == "--type-info"
    {
        return type_info(v1);
    }
    let [v1, v2, bad] = paths.as_slice() else {
        eprintln!(
            "usage: plugin_host V1 V2 BAD | plugin_host --first-load LATE V1 \
             | plugin_host --setup-panics LATE V1 | plugin_host --names V1 \
             | plugin_host --type-info V1"
        );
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
    println!("laps {}", laps(&world));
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
    for m in &r.migrations {
        let renamed: Vec<String> = m.renamed.iter().map(|(a, b)| format!("{a}>{b}")).collect();
        println!(
            "migrated {} renamed={} added={} reset={} removed={} lossy={}",
            m.type_name,
            renamed.join("+"),
            m.added.join("+"),
            m.reset.join("+"),
            m.removed.join("+"),
            m.lossy()
        );
    }
    println!("laps {}", laps(&world));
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
