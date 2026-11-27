//! What a challenge run produced (NARR-08), as compact versioned bytes, and the best result per
//! challenge kept in the game's saves.
//!
//! The bytes are magic `MCHR`, the version, the body in little-endian fixed order and the
//! blake3 of the body. Reading them refuses damage, a newer version, a hash mismatch, trailing
//! bytes, lists over their bounds and anything out of order, and never panics: a result comes
//! back from a save or a leaderboard as the one encoding of its content.

use std::collections::BTreeMap;

use euc_ecs::{Resource, World};
use euc_gameplay::{SaveError, SaveParticipant};
use serde::{Deserialize, Serialize};

use super::run::{OutReason, RaceTime};
use super::{Challenge, ChallengeId, MAX_RACERS, MAX_TIERS};
use crate::quest::{QuestEffect, QuestKey};
use crate::NarrativeError;

/// The result format this build writes.
pub const CHALLENGE_RESULT_VERSION: u16 = 1;
const MAGIC: &[u8; 4] = b"MCHR";

/// The records' key in a save file.
pub const RECORDS_SAVE_KEY: &str = "narrative.challenge_records";
const RECORDS_VERSION: u32 = 1;
/// The most records one save holds.
const MAX_RECORDS: usize = 1 << 16;

/// How a racer's run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultStatus {
    Finished { place: u32, time: RaceTime },
    Out { reason: OutReason, at: RaceTime },
}

/// One racer's run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RacerResult {
    pub slot: u16,
    pub status: ResultStatus,
    /// Each closed lap's own time (in any order: the finish time).
    pub laps: Vec<RaceTime>,
    /// The time since "go" at every gate taken, in order.
    pub splits: Vec<RaceTime>,
}

impl RacerResult {
    pub fn finish_time(&self) -> Option<RaceTime> {
        match self.status {
            ResultStatus::Finished { time, .. } => Some(time),
            ResultStatus::Out { .. } => None,
        }
    }
}

/// A finished run: the challenge, the course it ran on, the tick rate its times count in, the
/// subject's outcome and every racer's run, by slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeResult {
    #[serde(with = "challenge_id")]
    pub challenge: ChallengeId,
    pub course_hash: [u8; 32],
    pub tick_hz: u32,
    pub subject: u16,
    pub won: bool,
    pub tier: Option<u8>,
    pub racers: Vec<RacerResult>,
}

