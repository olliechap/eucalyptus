//! One speaker's packets, from the network's uneven arrival to an even sound.
//!
//! Packets wait until a few are there, so that one that comes late is still in time. How many
//! follows the link: two that just miss their time add one, and a quiet ten seconds takes one away.
//! A lost packet is played from the copy the next one carries, or guessed. The speaker's sound
//! card and the listener's do not run at quite the same rate, so now and then, when the wait has
//! grown, one packet is skipped.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_audio::SoundSource;
use euc_audio_codec::{VoiceDecoder, VOICE_FRAME};
use euc_transport::NetInstant;
use euc_voice::PACKET_MS;

/// The most the wait grows to, in packets: 200 ms.
const MAX_TARGET: usize = 10;
/// Packets kept at most: half a second. A speaker too far away to be played fills it.
const MAX_QUEUED: usize = 25;
/// Packets guessed in a row before the speaker counts as having paused.
const MAX_GUESSES: u32 = 3;
/// A gap longer than this is a pause in speech, not loss: the encoder sends nothing in one.
const MAX_GAP: i64 = 5;
/// A packet this many behind the one being played just missed its time.
const NEAR_MISS: i64 = 3;
/// How often, in packets played, the wait is looked at, and how many calm looks shorten it.
const LOOK_EVERY: u32 = 100;
const CALM_LOOKS: u32 = 5;
/// How far ahead the mixer's ring is filled.
const LEAD_MS: u32 = 40;
/// A missing packet is given up this long before its sound is due: a game's frame, in which
/// nothing can arrive.
const GIVE_UP_US: u64 = 12_000;
const PACKET_US: u64 = PACKET_MS * 1_000;

/// What a speaker's playing has met, since it began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayoutStats {
    pub played: u64,
    /// Lost packets played from the copy in the next one, or guessed where there was none.
    pub recovered: u64,
    /// Packets guessed because nothing had come.
    pub guessed: u64,
    /// Packets that came after their time.
    pub late: u64,
    /// Packets skipped because the wait had grown.
    pub skipped: u64,
    /// How long packets wait now, in milliseconds.
    pub wait_ms: u32,
}

pub(crate) struct Playout {
    packets: BTreeMap<i64, Vec<u8>>,
    /// The number of the next packet to play; none while packets are gathered.
    next: Option<i64>,
    /// The highest number seen, which the 16 bits on the wire are counted on from.
    newest: Option<i64>,
    /// When the gathering began.
    since: NetInstant,
    now: NetInstant,
    base: usize,
    target: usize,
    guesses: u32,
    /// Packets that just missed their time in this look.
    misses: u32,
    /// Guesses to play without giving up the packet they wait for, which makes the wait longer.
    longer: u32,
    /// When the sound handed to the mixer so far runs out.
    until: NetInstant,
    /// The least sound that waited, here and in the mixer's ring, in this look.
    least_us: u64,
    looked: u32,
    calm: u32,
    /// The decoder starts afresh: another speaker, or a cut.
    fresh: bool,
    pub gain: f32,
    pub stats: PlayoutStats,
}

/// The game's hold on a [`VoiceSource`]'s packets.
pub(crate) type Shared = Arc<Mutex<Playout>>;

pub(crate) fn lock(shared: &Shared) -> MutexGuard<'_, Playout> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Next {
    Packet(Vec<u8>),
    /// The one before this is lost.
    Recover(Vec<u8>),
    Guess,
    Wait,
}

impl Playout {
    pub fn new(wait_ms: u32) -> Self {
        let base = (wait_ms.div_ceil(PACKET_MS as u32) as usize).clamp(1, MAX_TARGET);
        Self {
            packets: BTreeMap::new(),
            next: None,
            newest: None,
            since: NetInstant::ZERO,
            now: NetInstant::ZERO,
            base,
            target: base,
            guesses: 0,
            misses: 0,
            longer: 0,
            until: NetInstant::ZERO,
            least_us: u64::MAX,
            looked: 0,
            calm: 0,
            fresh: true,
            gain: 1.0,
            stats: PlayoutStats::default(),
        }
    }

    pub fn set_now(&mut self, now: NetInstant) {
        self.now = self.now.max(now);
    }

