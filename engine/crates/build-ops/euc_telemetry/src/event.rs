//! The event registry and typed events.
//!
//! Event names are a registry, not free strings: each event declares its props and their types,
//! its class (which decides the drop policy), its sampling and whether it may carry an account
//! id. A schema lint refuses prop names that look like personal data, and every string value is
//! checked again when an event is built.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::TelemetryError;

/// The longest string a prop may hold, in bytes.
pub const MAX_STR: usize = 64;
/// The most props one event may carry.
pub const MAX_PROPS: usize = 32;

/// The engine's own events, in the registry format. Games add theirs with
/// [`EventRegistry::extend`].
pub const ENGINE_EVENTS: &str = r#"[
    (name: "perf.frame", owner: "telemetry", class: Perf,
     props: [("frame_ms", Float), ("hitch", Bool), ("cell", Int), ("tick_us", Int), ("down_bytes", Int)]),
    (name: "perf.hitch", owner: "telemetry", class: Perf,
     props: [("frame_ms", Float), ("budget_ms", Float), ("cell", Int)]),
    (name: "net.stats", owner: "transport", class: Perf, sample_every: 1,
     props: [("rtt_ms", Float), ("loss_pct", Float), ("down_bytes", Int), ("up_bytes", Int),
             ("jitter_ms", Float), ("resends", Int), ("mtu", Int), ("window_ms", Int)]),
    (name: "session.start", owner: "telemetry", class: Session, account: true,
     props: [("mode", Str)]),
    (name: "session.end", owner: "telemetry", class: Session, account: true,
     props: [("seconds", Float), ("crashed", Bool)]),
    (name: "crash", owner: "telemetry", class: Crash,
     props: [("top_frame", Str), ("frames", Int)]),
    (name: "settings.applied", owner: "player-settings", class: Session,
     props: [("preset", Str), ("width", Int), ("height", Int), ("upscaler", Str),
             ("frame_cap", Str), ("hdr", Bool), ("device_kind", Str)]),
    (name: "net.connect", owner: "transport", class: Session,
     props: [("handshake_ms", Int), ("mtu", Int)]),
    (name: "net.disconnect", owner: "transport", class: Session,
     props: [("reason", Str), ("seconds", Float)],
     values: [("reason", ["timeout", "closed", "removed", "token_expired", "protocol_error",
                          "server_full", "layout_mismatch", "other"])]),
    (name: "net.prediction", owner: "prediction-lag-compensation", class: Perf,
     props: [("rollbacks", Int), ("resimulated", Int), ("resyncs", Int), ("too_old", Int),
             ("interp_starved_pct", Float), ("interp_delay_ms", Float), ("window_ms", Int)]),
    (name: "net.server", owner: "transport", class: Perf,
     props: [("connections", Int), ("bots", Int), ("rtt_p50_ms", Float), ("rtt_p95_ms", Float),
             ("loss_pct", Float), ("up_bytes", Int), ("down_bytes", Int), ("connects", Int),
             ("disconnects", Int), ("timeouts", Int)]),
    (name: "online.session", owner: "online-services", class: Session,
     props: [("action", Str), ("mode_id", Int), ("region", Str), ("players", Int),
             ("wait_ms", Int)],
     values: [("action", ["create", "join", "matched", "leave", "end"])]),
    (name: "online.error", owner: "online-services", class: Session,
     props: [("service", Str), ("call", Str), ("kind", Str), ("status", Str)],
     values: [("service", ["accounts", "parties", "social", "matchmaker", "sessions", "regions"]),
              ("call", ["login", "get_profile", "get_profile_bytes", "put_profile_bytes",
                        "export_account", "delete_account", "create_party", "get_party",
                        "invite_to_party", "list_invites", "accept_invite", "decline_invite",
                        "leave_party", "kick_member", "set_presence", "get_presence", "block",
                        "unblock", "list_blocked", "queue", "accept", "create_private_session",
                        "join_session", "get_session", "end_session", "list_regions"]),
              ("kind", ["status", "timeout", "transport", "bad_reply", "not_logged_in",
                        "cancelled"]),
              ("status", ["none", "cancelled", "unknown", "invalid_argument",
                          "deadline_exceeded", "not_found", "already_exists",
                          "permission_denied", "resource_exhausted", "failed_precondition",
                          "aborted", "out_of_range", "unimplemented", "internal", "unavailable",
                          "data_loss", "unauthenticated"])]),
]"#;

