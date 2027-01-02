//! A store's players and servers inside one process, for tests and for a developer with no store:
//! [`LocalTown`]. A [`LocalStore`](crate::LocalStore) in a town finds its servers and joins them
//! with the same calls as on a real store. It is no store: a ticket proves nothing outside it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::joining::{
    clean_text, tag_line, JoinTarget, ListedServer, ServerListing, ServerQuery, StoreId,
    StoreMessages, Ticket, TicketChecks, TicketRefusal, TicketVerdict, MAX_LISTED_SERVERS,
    MAX_SERVER_MAP, MAX_SERVER_NAME, MAX_STORE_MESSAGE,
};
use crate::{ServiceError, ServiceRequest};

/// The most messages that wait for one that does not read them.
const MOST_WAITING: usize = 1_024;

#[derive(Default)]
struct Town {
    next_ticket: u64,
    /// Every ticket not taken back: whose it is, and for which server.
    tickets: BTreeMap<u64, (StoreId, StoreId)>,
    inboxes: BTreeMap<StoreId, Vec<(StoreId, Vec<u8>)>>,
    servers: BTreeMap<StoreId, Listed>,
}

struct Listed {
    target: JoinTarget,
    listing: Option<ServerListing>,
    /// Stays: whose, and with which ticket.
    stays: BTreeMap<StoreId, u64>,
    used: BTreeSet<u64>,
    verdicts: Vec<TicketVerdict>,
    reachable: bool,
}

/// Players and servers of one process that find each other. Clones are the same town.
#[derive(Clone, Default)]
pub struct LocalTown(Arc<Mutex<Town>>);

impl std::fmt::Debug for LocalTown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LocalTown(..)")
    }
}

impl LocalTown {
    fn lock(&self) -> MutexGuard<'_, Town> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a server in the town. It is listed once it has a listing.
    pub fn open_server(&self, target: JoinTarget) -> LocalServer {
        self.lock().servers.insert(
            target.server,
            Listed {
                target,
                listing: None,
                stays: BTreeMap::new(),
                used: BTreeSet::new(),
                verdicts: Vec::new(),
                reachable: true,
            },
        );
        LocalServer {
            town: self.clone(),
            id: target.server,
        }
    }

    /// Has the store change its mind about `player`, as a real one does when it bans them.
    pub fn refuse(&self, player: StoreId, why: TicketRefusal) {
        for server in self.lock().servers.values_mut() {
            if server.stays.contains_key(&player) {
                server.verdicts.push(TicketVerdict {
                    player,
                    owner: player,
                    result: Err(why),
                });
            }
        }
    }

    /// Whether servers can reach the store.
    pub fn set_reachable(&self, reachable: bool) {
        for server in self.lock().servers.values_mut() {
            server.reachable = reachable;
        }
    }

    fn send(&self, from: StoreId, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        if data.is_empty() || data.len() > MAX_STORE_MESSAGE {
            return Err(ServiceError::Refused("a message of that size"));
        }
        let mut town = self.lock();
        let inbox = town.inboxes.entry(to).or_default();
        if inbox.len() < MOST_WAITING {
            inbox.push((from, data.to_vec()));
        }
        Ok(())
    }

    fn take(&self, to: StoreId, out: &mut Vec<(StoreId, Vec<u8>)>) {
        if let Some(inbox) = self.lock().inboxes.get_mut(&to) {
            out.append(inbox);
        }
    }
}

/// A player's place in a town, inside their `LocalStore`.
pub(crate) struct Townsman {
    town: LocalTown,
    id: StoreId,
    tickets: Vec<(ServiceRequest, u64)>,
}

impl Townsman {
    pub fn new(town: &LocalTown, id: StoreId) -> Self {
        Self {
            town: town.clone(),
            id,
            tickets: Vec::new(),
        }
    }

    pub fn id(&self) -> StoreId {
        self.id
    }

    pub fn ticket(&mut self, request: ServiceRequest, server: StoreId) -> Ticket {
        let mut town = self.town.lock();
        town.next_ticket += 1;
        let ticket = town.next_ticket;
        town.tickets.insert(ticket, (self.id, server));
        self.tickets.push((request, ticket));
        Ticket(ticket.to_le_bytes().to_vec())
    }

    pub fn take_back(&mut self, request: ServiceRequest) {
        let Some(at) = self.tickets.iter().position(|(r, _)| *r == request) else {
            return;
        };
        let (_, ticket) = self.tickets.remove(at);
        let mut town = self.town.lock();
        town.tickets.remove(&ticket);
        let player = self.id;
        for server in town.servers.values_mut() {
            if server.stays.get(&player) == Some(&ticket) {
                server.verdicts.push(TicketVerdict {
                    player,
                    owner: player,
                    result: Err(TicketRefusal::TakenBack),
                });
            }
        }
    }