    /// Drops everything: what comes next is a new speaker's, or the same one's after a cut.
    pub fn clear(&mut self) {
        self.packets.clear();
        self.next = None;
        self.newest = None;
        self.guesses = 0;
        self.fresh = true;
    }

    /// Nothing waits to be played.
    pub fn is_idle(&self) -> bool {
        self.packets.is_empty() && self.next.is_none()
    }

    pub fn push(&mut self, seq: u16, packet: Vec<u8>) {
        let number = match self.newest {
            None => i64::from(seq),
            // The nearest number with these low bits.
            Some(newest) => newest + i64::from(seq.wrapping_sub(newest as u16) as i16),
        };
        self.newest = Some(self.newest.map_or(number, |n| n.max(number)));
        if let Some(next) = self.next.filter(|next| number < *next) {
            self.stats.late += 1;
            // One that took its time is a stray, as good as lost. Two that just missed are
            // how the link is now.
            if next - number <= NEAR_MISS {
                self.misses += 1;
            }
            if self.misses >= 2 {
                self.misses = 0;
                self.calm = 0;
                self.longer += u32::from(self.target < MAX_TARGET);
                self.target = (self.target + 1).min(MAX_TARGET);
            }
            return;
        }
        if self.packets.is_empty() && self.next.is_none() {
            self.since = self.now;
        }
        self.packets.insert(number, packet);
        while self.packets.len() > MAX_QUEUED {
            self.packets.pop_first();
        }
    }

    /// The next 20 ms, for a mixer that asks up to [`LEAD_MS`] before it is heard.
    fn take(&mut self) -> Next {
        let next = self.pick();
        if !matches!(next, Next::Wait) {
            // The ring holds no more than its lead, whatever the two clocks say.
            let most = self.now.add_millis(u64::from(LEAD_MS));
            self.until = self.until.max(self.now).add_micros(PACKET_US).min(most);
        }
        next
    }

    /// Whether the packet to play next can still come in time.
    fn can_wait(&self) -> bool {
        self.until.since(self.now) > GIVE_UP_US
    }

    fn pick(&mut self) -> Next {
        let Some((&first, _)) = self.packets.first_key_value() else {
            return match self.next {
                Some(_) if self.can_wait() => Next::Wait,
                Some(next) if self.guesses < MAX_GUESSES => {
                    self.guesses += 1;
                    self.guess(next)
                }
                _ => {
                    self.next = None;
                    Next::Wait
                }
            };
        };
        let next = match self.next {
            Some(next) if first - next <= MAX_GAP => next,
            speaking => {
                // A new sentence: gather a few, or as long as they would take.
                if speaking.is_some() {
                    self.next = None;
                    self.since = self.now;
                }
                let waited = self.now.since(self.since) >= self.target as u64 * PACKET_US;
                if self.packets.len() < self.target && !waited {
                    return Next::Wait;
                }
                self.least_us = u64::MAX;
                self.looked = 0;
                self.longer = 0;
                // What gathered while nothing was played (a speaker too far away to hear, a
                // computer that hung) is not played late.
                while self.packets.len() > self.target {
                    self.packets.pop_first();
                    self.stats.skipped += 1;
                }
                self.packets.first_key_value().map_or(first, |(n, _)| *n)
            }
        };
        let first = first.max(next);
        if first > next {
            if self.can_wait() {
                self.next = Some(next);
                return Next::Wait;
            }
            if first > next + 1 || self.longer > 0 {
                return self.guess(next);
            }
            self.next = Some(next + 1);
            self.stats.recovered += 1;
            return Next::Recover(self.packets[&first].clone());
        }
        self.guesses = 0;
        self.look();
        // `look` may have skipped one.
        let Some((number, packet)) = self.packets.pop_first() else {
            return Next::Wait;
        };
        self.next = Some(number + 1);
        self.stats.played += 1;
        Next::Packet(packet)
    }

    fn guess(&mut self, next: i64) -> Next {
        let waits_on = self.longer > 0;
        self.longer = self.longer.saturating_sub(1);
        self.next = Some(if waits_on { next } else { next + 1 });
        self.stats.guessed += 1;
        Next::Guess
    }

