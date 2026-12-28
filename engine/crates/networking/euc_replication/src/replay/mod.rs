//! The replay log (REPL-09): the server records the replicated stream to a `.mreplay` file, and
//! a [`ReplayReader`] plays it into a [`ReplicationClient`] through the same functions that
//! apply a live server's messages.
//!
//! **What a log holds.** The messages a viewer that owns nothing, has no team and sees every
//! entity would be sent, in the live wire format ([`crate::WIRE_VERSION`]): public replicated
//! state (`All` and `SkipOwner` components) and multicast RPCs. It never holds `OwnerOnly` or
//! `TeamOnly` state, owner slots, `Ownership` messages, client inputs, any `ToServer` RPC, a
//! `ToClient` RPC to one connection, connection ids or addresses. The header's `replay_id` is
//! the host's and opaque.
//!
//! **Personal data.** State a game replicates publicly is in the log, as it is on every
//! client's wire, but the file outlives the session. So recording refuses to start while any
//! public component or multicast RPC has a name that reads as personal data
//! ([`PERSONAL_WORDS`]), until the game lists it in [`ReplayDesc::exclude`] (left out of the
//! log) or [`ReplayDesc::public`] (recorded on purpose).
//!
//! **A log is full information.** The recorder ignores relevancy, visibility policies and
//! distance. No part of a server's log, and nothing derived from it, may be sent to a client of
//! a match while that match is running. The replication spec's Replay log section has the rule.
//!
//! The file format is `container`'s; the recorder is `server::record`.

pub(crate) mod container;
pub(crate) mod keyframe;

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_compress::BlockDecoder;
use euc_ecs::World;
use euc_reflect::{FieldInfo, TypeInfo, TypeKind};

use crate::state::ApplyReport;
use crate::wire::Hello;
use crate::{ReplicationClient, ReplicationError, ReplicationRegistry, RpcDirection};
use crate::{ReplicationCondition, WIRE_VERSION};
use container::{ChunkAt, Cursor, Layout};

pub use container::{
    ReplayHeader, ReplayManifest, BLOCK_BYTES, MAX_BLOCK_BYTES, MAX_BUILD_ID_BYTES,
    MAX_CHUNK_TICKS, MAX_POOL_BUFFERS, MAX_REPLAY_MESSAGE_BYTES, MAX_TICK_MESSAGES,
    REPLAY_FORMAT_VERSION, REPLAY_HEADROOM_S, REPLAY_HEADROOM_S_RANGE,
};

/// Seconds between keyframes unless [`ReplayDesc::chunk_ticks`] says otherwise.
pub const KEYFRAME_SECONDS: u32 = 10;

// A recorded message's tag: who applies it, and the channel it would have come on.
pub(crate) const TAG_ALWAYS: u8 = 0;
/// Only a reader starting at this chunk.
pub(crate) const TAG_KEYFRAME: u8 = 1;
/// Only a reader continuing from the tick before.
pub(crate) const TAG_SEQUENTIAL: u8 = 2;
pub(crate) const CH_EVENTS: u8 = 0 << 2;
pub(crate) const CH_SNAPSHOT: u8 = 1 << 2;
pub(crate) const CH_RPC_UNRELIABLE: u8 = 2 << 2;
/// A keyframe source's record (REPL-41): the source id, then its bytes. Version 2 files only,
/// always tagged [`TAG_KEYFRAME`].
pub(crate) const CH_KEYFRAME_EXT: u8 = 3 << 2;

/// Words that read as personal data in a component's or RPC's name. Mirrors `euc_telemetry`'s
/// `PII_NAMES` (a change to one list is a change to the other), with the words a replicated
/// type is more likely to carry: an account, a user, chat.
pub const PERSONAL_WORDS: [&str; 19] = [
    "email", "mail", "ip", "ipv4", "ipv6", "token", "password", "phone", "address", "name",
    "steamid", "ticket", "account", "user", "username", "nickname", "chat", "message", "voice",
];

