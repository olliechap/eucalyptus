//! The active challenge in the game's saves (NARR-17): [`ActiveChallenge`] as versioned bytes
//! around its run's ([`ChallengeRun::to_save_bytes`]), and [`ActiveChallengeSaves`], gameplay's
//! [`SaveParticipant`] for it, beside [`super::ChallengeRecordSaves`].
//!
//! The bytes are magic `MCAC`, the version, the body (the run's bytes, each slot's last
//! position from the game as `f64` bit patterns, and whether the end was reported) and the
//! blake3 of the body.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Resource, World};
use euc_gameplay::{SaveError, SaveParticipant};
use euc_math::{DVec3, WorldPos};

use super::run::saving::{seal, unseal, Reader, Writer};
use super::{ActiveChallenge, Challenge, ChallengeId, ChallengeRun};
use crate::NarrativeError;

/// The active challenge's key in a save file.
pub const ACTIVE_CHALLENGE_SAVE_KEY: &str = "narrative.active_challenge";
/// The `MCAC` format, and the participant's blob version.
pub const ACTIVE_CHALLENGE_VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"MCAC";

fn bad(message: &str) -> NarrativeError {
    NarrativeError::Invalid(format!("active challenge save: {message}"))
}

impl ActiveChallenge {
    /// The run's bytes, each slot's last position and whether the end was reported, as
    /// [`ACTIVE_CHALLENGE_VERSION`] bytes. The same state gives the same bytes.
    pub fn to_save_bytes(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.blob(&self.run.to_save_bytes());
        for p in &self.positions {
            w.f64(p.0.x);
            w.f64(p.0.y);
            w.f64(p.0.z);
        }
        w.u8(u8::from(self.reported));
        seal(MAGIC, ACTIVE_CHALLENGE_VERSION as u16, &w.0)
    }

    fn run_bytes(bytes: &[u8]) -> Result<(&[u8], Reader<'_>), NarrativeError> {
        let (_, body) = unseal(
            MAGIC,
            ACTIVE_CHALLENGE_VERSION as u16,
            bytes,
            "active challenge save",
        )?;
        let mut r = Reader {
            bytes: body,
            what: "active challenge save",
        };
        let run = r.blob()?;
        Ok((run, r))
    }

    /// The challenge and course hash a save names, read without loading it.
    pub fn saved_course(bytes: &[u8]) -> Result<(ChallengeId, [u8; 32]), NarrativeError> {
        ChallengeRun::saved_course(Self::run_bytes(bytes)?.0)
    }

    /// Reads [`Self::to_save_bytes`] on `challenge`: refuses what
    /// [`ChallengeRun::from_save_bytes`] refuses, and damage around it. Never panics.
    pub fn from_save_bytes(
        challenge: Arc<Challenge>,
        bytes: &[u8],
    ) -> Result<Self, NarrativeError> {
        let (run, mut r) = Self::run_bytes(bytes)?;
        let run = ChallengeRun::from_save_bytes(challenge, run)?;
        let mut active = Self::new(run);
        for p in &mut active.positions {
            *p = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
        }
        active.reported = r.bool()?;
        if !r.bytes.is_empty() {
            return Err(bad("trailing bytes"));
        }
        Ok(active)
    }
}

/// How the last load of the active challenge went, kept as a resource after a load that found
/// one in the save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveChallengeLoaded {
    /// The run carries on.
    Resumed(ChallengeId),
    /// The game no longer has the challenge, so its run was dropped.
    ChallengeGone(ChallengeId),
    /// The challenge's course changed since the save, so its run was dropped.
    CourseChanged(ChallengeId),
}

impl Resource for ActiveChallengeLoaded {}

/// Finds a challenge by its id.
pub type ChallengeResolver = dyn Fn(ChallengeId) -> Option<Arc<Challenge>> + Send + Sync;

/// Saves the [`ActiveChallenge`] resource part way through its run, and loads it on whichever
/// challenge the save names. No active challenge saves as an empty blob, which loads as none.
pub struct ActiveChallengeSaves {
    resolve: Box<ChallengeResolver>,
}

impl ActiveChallengeSaves {
    pub fn new(
        resolve: impl Fn(ChallengeId) -> Option<Arc<Challenge>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            resolve: Box::new(resolve),
        }
    }

    /// Resolves challenges from a fixed set.
    pub fn from_challenges(challenges: impl IntoIterator<Item = Arc<Challenge>>) -> Self {
        let challenges: BTreeMap<ChallengeId, Arc<Challenge>> =
            challenges.into_iter().map(|c| (c.id(), c)).collect();
        Self::new(move |id| challenges.get(&id).cloned())
    }

    fn error(message: impl Into<String>) -> SaveError {
        SaveError::Participant {
            key: ACTIVE_CHALLENGE_SAVE_KEY.into(),
            message: message.into(),
        }
    }
}

impl SaveParticipant for ActiveChallengeSaves {
    fn key(&self) -> String {
        ACTIVE_CHALLENGE_SAVE_KEY.into()
    }

    fn version(&self) -> u32 {
        ACTIVE_CHALLENGE_VERSION
    }

    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError> {
        Ok(world
            .resource::<ActiveChallenge>()
            .map(ActiveChallenge::to_save_bytes)
            .unwrap_or_default())
    }

    /// Replaces the active challenge with the saved one. An empty blob leaves none. A challenge
    /// the game no longer has, or whose course changed, cannot carry on: its run is dropped and
    /// [`ActiveChallengeLoaded`] says why, so one changed course never fails a whole save.
    /// Damaged bytes, or a newer version, fail the load.
    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        if version > ACTIVE_CHALLENGE_VERSION {
            return Err(Self::error(format!(
                "active challenge version {version} is newer than {ACTIVE_CHALLENGE_VERSION}"
            )));
        }
        if data.is_empty() {
            world.remove_resource::<ActiveChallenge>();
            world.remove_resource::<ActiveChallengeLoaded>();
            return Ok(());
        }
        let (id, course) =
            ActiveChallenge::saved_course(data).map_err(|e| Self::error(e.to_string()))?;
        let loaded = match (self.resolve)(id) {
            None => ActiveChallengeLoaded::ChallengeGone(id),
            Some(c) if c.course_hash() != course => ActiveChallengeLoaded::CourseChanged(id),
            Some(c) => {
                let active = ActiveChallenge::from_save_bytes(c, data)
                    .map_err(|e| Self::error(e.to_string()))?;
                world.insert_resource(active);
                world.insert_resource(ActiveChallengeLoaded::Resumed(id));
                return Ok(());
            }
        };
        world.remove_resource::<ActiveChallenge>();
        world.insert_resource(loaded);
        Ok(())
    }
}