/// Where a game's content keeps its events: a RON list of [`EventSchema`], cooked as data with
/// the rest of the game's RON. [`EventRegistry::from_cooked`] reads it.
pub const EVENTS_ASSET: &str = "telemetry/events.ron";

/// What kind of event this is. It decides what may be dropped when the ring is full and what
/// a consent level allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventClass {
    /// Frame time, hitches, network counters. Dropped first when the ring overflows.
    Perf,
    /// Session start and end, applied settings.
    Session,
    /// Events the game emits explicitly.
    Gameplay,
    /// Crash summaries. Never dropped.
    Crash,
    /// Economy counts (not the ledger). Never dropped.
    Economy,
}

impl EventClass {
    /// Every class.
    pub const ALL: [EventClass; 5] = [
        EventClass::Perf,
        EventClass::Session,
        EventClass::Gameplay,
        EventClass::Crash,
        EventClass::Economy,
    ];

    /// True for classes the ring may drop on overflow.
    pub fn droppable(self) -> bool {
        matches!(
            self,
            EventClass::Perf | EventClass::Gameplay | EventClass::Session
        )
    }
}

/// The type of a prop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    Bool,
    Int,
    Float,
    /// A short string, at most [`MAX_STR`] bytes, linted for personal data.
    Str,
}

/// One prop value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Prop {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Prop {
    fn kind(&self) -> PropKind {
        match self {
            Prop::Bool(_) => PropKind::Bool,
            Prop::Int(_) => PropKind::Int,
            Prop::Float(_) => PropKind::Float,
            Prop::Str(_) => PropKind::Str,
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            Prop::Bool(b) => serde_json::Value::Bool(*b),
            Prop::Int(i) => serde_json::Value::from(*i),
            Prop::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
            Prop::Str(s) => serde_json::Value::String(s.clone()),
        }
    }

    fn from_json(value: &serde_json::Value, kind: PropKind) -> Option<Prop> {
        match kind {
            PropKind::Bool => value.as_bool().map(Prop::Bool),
            PropKind::Int => value.as_i64().map(Prop::Int),
            PropKind::Float => value.as_f64().map(Prop::Float),
            PropKind::Str => value.as_str().map(|s| Prop::Str(s.to_string())),
        }
    }
}

/// One event's declaration in the registry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSchema {
    pub name: String,
    /// The module that owns the event.
    pub owner: String,
    pub class: EventClass,
    /// Props in the order an event carries them.
    pub props: Vec<(String, PropKind)>,
    /// Keep one event in this many (1 keeps every one).
    #[serde(default = "one")]
    pub sample_every: u32,
    /// Whether the event may carry an account id.
    #[serde(default)]
    pub account: bool,
    /// The only values a `Str` prop may hold, by prop name: a closed vocabulary. An event built
    /// or received with any other value is refused, so the prop cannot carry free text. A prop
    /// not listed takes any string the value lint allows.
    #[serde(default)]
    pub values: Vec<(String, Vec<String>)>,
}

impl EventSchema {
    /// The closed vocabulary of `prop`, when it has one.
    pub fn allowed(&self, prop: &str) -> Option<&[String]> {
        self.values
            .iter()
            .find(|(name, _)| name == prop)
            .map(|(_, values)| values.as_slice())
    }
}

fn one() -> u32 {
    1
}

/// An event's index in its registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(pub u16);

/// A session id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionId(pub u64);

impl SessionId {
    /// This process run's telemetry session (TELE-17): the same for every call in the run and
    /// different from another run's. A dedicated server's `TelemetryClient` takes it. It comes
    /// from the clock and the process id only, so it is never an online session id (anti-cheat's
    /// match id) or anything else the services hand a server.
    pub fn for_this_run() -> SessionId {
        static RUN: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let id = *RUN.get_or_init(|| {
            // A run's id only has to differ from other runs', never to repeat: the wall clock
            // is read once, here, and never reaches an event's time.
            #[allow(clippy::disallowed_methods)]
            let nanos = web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            #[cfg(not(target_arch = "wasm32"))]
            let salt = u64::from(std::process::id());
            #[cfg(target_arch = "wasm32")]
            let salt: u64 = 0;
            // splitmix64's finaliser, so runs close in time get unrelated ids.
            let mut z = nanos ^ salt.rotate_left(32);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        });
        SessionId(id)
    }
}

