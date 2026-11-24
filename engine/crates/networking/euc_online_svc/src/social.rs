//! The `Parties` and `Social` services (ONLN-03): the generated traits over the shared rules
//! in [`euc_online::social`], which the fake follows too, run under the store's one lock.
//! Every call needs a live caller: the authenticator in front refuses one without a token
//! before its body is decoded, and the store refuses one deleted since. Status messages are
//! the rules' fixed texts and never name an account, a party or which rule failed. Nothing
//! here logs or emits telemetry: no audit line, `tracing` event or metric names a counterparty
//! or a presence, because logs are outside export and erasure.

use std::sync::Arc;

use euc_online::social::{Social, SocialError, BAD_ID, BAD_PRESENCE};
use euc_online::{id128_from_wire, id128_to_wire, wire, AccountId, PartyId, Presence};
use tonic::{Request, Response, Status};

use crate::service::{caller, charged, store_status, Clock};
use crate::store::{Directory, SocialStore};
use crate::wire::parties_server::Parties;
use crate::wire::social_server::Social as SocialTrait;

pub use euc_online::social::{
    INVITE_BURST, INVITE_LIFE_S, INVITE_REFILL_S, MAX_BLOCKED, MAX_PARTY_INVITES,
    MAX_PENDING_INVITES, MAX_PRESENCE_QUERY, PARTY_IDLE_S, PRESENCE_TTL_S,
};

/// The setting the party cap is read from, by key.
pub const PARTY_CAP_KEY: &str = "online.party_cap";
/// How often the binary sweeps expired social records.
pub const SWEEP_S: u64 = 30;

/// The parties service's configuration, read from the game's resolved settings by key
/// (transport's `TransportConfig::from_settings` pattern). `online.party_cap` is not live
/// until ONLN-05 hands deployed services the game's settings; `--party-cap` feeds the reader
/// for dev runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartiesConfig {
    pub party_cap: u32,
}

impl Default for PartiesConfig {
    fn default() -> Self {
        Self {
            party_cap: euc_online::social::DEFAULT_PARTY_CAP,
        }
    }
}

impl PartiesConfig {
    /// Reads [`PARTY_CAP_KEY`] through `get`; a missing or out-of-range value is the declared
    /// default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        let range = euc_online::social::PARTY_CAP_RANGE;
        let party_cap = get(PARTY_CAP_KEY)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| range.contains(v))
            .unwrap_or(euc_online::social::DEFAULT_PARTY_CAP);
        Self { party_cap }
    }
}

fn social_status(err: SocialError) -> Status {
    Status::new(tonic::Code::from(err.code() as i32), err.message())
}

fn id_arg(bytes: &[u8]) -> Result<u128, Status> {
    id128_from_wire(bytes, "id").map_err(|_| Status::invalid_argument(BAD_ID))
}

/// Parties and the social graph over one store.
#[derive(Clone)]
pub struct SocialService {
    store: Arc<dyn SocialStore>,
    clock: Arc<dyn Clock>,
}

impl SocialService {
    pub fn new(store: Arc<dyn SocialStore>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    /// Runs one rule for `caller` under the store's lock, at the clock's time.
    fn run<R>(
        &self,
        caller: AccountId,
        f: impl FnOnce(&mut Social, &dyn Directory, u64) -> Result<R, SocialError>,
    ) -> Result<R, Status> {
        let now_s = self.clock.now_s();
        let mut f = Some(f);
        let mut out = None;
        self.store
            .social(caller, &mut |social, dir| {
                if let Some(f) = f.take() {
                    out = Some(f(social, dir, now_s));
                }
            })
            .map_err(store_status)?;
        out.ok_or_else(|| Status::internal("internal error"))?
            .map_err(social_status)
    }
}

#[tonic::async_trait]
impl Parties for SocialService {
    async fn create_party(
        &self,
        request: Request<wire::CreatePartyRequest>,
    ) -> Result<Response<wire::CreatePartyResponse>, Status> {
        let caller = caller(&request)?;
        let mut id = [0u8; 16];
        // Ids and keys are secret randomness by design; a service has no tick.
        #[allow(clippy::disallowed_methods)]
        getrandom::fill(&mut id).map_err(|_| Status::internal("internal error"))?;
        let id = PartyId(u128::from_le_bytes(id));
        let party = self.run(caller, |s, _, now| s.create_party(caller, id, now))?;
        Ok(Response::new(wire::CreatePartyResponse {
            party: id128_to_wire(party.id.0),
        }))
    }

    async fn get_party(
        &self,
        request: Request<wire::GetPartyRequest>,
    ) -> Result<Response<wire::GetPartyResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        let party = self.run(caller, |s, dir, now| {
            if !charged {
                s.charge_read(caller, now)?;
            }
            s.party(caller, now).map(|p| p.with_names(|a| dir.name(a)))
        })?;
        Ok(Response::new(wire::GetPartyResponse {
            party: Some((&party).into()),
        }))
    }

    async fn invite_to_party(
        &self,
        request: Request<wire::InviteToPartyRequest>,
    ) -> Result<Response<wire::InviteToPartyResponse>, Status> {
        let caller = caller(&request)?;
        let invitee = AccountId(id_arg(&request.get_ref().account)?);
        self.run(caller, |s, dir, now| {
            s.invite(caller, invitee, dir.exists(invitee), now)
        })?;
        Ok(Response::new(wire::InviteToPartyResponse {}))
    }

