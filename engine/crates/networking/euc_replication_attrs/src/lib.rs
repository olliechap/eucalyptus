//! The `replicated` attribute key table and the `rpc` argument rules. `#[derive(Replicated)]`
//! and `#[rpc]` (in `euc_replication_macros`) call it at compile time, and replication's
//! registry (REPL-02) calls it at run time over `TypeInfo::attrs`, so the two cannot disagree.
//! Other crates read `replicated` keys through `euc_replication`'s registry, not through this
//! crate.
//!
//! The `replicated` keys (values are the reflection spec's canonical text, REFL-04; keys come
//! without the `replicated.` prefix):
//!
//! | Key | Value | Default |
//! |---|---|---|
//! | `stream` | `snapshot` or `event` | `snapshot` |
//! | `condition` | `All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` | `All` |
//! | `priority` | a number from 0.01 to 100 | 1.0 |
//! | `max_hz` | a whole number from 1 to 128 | none |
//! | `profile` | a string holding `[a-z][a-z0-9_]*`, at most 32 bytes | none |
//! | `owner_exact` | none: a bare flag (REPL-25) | off |
//!
//! `channel` is refused and kept free for a later transport-channel override. Custom conditions
//! arrive with REPL-17. The ranges are strict on purpose: widening one later breaks nobody.
//!
//! The `rpc` arguments: exactly one of `to_server`, `to_client` or `multicast`; at most one of
//! `reliable` or `unreliable` (default `reliable`); `max_per_second = 1..=1000`, required for
//! `to_server`. `name` is reserved for REPL-05.
//!
//! Both parsers borrow their input and do not allocate when they succeed. Nothing here panics
//! on any input.

#![forbid(unsafe_code)]

use std::fmt;

/// A `replicated` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplicatedKey {
    Stream,
    Condition,
    Priority,
    MaxHz,
    Profile,
    /// A bare flag: the entity's owner gets the component's exact codec (REPL-25).
    OwnerExact,
}

impl ReplicatedKey {
    pub const ALL: [ReplicatedKey; 6] = [
        Self::Stream,
        Self::Condition,
        Self::Priority,
        Self::MaxHz,
        Self::Profile,
        Self::OwnerExact,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Condition => "condition",
            Self::Priority => "priority",
            Self::MaxHz => "max_hz",
            Self::Profile => "profile",
            Self::OwnerExact => "owner_exact",
        }
    }

    /// How the value is written in source: the derive refuses any other token kind.
    pub fn value_kind(self) -> ValueKind {
        match self {
            Self::Stream | Self::Condition => ValueKind::Word,
            Self::Priority | Self::MaxHz => ValueKind::Number,
            Self::Profile => ValueKind::Str,
            Self::OwnerExact => ValueKind::Flag,
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The token kind a value must be written as. Canonical text cannot tell `"1"` from `1`, so
/// only the derive, which sees tokens, checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// A plain name, such as `snapshot`.
    Word,
    /// A number literal, such as `60` or `1.5`.
    Number,
    /// A string literal, such as `"pawn"`.
    Str,
    /// No value: the key is written alone, such as `owner_exact`.
    Flag,
}

/// The `replicated` key `name` names, or `None`. `channel` is not a key.
pub fn replicated_key(name: &str) -> Option<ReplicatedKey> {
    ReplicatedKey::ALL.into_iter().find(|k| k.name() == name)
}

/// Which stream a replicated component goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Snapshot,
    Event,
}

/// Who receives a replicated component. Custom conditions arrive with REPL-17.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    All,
    OwnerOnly,
    SkipOwner,
    TeamOnly,
}

/// Which way an RPC goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToServer,
    ToClient,
    Multicast,
}

/// A type's parsed `#[replicated(..)]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplicatedSpec<'a> {
    pub stream: Stream,
    pub condition: Condition,
    pub priority: f32,
    pub max_hz: Option<u16>,
    pub profile: Option<&'a str>,
    /// `owner_exact`: the entity's owner gets the exact codec (REPL-25).
    pub owner_exact: bool,
}

