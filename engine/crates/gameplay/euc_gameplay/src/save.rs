//! `SaveGame` files: versioned, migrated, checksummed and written atomically.
//!
//! Layout of a `.msav` file, little-endian:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | magic `MSAV` |
//! | 2 | container format, [`SAVE_FORMAT`] |
//! | 4 | payload schema version, [`SAVE_SCHEMA`] when written |
//! | 8 | stored length: the bytes from here to the hash |
//! | 4 | the game's own schema version, [`SaveCodec::game_schema`] when written |
//! | 8 | decoded length of the payload, at most [`MAX_SAVE_PAYLOAD`] |
//! | 4 × n | stored length of each of the n frames |
//! | … | n zstd frames: the payload cut into [`SAVE_CHUNK`]-byte chunks, each compressed alone |
//! | 32 | blake3 hash of every byte before it |
//!
//! The payload (format 3, GAME-61) is a head and then raw bytes:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 8 | length of the head |
//! | … | the head, as JSON: `{ header, global, subsystems: [{ key, version, bytes }], cells: [{ cell, bytes }] }` |
//! | … | each subsystem's bytes, in the head's order; `bytes` is its length |
//! | … | each cell's bytes, in the head's order |
//!
//! The payload is compressed through `euc_compress` in independent 64 KiB chunks, since
//! `euc_compress` refuses a frame whose window is over 128 KiB; every chunk but the last decodes
//! to exactly 64 KiB. The hash is checked before anything is decompressed.
//!
//! Older files still load, and nothing writes them: format 2 (GAME-16) has no game schema and its
//! payload is the whole [`SaveGame`] as JSON, with the bytes as number lists; format 1 is that
//! JSON uncompressed. Files from a newer format or schema are refused.
//!
//! Older schemas are brought forward by the codec's [`Migration`]s, one version at a time, before
//! the payload is parsed: the engine's steps to [`SAVE_SCHEMA`], then the game's own to its
//! [`SaveCodec::game_schema`]. Pawns and the header change through these. A subsystem's bytes and a
//! cell's have versions of their own, which their owners read.
//!
//! A saved entity's identity is its [`EntityGuid`] (GAME-31): a [`Persistent`] entity is saved
//! under its guid and a load finds it with [`World::guid_entity`]. Persistent entities spawned in
//! play take runtime guids from the world's [`GuidMinter`] ([`persist`]); the save owns minter id
//! 0 and writes the minter's state in the same save as the entities, so a loaded game never mints
//! a guid it has already given out.
//!
//! A save also holds tombstones (GAME-43): the authored or derived guids of persistent entities
//! destroyed with [`destroy`] before it was taken. A load despawns the live entities those guids
//! name, and a level or streamed cell loader calls [`apply_tombstones`] after spawning its
//! authored content and before the content activates, so destroyed content does not come back.
//! Runtime guids never go on the list: a load despawns those itself.
//!
//! In a streamed world the cells keep their own changes (GAME-45): a [`CellStore`] the game
//! registers on [`Saves`] gives a save each cell's delta, and takes them back on a load before
//! the cells stream in. A destroyed entity a cell's delta holds then leaves the global list,
//! and a persistent entity a cell owns is saved in its cell, not as a pawn. The store over
//! world partition is `euc_gameplay::save_world`, behind the `world` feature.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Entity, EntityGuid, GuidMinter, GuidMinterState, Resource, World};
use euc_kernel::JobMode;
use euc_physics::{SimJobs, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::save_writer::{Captured, SaveWriter};
use crate::{Carried, CharacterMovement, ItemsSave, RespawnPoint, SavedItems};

pub const SAVE_MAGIC: [u8; 4] = *b"MSAV";
/// Container format this build writes; it reads every format up to it. Format 1 stored the
/// JSON payload as it is; format 2 (GAME-16) stores it as zstd frames over [`SAVE_CHUNK`]-byte
/// chunks; format 3 (GAME-61) keeps the frames, stores subsystem and cell bytes raw after a JSON
/// head, and adds the game's schema.
pub const SAVE_FORMAT: u16 = 3;
/// The payload bytes each frame holds; the last frame holds the rest.
pub const SAVE_CHUNK: usize = 64 * 1024;
/// The largest decoded payload a save may state: a larger claim is refused as corrupt before
/// anything is allocated.
pub const MAX_SAVE_PAYLOAD: u64 = 256 * 1024 * 1024;
/// The zstd level saves are written at.
const SAVE_ZSTD_LEVEL: u8 = 3;
/// Payload schema this build writes. Raise it, and add a [`Migration`] to [`engine_migrations`],
/// when `SaveGame` changes. Schema 2 (GAME-31) keys entities by guid instead of `save_id`;
/// schema 3 (GAME-43) adds tombstones; schema 4 (GAME-45) moves cell content's tombstones and
/// pawns into the cells' deltas; schema 5 (GAME-63) lets a pawn hold items.
pub const SAVE_SCHEMA: u32 = 5;
/// The [`GuidMinter`] id the save owns: persistent entities spawned in play get their runtime
/// guids from it.
pub const SAVE_MINTER_ID: u32 = 0;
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
    #[error("the game's save schema {found} is newer than {supported}")]
    NewerGameSchema { found: u32, supported: u32 },
    #[error("no migration from the game's save schema {0}")]
    MissingGameMigration(u32),
    #[error("migration from the game's schema {from} failed: {message}")]
    GameMigration { from: u32, message: String },
    #[error("save slot name {0:?} is not allowed")]
    InvalidSlot(String),
    #[error("no save in slot {0:?}")]
    NotFound(String),
    #[error("save storage: {0}")]
    Io(String),
    #[error("save participant {key}: {message}")]
    Participant { key: String, message: String },
    /// A [`Persistent`] entity with no [`EntityGuid`] at capture: give it one with [`persist`].
    #[error("persistent entity {0:?} has no EntityGuid")]
    NoGuid(Entity),
    /// The save's guid minter could not mint or resume.
    #[error("save guid minter: {0}")]
    Minter(String),
    /// An [`Inventory`](crate::Inventory) at capture holds an item that no
    /// [`ItemCatalog`](crate::ItemCatalog) names: a save would leave it out.
    #[error("saved items: {0}")]
    Items(String),
    /// The [`CellStore`] could not save or load the cells: the partition is busy, has live
    /// cells on a load, or keeps no deltas.
    #[error("save cells: {0}")]
    Cells(String),
    /// A saved cell's delta was written by a newer build (its layout version is past
    /// `euc_world::CELL_DELTA_VERSION`): the save is from a newer version, not corrupt
    /// (WPART-37).
    #[error("saved cell {cell:#x} is from a newer version: delta version {found}, this build reads up to {supported}")]
    TooNew {
        cell: u64,
        found: u16,
        supported: u16,
    },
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

/// Marks an entity whose state goes into saves. Its identity in a save is its [`EntityGuid`]:
/// an authored or derived guid for level and prefab content, a minted one ([`persist`]) for an
/// entity spawned in play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persistent;

impl Component for Persistent {}

/// One persistent entity's saved state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PawnSave {
    /// The entity's identity, written as its `u64` bits.
    #[serde(with = "guid_bits")]
    pub guid: EntityGuid,
    pub transform: WorldTransform,
    pub movement: Option<CharacterMovement>,
    pub respawn: Option<RespawnPoint>,
    /// The seat a rider is on (ANIM-25). Written only for a rider, so a save without one has
    /// the bytes it had before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riding: Option<RideSave>,
    /// Its [`Inventory`](crate::Inventory) and [`SavedItems`] (GAME-63); `None` when it had
    /// neither, and in a save from before schema 5, whose load leaves the live bag alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<ItemsSave>,
    /// Its [`Carried::items`] (GAME-63). The limits are the game's and are not saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried: Option<BTreeMap<String, u32>>,
}