    async fn list_invites(
        &self,
        request: Request<wire::ListInvitesRequest>,
    ) -> Result<Response<wire::ListInvitesResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        let invites = self.run(caller, |s, dir, now| {
            if !charged {
                s.charge_read(caller, now)?;
            }
            Ok(s.invites(caller, now)
                .iter()
                .map(|i| wire::PartyInvite::from(&i.with_name(|a| dir.name(a))))
                .collect())
        })?;
        Ok(Response::new(wire::ListInvitesResponse { invites }))
    }

    async fn accept_invite(
        &self,
        request: Request<wire::AcceptInviteRequest>,
    ) -> Result<Response<wire::AcceptInviteResponse>, Status> {
        let caller = caller(&request)?;
        let party = PartyId(id_arg(&request.get_ref().party)?);
        let party = self.run(caller, |s, dir, now| {
            s.accept(caller, party, now)
                .map(|p| p.with_names(|a| dir.name(a)))
        })?;
        Ok(Response::new(wire::AcceptInviteResponse {
            party: Some((&party).into()),
        }))
    }

    async fn decline_invite(
        &self,
        request: Request<wire::DeclineInviteRequest>,
    ) -> Result<Response<wire::DeclineInviteResponse>, Status> {
        let caller = caller(&request)?;
        let party = PartyId(id_arg(&request.get_ref().party)?);
        self.run(caller, |s, _, now| {
            s.decline(caller, party, now);
            Ok(())
        })?;
        Ok(Response::new(wire::DeclineInviteResponse {}))
    }

    async fn leave_party(
        &self,
        request: Request<wire::LeavePartyRequest>,
    ) -> Result<Response<wire::LeavePartyResponse>, Status> {
        let caller = caller(&request)?;
        self.run(caller, |s, _, now| {
            s.leave(caller, now);
            Ok(())
        })?;
        Ok(Response::new(wire::LeavePartyResponse {}))
    }

    async fn kick_member(
        &self,
        request: Request<wire::KickMemberRequest>,
    ) -> Result<Response<wire::KickMemberResponse>, Status> {
        let caller = caller(&request)?;
        let member = AccountId(id_arg(&request.get_ref().account)?);
        self.run(caller, |s, _, now| s.kick(caller, member, now))?;
        Ok(Response::new(wire::KickMemberResponse {}))
    }
}

#[tonic::async_trait]
impl SocialTrait for SocialService {
    async fn set_presence(
        &self,
        request: Request<wire::SetPresenceRequest>,
    ) -> Result<Response<wire::SetPresenceResponse>, Status> {
        let caller = caller(&request)?;
        let presence = request
            .get_ref()
            .presence
            .as_ref()
            .and_then(|p| Presence::from_wire_strict(p).ok())
            .ok_or_else(|| Status::invalid_argument(BAD_PRESENCE))?;
        let expires_at_s =
            self.run(
                caller,
                |s, _, now| Ok(s.set_presence(caller, presence, now)),
            )?;
        Ok(Response::new(wire::SetPresenceResponse { expires_at_s }))
    }

    async fn get_presence(
        &self,
        request: Request<wire::GetPresenceRequest>,
    ) -> Result<Response<wire::GetPresenceResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        // The read is charged before the ids are checked, so a bad id costs a read too.
        let accounts = request
            .get_ref()
            .accounts
            .iter()
            .map(|a| id_arg(a).map(AccountId))
            .collect::<Result<Vec<_>, _>>();
        let presence = self.run(caller, |s, _, now| {
            if !charged {
                s.charge_read(caller, now)?;
            }
            match &accounts {
                Ok(accounts) => s.presence(caller, accounts, now).map(Some),
                Err(_) => Ok(None),
            }
        })?;
        let accounts = accounts?;
        let presence = presence.ok_or_else(|| Status::internal("internal error"))?;
        Ok(Response::new(wire::GetPresenceResponse {
            presences: accounts
                .iter()
                .zip(presence)
                .map(|(a, p)| wire::AccountPresence {
                    account: id128_to_wire(a.0),
                    presence: Some(p.into()),
                })
                .collect(),
        }))
    }

    async fn block(
        &self,
        request: Request<wire::BlockRequest>,
    ) -> Result<Response<wire::BlockResponse>, Status> {
        let caller = caller(&request)?;
        let account = AccountId(id_arg(&request.get_ref().account)?);
        self.run(caller, |s, _, now| s.block(caller, account, now))?;
        Ok(Response::new(wire::BlockResponse {}))
    }

    async fn unblock(
        &self,
        request: Request<wire::UnblockRequest>,
    ) -> Result<Response<wire::UnblockResponse>, Status> {
        let caller = caller(&request)?;
        let account = AccountId(id_arg(&request.get_ref().account)?);
        self.run(caller, |s, _, now| {
            s.unblock(caller, account, now);
            Ok(())
        })?;
        Ok(Response::new(wire::UnblockResponse {}))
    }

    async fn list_blocked(
        &self,
        request: Request<wire::ListBlockedRequest>,
    ) -> Result<Response<wire::ListBlockedResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        let blocked = self.run(caller, |s, _, now| {
            if !charged {
                s.charge_read(caller, now)?;
            }
            Ok(s.blocked(caller, now))
        })?;
        Ok(Response::new(wire::ListBlockedResponse {
            blocked: blocked.iter().map(Into::into).collect(),
        }))
    }
}
