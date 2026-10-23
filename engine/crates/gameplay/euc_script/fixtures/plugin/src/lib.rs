//! A game crate for the hot reload tests. `EUC_FIXTURE_VERSION` at build time picks what it
//! does: `1` scores 1 a tick and keeps a `Spin`, `2` scores 10 a tick and drops `Spin`, and
//! `panic` panics in `register`.

use euc_ecs::{Component, World};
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

pub struct Fixture;

impl Fixture {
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
        world.register_reflected::<Score>("Score");
        let spin = VERSION == "1";
        if spin {
            world.register_reflected::<Spin>("Spin");
        }
        world.add_system("fixture.play", move |world: &mut World| {
            if world.alive_count() == 0 {
                for _ in 0..3 {
                    let e = world.spawn();
                    let _ = world.insert(e, Score { points: 0 });
                    if spin {
                        let _ = world.insert(e, Spin { rate: 5 });
                    }
                }
                return;
            }
            let mut scores = world.query::<&mut Score>();
            for score in scores.iter_mut(world) {
                score.points += Fixture::step();
            }
        });
    }
}

export_plugin!(Fixture);
