//! Review cases and their state machine.
//!
//! ```text
//!            new evidence                 person: Watch
//!   (none) ───────────────▶ Open ◀──────────────────────▶ Watching
//!                            │   new evidence (Watching → Open)
//!            person: Dismiss │ ─────────────────────────▶ Dismissed ── person: Reopen ──▶ Open
//!   person: RequestRestrict, │
//!   or an auto-restrictable  │ ─────────────────────────▶ RestrictRequested
//!   Restrict event           │
//!   person: RequestBan       │ ─────────────────────────▶ BanRequested (also from RestrictRequested)
//! ```
//!
//! Open and Watching are live: new events and scores for the same subject in the same match go to
//! the live case. A (match, subject) has at most one live case: every move into a live status
//! (filing, `Watch`, `Reopen`) keeps it. Dismissed, RestrictRequested and BanRequested take no new
//! evidence; a later event opens a new case. A model score opens or updates a case but never
//! restricts or bans. Every move a person or a rule makes is kept in the case's decisions, with
//! who made it.
//!
//! A case file is RON ([`ReviewCase::to_ron`], [`ReviewCase::from_ron`]) with a `version`; a
//! reader refuses a newer file before it reads the body, and fields added later are
//! `#[serde(default)]`.

use std::collections::BTreeMap;
use std::fmt;

use euc_diagnostics::Metrics;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::event::{ModelScore, Severity, SubjectId, ViolationEvent, ViolationKind};

/// The most events one case keeps. Later events are counted in `ReviewCase::events_dropped`.
pub const MAX_CASE_EVENTS: usize = 64;

/// The most decisions one case keeps. Later ones are counted in `ReviewCase::decisions_dropped`.
pub const MAX_CASE_DECISIONS: usize = 32;

/// The case file version this crate writes. It reads this and older versions.
pub const CASE_FILE_VERSION: u16 = 1;

/// A match's guid. Online services stores the same value on its `Session`; this crate does not
/// depend on `euc_online`. Written in RON as 32 hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MatchId(pub u128);

impl Serialize for MatchId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{:032x}", self.0))
    }
}

impl<'de> Deserialize<'de> for MatchId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        if text.len() != 32 {
            return Err(serde::de::Error::custom("a match id is 32 hex digits"));
        }
        u128::from_str_radix(&text, 16)
            .map(MatchId)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CaseId(pub u64);

/// A tick range into replication's `ReplayLog`; the case does not copy the replay.
/// `replay_id` is 0 until a replay is bound to the match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaySpan {
    pub replay_id: u64,
    pub tick_start: u64,
    pub tick_end: u64,
}

impl ReplaySpan {
    fn cover(&mut self, tick: u64) {
        self.tick_start = self.tick_start.min(tick);
        self.tick_end = self.tick_end.max(tick);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CaseStatus {
    Open,
    Watching,
    Dismissed,
    RestrictRequested,
    BanRequested,
}

impl CaseStatus {
    /// Whether the case takes new events and scores.
    pub fn is_live(self) -> bool {
        matches!(self, CaseStatus::Open | CaseStatus::Watching)
    }
}

/// What a person decides about a case. Only `RequestRestrict` and `RequestBan` produce an
/// [`EnforcementRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaseAction {
    Watch,
    Dismiss,
    Reopen,
    RequestRestrict,
    RequestBan,
}

/// Who moved a case or asked for enforcement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestOrigin {
    /// A person's decision through [`CaseBook::decide`].
    Person,
    /// [`CaseBook::record`]: a `Restrict` event of an auto-restrictable kind with
    /// `anticheat.auto_restrict` on. `code` is the event's reason code.
    AutoRule { kind: ViolationKind, code: u16 },
    /// [`CaseBook::open_case`]: a case filed from outside the book (a report, an exploit
    /// hunter's finding), whether it became a case of its own or merged into the live one.
    Filed,
}

/// One move of a case's status, in the order made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseDecision {
    pub to: CaseStatus,
    pub origin: RequestOrigin,
    pub at_tick: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewCase {
    /// The case file version ([`CASE_FILE_VERSION`]).
    pub version: u16,
    pub id: CaseId,
    pub subject: SubjectId,
    pub match_id: MatchId,
    pub status: CaseStatus,
    /// The first [`MAX_CASE_EVENTS`] events, in the order recorded.
    pub events: Vec<ViolationEvent>,
    pub events_dropped: u32,
    /// The highest model score recorded on the case.
    pub score: Option<ModelScore>,
    pub replay: ReplaySpan,
    /// The first [`MAX_CASE_DECISIONS`] moves of its status, by a person or a rule.
    #[serde(default)]
    pub decisions: Vec<CaseDecision>,
    #[serde(default)]
    pub decisions_dropped: u32,
}

