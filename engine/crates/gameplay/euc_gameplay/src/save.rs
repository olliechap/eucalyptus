//! `SaveGame` files: versioned, migrated, checksummed and written atomically.
//!
//! Layout of a `.msav` file, little-endian:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | magic `MSAV` |
//! | 2 | container format, [`SAVE_FORMAT`] |
//! | 4 | payload schema version, [`SAVE_SCHEMA`] when written |
//! | 8 | payload length |
//! | n | payload: the [`SaveGame`] as JSON |
//! | 32 | blake3 hash of every byte before it |
//!
//! Files from a newer format or schema are refused. Older schemas are brought forward by the
//! codec's [`Migration`]s, one version at a time, before the payload is parsed. The spec's zstd
//! sections and reflect-binary payload wait for those dependencies.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Resource, World};
use euc_physics::WorldTransform;
use serde::{Deserialize, Serialize};

use crate::{CharacterMovement, RespawnPoint};

pub const SAVE_MAGIC: [u8; 4] = *b"MSAV";
/// Container format this build reads and writes.
pub const SAVE_FORMAT: u16 = 1;
/// Payload schema this build writes. Raise it, and add a [`Migration`], when `SaveGame` changes.
pub const SAVE_SCHEMA: u32 = 1;
const HEADER_LEN: usize = 18;
const HASH_LEN: usize = 32;

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    #[error("not a save file")]
    BadMagic,
    #[error("save container format {found} is newer than {supported}")]
    NewerFormat { found: u16, supported: u16 },
    #[error("save schema {found} is newer than {supported}")]
    NewerSchema { found: u32, supported: u32 },
    #[error("save file is truncated")]
    Truncated,
    #[error("save file checksum does not match")]
    ChecksumMismatch,
    #[error("save file is corrupt: {0}")]
    Corrupt(String),
    #[error("no migration from save schema {0}")]
    MissingMigration(u32),
    #[error("migration from schema {from} failed: {message}")]
    Migration { from: u32, message: String },
    #[error("save slot name {0:?} is not allowed")]
    InvalidSlot(String),
    #[error("no save in slot {0:?}")]
    NotFound(String),
    #[error("save storage: {0}")]
    Io(String),
    #[error("save participant {key}: {message}")]
    Participant { key: String, message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveKind {
    Manual,
    Auto,
    Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveHeader {
    pub game_version: String,
    /// Wall-clock time the game supplies. The engine does not read the clock.
    pub timestamp_unix_secs: u64,
    pub playtime_secs: f64,
    pub kind: SaveKind,
}

/// Stable id for an entity whose state goes into saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persistent {
    pub save_id: u64,
}

impl Component for Persistent {}

/// One persistent entity's saved state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PawnSave {
    pub save_id: u64,
    pub transform: WorldTransform,
    pub movement: Option<CharacterMovement>,
    pub respawn: Option<RespawnPoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GlobalSave {
    pub pawns: Vec<PawnSave>,
}

/// An opaque, versioned blob from a [`SaveParticipant`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubsystemBlob {
    pub key: String,
    pub version: u32,
    pub data: Vec<u8>,
}

/// Changes to one streamed cell. Empty until world partition records them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellDelta {
    pub cell: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveGame {
    pub header: SaveHeader,
    pub global: GlobalSave,
    pub subsystems: Vec<SubsystemBlob>,
    pub cells: Vec<CellDelta>,
}

/// Another system's part of a save, such as narrative state.
pub trait SaveParticipant: Send + Sync + 'static {
    fn key(&self) -> String;
    fn version(&self) -> u32;
    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError>;
    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError>;
}

/// Rewrites a payload of schema `from` into schema `from + 1`.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub from: u32,
    pub apply: fn(&mut serde_json::Value) -> Result<(), String>,
}

/// Encodes and decodes `.msav` bytes.
#[derive(Clone, Debug)]
pub struct SaveCodec {
    schema: u32,
    migrations: Vec<Migration>,
}

impl Default for SaveCodec {
    fn default() -> Self {
        Self::new(SAVE_SCHEMA, Vec::new())
    }
}

impl SaveCodec {
    pub fn new(schema: u32, migrations: Vec<Migration>) -> Self {
        Self { schema, migrations }
    }

    pub fn schema(&self) -> u32 {
        self.schema
    }

    pub fn encode(&self, game: &SaveGame) -> Result<Vec<u8>, SaveError> {
        let payload = serde_json::to_vec(game).map_err(|e| SaveError::Corrupt(e.to_string()))?;
        self.encode_payload(self.schema, &payload)
    }