impl ReplicatedSpec<'_> {
    /// What a bare `#[replicated]` gives.
    pub const DEFAULT: ReplicatedSpec<'static> = ReplicatedSpec {
        stream: Stream::Snapshot,
        condition: Condition::All,
        priority: 1.0,
        max_hz: None,
        profile: None,
        owner_exact: false,
    };
}

/// A type's parsed `#[rpc(..)]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RpcSpec {
    pub direction: Direction,
    pub reliable: bool,
    /// `None` when absent: no receive limit (allowed for `to_client` and `multicast` only).
    pub max_per_second: Option<u16>,
}

/// Which attribute a key belongs to, for messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attr {
    Replicated,
    Rpc,
}

impl Attr {
    fn name(self) -> &'static str {
        match self {
            Self::Replicated => "replicated",
            Self::Rpc => "rpc",
        }
    }
}

/// What is wrong with a `#[replicated(..)]` or an `#[rpc(..)]`. Each names its key.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttrError {
    UnknownKey {
        attr: Attr,
        key: String,
    },
    /// `channel`, which picks no transport channel: the key is `stream`.
    Channel,
    DuplicateKey {
        attr: Attr,
        key: &'static str,
    },
    /// A key written with no value.
    MissingValue {
        key: &'static str,
    },
    /// A value written as the wrong token kind (the derive only).
    WrongKind {
        key: &'static str,
    },
    /// A value that is not one the key accepts.
    BadValue {
        key: &'static str,
        text: String,
    },
    /// `name`, reserved for REPL-05.
    ReservedName,
    /// An `rpc` flag written with a value.
    FlagWithValue {
        key: &'static str,
    },
    NoDirection,
    /// `key` is a second direction.
    TwoDirections {
        key: &'static str,
    },
    /// `key` is the second of `reliable` and `unreliable`.
    TwoReliabilities {
        key: &'static str,
    },
    /// `to_server` without `max_per_second`.
    MaxPerSecondRequired,
}

const REPLICATED_KEYS: &str =
    "`stream`, `condition`, `priority`, `max_hz`, `profile` and `owner_exact`";
const RPC_ARGS: &str =
    "`to_server`, `to_client`, `multicast`, `reliable`, `unreliable` and `max_per_second`";
const DIRECTIONS: &str = "`to_server`, `to_client` or `multicast`";

/// What `key` accepts, for messages.
fn accepts(key: &str) -> &'static str {
    match key {
        "stream" => "`snapshot` or `event`",
        "condition" => {
            "`All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` (custom conditions arrive with REPL-17)"
        }
        "priority" => "a number from 0.01 to 100, such as `1.5`",
        "max_hz" => "a whole number from 1 to 128, such as `60`",
        "profile" => {
            "a string such as `\"pawn\"`: lowercase letters, digits and `_`, starting with a \
             letter, at most 32 bytes"
        }
        "max_per_second" => "a whole number from 1 to 1000, such as `4`",
        "owner_exact" => "no value; write `owner_exact` alone",
        _ => "nothing",
    }
}

impl AttrError {
    /// The key at fault, or the attribute's name when no one key is.
    pub fn key(&self) -> &str {
        match self {
            Self::UnknownKey { key, .. } => key,
            Self::Channel => "channel",
            Self::DuplicateKey { key, .. }
            | Self::MissingValue { key }
            | Self::WrongKind { key }
            | Self::BadValue { key, .. }
            | Self::FlagWithValue { key }
            | Self::TwoDirections { key }
            | Self::TwoReliabilities { key } => key,
            Self::ReservedName => "name",
            Self::NoDirection => "rpc",
            Self::MaxPerSecondRequired => "to_server",
        }
    }

    /// Whether the key's value (not the key itself) is what is wrong, for error spans.
    pub fn blames_value(&self) -> bool {
        matches!(
            self,
            Self::WrongKind { .. } | Self::BadValue { .. } | Self::FlagWithValue { .. }
        )
    }
}

