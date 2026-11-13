//! Online calls as telemetry reports them (TELE-04): which call failed and how, as codes.
//!
//! `euc_online` and `euc_telemetry` are peers that do not link each other, so the client maps
//! one's types to the other's here. An error's message is never read: a service's words can
//! name a session, a party or a player.

use euc_online::{Method, OnlineError, StatusCode};
use euc_telemetry::{
    NetReporter, OnlineCall, OnlineFailure, OnlineStatus, TelemetryClient, TelemetryError,
};

/// The telemetry name of an online call. The `match` has no wildcard, so a method added to the
/// SDK does not compile until it has a name here and in the event registry.
pub const fn online_call(method: Method) -> OnlineCall {
    match method {
        Method::Login => OnlineCall::Login,
        Method::GetProfile => OnlineCall::GetProfile,
        Method::GetProfileBytes => OnlineCall::GetProfileBytes,
        Method::PutProfileBytes => OnlineCall::PutProfileBytes,
        Method::ExportAccount => OnlineCall::ExportAccount,
        Method::DeleteAccount => OnlineCall::DeleteAccount,
        Method::CreateParty => OnlineCall::CreateParty,
        Method::GetParty => OnlineCall::GetParty,
        Method::InviteToParty => OnlineCall::InviteToParty,
        Method::ListInvites => OnlineCall::ListInvites,
        Method::AcceptInvite => OnlineCall::AcceptInvite,
        Method::DeclineInvite => OnlineCall::DeclineInvite,
        Method::LeaveParty => OnlineCall::LeaveParty,
        Method::KickMember => OnlineCall::KickMember,
        Method::SetPresence => OnlineCall::SetPresence,
        Method::GetPresence => OnlineCall::GetPresence,
        Method::Block => OnlineCall::Block,
        Method::Unblock => OnlineCall::Unblock,
        Method::ListBlocked => OnlineCall::ListBlocked,
        Method::Queue => OnlineCall::Queue,
        Method::Accept => OnlineCall::Accept,
        Method::CreatePrivateSession => OnlineCall::CreatePrivateSession,
        Method::JoinSession => OnlineCall::JoinSession,
        Method::GetSession => OnlineCall::GetSession,
        Method::EndSession => OnlineCall::EndSession,
        Method::ListRegions => OnlineCall::ListRegions,
    }
}

/// How a call failed, without its message.
pub fn online_failure(error: &OnlineError) -> OnlineFailure {
    match error {
        OnlineError::Timeout => OnlineFailure::Timeout,
        OnlineError::Status { code, message: _ } => OnlineFailure::Status(online_status(*code)),
        OnlineError::Transport(_) => OnlineFailure::Transport,
        OnlineError::BadReply(_) => OnlineFailure::BadReply,
        OnlineError::NotLoggedIn => OnlineFailure::NotLoggedIn,
        OnlineError::Cancelled => OnlineFailure::Cancelled,
    }
}

fn online_status(code: StatusCode) -> OnlineStatus {
    OnlineStatus::from_grpc(code as u32)
}

/// Emits `online.error` for a failed call. `Ok(false)` when it was not kept (consent, a full
/// ring).
pub fn report_online_error(
    telemetry: &TelemetryClient,
    now_s: f64,
    method: Method,
    error: &OnlineError,
) -> Result<bool, TelemetryError> {
    NetReporter::online_error(telemetry, now_s, online_call(method), online_failure(error))
}

#[cfg(test)]
mod tests {
    use euc_telemetry::{BuildId, Consent, EventRegistry, Prop, SessionId, TelemetrySettings};

    use super::*;

    /// Every SDK method has its own name, under the service its gRPC path names.
    #[test]
    fn every_method_maps_to_its_own_call_and_service() {
        let mut seen = Vec::new();
        for method in Method::ALL {
            let call = online_call(method);
            assert!(!seen.contains(&call), "{method:?} shares a name");
            seen.push(call);
            // "/euc.online.v1.Matchmaker/Queue": the service and the method, lower-cased.
            let mut parts = method.path().rsplit('/');
            let rpc = parts.next().unwrap();
            let service = parts.next().unwrap().rsplit('.').next().unwrap();
            assert_eq!(
                call.service().as_str(),
                service.to_lowercase(),
                "{method:?}"
            );
            assert_eq!(
                call.as_str().replace('_', ""),
                rpc.to_lowercase(),
                "{method:?}"
            );
        }
        assert_eq!(seen.len(), OnlineCall::ALL.len());
    }

    /// The message never reaches the event, whatever it holds.
    #[test]
    fn a_failure_is_reported_by_its_codes_and_never_its_words() {
        let telemetry = TelemetryClient::new(
            EventRegistry::engine().unwrap(),
            TelemetrySettings {
                consent: Consent::Full,
                upload: true,
                ..TelemetrySettings::default()
            },
            BuildId(1),
            SessionId(1),
        );
        let secret = "session 9f31c2 for player 203.0.113.9:7777 not found";
        let errors = [
            (
                OnlineError::Status {
                    code: StatusCode::NotFound,
                    message: secret.into(),
                },
                ["status", "not_found"],
            ),
            (OnlineError::Transport(secret.into()), ["transport", "none"]),
            (OnlineError::BadReply(secret.into()), ["bad_reply", "none"]),
            (OnlineError::Timeout, ["timeout", "none"]),
            (OnlineError::NotLoggedIn, ["not_logged_in", "none"]),
            (OnlineError::Cancelled, ["cancelled", "none"]),
        ];
        for (error, _) in &errors {
            assert_eq!(
                report_online_error(&telemetry, 0.0, Method::JoinSession, error),
                Ok(true)
            );
        }
        let events = telemetry.sink().drain(usize::MAX);
        assert_eq!(events.len(), errors.len());
        for (event, (_, [kind, status])) in events.iter().zip(&errors) {
            let text: Vec<&str> = event
                .props
                .iter()
                .map(|p| match p {
                    Prop::Str(s) => s.as_str(),
                    other => panic!("{other:?} in online.error"),
                })
                .collect();
            assert_eq!(text, ["sessions", "join_session", kind, status]);
        }
        // Every status the SDK knows has a declared code.
        for code in 1..=16u32 {
            let code = StatusCode::from_grpc(code).unwrap();
            let error = OnlineError::Status {
                code,
                message: String::new(),
            };
            assert_eq!(
                report_online_error(&telemetry, 0.0, Method::Login, &error),
                Ok(true),
                "{code:?}"
            );
        }
    }
}
