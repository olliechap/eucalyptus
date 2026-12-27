//! A run saved part way (NARR-17): the whole state of a [`ChallengeRun`] as versioned bytes, so
//! a run loaded into a fresh world carries on exactly as the run that never stopped.
//!
//! The bytes are magic `MCRS`, the version, the body in little-endian fixed order and the
//! blake3 of the body, the framing of results and ghosts. The body is the challenge id and
//! course hash (a save loads only on that course), the run's counters, each racer's state
//! (positions as `f64` bit patterns, so a resume moves on from the exact point), the events not
//! yet drained, and every ghost being recorded or raced, each as a ghost's own bytes. Values the
//! challenge gives (the time limit, the leash in ticks) are not saved; they are worked out again
//! on load. Reading refuses damage, a newer version, another course and any state that does
//! not hold together on the challenge, and never panics.

use std::sync::Arc;

use super::super::ghost::Ghost;
use super::super::{Challenge, ChallengeId, GateOrder, Scoring, MAX_GHOST_FRAMES, MAX_RACERS};
use super::{
    ChallengeEvent, ChallengeRun, OutReason, RaceTime, RacerState, RacerStatus, Recording, RunPhase,
};
use crate::quest::QuestKey;
use crate::NarrativeError;

/// The run format this build writes.
pub const CHALLENGE_RUN_VERSION: u16 = 1;
const MAGIC: &[u8; 4] = b"MCRS";
/// Magic, version and the trailing hash.
const FRAME: usize = 4 + 2 + 32;
/// Challenge id and course hash, at the start of the body.
const COURSE: usize = 8 + 32;
/// "None" for an optional `u32` (a gate, a pickup).
const NONE_U32: u32 = u32::MAX;
/// The most ticks a saved run has taken: over 580 years at 60 Hz, and far enough below
/// `u64::MAX` / 65536 that a loaded run's times never overflow as it plays on.
const MAX_FRAME: u64 = 1 << 40;

fn bad(message: &str) -> NarrativeError {
    NarrativeError::Invalid(format!("challenge run save: {message}"))
}

/// Seals `body` as magic, version, body, blake3 of the body.
pub(crate) fn seal(magic: &[u8; 4], version: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + FRAME);
    out.extend_from_slice(magic);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(blake3::hash(body).as_bytes());
    out
}

/// The body of sealed bytes, with its version: refuses another magic, damage and a version
/// above `newest`.
pub(crate) fn unseal<'a>(
    magic: &[u8; 4],
    newest: u16,
    bytes: &'a [u8],
    what: &str,
) -> Result<(u16, &'a [u8]), NarrativeError> {
    if bytes.len() < FRAME || &bytes[..4] != magic {
        return Err(NarrativeError::Invalid(format!("not a {what}")));
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version > newest {
        return Err(NarrativeError::BadVersion(version));
    }
    let body = &bytes[6..bytes.len() - 32];
    if blake3::hash(body).as_bytes() != &bytes[bytes.len() - 32..] {
        return Err(NarrativeError::Invalid(format!("{what}: damaged")));
    }
    Ok((version, body))
}

/// Little-endian writes into a body.
pub(crate) struct Writer(pub(crate) Vec<u8>);

impl Writer {
    pub(crate) fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub(crate) fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    /// A length, then the bytes.
    pub(crate) fn blob(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.0.extend_from_slice(bytes);
    }
    fn times(&mut self, times: &[RaceTime]) {
        self.u32(times.len() as u32);
        times.iter().for_each(|t| self.u64(t.0));
    }
    /// `bits` packed eight to a byte, low bit first; the reader knows the length.
    fn bits(&mut self, bits: &[bool]) {
        for chunk in bits.chunks(8) {
            let byte = chunk
                .iter()
                .enumerate()
                .fold(0u8, |b, (i, on)| b | (u8::from(*on) << i));
            self.u8(byte);
        }
    }
    fn reason(&mut self, reason: OutReason) {
        match reason {
            OutReason::TimeLimit => self.u8(0),
            OutReason::Leash => self.u8(1),
            OutReason::Retired => self.u8(2),
            OutReason::Unfinished => self.u8(3),
            OutReason::Rule(key) => {
                self.u8(4);
                self.u64(key.0);
            }
        }
    }
}

/// Little-endian reads from a body. Every read checks the bytes left, and every list length is
/// checked against them before anything is allocated.
pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) what: &'static str,
}

