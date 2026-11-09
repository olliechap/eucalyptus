//! Smoke drawn at its gameplay volume (GAME-44, VFX-11). A [`euc_gameplay::SightBlocker`] is the
//! authority on where smoke blocks sight; the `Occluding` [`euc_vfx::Emitter`] on its entity
//! draws it. Every frame, [`SMOKE_OCCLUDERS`] sets that emitter's occluder volume to the
//! blocker's volume at the drawn tick, keeping its colour, so a client draws smoke exactly where
//! the server's sight stops. A finished volume draws nothing until the game despawns it.

use euc_ecs::{ScheduleLabel, SystemDesc, World};
use euc_vfx::{Emitter, VfxImportance};

/// The frame system that sets smoke emitters' occluders from their gameplay volumes.
pub const SMOKE_OCCLUDERS: &str = "client.smoke_occluders";

/// Sets the occluder volume of the `Occluding` emitter on each sight blocker's entity to the
/// blocker's volume at `tick`, keeping its colour. An emitter is written only when its volume
/// changes. Returns how many it wrote.
pub fn draw_smoke(world: &mut World, tick: u64) -> u32 {
    let mut written = 0;
    for (entity, volume) in euc_gameplay::smoke_volumes_at(world, tick) {
        let Some(emitter) = world.get::<Emitter>(entity) else {
            continue;
        };
        if emitter.importance != VfxImportance::Occluding {
            continue;
        }
        let Some(occluder) = emitter.occluder else {
            continue;
        };
        if occluder.volume == volume {
            continue;
        }
        let mut emitter = emitter.clone();
        emitter.occluder = Some(euc_vfx::Occluder { volume, ..occluder });
        if world.insert(entity, emitter).is_ok() {
            written += 1;
        }
    }
    written
}

/// Adds [`SMOKE_OCCLUDERS`] to the frame schedule: [`draw_smoke`] at the gameplay sight tick
/// ([`euc_gameplay::sight_tick`]), once per world.
pub fn install_smoke_occluders(world: &mut World) {
    if world.system_names().any(|n| n == SMOKE_OCCLUDERS) {
        return;
    }
    world.add_scheduled_system(
        ScheduleLabel::Frame,
        SystemDesc {
            name: SMOKE_OCCLUDERS,
            reads: &[],
            writes: &[],
        },
        |world: &mut World| {
            let tick = euc_gameplay::sight_tick(world);
            draw_smoke(world, tick);
        },
    );
}
