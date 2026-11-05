//! The social calls leave no trace that names anyone (ONLN-03 review, "Logs, Debug and
//! telemetry"): no `tracing` event or span of any kind while they run, and no status message
//! holds a name, an id or a presence. Calls go straight into the handlers with the caller the
//! authenticator would have found.

mod common;

use std::sync::{Arc, Mutex};

use common::{as_caller, START_MS};
use euc_online::{id128_to_wire, wire, AccountId};
use euc_online_svc::store::AccountStore;
use euc_online_svc::wire::parties_server::Parties;
use euc_online_svc::wire::social_server::Social;
use euc_online_svc::{ManualClock, MemoryStore, PlatformIdentity, SocialService};

/// A subscriber that records the name of every span and event it is offered.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Recorder {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        self.0.lock().unwrap().push(span.metadata().name().into());
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        self.0.lock().unwrap().push(event.metadata().name().into());
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn account(store: &MemoryStore, name: &str) -> AccountId {
    store
        .login(
            &PlatformIdentity {
                platform: "dev".into(),
                platform_account: name.into(),
            },
            START_MS / 1000,
        )
        .unwrap()
        .profile
        .account
}

#[test]
fn debug_redacts_names_and_the_social_calls_log_nothing() {
    let store = Arc::new(MemoryStore::new());
    let clock = Arc::new(ManualClock::at_ms(START_MS));
    let service = SocialService::new(store.clone(), clock);
    let lead = account(&store, "canary-lead");
    let other = account(&store, "canary-other");
    let blocked = AccountId(0x0123_4567_89ab_cdef_0011_2233_4455_6677);
    let recorder = Recorder::default();
    let mut statuses = Vec::new();
    let mut printed = Vec::new();
    let rt = common::runtime();
    tracing::subscriber::with_default(recorder.clone(), || {
        rt.block_on(async {
            service
                .create_party(as_caller(lead, wire::CreatePartyRequest {}))
                .await
                .unwrap();
            let presence = wire::Presence {
                state: wire::PresenceState::InMatch as i32,
                joinable: true,
                mode: 424_242,
            };
            service
                .set_presence(as_caller(
                    lead,
                    wire::SetPresenceRequest {
                        presence: Some(presence),
                    },
                ))
                .await
                .unwrap();
            for target in [other, blocked] {
                service
                    .invite_to_party(as_caller(
                        lead,
                        wire::InviteToPartyRequest {
                            account: id128_to_wire(target.0),
                        },
                    ))
                    .await
                    .unwrap();
            }
            service
                .block(as_caller(
                    lead,
                    wire::BlockRequest {
                        account: id128_to_wire(blocked.0),
                    },
                ))
                .await
                .unwrap();
            let invites = service
                .list_invites(as_caller(other, wire::ListInvitesRequest {}))
                .await
                .unwrap()
                .into_inner();
            assert_eq!(invites.invites[0].inviter_name, "canary-lead");
            printed.push(format!("{invites:?}"));
            let got = service
                .get_party(as_caller(lead, wire::GetPartyRequest {}))
                .await
                .unwrap()
                .into_inner();
            printed.push(format!("{got:?}"));
            let seen = service
                .get_presence(as_caller(
                    lead,
                    wire::GetPresenceRequest {
                        accounts: vec![id128_to_wire(lead.0)],
                    },
                ))
                .await
                .unwrap()
                .into_inner();
            assert_eq!(seen.presences[0].presence, Some(presence));
            printed.push(format!("{seen:?}"));
            printed.push(format!(
                "{:?}",
                service
                    .list_blocked(as_caller(lead, wire::ListBlockedRequest {}))
                    .await
                    .unwrap()
                    .into_inner()
            ));
            // Every refusal, for its message.
            let refusals = [
                service
                    .invite_to_party(as_caller(
                        lead,
                        wire::InviteToPartyRequest {
                            account: id128_to_wire(blocked.0),
                        },
                    ))
                    .await
                    .unwrap_err(),
                service
                    .invite_to_party(as_caller(
                        other,
                        wire::InviteToPartyRequest {
                            account: id128_to_wire(lead.0),
                        },
                    ))
                    .await
                    .unwrap_err(),
                service
                    .accept_invite(as_caller(
                        other,
                        wire::AcceptInviteRequest { party: vec![7; 16] },
                    ))
                    .await
                    .unwrap_err(),
                service
                    .kick_member(as_caller(
                        lead,
                        wire::KickMemberRequest {
                            account: id128_to_wire(lead.0),
                        },
                    ))
                    .await
                    .unwrap_err(),
                service
                    .get_party(as_caller(other, wire::GetPartyRequest {}))
                    .await
                    .unwrap_err(),
                service
                    .block(as_caller(lead, wire::BlockRequest { account: vec![1] }))
                    .await
                    .unwrap_err(),
            ];
            for status in refusals {
                statuses.push(status.message().to_string());
            }
        });
    });
    assert!(
        recorder.0.lock().unwrap().is_empty(),
        "{:?}",
        recorder.0.lock().unwrap()
    );
    let ids = [lead, other, blocked].map(|a| (format!("{:x}", a.0), a.0.to_string()));
    for text in statuses.iter().chain(&printed) {
        for canary in ["canary", "424242", "InMatch", "IN_MATCH"] {
            assert!(!text.contains(canary), "{canary} in {text}");
        }
        for (hex, dec) in &ids {
            assert!(
                !text.contains(hex) && !text.contains(dec),
                "an id in {text}"
            );
        }
    }
    assert_eq!(
        &statuses[..5],
        [
            "unblock them first",
            "not in a party",
            "invite is no longer valid",
            "that names the caller",
            "not in a party",
        ]
    );
}