impl<'a> Reader<'a> {
    pub(crate) fn bad(&self, message: &str) -> NarrativeError {
        NarrativeError::Invalid(format!("{}: {message}", self.what))
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], NarrativeError> {
        if self.bytes.len() < n {
            return Err(self.bad("truncated"));
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }
    pub(crate) fn u8(&mut self) -> Result<u8, NarrativeError> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn u16(&mut self) -> Result<u16, NarrativeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub(crate) fn u32(&mut self) -> Result<u32, NarrativeError> {
        let mut a = [0; 4];
        a.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(a))
    }
    pub(crate) fn u64(&mut self) -> Result<u64, NarrativeError> {
        let mut a = [0; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }
    pub(crate) fn f64(&mut self) -> Result<f64, NarrativeError> {
        self.u64().map(f64::from_bits)
    }
    pub(crate) fn bool(&mut self) -> Result<bool, NarrativeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(self.bad("a flag that is not 0 or 1")),
        }
    }
    pub(crate) fn blob(&mut self) -> Result<&'a [u8], NarrativeError> {
        let len = self.u32()? as usize;
        self.take(len)
    }
    /// A count of items each at least `size` bytes: refused when the bytes left cannot hold
    /// them.
    pub(crate) fn count(&mut self, size: usize) -> Result<usize, NarrativeError> {
        let n = self.u32()? as usize;
        if n > self.bytes.len() / size.max(1) {
            return Err(self.bad("list longer than the data"));
        }
        Ok(n)
    }
    fn times(&mut self) -> Result<Vec<RaceTime>, NarrativeError> {
        let n = self.count(8)?;
        (0..n).map(|_| self.u64().map(RaceTime)).collect()
    }
    fn bits(&mut self, len: usize) -> Result<Vec<bool>, NarrativeError> {
        let bytes = self.take(len.div_ceil(8))?;
        let bits: Vec<bool> = (0..len)
            .map(|i| (bytes[i / 8] >> (i % 8)) & 1 == 1)
            .collect();
        // Bits past the end are zero, so the bytes are the one encoding of the set.
        if !len.is_multiple_of(8) && bytes.last().is_some_and(|b| b >> (len % 8) != 0) {
            return Err(self.bad("bits set past the end of a set"));
        }
        Ok(bits)
    }
    fn reason(&mut self) -> Result<OutReason, NarrativeError> {
        Ok(match self.u8()? {
            0 => OutReason::TimeLimit,
            1 => OutReason::Leash,
            2 => OutReason::Retired,
            3 => OutReason::Unfinished,
            4 => OutReason::Rule(QuestKey(self.u64()?)),
            _ => return Err(self.bad("unknown reason")),
        })
    }
}

fn opt_u32(v: Option<u32>) -> u32 {
    v.unwrap_or(NONE_U32)
}

fn write_status(w: &mut Writer, status: RacerStatus) {
    match status {
        RacerStatus::Racing => w.u8(0),
        RacerStatus::Finished { place, time } => {
            w.u8(1);
            w.u32(place);
            w.u64(time.0);
        }
        RacerStatus::Out { reason, at } => {
            w.u8(2);
            w.reason(reason);
            w.u64(at.0);
        }
    }
}

fn read_status(r: &mut Reader) -> Result<RacerStatus, NarrativeError> {
    Ok(match r.u8()? {
        0 => RacerStatus::Racing,
        1 => RacerStatus::Finished {
            place: r.u32()?,
            time: RaceTime(r.u64()?),
        },
        2 => RacerStatus::Out {
            reason: r.reason()?,
            at: RaceTime(r.u64()?),
        },
        _ => return Err(r.bad("unknown status")),
    })
}

