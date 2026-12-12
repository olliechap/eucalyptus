//! A Game Boy-style sound chip: two pulse channels (duty, volume envelope, and a frequency
//! sweep on the first), a wave channel playing 32 four-bit samples, a noise channel from a
//! linear-feedback shift register, stereo routing per channel and a master volume.
//!
//! The chip runs on a 4,194,304 Hz clock, as the handheld's does, and is driven through
//! register-like calls ([`ChipSynth::trigger`], [`ChipSynth::set_envelope`] and the rest).
//! [`ChipSynth::sample`] renders one stereo sample by integrating each channel's output over
//! the sample's span of clocks, which keeps the square edges from aliasing badly. Everything
//! is integer state but the final mix, so a render is the same every time on a platform.

use serde::{Deserialize, Serialize};

use crate::soft::{SoftState, SoftVoice};

/// The chip's clock, in hertz.
pub const CHIP_CLOCK_HZ: u32 = 4_194_304;
/// Clocks between envelope steps (64 Hz).
const ENVELOPE_CLOCKS: i64 = 65_536;
/// Clocks between sweep steps (128 Hz).
const SWEEP_CLOCKS: i64 = 32_768;

const DUTY: [[u8; 8]; 4] = [
    [0, 0, 0, 0, 0, 0, 0, 1],
    [1, 0, 0, 0, 0, 0, 0, 1],
    [1, 0, 0, 0, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 0],
];
const NOISE_DIVISOR: [i64; 8] = [8, 16, 32, 48, 64, 80, 96, 112];

/// One of the chip's four channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ChipChannel {
    /// The first pulse channel, which has the frequency sweep.
    Pulse1,
    Pulse2,
    /// The wave channel: 32 four-bit samples.
    Wave,
    /// The noise channel.
    Noise,
}

impl ChipChannel {
    /// All four, in the order the chip mixes them.
    pub const ALL: [ChipChannel; 4] = [
        ChipChannel::Pulse1,
        ChipChannel::Pulse2,
        ChipChannel::Wave,
        ChipChannel::Noise,
    ];

    /// The channel's bit in a panning mask: pulse 1 is bit 0, noise bit 3.
    pub fn index(self) -> usize {
        match self {
            ChipChannel::Pulse1 => 0,
            ChipChannel::Pulse2 => 1,
            ChipChannel::Wave => 2,
            ChipChannel::Noise => 3,
        }
    }
}

/// A volume envelope: a start volume that steps up or down every `period` 64ths of a second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Envelope {
    /// The register byte: volume in the high nibble, bit 3 up, bits 0-2 period.
    pub(crate) byte: u8,
    pub(crate) volume: u8,
    timer: u8,
}

impl Envelope {
    pub(crate) fn dac_on(&self) -> bool {
        self.byte & 0xf8 != 0
    }

    pub(crate) fn trigger(&mut self) {
        self.volume = self.byte >> 4;
        self.timer = self.byte & 7;
    }