/// What a case file's reader reads first, whatever the version.
#[derive(Deserialize)]
struct CaseFileHeader {
    version: u16,
}

/// Why a case file was not read or written.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CaseFileError {
    #[error("case file version {0} is newer than this reader ({CASE_FILE_VERSION})")]
    Newer(u16),
    #[error("case file: {0}")]
    Ron(String),
    #[error("case file: {0}")]
    Invalid(CaseError),
}

impl ReviewCase {
    /// A new open case with no evidence yet, for a person or a report to fill.
    pub fn new(subject: SubjectId, match_id: MatchId, at_tick: u64) -> Self {
        Self {
            version: CASE_FILE_VERSION,
            id: CaseId(0),
            subject,
            match_id,
            status: CaseStatus::Open,
            events: Vec::new(),
            events_dropped: 0,
            score: None,
            replay: ReplaySpan {
                replay_id: 0,
                tick_start: at_tick,
                tick_end: at_tick,
            },
            decisions: Vec::new(),
            decisions_dropped: 0,
        }
    }

    /// The case as RON.
    pub fn to_ron(&self) -> Result<String, CaseFileError> {
        euc_reflect::to_ron(self).map_err(|err| CaseFileError::Ron(err.to_string()))
    }

    /// Reads a case file: refuses a newer version before reading the body, then checks the case
    /// ([`ReviewCase::check`]).
    pub fn from_ron(text: &str) -> Result<Self, CaseFileError> {
        let header: CaseFileHeader =
            euc_reflect::from_ron(text).map_err(|err| CaseFileError::Ron(err.to_string()))?;
        if header.version > CASE_FILE_VERSION {
            return Err(CaseFileError::Newer(header.version));
        }
        let case: Self =
            euc_reflect::from_ron(text).map_err(|err| CaseFileError::Ron(err.to_string()))?;
        case.check().map_err(CaseFileError::Invalid)?;
        Ok(case)
    }

    /// Checks what any case must hold: a version this crate reads, at most [`MAX_CASE_EVENTS`]
    /// events and [`MAX_CASE_DECISIONS`] decisions, every event about the case's subject, and a
    /// score in 0..=1.
    pub fn check(&self) -> Result<(), CaseError> {
        if self.version > CASE_FILE_VERSION {
            return Err(CaseError::NewerVersion(self.version));
        }
        if self.events.len() > MAX_CASE_EVENTS {
            return Err(CaseError::TooManyEvents(self.events.len()));
        }
        if self.decisions.len() > MAX_CASE_DECISIONS {
            return Err(CaseError::TooManyDecisions(self.decisions.len()));
        }
        if let Some(event) = self.events.iter().find(|e| e.subject != self.subject) {
            return Err(CaseError::OtherSubject(event.subject));
        }
        if let Some(score) = self.score.filter(|s| !score_in_range(s.value)) {
            return Err(CaseError::ScoreOutOfRange(score.value));
        }
        Ok(())
    }

    fn decided(&mut self, to: CaseStatus, origin: RequestOrigin, at_tick: u64) {
        if self.decisions.len() < MAX_CASE_DECISIONS {
            self.decisions.push(CaseDecision {
                to,
                origin,
                at_tick,
            });
        } else {
            self.decisions_dropped = self.decisions_dropped.saturating_add(1);
        }
    }

    fn push(&mut self, event: ViolationEvent) {
        self.replay.cover(event.at_tick);
        if self.events.len() < MAX_CASE_EVENTS {
            self.events.push(event);
        } else {
            self.events_dropped = self.events_dropped.saturating_add(1);
        }
    }
}

/// Online services applies this; this crate does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnforcementRequest {
    /// The case's match: case ids count per server, so (match, case) names a case anywhere.
    pub match_id: MatchId,
    pub case_id: CaseId,
    pub subject: SubjectId,
    pub action: EnforcementAction,
    /// A person's decision, or the rule that restricted automatically.
    pub origin: RequestOrigin,
    /// How long a restriction lasts; `None` leaves it to online services' policy, which for an
    /// automatic restriction (`origin` is `AutoRule`) is its automatic-restriction policy.
    pub expires_s: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnforcementAction {
    RestrictMatchmaking,
    BanRequest,
}

