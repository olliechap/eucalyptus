//! The server's side: [`JoinDesk`].

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

use euc_platform::joining::{
    StoreId, StoreMessages, TicketChecks, TicketRefusal, TicketVerdict, MAX_STORE_MESSAGE,
};
use euc_platform::StoreKind;
use euc_transport::{
    Admission, Admitted, ClientId, Connection, ConnectionId, Endpoint, Key, NetInstant,
    PlayerIdentity, TokenMinter, TransportError, TransportEvents, USER_DATA_BYTES,
};

use crate::client::random_u64;
use crate::wire::{self, Ask, FromPlayer, Refusal, MAX_PASSWORD_BYTES};

/// The first byte of a token's `user_data` made here. Online services write 1
/// (`euc_online::join`), so neither takes the other's.
const USER_DATA_VERSION: u8 = 2;

/// How long the store may take over a ticket.
const CHECK_S: u64 = 15;
/// How long after its token runs out a connection may still come through.
const GRACE_S: u64 = 5;
/// The most tickets being checked at once.
const MOST_CHECKING: usize = 64;
/// Requests one player may make: this many at once, then one every so often.
const ASKS: u32 = 5;
const ASK_EVERY_US: u64 = 5_000_000;
/// The same for everyone together. The rest wait for their next try.
const ALL_ASKS: u32 = 200;
const ALL_ASK_EVERY_US: u64 = 10_000;
/// Wrong passwords one player may send.
const GUESSES: u32 = 5;
const GUESS_EVERY_US: u64 = 60_000_000;
/// The most players whose limits are kept. The one heard from longest ago goes first.
const MOST_VISITORS: usize = 4_096;

/// Who a store's player is, in the form bans and games use.
pub fn identity(store: StoreKind, id: StoreId) -> PlayerIdentity {
    match store {
        StoreKind::Steam => PlayerIdentity::Steam(id.0),
        StoreKind::Local => PlayerIdentity::Local(id.0),
    }
}

/// What a [`JoinDesk`] needs.
#[derive(Clone)]
pub struct DeskDesc {
    /// The one the game's endpoints use.
    pub protocol_id: u64,
    /// The store whose players come.
    pub store: StoreKind,
    /// The most players, those on their way in included.
    pub max_players: usize,
    /// Empty asks for none.
    pub password: String,
    /// How long a token lasts, in seconds: at most the server's `net.token_expiry_s`.
    pub token_s: u64,
    /// How long a connection may be silent, in seconds.
    pub timeout_s: u16,
}

impl std::fmt::Debug for DeskDesc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeskDesc")
            .field("store", &self.store)
            .field("max_players", &self.max_players)
            .field("needs_password", &!self.password.is_empty())
            .finish_non_exhaustive()
    }
}

/// Why a player's stay ended at the desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The store no longer vouches for them.
    Store(TicketRefusal),
    Banned,
    Kicked,
}

/// What [`JoinDesk::pump`] did, for the game's log and metrics. It names nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeskNews {
    /// A token went out.
    LetIn,
    Refused(Refusal),
    /// A player who was in was sent away. The game sees the disconnect as any other.
    SentAway(Left),
}

enum Stay {
    /// The store is checking the ticket.
    Checking {
        nonce: u64,
        until_s: u64,
    },
    /// A token went out for this connection; the place is kept until then.
    Coming {
        client: ClientId,
        until_s: u64,
    },
    In {
        client: ClientId,
    },
}

struct Guest {
    stay: Stay,
    /// Who owns the game, when the store said so.
    owner: StoreId,
}

/// Lets so many through at once, and then one each `every_us`.
#[derive(Clone, Copy, Default)]
struct Limit {
    /// When the last of the places taken is free again.
    free_us: u64,
}

impl Limit {
    /// How long until all places are free. Longer than they can all take means that the clock was
    /// set back: then they are free.
    fn wait(&self, now_us: u64, most: u32, every_us: u64) -> u64 {
        let wait = self.free_us.saturating_sub(now_us);
        if wait > u64::from(most) * every_us {
            0
        } else {
            wait
        }
    }