fn write_event(w: &mut Writer, event: &ChallengeEvent) {
    match *event {
        ChallengeEvent::Countdown { seconds_left } => {
            w.u8(0);
            w.u32(seconds_left);
        }
        ChallengeEvent::Go => w.u8(1),
        ChallengeEvent::Gate {
            slot,
            gate,
            lap,
            time,
        } => {
            w.u8(2);
            w.u16(slot);
            w.u32(gate);
            w.u32(lap);
            w.u64(time.0);
        }
        ChallengeEvent::Lap { slot, lap, time } => {
            w.u8(3);
            w.u16(slot);
            w.u32(lap);
            w.u64(time.0);
        }
        ChallengeEvent::LeashWarning { slot } => {
            w.u8(4);
            w.u16(slot);
        }
        ChallengeEvent::Finished { slot, place, time } => {
            w.u8(5);
            w.u16(slot);
            w.u32(place);
            w.u64(time.0);
        }
        ChallengeEvent::Out { slot, reason } => {
            w.u8(6);
            w.u16(slot);
            w.reason(reason);
        }
        ChallengeEvent::Score {
            slot,
            points,
            total,
            pickup,
        } => {
            w.u8(7);
            w.u16(slot);
            w.u32(points);
            w.u32(total);
            w.u32(opt_u32(pickup));
        }
        ChallengeEvent::Ended { won, tier } => {
            w.u8(8);
            w.u8(u8::from(won));
            w.u8(tier.unwrap_or(u8::MAX));
        }
    }
}

/// An event, checked against the run's racers, gates, pickups and tiers.
fn read_event(
    r: &mut Reader,
    challenge: &Challenge,
    racers: u16,
) -> Result<ChallengeEvent, NarrativeError> {
    let slot = |r: &mut Reader| -> Result<u16, NarrativeError> {
        let s = r.u16()?;
        if s >= racers {
            return Err(r.bad("an event for a slot out of range"));
        }
        Ok(s)
    };
    Ok(match r.u8()? {
        0 => ChallengeEvent::Countdown {
            seconds_left: r.u32()?,
        },
        1 => ChallengeEvent::Go,
        2 => {
            let slot = slot(r)?;
            let gate = r.u32()?;
            if gate as usize >= challenge.gates().len() {
                return Err(r.bad("an event for a gate out of range"));
            }
            ChallengeEvent::Gate {
                slot,
                gate,
                lap: r.u32()?,
                time: RaceTime(r.u64()?),
            }
        }
        3 => ChallengeEvent::Lap {
            slot: slot(r)?,
            lap: r.u32()?,
            time: RaceTime(r.u64()?),
        },
        4 => ChallengeEvent::LeashWarning { slot: slot(r)? },
        5 => ChallengeEvent::Finished {
            slot: slot(r)?,
            place: r.u32()?,
            time: RaceTime(r.u64()?),
        },
        6 => ChallengeEvent::Out {
            slot: slot(r)?,
            reason: r.reason()?,
        },
        7 => {
            let slot = slot(r)?;
            let (points, total) = (r.u32()?, r.u32()?);
            let pickup = match r.u32()? {
                NONE_U32 => None,
                p if (p as usize) < challenge.pickups().len() => Some(p),
                _ => return Err(r.bad("an event for a pickup out of range")),
            };
            ChallengeEvent::Score {
                slot,
                points,
                total,
                pickup,
            }
        }
        8 => {
            let won = r.bool()?;
            let tier = read_tier(r, challenge)?;
            ChallengeEvent::Ended { won, tier }
        }
        _ => return Err(r.bad("unknown event")),
    })
}

fn read_tier(r: &mut Reader, challenge: &Challenge) -> Result<Option<u8>, NarrativeError> {
    match r.u8()? {
        u8::MAX => Ok(None),
        t if usize::from(t) < challenge.source().tiers.len() => Ok(Some(t)),
        _ => Err(r.bad("tier out of range")),
    }
}