    /// Keeps the wait near what the link needs. Called just before a packet is played.
    fn look(&mut self) {
        let waits = self.until.since(self.now) + self.packets.len() as u64 * PACKET_US;
        self.least_us = self.least_us.min(waits);
        self.looked += 1;
        if self.looked < LOOK_EVERY {
            return;
        }
        self.looked = 0;
        self.misses = 0;
        // At its least the wait is a packet or so under the target, when it is what it should be.
        let least = std::mem::replace(&mut self.least_us, u64::MAX);
        if least > (self.target as u64 + 1) * PACKET_US && self.packets.len() > 1 {
            self.packets.pop_first();
            self.stats.skipped += 1;
        }
        self.calm += 1;
        if self.calm >= CALM_LOOKS {
            self.calm = 0;
            self.target = (self.target - 1).max(self.base);
        }
    }
}

/// What the mixer pulls a speaker's samples from.
pub(crate) struct VoiceSource {
    shared: Shared,
    decoder: Option<VoiceDecoder>,
    pcm: [f32; VOICE_FRAME],
    /// Samples of `pcm` already given.
    given: usize,
    gain: f32,
}

impl VoiceSource {
    pub fn new(shared: Shared) -> Self {
        Self {
            shared,
            decoder: VoiceDecoder::new()
                .inspect_err(|e| tracing::warn!("no voice decoder: {e}"))
                .ok(),
            pcm: [0.0; VOICE_FRAME],
            given: VOICE_FRAME,
            gain: 1.0,
        }
    }

    /// Decodes the next 20 ms into `pcm`; false when there is nothing to play now.
    fn next(&mut self) -> bool {
        let Some(decoder) = &mut self.decoder else {
            return false;
        };
        let (next, gain, fresh) = {
            let mut p = lock(&self.shared);
            let fresh = std::mem::take(&mut p.fresh);
            let next = p.take();
            p.stats.wait_ms = p.target as u32 * PACKET_MS as u32;
            (next, p.gain, fresh)
        };
        if fresh {
            let _ = decoder.reset();
            self.gain = gain;
        }
        let pcm = &mut self.pcm;
        let decoded = match &next {
            Next::Wait => return false,
            Next::Packet(packet) => decoder.decode(packet, pcm),
            Next::Recover(packet) => decoder.recover(packet, pcm),
            Next::Guess => decoder.conceal(pcm),
        };
        if decoded.is_err() {
            pcm.fill(0.0);
        }
        // A change of volume over the 20 ms, so that it does not click.
        let step = (gain - self.gain) / VOICE_FRAME as f32;
        for s in pcm.iter_mut() {
            self.gain += step;
            *s *= self.gain;
        }
        self.gain = gain;
        self.given = 0;
        true
    }
}

impl SoundSource for VoiceSource {
    fn read(&mut self, out: &mut [f32]) -> usize {
        let mut written = 0;
        while written < out.len() {
            if self.given == VOICE_FRAME && !self.next() {
                break;
            }
            let n = (out.len() - written).min(VOICE_FRAME - self.given);
            out[written..written + n].copy_from_slice(&self.pcm[self.given..self.given + n]);
            self.given += n;
            written += n;
        }
        written
    }

    /// Nothing that was said is kept, so it goes on from what comes next.
    fn seek(&mut self, _frame: u64) {}

    fn waiting(&self) -> bool {
        true
    }

