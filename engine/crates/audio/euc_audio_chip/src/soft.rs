//! Soft voices for chip songs (AUD-25): a sine, a saw through a resonant low-pass, a triangle
//! and a short woodblock. A song gives a channel one with [`crate::ChipEvent::Voice`]; the
//! channel then plays it in place of its chip sound, driven by the same registers: notes and
//! raw notes set its pitch register, vibrato and pitch slides (the glide) move it, and the
//! envelope register (`NoteType`'s volume and fade) sets its level. Panning, the master volume
//! and the output high-pass apply as they do to the chip's own channels.
//!
//! The pitch register means what it means on the channel: 131,072 / (2048 - f) Hz on the pulse
//! and noise channels, 65,536 / (2048 - f) Hz on the wave channel, so a song moved onto soft
//! voices keeps its notes. Pitch follows register changes over a few milliseconds, so a glide
//! or vibrato that the sequencer steps once a frame sounds smooth, and the level follows the
//! envelope's steps the same way, so they do not click.
//!
//! Unlike the chip's channels, these are floating-point oscillators: a render is the same every
//! time on one platform, but not bit for bit across platforms.

use serde::{Deserialize, Serialize};

use crate::chip::{ChipChannel, Envelope};

/// A soft voice a channel can play in place of its chip sound.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SoftVoice {
    /// A pure sine: a whistle or a flute, best with vibrato and glides.
    Sine,
    /// A band-limited saw through a two-pole resonant low-pass at `cutoff_hz` (20 Hz up to
    /// 0.45 of the sample rate); `resonance` 0 is flat and towards 1 rings at the cutoff
    /// (clamped to 0.98).
    SawLowpass { cutoff_hz: f32, resonance: f32 },
    /// A triangle: a soft bass or a muted lead.
    Triangle,
    /// A short knock at the note's pitch that dies away in about a tenth of a second, whatever
    /// the note's length.
    Woodblock,
}

impl SoftVoice {
    /// Whether every number in the voice is finite.
    pub fn is_finite(&self) -> bool {
        match self {
            SoftVoice::SawLowpass {
                cutoff_hz,
                resonance,
            } => cutoff_hz.is_finite() && resonance.is_finite(),
            _ => true,
        }
    }
}

/// Seconds a change of pitch register takes to be followed (a time constant).
const PITCH_GLIDE_S: f64 = 0.004;
/// Seconds a change of level takes to be followed.
const LEVEL_GLIDE_S: f64 = 0.002;
/// The woodblock's decay time constants: its body and its octave overtone.
const WOODBLOCK_DECAY_S: [f64; 2] = [0.03, 0.012];
/// The woodblock's octave overtone, against its body. Below 0.5, so the knock crosses zero
/// twice a period of its pitch.
const WOODBLOCK_OVERTONE: f64 = 0.35;
/// After this long a woodblock is silent.
const WOODBLOCK_LENGTH_S: f64 = 0.3;
/// Peak output of a voice at full volume, about a full-duty pulse's swing after the high-pass.
const PEAK: f64 = 0.5;

/// One channel's soft voice as it plays.
#[derive(Clone, Debug)]
pub(crate) struct SoftState {
    voice: SoftVoice,
    pub(crate) on: bool,
    pub(crate) env: Envelope,
    pub(crate) freq: u16,
    /// Hz of a register's distance from 2048: 131,072 or 65,536.
    base_hz: f64,
    rate: f64,
    hz: f64,
    pitch_k: f64,
    level: f64,
    level_k: f64,
    phase: f64,
    /// The woodblock's overtone phase and the decays of its body and overtone.
    phase2: f64,
    decay: [f64; 2],
    decay_k: [f64; 2],
    age: u32,
    /// The saw's filter: its coefficients and the two integrators' states.
    svf: [f64; 3],
    ic: [f64; 2],
}