/// A rider's seat in a save: its mount by guid and the seat's index in its `Mountable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RideSave {
    #[serde(with = "guid_bits")]
    pub mount: EntityGuid,
    pub seat: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GlobalSave {
    /// Sorted by guid.
    pub pawns: Vec<PawnSave>,
    /// The world's [`GuidMinter`] when the save was taken; `None` when the world had none.
    #[serde(default)]
    pub minter: Option<GuidMinterState>,
    /// Authored and derived guids of persistent entities destroyed before the save (GAME-43),
    /// sorted; never a runtime guid.
    #[serde(with = "guid_bits_list")]
    pub tombstones: Vec<EntityGuid>,
}

/// A list of `EntityGuid`s as their bits; 0 and runtime guids are refused.
mod guid_bits_list {
    use euc_ecs::EntityGuid;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(guids: &[EntityGuid], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(guids.iter().map(|g| g.0))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<EntityGuid>, D::Error> {
        let bits = Vec::<u64>::deserialize(d)?;
        bits.into_iter()
            .map(|b| {
                let guid = EntityGuid(b);
                if b == 0 {
                    Err(serde::de::Error::custom("tombstone guid 0 is reserved"))
                } else if guid.is_runtime() {
                    Err(serde::de::Error::custom(format!(
                        "tombstone guid {b:#x} is a runtime guid"
                    )))
                } else {
                    Ok(guid)
                }
            })
            .collect()
    }
}

/// `EntityGuid` as its bits in a save payload; 0 is refused.
mod guid_bits {
    use euc_ecs::EntityGuid;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(guid: &EntityGuid, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(guid.0)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<EntityGuid, D::Error> {
        match u64::deserialize(d)? {
            0 => Err(serde::de::Error::custom("entity guid 0 is reserved")),
            bits => Ok(EntityGuid(bits)),
        }
    }
}

/// Schema 1 to 2 (GAME-31): each `global.pawns[i].save_id` becomes `guid` with the same bits,
/// `EntityGuid(save_id)`. A `save_id` of 0, or one with bit 63 set (only minted runtime guids
/// carry it), is refused as damaged.
pub const MIGRATE_SAVE_IDS_TO_GUIDS: Migration = Migration {
    from: 1,
    apply: migrate_save_ids_to_guids,
};

fn migrate_save_ids_to_guids(value: &mut serde_json::Value) -> Result<(), String> {
    let Some(pawns) = value
        .pointer_mut("/global/pawns")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return Ok(());
    };
    for pawn in pawns {
        let Some(fields) = pawn.as_object_mut() else {
            return Err("damaged: a saved pawn is not an object".into());
        };
        let id = fields
            .remove("save_id")
            .ok_or("damaged: a saved pawn has no save_id")?;
        let id = id.as_u64().ok_or("damaged: a save_id is not a u64")?;
        if id == 0 {
            return Err("damaged: save_id 0".into());
        }
        if id & EntityGuid::RUNTIME_BIT != 0 {
            return Err(format!("damaged: save_id {id:#x} has bit 63 set"));
        }
        fields.insert("guid".into(), id.into());
    }
    Ok(())
}

/// Schema 2 to 3 (GAME-43): `global` gains an empty `tombstones` list.
pub const MIGRATE_ADD_TOMBSTONES: Migration = Migration {
    from: 2,
    apply: migrate_add_tombstones,
};

fn migrate_add_tombstones(value: &mut serde_json::Value) -> Result<(), String> {
    let global = value
        .pointer_mut("/global")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("damaged: the save has no global object")?;
    global.insert("tombstones".into(), serde_json::Value::Array(Vec::new()));
    Ok(())
}

/// Schema 3 to 4 (GAME-45): the payload is unchanged. Schema 4's `global.tombstones` leaves out
/// the destroyed entities a cell's delta holds; a schema 3 list holds them all, and it loads as
/// the tombstones no cell has taken yet, which each cell takes as it streams in. A schema 3
/// save's `cells` were always empty. The bump makes a build that reads only schema 3 refuse a
/// schema 4 file, which it would load with the cells' destroyed entities back.
pub const MIGRATE_CELL_TOMBSTONES: Migration = Migration {
    from: 3,
    apply: migrate_cell_tombstones,
};

fn migrate_cell_tombstones(value: &mut serde_json::Value) -> Result<(), String> {
    value
        .pointer("/global/tombstones")
        .and_then(serde_json::Value::as_array)
        .map(|_| ())
        .ok_or_else(|| "damaged: the save has no global tombstones list".into())
}

/// Schema 4 to 5 (GAME-63): the payload is unchanged; a schema 5 pawn may hold `items` and
/// `carried`. The bump makes a build that reads only schema 4 refuse a schema 5 file, which it
/// would load without the items.
pub const MIGRATE_ADD_ITEMS: Migration = Migration {
    from: 4,
    apply: |_| Ok(()),
};

/// The engine's save migrations, oldest first; [`SaveCodec::default`] has them. A game's own steps
/// do not go on this list: they have a schema number of their own, [`SaveCodec::with_game`].
pub fn engine_migrations() -> Vec<Migration> {
    vec![
        MIGRATE_SAVE_IDS_TO_GUIDS,
        MIGRATE_ADD_TOMBSTONES,
        MIGRATE_CELL_TOMBSTONES,
        MIGRATE_ADD_ITEMS,
    ]
}

/// An opaque, versioned blob from a [`SaveParticipant`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubsystemBlob {
    pub key: String,
    pub version: u32,
    pub data: Vec<u8>,
}

/// Changes to one streamed cell: `cell` is the cell's id as bits, `data` the delta's own
/// versioned bytes (world partition's `CellDelta::encode`). Written by a [`CellStore`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellDelta {
    pub cell: u64,
    pub data: Vec<u8>,
}

/// What a [`CellStore`] gives a save.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedCells {
    /// One per cell with changes, ascending by cell; none empty.
    pub cells: Vec<CellDelta>,
    /// The save's `global.tombstones`, sorted: the world's tombstones and those no cell has
    /// taken yet, less every guid a cell's delta lists as removed.
    pub tombstones: Vec<EntityGuid>,
    /// Guids of the entities live cells own. Their state is in their cell's delta, so they are
    /// not saved as pawns.
    pub owned: BTreeSet<EntityGuid>,
}