    /// Frames a raw payload under `schema`. Used for files from older builds in tests and tools.
    pub fn encode_payload(&self, schema: u32, payload: &[u8]) -> Result<Vec<u8>, SaveError> {
        let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + HASH_LEN);
        out.extend_from_slice(&SAVE_MAGIC);
        out.extend_from_slice(&SAVE_FORMAT.to_le_bytes());
        out.extend_from_slice(&schema.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(payload);
        let hash = blake3::hash(&out);
        out.extend_from_slice(hash.as_bytes());
        Ok(out)
    }

    pub fn decode(&self, bytes: &[u8]) -> Result<SaveGame, SaveError> {
        if bytes.len() < SAVE_MAGIC.len() {
            return Err(SaveError::Truncated);
        }
        if bytes[..4] != SAVE_MAGIC {
            return Err(SaveError::BadMagic);
        }
        if bytes.len() < HEADER_LEN {
            return Err(SaveError::Truncated);
        }
        let format = u16::from_le_bytes([bytes[4], bytes[5]]);
        if format > SAVE_FORMAT {
            return Err(SaveError::NewerFormat {
                found: format,
                supported: SAVE_FORMAT,
            });
        }
        if format == 0 {
            return Err(SaveError::Corrupt("format 0".into()));
        }
        let mut word = [0u8; 4];
        word.copy_from_slice(&bytes[6..10]);
        let schema = u32::from_le_bytes(word);
        let mut len = [0u8; 8];
        len.copy_from_slice(&bytes[10..18]);
        let len = usize::try_from(u64::from_le_bytes(len)).map_err(|_| SaveError::Truncated)?;
        let end = HEADER_LEN.checked_add(len).ok_or(SaveError::Truncated)?;
        let total = end.checked_add(HASH_LEN).ok_or(SaveError::Truncated)?;
        if bytes.len() < total {
            return Err(SaveError::Truncated);
        }
        if bytes.len() > total {
            return Err(SaveError::Corrupt("bytes after the checksum".into()));
        }
        if blake3::hash(&bytes[..end]).as_bytes()[..] != bytes[end..total] {
            return Err(SaveError::ChecksumMismatch);
        }
        if schema > self.schema {
            return Err(SaveError::NewerSchema {
                found: schema,
                supported: self.schema,
            });
        }
        let mut value: serde_json::Value = serde_json::from_slice(&bytes[HEADER_LEN..end])
            .map_err(|e| SaveError::Corrupt(e.to_string()))?;
        for from in schema..self.schema {
            let migration = self
                .migrations
                .iter()
                .find(|m| m.from == from)
                .ok_or(SaveError::MissingMigration(from))?;
            (migration.apply)(&mut value)
                .map_err(|message| SaveError::Migration { from, message })?;
        }
        serde_json::from_value(value).map_err(|e| SaveError::Corrupt(e.to_string()))
    }
}

/// Where save files live.
pub trait SaveStorage: Send + Sync + 'static {
    /// Replaces the slot as a whole: a reader sees the old file or the new one, never a mix.
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError>;
    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError>;
}

fn check_slot(slot: &str) -> Result<(), SaveError> {
    let ok = !slot.is_empty()
        && slot.len() <= 64
        && slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(SaveError::InvalidSlot(slot.to_string()))
    }
}

/// Saves as `<slot>.msav` files in one folder. A write goes to a temporary file that is synced
/// and then renamed over the slot. `euc_platform` has no `write_atomic` yet; when it does,
/// this storage should call it.
#[derive(Clone, Debug)]
pub struct DirSaveStorage {
    root: PathBuf,
}

impl DirSaveStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn path(&self, slot: &str) -> Result<PathBuf, SaveError> {
        check_slot(slot)?;
        Ok(self.root.join(format!("{slot}.msav")))
    }
}

fn io(e: std::io::Error) -> SaveError {
    SaveError::Io(e.to_string())
}

impl SaveStorage for DirSaveStorage {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        let path = self.path(slot)?;
        fs::create_dir_all(&self.root).map_err(io)?;
        let tmp = self.root.join(format!(".{slot}.msav.tmp"));
        let written = (|| {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(io(e));
        }
        // Make the rename durable where the platform allows syncing a folder.
        if let Ok(dir) = fs::File::open(&self.root) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        let path = self.path(slot)?;
        fs::read(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => SaveError::NotFound(slot.to_string()),
            _ => io(e),
        })
    }
}