impl SoftState {
    pub(crate) fn new(voice: SoftVoice, channel: ChipChannel, sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate);
        let follow = |seconds: f64| 1.0 - (-1.0 / (seconds * rate)).exp();
        let svf = match voice {
            SoftVoice::SawLowpass {
                cutoff_hz,
                resonance,
            } => {
                let cutoff = f64::from(cutoff_hz).clamp(20.0, 0.45 * rate);
                let resonance = f64::from(resonance).clamp(0.0, 0.98);
                // A topology-preserving state-variable filter (stable as the cutoff nears
                // Nyquist): damping 2 is flat, towards 0 it rings.
                let g = (std::f64::consts::PI * cutoff / rate).tan();
                let k = 2.0 - 2.0 * resonance;
                let a1 = 1.0 / (1.0 + g * (g + k));
                [a1, g * a1, g * g * a1]
            }
            _ => [0.0; 3],
        };
        Self {
            voice,
            on: false,
            env: Envelope::default(),
            freq: 0,
            base_hz: if channel == ChipChannel::Wave {
                65_536.0
            } else {
                131_072.0
            },
            rate,
            hz: 0.0,
            pitch_k: follow(PITCH_GLIDE_S),
            level: 0.0,
            level_k: follow(LEVEL_GLIDE_S),
            phase: 0.0,
            phase2: 0.0,
            decay: [0.0; 2],
            decay_k: WOODBLOCK_DECAY_S.map(|s| (-1.0 / (s * rate)).exp()),
            age: 0,
            svf,
            ic: [0.0; 2],
        }
    }

    pub(crate) fn voice(&self) -> SoftVoice {
        self.voice
    }

    fn target_hz(&self) -> f64 {
        self.base_hz / (2048.0 - f64::from(self.freq & 0x7ff))
    }

    /// Starts a note: the envelope reloads, the pitch jumps to the register (no glide from
    /// the last note; a glide is a pitch slide), and a woodblock knocks again.
    pub(crate) fn trigger(&mut self, freq: u16) {
        self.freq = freq & 0x7ff;
        self.env.trigger();
        self.on = self.env.dac_on();
        self.hz = self.target_hz();
        if self.voice == SoftVoice::Woodblock {
            self.phase = 0.0;
            self.phase2 = 0.0;
            self.decay = [1.0, WOODBLOCK_OVERTONE];
            self.age = 0;
        }
    }

    pub(crate) fn audible(&self) -> bool {
        self.on && self.env.volume > 0
    }

    /// The next output, about -0.5 to 0.5 at full volume.
    pub(crate) fn sample(&mut self) -> f32 {
        let volume = if self.on {
            f64::from(self.env.volume) / 15.0
        } else {
            0.0
        };
        self.level += self.level_k * (volume - self.level);
        self.hz += self.pitch_k * (self.target_hz() - self.hz);
        let dt = (self.hz / self.rate).min(0.5);
        let t = self.phase;
        self.phase += dt;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let tau = std::f64::consts::TAU;
        let wave = match self.voice {
            SoftVoice::Sine => (tau * t).sin(),
            SoftVoice::Triangle => 4.0 * (t - 0.5).abs() - 1.0,
            SoftVoice::SawLowpass { .. } => {
                let saw = 2.0 * t - 1.0 - poly_blep(t, dt);
                let [a1, a2, a3] = self.svf;
                let v3 = saw - self.ic[1];
                let v1 = a1 * self.ic[0] + a2 * v3;
                let v2 = self.ic[1] + a2 * self.ic[0] + a3 * v3;
                self.ic = [2.0 * v1 - self.ic[0], 2.0 * v2 - self.ic[1]];
                v2
            }
            SoftVoice::Woodblock => {
                let t2 = self.phase2;
                self.phase2 = (self.phase2 + 2.0 * dt).fract();
                let out = self.decay[0] * (tau * t).sin() + self.decay[1] * (tau * t2).sin();
                self.decay[0] *= self.decay_k[0];
                self.decay[1] *= self.decay_k[1];
                self.age = self.age.saturating_add(1);
                if f64::from(self.age) > WOODBLOCK_LENGTH_S * self.rate {
                    self.on = false;
                }
                out
            }
        };
        (wave * PEAK * self.level) as f32
    }
}

/// The band-limiting correction for a saw's reset at phase 0 (a polynomial step).
fn poly_blep(t: f64, dt: f64) -> f64 {
    if dt <= 0.0 {
        0.0
    } else if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}
