//! The atlas's size under a residency budget and memory pressure (REND-42).
//!
//! The atlas is a square of slots. Its largest size is `r.vt.atlas_size`; a texture budget
//! (a share of `ResidencyManager`'s texture budget, or one set directly) can hold it smaller,
//! and memory pressure scales what the budget allows by `r.vt.pressure_soft_pct`,
//! `r.vt.pressure_hard_pct` or `r.vt.pressure_critical_pct`. Rising pressure applies at the
//! next update; falling pressure applies only after it has stayed lower for
//! `r.vt.pressure_recover_frames`, so a level that flickers does not resize the atlas back and
//! forth. A side never drops below what the pinned top mips need.

use euc_memory::PressureLevel;

use crate::system::VtSettings;

/// Where the atlas's size comes from: a budget and the memory pressure it is under.
#[derive(Clone, Debug)]
pub struct VtBudget {
    budget_bytes: Option<u64>,
    wanted: PressureLevel,
    applied: PressureLevel,
    /// The lower level waiting to apply, and the frame it was first seen.
    relax_since: Option<(PressureLevel, u64)>,
}

impl Default for VtBudget {
    fn default() -> Self {
        Self {
            budget_bytes: None,
            wanted: PressureLevel::Ok,
            applied: PressureLevel::Ok,
            relax_since: None,
        }
    }
}

/// The share of the budget a pressure level leaves, in percent.
pub fn pressure_pct(settings: &VtSettings, level: PressureLevel) -> u32 {
    match level {
        PressureLevel::Ok => 100,
        PressureLevel::Soft => settings.pressure_soft_pct,
        PressureLevel::Hard => settings.pressure_hard_pct,
        PressureLevel::Critical => settings.pressure_critical_pct,
    }
}

impl VtBudget {
    pub fn budget_bytes(&self) -> Option<u64> {
        self.budget_bytes
    }

    pub fn set_budget_bytes(&mut self, bytes: Option<u64>) {
        self.budget_bytes = bytes;
    }

    /// The level last reported.
    pub fn wanted(&self) -> PressureLevel {
        self.wanted
    }

    /// The level the atlas is sized for.
    pub fn applied(&self) -> PressureLevel {
        self.applied
    }

    pub fn set_pressure(&mut self, level: PressureLevel) {
        self.wanted = level;
    }

    /// Moves the applied level toward the wanted one: up at once, down after the wanted
    /// level has stayed the same, and lower, for `recover_frames` frames.
    pub fn step(&mut self, frame: u64, recover_frames: u64) {
        if self.wanted >= self.applied {
            self.applied = self.applied.max(self.wanted);
            self.relax_since = None;
            return;
        }
        let since = match self.relax_since {
            Some((level, since)) if level == self.wanted => since,
            _ => {
                self.relax_since = Some((self.wanted, frame));
                frame
            }
        };
        if frame.saturating_sub(since) >= recover_frames {
            self.applied = self.wanted;
            self.relax_since = None;
        }
    }

    /// Slots a side the atlas should have: the largest square within the budget scaled by the
    /// applied pressure, no larger than `r.vt.atlas_size` allows, and no smaller than
    /// `floor_slots` (the pinned pages) needs.
    pub fn slots_per_side(&self, settings: &VtSettings, floor_slots: u32) -> u32 {
        let max_side = settings.slots_per_side();
        let slot_bytes = settings.slot_bytes();
        let budget_slots = self
            .budget_bytes
            .map_or(u64::MAX, |b| b / slot_bytes)
            .min(u64::from(max_side * max_side));
        let slots = budget_slots * u64::from(pressure_pct(settings, self.applied)) / 100;
        let side = (slots as f64).sqrt().floor() as u32;
        // Square roots of integers below 2^52 are exact in f64; correct the floor all the same.
        let side = (side.saturating_sub(1)..=side + 1)
            .rev()
            .find(|s| u64::from(*s) * u64::from(*s) <= slots)
            .unwrap_or(0);
        let floor_side = (1..=max_side)
            .find(|s| s * s >= floor_slots)
            .unwrap_or(max_side);
        side.clamp(floor_side.max(1), max_side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> VtSettings {
        VtSettings {
            atlas_size: 2048,
            ..VtSettings::default()
        }
    }

    #[test]
    fn pressure_rises_at_once_and_falls_after_the_recovery_frames() {
        let s = settings();
        let mut b = VtBudget::default();
        assert_eq!(b.slots_per_side(&s, 0), 15);
        b.set_pressure(PressureLevel::Hard);
        b.step(10, 5);
        assert_eq!(b.applied(), PressureLevel::Hard);
        // 225 slots at 50%: 112, so 10 a side.
        assert_eq!(b.slots_per_side(&s, 0), 10);
        b.set_pressure(PressureLevel::Ok);
        for frame in 11..16 {
            b.step(frame, 5);
            assert_eq!(b.applied(), PressureLevel::Hard, "frame {frame}");
        }
        // Pressure comes back before recovery: the clock starts again.
        b.set_pressure(PressureLevel::Soft);
        b.step(16, 5);
        assert_eq!(b.applied(), PressureLevel::Hard);
        b.set_pressure(PressureLevel::Ok);
        b.step(17, 5);
        b.set_pressure(PressureLevel::Critical);
        b.step(18, 5);
        assert_eq!(b.applied(), PressureLevel::Critical);
        b.set_pressure(PressureLevel::Ok);
        for frame in 19..24 {
            b.step(frame, 5);
        }
        assert_eq!(b.applied(), PressureLevel::Critical);
        b.step(24, 5);
        assert_eq!(b.applied(), PressureLevel::Ok);
        assert_eq!(b.slots_per_side(&s, 0), 15);
    }

    #[test]
    fn a_budget_caps_the_side_and_pinned_pages_floor_it() {
        let s = settings();
        let mut b = VtBudget::default();
        // 64 slots' bytes: 8 a side.
        b.set_budget_bytes(Some(64 * s.slot_bytes()));
        assert_eq!(b.slots_per_side(&s, 0), 8);
        b.set_budget_bytes(Some(0));
        assert_eq!(b.slots_per_side(&s, 0), 1);
        assert_eq!(b.slots_per_side(&s, 10), 4);
        b.set_budget_bytes(Some(u64::MAX));
        assert_eq!(b.slots_per_side(&s, 0), 15);
    }
}