    fn may(&self, now_us: u64, most: u32, every_us: u64) -> bool {
        self.wait(now_us, most, every_us) <= u64::from(most - 1) * every_us
    }

    fn take(&mut self, now_us: u64, most: u32, every_us: u64) {
        let wait = self.wait(now_us, most, every_us);
        self.free_us = now_us.saturating_add(wait).saturating_add(every_us);
    }
}

#[derive(Clone, Copy, Default)]
struct Visitor {
    asks: Limit,
    guesses: Limit,
    heard_us: u64,
}

/// Lets a store's players into one server: see the [crate]'s note.
///
/// Make the endpoint with [`Self::endpoint_key`] and [`Self::public_address`]. Then, each tick:
/// pump the store, [`Self::pump`], poll the endpoint, [`Self::admit_events`], and only then let
/// the game read the events. Use [`Self::close`] when the server stops.
pub struct JoinDesk {
    desc: DeskDesc,
    key: Key,
    minter: TokenMinter,
    guests: BTreeMap<StoreId, Guest>,
    visitors: BTreeMap<StoreId, Visitor>,
    everyone: Limit,
    banned: BTreeSet<PlayerIdentity>,
    kicked: BTreeSet<PlayerIdentity>,
    admission: Admission,
    came: Vec<(StoreId, Vec<u8>)>,
    verdicts: Vec<TicketVerdict>,
}

impl std::fmt::Debug for JoinDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinDesk")
            .field("guests", &self.guests.len())
            .finish_non_exhaustive()
    }
}

impl JoinDesk {
    /// A desk with a new random key, which never leaves this process.
    pub fn new(desc: DeskDesc) -> Result<Self, TransportError> {
        if desc.password.len() > MAX_PASSWORD_BYTES {
            return Err(TransportError::Config(format!(
                "a password is at most {MAX_PASSWORD_BYTES} bytes"
            )));
        }
        if desc.max_players == 0 || desc.token_s < 2 * GRACE_S {
            return Err(TransportError::Config(
                "a join desk needs room for a player and tokens that last 10 seconds".into(),
            ));
        }
        let key = Key::random()
            .map_err(|_| TransportError::Config("no OS randomness for the token key".into()))?;
        Ok(Self {
            minter: TokenMinter::new(desc.protocol_id, key),
            key,
            desc,
            guests: BTreeMap::new(),
            visitors: BTreeMap::new(),
            everyone: Limit::default(),
            banned: BTreeSet::new(),
            kicked: BTreeSet::new(),
            admission: Admission::default(),
            came: Vec::new(),
            verdicts: Vec::new(),
        })
    }

    /// The key for `EndpointDesc::server`. Never write it anywhere.
    pub fn endpoint_key(&self) -> Key {
        self.key
    }

    /// What `EndpointDesc::public_addrs` has to hold. A server at home does not know the address
    /// players reach it by, so its tokens name this one, which stands for "here": the token's key
    /// is this process's own, so no other server takes them.
    pub fn public_address() -> SocketAddr {
        SocketAddr::from(([0, 0, 0, 0], 1))
    }

