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
//! the live case. Dismissed, RestrictRequested and BanRequested take no new evidence; a later
//! event opens a new case. A model score opens or updates a case but never restricts or bans.

use std::collections::BTreeMap;
use std::fmt;

use euc_diagnostics::Metrics;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::event::{ModelScore, Severity, SubjectId, ViolationEvent, ViolationKind};

/// The most events one case keeps. Later events are counted in `ReviewCase::events_dropped`.
pub const MAX_CASE_EVENTS: usize = 64;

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewCase {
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
}

impl ReviewCase {
    /// A new open case with no evidence yet, for a person or a report to fill.
    pub fn new(subject: SubjectId, match_id: MatchId, at_tick: u64) -> Self {
        Self {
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
    pub case_id: CaseId,
    pub subject: SubjectId,
    pub action: EnforcementAction,
    /// How long a restriction lasts; `None` leaves it to online services' policy.
    pub expires_s: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnforcementAction {
    RestrictMatchmaking,
    BanRequest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CaseError {
    #[error("no case {0:?}")]
    UnknownCase(CaseId),
    #[error("a {from:?} case cannot take {action:?}")]
    Transition {
        from: CaseStatus,
        action: CaseAction,
    },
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

/// Counters the case book keeps, published to diagnostics by [`CaseBook::publish`].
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
        self.counts.violations[kind_index(kind)] += 1;
        if severity == Severity::Info {
            return None;
        }
        let id = self.live_case(match_id, event.subject, event.at_tick);
        let case = self.cases.get_mut(&id).expect("live case");
        case.push(event);
        case.status = CaseStatus::Open;
        if severity == Severity::Restrict && self.policy.auto_restrict && kind.auto_restrictable() {
            self.request(id, EnforcementAction::RestrictMatchmaking);
        }
        Some(id)
    }

    /// Records a model score. A finite score above `anticheat.model_threshold` goes to the
    /// subject's live case (opening one), keeps the case's highest score, and opens a `Watching`
    /// case again. A score never restricts or bans.
    pub fn record_score(
        &mut self,
        match_id: MatchId,
        subject: SubjectId,
        at_tick: u64,
        score: ModelScore,
    ) -> Option<CaseId> {
        if !score.value.is_finite() || score.value <= self.policy.model_threshold {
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
    /// finding, and gives it the next id. If it is live and its subject has no live case in the
    /// match, it becomes that subject's live case.
    pub fn open_case(&mut self, mut case: ReviewCase) -> CaseId {
        let id = self.next_case_id();
        case.id = id;
        let key = (case.match_id, case.subject);
        if case.status.is_live() && !self.live.contains_key(&key) {
            self.live.insert(key, id);
        }
        self.cases.insert(id, case);
        self.counts.cases_opened += 1;
        id
    }

    /// Applies a person's decision. `RequestRestrict` and `RequestBan` queue an
    /// [`EnforcementRequest`], which is also returned.
    pub fn decide(
        &mut self,
        id: CaseId,
        action: CaseAction,
    ) -> Result<Option<EnforcementRequest>, CaseError> {
        let case = self.cases.get(&id).ok_or(CaseError::UnknownCase(id))?;
        let from = case.status;
        let key = (case.match_id, case.subject);
        let to = match (from, action) {
            (CaseStatus::Open, CaseAction::Watch) => CaseStatus::Watching,
            (CaseStatus::Open | CaseStatus::Watching, CaseAction::Dismiss) => CaseStatus::Dismissed,
            (CaseStatus::Dismissed, CaseAction::Reopen) => {
                // Another case may have become live for the subject since; it keeps that role.
                if self.live.contains_key(&key) {
                    return Err(CaseError::Transition { from, action });
                }
                CaseStatus::Open
            }
            (CaseStatus::Open | CaseStatus::Watching, CaseAction::RequestRestrict) => {
                return Ok(Some(
                    self.request(id, EnforcementAction::RestrictMatchmaking),
                ));
            }
            (
                CaseStatus::Open | CaseStatus::Watching | CaseStatus::RestrictRequested,
                CaseAction::RequestBan,
            ) => {
                return Ok(Some(self.request(id, EnforcementAction::BanRequest)));
            }
            _ => return Err(CaseError::Transition { from, action }),
        };
        self.set_status(id, to);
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
        self.open_case(ReviewCase::new(subject, match_id, at_tick))
    }

    fn set_status(&mut self, id: CaseId, to: CaseStatus) {
        let case = self.cases.get_mut(&id).expect("known case");
        case.status = to;
        let key = (case.match_id, case.subject);
        if to.is_live() {
            self.live.insert(key, id);
        } else if self.live.get(&key) == Some(&id) {
            self.live.remove(&key);
        }
    }

    fn request(&mut self, id: CaseId, action: EnforcementAction) -> EnforcementRequest {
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
        self.set_status(id, to);
        let request = EnforcementRequest {
            case_id: id,
            subject: self.cases[&id].subject,
            action,
            expires_s: None,
        };
        self.enforcement.push(request);
        request
    }
}

fn kind_index(kind: ViolationKind) -> usize {
    ViolationKind::ALL
        .iter()
        .position(|k| *k == kind)
        .expect("every kind is in ALL")
}

impl fmt::Display for CaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "case-{}", self.0)
    }
}