/// Whether a type name has a word of [`PERSONAL_WORDS`]. Words are split at anything that is
/// not a letter or digit and at each capital after a lower-case letter or digit, so
/// `game::PlayerName` has the words `game`, `player` and `name`.
pub fn reads_as_personal(name: &str) -> bool {
    let mut word = String::new();
    let mut prev_lower = false;
    let mut hit = false;
    let mut end = |word: &mut String| {
        if PERSONAL_WORDS.contains(&word.as_str()) {
            hit = true;
        }
        word.clear();
    };
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            end(&mut word);
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            end(&mut word);
        }
        word.push(c.to_ascii_lowercase());
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    end(&mut word);
    hit
}

/// What the recorder does when its writer thread has fallen behind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WhenBehind {
    /// Stop recording and report it. The tick never waits. For a live server.
    #[default]
    Stop,
    /// Wait for the writer. For a headless run faster than real time, and tests. The tick
    /// thread waits by polling for a free buffer every 100 µs, which allocates nothing.
    Wait,
}

/// Where a recording's bytes go: a file, or anything else that takes them in order.
pub type ReplayOut = Box<dyn std::io::Write + Send>;

/// The world resource a server's host inserts to have [`crate::ReplicationPlugin`] record the
/// session: the description and where the bytes go. The plugin takes both at its first send,
/// and only when `repl.replay.enabled` is on; with the setting on and no `ReplayRequest`, it logs
/// once and records nothing. The host ends the recording with
/// [`crate::ReplicationServer::finish_replay`].
pub struct ReplayRequest(std::sync::Mutex<Option<(ReplayDesc, ReplayOut)>>);

impl ReplayRequest {
    pub fn new(desc: ReplayDesc, out: impl std::io::Write + Send + 'static) -> Self {
        Self(std::sync::Mutex::new(Some((desc, Box::new(out)))))
    }

    /// The description and the output, once.
    pub(crate) fn take(&self) -> Option<(ReplayDesc, ReplayOut)> {
        self.0.lock().ok()?.take()
    }
}

impl std::fmt::Debug for ReplayRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayRequest").finish_non_exhaustive()
    }
}

impl euc_ecs::Resource for ReplayRequest {}

/// A recording to start: [`crate::ReplicationServer::start_replay`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReplayDesc {
    /// Opaque. Generate it; never derive it from an account id, a session id or an address.
    pub replay_id: u128,
    pub map: Option<AssetId>,
    /// At most 64 bytes.
    pub build_id: String,
    /// Ticks between keyframes; `None` is [`KEYFRAME_SECONDS`] at the server's tick rate.
    pub chunk_ticks: Option<u32>,
    /// Names ([`crate::Replicated::NAME`], [`crate::Rpc::NAME`]) of components and multicast RPCs
    /// left out of the log. A name nothing registered has is refused, so a typo cannot record
    /// what the list meant to leave out.
    pub exclude: Vec<String>,
    /// Names whose words read as personal data and which the game records on purpose.
    pub public: Vec<String>,
    pub when_behind: WhenBehind,
    /// How long a stalled sink may hold the writer before a Stop-mode recording stops, in
    /// seconds; `None` is the server's `repl.replay.headroom_s` (REPL-36).
    pub headroom_s: Option<u16>,
}

impl ReplayDesc {
    pub fn new(replay_id: u128) -> Self {
        Self {
            replay_id,
            ..Self::default()
        }
    }
}