/// Telemetry's pseudonym for an account (TELE-13): the random per-account id the account service
/// issues at login (`LoginResponse::telemetry_id`, `euc_online::OnlineClient::telemetry_id`) and
/// destroys with the account, so a deleted account's events cannot be joined to its ledger or its
/// anti-cheat cases. Set it only from that id, never from an online-services account id. It lives
/// as long as the account, so rollout and experiment buckets stay stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TelemetryAccount(pub u64);

/// The old name of [`TelemetryAccount`].
#[deprecated(
    note = "renamed TelemetryAccount (TELE-13); set it only from the account service's telemetry id"
)]
pub type AccountId = TelemetryAccount;

/// The release that produced an event or a crash: packaging's 128-bit release id (the
/// installed manifest's `build_id`, PKG-14), shown as 32 lowercase hex digits. `0` is a
/// development run with no installed manifest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BuildId(pub u128);

/// The environment variable a dedicated server's image sets to its release id, 32 hex digits
/// (TELE-26): a server image has no installed manifest to read it from, so the packer writes the
/// image's `build_id` into the image config's `Env` and the server host reads it. Unset, the
/// server is a development build and reports release 0 (`dev`), as a client with no installed
/// manifest does.
pub const RELEASE_ENV: &str = "EUC_RELEASE";

impl BuildId {
    /// The release id in [`RELEASE_ENV`]'s value: `Ok(BuildId(0))` when unset (a development
    /// build), an error naming the value when it is not 32 hex digits.
    pub fn from_release_env(value: Option<&str>) -> Result<BuildId, String> {
        let Some(value) = value else {
            return Ok(BuildId(0));
        };
        if value.len() != 32 {
            return Err(format!(
                "{RELEASE_ENV}={value:?} is not a release id (32 hex digits)"
            ));
        }
        BuildId::parse(value)
            .ok_or_else(|| format!("{RELEASE_ENV}={value:?} is not a release id (32 hex digits)"))
    }

    /// Reads 1 to 32 hex digits. Ingest accepts both widths while builds that sent the old
    /// 64-bit id (16 digits) are still live: such an id reads as the same number.
    pub fn parse(text: &str) -> Option<BuildId> {
        let t = text.trim();
        if t.is_empty() || t.len() > 32 {
            return None;
        }
        u128::from_str_radix(t, 16).ok().map(BuildId)
    }
}

impl std::fmt::Display for BuildId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// One record. Its props follow its schema's order and types; build it with
/// [`EventRegistry::event`] so it is checked.
#[derive(Clone, Debug, PartialEq)]
pub struct TelemetryEvent {
    pub name: EventId,
    pub time_s: f64,
    pub session: SessionId,
    pub account: Option<TelemetryAccount>,
    pub build_id: BuildId,
    pub props: Vec<Prop>,
}

/// The events a build knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventRegistry {
    events: Vec<EventSchema>,
    by_name: BTreeMap<String, EventId>,
}

/// Prop name fragments that read as personal data. A registry that declares one does not load.
/// `euc_replication`'s `PERSONAL_WORDS` (what a replay may record) starts with this list: a
/// change to one list is a change to the other.
const PII_NAMES: [&str; 12] = [
    "email", "mail", "ip", "ipv4", "ipv6", "token", "password", "phone", "address", "name",
    "steamid", "ticket",
];

