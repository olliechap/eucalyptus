//! Occluding effects (VFX-11): gameplay sight-blocking volumes drawn under the competitive
//! smoke rules. The module spec's Smoke grenades and competitive fairness section holds the
//! rules; this file keeps each occluding effect's volume.

use euc_math::SightVolume;

use crate::world::{VfxInstanceId, VfxWorld};
use crate::VfxError;

/// The most occluding effects that may run at once (VFX-22): the composite's per-pixel loop
/// reads at most this many, so a spawn past it is refused rather than drawn in part. It is
/// gameplay's cap on live sight blockers (VFX-25), so a game that spawns smoke through
/// `euc_gameplay::spawn_sight_blocker` should not normally reach this refusal. It still can for
/// a frame: an emitter added for a smoke that has not started, beside one that ends a tick later
/// on the drawn tick, is refused once and retried until the slot frees; and an `Occluding`
/// effect with no sight blocker (a `SpawnVfx` event) takes a slot gameplay does not count.
pub const MAX_OCCLUDERS: usize = euc_math::MAX_LIVE_SIGHT_BLOCKERS;

/// The gameplay volume an occluding effect draws, and the colour it has where no particle is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occluder {
    pub volume: SightVolume,
    /// Linear RGB.
    pub colour: [f32; 3],
}

impl Occluder {
    /// Whether the volume passes `SightVolume::is_valid`, the rule gameplay applies (GAME-47),
    /// and the colour is finite and non-negative. A NaN reaching the composite would blend NaN
    /// into the scene, so an invalid occluder is refused on spawn and `set_occluder` (VFX-22).
    pub fn is_valid(&self) -> bool {
        self.volume.is_valid() && self.colour.iter().all(|c| c.is_finite() && *c >= 0.0)
    }
}

impl VfxWorld {
    /// Replaces a running occluding effect's volume; drawn from the next frame.
    /// An invalid occluder is refused and the running volume kept.
    pub fn set_occluder(&mut self, id: VfxInstanceId, occluder: Occluder) -> Result<(), VfxError> {
        if !occluder.is_valid() {
            return Err(VfxError::InvalidOccluder);
        }
        let index = self.live_index(id).ok_or(VfxError::UnknownInstance(id))?;
        let instance = self.slots[index].live.as_mut().expect("live");
        if !instance.occluding() {
            return Err(VfxError::NotOccluding(id));
        }
        instance.set_occluder(occluder);
        Ok(())
    }

    /// The occluding effects running now, in slot order.
    pub fn occluders(&self) -> Vec<(VfxInstanceId, Occluder)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let occluder = slot.live.as_ref()?.occluder()?;
                Some((
                    VfxInstanceId {
                        index: index as u32,
                        generation: slot.generation,
                    },
                    occluder,
                ))
            })
            .collect()
    }
}