/// What finishing a [`ReadCells`] gives: the cells, ascending by cell, and
/// [`SavedCells::tombstones`].
pub type FinishedCells = (Vec<CellDelta>, Vec<EntityGuid>);

/// What a [`CellStore`] read of the cells on the tick, and what is left to do with it.
pub struct ReadCells {
    /// [`SavedCells::owned`]: needed at once, to leave these out of the pawns.
    pub owned: BTreeSet<EntityGuid>,
    /// Compares and encodes. It runs where the save is encoded, which for a save in the
    /// background is a thread of its own, some ticks later. Keep it no longer
    /// than the save: see [`CapturedSave`].
    pub rest: Box<dyn FnOnce() -> Result<FinishedCells, SaveError> + Send>,
}

/// Where a streamed world's cells keep their changes (GAME-45): registered on [`Saves::cells`]
/// by a game that streams its world, as participants are. `euc_gameplay::save_world` (feature
/// `world`) implements it over world partition.
pub trait CellStore: Send + Sync + 'static {
    /// Every cell's delta as of now. `tombstones` is the world's [`Tombstones`].
    fn save_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<SavedCells, SaveError>;
    /// [`Self::save_cells`] in two parts, so that a save costs the tick only the first: read the
    /// world here, and do the rest in [`ReadCells::rest`]. The default does it all here.
    fn read_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<ReadCells, SaveError> {
        let saved = self.save_cells(world, tombstones)?;
        Ok(ReadCells {
            owned: saved.owned,
            rest: Box::new(move || Ok((saved.cells, saved.tombstones))),
        })
    }
    /// Hands a save's cells and its global tombstones back before the cells stream in. Called
    /// before the load changes the world: a refusal leaves the world as it was.
    fn load_cells(
        &self,
        world: &mut World,
        cells: &[CellDelta],
        tombstones: &[EntityGuid],
    ) -> Result<(), SaveError>;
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
///
/// Whatever format the file has, `apply` gets the same JSON: `{ header, global, subsystems, cells }`,
/// each subsystem as `{ key, version, section }` and each cell as `{ cell, section }`. A `section`
/// stands for the entry's bytes, which a migration never sees: they have versions of their own. A
/// migration may drop or reorder entries, and each keeps its bytes as long as its `section` goes
/// with it.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub from: u32,
    pub apply: fn(&mut serde_json::Value) -> Result<(), String>,
}

/// A subsystem's entry in a format-3 head.
#[derive(Serialize)]
struct HeadBlob<'a> {
    key: &'a str,
    version: u32,
    bytes: u64,
}

/// A cell's entry in a format-3 head.
#[derive(Serialize)]
struct HeadCell {
    cell: u64,
    bytes: u64,
}

/// The JSON in front of a format-3 payload's sections.
#[derive(Serialize)]
struct Head<'a> {
    header: &'a SaveHeader,
    global: &'a GlobalSave,
    subsystems: Vec<HeadBlob<'a>>,
    cells: Vec<HeadCell>,
}

/// A save as its migrations leave it: `section` is an index into the file's sections.
#[derive(Deserialize)]
struct SaveView {
    header: SaveHeader,
    global: GlobalSave,
    subsystems: Vec<BlobView>,
    cells: Vec<CellView>,
}

#[derive(Deserialize)]
struct BlobView {
    key: String,
    version: u32,
    section: usize,
}

#[derive(Deserialize)]
struct CellView {
    cell: u64,
    section: usize,
}

fn corrupt(message: impl std::fmt::Display) -> SaveError {
    SaveError::Corrupt(message.to_string())
}

/// The entries that name a section, in the order the sections are stored: `subsystems`, then
/// `cells`. A list that is missing or is no list is left for the parse to refuse.
fn section_entries(value: &mut serde_json::Value) -> impl Iterator<Item = &mut serde_json::Value> {
    let (mut subsystems, mut cells) = (None, None);
    if let Some(fields) = value.as_object_mut() {
        for (name, field) in fields {
            match name.as_str() {
                "subsystems" => subsystems = field.as_array_mut(),
                "cells" => cells = field.as_array_mut(),
                _ => {}
            }
        }
    }
    subsystems
        .into_iter()
        .flatten()
        .chain(cells.into_iter().flatten())
}

/// Takes the number list `data` out of each entry and returns the lists as bytes, in order.
/// `replace` gives the field that stands in for each, from its index and length.
fn take_data_lists(
    value: &mut serde_json::Value,
    replace: impl Fn(usize, usize) -> (&'static str, u64),
) -> Result<Vec<Vec<u8>>, SaveError> {
    let mut sections = Vec::new();
    for (i, entry) in section_entries(value).enumerate() {
        let bad = || corrupt(format!("the data of entry {i} is not a list of bytes"));
        let fields = entry.as_object_mut().ok_or_else(bad)?;
        let data = fields.remove("data");
        let bytes = data
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .ok_or_else(bad)?
            .iter()
            .map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok()))
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(bad)?;
        let (name, number) = replace(i, bytes.len());
        fields.insert(name.into(), number.into());
        sections.push(bytes);
    }
    Ok(sections)
}

/// Splits a format-3 payload into the view migrations get and its sections, which must fill the
/// payload exactly.
fn split_payload(payload: &[u8]) -> Result<(serde_json::Value, Vec<&[u8]>), SaveError> {
    let (len, rest) = payload
        .split_first_chunk::<8>()
        .ok_or_else(|| corrupt("no head length"))?;
    let len = u64::from_le_bytes(*len);
    if len > rest.len() as u64 {
        return Err(corrupt(format!(
            "the head states {len} bytes, the payload has {}",
            rest.len()
        )));
    }
    let (head, mut rest) = rest.split_at(len as usize);
    let mut value: serde_json::Value = serde_json::from_slice(head).map_err(corrupt)?;
    let mut lengths = Vec::new();
    let mut total = 0u64;
    for (i, entry) in section_entries(&mut value).enumerate() {
        let bad = || corrupt(format!("entry {i} states no length"));
        let fields = entry.as_object_mut().ok_or_else(bad)?;
        let bytes = fields
            .remove("bytes")
            .and_then(|b| b.as_u64())
            .ok_or_else(bad)?;
        total = total
            .checked_add(bytes)
            .ok_or_else(|| corrupt("the section lengths overflow"))?;
        fields.insert("section".into(), i.into());
        lengths.push(bytes);
    }
    if total != rest.len() as u64 {
        return Err(corrupt(format!(
            "the sections state {total} bytes, the payload has {}",
            rest.len()
        )));
    }
    let mut sections = Vec::with_capacity(lengths.len());
    for len in lengths {
        // Within `rest`: the lengths add up to it.
        let (section, after) = rest.split_at(len as usize);
        sections.push(section);
        rest = after;
    }
    Ok((value, sections))
}

