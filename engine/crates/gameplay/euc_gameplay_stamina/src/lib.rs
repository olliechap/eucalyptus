//! A stamina meter for sprinting, dodging or any action that tires (GAME-36): it drains while
//! used, waits before it refills, and once empty stays exhausted until it has refilled to a
//! recovery fraction. It steps on the fixed tick with plain arithmetic, so it is deterministic.
//!
//! One type for every pawn (GAME-51): `euc_gameplay`'s 3D sprint and `euc_gameplay_topdown`'s
//! walker both use it. This crate depends on nothing but serde, so the lean 2D client links no
//! physics through it.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

fn valid_dt(dt: f32) -> bool {
    dt > 0.0 && dt.is_finite()
}

/// A rate or amount: negative or not finite counts as 0.
fn rate(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

/// How a [`Stamina`] meter drains and refills. Rates are units a second; negative or
/// non-finite values count as 0, and `recover_fraction` is clamped to 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaminaParams {
    /// The full meter.
    pub max: f32,
    /// Used a second while the action is held.
    pub drain: f32,
    /// Regained a second once the delay has passed.
    pub regen: f32,
    /// Seconds after the last use before the meter refills.
    pub regen_delay_s: f32,
    /// After running empty, the fraction of `max` the meter must refill to before it can be
    /// used again.
    pub recover_fraction: f32,
}

impl Default for StaminaParams {
    /// A 4-second sprint that refills in 2.5 seconds after a 1-second rest, usable again at 30 %.
    fn default() -> Self {
        Self {
            max: 1.0,
            drain: 0.25,
            regen: 0.4,
            regen_delay_s: 1.0,
            recover_fraction: 0.3,
        }
    }
}

/// A stamina meter: its value, the time since it was last used, and whether it is exhausted.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamina {
    value: f32,
    since_use_s: f32,
    exhausted: bool,
}

impl Stamina {
    /// A full, rested meter.
    pub fn full(params: &StaminaParams) -> Self {
        Self {
            value: rate(params.max),
            since_use_s: f32::INFINITY,
            exhausted: false,
        }
    }

    /// A meter from the parts [`parts`](Self::parts) returned (GAME-53): a networked pawn's
    /// meter travels as these three values, so its owner predicts the meter it was sent. The
    /// value is held as [`step`](Self::step) holds it, never below 0: a negative or non-finite
    /// value is 0, and a negative or NaN `since_use_s` is 0 (a meter just used). `INFINITY`, a
    /// rested meter's `since_use_s`, is kept. Every meter `step` or `spend` can make comes back
    /// from its parts exactly.
    pub fn from_parts(value: f32, since_use_s: f32, exhausted: bool) -> Self {
        Self {
            value: if value.is_finite() && value > 0.0 {
                value
            } else {
                0.0
            },
            since_use_s: if since_use_s >= 0.0 { since_use_s } else { 0.0 },
            exhausted,
        }
    }

    /// The meter's parts: its value, the seconds since it was last used (`INFINITY` for a meter
    /// never used) and whether it is exhausted. [`from_parts`](Self::from_parts) is the inverse.
    pub fn parts(&self) -> (f32, f32, bool) {
        (self.value, self.since_use_s, self.exhausted)
    }

    /// What is left, 0 to `max`.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// What is left as a fraction of `max`, 0 to 1 (0 for a meter whose `max` is 0).
    pub fn fraction(&self, params: &StaminaParams) -> f32 {
        let max = rate(params.max);
        if max > 0.0 {
            (self.value / max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// True from running empty until the meter refills to `recover_fraction`.
    pub fn exhausted(&self) -> bool {
        self.exhausted
    }

    /// Whether the action can be used now: not exhausted and not empty.
    pub fn can_use(&self) -> bool {
        !self.exhausted && self.value > 0.0
    }

    /// One fixed tick. When `using` and the meter [`can_use`](Self::can_use), it drains by
    /// `drain * dt` and the call returns true: the action runs this tick. Otherwise it returns
    /// false, and once `regen_delay_s` has passed since the last use the meter refills by
    /// `regen * dt`. Running empty sets the exhausted state; refilling to `recover_fraction`
    /// clears it. A `dt` that is not positive and finite changes nothing and grants nothing.
    pub fn step(&mut self, params: &StaminaParams, using: bool, dt: f32) -> bool {
        if !valid_dt(dt) {
            return false;
        }
        let max = rate(params.max);
        if using && self.can_use() {
            self.value = (self.value - rate(params.drain) * dt).max(0.0);
            self.since_use_s = 0.0;
            if self.value <= 0.0 {
                self.exhausted = true;
            }
            return true;
        }
        self.since_use_s += dt;
        if self.since_use_s >= rate(params.regen_delay_s) {
            self.value = (self.value + rate(params.regen) * dt).min(max);
        }
        if self.exhausted && self.value >= recover_at(params) {
            self.exhausted = false;
        }
        false
    }

    /// Spends `amount` at once (a dodge, a shove) when the meter can be used and holds at least
    /// that much; returns whether it was spent. Spending restarts the regen delay, and spending
    /// the last of the meter exhausts it.
    pub fn spend(&mut self, amount: f32) -> bool {
        let amount = rate(amount);
        if !self.can_use() || self.value < amount {
            return false;
        }
        self.value -= amount;
        self.since_use_s = 0.0;
        if self.value <= 0.0 {
            self.value = 0.0;
            self.exhausted = true;
        }
        true
    }
}

fn recover_at(params: &StaminaParams) -> f32 {
    let fraction = if params.recover_fraction.is_finite() {
        params.recover_fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    rate(params.max) * fraction
}

#[cfg(test)]
mod tests;