impl ChallengeRun {
    /// The run's whole state as [`CHALLENGE_RUN_VERSION`] bytes (NARR-17). The same state gives
    /// the same bytes, and [`Self::from_save_bytes`] on the same challenge gives a run that
    /// carries on exactly as this one does.
    pub fn to_save_bytes(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(256 + self.racers.len() * 128));
        w.u64(self.challenge.id().0 .0);
        w.0.extend_from_slice(&self.challenge.course_hash());
        w.u32(self.tick_hz);
        w.u16(self.subject);
        w.u16(self.racers.len() as u16);
        w.u8(match self.phase {
            RunPhase::Countdown => 0,
            RunPhase::Running => 1,
            RunPhase::Ended => 2,
        });
        w.u64(self.countdown_left);
        w.u64(self.ticks);
        w.u64(self.frame);
        w.u32(self.finished);
        match self.outcome {
            None => w.u8(0),
            Some((won, tier)) => {
                w.u8(1);
                w.u8(u8::from(won));
                w.u8(tier.unwrap_or(u8::MAX));
            }
        }
        for racer in &self.racers {
            match racer.last {
                None => w.u8(0),
                Some(p) => {
                    w.u8(1);
                    p.iter().for_each(|v| w.f64(*v));
                }
            }
            w.u32(opt_u32(racer.from));
            w.u32(racer.laps_done);
            w.u32(racer.gates_done);
            w.u64(racer.bonus.0);
            w.u64(racer.lap_start.0);
            w.times(&racer.laps);
            w.times(&racer.splits);
            // One gate a split.
            racer.route.iter().for_each(|g| w.u32(*g));
            w.bits(&racer.taken);
            w.bits(&racer.picked);
            w.u32(racer.score);
            write_status(&mut w, racer.status);
            match racer.leash_since {
                None => w.u8(0),
                Some(t) => {
                    w.u8(1);
                    w.u64(t);
                }
            }
        }
        w.u32(self.events.len() as u32);
        self.events.iter().for_each(|e| write_event(&mut w, e));
        w.u16(self.recordings.len() as u16);
        for rec in &self.recordings {
            w.u16(rec.slot);
            w.u8(u8::from(rec.live));
            let ghost = Ghost::new(
                self.challenge.id(),
                self.challenge.course_hash(),
                self.tick_hz,
                rec.slot,
                rec.frames.clone(),
                rec.moves.clone(),
            )
            // A recording stops growing at the ghost's limit.
            .expect("a recording holds at most MAX_GHOST_FRAMES frames");
            w.blob(&ghost.to_bytes());
        }
        w.u16(self.ghosts.len() as u16);
        for (slot, ghost) in &self.ghosts {
            w.u16(*slot);
            w.blob(&ghost.to_bytes());
        }
        seal(MAGIC, CHALLENGE_RUN_VERSION, &w.0)
    }

    /// The challenge and course hash that run save `bytes` names, read without loading it, so
    /// the game can find the challenge to load it on. Refuses damage and a newer version.
    pub fn saved_course(bytes: &[u8]) -> Result<(ChallengeId, [u8; 32]), NarrativeError> {
        let (_, body) = unseal(MAGIC, CHALLENGE_RUN_VERSION, bytes, "challenge run save")?;
        if body.len() < COURSE {
            return Err(bad("truncated"));
        }
        let mut id = [0; 8];
        id.copy_from_slice(&body[..8]);
        let mut course = [0; 32];
        course.copy_from_slice(&body[8..COURSE]);
        Ok((ChallengeId(QuestKey(u64::from_le_bytes(id))), course))
    }

    /// Reads [`Self::to_save_bytes`] on `challenge`. Refuses damage, a newer version, a save of
    /// another challenge or course, and state that does not hold together on this challenge.
    /// Never panics.
    pub fn from_save_bytes(
        challenge: Arc<Challenge>,
        bytes: &[u8],
    ) -> Result<Self, NarrativeError> {
        let (id, course) = Self::saved_course(bytes)?;
        if id != challenge.id() {
            return Err(bad("a save of another challenge"));
        }
        if course != challenge.course_hash() {
            return Err(bad("a save of another cut of the course"));
        }
        let body = &bytes[6..bytes.len() - 32];
        let mut r = Reader {
            bytes: &body[COURSE..],
            what: "challenge run save",
        };
        let tick_hz = r.u32()?;
        let subject = r.u16()?;
        let count = r.u16()?;
        if usize::from(count) > MAX_RACERS {
            return Err(bad("too many racers"));
        }
        // The racer count, grid, subject and tick rate as a new run checks them.
        let mut run = Self::new(challenge.clone(), count, subject, tick_hz)?;
        run.phase = match r.u8()? {
            0 => RunPhase::Countdown,
            1 => RunPhase::Running,
            2 => RunPhase::Ended,
            _ => return Err(bad("unknown phase")),
        };
        run.countdown_left = r.u64()?;
        run.ticks = r.u64()?;
        run.frame = r.u64()?;
        run.finished = r.u32()?;
        run.outcome = match r.u8()? {
            0 => None,
            1 => {
                let won = r.bool()?;
                Some((won, read_tier(&mut r, &challenge)?))
            }
            _ => return Err(bad("unknown outcome")),
        };
        let any = challenge.order() == GateOrder::AnyOrder;
        for slot in 0..usize::from(count) {
            let racer = read_racer(&mut r, &challenge, &run, any)?;
            run.racers[slot] = racer;
        }
        let events = r.count(1)?;
        run.events.reserve(events);
        for _ in 0..events {
            run.events.push(read_event(&mut r, &challenge, count)?);
        }
        let mut used = vec![false; usize::from(count)];
        let mut claim = |slot: u16| -> Result<(), NarrativeError> {
            match used.get_mut(usize::from(slot)) {
                Some(u) if !*u => {
                    *u = true;
                    Ok(())
                }
                Some(_) => Err(bad("a slot records or races two ghosts")),
                None => Err(bad("a ghost for a slot out of range")),
            }
        };
        let fits = |g: &Ghost, slot: Option<u16>| {
            g.challenge() == challenge.id()
                && g.course_hash() == challenge.course_hash()
                && g.tick_hz() == tick_hz
                && slot.is_none_or(|s| g.slot() == s)
        };
        let recordings = usize::from(r.u16()?);
        for _ in 0..recordings {
            let slot = r.u16()?;
            claim(slot)?;
            let live = r.bool()?;
            let ghost = Ghost::from_bytes(r.blob()?)?;
            if !fits(&ghost, Some(slot)) {
                return Err(bad("a recording of another run"));
            }
            let frames = ghost.frame_list();
            if frames.len() as u64 > run.frame || frames.len() > MAX_GHOST_FRAMES {
                return Err(bad("a recording longer than the run"));
            }
            run.recordings.push(Recording {
                slot,
                frames: frames.to_vec(),
                moves: ghost.move_list().to_vec(),
                live,
            });
        }
        let ghosts = usize::from(r.u16()?);
        for _ in 0..ghosts {
            let slot = r.u16()?;
            claim(slot)?;
            let ghost = Ghost::from_bytes(r.blob()?)?;
            if !fits(&ghost, None) {
                return Err(bad("a ghost of another challenge, course or tick rate"));
            }
            run.ghosts.push((slot, Arc::new(ghost)));
        }
        if !r.bytes.is_empty() {
            return Err(bad("trailing bytes"));
        }
        check_run(&run)?;
        Ok(run)
    }
}