mod challenge_id {
    use super::{ChallengeId, QuestKey};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(id: &ChallengeId, s: S) -> Result<S::Ok, S::Error> {
        id.0.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ChallengeId, D::Error> {
        QuestKey::deserialize(d).map(ChallengeId)
    }
}

fn bad(message: &str) -> NarrativeError {
    NarrativeError::Invalid(format!("challenge result: {message}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], NarrativeError> {
        if self.bytes.len() < n {
            return Err(bad("truncated"));
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, NarrativeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, NarrativeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, NarrativeError> {
        let mut a = [0; 4];
        a.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(a))
    }

    fn u64(&mut self) -> Result<u64, NarrativeError> {
        let mut a = [0; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }

    /// `count` times, each `size` bytes: refused when the bytes left cannot hold them, so a
    /// damaged count never allocates.
    fn times(&mut self, count: usize) -> Result<Vec<RaceTime>, NarrativeError> {
        if count > self.bytes.len() / 8 {
            return Err(bad("list longer than the data"));
        }
        (0..count).map(|_| self.u64().map(RaceTime)).collect()
    }
}

impl ChallengeResult {
    /// The subject's own run.
    pub fn subject_result(&self) -> Option<&RacerResult> {
        self.racers.iter().find(|r| r.slot == self.subject)
    }

    /// Whether this run is better for the subject than `other`: a win beats a loss, then a
    /// finish beats none, then the faster time. Runs on different courses do not compare.
    pub fn beats(&self, other: &ChallengeResult) -> bool {
        if self.challenge != other.challenge || self.course_hash != other.course_hash {
            return false;
        }
        let key = |r: &ChallengeResult| {
            let time = r.subject_result().and_then(RacerResult::finish_time);
            // Times in seconds only compare across tick rates; within one they are exact.
            (r.won, time.is_some(), time.map(|t| (t, r.tick_hz)))
        };
        let (a, b) = (key(self), key(other));
        if a.0 != b.0 {
            return a.0;
        }
        if a.1 != b.1 {
            return a.1;
        }
        match (a.2, b.2) {
            (Some((ta, ha)), Some((tb, hb))) => {
                if ha == hb {
                    ta < tb
                } else {
                    // Cross-multiplied, exact: ta / ha < tb / hb.
                    u128::from(ta.0) * u128::from(hb) < u128::from(tb.0) * u128::from(ha)
                }
            }
            _ => false,
        }
    }

    /// The reward effects the subject earned on `challenge`, in authored order.
    pub fn rewards(&self, challenge: &Challenge, out: &mut Vec<QuestEffect>) {
        if let Some(r) = self.subject_result() {
            challenge.outcome_rewards(r, self.won, self.tier, out);
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(64 + self.racers.len() * 32);
        body.extend_from_slice(&self.challenge.0 .0.to_le_bytes());
        body.extend_from_slice(&self.course_hash);
        body.extend_from_slice(&self.tick_hz.to_le_bytes());
        body.extend_from_slice(&self.subject.to_le_bytes());
        body.push(u8::from(self.won));
        body.push(self.tier.unwrap_or(u8::MAX));
        body.extend_from_slice(&(self.racers.len() as u16).to_le_bytes());
        for r in &self.racers {
            body.extend_from_slice(&r.slot.to_le_bytes());
            match r.status {
                ResultStatus::Finished { place, time } => {
                    body.push(0);
                    body.extend_from_slice(&place.to_le_bytes());
                    body.extend_from_slice(&time.0.to_le_bytes());
                }
                ResultStatus::Out { reason, at } => {
                    body.push(1);
                    match reason {
                        OutReason::TimeLimit => body.push(0),
                        OutReason::Leash => body.push(1),
                        OutReason::Retired => body.push(2),
                        OutReason::Unfinished => body.push(3),
                        OutReason::Rule(key) => {
                            body.push(4);
                            body.extend_from_slice(&key.0.to_le_bytes());
                        }
                    }
                    body.extend_from_slice(&at.0.to_le_bytes());
                }
            }
            body.extend_from_slice(&(r.laps.len() as u32).to_le_bytes());
            r.laps
                .iter()
                .for_each(|t| body.extend_from_slice(&t.0.to_le_bytes()));
            body.extend_from_slice(&(r.splits.len() as u32).to_le_bytes());
            r.splits
                .iter()
                .for_each(|t| body.extend_from_slice(&t.0.to_le_bytes()));
        }
        let mut out = Vec::with_capacity(body.len() + 38);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&CHALLENGE_RESULT_VERSION.to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(blake3::hash(&body).as_bytes());
        out
    }

    /// Reads [`Self::to_bytes`]. Never panics.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError> {
        if bytes.len() < 6 + 32 || &bytes[..4] != MAGIC {
            return Err(bad("not a challenge result"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version > CHALLENGE_RESULT_VERSION {
            return Err(NarrativeError::BadVersion(version));
        }
        let body = &bytes[6..bytes.len() - 32];
        if blake3::hash(body).as_bytes() != &bytes[bytes.len() - 32..] {
            return Err(bad("damaged"));
        }
        let mut r = Reader { bytes: body };
        let challenge = ChallengeId(QuestKey(r.u64()?));
        let mut course_hash = [0; 32];
        course_hash.copy_from_slice(r.take(32)?);
        let tick_hz = r.u32()?;
        let subject = r.u16()?;
        let won = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(bad("won is not 0 or 1")),
        };
        let tier = match r.u8()? {
            u8::MAX => None,
            t if usize::from(t) < MAX_TIERS => Some(t),
            _ => return Err(bad("tier out of range")),
        };
        let count = usize::from(r.u16()?);
        if tick_hz == 0 || count == 0 || count > MAX_RACERS || usize::from(subject) >= count {
            return Err(bad("bad header"));
        }
        let mut racers = Vec::with_capacity(count);
        for i in 0..count {
            let slot = r.u16()?;
            if usize::from(slot) != i {
                return Err(bad("racers out of order"));
            }
            let status = match r.u8()? {
                0 => {
                    let place = r.u32()?;
                    if place == 0 || place as usize > count {
                        return Err(bad("place out of range"));
                    }
                    ResultStatus::Finished {
                        place,
                        time: RaceTime(r.u64()?),
                    }
                }
                1 => {
                    let reason = match r.u8()? {
                        0 => OutReason::TimeLimit,
                        1 => OutReason::Leash,
                        2 => OutReason::Retired,
                        3 => OutReason::Unfinished,
                        4 => OutReason::Rule(QuestKey(r.u64()?)),
                        _ => return Err(bad("unknown reason")),
                    };
                    ResultStatus::Out {
                        reason,
                        at: RaceTime(r.u64()?),
                    }
                }
                _ => return Err(bad("unknown status")),
            };
            let laps = r.u32()? as usize;
            let laps = r.times(laps)?;
            let splits = r.u32()? as usize;
            let splits = r.times(splits)?;
            racers.push(RacerResult {
                slot,
                status,
                laps,
                splits,
            });
        }
        if !r.bytes.is_empty() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            challenge,
            course_hash,
            tick_hz,
            subject,
            won,
            tier,
            racers,
        })
    }
}

/// The subject's best result per challenge: what the game's saves keep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChallengeRecords {
    best: BTreeMap<ChallengeId, ChallengeResult>,
}

impl Resource for ChallengeRecords {}

impl ChallengeRecords {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps `result` when there is no record for its challenge, the record is from another
    /// cut of the course, or `result` beats it. Returns whether it was kept.
    pub fn offer(&mut self, result: ChallengeResult) -> bool {
        let keep = self
            .best
            .get(&result.challenge)
            .is_none_or(|old| old.course_hash != result.course_hash || result.beats(old));
        if keep {
            self.best.insert(result.challenge, result);
        }
        keep
    }

    pub fn best(&self, id: ChallengeId) -> Option<&ChallengeResult> {
        self.best.get(&id)
    }

    /// By challenge id.
    pub fn iter(&self) -> impl Iterator<Item = &ChallengeResult> {
        self.best.values()
    }

    pub fn len(&self) -> usize {
        self.best.len()
    }

    pub fn is_empty(&self) -> bool {
        self.best.is_empty()
    }

    /// The count, then each result's length and bytes, by challenge id.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.best.len() as u32).to_le_bytes());
        for result in self.best.values() {
            let bytes = result.to_bytes();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&bytes);
        }
        out
    }

    /// Reads [`Self::to_bytes`]. Never panics.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NarrativeError> {
        let mut r = Reader { bytes };
        let count = r.u32()? as usize;
        if count > MAX_RECORDS {
            return Err(bad("too many records"));
        }
        let mut best = BTreeMap::new();
        let mut last: Option<ChallengeId> = None;
        for _ in 0..count {
            let len = r.u32()? as usize;
            let result = ChallengeResult::from_bytes(r.take(len)?)?;
            if last.is_some_and(|l| l >= result.challenge) {
                return Err(bad("records out of order"));
            }
            last = Some(result.challenge);
            best.insert(result.challenge, result);
        }
        if !r.bytes.is_empty() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self { best })
    }
}

/// Saves the [`ChallengeRecords`] resource through gameplay's saves. No records save as an empty
/// blob, and an empty blob loads as no records.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChallengeRecordSaves;

impl SaveParticipant for ChallengeRecordSaves {
    fn key(&self) -> String {
        RECORDS_SAVE_KEY.into()
    }

    fn version(&self) -> u32 {
        RECORDS_VERSION
    }

    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError> {
        Ok(world
            .resource::<ChallengeRecords>()
            .filter(|r| !r.is_empty())
            .map(ChallengeRecords::to_bytes)
            .unwrap_or_default())
    }

    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        let error = |message: String| SaveError::Participant {
            key: RECORDS_SAVE_KEY.into(),
            message,
        };
        if version > RECORDS_VERSION {
            return Err(error(format!(
                "records version {version} is newer than {RECORDS_VERSION}"
            )));
        }
        let records = if data.is_empty() {
            ChallengeRecords::new()
        } else {
            ChallengeRecords::from_bytes(data).map_err(|e| error(e.to_string()))?
        };
        world.insert_resource(records);
        Ok(())
    }
}