    /// Changes the password for the next ones to come. Empty asks for none.
    pub fn set_password(&mut self, password: &str) -> Result<(), TransportError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Err(TransportError::Config(format!(
                "a password is at most {MAX_PASSWORD_BYTES} bytes"
            )));
        }
        self.desc.password = password.into();
        Ok(())
    }

    /// Changes how many may be in. Nobody is sent away.
    pub fn set_max_players(&mut self, most: usize) {
        self.desc.max_players = most.max(1);
    }

    /// Keeps `player` out from now on, and sends them away at the next [`Self::pump`]. A player
    /// who plays a game lent by a banned one is kept out too. The server's operator keeps the
    /// list; this one is gone when the process ends.
    pub fn ban(&mut self, player: PlayerIdentity) {
        self.banned.insert(player);
    }

    pub fn unban(&mut self, player: PlayerIdentity) {
        self.banned.remove(&player);
    }

    pub fn bans(&self) -> impl Iterator<Item = PlayerIdentity> + '_ {
        self.banned.iter().copied()
    }

    /// Players who are in or have their place kept.
    pub fn taken(&self) -> usize {
        self.guests.len()
    }

    /// Sends a player away at the next [`Self::pump`]. They may come back; [`Self::ban`] keeps
    /// them out.
    pub fn kick(&mut self, player: PlayerIdentity) {
        self.kicked.insert(player);
    }

    /// Who is in, with their connections.
    pub fn players(&self) -> impl Iterator<Item = (ConnectionId, PlayerIdentity)> + '_ {
        self.admission.players()
    }

    /// Who an admitted connection is.
    pub fn player(&self, connection: ConnectionId) -> Option<PlayerIdentity> {
        self.admission.player(connection)
    }

    /// Reads requests and the store's answers. Call it after the store's own pump and before the
    /// endpoint is polled, with the clock the endpoint is polled with.
    pub fn pump<S: StoreMessages + TicketChecks>(
        &mut self,
        store: &mut S,
        endpoint: &mut Endpoint,
        now: NetInstant,
        news: &mut Vec<DeskNews>,
    ) {
        let mut verdicts = std::mem::take(&mut self.verdicts);
        store.take_verdicts(&mut verdicts);
        for verdict in verdicts.drain(..) {
            self.verdict(store, endpoint, verdict, now, news);
        }
        self.verdicts = verdicts;

        let mut came = std::mem::take(&mut self.came);
        store.take_messages(&mut came);
        for (from, data) in came.drain(..) {
            self.message(store, endpoint, from, &data, now, news);
        }
        self.came = came;

        self.end_stays(store, endpoint, now, news);
    }

    fn message<S: StoreMessages + TicketChecks>(
        &mut self,
        store: &mut S,
        endpoint: &mut Endpoint,
        from: StoreId,
        data: &[u8],
        now: NetInstant,
        news: &mut Vec<DeskNews>,
    ) {
        if data.len() > MAX_STORE_MESSAGE {
            return;
        }
        // Too many get no answer, so nobody makes this server send more than they did.
        let now_us = now.as_micros();
        if !self.may_ask(from, now_us) {
            return;
        }
        let (nonce, answer) = match wire::read_from_player(data) {
            None => return,
            Some(FromPlayer::OtherVersion { nonce }) => (nonce, Err(Refusal::OtherVersion)),
            Some(FromPlayer::Ask(ask)) => (ask.nonce, self.ask(store, endpoint, from, &ask, now)),
        };
        if let Err(why) = answer {
            self.refuse(store, from, nonce, why, news);
        }
    }

    /// Counts a request against its player's limit and everyone's.
    fn may_ask(&mut self, from: StoreId, now_us: u64) -> bool {
        if !self.everyone.may(now_us, ALL_ASKS, ALL_ASK_EVERY_US) {
            return false;
        }
        if !self.visitors.contains_key(&from) && self.visitors.len() >= MOST_VISITORS {
            let oldest = self.visitors.iter().min_by_key(|(_, v)| v.heard_us);
            if let Some(oldest) = oldest.map(|(id, _)| *id) {
                self.visitors.remove(&oldest);
            }
        }
        let visitor = self.visitors.entry(from).or_default();
        visitor.heard_us = now_us;
        if !visitor.asks.may(now_us, ASKS, ASK_EVERY_US) {
            return false;
        }
        visitor.asks.take(now_us, ASKS, ASK_EVERY_US);
        self.everyone.take(now_us, ALL_ASKS, ALL_ASK_EVERY_US);
        true
    }

    fn ask<S: StoreMessages + TicketChecks>(
        &mut self,
        store: &mut S,
        endpoint: &mut Endpoint,
        from: StoreId,
        ask: &Ask,
        now: NetInstant,
    ) -> Result<(), Refusal> {
        let player = identity(self.desc.store, from);
        if ask.protocol_id != self.desc.protocol_id {
            return Err(Refusal::OtherBuild);
        }
        if self.banned.contains(&player) {
            return Err(Refusal::Banned);
        }
        // A player who comes back takes the place they had.
        let had = self.guests.get(&from);
        if had.is_none() && self.guests.len() >= self.desc.max_players {
            return Err(Refusal::Full);
        }
        if let Some(Guest {
            stay: Stay::Checking { .. },
            ..
        }) = had
        {
            return Err(Refusal::StillLooking);
        }
        self.password(from, &ask.password, now.as_micros())?;
        if !store.can_check() {
            return Err(Refusal::StoreAway);
        }
        let checking = |g: &&Guest| matches!(g.stay, Stay::Checking { .. });
        if self.guests.values().filter(checking).count() >= MOST_CHECKING {
            return Err(Refusal::Busy);
        }
        // The store checks one ticket for a player at a time, and a game that came back gave up
        // the old connection.
        if self.guests.remove(&from).is_some() {
            store.end_ticket(from);
            self.admission.close(endpoint, player);
        }
        store.begin_ticket(from, &ask.ticket.0).map_err(|why| {
            tracing::debug!(%why, "a ticket was refused at once");
            Refusal::NotVouchedFor
        })?;
        let stay = Stay::Checking {
            nonce: ask.nonce,
            until_s: now.as_secs().saturating_add(CHECK_S),
        };
        self.guests.insert(from, Guest { stay, owner: from });
        Ok(())
    }

    /// Checks a password in a time that says nothing of how much of it was right.
    fn password(&mut self, from: StoreId, given: &[u8], now_us: u64) -> Result<(), Refusal> {
        if self.desc.password.is_empty() {
            return Ok(());
        }
        let visitor = self.visitors.entry(from).or_default();
        // Said as "wrong" too, so a guess past the limit learns nothing.
        if !visitor.guesses.may(now_us, GUESSES, GUESS_EVERY_US) {
            return Err(Refusal::WrongPassword);
        }
        if same(given, self.desc.password.as_bytes()) {
            Ok(())
        } else {
            visitor.guesses.take(now_us, GUESSES, GUESS_EVERY_US);
            Err(Refusal::WrongPassword)
        }
    }

    fn verdict<S: StoreMessages + TicketChecks>(
        &mut self,
        store: &mut S,
        endpoint: &mut Endpoint,
        verdict: TicketVerdict,
        now: NetInstant,
        news: &mut Vec<DeskNews>,
    ) {
        let who = verdict.player;
        let Some(guest) = self.guests.get_mut(&who) else {
            return;
        };
        // A refusal may name nobody, and a ban has to keep finding the owner.
        if verdict.result.is_ok() {
            guest.owner = verdict.owner;
        }
        match (&guest.stay, verdict.result) {
            (&Stay::Checking { nonce, .. }, Ok(())) => {
                let owner = identity(self.desc.store, verdict.owner);
                let player = identity(self.desc.store, who);
                let token = if self.banned.contains(&owner) || self.banned.contains(&player) {
                    Err(Refusal::Banned)
                } else {
                    self.token(who, now).map_err(|err| {
                        tracing::warn!(%err, "no connect token could be made");
                        Refusal::Trouble
                    })
                };
                match token {
                    Ok((client, token)) => {
                        let answer = wire::come_in(nonce, now.as_secs(), &token);
                        if let Err(err) = store.send_message(who, &answer) {
                            tracing::debug!(%err, "a player could not be told to come in");
                        }
                        let until_s = token.public.expires.saturating_add(GRACE_S);
                        if let Some(guest) = self.guests.get_mut(&who) {
                            guest.stay = Stay::Coming { client, until_s };
                        }
                        news.push(DeskNews::LetIn);
                    }
                    Err(why) => {
                        self.end(store, endpoint, who);
                        self.refuse(store, who, nonce, why, news);
                    }
                }
            }
            (&Stay::Checking { nonce, .. }, Err(why)) => {
                tracing::debug!(%why, "a ticket was refused");
                self.end(store, endpoint, who);
                let why = match why {
                    TicketRefusal::Unreachable => Refusal::StoreAway,
                    _ => Refusal::NotVouchedFor,
                };
                self.refuse(store, who, nonce, why, news);
            }
            (_, Err(why)) if why.ends_a_stay() => {
                self.end(store, endpoint, who);
                news.push(DeskNews::SentAway(Left::Store(why)));
            }
            _ => {}
        }
    }

    fn token(
        &self,
        who: StoreId,
        now: NetInstant,
    ) -> Result<(ClientId, euc_transport::ConnectToken), TransportError> {
        let client = random_u64()
            .map(ClientId)
            .ok_or_else(|| TransportError::Config("no OS randomness for a client id".into()))?;
        let token = self.minter.mint_random(
            client,
            &[Self::public_address()],
            now.as_secs(),
            self.desc.token_s,
            self.desc.timeout_s,
            user_data(self.desc.store, who),
        )?;
        Ok((client, token))
    }

    /// Ends the stays of players who never came, whom the store never spoke of, who are banned,
    /// or whose connection is gone.
    fn end_stays<S: StoreMessages + TicketChecks>(
        &mut self,
        store: &mut S,
        endpoint: &mut Endpoint,
        now: NetInstant,
        news: &mut Vec<DeskNews>,
    ) {
        let now_s = now.as_secs();
        // Further off than it can ever be: the clock was set back.
        let past = |until_s: u64, most_s| now_s >= until_s || until_s - now_s > most_s;
        let token_s = self.desc.token_s.saturating_add(GRACE_S);
        let mut over = Vec::new();
        for (&who, guest) in &self.guests {
            let player = identity(self.desc.store, who);
            let banned = self.banned.contains(&player)
                || self
                    .banned
                    .contains(&identity(self.desc.store, guest.owner));
            match guest.stay {
                Stay::Checking { nonce, until_s } if past(until_s, CHECK_S) => {
                    over.push((who, Some((nonce, Refusal::StoreAway)), None));
                }
                // A banned one being checked is refused when the store answers.
                Stay::Checking { .. } => {}
                _ if banned => over.push((who, None, Some(DeskNews::SentAway(Left::Banned)))),
                _ if self.kicked.contains(&player) => {
                    over.push((who, None, Some(DeskNews::SentAway(Left::Kicked))));
                }
                Stay::Coming { until_s, .. } if past(until_s, token_s) => {
                    over.push((who, None, None))
                }
                Stay::In { .. } if self.admission.connection(player).is_none() => {
                    over.push((who, None, None));
                }
                _ => {}
            }
        }
        self.kicked.clear();
        for (who, refusal, said) in over {
            self.end(store, endpoint, who);
            if let Some((nonce, why)) = refusal {
                self.refuse(store, who, nonce, why, news);
            }
            news.extend(said);
        }
    }

    fn refuse(
        &self,
        store: &mut impl StoreMessages,
        who: StoreId,
        nonce: u64,
        why: Refusal,
        news: &mut Vec<DeskNews>,
    ) {
        if let Err(err) = store.send_message(who, &wire::refused(nonce, why)) {
            tracing::debug!(%err, "a player could not be told no");
        }
        news.push(DeskNews::Refused(why));
    }

    /// Ends one stay: the store's check, the place and the connection.
    fn end(&mut self, store: &mut impl TicketChecks, endpoint: &mut Endpoint, who: StoreId) {
        if self.guests.remove(&who).is_some() {
            store.end_ticket(who);
            self.admission
                .close(endpoint, identity(self.desc.store, who));
        }
    }

    /// Runs on the events of one `endpoint.poll`, before the game reads them. It lets in the
    /// connections this desk made a token for and removes everything else, as
    /// [`Admission::admit`] says.
    pub fn admit_events(
        &mut self,
        endpoint: &mut Endpoint,
        events: &mut TransportEvents,
    ) -> Admitted<()> {
        let (store, guests) = (self.desc.store, &mut self.guests);
        self.admission
            .admit(endpoint, events, |conn| open(store, guests, conn).ok_or(()))
    }

    /// The server stops: every ticket's check ends. The host says goodbye to the
    /// connections.
    pub fn close(&mut self, store: &mut impl TicketChecks) {
        for who in std::mem::take(&mut self.guests).into_keys() {
            store.end_ticket(who);
        }
    }
}