/// One racer's state, checked on its own against the challenge and the run's counters.
fn read_racer(
    r: &mut Reader,
    challenge: &Challenge,
    run: &ChallengeRun,
    any: bool,
) -> Result<RacerState, NarrativeError> {
    let gates = challenge.gates().len();
    let last = match r.u8()? {
        0 => None,
        1 => {
            let p = [r.f64()?, r.f64()?, r.f64()?];
            if !p.iter().all(|v| v.is_finite()) {
                return Err(bad("a position that is not finite"));
            }
            Some(p)
        }
        _ => return Err(bad("unknown position flag")),
    };
    let from = match r.u32()? {
        NONE_U32 => None,
        // Only a sequential racer part way round a lap comes from a gate, never the last.
        g if !any && (g as usize) + 1 < gates => Some(g),
        _ => return Err(bad("a gate out of range")),
    };
    let laps_done = r.u32()?;
    let gates_done = r.u32()?;
    let bonus = RaceTime(r.u64()?);
    let lap_start = RaceTime(r.u64()?);
    let laps = r.times()?;
    let splits = r.times()?;
    if splits.len() > r.bytes.len() / 4 {
        return Err(bad("list longer than the data"));
    }
    let mut route = Vec::with_capacity(splits.len());
    for _ in 0..splits.len() {
        let g = r.u32()?;
        if g as usize >= gates {
            return Err(bad("a gate out of range"));
        }
        route.push(g);
    }
    let taken = r.bits(if any { gates } else { 0 })?;
    let picked = r.bits(challenge.pickups().len())?;
    let score = r.u32()?;
    let status = read_status(r)?;
    let leash_since = match r.u8()? {
        0 => None,
        1 => Some(r.u64()?),
        _ => return Err(bad("unknown leash flag")),
    };
    let now = run.elapsed();
    let count = run.racers.len() as u32;
    let ok = gates_done as usize == splits.len()
        && laps.len() == laps_done as usize
        && laps_done <= challenge.laps().max(1)
        && (!any || (laps_done <= 1 && taken.iter().filter(|t| **t).count() == splits.len()))
        && lap_start <= now
        && splits.iter().all(|t| *t <= now)
        && leash_since.is_none_or(|t| t <= run.ticks && challenge.source().leash.is_some())
        && match status {
            RacerStatus::Racing => true,
            RacerStatus::Finished { place, time } => place <= count && time <= now,
            RacerStatus::Out { at, .. } => at <= now,
        };
    if !ok {
        return Err(bad("a racer whose state does not hold together"));
    }
    Ok(RacerState {
        last,
        from,
        laps_done,
        taken,
        gates_done,
        bonus,
        lap_start,
        laps,
        splits,
        route,
        picked,
        score,
        status,
        leash_since,
    })
}