#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum CaseError {
    #[error("no case {0:?}")]
    UnknownCase(CaseId),
    #[error("a {from:?} case cannot take {action:?}")]
    Transition {
        from: CaseStatus,
        action: CaseAction,
    },
    /// The subject already has another live case in the match.
    #[error("{0:?} is already the live case for the subject")]
    LiveCaseExists(CaseId),
    /// A filed case has no events and no score, so nothing to review.
    #[error("a filed case needs at least one event or a score")]
    NoEvidence,
    /// A filed case must be `Open`: enforcement states come only from decisions and rules.
    #[error("a filed case must be Open, not {0:?}")]
    NotOpen(CaseStatus),
    #[error("{0} events is more than a case keeps")]
    TooManyEvents(usize),
    #[error("{0} decisions is more than a case keeps")]
    TooManyDecisions(usize),
    #[error("an event about {0:?} is not the case's subject")]
    OtherSubject(SubjectId),
    #[error("model score {0} is outside 0..=1")]
    ScoreOutOfRange(f32),
    #[error("case version {0} is newer than this crate's")]
    NewerVersion(u16),
}

/// What the case book reads from the settings (`AntiCheatSettings::case_policy`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CasePolicy {
    /// `anticheat.model_threshold`: scores above it open or update a case.
    pub model_threshold: f32,
    /// `anticheat.auto_restrict`: whether a `Restrict` event of an auto-restrictable kind
    /// requests a restriction without a person.
    pub auto_restrict: bool,
}

impl Default for CasePolicy {
    fn default() -> Self {
        crate::AntiCheatSettings::default().case_policy()
    }
}

/// Counters the case book keeps, published to diagnostics by [`CaseBook::publish`]. They are
/// cumulative since the book started and published as gauges; rates such as violations per
/// minute are derived downstream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaseCounts {
    /// Events recorded, by [`ViolationKind::ALL`] order.
    pub violations: [u64; 7],
    pub scores_over_threshold: u64,
    pub cases_opened: u64,
    pub restrict_requests: u64,
    pub ban_requests: u64,
}

const VIOLATION_GAUGES: [&str; 7] = [
    "anticheat.violations.movement",
    "anticheat.violations.fire_rate",
    "anticheat.violations.line_of_sight",
    "anticheat.violations.input",
    "anticheat.violations.rpc",
    "anticheat.violations.integrity",
    "anticheat.violations.report",
];

/// The review cases of a server: live cases by (match, subject), every case by id, and the
/// enforcement requests waiting for online services.
#[derive(Debug, Default)]
pub struct CaseBook {
    policy: CasePolicy,
    cases: BTreeMap<CaseId, ReviewCase>,
    live: BTreeMap<(MatchId, SubjectId), CaseId>,
    next_id: u64,
    enforcement: Vec<EnforcementRequest>,
    counts: CaseCounts,
}

impl CaseBook {
    pub fn new(policy: CasePolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    pub fn policy(&self) -> CasePolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: CasePolicy) {
        self.policy = policy;
    }

    /// Records an event. `Info` is counted only. `Review` and `Restrict` go to the subject's
    /// live case in the match, opening one if there is none, and a `Watching` case opens again.
    /// A `Restrict` event of an auto-restrictable kind, with `anticheat.auto_restrict` on,
    /// requests a matchmaking restriction; any other `Restrict` waits for a person. Returns the
    /// case the event went to.
    pub fn record(&mut self, match_id: MatchId, event: ViolationEvent) -> Option<CaseId> {
        let kind = event.kind;
        let severity = event.severity;
        let (code, at_tick) = (event.detail.code, event.at_tick);
        self.counts.violations[kind.index()] += 1;
        if severity == Severity::Info {
            return None;
        }
        let id = self.live_case(match_id, event.subject, event.at_tick);
        let case = self.cases.get_mut(&id).expect("live case");
        case.push(event);
        case.status = CaseStatus::Open;
        // The one gate for restricting without a person.
        if severity == Severity::Restrict && self.policy.auto_restrict && kind.auto_restrictable() {
            self.request(
                id,
                EnforcementAction::RestrictMatchmaking,
                RequestOrigin::AutoRule { kind, code },
                at_tick,
            );
        }
        Some(id)
    }