    fn step(&mut self) {
        let period = self.byte & 7;
        if period == 0 {
            return;
        }
        self.timer = self.timer.saturating_sub(1);
        if self.timer == 0 {
            self.timer = period;
            if self.byte & 8 != 0 {
                if self.volume < 15 {
                    self.volume += 1;
                }
            } else if self.volume > 0 {
                self.volume -= 1;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Pulse {
    on: bool,
    duty: u8,
    step: u8,
    freq: u16,
    /// Clock units left until the next duty step.
    timer: i64,
    env: Envelope,
    sweep: u8,
    sweep_timer: u8,
    sweep_on: bool,
    shadow: u16,
}

#[derive(Clone, Copy, Debug)]
struct WaveChannel {
    on: bool,
    table: [u8; 32],
    pos: u8,
    level: u8,
    freq: u16,
    timer: i64,
}

#[derive(Clone, Copy, Debug)]
struct Noise {
    on: bool,
    poly: u8,
    lfsr: u16,
    timer: i64,
    env: Envelope,
}

/// The sound chip. Build one with [`ChipSynth::new`], drive its channels, and call
/// [`ChipSynth::sample`] once per output sample.
#[derive(Clone, Debug)]
pub struct ChipSynth {
    sample_rate: u32,
    pulse: [Pulse; 2],
    wave: WaveChannel,
    noise: Noise,
    /// Bits 0-3 route channels to the right, bits 4-7 to the left.
    panning: u8,
    master: (u8, u8),
    env_timer: i64,
    sweep_timer: i64,
    hp_charge: f32,
    hp: [f32; 2],
    /// A soft voice per channel, which plays in place of the channel's chip sound (AUD-25).
    soft: [Option<SoftState>; 4],
}

impl ChipSynth {
    /// A silent chip rendering at `sample_rate` (at least 8,000 Hz), with every channel routed
    /// to both sides and the master volume full.
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(8_000);
        // The output capacitor's charge factor per sample: 0.999958 per clock.
        let clocks = f64::from(CHIP_CLOCK_HZ) / f64::from(sample_rate);
        let hp_charge = (0.999958f64.ln() * clocks).exp() as f32;
        Self {
            sample_rate,
            pulse: [Pulse::default(); 2],
            wave: WaveChannel {
                on: false,
                table: [0; 32],
                pos: 0,
                level: 0,
                freq: 0,
                timer: 0,
            },
            noise: Noise {
                on: false,
                poly: 0,
                lfsr: 0x7fff,
                timer: 0,
                env: Envelope::default(),
            },
            panning: 0xff,
            master: (7, 7),
            env_timer: 0,
            sweep_timer: 0,
            hp_charge,
            hp: [0.0; 2],
            soft: [None, None, None, None],
        }
    }

    /// Gives a channel a soft voice (AUD-25), which plays in place of its chip sound, or takes
    /// it away with `None`. The registers drive it as they drive the channel: triggers and
    /// frequency writes set its pitch, the envelope register its level (on the wave channel
    /// too), and routing and the master volume apply. Changing the voice silences the channel;
    /// giving it the voice it has does nothing.
    pub fn set_soft_voice(&mut self, channel: ChipChannel, voice: Option<SoftVoice>) {
        let rate = self.sample_rate;
        let slot = &mut self.soft[channel.index()];
        if slot.as_ref().map(SoftState::voice) == voice {
            return;
        }
        *slot = voice.map(|v| SoftState::new(v, channel, rate));
        self.silence_chip(channel);
    }

    /// The channel's soft voice, if it has one.
    pub fn soft_voice(&self, channel: ChipChannel) -> Option<SoftVoice> {
        self.soft[channel.index()].as_ref().map(SoftState::voice)
    }

    fn soft_mut(&mut self, channel: ChipChannel) -> Option<&mut SoftState> {
        self.soft[channel.index()].as_mut()
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Clock units in one output sample. A clock is `sample_rate` units, so a sample is
    /// [`CHIP_CLOCK_HZ`] of them.
    fn units(&self, clocks: i64) -> i64 {
        clocks * i64::from(self.sample_rate)
    }

    /// Sets a pulse channel's duty: 0 is 12.5%, 1 25%, 2 50%, 3 75%. Other channels ignore it.
    pub fn set_duty(&mut self, channel: ChipChannel, duty: u8) {
        if let Some(p) = self.pulse_mut(channel) {
            p.duty = duty & 3;
        }
    }

    /// Sets a pulse or noise channel's envelope register: volume (0-15) in the high nibble,
    /// bit 3 to rise rather than fall, and the step period in 64ths of a second in bits 0-2
    /// (0 holds the volume). A byte with no volume and no rise turns the channel off.
    pub fn set_envelope(&mut self, channel: ChipChannel, byte: u8) {
        if let Some(soft) = self.soft_mut(channel) {
            soft.env.byte = byte;
            if !soft.env.dac_on() {
                soft.on = false;
            }
            return;
        }
        let env = match channel {
            ChipChannel::Pulse1 => &mut self.pulse[0].env,
            ChipChannel::Pulse2 => &mut self.pulse[1].env,
            ChipChannel::Noise => &mut self.noise.env,
            ChipChannel::Wave => return,
        };
        env.byte = byte;
        if !env.dac_on() {
            match channel {
                ChipChannel::Pulse1 => self.pulse[0].on = false,
                ChipChannel::Pulse2 => self.pulse[1].on = false,
                _ => self.noise.on = false,
            }
        }
    }

    /// Sets the first pulse channel's sweep register: period in bits 4-6 (in 128ths of a
    /// second, 0 off), bit 3 to sweep down, and the shift in bits 0-2.
    pub fn set_sweep(&mut self, byte: u8) {
        self.pulse[0].sweep = byte & 0x7f;
    }

    /// Sets an 11-bit frequency register without restarting the note. A pulse plays
    /// 131,072 / (2048 - f) Hz; the wave channel plays its 32 samples at 65,536 / (2048 - f)
    /// Hz. The noise channel ignores it.
    pub fn set_frequency(&mut self, channel: ChipChannel, freq: u16) {
        let freq = freq & 0x7ff;
        if let Some(soft) = self.soft_mut(channel) {
            soft.freq = freq;
            return;
        }
        match channel {
            ChipChannel::Pulse1 => self.pulse[0].freq = freq,
            ChipChannel::Pulse2 => self.pulse[1].freq = freq,
            ChipChannel::Wave => self.wave.freq = freq,
            ChipChannel::Noise => {}
        }
    }

    /// Sets the noise channel's polynomial register: clock shift in bits 4-7, bit 3 for the
    /// short (7-bit) sequence, and the divisor code in bits 0-2.
    pub fn set_noise(&mut self, poly: u8) {
        self.noise.poly = poly;
    }

    /// Loads the wave channel's 32 samples (each 0-15; higher bits are dropped).
    pub fn set_wave_table(&mut self, table: &[u8; 32]) {
        for (d, s) in self.wave.table.iter_mut().zip(table) {
            *d = s & 15;
        }
    }

    /// Sets the wave channel's output level: 0 mutes, 1 is full, 2 half, 3 a quarter.
    pub fn set_wave_level(&mut self, level: u8) {
        self.wave.level = level & 3;
    }

    /// Routes one channel to the left and right outputs.
    pub fn set_output(&mut self, channel: ChipChannel, left: bool, right: bool) {
        let bit = 1u8 << channel.index();
        self.panning &= !(bit | bit << 4);
        if right {
            self.panning |= bit;
        }
        if left {
            self.panning |= bit << 4;
        }
    }

    /// Sets every channel's routing at once: bits 0-3 right, bits 4-7 left.
    pub fn set_panning(&mut self, mask: u8) {
        self.panning = mask;
    }

    pub fn panning(&self) -> u8 {
        self.panning
    }

    /// Sets the master volume per side, 0-7.
    pub fn set_master_volume(&mut self, left: u8, right: u8) {
        self.master = (left & 7, right & 7);
    }

    /// Starts (or restarts) a note. Pulse and wave channels take the frequency register;
    /// the noise channel restarts its shift register. The envelope reloads its volume.
    pub fn trigger(&mut self, channel: ChipChannel, freq: u16) {
        let freq = freq & 0x7ff;
        if let Some(soft) = self.soft_mut(channel) {
            soft.trigger(freq);
            return;
        }
        match channel {
            ChipChannel::Pulse1 | ChipChannel::Pulse2 => {
                let units = self.units((2048 - i64::from(freq)) * 4);
                let first = channel == ChipChannel::Pulse1;
                let Some(p) = self.pulse_mut(channel) else {
                    return;
                };
                p.freq = freq;
                p.env.trigger();
                p.on = p.env.dac_on();
                p.timer = units;
                if first {
                    let period = (p.sweep >> 4) & 7;
                    let shift = p.sweep & 7;
                    p.shadow = freq;
                    p.sweep_timer = if period == 0 { 8 } else { period };
                    p.sweep_on = period != 0 || shift != 0;
                    if shift != 0 && sweep_next(p) > 2047 {
                        p.on = false;
                    }
                }
            }
            ChipChannel::Wave => {
                self.wave.freq = freq;
                self.wave.on = true;
                self.wave.pos = 0;
                self.wave.timer = self.units((2048 - i64::from(freq)) * 2);
            }
            ChipChannel::Noise => {
                self.noise.env.trigger();
                self.noise.on = self.noise.env.dac_on();
                self.noise.lfsr = 0x7fff;
                self.noise.timer = self.units(noise_period(self.noise.poly).unwrap_or(8));
            }
        }
    }

    /// Stops a channel at once (a soft voice fades out over a couple of milliseconds).
    pub fn silence(&mut self, channel: ChipChannel) {
        if let Some(soft) = self.soft_mut(channel) {
            soft.on = false;
        }
        self.silence_chip(channel);
    }

    fn silence_chip(&mut self, channel: ChipChannel) {
        match channel {
            ChipChannel::Pulse1 => self.pulse[0].on = false,
            ChipChannel::Pulse2 => self.pulse[1].on = false,
            ChipChannel::Wave => self.wave.on = false,
            ChipChannel::Noise => self.noise.on = false,
        }
    }

    /// Whether a channel is sounding (on, with a volume above nothing).
    pub fn is_audible(&self, channel: ChipChannel) -> bool {
        if let Some(soft) = &self.soft[channel.index()] {
            return soft.audible();
        }
        match channel {
            ChipChannel::Pulse1 => self.pulse[0].on && self.pulse[0].env.volume > 0,
            ChipChannel::Pulse2 => self.pulse[1].on && self.pulse[1].env.volume > 0,
            ChipChannel::Wave => self.wave.on && self.wave.level > 0,
            ChipChannel::Noise => self.noise.on && self.noise.env.volume > 0,
        }
    }

    /// The current volume of a pulse or noise channel's envelope, 0-15 (0 for the wave).
    pub fn volume(&self, channel: ChipChannel) -> u8 {
        if let Some(soft) = &self.soft[channel.index()] {
            return soft.env.volume;
        }
        match channel {
            ChipChannel::Pulse1 => self.pulse[0].env.volume,
            ChipChannel::Pulse2 => self.pulse[1].env.volume,
            ChipChannel::Wave => 0,
            ChipChannel::Noise => self.noise.env.volume,
        }
    }

    /// The first pulse channel's frequency register, which the sweep moves.
    pub fn frequency(&self, channel: ChipChannel) -> u16 {
        if let Some(soft) = &self.soft[channel.index()] {
            return soft.freq;
        }
        match channel {
            ChipChannel::Pulse1 => self.pulse[0].freq,
            ChipChannel::Pulse2 => self.pulse[1].freq,
            ChipChannel::Wave => self.wave.freq,
            ChipChannel::Noise => 0,
        }
    }

    fn pulse_mut(&mut self, channel: ChipChannel) -> Option<&mut Pulse> {
        match channel {
            ChipChannel::Pulse1 => Some(&mut self.pulse[0]),
            ChipChannel::Pulse2 => Some(&mut self.pulse[1]),
            _ => None,
        }
    }

    /// Renders the next stereo sample, left then right, each about -1 to 1.
    pub fn sample(&mut self) -> (f32, f32) {
        let span = i64::from(CHIP_CLOCK_HZ);
        let rate = i64::from(self.sample_rate);
        // The 64 Hz envelope and 128 Hz sweep clocks.
        self.env_timer += span;
        while self.env_timer >= ENVELOPE_CLOCKS * rate {
            self.env_timer -= ENVELOPE_CLOCKS * rate;
            self.pulse[0].env.step();
            self.pulse[1].env.step();
            self.noise.env.step();
            for soft in self.soft.iter_mut().flatten() {
                soft.env.step();
            }
        }
        self.sweep_timer += span;
        while self.sweep_timer >= SWEEP_CLOCKS * rate {
            self.sweep_timer -= SWEEP_CLOCKS * rate;
            self.step_sweep();
        }
        let mut level = [0f32; 4];
        for (i, out) in level.iter_mut().take(2).enumerate() {
            let p = &mut self.pulse[i];
            if !p.on || self.soft[i].is_some() {
                continue;
            }
            let period = (2048 - i64::from(p.freq)) * 4 * rate;
            let volume = f32::from(p.env.volume);
            let duty = DUTY[usize::from(p.duty)];
            let mut left = span;
            let mut acc = 0i64;
            while p.timer <= left {
                acc += i64::from(duty[usize::from(p.step)]) * p.timer;
                left -= p.timer;
                p.step = (p.step + 1) & 7;
                p.timer = period;
            }
            acc += i64::from(duty[usize::from(p.step)]) * left;
            p.timer -= left;
            *out = volume * (acc as f32 / span as f32) / 15.0;
        }
        if self.wave.on && self.wave.level > 0 && self.soft[2].is_none() {
            let w = &mut self.wave;
            let period = (2048 - i64::from(w.freq)) * 2 * rate;
            let shift = w.level - 1;
            let mut left = span;
            let mut acc = 0i64;
            while w.timer <= left {
                acc += i64::from(w.table[usize::from(w.pos)] >> shift) * w.timer;
                left -= w.timer;
                w.pos = (w.pos + 1) & 31;
                w.timer = period;
            }
            acc += i64::from(w.table[usize::from(w.pos)] >> shift) * left;
            w.timer -= left;
            level[2] = acc as f32 / span as f32 / 15.0;
        }
        if self.noise.on && self.soft[3].is_none() {
            let n = &mut self.noise;
            let volume = f32::from(n.env.volume);
            let high = |lfsr: u16| i64::from(!lfsr & 1);
            match noise_period(n.poly) {
                Some(clocks) => {
                    let period = clocks * rate;
                    let mut left = span;
                    let mut acc = 0i64;
                    while n.timer <= left {
                        acc += high(n.lfsr) * n.timer;
                        left -= n.timer;
                        n.lfsr = lfsr_step(n.lfsr, n.poly & 8 != 0);
                        n.timer = period;
                    }
                    acc += high(n.lfsr) * left;
                    n.timer -= left;
                    level[3] = volume * (acc as f32 / span as f32) / 15.0;
                }
                None => level[3] = volume * high(n.lfsr) as f32 / 15.0,
            }
        }
        for (out, soft) in level.iter_mut().zip(&mut self.soft) {
            if let Some(soft) = soft {
                *out = soft.sample();
            }
        }
        let mut out = [0f32; 2];
        for (side, o) in out.iter_mut().enumerate() {
            let shift = if side == 0 { 4 } else { 0 };
            let mut sum = 0.0;
            for (i, l) in level.iter().enumerate() {
                if self.panning >> (i + shift) & 1 != 0 {
                    sum += l;
                }
            }
            let master = if side == 0 {
                self.master.0
            } else {
                self.master.1
            };
            let x = sum * f32::from(master + 1) / 8.0 * 0.25;
            // A high-pass, as the output capacitor: the square waves' offset drains away.
            let y = x - self.hp[side];
            self.hp[side] = x - y * self.hp_charge;
            *o = y;
        }
        (out[0], out[1])
    }

    /// Renders a sound effect made in code (AUD-13): `frames` sequencer frames (about 59.7 a
    /// second, [`crate::FRAME_CLOCKS`] chip clocks each), calling `f(self, frame)` at the start
    /// of each to write the registers (a sweep, a noise pitch moving every frame), then
    /// rendering that frame's samples. Returns interleaved stereo at the chip's sample rate, the
    /// same samples at the same rate however the effect is split. Load it with
    /// [`crate::load_effect`] or `AudioEngine::load_media` (2 channels).
    pub fn render_frames(
        &mut self,
        frames: u32,
        mut f: impl FnMut(&mut ChipSynth, u32),
    ) -> Vec<f32> {
        let rate = i64::from(self.sample_rate);
        let frame_units = i64::from(crate::FRAME_CLOCKS) * rate;
        let sample_units = i64::from(CHIP_CLOCK_HZ);
        let total = (i64::from(frames) * frame_units + sample_units - 1) / sample_units;
        let mut out = Vec::with_capacity(usize::try_from(total).unwrap_or(0) * 2);
        // The first frame's registers are written before the first sample.
        let mut clock = frame_units;
        let mut frame = 0u32;
        loop {
            if clock >= frame_units {
                if frame == frames {
                    break;
                }
                clock -= frame_units;
                f(self, frame);
                frame += 1;
            }
            clock += sample_units;
            let (l, r) = self.sample();
            out.push(l);
            out.push(r);
        }
        out
    }

    /// Renders interleaved stereo into `out` (two samples per frame).
    pub fn render(&mut self, out: &mut [f32]) {
        for frame in out.as_chunks_mut::<2>().0 {
            let (l, r) = self.sample();
            frame[0] = l;
            frame[1] = r;
        }
    }

    fn step_sweep(&mut self) {
        let p = &mut self.pulse[0];
        if !p.sweep_on || !p.on {
            return;
        }
        p.sweep_timer = p.sweep_timer.saturating_sub(1);
        if p.sweep_timer > 0 {
            return;
        }
        let period = (p.sweep >> 4) & 7;
        p.sweep_timer = if period == 0 { 8 } else { period };
        if period == 0 {
            return;
        }
        let next = sweep_next(p);
        if next > 2047 {
            p.on = false;
        } else if p.sweep & 7 != 0 {
            p.shadow = next;
            p.freq = next;
            if sweep_next(p) > 2047 {
                p.on = false;
            }
        }
    }
}

/// The sweep's next frequency from its shadow register.
fn sweep_next(p: &Pulse) -> u16 {
    let delta = p.shadow >> (p.sweep & 7);
    if p.sweep & 8 != 0 {
        p.shadow.saturating_sub(delta)
    } else {
        p.shadow + delta
    }
}

/// Clocks between shift-register steps, or `None` when the shift is too large to clock.
fn noise_period(poly: u8) -> Option<i64> {
    let shift = poly >> 4;
    if shift >= 14 {
        return None;
    }
    Some(NOISE_DIVISOR[usize::from(poly & 7)] << shift)
}

/// One step of the noise shift register: 15 bits, or 7 when `short`.
pub fn lfsr_step(lfsr: u16, short: bool) -> u16 {
    let bit = (lfsr ^ (lfsr >> 1)) & 1;
    let mut next = (lfsr >> 1) | (bit << 14);
    if short {
        next = (next & !(1 << 6)) | (bit << 6);
    }
    next
}

/// The pitch of a pulse channel's frequency register, in hertz.
pub fn pulse_hz(freq: u16) -> f64 {
    131_072.0 / (2048.0 - f64::from(freq & 0x7ff))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn pulse_note(duty: u8, freq: u16) -> ChipSynth {
        let mut s = ChipSynth::new(RATE);
        s.set_duty(ChipChannel::Pulse1, duty);
        s.set_envelope(ChipChannel::Pulse1, 0xf0);
        s.trigger(ChipChannel::Pulse1, freq);
        s
    }

    /// The share of time the first pulse channel is high, before the high-pass.
    fn high_share(s: &mut ChipSynth, samples: usize) -> f32 {
        let mut sum = 0.0;
        for _ in 0..samples {
            let span = i64::from(CHIP_CLOCK_HZ);
            let p = &mut s.pulse[0];
            let period = (2048 - i64::from(p.freq)) * 4 * i64::from(RATE);
            let duty = DUTY[usize::from(p.duty)];
            let mut left = span;
            let mut acc = 0;
            while p.timer <= left {
                acc += i64::from(duty[usize::from(p.step)]) * p.timer;
                left -= p.timer;
                p.step = (p.step + 1) & 7;
                p.timer = period;
            }
            acc += i64::from(duty[usize::from(p.step)]) * left;
            p.timer -= left;
            sum += acc as f32 / span as f32;
        }
        sum / samples as f32
    }

    #[test]
    fn each_duty_is_high_for_its_share_of_the_cycle() {
        for (duty, share) in [(0, 0.125), (1, 0.25), (2, 0.5), (3, 0.75)] {
            let mut s = pulse_note(duty, 1750);
            let got = high_share(&mut s, RATE as usize / 10);
            assert!((got - share).abs() < 0.01, "duty {duty}: {got}");
        }
    }

    #[test]
    fn a_pulse_plays_at_its_register_pitch() {
        // 1750 is 131072 / 298 = 439.8 Hz: count rising zero crossings for a second.
        let mut s = pulse_note(2, 1750);
        let mut prev = 0.0;
        let mut rises = 0;
        for i in 0..RATE {
            let (l, _) = s.sample();
            if i > 100 && prev < 0.0 && l >= 0.0 {
                rises += 1;
            }
            prev = l;
        }
        let want = pulse_hz(1750);
        assert!((f64::from(rises) - want).abs() < 2.0, "{rises} vs {want}");
    }

    #[test]
    fn the_envelope_steps_once_per_period() {
        // Volume 12 falling every 2/64 s: after 0.25 s it is 12 - 8 = 4.
        let mut s = ChipSynth::new(RATE);
        s.set_envelope(ChipChannel::Pulse2, 0xc2);
        s.trigger(ChipChannel::Pulse2, 1000);
        for _ in 0..RATE / 4 + 10 {
            s.sample();
        }
        assert_eq!(s.volume(ChipChannel::Pulse2), 4);
        // A rising envelope stops at 15.
        s.set_envelope(ChipChannel::Pulse2, 0x19);
        s.trigger(ChipChannel::Pulse2, 1000);
        for _ in 0..RATE {
            s.sample();
        }
        assert_eq!(s.volume(ChipChannel::Pulse2), 15);
        // No volume and falling turns the channel off.
        s.set_envelope(ChipChannel::Pulse2, 0x00);
        assert!(!s.is_audible(ChipChannel::Pulse2));
    }

    #[test]
    fn the_sweep_moves_the_pitch_and_cuts_off_on_overflow() {
        // Down by f/4 every 2/128 s from 1024.
        let mut s = ChipSynth::new(RATE);
        s.set_sweep(0x2a);
        s.set_envelope(ChipChannel::Pulse1, 0xf0);
        s.trigger(ChipChannel::Pulse1, 1024);
        for _ in 0..(RATE / 64) + 10 {
            s.sample();
        }
        assert_eq!(s.frequency(ChipChannel::Pulse1), 768);
        // Up by f/2 from 1500 overflows past 2047 at once.
        s.set_sweep(0x11);
        s.trigger(ChipChannel::Pulse1, 1500);
        assert!(!s.is_audible(ChipChannel::Pulse1));
    }

    #[test]
    fn the_noise_register_repeats_on_its_period() {
        let period = |short: bool| {
            let mut lfsr = 0x7fff;
            for n in 1..=40_000u32 {
                lfsr = lfsr_step(lfsr, short);
                if lfsr == 0x7fff {
                    return n;
                }
            }
            0
        };
        assert_eq!(period(false), 32_767);
        // The short mode cycles through 127 states in its low seven bits.
        let mut lfsr = 0x7fff;
        let mut seen = Vec::new();
        for _ in 0..300 {
            lfsr = lfsr_step(lfsr, true);
            seen.push(lfsr & 0x7f);
        }
        let first = seen[150];
        let again = seen[151..].iter().position(|&v| v == first).map(|p| p + 1);
        assert_eq!(again, Some(127));
    }

    #[test]
    fn panning_and_master_volume_route_each_side() {
        let mut s = pulse_note(2, 1750);
        s.set_output(ChipChannel::Pulse1, true, false);
        let mut energy = [0.0f32; 2];
        for _ in 0..4800 {
            let (l, r) = s.sample();
            energy[0] += l * l;
            energy[1] += r * r;
        }
        assert!(energy[0] > 1.0 && energy[1] == 0.0, "{energy:?}");
        s.set_master_volume(0, 7);
        s.set_output(ChipChannel::Pulse1, true, true);
        let mut energy = [0.0f32; 2];
        for _ in 0..4800 {
            let (l, r) = s.sample();
            energy[0] += l * l;
            energy[1] += r * r;
        }
        assert!(energy[1] > energy[0] * 20.0, "{energy:?}");
    }
}