/// In-memory storage for tests and tools.
#[derive(Default)]
pub struct MemorySaveStorage {
    slots: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemorySaveStorage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SaveStorage for MemorySaveStorage {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        check_slot(slot)?;
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| SaveError::Io("storage lock poisoned".into()))?;
        slots.insert(slot.to_string(), bytes.to_vec());
        Ok(())
    }

    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        check_slot(slot)?;
        let slots = self
            .slots
            .lock()
            .map_err(|_| SaveError::Io("storage lock poisoned".into()))?;
        slots
            .get(slot)
            .cloned()
            .ok_or_else(|| SaveError::NotFound(slot.to_string()))
    }
}

/// Builds a [`SaveGame`] from every [`Persistent`] entity and every participant.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn capture_save(
    world: &World,
    participants: &[Arc<dyn SaveParticipant>],
    header: SaveHeader,
) -> Result<SaveGame, SaveError> {
    let mut pawns: Vec<PawnSave> = world
        .entities_with::<Persistent>()
        .into_iter()
        .filter_map(|e| {
            Some(PawnSave {
                save_id: world.get::<Persistent>(e)?.save_id,
                transform: *world.get::<WorldTransform>(e)?,
                movement: world
                    .get::<CharacterMovement>(e)
                    .map(|m| CharacterMovement {
                        ground_body: None,
                        ..m.clone()
                    }),
                respawn: world.get::<RespawnPoint>(e).copied(),
            })
        })
        .collect();
    pawns.sort_by_key(|p| p.save_id);
    let mut subsystems = Vec::new();
    for participant in participants {
        subsystems.push(SubsystemBlob {
            key: participant.key(),
            version: participant.version(),
            data: participant.save(world)?,
        });
    }
    Ok(SaveGame {
        header,
        global: GlobalSave { pawns },
        subsystems,
        cells: Vec::new(),
    })
}

/// Applies a save to the live world. Entities are matched by [`Persistent::save_id`]; saved
/// ids with no live entity are skipped and counted in the result.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn restore_save(
    world: &mut World,
    game: &SaveGame,
    participants: &[Arc<dyn SaveParticipant>],
) -> Result<usize, SaveError> {
    let mut live = BTreeMap::new();
    for e in world.entities_with::<Persistent>() {
        if let Some(p) = world.get::<Persistent>(e) {
            live.insert(p.save_id, e);
        }
    }
    let mut missing = 0;
    for saved in &game.global.pawns {
        let Some(&e) = live.get(&saved.save_id) else {
            missing += 1;
            continue;
        };
        let _ = world.insert(e, saved.transform);
        if let Some(m) = &saved.movement {
            // A body handle from another physics world means nothing here.
            let m = CharacterMovement {
                ground_body: None,
                ..m.clone()
            };
            let _ = world.insert(e, m);
        }
        if let Some(r) = saved.respawn {
            let _ = world.insert(e, r);
        }
    }
    for blob in &game.subsystems {
        if let Some(p) = participants.iter().find(|p| p.key() == blob.key) {
            p.load(world, blob.version, &blob.data)?;
        }
    }
    Ok(missing)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SaveTicket(pub u64);

#[derive(Clone, Debug)]
enum SaveOp {
    Save(SaveKind),
    Load,
}

/// What became of a request.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveOutcome {
    pub ticket: SaveTicket,
    pub slot: String,
    /// `Some` for a save, `None` for a load.
    pub kind: Option<SaveKind>,
    pub result: Result<(), SaveError>,
}

/// The save service resource. Requests run in the `gameplay.saves` system at the end of the
/// tick; outcomes collect in [`Saves::outcomes`].
pub struct Saves {
    pub storage: Box<dyn SaveStorage>,
    pub codec: SaveCodec,
    pub participants: Vec<Arc<dyn SaveParticipant>>,
    pub game_version: String,
    /// Set by the game; written into headers.
    pub timestamp_unix_secs: u64,
    /// Seconds between autosaves; 0 turns autosave off.
    pub autosave_interval_secs: f32,
    pub autosave_slot: String,
    /// Save to `checkpoint_slot` whenever a checkpoint is reached.
    pub checkpoint_saves: bool,
    pub checkpoint_slot: String,
    pub playtime_secs: f64,
    pub since_autosave: f32,
    pending: Vec<(SaveTicket, String, SaveOp)>,
    outcomes: Vec<SaveOutcome>,
    next_ticket: u64,
}