    /// Records a model score. A score in 0..=1 above `anticheat.model_threshold` goes to the
    /// subject's live case (opening one), keeps the case's highest score, and opens a `Watching`
    /// case again; any other score is refused. A score never restricts or bans.
    pub fn record_score(
        &mut self,
        match_id: MatchId,
        subject: SubjectId,
        at_tick: u64,
        score: ModelScore,
    ) -> Option<CaseId> {
        if !score_in_range(score.value) || score.value <= self.policy.model_threshold {
            return None;
        }
        self.counts.scores_over_threshold += 1;
        let id = self.live_case(match_id, subject, at_tick);
        let case = self.cases.get_mut(&id).expect("live case");
        case.replay.cover(at_tick);
        if case.score.is_none_or(|old| score.value > old.value) {
            case.score = Some(score);
        }
        case.status = CaseStatus::Open;
        Some(id)
    }

    /// Files a case made outside the book, such as from a player report or an exploit hunter's
    /// finding. It must be `Open`, with no decisions, at least one event or a score, and pass
    /// [`ReviewCase::check`]; its replay span is rebuilt from its events, and the case records a
    /// `Filed` decision, on a merge too. If the subject already has a live case in the match, the
    /// filed case's events and score merge into it and its id is returned; otherwise the filed
    /// case gets the next id and becomes the live case.
    pub fn open_case(&mut self, mut case: ReviewCase) -> Result<CaseId, CaseError> {
        if case.status != CaseStatus::Open {
            return Err(CaseError::NotOpen(case.status));
        }
        if !case.decisions.is_empty() {
            return Err(CaseError::TooManyDecisions(case.decisions.len()));
        }
        case.check()?;
        if case.events.is_empty() && case.score.is_none() {
            return Err(CaseError::NoEvidence);
        }
        // The filing's tick: its last event's, or for a score alone the tick it was made with.
        let at_tick = case
            .events
            .iter()
            .map(|e| e.at_tick)
            .max()
            .unwrap_or(case.replay.tick_end);
        if let Some((first, rest)) = case.events.split_first() {
            let mut span = ReplaySpan {
                replay_id: case.replay.replay_id,
                tick_start: first.at_tick,
                tick_end: first.at_tick,
            };
            for event in rest {
                span.cover(event.at_tick);
            }
            case.replay = span;
        }
        let key = (case.match_id, case.subject);
        if let Some(&live) = self.live.get(&key) {
            let into = self.cases.get_mut(&live).expect("live case");
            // Each event widens the span to its own tick; a score alone does not.
            for event in case.events {
                into.push(event);
            }
            into.events_dropped = into.events_dropped.saturating_add(case.events_dropped);
            if let Some(score) = case.score
                && into.score.is_none_or(|old| score.value > old.value)
            {
                into.score = Some(score);
            }
            into.status = CaseStatus::Open;
            into.decided(CaseStatus::Open, RequestOrigin::Filed, at_tick);
            return Ok(live);
        }
        let id = self.file(case);
        let case = self.cases.get_mut(&id).expect("filed case");
        case.decided(CaseStatus::Open, RequestOrigin::Filed, at_tick);
        Ok(id)
    }

    /// Applies a person's decision at `at_tick`, the match tick the decision is recorded at: the
    /// current tick while the match runs, or for a decision made after it ends (an analyst
    /// reviewing a case file) its last tick. It only orders and dates the case's decisions;
    /// nothing reads it as a clock. `RequestRestrict` and `RequestBan` queue an
    /// [`EnforcementRequest`], which is also returned. A move into a live status is refused
    /// while another case is the subject's live case in the match.
    pub fn decide(
        &mut self,
        id: CaseId,
        action: CaseAction,
        at_tick: u64,
    ) -> Result<Option<EnforcementRequest>, CaseError> {
        let case = self.cases.get(&id).ok_or(CaseError::UnknownCase(id))?;
        let from = case.status;
        let key = (case.match_id, case.subject);
        let person = RequestOrigin::Person;
        let to = match (from, action) {
            (CaseStatus::Open, CaseAction::Watch) => CaseStatus::Watching,
            (CaseStatus::Open | CaseStatus::Watching, CaseAction::Dismiss) => CaseStatus::Dismissed,
            (CaseStatus::Dismissed, CaseAction::Reopen) => CaseStatus::Open,
            (CaseStatus::Open | CaseStatus::Watching, CaseAction::RequestRestrict) => {
                let action = EnforcementAction::RestrictMatchmaking;
                return Ok(Some(self.request(id, action, person, at_tick)));
            }
            (
                CaseStatus::Open | CaseStatus::Watching | CaseStatus::RestrictRequested,
                CaseAction::RequestBan,
            ) => {
                let action = EnforcementAction::BanRequest;
                return Ok(Some(self.request(id, action, person, at_tick)));
            }
            _ => return Err(CaseError::Transition { from, action }),
        };
        // One live case per (match, subject): a case that took the slot keeps it.
        if to.is_live()
            && let Some(&live) = self.live.get(&key)
            && live != id
        {
            return Err(CaseError::LiveCaseExists(live));
        }
        self.set_status(id, to, person, at_tick);
        Ok(None)
    }