/// Runs the step from each schema in `from..to`. `missing` and `failed` name the error.
fn migrate(
    value: &mut serde_json::Value,
    schemas: std::ops::Range<u32>,
    migrations: &[Migration],
    missing: fn(u32) -> SaveError,
    failed: fn(u32, String) -> SaveError,
) -> Result<(), SaveError> {
    for from in schemas {
        let migration = migrations
            .iter()
            .find(|m| m.from == from)
            .ok_or_else(|| missing(from))?;
        (migration.apply)(value).map_err(|message| failed(from, message))?;
    }
    Ok(())
}

/// Encodes and decodes `.msav` bytes.
///
/// The engine and the game each have a schema number and migrations of their own. A game whose
/// saved state changes shape calls [`SaveCodec::with_game`] with its number and steps, and leaves
/// the engine's alone:
///
/// ```
/// use euc_gameplay::{Migration, SaveCodec};
///
/// /// The game's schema 0 to 1: the build string got a prefix.
/// const PREFIX: Migration = Migration {
///     from: 0,
///     apply: |save| {
///         let version = save.pointer_mut("/header/game_version").ok_or("no version")?;
///         *version = format!("v{}", version.as_str().ok_or("not text")?).into();
///         Ok(())
///     },
/// };
/// let codec = SaveCodec::default().with_game(1, vec![PREFIX]);
/// assert_eq!(codec.game_schema(), 1);
/// ```
#[derive(Clone, Debug)]
pub struct SaveCodec {
    schema: u32,
    migrations: Vec<Migration>,
    game_schema: u32,
    game_migrations: Vec<Migration>,
}

impl Default for SaveCodec {
    /// [`SAVE_SCHEMA`] with [`engine_migrations`], and game schema 0.
    fn default() -> Self {
        Self::new(SAVE_SCHEMA, engine_migrations())
    }
}

impl SaveCodec {
    /// The engine's schema and steps, with game schema 0. A game starts from
    /// [`SaveCodec::default`] instead.
    pub fn new(schema: u32, migrations: Vec<Migration>) -> Self {
        Self {
            schema,
            migrations,
            game_schema: 0,
            game_migrations: Vec::new(),
        }
    }

    /// The game's own schema and steps. They run after the engine's, so they see the engine's
    /// current shape whatever build wrote the file. A file from before the game had a schema is
    /// at 0.
    pub fn with_game(mut self, schema: u32, migrations: Vec<Migration>) -> Self {
        self.game_schema = schema;
        self.game_migrations = migrations;
        self
    }

    pub fn schema(&self) -> u32 {
        self.schema
    }

    pub fn game_schema(&self) -> u32 {
        self.game_schema
    }

    pub fn encode(&self, game: &SaveGame) -> Result<Vec<u8>, SaveError> {
        let head = Head {
            header: &game.header,
            global: &game.global,
            subsystems: game
                .subsystems
                .iter()
                .map(|b| HeadBlob {
                    key: &b.key,
                    version: b.version,
                    bytes: b.data.len() as u64,
                })
                .collect(),
            cells: game
                .cells
                .iter()
                .map(|c| HeadCell {
                    cell: c.cell,
                    bytes: c.data.len() as u64,
                })
                .collect(),
        };
        let head = serde_json::to_vec(&head).map_err(corrupt)?;
        let sections: Vec<&[u8]> = game
            .subsystems
            .iter()
            .map(|b| &b.data[..])
            .chain(game.cells.iter().map(|c| &c.data[..]))
            .collect();
        self.frame(self.schema, &head, &sections)
    }

    /// Writes a whole save as JSON, with each `data` as a list of numbers, under `schema` in the
    /// current format. Used for files from older builds in tests and tools. A payload that is not
    /// a JSON object is written as the head, as it is.
    pub fn encode_payload(&self, schema: u32, payload: &[u8]) -> Result<Vec<u8>, SaveError> {
        match serde_json::from_slice::<serde_json::Value>(payload) {
            Ok(mut value) if value.is_object() => {
                let sections = take_data_lists(&mut value, |_, len| ("bytes", len as u64))?;
                let sections: Vec<&[u8]> = sections.iter().map(|s| &s[..]).collect();
                let head = serde_json::to_vec(&value).map_err(corrupt)?;
                self.frame(schema, &head, &sections)
            }
            _ => self.frame(schema, payload, &[]),
        }
    }