impl Resource for Saves {}

impl Saves {
    pub fn new(storage: impl SaveStorage) -> Self {
        Self {
            storage: Box::new(storage),
            codec: SaveCodec::default(),
            participants: Vec::new(),
            game_version: String::new(),
            timestamp_unix_secs: 0,
            autosave_interval_secs: 300.0,
            autosave_slot: "autosave".into(),
            checkpoint_saves: true,
            checkpoint_slot: "checkpoint".into(),
            playtime_secs: 0.0,
            since_autosave: 0.0,
            pending: Vec::new(),
            outcomes: Vec::new(),
            next_ticket: 1,
        }
    }

    /// Reads `gameplay.save.autosave_interval_secs`.
    pub fn apply_settings(&mut self, values: &euc_reflect::settings::Resolved) {
        if let Some(v) = values
            .get("gameplay.save.autosave_interval_secs")
            .and_then(euc_reflect::settings::SettingValue::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            self.autosave_interval_secs = v as f32;
        }
    }

    fn ticket(&mut self) -> SaveTicket {
        let t = SaveTicket(self.next_ticket);
        self.next_ticket += 1;
        t
    }

    pub fn request_save(&mut self, slot: &str, kind: SaveKind) -> SaveTicket {
        let t = self.ticket();
        self.pending.push((t, slot.to_string(), SaveOp::Save(kind)));
        t
    }

    pub fn request_load(&mut self, slot: &str) -> SaveTicket {
        let t = self.ticket();
        self.pending.push((t, slot.to_string(), SaveOp::Load));
        t
    }

    /// Finished requests, oldest first. They stay until [`Saves::take_outcomes`].
    pub fn outcomes(&self) -> &[SaveOutcome] {
        &self.outcomes
    }

    pub fn take_outcomes(&mut self) -> Vec<SaveOutcome> {
        std::mem::take(&mut self.outcomes)
    }

    /// Captures and writes a save now.
    pub fn save_now(world: &World, slot: &str, kind: SaveKind) -> Result<(), SaveError> {
        let saves = world
            .resource::<Saves>()
            .ok_or_else(|| SaveError::Io("no Saves resource".into()))?;
        let header = SaveHeader {
            game_version: saves.game_version.clone(),
            timestamp_unix_secs: saves.timestamp_unix_secs,
            playtime_secs: saves.playtime_secs,
            kind,
        };
        let game = capture_save(world, &saves.participants, header)?;
        let bytes = saves.codec.encode(&game)?;
        saves.storage.write(slot, &bytes)
    }

    /// Reads, checks and applies a save now.
    pub fn load_now(world: &mut World, slot: &str) -> Result<(), SaveError> {
        let (game, participants) = {
            let saves = world
                .resource::<Saves>()
                .ok_or_else(|| SaveError::Io("no Saves resource".into()))?;
            let bytes = saves.storage.read(slot)?;
            (saves.codec.decode(&bytes)?, saves.participants.clone())
        };
        restore_save(world, &game, &participants)?;
        if let Some(saves) = world.resource_mut::<Saves>() {
            saves.playtime_secs = game.header.playtime_secs;
        }
        Ok(())
    }

    /// Runs autosave, checkpoint saves and pending requests. Called by the saves system.
    pub(crate) fn run(world: &mut World, dt: f32, checkpoint_reached: bool) {
        let pending = {
            let Some(saves) = world.resource_mut::<Saves>() else {
                return;
            };
            saves.playtime_secs += f64::from(dt);
            saves.since_autosave += dt;
            if saves.autosave_interval_secs > 0.0
                && saves.since_autosave >= saves.autosave_interval_secs
            {
                saves.since_autosave = 0.0;
                let slot = saves.autosave_slot.clone();
                saves.request_save(&slot, SaveKind::Auto);
            }
            if checkpoint_reached && saves.checkpoint_saves {
                let slot = saves.checkpoint_slot.clone();
                saves.request_save(&slot, SaveKind::Checkpoint);
            }
            std::mem::take(&mut saves.pending)
        };
        for (ticket, slot, op) in pending {
            let (kind, result) = match op {
                SaveOp::Save(kind) => (Some(kind), Self::save_now(world, &slot, kind)),
                SaveOp::Load => (None, Self::load_now(world, &slot)),
            };
            if let Some(saves) = world.resource_mut::<Saves>() {
                saves.outcomes.push(SaveOutcome {
                    ticket,
                    slot,
                    kind,
                    result,
                });
            }
        }
    }
}
