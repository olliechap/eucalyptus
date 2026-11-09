//! The case state machine (ACHT-01).

use euc_anticheat::{
    AntiCheatSettings, CaseAction, CaseBook, CaseDecision, CaseError, CaseFileError, CaseId,
    CasePolicy, CaseStatus, EnforcementAction, MatchId, ModelScore, RequestOrigin, ReviewCase,
    Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind, CASE_FILE_VERSION,
    MAX_CASE_DECISIONS, MAX_CASE_EVENTS,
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
            suppressed: 0,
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
    assert_eq!(book.decide(id, CaseAction::Watch, 9), Ok(None));
    assert_eq!(book.case(id).unwrap().status, CaseStatus::Watching);
    assert_eq!(
        book.record(MATCH, event(2, ALICE, ViolationKind::Rpc, Severity::Review)),
        Some(id)
    );
    assert_eq!(book.case(id).unwrap().status, CaseStatus::Open);
    book.decide(id, CaseAction::Watch, 9).unwrap();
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
        book.decide(id, CaseAction::Reopen, 9),
        Err(CaseError::Transition {
            from: CaseStatus::Open,
            action: CaseAction::Reopen
        })
    );
    book.decide(id, CaseAction::Dismiss, 9).unwrap();
    assert_eq!(book.live_case_of(MATCH, ALICE), None);
    assert!(book.decide(id, CaseAction::Watch, 9).is_err());
    book.decide(id, CaseAction::Reopen, 9).unwrap();
    assert_eq!(book.live_case_of(MATCH, ALICE), Some(id));
    let restrict = book
        .decide(id, CaseAction::RequestRestrict, 9)
        .unwrap()
        .unwrap();
    assert_eq!(restrict.action, EnforcementAction::RestrictMatchmaking);
    assert!(book.decide(id, CaseAction::RequestRestrict, 9).is_err());
    assert!(book.decide(id, CaseAction::Dismiss, 9).is_err());
    let ban = book.decide(id, CaseAction::RequestBan, 9).unwrap().unwrap();
    assert_eq!(ban.action, EnforcementAction::BanRequest);
    assert_eq!(book.case(id).unwrap().status, CaseStatus::BanRequested);
    assert!(book.decide(id, CaseAction::RequestBan, 9).is_err());
    assert_eq!(book.take_enforcement(), vec![restrict, ban]);
    assert_eq!(
        book.decide(euc_anticheat::CaseId(99), CaseAction::Watch, 9),
        Err(CaseError::UnknownCase(euc_anticheat::CaseId(99)))
    );
}