/// Per component and per RPC id, whether `desc` leaves it out of the log. `ReplayExclude` for
/// `exclude` entries that name nothing; `ReplayPrivacy` for public components and multicast
/// RPCs in neither list that read as personal data: by the type's name, or by a field's name or
/// type, nested types included (REPL-29), or a multicast RPC whose fields are not described.
/// The refusal names the type alone when its name reads as personal, and `Type.field` (dotted
/// through nested types) for each field that does.
///
/// `sources` are the server's keyframe source names (REPL-41 R9): `exclude` may name one, and
/// one that reads as personal and is in neither list is refused as a component would be.
pub(crate) fn filter(
    registry: &ReplicationRegistry,
    desc: &ReplayDesc,
    sources: &[&str],
) -> Result<(Vec<bool>, Vec<bool>), ReplicationError> {
    let listed = |list: &[String], name: &str| list.iter().any(|n| n == name);
    let unknown: Vec<String> = desc
        .exclude
        .iter()
        .filter(|n| {
            !registry.components().any(|c| c.name == n.as_str())
                && !registry.rpcs().any(|r| r.name == n.as_str())
                && !sources.contains(&n.as_str())
        })
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(ReplicationError::ReplayExclude(unknown));
    }
    let mut personal: Vec<String> = Vec::new();
    let mut skip = Vec::new();
    for c in registry.components() {
        let public = matches!(
            c.desc.condition,
            ReplicationCondition::All | ReplicationCondition::SkipOwner
        );
        let excluded = listed(&desc.exclude, c.name);
        if public && !excluded && !listed(&desc.public, c.name) {
            if reads_as_personal(c.name) {
                personal.push(c.name.to_string());
            }
            personal_fields(c.type_info, c.name, &mut Vec::new(), &mut personal);
        }
        skip.push(excluded);
    }
    let mut skip_rpc = Vec::new();
    for r in registry.rpcs() {
        let i = usize::from(r.id);
        if skip_rpc.len() <= i {
            skip_rpc.resize(i + 1, true);
        }
        let excluded = listed(&desc.exclude, r.name);
        if r.direction == RpcDirection::Multicast && !excluded && !listed(&desc.public, r.name) {
            if reads_as_personal(r.name) {
                personal.push(r.name.to_string());
            }
            match (r.fields, &r.field_types) {
                (Some(words), Some(types)) => {
                    for word in words {
                        if reads_as_personal(word) {
                            personal.push(format!("{}.{word}", r.name));
                        }
                    }
                    for field in types {
                        rpc_field_types(r.name, field, &mut personal);
                    }
                }
                _ => personal.push(format!("{} (fields not described)", r.name)),
            }
        }
        skip_rpc[i] = excluded;
    }
    for name in sources {
        if !listed(&desc.exclude, name) && !listed(&desc.public, name) && reads_as_personal(name) {
            personal.push((*name).to_string());
        }
    }
    if !personal.is_empty() {
        personal.sort();
        personal.dedup();
        return Err(ReplicationError::ReplayPrivacy(personal));
    }
    Ok((skip, skip_rpc))
}

/// Deepest nesting the privacy check reads; a type nested deeper is refused, named at that
/// depth.
const PRIVACY_DEPTH: usize = 16;

/// Types an RPC field may have without being reflected: they hold no name a person could be
/// known by (REPL-29, PR #626 review S1).
const PLAIN_TYPES: &[&str] = &[
    "bool",
    "char",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "NetEntity",
];

/// Reads one multicast RPC field's type the way a component's nested type is read. A reflected
/// type is walked; a type that is neither reflected nor plain, or that is reflected by hand
/// without describing itself, is refused until the RPC is listed, so the check fails closed.
fn rpc_field_types(rpc: &str, field: &crate::RpcFieldType, out: &mut Vec<String>) {
    let at = format!("{rpc}.{}", field.at);
    match field.info {
        Some(info) if info.kind == TypeKind::Primitive => {}
        Some(info) if info.kind == TypeKind::Opaque => {
            out.push(format!("{at} (type {} not described)", field.type_name));
        }
        Some(info) => {
            if reads_as_personal(info.name) {
                out.push(at.clone());
            }
            personal_fields(info, &at, &mut Vec::new(), out);
        }
        None => {
            let last = field
                .type_name
                .rsplit("::")
                .next()
                .unwrap_or(field.type_name);
            if !PLAIN_TYPES.contains(&last) {
                out.push(format!("{at} (type {} not reflected)", field.type_name));
            }
        }
    }
}