    /// A whole file in the current format.
    fn frame(&self, schema: u32, head: &[u8], sections: &[&[u8]]) -> Result<Vec<u8>, SaveError> {
        let len = 8 + head.len() + sections.iter().map(|s| s.len()).sum::<usize>();
        if len as u64 > MAX_SAVE_PAYLOAD {
            return Err(corrupt(format!(
                "payload of {len} bytes is over the {MAX_SAVE_PAYLOAD}-byte limit"
            )));
        }
        let mut payload = Vec::with_capacity(len);
        payload.extend_from_slice(&(head.len() as u64).to_le_bytes());
        payload.extend_from_slice(head);
        for section in sections {
            payload.extend_from_slice(section);
        }
        let chunks = payload.len().div_ceil(SAVE_CHUNK);
        let mut frames = Vec::with_capacity(payload.len() / 4 + 64);
        let mut lengths = Vec::with_capacity(chunks);
        for chunk in payload.chunks(SAVE_CHUNK) {
            let start = frames.len();
            euc_compress::compress_zstd(chunk, SAVE_ZSTD_LEVEL, None, &mut frames)
                .map_err(|e| corrupt(format!("compressing the payload: {e}")))?;
            lengths.push((frames.len() - start) as u32);
        }
        let stored = 4 + 8 + 4 * chunks + frames.len();
        let mut out = Vec::with_capacity(HEADER_LEN + stored + HASH_LEN);
        out.extend_from_slice(&SAVE_MAGIC);
        out.extend_from_slice(&SAVE_FORMAT.to_le_bytes());
        out.extend_from_slice(&schema.to_le_bytes());
        out.extend_from_slice(&(stored as u64).to_le_bytes());
        out.extend_from_slice(&self.game_schema.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        for len in lengths {
            out.extend_from_slice(&len.to_le_bytes());
        }
        out.extend_from_slice(&frames);
        let hash = blake3::hash(&out);
        out.extend_from_slice(hash.as_bytes());
        Ok(out)
    }

    /// The payload in the frames of a format 2 or 3 file: `stored` starts at the decoded length.
    /// Called after the hash was checked.
    fn decompress_payload(stored: &[u8]) -> Result<Vec<u8>, SaveError> {
        if stored.len() < 8 {
            return Err(corrupt("no decoded length"));
        }
        let mut word = [0u8; 8];
        word.copy_from_slice(&stored[..8]);
        let decoded = u64::from_le_bytes(word);
        if decoded > MAX_SAVE_PAYLOAD {
            return Err(corrupt(format!(
                "payload claims {decoded} bytes, over the {MAX_SAVE_PAYLOAD}-byte limit"
            )));
        }
        let decoded = decoded as usize;
        let chunks = decoded.div_ceil(SAVE_CHUNK);
        let table_end = 8 + 4 * chunks;
        if stored.len() < table_end {
            return Err(corrupt(format!(
                "the frame table of {chunks} frames is cut short"
            )));
        }
        let mut sum = 0usize;
        for i in 0..chunks {
            let at = 8 + 4 * i;
            let len =
                u32::from_le_bytes([stored[at], stored[at + 1], stored[at + 2], stored[at + 3]])
                    as usize;
            sum = sum.saturating_add(len);
        }
        if sum != stored.len() - table_end {
            return Err(corrupt(format!(
                "frames hold {} bytes, the table states {sum}",
                stored.len() - table_end
            )));
        }
        // Every frame must state the size of its chunk before anything is allocated.
        let mut at = table_end;
        for i in 0..chunks {
            let t = 8 + 4 * i;
            let len = u32::from_le_bytes([stored[t], stored[t + 1], stored[t + 2], stored[t + 3]])
                as usize;
            let want = (decoded - i * SAVE_CHUNK).min(SAVE_CHUNK) as u64;
            let states = euc_compress::zstd_frame_content_size(&stored[at..at + len])
                .map_err(|e| corrupt(format!("frame {i}: {e}")))?;
            if states != want {
                return Err(corrupt(format!(
                    "frame {i}: states {states} bytes, its chunk is {want}"
                )));
            }
            at += len;
        }
        let mut out = vec![0u8; decoded];
        let mut decoder =
            euc_compress::BlockDecoder::new().map_err(|e| corrupt(format!("no decoder: {e}")))?;
        let mut at = table_end;
        for (i, dst) in out.chunks_mut(SAVE_CHUNK).enumerate() {
            let t = 8 + 4 * i;
            let len = u32::from_le_bytes([stored[t], stored[t + 1], stored[t + 2], stored[t + 3]])
                as usize;
            decoder
                .decompress_zstd(&stored[at..at + len], dst, None)
                .map_err(|e| corrupt(format!("frame {i}: {e}")))?;
            at += len;
        }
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
        let stored = &bytes[HEADER_LEN..end];
        let (game_schema, stored) = if format < 3 {
            (0, stored)
        } else {
            let (word, rest) = stored
                .split_first_chunk::<4>()
                .ok_or_else(|| corrupt("no game schema"))?;
            (u32::from_le_bytes(*word), rest)
        };
        if game_schema > self.game_schema {
            return Err(SaveError::NewerGameSchema {
                found: game_schema,
                supported: self.game_schema,
            });
        }
        let game = match format {
            1 => self.read_json(schema, stored),
            2 => self.read_json(schema, &Self::decompress_payload(stored)?),
            _ => {
                let payload = Self::decompress_payload(stored)?;
                let (value, sections) = split_payload(&payload)?;
                self.read_view(schema, game_schema, value, sections, <[u8]>::to_vec)
            }
        }?;
        // A number past `f32::MAX` reads into an `f32` field as infinity, which JSON writes as
        // `null`: the game would load and then write a save that never loads again. Refuse what
        // does not write back (VER-07; seed 20786, case 130047 of `gameplay_save`).
        let written = serde_json::to_value((&game.header, &game.global)).map_err(corrupt)?;
        serde_json::from_value::<(SaveHeader, GlobalSave)>(written)
            .map_err(|e| corrupt(format!("a value this save cannot write back: {e}")))?;
        Ok(game)
    }

    /// Reads a payload of format 1 or 2: the whole save as JSON, from before games had a schema.
    fn read_json(&self, schema: u32, payload: &[u8]) -> Result<SaveGame, SaveError> {
        let mut value = serde_json::from_slice(payload).map_err(corrupt)?;
        let sections = take_data_lists(&mut value, |i, _| ("section", i as u64))?;
        self.read_view(schema, 0, value, sections, |bytes| bytes)
    }

    /// Migrates the view of a file and puts each entry's bytes back.
    fn read_view<S>(
        &self,
        schema: u32,
        game_schema: u32,
        mut value: serde_json::Value,
        sections: Vec<S>,
        bytes: fn(S) -> Vec<u8>,
    ) -> Result<SaveGame, SaveError> {
        migrate(
            &mut value,
            schema..self.schema,
            &self.migrations,
            SaveError::MissingMigration,
            |from, message| SaveError::Migration { from, message },
        )?;
        migrate(
            &mut value,
            game_schema..self.game_schema,
            &self.game_migrations,
            SaveError::MissingGameMigration,
            |from, message| SaveError::GameMigration { from, message },
        )?;
        let view: SaveView = serde_json::from_value(value).map_err(corrupt)?;
        let mut sections: Vec<Option<S>> = sections.into_iter().map(Some).collect();
        let mut take = |i: usize| {
            sections
                .get_mut(i)
                .and_then(Option::take)
                .map(bytes)
                .ok_or_else(|| corrupt(format!("section {i} is used twice or does not exist")))
        };
        Ok(SaveGame {
            header: view.header,
            global: view.global,
            subsystems: view
                .subsystems
                .into_iter()
                .map(|b| {
                    Ok(SubsystemBlob {
                        key: b.key,
                        version: b.version,
                        data: take(b.section)?,
                    })
                })
                .collect::<Result<_, SaveError>>()?,
            cells: view
                .cells
                .into_iter()
                .map(|c| {
                    Ok(CellDelta {
                        cell: c.cell,
                        data: take(c.section)?,
                    })
                })
                .collect::<Result<_, SaveError>>()?,
        })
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
/// and then renamed over the slot.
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

/// Gives `entity` a place in saves: marks it [`Persistent`] and, when it has no [`EntityGuid`],
/// gives it a runtime guid from the world's [`GuidMinter`] (minter [`SAVE_MINTER_ID`], added
/// when the world has none). Returns its guid. Call it for an entity spawned in play; level and
/// prefab content already carries an authored or derived guid.
pub fn persist(world: &mut World, entity: Entity) -> Result<EntityGuid, SaveError> {
    let guid = match world.get::<EntityGuid>(entity) {
        Some(&guid) => guid,
        None => {
            if world.resource::<GuidMinter>().is_none() {
                let minter = GuidMinter::new(SAVE_MINTER_ID)
                    .map_err(|e| SaveError::Minter(e.to_string()))?;
                world.insert_resource(minter);
            }
            let guid = world
                .resource_mut::<GuidMinter>()
                .ok_or_else(|| SaveError::Minter("no GuidMinter".into()))?
                .mint()
                .map_err(|e| SaveError::Minter(e.to_string()))?;
            world
                .assign_guid(entity, guid)
                .map_err(|e| SaveError::Minter(e.to_string()))?;
            guid
        }
    };
    world
        .insert(entity, Persistent)
        .map_err(|e| SaveError::Minter(e.to_string()))?;
    Ok(guid)
}

/// The authored and derived guids of persistent entities destroyed in play (GAME-43): a resource
/// [`destroy`] fills, [`capture_save`] writes and [`restore_save`] replaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tombstones {
    guids: BTreeSet<EntityGuid>,
}

impl Resource for Tombstones {}

impl Tombstones {
    /// Records `guid`; a runtime guid is not recorded. Returns whether it was.
    pub fn insert(&mut self, guid: EntityGuid) -> bool {
        !guid.is_runtime() && self.guids.insert(guid)
    }

    pub fn contains(&self, guid: EntityGuid) -> bool {
        self.guids.contains(&guid)
    }

    /// Sorted.
    pub fn iter(&self) -> impl Iterator<Item = EntityGuid> + '_ {
        self.guids.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.guids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.guids.is_empty()
    }
}

/// Destroys `entity` for good: a [`Persistent`] entity with an authored or derived guid gets a
/// tombstone, so saves remember it is gone, and then it is despawned. An entity with a runtime
/// guid, or no guid, or that is not persistent is only despawned. Returns whether a tombstone
/// was recorded. Unloading a streamed cell is not destroying: despawn those entities directly.
pub fn destroy(world: &mut World, entity: Entity) -> Result<bool, SaveError> {
    let guid = world
        .get::<Persistent>(entity)
        .and(world.get::<EntityGuid>(entity).copied())
        .filter(|g| !g.is_runtime());
    world
        .despawn(entity)
        .map_err(|e| SaveError::Corrupt(e.to_string()))?;
    let Some(guid) = guid else {
        return Ok(false);
    };
    if world.resource::<Tombstones>().is_none() {
        world.insert_resource(Tombstones::default());
    }
    Ok(world
        .resource_mut::<Tombstones>()
        .is_some_and(|t| t.insert(guid)))
}

/// Despawns every live entity whose guid has a tombstone. A level or streamed cell loader calls
/// it after spawning authored content and before the content activates; [`restore_save`] calls
/// it for the live world. Returns how many it despawned.
pub fn apply_tombstones(world: &mut World) -> usize {
    let Some(tombstones) = world.resource::<Tombstones>() else {
        return 0;
    };
    let live: Vec<Entity> = tombstones
        .iter()
        .filter_map(|g| world.guid_entity(g))
        .collect();
    live.into_iter()
        .filter(|&e| world.despawn(e).is_ok())
        .count()
}

/// [`persist`] for every [`Persistent`] entity with no guid yet, in entity order. The saves
/// system runs it before each save, so a marker added without [`persist`] still saves.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn persist_unidentified(world: &mut World) -> Result<(), SaveError> {
    let mut bare: Vec<Entity> = world
        .entities_with::<Persistent>()
        .into_iter()
        .filter(|&e| world.get::<EntityGuid>(e).is_none())
        .collect();
    bare.sort_unstable_by_key(|e| e.to_bits());
    for e in bare {
        persist(world, e)?;
    }
    Ok(())
}