#[test]
fn reopen_refused_while_another_case_is_live() {
    let mut book = CaseBook::default();
    let first = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    book.decide(first, CaseAction::Dismiss, 9).unwrap();
    let second = book
        .record(MATCH, event(2, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    assert!(book.decide(first, CaseAction::Reopen, 9).is_err());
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
    let mut filed = ReviewCase::new(BOB, MATCH, 100);
    filed
        .events
        .push(event(100, BOB, ViolationKind::Report, Severity::Review));
    let id = book.open_case(filed).unwrap();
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
    let text = case.to_ron().unwrap();
    assert!(text.contains("0123456789abcdef0011223344556677"), "{text}");
    assert!(text.contains("version: 1"), "{text}");
    let back = ReviewCase::from_ron(&text).unwrap();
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

/// The auto-restrict list, pinned. Changing it needs a person's review (anti-cheat spec, Human
/// review required; invariant 2): update this test only with that review.
#[test]
fn auto_restrict_list_is_exactly_movement_and_fire_rate() {
    let listed: Vec<ViolationKind> = ViolationKind::ALL
        .into_iter()
        .filter(|k| k.auto_restrictable())
        .collect();
    assert_eq!(listed, [ViolationKind::Movement, ViolationKind::FireRate]);
    for (n, kind) in ViolationKind::ALL.into_iter().enumerate() {
        assert_eq!(kind.index(), n);
        let mut book = CaseBook::default();
        let id = book
            .record(MATCH, event(5, ALICE, kind, Severity::Restrict))
            .unwrap();
        let requests = book.take_enforcement();
        if kind.auto_restrictable() {
            assert_eq!(requests.len(), 1, "{kind:?}");
            assert_eq!(
                requests[0].origin,
                RequestOrigin::AutoRule { kind, code: 1 },
                "{kind:?}"
            );
            assert_eq!(requests[0].match_id, MATCH);
            assert_eq!(
                book.case(id).unwrap().decisions,
                [CaseDecision {
                    to: CaseStatus::RestrictRequested,
                    origin: RequestOrigin::AutoRule { kind, code: 1 },
                    at_tick: 5,
                }]
            );
        } else {
            // Reports and every other kind wait for a person.
            assert!(requests.is_empty(), "{kind:?}");
            assert_eq!(book.case(id).unwrap().status, CaseStatus::Open);
        }
    }
}

#[test]
fn a_person_s_decisions_are_recorded_as_theirs() {
    let mut book = CaseBook::default();
    let id = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    book.decide(id, CaseAction::Watch, 10).unwrap();
    let request = book
        .decide(id, CaseAction::RequestRestrict, 20)
        .unwrap()
        .unwrap();
    assert_eq!(request.origin, RequestOrigin::Person);
    let to: Vec<(CaseStatus, RequestOrigin, u64)> = book
        .case(id)
        .unwrap()
        .decisions
        .iter()
        .map(|d| (d.to, d.origin, d.at_tick))
        .collect();
    assert_eq!(
        to,
        [
            (CaseStatus::Watching, RequestOrigin::Person, 10),
            (CaseStatus::RestrictRequested, RequestOrigin::Person, 20),
        ]
    );
}

#[test]
fn decisions_are_bounded() {
    let mut book = CaseBook::default();
    let id = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    for tick in 0..(MAX_CASE_DECISIONS as u64 + 5) {
        book.decide(id, CaseAction::Watch, tick).unwrap();
        book.record(
            MATCH,
            event(tick, ALICE, ViolationKind::Rpc, Severity::Review),
        );
    }
    let case = book.case(id).unwrap();
    assert_eq!(case.decisions.len(), MAX_CASE_DECISIONS);
    assert_eq!(case.decisions_dropped, 5);
}

#[test]
fn scores_outside_zero_to_one_are_refused() {
    let mut book = CaseBook::default();
    for bad in [5.0, 1.0001, -0.5, f32::INFINITY, f32::NAN] {
        assert_eq!(
            book.record_score(MATCH, ALICE, 1, score(bad)),
            None,
            "{bad}"
        );
    }
    assert_eq!(book.cases().count(), 0);
    assert_eq!(book.counts().scores_over_threshold, 0);
    let mut filed = ReviewCase::new(ALICE, MATCH, 1);
    filed.score = Some(score(2.0));
    assert_eq!(book.open_case(filed), Err(CaseError::ScoreOutOfRange(2.0)));
}

/// Every move into a live status keeps one live case per (match, subject).
#[test]
fn one_live_case_per_match_and_subject() {
    let mut book = CaseBook::default();
    let live = book
        .record(
            MATCH,
            event(10, ALICE, ViolationKind::Rpc, Severity::Review),
        )
        .unwrap();
    // Filing on an occupied slot merges into the live case.
    let mut filed = ReviewCase::new(ALICE, MATCH, 0);
    filed.events = vec![
        event(4, ALICE, ViolationKind::Report, Severity::Review),
        event(30, ALICE, ViolationKind::Report, Severity::Review),
    ];
    filed.score = Some(score(0.999));
    assert_eq!(book.open_case(filed), Ok(live));
    let case = book.case(live).unwrap();
    assert_eq!(case.events.len(), 3);
    // The merge leaves a trace.
    assert_eq!(
        case.decisions,
        [CaseDecision {
            to: CaseStatus::Open,
            origin: RequestOrigin::Filed,
            at_tick: 30,
        }]
    );
    assert_eq!(case.score, Some(score(0.999)));
    assert_eq!((case.replay.tick_start, case.replay.tick_end), (4, 30));
    assert_eq!(book.counts().cases_opened, 1);
    // Watch on the live case keeps the slot; there is no second live case to take it.
    book.decide(live, CaseAction::Watch, 31).unwrap();
    let live_cases = |b: &CaseBook| {
        b.cases()
            .filter(|c| c.subject == ALICE && c.match_id == MATCH && c.status.is_live())
            .count()
    };
    assert_eq!(live_cases(&book), 1);
    assert_eq!(book.live_case_of(MATCH, ALICE), Some(live));
    // A dismissed case cannot come back over the live one.
    book.decide(live, CaseAction::Dismiss, 32).unwrap();
    let next = book
        .record(
            MATCH,
            event(33, ALICE, ViolationKind::Rpc, Severity::Review),
        )
        .unwrap();
    assert_eq!(
        book.decide(live, CaseAction::Reopen, 34),
        Err(CaseError::LiveCaseExists(next))
    );
    assert_eq!(live_cases(&book), 1);
}

#[test]
fn filed_cases_are_checked() {
    let mut book = CaseBook::default();
    // Enforcement states come only from decisions and rules.
    for status in [
        CaseStatus::Watching,
        CaseStatus::Dismissed,
        CaseStatus::RestrictRequested,
        CaseStatus::BanRequested,
    ] {
        let mut filed = ReviewCase::new(ALICE, MATCH, 1);
        filed.status = status;
        assert_eq!(book.open_case(filed), Err(CaseError::NotOpen(status)));
    }
    let mut decided = ReviewCase::new(ALICE, MATCH, 1);
    decided.decisions.push(CaseDecision {
        to: CaseStatus::Open,
        origin: RequestOrigin::Person,
        at_tick: 1,
    });
    assert!(book.open_case(decided).is_err());
    let mut other = ReviewCase::new(ALICE, MATCH, 1);
    other.events = vec![event(1, BOB, ViolationKind::Report, Severity::Review)];
    assert_eq!(book.open_case(other), Err(CaseError::OtherSubject(BOB)));
    let mut many = ReviewCase::new(ALICE, MATCH, 1);
    many.events = (0..MAX_CASE_EVENTS as u64 + 1)
        .map(|t| event(t, ALICE, ViolationKind::Report, Severity::Review))
        .collect();
    assert_eq!(
        book.open_case(many),
        Err(CaseError::TooManyEvents(MAX_CASE_EVENTS + 1))
    );
    assert_eq!(book.cases().count(), 0);
    assert_eq!(book.take_enforcement(), []);
    assert_eq!(book.counts().ban_requests, 0);
    // The span comes from the events, not the filer.
    let mut filed = ReviewCase::new(ALICE, MATCH, 500);
    filed.replay.tick_end = 9_000;
    filed.events = vec![
        event(70, ALICE, ViolationKind::Report, Severity::Review),
        event(40, ALICE, ViolationKind::Report, Severity::Review),
    ];
    let id = book.open_case(filed).unwrap();
    let span = book.case(id).unwrap().replay;
    assert_eq!((span.tick_start, span.tick_end), (40, 70));
}

#[test]
fn remaining_transitions_are_refused() {
    let mut book = CaseBook::default();
    let refused = |from, action| Err(CaseError::Transition { from, action });
    let id = book
        .record(MATCH, event(1, ALICE, ViolationKind::Rpc, Severity::Review))
        .unwrap();
    book.decide(id, CaseAction::Watch, 2).unwrap();
    assert_eq!(
        book.decide(id, CaseAction::Watch, 3),
        refused(CaseStatus::Watching, CaseAction::Watch)
    );
    book.decide(id, CaseAction::RequestRestrict, 4).unwrap();
    assert_eq!(
        book.decide(id, CaseAction::Reopen, 5),
        refused(CaseStatus::RestrictRequested, CaseAction::Reopen)
    );
    book.decide(id, CaseAction::RequestBan, 6).unwrap();
    assert_eq!(
        book.decide(id, CaseAction::Reopen, 7),
        refused(CaseStatus::BanRequested, CaseAction::Reopen)
    );
    assert_eq!(
        book.decide(id, CaseAction::Dismiss, 8),
        refused(CaseStatus::BanRequested, CaseAction::Dismiss)
    );
    assert_eq!(
        book.decide(id, CaseAction::Watch, 9),
        refused(CaseStatus::BanRequested, CaseAction::Watch)
    );
    assert_eq!(
        book.decide(CaseId(99), CaseAction::Dismiss, 9),
        Err(CaseError::UnknownCase(CaseId(99)))
    );
}

#[test]
fn case_files_are_versioned() {
    let mut case = ReviewCase::new(ALICE, MATCH, 3);
    case.events
        .push(event(3, ALICE, ViolationKind::Movement, Severity::Review));
    let text = case.to_ron().unwrap();
    // A newer file is refused before its body is read, even with kinds this reader lacks.
    let newer = text
        .replace(
            &format!("version: {CASE_FILE_VERSION}"),
            &format!("version: {}", CASE_FILE_VERSION + 1),
        )
        .replace("Movement", "Aimbot");
    assert_eq!(
        ReviewCase::from_ron(&newer),
        Err(CaseFileError::Newer(CASE_FILE_VERSION + 1))
    );
    // A v1 file written before the decision list loads with it empty.
    assert!(text.contains("decisions"));
    let start = text.find("    decisions:").unwrap();
    let end = text[start..].find("    decisions_dropped").unwrap() + start;
    let mut old = text.clone();
    old.replace_range(start..end, "");
    let old = old.replace("    decisions_dropped: 0,\n", "");
    assert!(!old.contains("decisions"), "{old}");
    assert_eq!(ReviewCase::from_ron(&old), Ok(case.clone()));
    // A file that breaks the case rules is refused.
    let mut bad = case;
    bad.events
        .push(event(4, BOB, ViolationKind::Movement, Severity::Review));
    assert_eq!(
        ReviewCase::from_ron(&bad.to_ron().unwrap()),
        Err(CaseFileError::Invalid(CaseError::OtherSubject(BOB)))
    );
}

#[test]
fn filings_need_evidence_and_keep_the_span_to_it() {
    let mut book = CaseBook::default();
    let live = book
        .record(
            MATCH,
            event(10, ALICE, ViolationKind::Rpc, Severity::Review),
        )
        .unwrap();
    book.decide(live, CaseAction::Watch, 11).unwrap();
    // An empty filing is refused and leaves the person's Watch alone.
    assert_eq!(
        book.open_case(ReviewCase::new(ALICE, MATCH, 900)),
        Err(CaseError::NoEvidence)
    );
    let case = book.case(live).unwrap();
    assert_eq!(case.status, CaseStatus::Watching);
    // A score alone merges but does not widen the span to a tick with no event.
    let mut scored = ReviewCase::new(ALICE, MATCH, 900);
    scored.score = Some(score(0.999));
    assert_eq!(book.open_case(scored), Ok(live));
    let case = book.case(live).unwrap();
    assert_eq!((case.replay.tick_start, case.replay.tick_end), (10, 10));
    assert_eq!(case.score, Some(score(0.999)));
    assert_eq!(
        case.decisions.last().map(|d| (d.origin, d.at_tick)),
        Some((RequestOrigin::Filed, 900))
    );
    // A new filing records a Filed decision too.
    let mut report = ReviewCase::new(BOB, MATCH, 0);
    report.events = vec![event(50, BOB, ViolationKind::Report, Severity::Review)];
    let id = book.open_case(report).unwrap();
    let case = book.case(id).unwrap();
    assert_eq!(
        case.decisions,
        [CaseDecision {
            to: CaseStatus::Open,
            origin: RequestOrigin::Filed,
            at_tick: 50,
        }]
    );
    assert_eq!((case.replay.tick_start, case.replay.tick_end), (50, 50));
}