impl fmt::Display for AttrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKey {
                attr: Attr::Replicated,
                key,
            } => write!(
                f,
                "unknown `replicated` key `{key}`; the keys are {REPLICATED_KEYS}"
            ),
            Self::UnknownKey {
                attr: Attr::Rpc,
                key,
            } => write!(
                f,
                "unknown `rpc` argument `{key}`; the arguments are {RPC_ARGS}"
            ),
            Self::Channel => f.write_str(
                "`channel` is not a `replicated` key; write `stream = snapshot` or \
                 `stream = event`",
            ),
            Self::DuplicateKey { attr, key } => {
                write!(f, "`{}` key `{key}` appears twice", attr.name())
            }
            Self::MissingValue { key } => {
                write!(f, "`{key}` needs a value: {}", accepts(key))
            }
            Self::WrongKind { key } => write!(f, "`{key}` takes {}", accepts(key)),
            Self::BadValue { key, text } => {
                write!(f, "`{key}` takes {}, not `{text}`", accepts(key))?;
                match (*key, text.as_str()) {
                    ("stream", "events") => f.write_str("; write `event`"),
                    ("stream", "snapshots") => f.write_str("; write `snapshot`"),
                    _ => Ok(()),
                }
            }
            Self::ReservedName => f.write_str(
                "`name` is reserved for REPL-05; an RPC's name is its module path and type name",
            ),
            Self::FlagWithValue { key } => {
                write!(f, "`{key}` takes no value; write `{key}` alone")
            }
            Self::NoDirection => write!(f, "`rpc` needs one direction: {DIRECTIONS}"),
            Self::TwoDirections { key } => write!(
                f,
                "`rpc` takes one direction, and `{key}` is a second; keep one of {DIRECTIONS}"
            ),
            Self::TwoReliabilities { key } => write!(
                f,
                "`rpc` takes `reliable` or `unreliable`, not both; `{key}` is the second"
            ),
            Self::MaxPerSecondRequired => f.write_str(
                "a `to_server` RPC needs `max_per_second = n`, the most it accepts per second \
                 from one connection (1 to 1000)",
            ),
        }
    }
}

impl std::error::Error for AttrError {}

/// The error for a value written as the wrong token kind (`profile = pawn`, `priority = "1"`).
/// The derive sees the tokens and calls this; data-defined attrs carry only text, so the
/// runtime parser never needs it.
pub fn token_kind_error(key: &str) -> AttrError {
    if let Some(k) = replicated_key(key) {
        return AttrError::WrongKind { key: k.name() };
    }
    match key {
        "max_per_second" => AttrError::WrongKind {
            key: "max_per_second",
        },
        "channel" => AttrError::Channel,
        other => AttrError::UnknownKey {
            attr: Attr::Replicated,
            key: other.to_string(),
        },
    }
}

fn bad(key: &'static str, text: &str) -> AttrError {
    AttrError::BadValue {
        key,
        text: text.to_string(),
    }
}

/// A whole number in canonical text (base-10 digits only) within `min..=max`.
fn parse_whole(key: &'static str, text: &str, min: u32, max: u32) -> Result<u16, AttrError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad(key, text));
    }
    // Overflow is refused, never wrapped.
    match text.parse::<u32>() {
        Ok(v) if (min..=max).contains(&v) => u16::try_from(v).map_err(|_| bad(key, text)),
        _ => Err(bad(key, text)),
    }
}

/// A number in canonical text as an `f32`, within `0.01..=100`.
fn parse_priority(text: &str) -> Result<f32, AttrError> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let plausible = digits.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    if !plausible {
        return Err(bad("priority", text));
    }
    match text.parse::<f32>() {
        Ok(v) if v.is_finite() && (0.01..=100.0).contains(&v) => Ok(v),
        _ => Err(bad("priority", text)),
    }
}

fn parse_profile(text: &str) -> Result<&str, AttrError> {
    let bytes = text.as_bytes();
    let ok = !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_');
    if ok {
        Ok(text)
    } else {
        Err(bad("profile", text))
    }
}