/// Builds a [`SaveGame`] from every [`Persistent`] entity, the world's [`GuidMinter`] state and
/// every participant. A persistent entity with no [`EntityGuid`] is refused with
/// [`SaveError::NoGuid`]; one with no `WorldTransform` is not saved. [`capture_save_with`] with
/// no [`CellStore`]: `cells` is empty.
pub fn capture_save(
    world: &World,
    participants: &[Arc<dyn SaveParticipant>],
    header: SaveHeader,
) -> Result<SaveGame, SaveError> {
    capture_save_with(world, participants, None, header)
}

/// [`capture_save`] with the cells of a streamed world: `cells` fills `SaveGame::cells` and the
/// global tombstones, and the persistent entities it owns are left out of the pawns (their
/// cells' deltas hold them).
pub fn capture_save_with(
    world: &World,
    participants: &[Arc<dyn SaveParticipant>],
    cells: Option<&dyn CellStore>,
    header: SaveHeader,
) -> Result<SaveGame, SaveError> {
    CapturedSave::read(world, participants, cells, header)?.finish()
}

/// A save as the tick took it ([`Saves::capture`]): what is left needs no world, so it can be
/// finished on any thread, at any later time.
///
/// It can hold code of the game's [`CellStore`]. A plugin finishes or drops it before its world
/// goes: keep it in the world or in a thread the world joins, never in a static.
pub struct CapturedSave {
    /// Without its cells and its tombstones where `rest` gives them.
    game: SaveGame,
    /// [`ReadCells::rest`].
    rest: Option<Box<dyn FnOnce() -> Result<FinishedCells, SaveError> + Send>>,
}

impl CapturedSave {
    /// Compares and encodes the cells that the tick read. A cell that does not encode is
    /// [`SaveError::Cells`].
    pub fn finish(self) -> Result<SaveGame, SaveError> {
        let Self { mut game, rest } = self;
        if let Some(rest) = rest {
            (game.cells, game.global.tombstones) = rest()?;
        }
        Ok(game)
    }

    // `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
    #[allow(deprecated)]
    fn read(
        world: &World,
        participants: &[Arc<dyn SaveParticipant>],
        cells: Option<&dyn CellStore>,
        header: SaveHeader,
    ) -> Result<Self, SaveError> {
        static NONE: BTreeSet<EntityGuid> = BTreeSet::new();
        let tombstones = world.resource::<Tombstones>().map_or(&NONE, |t| &t.guids);
        let (owned, rest) = match cells {
            Some(store) => {
                let read = store.read_cells(world, tombstones)?;
                (read.owned, Some(read.rest))
            }
            None => (BTreeSet::new(), None),
        };
        let mut pawns = Vec::new();
        for e in world.entities_with::<Persistent>() {
            let guid = *world.get::<EntityGuid>(e).ok_or(SaveError::NoGuid(e))?;
            if owned.contains(&guid) {
                continue;
            }
            let Some(&transform) = world.get::<WorldTransform>(e) else {
                continue;
            };
            let mut transform = transform;
            let mut movement = world
                .get::<CharacterMovement>(e)
                .map(|m| CharacterMovement {
                    ground_body: None,
                    ..m.clone()
                });
            // A rider on its way on is saved seated; one on its way off, standing where it gets off.
            let riding = match crate::riding::save_view(world, e) {
                crate::riding::SaveView::None => None,
                crate::riding::SaveView::Seated { mount, seat } => Some(RideSave { mount, seat }),
                crate::riding::SaveView::Standing(at) => {
                    if let Some(at) = at {
                        transform.position = at;
                    }
                    if let Some(m) = &mut movement {
                        m.mode = crate::MovementMode::Falling;
                        m.mode_time = 0.0;
                        m.velocity = euc_math::Vec3::ZERO;
                    }
                    None
                }
            };
            pawns.push(PawnSave {
                guid,
                transform,
                movement,
                respawn: world.get::<RespawnPoint>(e).copied(),
                riding,
                items: crate::saved_items::capture(world, e)?,
                carried: world.get::<Carried>(e).map(|c| c.items.clone()),
            });
        }
        pawns.sort_by_key(|p| p.guid);
        let minter = world.resource::<GuidMinter>().map(GuidMinter::state);
        let mut subsystems = Vec::new();
        for participant in participants {
            subsystems.push(SubsystemBlob {
                key: participant.key(),
                version: participant.version(),
                data: participant.save(world)?,
            });
        }
        let tombstones = match rest {
            Some(_) => Vec::new(),
            None => tombstones.iter().copied().collect(),
        };
        let game = SaveGame {
            header,
            global: GlobalSave {
                pawns,
                minter,
                tombstones,
            },
            subsystems,
            cells: Vec::new(),
        };
        Ok(Self { game, rest })
    }
}