/// Pushes `at.field` for each field of `info` (every variant's, for an enum) whose name, or
/// whose type's name, reads as personal, and recurses into each field's reflected type. A
/// variant's name is read as well. `seen` holds the types on the current path, so a recursive
/// type is read once.
fn personal_fields(
    info: &'static TypeInfo,
    at: &str,
    seen: &mut Vec<&'static str>,
    out: &mut Vec<String>,
) {
    if seen.contains(&info.path) {
        return;
    }
    if seen.len() >= PRIVACY_DEPTH {
        out.push(format!("{at} (nested past {PRIVACY_DEPTH})"));
        return;
    }
    seen.push(info.path);
    let shapes: Vec<(Option<&str>, &'static [FieldInfo])> = if info.kind == TypeKind::Enum {
        info.variants
            .iter()
            .map(|v| (Some(v.name), v.fields))
            .collect()
    } else {
        vec![(None, info.fields)]
    };
    for (variant, fields) in shapes {
        let here = match variant {
            Some(v) => {
                let here = format!("{at}::{v}");
                if reads_as_personal(v) {
                    out.push(here.clone());
                }
                here
            }
            None => at.to_string(),
        };
        for field in fields {
            let path = format!("{here}.{}", field.name);
            let nested = field.field_type();
            // The type as written (`Option<UserId>`) and, where reflected, its own name.
            if reads_as_personal(field.name)
                || reads_as_personal(field.type_name)
                || nested.is_some_and(|t| reads_as_personal(t.name))
            {
                out.push(path.clone());
            }
            if let Some(nested) = nested {
                personal_fields(nested, &path, seen, out);
            }
        }
    }
    seen.pop();
}

/// A replay file to open.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ReplaySource {
    Bytes(Arc<[u8]>),
}

/// Plays a replay file into a client world.
///
/// A file is untrusted, like a server: every refusal is an error and nothing panics. The
/// messages go through the client's own checks, and the container's limits are
/// [`MAX_BLOCK_BYTES`], [`MAX_REPLAY_MESSAGE_BYTES`], [`MAX_TICK_MESSAGES`] and
/// [`MAX_CHUNK_TICKS`].
pub struct ReplayReader {
    file: Arc<[u8]>,
    layout: Layout,
    decoder: BlockDecoder,
    cursor: Cursor,
    /// The chunk the cursor is in.
    chunk: Option<usize>,
    /// A tick whose record is open and not applied yet, and whether it starts from its
    /// chunk's keyframe.
    open: Option<(u64, bool)>,
    /// The last tick applied.
    at: Option<u64>,
    started: bool,
    /// The last recorded tick, once it was asked for.
    last: Option<u64>,
    /// What the last seek applied (REPL-41: its keyframe records, handled and not).
    seek_report: ApplyReport,
}