    pub fn case(&self, id: CaseId) -> Option<&ReviewCase> {
        self.cases.get(&id)
    }

    /// Every case, by id.
    pub fn cases(&self) -> impl Iterator<Item = &ReviewCase> {
        self.cases.values()
    }

    /// The subject's live case in the match.
    pub fn live_case_of(&self, match_id: MatchId, subject: SubjectId) -> Option<CaseId> {
        self.live.get(&(match_id, subject)).copied()
    }

    /// The enforcement requests queued since the last call, oldest first.
    pub fn take_enforcement(&mut self) -> Vec<EnforcementRequest> {
        std::mem::take(&mut self.enforcement)
    }

    pub fn counts(&self) -> CaseCounts {
        self.counts
    }

    /// Writes the counters to diagnostics as `anticheat.*` gauges.
    pub fn publish(&self, metrics: &Metrics) {
        let gauge =
            |name, value: u64| metrics.set_gauge(name, i64::try_from(value).unwrap_or(i64::MAX));
        for (name, value) in VIOLATION_GAUGES.iter().zip(self.counts.violations) {
            gauge(name, value);
        }
        gauge(
            "anticheat.scores_over_threshold",
            self.counts.scores_over_threshold,
        );
        gauge("anticheat.cases_opened", self.counts.cases_opened);
        gauge("anticheat.cases_live", self.live.len() as u64);
        gauge("anticheat.restrict_requests", self.counts.restrict_requests);
        gauge("anticheat.ban_requests", self.counts.ban_requests);
    }

    fn next_case_id(&mut self) -> CaseId {
        self.next_id += 1;
        CaseId(self.next_id)
    }

    fn live_case(&mut self, match_id: MatchId, subject: SubjectId, at_tick: u64) -> CaseId {
        if let Some(id) = self.live.get(&(match_id, subject)) {
            return *id;
        }
        self.file(ReviewCase::new(subject, match_id, at_tick))
    }

    /// Gives an `Open` case the next id and makes it the live case; the slot must be free.
    fn file(&mut self, mut case: ReviewCase) -> CaseId {
        let id = self.next_case_id();
        case.id = id;
        self.live.insert((case.match_id, case.subject), id);
        self.cases.insert(id, case);
        self.counts.cases_opened += 1;
        id
    }

    /// Moves a case; the caller has checked that a move into a live status takes a free slot.
    fn set_status(&mut self, id: CaseId, to: CaseStatus, origin: RequestOrigin, at_tick: u64) {
        let case = self.cases.get_mut(&id).expect("known case");
        case.status = to;
        case.decided(to, origin, at_tick);
        let key = (case.match_id, case.subject);
        if to.is_live() {
            self.live.insert(key, id);
        } else if self.live.get(&key) == Some(&id) {
            self.live.remove(&key);
        }
    }

    fn request(
        &mut self,
        id: CaseId,
        action: EnforcementAction,
        origin: RequestOrigin,
        at_tick: u64,
    ) -> EnforcementRequest {
        let (to, counter) = match action {
            EnforcementAction::RestrictMatchmaking => (
                CaseStatus::RestrictRequested,
                &mut self.counts.restrict_requests,
            ),
            EnforcementAction::BanRequest => {
                (CaseStatus::BanRequested, &mut self.counts.ban_requests)
            }
        };
        *counter += 1;
        self.set_status(id, to, origin, at_tick);
        let case = &self.cases[&id];
        let request = EnforcementRequest {
            match_id: case.match_id,
            case_id: id,
            subject: case.subject,
            action,
            origin,
            expires_s: None,
        };
        self.enforcement.push(request);
        request
    }
}

fn score_in_range(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}

impl fmt::Display for CaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "case-{}", self.0)
    }
}
