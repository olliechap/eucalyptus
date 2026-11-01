//! Occluding effects (VFX-11): gameplay sight-blocking volumes drawn under the competitive
//! smoke rules. The module spec's Smoke grenades and competitive fairness section holds the
//! rules; this file keeps each occluding effect's volume.

use euc_math::SightVolume;

use crate::world::{VfxInstanceId, VfxWorld};
use crate::VfxError;

/// The gameplay volume an occluding effect draws, and the colour it has where no particle is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occluder {
    pub volume: SightVolume,
    /// Linear RGB.
    pub colour: [f32; 3],
}

impl VfxWorld {
    /// Replaces a running occluding effect's volume; drawn from the next frame.
    pub fn set_occluder(&mut self, id: VfxInstanceId, occluder: Occluder) -> Result<(), VfxError> {
        let index = self
            .live_index(id)
            .ok_or(VfxError::UnknownInstance(id))?;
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