/// What [`restore_save`] did to the live world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Live entities found by guid and patched.
    pub patched: usize,
    /// Saved entities with no live entity, spawned with their saved guid.
    pub spawned: usize,
    /// Live persistent entities the save minted ([`SAVE_MINTER_ID`]) that the save does not
    /// hold: spawned after it was taken, so despawned by the load.
    pub despawned: usize,
    /// Live entities with a guid the save's tombstones name, despawned by the load.
    pub tombstoned: usize,
    /// Tombstones the live world held that the save does not: authored entities destroyed after
    /// the save. Loading in place brings one back only as the save holds it (its guid,
    /// [`Persistent`] and saved state), not as the level authored it; reloading the level first
    /// brings back the whole entity. A load that drops any warns once with this count.
    pub dropped_tombstones: usize,
    /// Entities with a [`SavedItems`] after the load: items that wait for a bag or no longer fit
    /// one. A load that leaves items out of a bag warns once.
    pub items_left: usize,
}

/// Whether `guid` is a runtime guid minted by the save's minter, [`SAVE_MINTER_ID`].
fn minted_by_save(guid: EntityGuid) -> bool {
    guid.is_runtime()
        && (guid.0 >> 40) & u64::from(GuidMinter::MAX_MINTER_ID) == u64::from(SAVE_MINTER_ID)
}

/// Applies a save to the live world. The canonical load is to reload the level, then call this:
/// loading in place cannot restore the authored content of an entity destroyed after the save
/// ([`Restored::dropped_tombstones`]). Each saved entity is found with [`World::guid_entity`] and
/// patched; one with no live entity is spawned with its saved guid and [`Persistent`]. A live
/// persistent entity with a guid the save's minter gave out that the save does not hold was
/// spawned after the save, and is despawned; authored and derived guids are left alone. The
/// world's [`GuidMinter`] resumes from the saved state, or from the live one when that is
/// further on, so it never mints a guid either has given out.
///
/// Saved items replace what a live entity's [`Inventory`](crate::Inventory) and [`Carried`] hold;
/// what its bag cannot take stays in [`SavedItems`]. A load sends no
/// [`ItemEquipped`](crate::ItemEquipped): a game sets what its equipment does from the slots after
/// one.
///
/// [`restore_save_with`] with no [`CellStore`]: a save's cells are not applied, and a load that
/// leaves any warns once.
pub fn restore_save(
    world: &mut World,
    game: &SaveGame,
    participants: &[Arc<dyn SaveParticipant>],
) -> Result<Restored, SaveError> {
    restore_save_with(world, game, participants, None)
}

