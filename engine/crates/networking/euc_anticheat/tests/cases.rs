//! The case state machine (ACHT-01).

use euc_anticheat::{
    AntiCheatSettings, CaseAction, CaseBook, CaseError, CasePolicy, CaseStatus, EnforcementAction,
    MatchId, ModelScore, ReviewCase, Severity, SubjectId, ViolationDetail, ViolationEvent,
    ViolationKind, MAX_CASE_EVENTS,
};
use euc_diagnostics::Metrics;
use euc_reflect::settings::Values;

const MATCH: MatchId = MatchId(0x0123_4567_89ab_cdef_0011_2233_4455_6677);
const ALICE: SubjectId = SubjectId::Connection(7);
const BOB: SubjectId = SubjectId::Account(42);

fn event(
    at_tick: u64,
    subject: SubjectId,
    kind: ViolationKind,
    severity: Severity,
) -> ViolationEvent {
    ViolationEvent {
        at_tick,
        subject,
        kind,
        severity,
        detail: ViolationDetail {
            code: 1,
            observed: 9.5,
            limit: 7.0,
        },
    }
}

fn score(value: f32) -> ModelScore {
    ModelScore { value, reason: 3 }
}

#[test]
fn info_events_are_counted_only() {
    let mut book = CaseBook::default();
    assert_eq!(
        book.record(MATCH, event(1, ALICE, ViolationKind::Input, Severity::Info)),
        None
    );
    assert_eq!(book.cases().count(), 0);
    assert_eq!(book.counts().violations[3], 1);
}

#[test]
fn review_events_share_the_live_case() {
    let mut book = CaseBook::default();
    let a = book
        .record(
            MATCH,
            event(10, ALICE, ViolationKind::LineOfSight, Severity::Review),
        )
        .unwrap();
    let b = book
        .record(
            MATCH,
            event(30, ALICE, ViolationKind::Rpc, Severity::Review),
        )
        .unwrap();
    let other = book
        .record(MATCH, event(20, BOB, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    let elsewhere = book
        .record(
            MatchId(1),
            event(20, ALICE, ViolationKind::Rpc, Severity::Review),
        )
        .unwrap();
    assert_eq!(a, b);
    assert_ne!(a, other);
    assert_ne!(a, elsewhere);
    let case = book.case(a).unwrap();
    assert_eq!(case.status, CaseStatus::Open);
    assert_eq!(case.events.len(), 2);
    assert_eq!((case.replay.tick_start, case.replay.tick_end), (10, 30));
    assert_eq!(book.counts().cases_opened, 3);
}

#[test]
fn new_evidence_reopens_a_watched_case() {
    let mut book = CaseBook::default();
    let id = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    assert_eq!(book.decide(id, CaseAction::Watch), Ok(None));
    assert_eq!(book.case(id).unwrap().status, CaseStatus::Watching);
    assert_eq!(
        book.record(MATCH, event(2, ALICE, ViolationKind::Rpc, Severity::Review)),
        Some(id)
    );
    assert_eq!(book.case(id).unwrap().status, CaseStatus::Open);
    book.decide(id, CaseAction::Watch).unwrap();
    assert_eq!(book.record_score(MATCH, ALICE, 3, score(0.99)), Some(id));
    assert_eq!(book.case(id).unwrap().status, CaseStatus::Open);
}

#[test]
fn rule_checks_auto_restrict_and_others_wait_for_a_person() {
    let mut book = CaseBook::default();
    let speed = book
        .record(
            MATCH,
            event(5, ALICE, ViolationKind::Movement, Severity::Restrict),
        )
        .unwrap();
    assert_eq!(
        book.case(speed).unwrap().status,
        CaseStatus::RestrictRequested
    );
    let los = book
        .record(
            MATCH,
            event(5, BOB, ViolationKind::LineOfSight, Severity::Restrict),
        )
        .unwrap();
    assert_eq!(book.case(los).unwrap().status, CaseStatus::Open);
    let requests = book.take_enforcement();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].case_id, speed);
    assert_eq!(requests[0].subject, ALICE);
    assert_eq!(requests[0].action, EnforcementAction::RestrictMatchmaking);
    assert!(book.take_enforcement().is_empty());

    // With auto-restrict off, even a fire-rate check waits.
    let mut off = CaseBook::new(CasePolicy {
        auto_restrict: false,
        ..CasePolicy::default()
    });
    let id = off
        .record(
            MATCH,
            event(5, ALICE, ViolationKind::FireRate, Severity::Restrict),
        )
        .unwrap();
    assert_eq!(off.case(id).unwrap().status, CaseStatus::Open);
    assert!(off.take_enforcement().is_empty());
}

#[test]
fn a_closed_case_takes_no_evidence() {
    let mut book = CaseBook::default();
    let first = book
        .record(
            MATCH,
            event(5, ALICE, ViolationKind::FireRate, Severity::Restrict),
        )
        .unwrap();
    let second = book
        .record(
            MATCH,
            event(6, ALICE, ViolationKind::FireRate, Severity::Review),
        )
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(book.case(first).unwrap().events.len(), 1);
    assert_eq!(book.live_case_of(MATCH, ALICE), Some(second));
}

#[test]
fn scores_never_restrict_or_ban() {
    let mut book = CaseBook::default();
    assert_eq!(book.record_score(MATCH, ALICE, 1, score(0.97)), None);
    assert_eq!(book.record_score(MATCH, ALICE, 1, score(f32::NAN)), None);
    let id = book.record_score(MATCH, ALICE, 1, score(1.0)).unwrap();
    book.record_score(MATCH, ALICE, 2, score(0.98)).unwrap();
    let case = book.case(id).unwrap();
    assert_eq!(case.status, CaseStatus::Open);
    assert_eq!(case.score, Some(score(1.0)));
    assert!(book.take_enforcement().is_empty());
    assert_eq!(book.counts().scores_over_threshold, 2);
}