/// The run as a whole: its phase against its counters, places and outcome.
fn check_run(run: &ChallengeRun) -> Result<(), NarrativeError> {
    let racing = run.racers.iter().any(|r| r.status == RacerStatus::Racing);
    let ended = run.phase == RunPhase::Ended;
    let points = run.challenge.scoring() == Scoring::Points;
    // Each tick sets every racer's last position; none before the first.
    let started = run.frame > 0;
    let phase_ok = match run.phase {
        RunPhase::Countdown => run.ticks == 0,
        RunPhase::Running => run.countdown_left == 0,
        RunPhase::Ended => true,
    };
    // In a time challenge finishers are placed on the tick they finish; in a points one when
    // the run ends.
    let places_ok = run.racers.iter().all(|r| match r.status {
        RacerStatus::Finished { place, .. } => (place == 0) == (points && !ended),
        _ => true,
    }) && run.finished as usize <= run.racers.len()
        && (points || run.finished as usize == finishers(run));
    let ok = phase_ok
        && places_ok
        && run.frame >= run.ticks
        && run.frame <= MAX_FRAME
        && run.racers.iter().all(|r| r.last.is_some() == started)
        && ended == run.outcome.is_some()
        && ended != racing;
    if !ok {
        return Err(bad("a run whose state does not hold together"));
    }
    Ok(())
}

fn finishers(run: &ChallengeRun) -> usize {
    run.racers
        .iter()
        .filter(|r| matches!(r.status, RacerStatus::Finished { .. }))
        .count()
}