/// Who a new connection is, when its place is still kept.
fn open(
    store: StoreKind,
    guests: &mut BTreeMap<StoreId, Guest>,
    conn: &Connection,
) -> Option<PlayerIdentity> {
    let who = read_user_data(store, conn.user_data())?;
    let guest = guests.get_mut(&who)?;
    match guest.stay {
        // The token may be older than the last one this player was given.
        Stay::Coming { client, .. } | Stay::In { client } if client == conn.client_id() => {
            guest.stay = Stay::In { client };
            Some(identity(store, who))
        }
        _ => None,
    }
}

fn store_byte(store: StoreKind) -> u8 {
    match store {
        StoreKind::Steam => 1,
        StoreKind::Local => 2,
    }
}

/// version u8, store u8, six zero bytes, id u64, zeros. The token's seal hides and proves it.
fn user_data(store: StoreKind, who: StoreId) -> [u8; USER_DATA_BYTES] {
    let mut out = [0; USER_DATA_BYTES];
    out[0] = USER_DATA_VERSION;
    out[1] = store_byte(store);
    out[8..16].copy_from_slice(&who.0.to_le_bytes());
    out
}

fn read_user_data(store: StoreKind, data: &[u8; USER_DATA_BYTES]) -> Option<StoreId> {
    let id = u64::from_le_bytes(data[8..16].try_into().ok()?);
    (user_data(store, StoreId(id)) == *data).then_some(StoreId(id))
}