#[test]
fn people_decide_every_transition() {
    let mut book = CaseBook::default();
    let id = book
        .record(
            MATCH,
            event(1, ALICE, ViolationKind::Report, Severity::Review),
        )
        .unwrap();
    assert_eq!(
        book.decide(id, CaseAction::Reopen),
        Err(CaseError::Transition {
            from: CaseStatus::Open,
            action: CaseAction::Reopen
        })
    );
    book.decide(id, CaseAction::Dismiss).unwrap();
    assert_eq!(book.live_case_of(MATCH, ALICE), None);
    assert!(book.decide(id, CaseAction::Watch).is_err());
    book.decide(id, CaseAction::Reopen).unwrap();
    assert_eq!(book.live_case_of(MATCH, ALICE), Some(id));
    let restrict = book
        .decide(id, CaseAction::RequestRestrict)
        .unwrap()
        .unwrap();
    assert_eq!(restrict.action, EnforcementAction::RestrictMatchmaking);
    assert!(book.decide(id, CaseAction::RequestRestrict).is_err());
    assert!(book.decide(id, CaseAction::Dismiss).is_err());
    let ban = book.decide(id, CaseAction::RequestBan).unwrap().unwrap();
    assert_eq!(ban.action, EnforcementAction::BanRequest);
    assert_eq!(book.case(id).unwrap().status, CaseStatus::BanRequested);
    assert!(book.decide(id, CaseAction::RequestBan).is_err());
    assert_eq!(book.take_enforcement(), vec![restrict, ban]);
    assert_eq!(
        book.decide(euc_anticheat::CaseId(99), CaseAction::Watch),
        Err(CaseError::UnknownCase(euc_anticheat::CaseId(99)))
    );
}

#[test]
fn reopen_refused_while_another_case_is_live() {
    let mut book = CaseBook::default();
    let first = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    book.decide(first, CaseAction::Dismiss).unwrap();
    let second = book
        .record(MATCH, event(2, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    assert!(book.decide(first, CaseAction::Reopen).is_err());
    assert_eq!(book.live_case_of(MATCH, ALICE), Some(second));
}

#[test]
fn cases_keep_a_bounded_event_list() {
    let mut book = CaseBook::default();
    let mut id = None;
    for tick in 0..(MAX_CASE_EVENTS as u64 + 10) {
        id = book.record(
            MATCH,
            event(tick, ALICE, ViolationKind::Rpc, Severity::Review),
        );
    }
    let case = book.case(id.unwrap()).unwrap();
    assert_eq!(case.events.len(), MAX_CASE_EVENTS);
    assert_eq!(case.events_dropped, 10);
    assert_eq!(case.replay.tick_end, MAX_CASE_EVENTS as u64 + 9);
}

#[test]
fn filed_cases_get_ids() {
    let mut book = CaseBook::default();
    let id = book.open_case(ReviewCase::new(BOB, MATCH, 100));
    assert_eq!(book.live_case_of(MATCH, BOB), Some(id));
    assert_eq!(
        book.record(
            MATCH,
            event(101, BOB, ViolationKind::Report, Severity::Review)
        ),
        Some(id)
    );
}

#[test]
fn case_files_round_trip_through_ron() {
    let mut book = CaseBook::default();
    let id = book
        .record(
            MATCH,
            event(4, ALICE, ViolationKind::Movement, Severity::Review),
        )
        .unwrap();
    book.record_score(MATCH, ALICE, 9, score(0.995)).unwrap();
    let case = book.case(id).unwrap();
    let text = ron::to_string(case).unwrap();
    assert!(text.contains("0123456789abcdef0011223344556677"), "{text}");
    let back: ReviewCase = ron::from_str(&text).unwrap();
    assert_eq!(&back, case);
    assert!(ron::from_str::<MatchId>("\"12\"").is_err());
}

#[test]
fn counters_reach_diagnostics() {
    let mut book = CaseBook::default();
    book.record(
        MATCH,
        event(1, ALICE, ViolationKind::FireRate, Severity::Restrict),
    );
    book.record(MATCH, event(1, BOB, ViolationKind::Input, Severity::Info));
    let metrics = Metrics::new();
    book.publish(&metrics);
    assert!(metrics.has_gauge("anticheat.violations.fire_rate"));
    assert!(metrics.has_gauge("anticheat.restrict_requests"));
    assert_eq!(book.counts().restrict_requests, 1);
    assert_eq!(book.counts().violations, [0, 1, 0, 1, 0, 0, 0]);
}

#[test]
fn settings_read_and_clamp() {
    assert_eq!(
        AntiCheatSettings::from_values(&Values::new()),
        AntiCheatSettings::default()
    );
    let values = Values::from_ron(
        r#"{
            "anticheat.movement_slack": 2.0,
            "anticheat.los_sample_n": 1,
            "anticheat.model_threshold": 0.9,
            "anticheat.auto_restrict": false,
            "anticheat.integrity_required": true,
            "anticheat.heartbeat_s": 1,
            "anticheat.visibility_hysteresis_ms": 300,
        }"#,
    )
    .unwrap();
    let s = AntiCheatSettings::from_values(&values);
    assert_eq!(s.movement_slack, 1.5);
    assert_eq!(s.los_sample_n, 1);
    assert_eq!(s.heartbeat_s, 5);
    assert_eq!(s.visibility_hysteresis_ms, 300);
    assert!(s.integrity_required);
    let policy = s.case_policy();
    assert!(!policy.auto_restrict);
    assert_eq!(policy.model_threshold, 0.9);
}