/// Parses a type's `replicated` keys (without the `replicated.` prefix), each with its value as
/// canonical text or `None` for a bare key. A bare `#[replicated]` is no keys and gives
/// [`ReplicatedSpec::DEFAULT`].
pub fn parse_replicated<'a>(
    keys: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<ReplicatedSpec<'a>, AttrError> {
    let mut spec = ReplicatedSpec::DEFAULT;
    let mut seen = 0u8;
    for (name, value) in keys {
        let Some(key) = replicated_key(name) else {
            return Err(if name == "channel" {
                AttrError::Channel
            } else {
                AttrError::UnknownKey {
                    attr: Attr::Replicated,
                    key: name.to_string(),
                }
            });
        };
        if seen & key.bit() != 0 {
            return Err(AttrError::DuplicateKey {
                attr: Attr::Replicated,
                key: key.name(),
            });
        }
        seen |= key.bit();
        if key == ReplicatedKey::OwnerExact {
            if value.is_some() {
                return Err(AttrError::FlagWithValue { key: key.name() });
            }
            spec.owner_exact = true;
            continue;
        }
        let text = value.ok_or(AttrError::MissingValue { key: key.name() })?;
        match key {
            ReplicatedKey::Stream => {
                spec.stream = match text {
                    "snapshot" => Stream::Snapshot,
                    "event" => Stream::Event,
                    _ => return Err(bad("stream", text)),
                }
            }
            ReplicatedKey::Condition => {
                spec.condition = match text {
                    "All" => Condition::All,
                    "OwnerOnly" => Condition::OwnerOnly,
                    "SkipOwner" => Condition::SkipOwner,
                    "TeamOnly" => Condition::TeamOnly,
                    _ => return Err(bad("condition", text)),
                }
            }
            ReplicatedKey::Priority => spec.priority = parse_priority(text)?,
            ReplicatedKey::MaxHz => spec.max_hz = Some(parse_whole("max_hz", text, 1, 128)?),
            ReplicatedKey::Profile => spec.profile = Some(parse_profile(text)?),
            ReplicatedKey::OwnerExact => {}
        }
    }
    Ok(spec)
}

/// Parses an `#[rpc(..)]`'s arguments, each with its value as canonical text or `None` for a
/// bare flag.
pub fn parse_rpc<'a>(
    args: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<RpcSpec, AttrError> {
    let mut direction: Option<Direction> = None;
    let mut reliable: Option<bool> = None;
    let mut max_per_second: Option<u16> = None;
    for (name, value) in args {
        let (flag, key): (Option<Direction>, &'static str) = match name {
            "to_server" => (Some(Direction::ToServer), "to_server"),
            "to_client" => (Some(Direction::ToClient), "to_client"),
            "multicast" => (Some(Direction::Multicast), "multicast"),
            "reliable" => (None, "reliable"),
            "unreliable" => (None, "unreliable"),
            "max_per_second" => (None, "max_per_second"),
            "name" => return Err(AttrError::ReservedName),
            other => {
                return Err(AttrError::UnknownKey {
                    attr: Attr::Rpc,
                    key: other.to_string(),
                })
            }
        };
        if key == "max_per_second" {
            if max_per_second.is_some() {
                return Err(AttrError::DuplicateKey {
                    attr: Attr::Rpc,
                    key,
                });
            }
            let text = value.ok_or(AttrError::MissingValue { key })?;
            max_per_second = Some(parse_whole(key, text, 1, 1000)?);
            continue;
        }
        if value.is_some() {
            return Err(AttrError::FlagWithValue { key });
        }
        if let Some(d) = flag {
            match direction {
                Some(old) if old == d => {
                    return Err(AttrError::DuplicateKey {
                        attr: Attr::Rpc,
                        key,
                    })
                }
                Some(_) => return Err(AttrError::TwoDirections { key }),
                None => direction = Some(d),
            }
        } else {
            let this = key == "reliable";
            match reliable {
                Some(old) if old == this => {
                    return Err(AttrError::DuplicateKey {
                        attr: Attr::Rpc,
                        key,
                    })
                }
                Some(_) => return Err(AttrError::TwoReliabilities { key }),
                None => reliable = Some(this),
            }
        }
    }
    let direction = direction.ok_or(AttrError::NoDirection)?;
    if direction == Direction::ToServer && max_per_second.is_none() {
        return Err(AttrError::MaxPerSecondRequired);
    }
    Ok(RpcSpec {
        direction,
        reliable: reliable.unwrap_or(true),
        max_per_second,
    })
}

#[cfg(test)]
mod tests;