/// Whether two texts are the same, in a time that depends only on how long `given` is.
fn same(given: &[u8], want: &[u8]) -> bool {
    let mut diff = usize::from(given.len() != want.len());
    for (i, byte) in given.iter().enumerate() {
        diff |= usize::from(byte ^ want[i % want.len()]);
    }
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_lets_a_few_through_at_once_and_then_one_at_a_time() {
        let mut limit = Limit::default();
        let may = |l: &Limit, us| l.may(us, 3, 1000);
        for _ in 0..3 {
            assert!(may(&limit, 500));
            limit.take(500, 3, 1000);
        }
        assert!(!may(&limit, 500) && !may(&limit, 1499));
        assert!(may(&limit, 1500));
        limit.take(1500, 3, 1000);
        assert!(!may(&limit, 1500));
        assert!(may(&limit, 1_000_000));
        // The clock is set back a long way, and the limit still holds from there.
        limit.take(1_000_000, 3, 1000);
        for _ in 0..3 {
            assert!(may(&limit, 2000));
            limit.take(2000, 3, 1000);
        }
        assert!(!may(&limit, 2000));
    }

    #[test]
    fn a_password_is_the_same_only_when_it_is() {
        assert!(same(b"abc", b"abc"));
        for no in [&b"abd"[..], b"ab", b"abcabc", b""] {
            assert!(!same(no, b"abc"));
        }
    }

    #[test]
    fn the_sealed_part_says_which_store_and_who() {
        let data = user_data(StoreKind::Steam, StoreId(7));
        assert_eq!(read_user_data(StoreKind::Steam, &data), Some(StoreId(7)));
        assert_eq!(read_user_data(StoreKind::Local, &data), None);
        let mut other = data;
        other[200] = 1;
        assert_eq!(read_user_data(StoreKind::Steam, &other), None);
        assert_eq!(
            read_user_data(StoreKind::Steam, &[0; USER_DATA_BYTES]),
            None
        );
    }
}
