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
//!
//! With `--leak N V1` (SCRIPT-17, review S1) the host loads and unloads V1 N times and prints
//! what each reload leaks: the bytes of the world's copies of V1's reflected types, names and
//! access lists, how many of those bytes are copies no earlier load made (0 since SCRIPT-23:
//! a library registers through the host's interners), and the process's resident growth per
//! reload (Linux), after a warm-up.
//!
//! With `--pins PIN V1` (SCRIPT-31) the host loads PIN, a build that pins one of its functions
//! as a hook held outside the world would. Unloading it and swapping it for V1 must be refused,
//! naming the hook, with PIN still running; once the pin drops (PIN drops it when one entity is
//! left) the unload goes through and the library is unmapped.
//!
//! With `--pin-early EARLY` (SCRIPT-31) the host loads EARLY, which pins a hook when its entry
//! point makes the plugin, before `register`: the pin must be the host's, so unloading EARLY
//! is refused, naming the hook.
//!
//! With `--pin-panic PINPANIC V1` (SCRIPT-31) the host loads PINPANIC, which pins a hook and
//! then panics in `register`. The refused load must leak the library rather than unmap it,
//! name the hook, and refuse every later load (V1) until the process restarts.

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
    // The library registers through the host's interners (SCRIPT-23), so the new load is
    // handed the copy the first one made.
    println!("reloaded {}", describe(info_again));
    println!("reloaded same copy {}", std::ptr::eq(info, info_again));
    host.unload_plugin(&mut again).expect("unload again");
    drop(again);
    println!("v1 mapped {}", mapped(v1));
    print("unloaded again");
}

/// The bytes a detached copy of `info` holds, and every type it reaches once each (`seen`):
/// the descriptions themselves, their slices, their text and one cell per nested type.
fn copy_bytes(info: &'static euc_reflect::TypeInfo, seen: &mut Vec<usize>) -> usize {
    use std::mem::size_of;
    let at = std::ptr::from_ref(info) as usize;
    if seen.contains(&at) {
        return 0;
    }
    seen.push(at);
    let attrs = |attrs: &[euc_reflect::Attr]| -> usize {
        attrs
            .iter()
            .map(|a| size_of::<euc_reflect::Attr>() + a.key.len() + a.value.map_or(0, str::len))
            .sum()
    };
    let cell = size_of::<std::sync::OnceLock<&'static euc_reflect::TypeInfo>>();
    let fields = |fields: &'static [euc_reflect::FieldInfo], seen: &mut Vec<usize>| -> usize {
        fields
            .iter()
            .map(|f| {
                size_of::<euc_reflect::FieldInfo>()
                    + f.name.len()
                    + f.type_name.len()
                    + f.doc.len()
                    + attrs(f.attrs)
                    + std::mem::size_of_val(f.editor_hints)
                    + f.field_type().map_or(0, |t| cell + copy_bytes(t, seen))
            })
            .sum()
    };
    let mut bytes = size_of::<euc_reflect::TypeInfo>()
        + info.name.len()
        + info.path.len()
        + attrs(info.attrs)
        + fields(info.fields, seen);
    for v in info.variants {
        bytes += size_of::<euc_reflect::VariantInfo>() + v.name.len() + fields(v.fields, seen);
    }
    if let Some(element) = info.element_type() {
        bytes += cell + copy_bytes(element, seen);
    }
    bytes
}

/// This process's resident bytes, where the platform says (Linux).
fn resident() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

/// What one reload of `v1` leaks (SCRIPT-17, review S1; SCRIPT-23): the copies' bytes,
/// counted from the world's descriptions, the bytes of those copies that no earlier load made
/// (each name, list and description counted once, by address), and the resident growth per
/// reload over `n` reloads after a warm-up.
fn leak(n: usize, v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    // Every copy any load has handed out, by address.
    let mut known: Vec<usize> = Vec::new();
    let mut cycle = || -> (usize, usize) {
        let mut world = World::new(WorldDesc::default());
        host.load_plugin(v1, &mut world).expect("load v1");
        world.run_schedule();
        let mut seen = Vec::new();
        let mut bytes = 0;
        let mut fresh = 0;
        let mut count = |at: usize, size: usize, known: &mut Vec<usize>| {
            bytes += size;
            if !known.contains(&at) {
                known.push(at);
                fresh += size;
            }
        };
        let reflected: Vec<&'static str> = world.reflected_names().collect();
        for name in &reflected {
            count(name.as_ptr() as usize, name.len(), &mut known);
            if let Ok(info) = world.reflected_info(name) {
                let size = copy_bytes(info, &mut seen);
                count(std::ptr::from_ref(info) as usize, size, &mut known);
            }
        }
        let systems: Vec<&'static str> = world.system_names().collect();
        for system in systems {
            count(system.as_ptr() as usize, system.len(), &mut known);
            if let Some(desc) = world.system_desc(system) {
                for names in [desc.reads, desc.writes] {
                    let size =
                        std::mem::size_of_val(names) + names.iter().map(|n| n.len()).sum::<usize>();
                    count(names.as_ptr() as usize, size, &mut known);
                }
            }
        }
        let components: Vec<&'static str> = (0..u16::MAX)
            .map_while(|id| world.component_name(ComponentId(id)))
            .collect();
        for name in components {
            count(name.as_ptr() as usize, name.len(), &mut known);
        }
        host.unload_plugin(&mut world).expect("unload");
        drop(world);
        (bytes, fresh)
    };
    let (copies, _) = cycle();
    let mut grown = 0;
    for _ in 0..10 {
        let (bytes, fresh) = cycle();
        assert_eq!(bytes, copies, "every load hands out the same copies");
        grown += fresh;
    }
    let before = resident();
    for _ in 0..n {
        grown += cycle().1;
    }
    let reloads = n + 10;
    match (before, resident()) {
        (Some(before), Some(after)) => println!(
            "copies {copies} bytes per load; new copies {grown} bytes over {reloads} reloads; \
             resident {} bytes per reload over {n}",
            after.saturating_sub(before) / n as u64
        ),
        _ => println!(
            "copies {copies} bytes per load; new copies {grown} bytes over {reloads} reloads; \
             resident unknown"
        ),
    }
}

