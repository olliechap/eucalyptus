//! The player's side: [`DirectJoin`].

use euc_platform::joining::{JoinNews, JoinTarget};
use euc_platform::{PlatformServices, ServiceError, ServiceRequest};
use euc_transport::{ConnectToken, Key, NetInstant};

use crate::wire::{self, FromServer, Refusal, MAX_PASSWORD_BYTES};

/// How long the whole way in may take.
const WAIT_S: u64 = 30;
/// A token has to be good for this long still when it comes, by the player's own clock.
const LEFT_S: u64 = 5;

/// Why a player is not in.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JoinFailed {
    #[error("{0}")]
    Refused(Refusal),
    /// The player's own store could not do its part.
    #[error("{0}")]
    Store(ServiceError),
    /// The server did not answer. It may be gone, or too busy.
    #[error("the server did not answer")]
    NoAnswer,
    /// The player's clock is ahead of the server's by this many seconds, so the connect token
    /// looks too old. Tell them to set their clock.
    #[error("this computer's clock is {0} seconds ahead of the server's")]
    ClockAhead(u64),
    #[error("a password is at most {MAX_PASSWORD_BYTES} bytes")]
    LongPassword,
    /// The system gave no random numbers.
    #[error("no randomness from the system")]
    NoRandomness,
}

/// Where a [`DirectJoin`] stands after [`DirectJoin::poll`].
#[derive(Debug)]
pub enum JoinStep {
    Waiting,
    /// The server lets the player in: give this to `Endpoint::connect`, now. It comes once.
    ComeIn(Box<ConnectToken>),
    /// It is over; [`DirectJoin::leave`] was done.
    Failed(JoinFailed),
}

enum State {
    /// The store is making the ticket.
    Ticket,
    /// The server has the request.
    Asked,
    /// The player is in, or was told no.
    Over,
}

/// A player's way into one server, and their stay there: it holds the ticket the store gave, so
/// keep it until the player leaves and then call [`Self::leave`].
pub struct DirectJoin {
    target: JoinTarget,
    protocol_id: u64,
    password: String,
    nonce: u64,
    ticket: Option<ServiceRequest>,
    state: State,
    until_s: u64,
    failed: Option<JoinFailed>,
}

impl std::fmt::Debug for DirectJoin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DirectJoin(..)")
    }
}

impl DirectJoin {
    /// Begins to join `target`, which the player picked. `protocol_id` is the one the game's
    /// endpoints use; `password` is empty where none is needed. `now` is the clock the endpoint
    /// is polled with.
    pub fn start(
        store: &mut dyn PlatformServices,
        target: JoinTarget,
        protocol_id: u64,
        password: &str,
        now: NetInstant,
    ) -> Result<Self, JoinFailed> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Err(JoinFailed::LongPassword);
        }
        let nonce = random_u64().ok_or(JoinFailed::NoRandomness)?;
        if store.messages().is_none() {
            let none = ServiceError::Unsupported("messages to servers");
            return Err(JoinFailed::Store(none));
        }
        let ticket = store
            .session_ticket(target.server)
            .map_err(JoinFailed::Store)?;
        Ok(Self {
            target,
            protocol_id,
            password: password.into(),
            nonce,
            ticket: Some(ticket),
            state: State::Ticket,
            until_s: now.as_secs().saturating_add(WAIT_S),
            failed: None,
        })
    }

    /// Pass it every [`JoinNews`] the store's pump gives, until the player is in.
    pub fn news(&mut self, store: &mut dyn PlatformServices, news: &JoinNews) {
        let JoinNews::Ticket { request, result } = news else {
            return;
        };
        if Some(*request) != self.ticket || !matches!(self.state, State::Ticket) {
            return;
        }
        let sent = match (result, store.messages()) {
            (Ok(ticket), Some(messages)) => messages.send_message(
                self.target.server,
                &wire::ask(self.nonce, self.protocol_id, &self.password, ticket),
            ),
            (Err(err), _) => Err(err.clone()),
            (Ok(_), None) => Err(ServiceError::Unsupported("messages to servers")),
        };
        self.password.clear();
        self.state = State::Asked;
        if let Err(err) = sent {
            self.failed = Some(JoinFailed::Store(err));
        }
    }

    /// Looks for the server's answer. Call it once a frame until it is over.
    pub fn poll(&mut self, store: &mut dyn PlatformServices, now: NetInstant) -> JoinStep {
        if matches!(self.state, State::Over) {
            return JoinStep::Waiting;
        }
        let mut failed = self.failed.take();
        let mut came = Vec::new();
        if let Some(messages) = store.messages() {
            messages.take_messages(&mut came);
        }
        for (from, data) in came {
            // Only the server that was asked, and only its answer to this request.
            if from != self.target.server || !matches!(self.state, State::Asked) {
                continue;
            }
            let address = self.target.address.into();
            match wire::read_from_server(&data, self.protocol_id, address) {
                Some(FromServer::ComeIn {
                    nonce,
                    server_s,
                    token,
                }) if nonce == self.nonce => {
                    let now_s = now.as_secs();
                    if now_s.saturating_add(LEFT_S) >= token.public.expires {
                        let ahead = now_s.saturating_sub(server_s);
                        failed = Some(JoinFailed::ClockAhead(ahead));
                        break;
                    }
                    self.state = State::Over;
                    if let Some(messages) = store.messages() {
                        messages.end_messages(self.target.server);
                    }
                    return JoinStep::ComeIn(token);
                }
                Some(FromServer::Refused { nonce, why }) if nonce == self.nonce => {
                    failed = Some(JoinFailed::Refused(why));
                    break;
                }
                _ => {}
            }
        }
        if failed.is_none() && now.as_secs() >= self.until_s {
            failed = Some(JoinFailed::NoAnswer);
        }
        match failed {
            None => JoinStep::Waiting,
            Some(why) => {
                self.leave(store);
                JoinStep::Failed(why)
            }
        }
    }

    /// The server the player is joining or on.
    pub fn target(&self) -> JoinTarget {
        self.target
    }

    /// The player left the server, was sent away, or gave up: the store takes the ticket back.
    /// Doing it twice does nothing.
    pub fn leave(&mut self, store: &mut dyn PlatformServices) {
        self.state = State::Over;
        self.password.clear();
        if let Some(ticket) = self.ticket.take() {
            store.take_back_ticket(ticket);
            if let Some(messages) = store.messages() {
                messages.end_messages(self.target.server);
            }
        }
    }
}

pub(crate) fn random_u64() -> Option<u64> {
    let key = Key::random().ok()?;
    key.0[..8].try_into().ok().map(u64::from_le_bytes)
}