impl EventRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The engine's events ([`ENGINE_EVENTS`]).
    pub fn engine() -> Result<Self, TelemetryError> {
        let mut r = Self::new();
        r.extend(ENGINE_EVENTS)?;
        Ok(r)
    }

    /// The engine's events, then a game's from its cooked [`EVENTS_ASSET`], so a game adds
    /// events without code. The file may also list engine events (a cook that writes the whole
    /// registry); each must equal the engine's declaration exactly, so a game can neither
    /// change an engine event's props nor its ids.
    pub fn from_cooked(ron_text: &str) -> Result<Self, TelemetryError> {
        let mut r = Self::engine()?;
        let list: Vec<EventSchema> =
            ron::from_str(ron_text).map_err(|e| TelemetryError::Registry(e.to_string()))?;
        let mut added = Vec::new();
        for schema in list {
            match r.id(&schema.name).and_then(|id| r.schema(id)) {
                Some(engine) if *engine == schema => {}
                Some(_) => {
                    return Err(TelemetryError::Registry(format!(
                        "{} is an engine event and differs from the engine's declaration",
                        schema.name
                    )))
                }
                None => added.push(schema),
            }
        }
        let text = ron::to_string(&added).map_err(|e| TelemetryError::Registry(e.to_string()))?;
        r.extend(&text)?;
        Ok(r)
    }

    /// Adds the events in `ron` (a list of [`EventSchema`]). Fails on a duplicate name, too many
    /// props, a zero sampling rate or a prop name the schema lint refuses; nothing is added then.
    pub fn extend(&mut self, ron_text: &str) -> Result<(), TelemetryError> {
        let list: Vec<EventSchema> =
            ron::from_str(ron_text).map_err(|e| TelemetryError::Registry(e.to_string()))?;
        let mut names = self.by_name.clone();
        let start = self.events.len();
        for (i, schema) in list.iter().enumerate() {
            lint_schema(schema)?;
            let id = u16::try_from(start + i)
                .map_err(|_| TelemetryError::Registry("too many events".into()))?;
            if names.insert(schema.name.clone(), EventId(id)).is_some() {
                return Err(TelemetryError::Registry(format!(
                    "{} is registered twice",
                    schema.name
                )));
            }
        }
        self.events.extend(list);
        self.by_name = names;
        Ok(())
    }

    /// The id of a registered name.
    pub fn id(&self, name: &str) -> Option<EventId> {
        self.by_name.get(name).copied()
    }

    /// The schema of an id.
    pub fn schema(&self, id: EventId) -> Option<&EventSchema> {
        self.events.get(usize::from(id.0))
    }

    /// Every schema, in id order.
    pub fn schemas(&self) -> &[EventSchema] {
        &self.events
    }

    /// Builds a checked event: the name must be registered and `props` must name each of its
    /// props once, with the declared type. String values are linted. An account id is kept only
    /// when the event may carry one.
    pub fn event(
        &self,
        name: &str,
        time_s: f64,
        session: SessionId,
        account: Option<TelemetryAccount>,
        build_id: BuildId,
        props: &[(&str, Prop)],
    ) -> Result<TelemetryEvent, TelemetryError> {
        let id = self
            .id(name)
            .ok_or_else(|| TelemetryError::UnknownEvent(name.to_string()))?;
        let schema = &self.events[usize::from(id.0)];
        if props.len() != schema.props.len() {
            return Err(TelemetryError::BadProps {
                event: name.to_string(),
                message: format!("expected {} props, got {}", schema.props.len(), props.len()),
            });
        }
        let mut ordered = Vec::with_capacity(schema.props.len());
        for (prop, kind) in &schema.props {
            let value = props
                .iter()
                .find(|(n, _)| n == prop)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| TelemetryError::BadProps {
                    event: name.to_string(),
                    message: format!("missing {prop}"),
                })?;
            check_value(schema, prop, *kind, &value)?;
            ordered.push(value);
        }
        Ok(TelemetryEvent {
            name: id,
            time_s,
            session,
            account: account.filter(|_| schema.account),
            build_id,
            props: ordered,
        })
    }

    /// An event as the JSON object a batch carries.
    pub fn to_json(&self, event: &TelemetryEvent) -> Option<serde_json::Value> {
        let schema = self.schema(event.name)?;
        let props: serde_json::Map<String, serde_json::Value> = schema
            .props
            .iter()
            .zip(&event.props)
            .map(|((n, _), v)| (n.clone(), v.to_json()))
            .collect();
        let mut obj = serde_json::Map::new();
        obj.insert("name".into(), schema.name.clone().into());
        obj.insert("time_s".into(), serde_json::json!(event.time_s));
        obj.insert("session".into(), event.session.0.into());
        if let Some(a) = event.account {
            obj.insert("account".into(), a.0.into());
        }
        obj.insert("build".into(), event.build_id.to_string().into());
        obj.insert("props".into(), props.into());
        Some(serde_json::Value::Object(obj))
    }

    /// Reads one event from a batch's JSON object, checking it as [`EventRegistry::event`] does.
    /// This is what ingest runs on every event it receives.
    pub fn from_json(&self, value: &serde_json::Value) -> Result<TelemetryEvent, TelemetryError> {
        let bad = |m: &str| TelemetryError::Batch(m.to_string());
        let name = value
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| bad("an event has no name"))?;
        let id = self
            .id(name)
            .ok_or_else(|| TelemetryError::UnknownEvent(name.to_string()))?;
        let schema = &self.events[usize::from(id.0)];
        let props = value
            .get("props")
            .and_then(|v| v.as_object())
            .ok_or_else(|| bad("an event has no props"))?;
        if props.len() != schema.props.len() {
            return Err(TelemetryError::BadProps {
                event: name.to_string(),
                message: "unexpected props".into(),
            });
        }
        let mut ordered = Vec::with_capacity(schema.props.len());
        for (prop, kind) in &schema.props {
            let v = props
                .get(prop)
                .and_then(|v| Prop::from_json(v, *kind))
                .ok_or_else(|| TelemetryError::BadProps {
                    event: name.to_string(),
                    message: format!("{prop} is missing or of the wrong type"),
                })?;
            check_value(schema, prop, *kind, &v)?;
            ordered.push(v);
        }
        Ok(TelemetryEvent {
            name: id,
            time_s: value.get("time_s").and_then(|v| v.as_f64()).unwrap_or(0.0),
            session: SessionId(value.get("session").and_then(|v| v.as_u64()).unwrap_or(0)),
            account: value
                .get("account")
                .and_then(|v| v.as_u64())
                .map(TelemetryAccount)
                .filter(|_| schema.account),
            build_id: value
                .get("build")
                .and_then(|v| v.as_str())
                .and_then(BuildId::parse)
                .unwrap_or_default(),
            props: ordered,
        })
    }
}

