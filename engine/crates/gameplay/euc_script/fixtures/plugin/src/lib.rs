//! A game crate for the hot reload tests. `EUC_FIXTURE_VERSION` at build time picks what it
//! does: `1` scores 1 a tick and keeps a `Spin`, `2` scores 10 a tick and drops `Spin`,
//! `panic` panics in `register`, `late-panic` panics in `register` after it has added its
//! component and its system, and `crash` scores 1 a tick and panics in its system when a
//! score reaches 5, as a game with a bug does mid-run (engine MCP's process session tests).
//!
//! `pin` plays as `1` and also pins one of its functions ([`euc_kernel::code_pin`]) as a hook
//! held outside the world would (SCRIPT-31); its system drops the pin when only one entity is
//! left, which is how the host lets the holder go. `pin-panic` pins a hook whose holder never
//! lets it go (the pin is forgotten) and then panics in `register`, so the pin outlives its
//! refused load. `pin-early` pins a hook when the entry point makes the plugin, before any
//! `register`, and keeps it for as long as the plugin lives. `pin` also holds a value of its own
//! type as an engine trait object, pinned through the trait's provided method, and one pinned
//! by its type (SCRIPT-32), so the host can check that both pins lie inside this library's
//! image. It links `euc_diagnostics`, as a game does, with Tracy's C++ client off: a host built
//! with diagnostics' `tracy` feature makes `dlclose` a no-op on Linux and unmaps no library.
//!
//! Every build also keeps a reflected `Lap` (SCRIPT-16), whose layout changes in `2`: `count` is
//! renamed `laps`, `best` is added with a default and `label` is removed on purpose, so a swap
//! from `1` to `2` migrates it.

use std::sync::{Arc, Mutex};

use euc_diagnostics as _;
use euc_ecs::{Component, World};
use euc_kernel::code_pin::CodePin;
use euc_script::{export_plugin, GamePlugin};
use serde::{Deserialize, Serialize};

const VERSION: &str = match option_env!("EUC_FIXTURE_VERSION") {
    Some(v) => v,
    None => "1",
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub points: i64,
}
impl Component for Score {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spin {
    pub rate: i64,
}
impl Component for Spin {}

/// `Lap` before build `2`.
pub mod lap_v1 {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "script_fixture_plugin::Lap")]
    pub struct Lap {
        pub count: i64,
        pub label: String,
    }
    impl euc_ecs::Component for Lap {}
}

/// `Lap` in build `2`: `count` renamed, `best` added with a default, `label` removed.
pub mod lap_v2 {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    #[reflect(path = "script_fixture_plugin::Lap")]
    #[reflect(attr(removed = "label"))]
    pub struct Lap {
        #[reflect(attr(renamed_from = "count"))]
        pub laps: i64,
        #[reflect(default)]
        pub best: i32,
    }
    impl euc_ecs::Component for Lap {}
}

/// The pinned hook. Never called: only its address matters.
pub fn doors_hook(tick: u64) -> u64 {
    tick.wrapping_mul(0x5c31)
}

/// A value of this library's own type, held as an engine trait object (SCRIPT-32).
struct FixtureHook;

impl euc_kernel::code_pin::CrossCrateProbe for FixtureHook {}

/// The two SCRIPT-32 pins on [`FixtureHook`], each kept with its value as a holder keeps it:
/// one through the engine trait's provided method ([`euc_kernel::code_pin_method!`]), called
/// on a trait object as `ReplicationClient::add_sink` does, and one by its type, as a generic
/// registration such as `ReplicationServer::add_policy` does.
fn hook_pins() -> Vec<Box<dyn Send>> {
    use euc_kernel::code_pin::{CrossCrateProbe, Pinned};
    let hook: Box<dyn CrossCrateProbe> = Box::new(FixtureHook);
    let pin = CrossCrateProbe::code_pin(&*hook, "`fixture::Hook` trait object");
    vec![
        Box::new(Pinned::new(hook, pin)),
        Box::new(Pinned::of(
            FixtureHook,
            "`fixture::Hook` pinned by its type",
        )),
    ]
}

/// A pin on [`doors_hook`], as a holder outside the world keeps one.
fn doors_pin() -> CodePin {
    let hook: fn(u64) -> u64 = doors_hook;
    CodePin::new("`fixture::Doors` keyframe hook", hook as usize)
}

pub struct Fixture {
    /// The `pin-early` build's pin, made in the entry point.
    _early: Option<CodePin>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            _early: (VERSION == "pin-early").then(doors_pin),
        }
    }

    fn step() -> i64 {
        if VERSION == "2" {
            10
        } else {
            1
        }
    }
}

impl GamePlugin for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }

    fn version(&self) -> u32 {
        VERSION.parse().unwrap_or(0)
    }

    fn register(&self, world: &mut World) {
        assert!(VERSION != "panic", "the fixture refuses to register");
        // The pin stands for a hook held outside the world; the system lets it go.
        let held: Arc<Mutex<Vec<Box<dyn Send>>>> = Arc::new(Mutex::new(Vec::new()));
        if VERSION == "pin" {
            let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
            held.push(Box::new(doors_pin()));
            held.extend(hook_pins());
        }
        if VERSION == "pin-panic" {
            std::mem::forget(doors_pin());
        }
        assert!(
            VERSION != "pin-panic",
            "the fixture fails after pinning a hook"
        );
        world.register_reflected::<Score>("Score");
        let spin = VERSION == "1";
        if spin {
            world.register_reflected::<Spin>("Spin");
        }
        if VERSION == "2" {
            world.register_reflect::<lap_v2::Lap>();
        } else {
            world.register_reflect::<lap_v1::Lap>();
        }
        // The access names come from this library, so a host can check it keeps its own
        // copies of them (SCRIPT-17).
        let desc = euc_ecs::SystemDesc {
            name: "fixture.play",
            reads: &["script_fixture_plugin::Lap"],
            writes: &["Score", "Spin"],
        };
        world.add_system_with(desc, move |world: &mut World| {
            if world.alive_count() == 0 {
                for n in 0..3 {
                    let e = world.spawn();
                    let _ = world.insert(e, Score { points: 0 });
                    if VERSION != "2" {
                        let lap = lap_v1::Lap {
                            count: n + 1,
                            label: "lap".into(),
                        };
                        let _ = world.insert(e, lap);
                    }
                    if spin {
                        let _ = world.insert(e, Spin { rate: 5 });
                    }
                }
                return;
            }
            if world.alive_count() == 1 {
                held.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            let mut scores = world.query::<&mut Score>();
            for score in scores.iter_mut(world) {
                score.points += Fixture::step();
                assert!(
                    VERSION != "crash" || score.points < 5,
                    "the fixture crashes at score 5"
                );
            }
        });
        assert!(
            VERSION != "late-panic",
            "the fixture fails after registering"
        );
    }
}

export_plugin!(Fixture::new());
