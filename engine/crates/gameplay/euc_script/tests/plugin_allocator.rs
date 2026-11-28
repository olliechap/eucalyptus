//! A host whose global allocator is the engine's (`EucAllocator`, mimalloc) refuses plugin
//! libraries: a library allocates with the system allocator, and the host frees what it makes
//! (SCRIPT-14 item 5). A statically linked plugin shares the host's allocator and still loads.

use euc_ecs::{World, WorldDesc};
use euc_script::{GamePlugin, ScriptHost};

#[global_allocator]
static GLOBAL: euc_memory::EucAllocator = euc_memory::EucAllocator::new();

struct Game;

impl GamePlugin for Game {
    fn name(&self) -> &'static str {
        "static_game"
    }
    fn version(&self) -> u32 {
        1
    }
    fn register(&self, world: &mut World) {
        world.add_system("game.noop", |_: &mut World| {});
    }
}

#[test]
fn a_host_on_the_engine_allocator_refuses_plugin_libraries() {
    let mut host = ScriptHost::new();
    let mut world = World::new(WorldDesc::default());
    // Refused before the path is opened, so a missing file shows the check comes first.
    let missing = euc_verify_harness::scratch_dir("euc_no_such_plugin");
    let path = missing.join("euc_no_such_plugin_library.so");
    let err = host.load_plugin(&path, &mut world).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("EucAllocator"), "{text}");
    assert_eq!(host.plugin(), None);
    host.add_plugin(Box::new(Game), &mut world).unwrap();
    let err = host.swap_plugin(&path, &mut world).unwrap_err();
    assert!(err.to_string().contains("EucAllocator"), "{err}");
    assert_eq!(
        host.plugin(),
        Some(("static_game", 1)),
        "the static plugin still runs"
    );
}