fn lint_schema(schema: &EventSchema) -> Result<(), TelemetryError> {
    let refuse = |m: String| Err(TelemetryError::Registry(format!("{}: {m}", schema.name)));
    if schema.name.is_empty()
        || !schema
            .name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
    {
        return refuse("names are lower-case words joined by dots".into());
    }
    if schema.props.len() > MAX_PROPS {
        return refuse(format!("more than {MAX_PROPS} props"));
    }
    if schema.sample_every == 0 {
        return refuse("sample_every must be at least 1".into());
    }
    for (prop, _) in &schema.props {
        if looks_personal_name(prop) {
            return refuse(format!("prop `{prop}` looks like personal data"));
        }
    }
    for (i, (prop, values)) in schema.values.iter().enumerate() {
        let is_str = schema
            .props
            .iter()
            .any(|(name, kind)| name == prop && *kind == PropKind::Str);
        if !is_str {
            return refuse(format!(
                "values are listed for `{prop}`, which is not a Str prop"
            ));
        }
        if schema.values[..i].iter().any(|(name, _)| name == prop) {
            return refuse(format!("values are listed twice for `{prop}`"));
        }
        if values.is_empty() {
            return refuse(format!("`{prop}` lists no values"));
        }
        for value in values {
            let word = !value.is_empty()
                && value.len() <= MAX_STR
                && value
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !word || looks_personal_value(value) {
                return refuse(format!(
                    "`{prop}` lists `{value}`, which is not a lower-case word"
                ));
            }
        }
    }
    Ok(())
}

/// True when a prop name contains a word the schema lint refuses (email, ip, token, ...).
pub fn looks_personal_name(prop: &str) -> bool {
    let lower = prop.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| PII_NAMES.contains(&word))
}

/// True when a string value looks like an email address, a raw IP address (alone, with a port,
/// in brackets, with a zone, or IPv4 mapped into IPv6) or a platform token.
pub fn looks_personal_value(value: &str) -> bool {
    let v = value.trim();
    let email = v.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty() && host.contains('.') && !host.starts_with('.')
    });
    // A long run of token characters with digits in it: a key, a ticket, a session token.
    let token = v.len() >= 24
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '='))
        && v.chars().any(|c| c.is_ascii_digit());
    email || looks_like_address(v) || token
}

fn is_port(text: &str) -> bool {
    !text.is_empty() && text.len() <= 5 && text.chars().all(|c| c.is_ascii_digit())
}