impl std::fmt::Debug for ReplayReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayReader")
            .field("header", &self.layout.header)
            .field("chunks", &self.layout.chunks.len())
            .field("recovered", &self.layout.recovered)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl ReplayReader {
    /// Opens a file for `registry`. Refused before anything is spawned: a file that is not a
    /// replay or whose header is cut (`ReplayFormat`), a container version other than
    /// [`REPLAY_FORMAT_VERSION`] or a wire version other than [`WIRE_VERSION`]
    /// (`ReplayVersion`), and a registry or class table other than the local one
    /// (`ReplaySchema`; migration of old replays is not built).
    ///
    /// A file without its index, or whose index does not match its chunks, still opens: the
    /// complete chunks are found by scanning and [`Self::recovered`] is true.
    pub fn open(
        source: ReplaySource,
        registry: &ReplicationRegistry,
    ) -> Result<Self, ReplicationError> {
        let ReplaySource::Bytes(file) = source;
        let layout = container::layout(&file)?;
        let h = &layout.header;
        if h.wire_version != WIRE_VERSION {
            return Err(ReplicationError::ReplayVersion {
                what: "wire",
                local: u32::from(WIRE_VERSION),
                found: u32::from(h.wire_version),
            });
        }
        if h.registry_schema_hash != registry.schema_hash() {
            return Err(ReplicationError::ReplaySchema {
                what: "registry",
                local: registry.schema_hash(),
                found: h.registry_schema_hash,
            });
        }
        if h.class_table_hash != registry.class_table_hash() {
            return Err(ReplicationError::ReplaySchema {
                what: "class table",
                local: registry.class_table_hash(),
                found: h.class_table_hash,
            });
        }
        let decoder = BlockDecoder::new()
            .map_err(|e| ReplicationError::ReplayIo(format!("no zstd decoder: {e}")))?;
        Ok(Self {
            file,
            layout,
            decoder,
            cursor: Cursor::default(),
            chunk: None,
            open: None,
            at: None,
            started: false,
            last: None,
            seek_report: ApplyReport::default(),
        })
    }

    pub fn header(&self) -> &ReplayHeader {
        &self.layout.header
    }

    /// The file had no usable index (it was cut, as by a crash, or damaged) and holds the
    /// complete chunks before that point.
    pub fn recovered(&self) -> bool {
        self.layout.recovered
    }

    /// Tick records in the file.
    pub fn duration_ticks(&self) -> u64 {
        self.layout.chunks.iter().map(|c| u64::from(c.ticks)).sum()
    }

    /// The tick of each keyframe, in order.
    pub fn keyframes(&self) -> impl Iterator<Item = u64> + '_ {
        self.layout.chunks.iter().map(|c| c.first_tick)
    }

    /// The first recorded tick; `None` for a file with no chunk.
    pub fn first_tick(&self) -> Option<u64> {
        self.layout.chunks.first().map(|c| c.first_tick)
    }

    /// The last recorded tick; `None` for a file with no chunk. The first call reads the last
    /// chunk's ticks, since the file may leave tick numbers out. Where that chunk is damaged it is
    /// the last tick before the damage, or the chunk's first: playing on to there says what is
    /// wrong.
    pub fn last_tick(&mut self) -> Option<u64> {
        if self.last.is_none()
            && let Some(chunk) = self.layout.chunks.last()
        {
            let mut cursor = Cursor::default();
            cursor.open(chunk);
            let mut last = chunk.first_tick;
            while let Ok(Some(tick)) = cursor.next_tick(&self.file, &mut self.decoder) {
                last = tick;
            }
            self.last = Some(last);
        }
        self.last
    }

    /// The last tick applied to the client.
    pub fn tick(&self) -> Option<u64> {
        self.at
    }

    /// Every chunk's decompressed tick records, one after another, for tools and tests: what
    /// the golden hashes. Refuses to pass `limit` bytes.
    pub fn records(&mut self, limit: usize) -> Result<Vec<u8>, ReplicationError> {
        let mut out = Vec::new();
        let mut cursor = Cursor::default();
        for chunk in &self.layout.chunks {
            cursor.open(chunk);
            while let Some(tick) = cursor.next_tick(&self.file, &mut self.decoder)? {
                // A tick's 12-byte header counts against the limit too: empty ticks are cheap in
                // the file and must not grow the output past it.
                if out.len() + 12 > limit {
                    return Err(ReplicationError::ReplayFormat(
                        "more records than the limit given".into(),
                    ));
                }
                let at = out.len();
                out.extend_from_slice(&tick.to_le_bytes());
                out.extend_from_slice(&[0; 4]);
                let mut count = 0u32;
                while let Some((tag, range)) = cursor.next_message(&self.file, &mut self.decoder)? {
                    let bytes = cursor.bytes(range);
                    if out.len() + 5 + bytes.len() > limit {
                        return Err(ReplicationError::ReplayFormat(
                            "more records than the limit given".into(),
                        ));
                    }
                    out.push(tag);
                    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                    out.extend_from_slice(bytes);
                    count += 1;
                }
                out[at + 8..at + 12].copy_from_slice(&count.to_le_bytes());
            }
        }
        Ok(out)
    }

    fn open_chunk(&mut self, index: usize) -> Result<(), ReplicationError> {
        let chunk: ChunkAt = self.layout.chunks[index];
        self.cursor.open(&chunk);
        self.chunk = Some(index);
        let tick = self
            .cursor
            .next_tick(&self.file, &mut self.decoder)?
            .ok_or_else(|| ReplicationError::ReplayFormat("a chunk without ticks".into()))?;
        self.open = Some((tick, true));
        Ok(())
    }

    /// Opens the next tick's record: in this chunk, or the next one's first.
    fn advance(&mut self) -> Result<(), ReplicationError> {
        if self.open.is_some() {
            return Ok(());
        }
        let Some(index) = self.chunk else {
            return Ok(());
        };
        if let Some(tick) = self.cursor.next_tick(&self.file, &mut self.decoder)? {
            self.open = Some((tick, false));
        } else if index + 1 < self.layout.chunks.len() {
            self.open_chunk(index + 1)?;
            // Reached by playing on, not by seeking: the keyframe's own messages are skipped.
            if let Some(open) = &mut self.open {
                open.1 = false;
            }
        }
        Ok(())
    }

    /// Applies the open tick's messages to the client.
    fn apply(
        &mut self,
        client: &mut ReplicationClient,
        world: &mut World,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let Some((tick, from_keyframe)) = self.open.take() else {
            return Ok(());
        };
        while let Some((tag, range)) = self.cursor.next_message(&self.file, &mut self.decoder)? {
            let (who, channel) = (tag & 3, tag & !3);
            let hooked = !self.layout.header.keyframe_sources.is_empty();
            if who == 3
                || !matches!(
                    channel,
                    CH_EVENTS | CH_SNAPSHOT | CH_RPC_UNRELIABLE | CH_KEYFRAME_EXT
                )
                || (channel == CH_KEYFRAME_EXT && (!hooked || who != TAG_KEYFRAME))
            {
                return Err(ReplicationError::ReplayFormat(
                    "a message with an unknown tag".into(),
                ));
            }
            if (who == TAG_KEYFRAME && !from_keyframe) || (who == TAG_SEQUENTIAL && from_keyframe) {
                continue;
            }
            if channel == CH_KEYFRAME_EXT {
                self.keyframe_record(client, world, tick, range, report)?;
                continue;
            }
            client.playback_message(world, channel, self.cursor.bytes(range), report)?;
        }
        client.playback_end_tick(world, report);
        self.at = Some(tick);
        Ok(())
    }

    /// Hands one keyframe source record to its sink, or counts it when the client has none.
    fn keyframe_record(
        &self,
        client: &ReplicationClient,
        world: &mut World,
        tick: u64,
        range: std::ops::Range<usize>,
        report: &mut ApplyReport,
    ) -> Result<(), ReplicationError> {
        let bytes = self.cursor.bytes(range);
        let Some((id, record)) = bytes.split_first_chunk::<8>() else {
            return Err(ReplicationError::ReplayFormat(
                "a keyframe record without its source".into(),
            ));
        };
        let id = u64::from_le_bytes(*id);
        let named = &self.layout.header.keyframe_sources;
        if named.binary_search_by_key(&id, |s| s.0).is_err() {
            return Err(ReplicationError::ReplayFormat(
                "a keyframe record of a source the header does not name".into(),
            ));
        }
        match client.keyframe_sink(id) {
            Some((name, sink)) => {
                sink(world, tick, record).map_err(|why| {
                    ReplicationError::ReplayFormat(format!("keyframe source `{name}`: {why}"))
                })?;
                report.keyframe_records += 1;
            }
            None => match report.keyframe_unhandled.iter_mut().find(|(i, _)| *i == id) {
                Some((_, count)) => *count += 1,
                None => report.keyframe_unhandled.push((id, 1)),
            },
        }
        Ok(())
    }

    /// The keyframe sources the file names that `client` holds no sink for, by name: their
    /// records are skipped on a seek (REPL-41 R2).
    pub fn unhandled_sources<'a>(&'a self, client: &ReplicationClient) -> Vec<&'a str> {
        self.layout
            .header
            .keyframe_sources
            .iter()
            .filter(|(id, _)| client.keyframe_sink(*id).is_none())
            .map(|(_, name)| name.as_str())
            .collect()
    }

    /// Refuses a client sink whose id the file gives another source's name (R6), and at the
    /// first seek warns once for each source with no sink (R2).
    fn check_sinks(&self, client: &ReplicationClient) -> Result<(), ReplicationError> {
        for (id, name) in &self.layout.header.keyframe_sources {
            match client.keyframe_sink(*id) {
                Some((sink, _)) if sink != name => {
                    return Err(ReplicationError::ReplayFormat(format!(
                        "keyframe source id collision: the file's `{name}` and the sink `{sink}`"
                    )))
                }
                Some(_) => {}
                None if !self.started => tracing::warn!(
                    source = %name,
                    "replay: the file holds keyframe state of a source this client has no sink \
                     for; a seek shows that state as it was before the recording"
                ),
                None => {}
            }
        }
        Ok(())
    }

    /// Puts the client at `tick`: resets it (despawning every proxy it holds), plays the
    /// keyframe of the chunk holding `tick`, then every tick up to and including `tick`.
    /// Returns the tick reached, the last recorded tick at or before `tick`. `ReplaySeek` for a
    /// tick before the first recorded one or a file with no chunk. Works backwards as well as
    /// forwards.
    ///
    /// After an error the client holds whatever was applied before it; seek again to reset.
    pub fn seek(
        &mut self,
        client: &mut ReplicationClient,
        world: &mut World,
        tick: u64,
    ) -> Result<u64, ReplicationError> {
        let index = self
            .layout
            .chunks
            .partition_point(|c| c.first_tick <= tick)
            .checked_sub(1)
            .ok_or(ReplicationError::ReplaySeek { tick })?;
        let h = &self.layout.header;
        let hello = Hello {
            version: h.wire_version,
            schema_hash: h.registry_schema_hash,
            class_table_hash: h.class_table_hash,
            tick_rate: h.tick_rate,
            server_tick: self.layout.chunks[index].first_tick,
            ring_ticks: h.ring_ticks,
            // Nothing is predicted in a replay.
            settings: Vec::new(),
        };
        let mut report = ApplyReport::default();
        self.check_sinks(client)?;
        self.open = None;
        self.at = None;
        self.started = true;
        client.playback_start(world, &hello, &mut report)?;
        self.open_chunk(index)?;
        while self.open.is_some_and(|(t, _)| t <= tick) {
            self.apply(client, world, &mut report)?;
            self.advance()?;
            if self.chunk != Some(index) {
                // The next chunk starts after `tick`.
                break;
            }
        }
        self.seek_report = report;
        self.at.ok_or(ReplicationError::ReplaySeek { tick })
    }

    /// What the last [`Self::seek`] applied, its keyframe records among it: those handed to a
    /// sink and, per source id, those skipped for want of one.
    pub fn seek_report(&self) -> &ApplyReport {
        &self.seek_report
    }

    /// Applies the next `ticks` tick records to the client through its normal apply path and
    /// returns how many it applied: fewer at the end of the file. The first call without a
    /// [`Self::seek`] starts at the first recorded tick, resetting the client as `seek` does.
    pub fn step_into(
        &mut self,
        client: &mut ReplicationClient,
        world: &mut World,
        ticks: u32,
    ) -> Result<u32, ReplicationError> {
        let mut applied = 0;
        if ticks == 0 {
            return Ok(0);
        }
        if !self.started {
            let Some(first) = self.first_tick() else {
                return Ok(0);
            };
            self.seek(client, world, first)?;
            applied = 1;
        }
        let mut report = ApplyReport::default();
        while applied < ticks {
            self.advance()?;
            if self.open.is_none() {
                break;
            }
            self.apply(client, world, &mut report)?;
            applied += 1;
        }
        Ok(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_split_into_words() {
        for name in [
            "game::PlayerName",
            "ChatLine",
            "player_name",
            "net.AccountId",
            "UserTag",
            "IpAddress",
            "Nickname",
            "steamid",
        ] {
            assert!(reads_as_personal(name), "{name}");
        }
        for name in [
            "Position",
            "Health",
            "Tournament",
            "Shipment",
            "Renamed",
            "Usher",
            "game::Chatter",
        ] {
            assert!(!reads_as_personal(name), "{name}");
        }
    }
}