/// [`restore_save`] that first hands the save's cells and global tombstones to `cells`, before
/// anything in the world changes. A streamed world loads into a partition with no live cells (a
/// fresh one beside a fresh world); the store refuses otherwise and the world is left as it was.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn restore_save_with(
    world: &mut World,
    game: &SaveGame,
    participants: &[Arc<dyn SaveParticipant>],
    cells: Option<&dyn CellStore>,
) -> Result<Restored, SaveError> {
    match cells {
        Some(store) => store.load_cells(world, &game.cells, &game.global.tombstones)?,
        None if !game.cells.is_empty() => tracing::warn!(
            target: "euc.gameplay",
            cells = game.cells.len(),
            "the save holds cell deltas and no CellStore is registered: the cells come back as cooked"
        ),
        None => {}
    }
    if let Some(saved) = game.global.minter {
        let state = match world.resource::<GuidMinter>().map(GuidMinter::state) {
            Some(live) if live.minter_id == saved.minter_id && live.next > saved.next => live,
            _ => saved,
        };
        let minter =
            GuidMinter::from_state(state).map_err(|e| SaveError::Corrupt(e.to_string()))?;
        world.insert_resource(minter);
    }
    let mut restored = Restored::default();
    let mut tombstones = Tombstones::default();
    for &guid in &game.global.tombstones {
        tombstones.insert(guid);
    }
    restored.dropped_tombstones = world.resource::<Tombstones>().map_or(0, |live| {
        live.iter().filter(|&g| !tombstones.contains(g)).count()
    });
    if restored.dropped_tombstones > 0 {
        tracing::warn!(
            target: "euc.gameplay",
            dropped = restored.dropped_tombstones,
            "loading in place: entities destroyed after the save come back without their authored content; reload the level, then the save"
        );
    }
    world.insert_resource(tombstones);
    restored.tombstoned = apply_tombstones(world);
    let saved: BTreeSet<EntityGuid> = game.global.pawns.iter().map(|p| p.guid).collect();
    let mut stale: Vec<(EntityGuid, Entity)> = world
        .entities_with::<Persistent>()
        .into_iter()
        .filter_map(|e| Some((*world.get::<EntityGuid>(e)?, e)))
        .filter(|(g, _)| minted_by_save(*g) && !saved.contains(g))
        .collect();
    stale.sort_unstable_by_key(|(g, _)| *g);
    for (_, e) in stale {
        if world.despawn(e).is_ok() {
            restored.despawned += 1;
        }
    }
    for saved in &game.global.pawns {
        let e = match world.guid_entity(saved.guid) {
            Some(e) => {
                restored.patched += 1;
                e
            }
            None => {
                let e = world.spawn();
                world
                    .assign_guid(e, saved.guid)
                    .map_err(|err| SaveError::Corrupt(err.to_string()))?;
                restored.spawned += 1;
                e
            }
        };
        let _ = world.insert(e, Persistent);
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
        if let Some(items) = &saved.items {
            crate::saved_items::restore(world, e, items);
        }
        if let Some(items) = &saved.carried {
            let mut carried = world.get::<Carried>(e).cloned().unwrap_or_default();
            carried.items.clone_from(items);
            let _ = world.insert(e, carried);
        }
    }
    let holders = world.entities_with::<SavedItems>();
    restored.items_left = holders.len();
    let left: BTreeSet<&str> = holders
        .iter()
        .filter_map(|&e| world.get::<SavedItems>(e))
        .flat_map(SavedItems::items)
        .map(|(item, _)| item)
        .collect();
    if !left.is_empty() {
        tracing::warn!(
            target: "euc.gameplay",
            entities = restored.items_left,
            items = ?left.iter().take(5).collect::<Vec<_>>(),
            "saved items are not in a bag: they stay in SavedItems and in the next save"
        );
    }
    // Riders (ANIM-25), once every saved entity is in place: stand-ups first, so a seat a live
    // rider holds is free for the one the save has on it.
    for saved in game.global.pawns.iter().filter(|p| p.riding.is_none()) {
        if let Some(e) = world.guid_entity(saved.guid) {
            crate::riding::restore_standing(world, e);
        }
    }
    for saved in &game.global.pawns {
        if let (Some(ride), Some(e)) = (saved.riding, world.guid_entity(saved.guid)) {
            let mount = world.guid_entity(ride.mount);
            crate::riding::restore_seated(world, e, mount, ride.seat);
        }
    }
    for blob in &game.subsystems {
        if let Some(p) = participants.iter().find(|p| p.key() == blob.key) {
            p.load(world, blob.version, &blob.data)?;
        }
    }
    Ok(restored)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SaveTicket(pub u64);

#[derive(Clone, Debug)]
enum SaveOp {
    Save(SaveKind),
    Load,
}

/// What became of a request.
///
/// A save's outcome comes when its file is written, in the tick that took it or in a later one
/// (GAME-60): which tick depends on the disk. Show it to the player; nothing in the simulation
/// may read it, or two runs of the same inputs would differ.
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
///
/// **What a save costs the tick** is its capture: the state of the world is copied, participants
/// included, and a thread of the service's own encodes, compresses and writes it (GAME-60). Saves
/// are written one at a time in the order asked. What reads or writes a slot waits for the saves
/// asked for it: a requested load, [`Saves::load_now`], [`Saves::save_now`] and
/// [`Saves::read_slot`]. At most four saves wait or run; the tick that brings a fifth waits for
/// the oldest.
///
/// In a world with no [`SimJobs`], or whose pool has no workers (as in a browser) or runs in an
/// ordered mode (as in a replay), a save is written in the tick that takes it.
///
/// **Quitting.** Dropping the world, and the service with it, finishes the saves that wait.
/// `std::process::exit` drops nothing and loses them: call [`Saves::finish`] first.
pub struct Saves {
    /// Shared with the thread that writes saves. A write made here directly is not ordered with
    /// the saves asked for; to read a slot, use [`Saves::read_slot`].
    pub storage: Arc<dyn SaveStorage>,
    pub codec: SaveCodec,
    pub participants: Vec<Arc<dyn SaveParticipant>>,
    /// A streamed world's cells (GAME-45); `None` for a world that does not stream.
    pub cells: Option<Arc<dyn CellStore>>,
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
    pub(crate) writer: SaveWriter,
}

impl Resource for Saves {}

impl Saves {
    pub fn new(storage: impl SaveStorage) -> Self {
        Self {
            storage: Arc::new(storage),
            codec: SaveCodec::default(),
            participants: Vec::new(),
            cells: None,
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
            writer: SaveWriter::default(),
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

    /// Takes the finished requests, those that ended since the last tick among them, so a paused
    /// game can ask too.
    pub fn take_outcomes(&mut self) -> Vec<SaveOutcome> {
        self.collect();
        std::mem::take(&mut self.outcomes)
    }

    fn collect(&mut self) {
        self.outcomes.append(&mut self.writer.collect());
    }

    /// Whether a save of `slot` is asked for, waits or is being written: for a "saving" sign. The
    /// simulation must not read it.
    pub fn is_saving(&self, slot: &str) -> bool {
        self.writer.is_saving(slot)
            || (self.pending.iter())
                .any(|(_, asked, op)| asked == slot && matches!(op, SaveOp::Save(_)))
    }

    /// Waits until every save a tick has taken is written, for a game about to exit the process.
    /// A request that no tick has handled yet is not among them.
    pub fn finish(&mut self) {
        self.writer.wait_all();
        self.collect();
    }

    /// The file in `slot`, once every save asked for it has ended.
    pub fn read_slot(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        self.writer.wait_slot(slot);
        self.storage.read(slot)
    }

    /// The world as a save holds it now: all of a save that needs the world. Nothing is compared,
    /// encoded or written until [`CapturedSave::finish`].
    pub fn capture(world: &World, kind: SaveKind) -> Result<CapturedSave, SaveError> {
        let saves = world.resource::<Saves>().ok_or_else(no_saves)?;
        let header = SaveHeader {
            game_version: saves.game_version.clone(),
            timestamp_unix_secs: saves.timestamp_unix_secs,
            playtime_secs: saves.playtime_secs,
            kind,
        };
        CapturedSave::read(world, &saves.participants, saves.cells.as_deref(), header)
    }

    /// Captures and writes a save now, on this thread, after the saves asked for `slot`.
    pub fn save_now(world: &World, slot: &str, kind: SaveKind) -> Result<(), SaveError> {
        let saves = world.resource::<Saves>().ok_or_else(no_saves)?;
        saves.writer.wait_slot(slot);
        let bytes = saves.codec.encode(&Self::capture(world, kind)?.finish()?)?;
        saves.storage.write(slot, &bytes)
    }

    /// Reads, checks and applies a save now, after the saves asked for `slot`.
    pub fn load_now(world: &mut World, slot: &str) -> Result<(), SaveError> {
        let (game, participants, cells) = {
            let saves = world.resource::<Saves>().ok_or_else(no_saves)?;
            let bytes = saves.read_slot(slot)?;
            (
                saves.codec.decode(&bytes)?,
                saves.participants.clone(),
                saves.cells.clone(),
            )
        };
        restore_save_with(world, &game, &participants, cells.as_deref())?;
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
            saves.collect();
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
            match op {
                SaveOp::Save(kind) => {
                    let game =
                        persist_unidentified(world).and_then(|()| Self::capture(world, kind));
                    let background = in_background(world);
                    let Some(saves) = world.resource_mut::<Saves>() else {
                        return;
                    };
                    let save = Captured {
                        ticket,
                        slot,
                        kind,
                        game,
                        codec: saves.codec.clone(),
                        storage: Arc::clone(&saves.storage),
                    };
                    saves.writer.submit(save, background);
                    saves.collect();
                }
                SaveOp::Load => {
                    let result = Self::load_now(world, &slot);
                    let Some(saves) = world.resource_mut::<Saves>() else {
                        return;
                    };
                    saves.collect();
                    saves.outcomes.push(SaveOutcome {
                        ticket,
                        slot,
                        kind: None,
                        result,
                    });
                }
            }
        }
    }
}

fn no_saves() -> SaveError {
    SaveError::Io("no Saves resource".into())
}

/// Whether the world's saves are written off the tick: with a pool that has workers and runs in
/// its normal mode. An ordered run has the same outcome in the same tick every time.
fn in_background(world: &World) -> bool {
    world
        .resource::<SimJobs>()
        .is_some_and(|jobs| jobs.0.worker_count() > 0 && jobs.0.mode() == JobMode::Normal)
}