/// The span of the library at `path`, from its plugin header, and the pins inside it. Opening
/// it again only adds a reference to the mapped image.
fn pins_in_image(path: &Path) -> String {
    let lib = DynLib::open(path).expect("open again");
    match lib.image_range(euc_script::PLUGIN_HEADER_SYMBOL) {
        Some(range) => {
            let here = pins_in_image as fn(&Path) -> String as usize;
            format!(
                "pins in image [{}] host code inside {}",
                euc_kernel::code_pin::pins_in(range.clone()).join(","),
                range.contains(&here)
            )
        }
        None => "pins in image unknown".into(),
    }
}

/// A plugin whose hook is pinned is refused an unload and a swap until the pin drops.
fn pins(pin: &Path, v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    let r = host.load_plugin(pin, &mut world).expect("load pin");
    println!("load {} v{}", r.name, r.version);
    println!("{}", pins_in_image(pin));
    for _ in 0..4 {
        world.run_schedule();
    }
    match host.unload_plugin(&mut world) {
        Ok(()) => println!("unload accepted"),
        Err(err) => println!("unload refused: {err}"),
    }
    println!("running {}", host.plugin().is_some());
    match host.swap_plugin(v1, &mut world) {
        Ok(r) => println!("swap accepted v{}", r.version),
        Err(err) => println!("swap refused: {err}"),
    }
    world.run_schedule();
    println!("scores {}", scores(&world));
    // Let the holder go: the build drops its pin when one entity is left.
    let entities: Vec<_> = world.entities().collect();
    for e in &entities[1..] {
        world.despawn(*e).expect("despawn");
    }
    world.run_schedule();
    match host.unload_plugin(&mut world) {
        Ok(()) => println!("unload accepted"),
        Err(err) => println!("unload refused: {err}"),
    }
    println!("pin mapped {}", mapped(pin));
    println!("poisoned {}", host.plugin_poisoned().is_some());
}

/// A plugin that pinned a hook in its entry point, before the host's `register`.
fn pin_early(early: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    let r = host.load_plugin(early, &mut world).expect("load pin-early");
    println!("load {} v{}", r.name, r.version);
    println!("{}", pins_in_image(early));
    world.run_schedule();
    match host.unload_plugin(&mut world) {
        Ok(()) => println!("unload accepted"),
        Err(err) => println!("unload refused: {err}"),
    }
    println!("running {}", host.plugin().is_some());
}

/// A refused load whose `register` pinned a hook before it panicked.
fn pin_panic(pin_panic: &Path, v1: &Path) {
    let mut host = ScriptHost::new();
    host.set_world_setup(|| World::new(WorldDesc::default()));
    let mut world = World::new(WorldDesc::default());
    match host.load_plugin(pin_panic, &mut world) {
        Ok(r) => println!("pin-panic accepted v{}", r.version),
        Err(err) => println!("pin-panic refused: {err}"),
    }
    println!("pin-panic mapped {}", mapped(pin_panic));
    println!("poisoned {}", host.plugin_poisoned().unwrap_or("no"));
    match host.load_plugin(v1, &mut world) {
        Ok(r) => println!("v1 accepted v{}", r.version),
        Err(err) => println!("v1 refused: {err}"),
    }
    println!("v1 mapped {}", mapped(v1));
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
    if let [flag, pin, v1] = paths.as_slice()
        && flag.as_os_str() == "--pins"
    {
        return pins(pin, v1);
    }
    if let [flag, early] = paths.as_slice()
        && flag.as_os_str() == "--pin-early"
    {
        return pin_early(early);
    }
    if let [flag, pin, v1] = paths.as_slice()
        && flag.as_os_str() == "--pin-panic"
    {
        return pin_panic(pin, v1);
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
    if let [flag, n, v1] = paths.as_slice()
        && flag.as_os_str() == "--leak"
    {
        let n = n
            .to_str()
            .and_then(|n| n.parse().ok())
            .expect("--leak N V1");
        return leak(n, v1);
    }
    let [v1, v2, bad] = paths.as_slice() else {
        eprintln!(
            "usage: plugin_host V1 V2 BAD | plugin_host --first-load LATE V1 \
             | plugin_host --setup-panics LATE V1 | plugin_host --names V1 \
             | plugin_host --type-info V1 | plugin_host --leak N V1 \
             | plugin_host --pins PIN V1 | plugin_host --pin-early EARLY \
             | plugin_host --pin-panic PINPANIC V1"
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