    pub fn find(&self, query: &ServerQuery) -> Vec<ListedServer> {
        let town = self.town.lock();
        let servers = town.servers.values().filter_map(Listed::shown);
        servers
            .filter(|s| query.map.as_ref().is_none_or(|map| *map == s.map))
            .filter(|s| query.tags.iter().all(|t| s.tags.contains(t)))
            .filter(|s| !query.without_tags.iter().any(|t| s.tags.contains(t)))
            .filter(|s| !query.not_full || s.players < s.max_players)
            .filter(|s| !query.not_empty || s.players > 0)
            .take(MAX_LISTED_SERVERS)
            .collect()
    }
}

/// A player who is gone takes every ticket back.
impl Drop for Townsman {
    fn drop(&mut self) {
        while let Some(&(request, _)) = self.tickets.last() {
            self.take_back(request);
        }
    }
}

impl StoreMessages for Townsman {
    fn send_message(&mut self, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        self.town.send(self.id, to, data)
    }

    fn take_messages(&mut self, out: &mut Vec<(StoreId, Vec<u8>)>) {
        self.town.take(self.id, out);
    }
}

impl Listed {
    fn shown(&self) -> Option<ListedServer> {
        let listing = self.listing.as_ref()?;
        Some(ListedServer {
            server: self.target,
            name: clean_text(&listing.name, MAX_SERVER_NAME),
            map: clean_text(&listing.map, MAX_SERVER_MAP),
            description: String::new(),
            players: self.stays.len() as u32 + listing.bots,
            max_players: listing.max_players,
            bots: listing.bots,
            password: listing.password,
            tags: listing.tags.clone(),
            ping: Duration::ZERO,
        })
    }
}

/// A server in a [`LocalTown`]: the same two traits a store's server has. Dropping it takes it
/// off the list.
#[derive(Debug)]
pub struct LocalServer {
    town: LocalTown,
    id: StoreId,
}

impl LocalServer {
    pub fn id(&self) -> StoreId {
        self.id
    }

    /// Lists the server, or takes it off the list.
    pub fn set_listing(&mut self, listing: Option<&ServerListing>) -> Result<(), ServiceError> {
        if let Some(listing) = listing {
            tag_line(&listing.tags)?;
        }
        if let Some(server) = self.town.lock().servers.get_mut(&self.id) {
            server.listing = listing.cloned();
        }
        Ok(())
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.town.lock().servers.remove(&self.id);
    }
}

impl StoreMessages for LocalServer {
    fn send_message(&mut self, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        self.town.send(self.id, to, data)
    }

    fn take_messages(&mut self, out: &mut Vec<(StoreId, Vec<u8>)>) {
        self.town.take(self.id, out);
    }
}

impl TicketChecks for LocalServer {
    fn can_check(&self) -> bool {
        let town = self.town.lock();
        town.servers.get(&self.id).is_some_and(|s| s.reachable)
    }

    fn begin_ticket(&mut self, player: StoreId, ticket: &[u8]) -> Result<(), TicketRefusal> {
        let ticket = ticket
            .try_into()
            .map(u64::from_le_bytes)
            .map_err(|_| TicketRefusal::Invalid)?;
        let mut town = self.town.lock();
        let found = town.tickets.get(&ticket).copied();
        let server = town
            .servers
            .get_mut(&self.id)
            .ok_or(TicketRefusal::Unreachable)?;
        let result = match found {
            None => Err(TicketRefusal::Invalid),
            Some((whose, _)) if whose != player => Err(TicketRefusal::Invalid),
            Some((_, place)) if place != self.id => Err(TicketRefusal::WrongPlace),
            Some(_) if !server.used.insert(ticket) => Err(TicketRefusal::Used),
            Some(_) => Ok(()),
        };
        // As a real store, it looks at the ticket's form at once and says the rest later.
        server.stays.insert(player, ticket);
        server.verdicts.push(TicketVerdict {
            player,
            owner: player,
            result,
        });
        Ok(())
    }

    fn end_ticket(&mut self, player: StoreId) {
        if let Some(server) = self.town.lock().servers.get_mut(&self.id) {
            server.stays.remove(&player);
        }
    }

    fn take_verdicts(&mut self, out: &mut Vec<TicketVerdict>) {
        if let Some(server) = self.town.lock().servers.get_mut(&self.id) {
            out.append(&mut server.verdicts);
        }
    }
}
