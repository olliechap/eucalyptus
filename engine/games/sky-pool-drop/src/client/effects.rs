//! Particle effects through `mer_vfx`: the pool splash and the dust off the slab, from
//! `content/vfx/`. Particles are unlit and draw in nits, so each effect's colours (written as a
//! share of white) are scaled by the round's exposure when the effect is loaded for that round.

use std::collections::HashMap;
use std::path::Path;

use mer_math::{Vec3, WorldPos};
use mer_vfx::{EmitterModule, SpawnVfx, Vfx, VfxImportance, VfxSeed, VfxSystem, VfxSystemId};

use crate::round::Round;
use crate::session::GameEvent;

use super::world_view::{round_light, RoundLight};

/// The effects the game plays, by file name in `content/vfx/`.
pub const EFFECTS: [&str; 2] = ["splash", "slab_dust"];

/// The loaded effect assets and their per-round copies.
pub struct Effects {
    vfx: Vfx,
    assets: HashMap<&'static str, VfxSystem>,
    loaded: HashMap<(&'static str, Option<Round>), VfxSystemId>,
    spawned: u64,
    /// The pool's water level, where a splash starts.
    water_y: f64,
}

/// Scales an effect's colours from a share of white to nits at `light`'s exposure.
fn for_light(asset: &VfxSystem, light: &RoundLight) -> VfxSystem {
    let white = 1.0 / light.exposure().max(1e-9);
    // Unlit dust and spray would glow in the dark; at night they take some of the scene's dark.
    let k = if light.night { 0.35 * white } else { white };
    let mut out = asset.clone();
    for emitter in &mut out.emitters {
        for module in &mut emitter.modules {
            if let EmitterModule::ColorOverLife { keys } = module {
                for (_, c) in keys.iter_mut() {
                    c[0] *= k;
                    c[1] *= k;
                    c[2] *= k;
                }
            }
        }
    }
    out
}

impl Effects {
    /// Reads every effect in `vfx_dir`. A missing or bad file is reported and skipped.
    pub fn new(vfx: Vfx, vfx_dir: &Path, water_y: f64) -> Self {
        let mut assets = HashMap::new();
        for name in EFFECTS {
            let path = vfx_dir.join(format!("{name}.mvfx"));
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| VfxSystem::from_ron(&text).map_err(|e| e.to_string()))
            {
                Ok(asset) => {
                    assets.insert(name, asset);
                }
                Err(e) => eprintln!("sky-pool-drop: effect {}: {e}", path.display()),
            }
        }
        Self {
            vfx,
            assets,
            loaded: HashMap::new(),
            spawned: 0,
            water_y,
        }
    }

    fn system(&mut self, name: &'static str, round: Option<Round>) -> Option<VfxSystemId> {
        if let Some(id) = self.loaded.get(&(name, round)) {
            return Some(*id);
        }
        let asset = for_light(self.assets.get(name)?, &round_light(round));
        match self.vfx.load(&asset) {
            Ok(id) => {
                self.loaded.insert((name, round), id);
                Some(id)
            }
            Err(e) => {
                eprintln!("sky-pool-drop: effect {name}: {e}");
                None
            }
        }
    }

    /// Plays `name` at `at`.
    pub fn spawn(&mut self, name: &'static str, round: Option<Round>, at: WorldPos, tick: u64) {
        let Some(system) = self.system(name, round) else {
            return;
        };
        self.spawned += 1;
        let mut spawn = SpawnVfx::new(system, at, VfxSeed::from_event(self.spawned, tick, 0));
        spawn.importance = VfxImportance::LocalPlayer;
        spawn.tick = tick;
        if let Err(e) = self.vfx.spawn(spawn) {
            eprintln!("sky-pool-drop: effect {name}: {e}");
        }
    }

    /// Plays what this frame's game events look like, at Troy's feet.
    pub fn play(&mut self, events: &[GameEvent], round: Option<Round>, feet: WorldPos, tick: u64) {
        for event in events {
            match event {
                GameEvent::Splash(_) => {
                    // At the surface: by the time the event comes, the feet are under it.
                    let at = WorldPos(mer_math::DVec3::new(feet.0.x, self.water_y, feet.0.z));
                    self.spawn("splash", round, at, tick)
                }
                GameEvent::Slab(_) => self.spawn(
                    "slab_dust",
                    round,
                    feet.offset(Vec3::new(0.0, 0.2, 0.0)),
                    tick,
                ),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_effects_parse_and_scale_with_exposure() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("content/vfx");
        for name in EFFECTS {
            let text = std::fs::read_to_string(dir.join(format!("{name}.mvfx"))).unwrap();
            let asset = VfxSystem::from_ron(&text).unwrap();
            let day = for_light(&asset, &round_light(Some(Round::TierOne)));
            let night = for_light(&asset, &round_light(Some(Round::NightRun)));
            let first = |s: &VfxSystem| {
                s.emitters[0]
                    .modules
                    .iter()
                    .find_map(|m| match m {
                        EmitterModule::ColorOverLife { keys } => Some(keys[0].1),
                        _ => None,
                    })
                    .unwrap()
            };
            assert!(first(&day)[0] > 1000.0, "{name} in daylight is in nits");
            assert!(first(&night)[0] < first(&day)[0]);
            assert_eq!(first(&day)[3], first(&asset)[3], "alpha is not scaled");
        }
    }
}