fn is_ipv4(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

/// An IPv6 address without brackets: at least two colons, hex groups, an optional IPv4 tail
/// (`::ffff:10.0.0.1`) and an optional `%zone`.
fn is_ipv6(text: &str) -> bool {
    let text = text
        .split_once('%')
        .map_or(text, |(address, _zone)| address);
    if text.matches(':').count() < 2 {
        return false;
    }
    let (head, tail) = match text.rsplit_once(':') {
        Some((head, tail)) if tail.contains('.') => (head, Some(tail)),
        _ => (text, None),
    };
    if tail.is_some_and(|t| !is_ipv4(t)) {
        return false;
    }
    head.chars().all(|c| c.is_ascii_hexdigit() || c == ':')
        && (tail.is_some() || head.chars().any(|c| c.is_ascii_hexdigit()))
}

fn looks_like_address(v: &str) -> bool {
    if is_ipv4(v) || is_ipv6(v) {
        return true;
    }
    // `[ipv6]` and `[ipv6]:port`.
    if let Some(rest) = v.strip_prefix('[')
        && let Some((address, after)) = rest.split_once(']')
    {
        let port_ok = after.is_empty() || after.strip_prefix(':').is_some_and(is_port);
        return is_ipv6(address) && port_ok;
    }
    // `ipv4:port`.
    v.rsplit_once(':')
        .is_some_and(|(address, port)| is_ipv4(address) && is_port(port))
}

fn check_value(
    schema: &EventSchema,
    prop: &str,
    kind: PropKind,
    value: &Prop,
) -> Result<(), TelemetryError> {
    let event = schema.name.as_str();
    let bad = |m: String| {
        Err(TelemetryError::BadProps {
            event: event.to_string(),
            message: m,
        })
    };
    if value.kind() != kind {
        return bad(format!("{prop} should be {kind:?}"));
    }
    if let Prop::Str(s) = value {
        if s.len() > MAX_STR {
            return bad(format!("{prop} is longer than {MAX_STR} bytes"));
        }
        if looks_personal_value(s) {
            return Err(TelemetryError::Personal {
                event: event.to_string(),
                prop: prop.to_string(),
            });
        }
        if let Some(allowed) = schema.allowed(prop)
            && !allowed.iter().any(|a| a == s)
        {
            return bad(format!("{prop} is not one of its declared values"));
        }
    }
    if let Prop::Float(f) = value
        && !f.is_finite()
    {
        return bad(format!("{prop} is not a finite number"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TELE-26: a server image's release id reads back; unset is a development build (0); a
    /// value of the wrong length or with other characters is an error, never a guess.
    #[test]
    fn the_release_env_reads_a_release_id() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            BuildId::from_release_env(Some(id)).unwrap().0,
            0x0123456789abcdef0123456789abcdef
        );
        assert_eq!(BuildId::from_release_env(None).unwrap(), BuildId(0));
        for bad in ["", "abc", "0123456789abcdef0123456789abcdeg", "dev"] {
            assert!(BuildId::from_release_env(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_engine_registry_loads_and_settings_applied_has_exactly_seven_props() {
        let r = EventRegistry::engine().unwrap();
        let id = r.id("settings.applied").unwrap();
        let names: Vec<&str> = r
            .schema(id)
            .unwrap()
            .props
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "preset",
                "width",
                "height",
                "upscaler",
                "frame_cap",
                "hdr",
                "device_kind"
            ]
        );
    }

    #[test]
    fn registry_from_cooked_asset_equals_builtin() {
        let builtin = EventRegistry::engine().unwrap();
        // A cook that writes the whole registry gives the engine's, id for id.
        let whole = EventRegistry::from_cooked(ENGINE_EVENTS).unwrap();
        assert_eq!(whole.schemas(), builtin.schemas());
        assert_eq!(
            EventRegistry::from_cooked("[]").unwrap().schemas(),
            builtin.schemas()
        );

        // A game's own events follow the engine's.
        let game = r#"[(name: "game.door_opened", owner: "game", class: Gameplay, props: [("door", Int)])]"#;
        let r = EventRegistry::from_cooked(game).unwrap();
        assert_eq!(&r.schemas()[..builtin.schemas().len()], builtin.schemas());
        let id = r.id("game.door_opened").unwrap();
        assert_eq!(usize::from(id.0), builtin.schemas().len());
        let both = format!("{}\n", ENGINE_EVENTS.trim_end_matches(']')) + &game[1..];
        assert_eq!(
            EventRegistry::from_cooked(&both).unwrap().schemas(),
            r.schemas()
        );

        // An engine event with other props is refused: the seven settings props stay.
        let changed = r#"[(name: "settings.applied", owner: "player-settings", class: Session, props: [("preset", Str)])]"#;
        assert!(EventRegistry::from_cooked(changed).is_err());
        let personal =
            r#"[(name: "game.signup", owner: "game", class: Gameplay, props: [("email", Str)])]"#;
        assert!(EventRegistry::from_cooked(personal).is_err());
    }

    #[test]
    fn the_schema_lint_refuses_personal_prop_names() {
        let mut r = EventRegistry::new();
        for bad in ["player_email", "ip", "auth.token", "cm_name"] {
            let text = format!(
                r#"[(name: "game.x", owner: "game", class: Gameplay, props: [("{bad}", Str)])]"#
            );
            assert!(r.extend(&text).is_err(), "{bad}");
        }
        assert!(r.schemas().is_empty(), "nothing added");
        r.extend(
            r#"[(name: "game.death", owner: "game", class: Gameplay, props: [("weapon", Str)])]"#,
        )
        .unwrap();
        assert!(r
            .extend(r#"[(name: "game.death", owner: "game", class: Gameplay, props: [])]"#)
            .is_err());
    }

    #[test]
    fn values_that_look_personal_are_refused() {
        for v in [
            "a@b.com",
            "10.0.0.1",
            "fe80::1",
            "AAAAB3NzaC1yc2EAAAADAQABAAAB",
        ] {
            assert!(looks_personal_value(v), "{v}");
        }
        for v in ["high", "1920x1080", "taau", "v1.2.3", "keyboard_mouse"] {
            assert!(!looks_personal_value(v), "{v}");
        }
        let r = EventRegistry::engine().unwrap();
        let err = r
            .event(
                "session.start",
                0.0,
                SessionId(1),
                None,
                BuildId(1),
                &[("mode", Prop::Str("someone@example.org".into()))],
            )
            .unwrap_err();
        assert!(matches!(err, TelemetryError::Personal { .. }));
    }

    #[test]
    fn events_are_checked_and_round_trip_through_json() {
        let r = EventRegistry::engine().unwrap();
        let e = r
            .event(
                "session.end",
                12.5,
                SessionId(7),
                Some(TelemetryAccount(99)),
                BuildId(0xabc),
                &[
                    ("crashed", Prop::Bool(false)),
                    ("seconds", Prop::Float(61.0)),
                ],
            )
            .unwrap();
        assert_eq!(
            e.props,
            vec![Prop::Float(61.0), Prop::Bool(false)],
            "schema order"
        );
        let back = r.from_json(&r.to_json(&e).unwrap()).unwrap();
        assert_eq!(back, e);
        // Perf events never carry the account.
        let f = r
            .event(
                "perf.hitch",
                1.0,
                SessionId(7),
                Some(TelemetryAccount(99)),
                BuildId(1),
                &[
                    ("frame_ms", Prop::Float(40.0)),
                    ("budget_ms", Prop::Float(16.6)),
                    ("cell", Prop::Int(3)),
                ],
            )
            .unwrap();
        assert_eq!(f.account, None);
        assert!(r
            .event(
                "perf.hitch",
                1.0,
                SessionId(7),
                None,
                BuildId(1),
                &[("frame_ms", Prop::Int(4))]
            )
            .is_err());
        assert!(matches!(
            r.event("perf.typo", 0.0, SessionId(1), None, BuildId(1), &[]),
            Err(TelemetryError::UnknownEvent(_))
        ));
        assert_eq!(BuildId::parse("00000000000000ff"), Some(BuildId(255)));
        assert_eq!(BuildId(255).to_string(), "000000000000000000000000000000ff");
    }

    #[test]
    fn ingest_reads_both_build_id_widths() {
        // PKG-14: a release id is packaging's 128 bits; builds that sent the old 64-bit id
        // stay readable while they are live.
        let release = BuildId(0x0123_4567_89ab_cdef_0011_2233_4455_6677);
        assert_eq!(release.to_string(), "0123456789abcdef0011223344556677");
        assert_eq!(BuildId::parse(&release.to_string()), Some(release));
        assert_eq!(BuildId::parse("00000000000000b1"), Some(BuildId(0xb1)));
        assert_eq!(BuildId::parse(&"f".repeat(33)), None);
        let r = EventRegistry::engine().unwrap();
        for (build, text) in [
            (release, "0123456789abcdef0011223344556677"),
            (BuildId(0xb1), "00000000000000b1"),
        ] {
            let json = serde_json::json!({
                "name": "session.end", "time_s": 0.0, "session": 1, "build": text,
                "props": { "crashed": false, "seconds": 1.0 }
            });
            let event = r.from_json(&json).unwrap();
            assert_eq!(event.build_id, build, "{text}");
        }
    }
}