    fn lead_ms(&self) -> Option<u32> {
        Some(LEAD_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_audio_codec::{VoiceEncodeSettings, VoiceEncoder};

    /// Ten seconds of a hum, as packets.
    fn hum() -> Vec<Vec<u8>> {
        let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
        (0..500)
            .map(|frame| {
                let pcm = std::array::from_fn(|i| {
                    let t = (frame * VOICE_FRAME + i) as f32 / 48_000.0;
                    let wobble = 0.6 + 0.4 * (t * 3.0 * std::f32::consts::TAU).sin();
                    0.3 * wobble * (t * 220.0 * std::f32::consts::TAU).sin()
                });
                let mut out = Vec::new();
                encoder.encode(&pcm, &mut out).unwrap();
                out
            })
            .collect()
    }

    /// Plays packets that arrive at the given times (ms, packet), pulling 10 ms at a time for
    /// `ms`; returns the stats, the silent 10 ms pieces after the first sound, and the first sound's time.
    fn play(mut arrivals: Vec<(u64, usize)>, ms: u64) -> (PlayoutStats, usize, u64) {
        let packets = hum();
        arrivals.sort();
        let shared: Shared = Arc::new(Mutex::new(Playout::new(40)));
        let mut source = VoiceSource::new(Arc::clone(&shared));
        let mut arrivals = arrivals.into_iter().peekable();
        let (mut silent, mut first) = (0, None);
        for now in (0..ms).step_by(10) {
            while let Some((_, n)) = arrivals.next_if(|(at, _)| *at <= now) {
                lock(&shared).push(n as u16, packets[n].clone());
            }
            lock(&shared).set_now(NetInstant::from_millis(now));
            let mut out = [0.0; 480];
            match source.read(&mut out) {
                480 => {
                    first.get_or_insert(now);
                }
                n if first.is_some() => silent += usize::from(n < 480),
                _ => {}
            }
        }
        let stats = lock(&shared).stats;
        (stats, silent, first.unwrap())
    }

    #[test]
    fn even_packets_play_whole_after_a_short_wait() {
        let (stats, silent, first) = play((0..500).map(|n| (n as u64 * 20, n)).collect(), 10_000);
        assert!((20..=40).contains(&first), "{first}");
        assert_eq!(
            (stats.late, stats.skipped, stats.recovered),
            (0, 0, 0),
            "{stats:?}"
        );
        assert!(stats.played >= 498 && silent == 0, "{stats:?} {silent}");
        assert_eq!(stats.wait_ms, 40);
    }

    #[test]
    fn lost_packets_are_filled_in_and_the_speaker_stays_in_time() {
        let kept = (0..500).filter(|n| n % 20 != 7);
        let (stats, silent, _) = play(kept.map(|n| (n as u64 * 20, n)).collect(), 10_000);
        assert_eq!((stats.recovered, silent), (25, 0), "{stats:?}");
    }

    #[test]
    fn an_uneven_link_gets_a_longer_wait_and_then_few_are_late() {
        // Up to 150 ms late, by a fixed pattern.
        let late = |n: usize| (n as u64 * 7_919) % 150;
        let uneven = (0..500).map(|n| (n as u64 * 20 + late(n), n)).collect();
        let (stats, _, _) = play(uneven, 10_000);
        assert!(stats.wait_ms > 40, "{stats:?}");
        assert!(stats.late + stats.guessed < 60, "{stats:?}");
        assert!(stats.played > 440, "{stats:?}");
    }

    #[test]
    fn a_pause_is_silence_and_the_next_sentence_plays_whole() {
        let said = (0..50).chain(200..250);
        let (stats, silent, _) = play(said.map(|n| (n as u64 * 20, n)).collect(), 5_500);
        assert_eq!((stats.played, stats.late), (100, 0), "{stats:?}");
        assert!(silent > 250, "{silent}");
    }

    #[test]
    fn a_wait_that_has_grown_comes_down_again() {
        // The speaker's computer hung for 300 ms and then sent it all.
        let hung = |n: usize| {
            if (100..115).contains(&n) {
                2_300
            } else {
                n as u64 * 20
            }
        };
        let (stats, _, _) = play((0..500).map(|n| (hung(n), n)).collect(), 10_000);
        assert!(stats.skipped > 5, "{stats:?}");
        assert!(stats.played > 470, "{stats:?}");
        assert_eq!(stats.wait_ms, 40);
    }

    #[test]
    fn numbers_wrap_and_a_full_queue_keeps_the_newest() {
        let mut p = Playout::new(40);
        for n in 0..100_u32 {
            p.push((65_500 + n) as u16, vec![n as u8]);
        }
        assert_eq!(p.packets.len(), MAX_QUEUED);
        let Next::Packet(first) = p.take() else {
            panic!("nothing to play")
        };
        assert_eq!(first, [98], "the newest two, which is the wait");
        p.clear();
        assert!(p.is_idle());
    }

    #[test]
    fn a_voice_that_comes_back_in_reach_is_not_late() {
        // Half a second of packets came while the mixer did not ask for them.
        let mut p = Playout::new(40);
        for n in 0..60 {
            p.set_now(NetInstant::from_millis(u64::from(n) * 20));
            p.push(n, vec![n as u8]);
        }
        let Next::Packet(first) = p.take() else {
            panic!("nothing to play")
        };
        assert_eq!(first, [58]);
    }
}
