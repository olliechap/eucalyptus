//! How a player finds others on Steam: tickets, presence, lobbies, invites and the list of
//! servers (PLAT-47, PLAT-55). [`SteamStore`](super::SteamStore) owns one [`Finding`].

use std::ffi::{c_char, c_void, CStr, CString};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use super::flat::{at, functions, text, Answer, CBool, Fields, Identity, This, RESULT_OK};
use crate::joining::{
    clean_text, tag_line, JoinAsk, JoinNews, JoinTarget, ListedServer, LobbyKind, LobbyRefusal,
    ServerQuery, ServerScope, StoreId, Ticket, MAX_LISTED_SERVERS, MAX_LOBBY_MEMBERS,
    MAX_SERVER_MAP, MAX_SERVER_NAME, MAX_SERVER_TAGS, MAX_TICKET_BYTES,
};
use crate::services::{ServiceError, ServiceEvent, ServiceRequest};

/// `k_cchMaxRichPresenceValueLength` less its ending zero (unverified).
pub const MAX_PRESENCE: usize = 255;
/// How long Steam may take over a ticket.
const TICKET_WAIT: Duration = Duration::from_secs(20);
/// How often the search for servers is looked at, and the longest it may go on.
const LOOK_EVERY: Duration = Duration::from_millis(250);
const SEARCH_FOR: Duration = Duration::from_secs(30);
/// A search that says it has ended before this, with nothing found, may not have begun.
const SEARCH_BEGINS: Duration = Duration::from_secs(2);
/// The most lobbies one search gives.
const MAX_LOBBIES: u32 = 50;

/// Where each field lies in Steam's answers.
mod layout {
    use super::at;

    pub const TICKET_READY: i32 = 163;
    pub const TOKEN_READY: i32 = 168;
    pub const LOBBY_ASKED: i32 = 333;
    pub const SERVER_ASKED: i32 = 337;
    pub const LOBBY_ENTERED: i32 = 504;
    pub const LOBBY_DATA: i32 = 505;
    pub const LOBBY_PLAYERS: i32 = 506;
    pub const LOBBY_SERVER: i32 = 509;
    pub const LOBBIES: i32 = 510;
    pub const LOBBY_MADE: i32 = 513;

    /// `GetTicketForWebApiResponse_t`: ticket u32, result i32, length i32, 2,560 bytes.
    pub const TOKEN_LEN: usize = 8;
    pub const TOKEN_BYTES: usize = 12;
    pub const TOKEN_MOST: usize = 2560;

    /// `GameRichPresenceJoinRequested_t`: friend u64, text of 256.
    pub const ASKED_LINE: usize = 8;
    pub const ASKED_LINE_LEN: usize = 256;

    /// `LobbyEnter_t`: lobby u64, permissions u32, locked u8, response u32.
    pub const ENTERED_RESPONSE: usize = at(13, 4);
    pub const ENTERED_SIZE: usize = at(ENTERED_RESPONSE + 4, 8);

    /// `LobbyGameCreated_t`: lobby u64, server u64, ip u32, port u16.
    pub const SERVER_ID: usize = 8;
    pub const SERVER_IP: usize = 16;
    pub const SERVER_PORT: usize = 20;

    /// `LobbyMatchList_t`: count u32.
    pub const LOBBIES_SIZE: usize = 4;

    /// `LobbyCreated_t`: result i32, lobby u64.
    pub const MADE_LOBBY: usize = at(4, 8);
    pub const MADE_SIZE: usize = MADE_LOBBY + 8;

    /// `gameserveritem_t`, whose numbers all lie at offsets their own size divides, and whose id
    /// Steam packs tighter than a number, so no packing moves them: game port u16, query port u16, ip u32, ping i32, answered u8, skip u8, folder
    /// 32, map 32, description 64, app u32, players i32, most i32, bots i32, password u8, secure
    /// u8, last played u32, version i32, name 64, tags 128, id u64.
    pub const ITEM_PORT: usize = 0;
    pub const ITEM_IP: usize = 4;
    pub const ITEM_PING: usize = 8;
    pub const ITEM_ANSWERED: usize = 12;
    pub const ITEM_MAP: usize = 46;
    pub const ITEM_DESCRIPTION: usize = 78;
    pub const ITEM_APP: usize = 144;
    pub const ITEM_PLAYERS: usize = 148;
    pub const ITEM_MOST: usize = 152;
    pub const ITEM_BOTS: usize = 156;
    pub const ITEM_PASSWORD: usize = 160;
    pub const ITEM_NAME: usize = 172;
    pub const ITEM_TAGS: usize = 236;
    pub const ITEM_ID: usize = 364;
    pub const ITEM_SIZE: usize = 372;

    const _: () = assert!(ENTERED_RESPONSE == 16);
    const _: () = assert!(
        MADE_SIZE
            == if super::super::flat::PACK == 8 {
                16
            } else {
                12
            }
    );
}

/// An address as Steam keeps it: a number with the first part highest.
fn address(ip: u32, port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::from(ip), port)
}

/// A callback about finding, read.
pub enum News {
    TicketReady { ticket: u32, ok: bool },
    TokenReady { ticket: u32, token: Option<Vec<u8>> },
    Say(JoinNews),
}

pub fn decode(id: i32, f: Fields) -> Option<News> {
    let lobby = || f.u64(0).filter(|&l| l != 0).map(StoreId);
    Some(match id {
        layout::TICKET_READY => News::TicketReady {
            ticket: f.u32(0)?,
            ok: f.i32(4)? == RESULT_OK,
        },
        layout::TOKEN_READY => {
            let len = usize::try_from(f.i32(layout::TOKEN_LEN)?).ok();
            let bytes = len
                .filter(|&len| (1..=layout::TOKEN_MOST).contains(&len))
                .and_then(|len| f.0.get(layout::TOKEN_BYTES..layout::TOKEN_BYTES + len));
            News::TokenReady {
                ticket: f.u32(0)?,
                token: bytes
                    .filter(|_| f.i32(4) == Some(RESULT_OK))
                    .map(<[u8]>::to_vec),
            }
        }
        layout::LOBBY_ASKED => News::Say(JoinNews::JoinAsked(JoinAsk::Lobby(lobby()?))),
        layout::SERVER_ASKED => {
            let line = f.text(layout::ASKED_LINE, layout::ASKED_LINE_LEN)?;
            News::Say(JoinNews::JoinAsked(JoinAsk::from_args(line.split(' '))?))
        }
        layout::LOBBY_DATA | layout::LOBBY_PLAYERS => News::Say(JoinNews::LobbyChanged(lobby()?)),
        layout::LOBBY_SERVER => {
            let server = JoinTarget {
                server: StoreId(f.u64(layout::SERVER_ID)?),
                address: address(f.u32(layout::SERVER_IP)?, f.u16(layout::SERVER_PORT)?),
            };
            if !server.can_be_joined() {
                return None;
            }
            News::Say(JoinNews::LobbyServer {
                lobby: lobby()?,
                server,
            })
        }
        _ => return None,
    })
}

/// A question about lobbies that Steam answers later.
pub enum Ask {
    Make { request: ServiceRequest },
    Enter { request: ServiceRequest },
    Find { request: ServiceRequest },
}

impl Ask {
    /// The callback id and size of the answer.
    pub fn answer(&self) -> (i32, usize) {
        match self {
            Ask::Make { .. } => (layout::LOBBY_MADE, layout::MADE_SIZE),
            Ask::Enter { .. } => (layout::LOBBY_ENTERED, layout::ENTERED_SIZE),
            Ask::Find { .. } => (layout::LOBBIES, layout::LOBBIES_SIZE),
        }
    }

    pub fn failed(self, err: ServiceError) -> ServiceEvent {
        ServiceEvent::Join(match self {
            Ask::Make { request } | Ask::Enter { request } => JoinNews::LobbyEntered {
                request,
                result: Err(err),
            },
            Ask::Find { request } => JoinNews::Lobbies {
                request,
                result: Err(err),
            },
        })
    }

    pub fn answered(self, answer: &Answer, api: &FindingApi) -> ServiceEvent {
        let (request, lobby, refusal) = match self {
            Ask::Make { request } => (
                request,
                answer.u64_at(layout::MADE_LOBBY),
                (answer.i32_at(0) != RESULT_OK).then_some(LobbyRefusal::Failed),
            ),
            Ask::Enter { request } => (
                request,
                answer.u64_at(0),
                refusal(answer.i32_at(layout::ENTERED_RESPONSE)),
            ),
            Ask::Find { request } => {
                let count = u32::try_from(answer.i32_at(0)).unwrap_or(0);
                return ServiceEvent::Join(JoinNews::Lobbies {
                    request,
                    result: Ok(api.found_lobbies(count.min(MAX_LOBBIES))),
                });
            }
        };
        ServiceEvent::Join(JoinNews::LobbyEntered {
            request,
            result: match refusal {
                None if lobby != 0 => Ok(StoreId(lobby)),
                None => Err(ServiceError::Lobby(LobbyRefusal::Failed)),
                Some(refusal) => Err(ServiceError::Lobby(refusal)),
            },
        })
    }
}

/// `EChatRoomEnterResponse`.
fn refusal(response: i32) -> Option<LobbyRefusal> {
    Some(match response {
        1 => return None,
        2 => LobbyRefusal::Gone,
        4 => LobbyRefusal::Full,
        3 | 6..=11 => LobbyRefusal::NotAllowed,
        15 => LobbyRefusal::TooManyTries,
        _ => LobbyRefusal::Failed,
    })
}

/// A ticket Steam gave, kept until the player leaves.
struct Held {
    request: ServiceRequest,
    ticket: u32,
    /// What the game is still waiting for, and until when. A session ticket's bytes come before
    /// Steam says they can be used; a token's come with its answer.
    waits: Option<(Vec<u8>, Instant)>,
}

struct Search {
    request: ServiceRequest,
    list: ServerList,
    began: Instant,
    look: Instant,
    /// Which places of the list were handed over.
    given: Vec<bool>,
}

/// What [`SteamStore`](super::SteamStore) keeps about finding.
pub struct Finding {
    app: u32,
    held: Vec<Held>,
    search: Option<Search>,
}

impl Finding {
    pub fn new(app: u32, api: &FindingApi, events: &mut Vec<ServiceEvent>) -> Self {
        // An invite accepted while the game was closed started it, with the lobby or the server
        // on its command line.
        let line = api.launch_line();
        if let Some(ask) = JoinAsk::from_args(line.split(' ')) {
            events.push(ServiceEvent::Join(JoinNews::JoinAsked(ask)));
        }
        Self {
            app,
            held: Vec::new(),
            search: None,
        }
    }

    pub fn ticket(
        &mut self,
        api: &FindingApi,
        request: ServiceRequest,
        server: &Identity,
        now: Instant,
    ) -> Result<(), ServiceError> {
        let (ticket, bytes) = api
            .ticket(server)
            .ok_or(ServiceError::Refused("a session ticket"))?;
        self.hold(request, ticket, bytes, now);
        Ok(())
    }

    pub fn token(
        &mut self,
        api: &FindingApi,
        request: ServiceRequest,
        service: &CStr,
        now: Instant,
    ) -> Result<(), ServiceError> {
        match api.token(service) {
            0 => Err(ServiceError::Refused("a sign-in token")),
            ticket => {
                self.hold(request, ticket, Vec::new(), now);
                Ok(())
            }
        }
    }

    fn hold(&mut self, request: ServiceRequest, ticket: u32, bytes: Vec<u8>, now: Instant) {
        self.held.push(Held {
            request,
            ticket,
            waits: Some((bytes, now + TICKET_WAIT)),
        });
    }

    pub fn take_back(&mut self, api: &FindingApi, request: ServiceRequest) {
        self.held.retain(|held| {
            if held.request == request {
                api.cancel_ticket(held.ticket);
            }
            held.request != request
        });
    }

    pub fn news(&mut self, news: News, api: &FindingApi, out: &mut Vec<ServiceEvent>) {
        let (ticket, bytes) = match news {
            News::Say(news) => {
                out.push(ServiceEvent::Join(news));
                return;
            }
            News::TicketReady { ticket, ok } => (ticket, ok.then_some(None)),
            News::TokenReady { ticket, token } => (ticket, token.map(Some)),
        };
        let Some(held) = self.held.iter_mut().find(|h| h.ticket == ticket) else {
            return;
        };
        let Some((kept, _)) = held.waits.take() else {
            return;
        };
        let request = held.request;
        // A token's answer that comes as a ticket's has no bytes, and is no token.
        let result = bytes
            .map(|came| Ticket(came.unwrap_or(kept)))
            .filter(|ticket| !ticket.0.is_empty())
            .ok_or(ServiceError::Refused("the ticket"));
        if result.is_err() {
            self.take_back(api, request);
        }
        out.push(ServiceEvent::Join(JoinNews::Ticket { request, result }));
    }

    pub fn pump(&mut self, api: &FindingApi, now: Instant, out: &mut Vec<ServiceEvent>) {
        let late = |h: &Held| h.waits.as_ref().is_some_and(|(_, until)| now >= *until);
        while let Some(held) = self.held.iter().find(|h| late(h)) {
            let request = held.request;
            self.take_back(api, request);
            out.push(ServiceEvent::Join(JoinNews::Ticket {
                request,
                result: Err(ServiceError::Refused("the ticket; Steam did not answer")),
            }));
        }
        self.look(api, now, out);
    }

    pub fn find_servers(
        &mut self,
        api: &FindingApi,
        request: ServiceRequest,
        query: &ServerQuery,
        now: Instant,
    ) -> Result<(), ServiceError> {
        self.end_search(api);
        let filters = filters(query)?;
        let list = api
            .list_servers(self.app, query.scope, &filters)
            .ok_or(ServiceError::Refused("the search for servers"))?;
        self.search = Some(Search {
            request,
            list,
            began: now,
            look: now,
            given: Vec::new(),
        });
        Ok(())
    }

    /// Hands over the servers that answered since the last look.
    fn look(&mut self, api: &FindingApi, now: Instant, out: &mut Vec<ServiceEvent>) {
        let Some(search) = &mut self.search else {
            return;
        };
        if now < search.look {
            return;
        }
        search.look = now + LOOK_EVERY;
        let went_on = now.saturating_duration_since(search.began);
        // Asked before the list is read, so what came in between is read next time.
        let going = api.is_searching(&search.list);
        let count = api.servers_found(&search.list).min(MAX_LISTED_SERVERS);
        search.given.resize(count.max(search.given.len()), false);
        let mut found = Vec::new();
        for place in 0..count {
            if !search.given[place]
                && let Some(server) = api.server(&search.list, place)
            {
                search.given[place] = true;
                // One that is no server of this game, or has no address, is passed over.
                found.extend(read_server(self.app, &server));
            }
        }
        let done = went_on >= SEARCH_FOR
            || count == MAX_LISTED_SERVERS
            || (!going && (count > 0 || went_on >= SEARCH_BEGINS));
        if done || !found.is_empty() {
            out.push(ServiceEvent::Join(JoinNews::Servers {
                request: search.request,
                found,
                done,
            }));
        }
        if done {
            self.end_search(api);
        }
    }

    fn end_search(&mut self, api: &FindingApi) {
        if let Some(search) = self.search.take() {
            api.end_list(search.list);
        }
    }

    /// Before Steam is shut down.
    pub fn end(&mut self, api: &FindingApi) {
        self.end_search(api);
        for held in self.held.drain(..) {
            api.cancel_ticket(held.ticket);
        }
    }
}

/// Steam's filters for a query, each a key and a value.
fn filters(query: &ServerQuery) -> Result<Vec<(&'static str, String)>, ServiceError> {
    let mut out = Vec::new();
    if let Some(map) = &query.map {
        let clean = clean_text(map, MAX_SERVER_MAP);
        if clean != *map || clean.is_empty() {
            return Err(ServiceError::BadName(map.clone()));
        }
        out.push(("map", clean));
    }
    if !query.tags.is_empty() {
        out.push(("gametagsand", tag_line(&query.tags)?));
    }
    if !query.without_tags.is_empty() {
        out.push(("gametagsnor", tag_line(&query.without_tags)?));
    }
    for (key, on) in [("notfull", query.not_full), ("hasplayers", query.not_empty)] {
        if on {
            out.push((key, "1".into()));
        }
    }
    Ok(out)
}

fn read_server(app: u32, item: &[u8; layout::ITEM_SIZE]) -> Option<ListedServer> {
    let f = Fields(item);
    let number = |at| u32::try_from(f.i32(at).unwrap_or(0)).unwrap_or(0);
    let line = |at, field, most| Some(clean_text(&f.text(at, field)?, most));
    let server = JoinTarget {
        server: StoreId(f.u64(layout::ITEM_ID)?),
        address: address(f.u32(layout::ITEM_IP)?, f.u16(layout::ITEM_PORT)?),
    };
    if f.u32(layout::ITEM_APP)? != app || !server.can_be_joined() {
        return None;
    }
    Some(ListedServer {
        server,
        name: line(layout::ITEM_NAME, 64, MAX_SERVER_NAME)?,
        map: line(layout::ITEM_MAP, 32, MAX_SERVER_MAP)?,
        description: line(layout::ITEM_DESCRIPTION, 64, MAX_SERVER_NAME)?,
        players: number(layout::ITEM_PLAYERS),
        max_players: number(layout::ITEM_MOST),
        bots: number(layout::ITEM_BOTS),
        password: f.u8(layout::ITEM_PASSWORD)? != 0,
        tags: line(layout::ITEM_TAGS, 128, MAX_SERVER_TAGS)?
            .split(',')
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect(),
        ping: Duration::from_millis(number(layout::ITEM_PING).into()),
    })
}

functions! {
    FindingFunctions:
    matchmaking = "SteamAPI_SteamMatchmaking_v009": fn() -> This;
    servers = "SteamAPI_SteamMatchmakingServers_v002": fn() -> This;
    apps = "SteamAPI_SteamApps_v009": fn() -> This;
    messages = "SteamAPI_SteamNetworkingMessages_SteamAPI_v002": fn() -> This;
    ticket = "SteamAPI_ISteamUser_GetAuthSessionTicket":
        fn(This, *mut c_void, i32, *mut u32, *const Identity) -> u32;
    token = "SteamAPI_ISteamUser_GetAuthTicketForWebApi": fn(This, *const c_char) -> u32;
    cancel_ticket = "SteamAPI_ISteamUser_CancelAuthTicket": fn(This, u32);
    has_add_on = "SteamAPI_ISteamApps_BIsDlcInstalled": fn(This, u32) -> CBool;
    launch_line = "SteamAPI_ISteamApps_GetLaunchCommandLine": fn(This, *mut c_char, i32) -> i32;
    presence = "SteamAPI_ISteamFriends_SetRichPresence":
        fn(This, *const c_char, *const c_char) -> CBool;
    invite = "SteamAPI_ISteamFriends_ActivateGameOverlayInviteDialog": fn(This, u64);
    make_lobby = "SteamAPI_ISteamMatchmaking_CreateLobby": fn(This, i32, i32) -> u64;
    join_lobby = "SteamAPI_ISteamMatchmaking_JoinLobby": fn(This, u64) -> u64;
    leave_lobby = "SteamAPI_ISteamMatchmaking_LeaveLobby": fn(This, u64);
    lobby_text_filter = "SteamAPI_ISteamMatchmaking_AddRequestLobbyListStringFilter":
        fn(This, *const c_char, *const c_char, i32);
    lobby_places_filter = "SteamAPI_ISteamMatchmaking_AddRequestLobbyListFilterSlotsAvailable":
        fn(This, i32);
    lobby_count_filter = "SteamAPI_ISteamMatchmaking_AddRequestLobbyListResultCountFilter":
        fn(This, i32);
    find_lobbies = "SteamAPI_ISteamMatchmaking_RequestLobbyList": fn(This) -> u64;
    found_lobby = "SteamAPI_ISteamMatchmaking_GetLobbyByIndex": fn(This, i32) -> u64;
    lobby_count = "SteamAPI_ISteamMatchmaking_GetNumLobbyMembers": fn(This, u64) -> i32;
    lobby_member = "SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex":
        fn(This, u64, i32) -> u64;
    lobby_owner = "SteamAPI_ISteamMatchmaking_GetLobbyOwner": fn(This, u64) -> u64;
    lobby_data = "SteamAPI_ISteamMatchmaking_GetLobbyData":
        fn(This, u64, *const c_char) -> *const c_char;
    set_lobby_data = "SteamAPI_ISteamMatchmaking_SetLobbyData":
        fn(This, u64, *const c_char, *const c_char) -> CBool;
    set_lobby_open = "SteamAPI_ISteamMatchmaking_SetLobbyJoinable":
        fn(This, u64, CBool) -> CBool;
    set_lobby_server = "SteamAPI_ISteamMatchmaking_SetLobbyGameServer":
        fn(This, u64, u32, u16, u64);
    list_internet = "SteamAPI_ISteamMatchmakingServers_RequestInternetServerList":
        fn(This, u32, *const *const Filter, u32, *const Listener) -> *mut c_void;
    list_local = "SteamAPI_ISteamMatchmakingServers_RequestLANServerList":
        fn(This, u32, *const Listener) -> *mut c_void;
    list_server = "SteamAPI_ISteamMatchmakingServers_GetServerDetails":
        fn(This, *mut c_void, i32) -> *const u8;
    list_count = "SteamAPI_ISteamMatchmakingServers_GetServerCount":
        fn(This, *mut c_void) -> i32;
    list_going = "SteamAPI_ISteamMatchmakingServers_IsRefreshing":
        fn(This, *mut c_void) -> CBool;
    list_stop = "SteamAPI_ISteamMatchmakingServers_CancelQuery": fn(This, *mut c_void);
    list_end = "SteamAPI_ISteamMatchmakingServers_ReleaseRequest": fn(This, *mut c_void);
}

/// `MatchMakingKeyValuePair_t`: two zero-ended texts of 256.
#[repr(C)]
pub struct Filter {
    key: [u8; 256],
    value: [u8; 256],
}

impl Filter {
    fn new(key: &str, value: &str) -> Self {
        let field = |text: &str| {
            let mut out = [0; 256];
            let n = text.len().min(255);
            out[..n].copy_from_slice(&text.as_bytes()[..n]);
            out
        };
        Self {
            key: field(key),
            value: field(value),
        }
    }
}

/// `ISteamMatchmakingServerListResponse`, a C++ object Steam calls as the list fills: a pointer
/// to a table of its methods. The engine reads the list itself ([`Finding::look`]), so every
/// method does nothing, and the table has more of them than Steam knows of. Each ignores what it
/// is given, which every 64-bit calling convention here allows.
#[repr(C)]
pub struct Listener {
    methods: &'static [extern "C" fn(); 8],
}

extern "C" fn nothing() {}

static LISTENER: Listener = Listener {
    methods: &[nothing; 8],
};

/// A list Steam is filling. Given back with [`FindingApi::end_list`].
pub struct ServerList(*mut c_void);

/// The interfaces finding uses, on a started Steam.
pub struct FindingApi {
    f: FindingFunctions,
    user: This,
    friends: This,
    matchmaking: This,
    servers: This,
    apps: This,
}

// What each SAFETY comment below leans on: this exists only inside the store's `Api`, so Steam is
// started, the interface pointers are its own and not null, and all stays on one thread.
impl FindingApi {
    /// # Safety
    ///
    /// Steam is started and stays so while this is used, on one thread, and `user` and `friends`
    /// are its interfaces. `None` when Steam lacks one of the others.
    pub unsafe fn new(f: FindingFunctions, user: This, friends: This) -> Option<Self> {
        // SAFETY: Steam is started; none takes a pointer.
        let (matchmaking, servers, apps) =
            unsafe { ((f.matchmaking)(), (f.servers)(), (f.apps)()) };
        (![matchmaking, servers, apps].iter().any(|p| p.is_null())).then_some(Self {
            f,
            user,
            friends,
            matchmaking,
            servers,
            apps,
        })
    }

    fn ticket(&self, server: &Identity) -> Option<(u32, Vec<u8>)> {
        let mut bytes = vec![0; MAX_TICKET_BYTES];
        let mut len = 0;
        // SAFETY: a live interface, room for the bytes it is told of, a place for the length and
        // an identity the library filled.
        let ticket = unsafe {
            (self.f.ticket)(
                self.user,
                bytes.as_mut_ptr().cast(),
                MAX_TICKET_BYTES as i32,
                &mut len,
                server,
            )
        };
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        if ticket == 0 || len == 0 || len > bytes.len() {
            if ticket != 0 {
                self.cancel_ticket(ticket);
            }
            return None;
        }
        bytes.truncate(len);
        Some((ticket, bytes))
    }

    fn token(&self, service: &CStr) -> u32 {
        // SAFETY: a live interface and a zero-ended name.
        unsafe { (self.f.token)(self.user, service.as_ptr()) }
    }

    fn cancel_ticket(&self, ticket: u32) {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.cancel_ticket)(self.user, ticket) }
    }

    pub fn has_add_on(&self, app: u32) -> bool {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.has_add_on)(self.apps, app) != 0 }
    }

    fn launch_line(&self) -> String {
        let mut line = [0u8; 1024];
        // SAFETY: a live interface and room for as many bytes as it is told.
        unsafe { (self.f.launch_line)(self.apps, line.as_mut_ptr().cast(), line.len() as i32) };
        Fields(&line).text(0, line.len()).unwrap_or_default()
    }

    pub fn set_presence(&self, key: &CStr, value: &CStr) -> bool {
        // SAFETY: a live interface and two zero-ended texts.
        unsafe { (self.f.presence)(self.friends, key.as_ptr(), value.as_ptr()) != 0 }
    }

    pub fn invite(&self, lobby: StoreId) {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.invite)(self.friends, lobby.0) }
    }

    pub fn make_lobby(&self, kind: LobbyKind, most: u32) -> u64 {
        let kind = match kind {
            LobbyKind::Private => 0,
            LobbyKind::Friends => 1,
            LobbyKind::Public => 2,
        };
        let most = most.clamp(1, MAX_LOBBY_MEMBERS) as i32;
        // SAFETY: a live interface and numbers.
        unsafe { (self.f.make_lobby)(self.matchmaking, kind, most) }
    }

    pub fn join_lobby(&self, lobby: StoreId) -> u64 {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.join_lobby)(self.matchmaking, lobby.0) }
    }

    pub fn leave_lobby(&self, lobby: StoreId) {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.leave_lobby)(self.matchmaking, lobby.0) }
    }

    pub fn find_lobbies(&self, with: &[(CString, CString)], places: u32) -> u64 {
        const EQUAL: i32 = 0;
        // SAFETY: a live interface, zero-ended texts and numbers. The filters are for the one
        // search that follows them.
        unsafe {
            for (key, value) in with {
                (self.f.lobby_text_filter)(self.matchmaking, key.as_ptr(), value.as_ptr(), EQUAL);
            }
            if places > 0 {
                let places = places.min(MAX_LOBBY_MEMBERS) as i32;
                (self.f.lobby_places_filter)(self.matchmaking, places);
            }
            (self.f.lobby_count_filter)(self.matchmaking, MAX_LOBBIES as i32);
            (self.f.find_lobbies)(self.matchmaking)
        }
    }

    fn found_lobbies(&self, count: u32) -> Vec<StoreId> {
        (0..count as i32)
            // SAFETY: a live interface and a place in the list it just gave.
            .map(|i| unsafe { (self.f.found_lobby)(self.matchmaking, i) })
            .filter(|&id| id != 0)
            .map(StoreId)
            .collect()
    }

    pub fn lobby_members(&self, lobby: StoreId) -> Vec<StoreId> {
        // SAFETY: a live interface and a number.
        let count = unsafe { (self.f.lobby_count)(self.matchmaking, lobby.0) };
        (0..count.clamp(0, MAX_LOBBY_MEMBERS as i32))
            // SAFETY: a live interface and a place under the count.
            .map(|i| unsafe { (self.f.lobby_member)(self.matchmaking, lobby.0, i) })
            .filter(|&id| id != 0)
            .map(StoreId)
            .collect()
    }

    pub fn lobby_owner(&self, lobby: StoreId) -> StoreId {
        // SAFETY: a live interface and a number.
        StoreId(unsafe { (self.f.lobby_owner)(self.matchmaking, lobby.0) })
    }

    pub fn lobby_data(&self, lobby: StoreId, key: &CStr) -> String {
        // SAFETY: a live interface and a zero-ended key; Steam keeps the text it returns alive
        // past this copy.
        unsafe { text((self.f.lobby_data)(self.matchmaking, lobby.0, key.as_ptr())) }
    }

    pub fn set_lobby_data(&self, lobby: StoreId, key: &CStr, value: &CStr) -> bool {
        // SAFETY: a live interface and two zero-ended texts.
        unsafe {
            (self.f.set_lobby_data)(self.matchmaking, lobby.0, key.as_ptr(), value.as_ptr()) != 0
        }
    }

    pub fn set_lobby_open(&self, lobby: StoreId, open: bool) -> bool {
        // SAFETY: a live interface, a number and a 0 or 1.
        unsafe { (self.f.set_lobby_open)(self.matchmaking, lobby.0, open.into()) != 0 }
    }

    pub fn set_lobby_server(&self, lobby: StoreId, server: JoinTarget) {
        let ip = u32::from(*server.address.ip());
        let port = server.address.port();
        // SAFETY: a live interface and numbers.
        unsafe { (self.f.set_lobby_server)(self.matchmaking, lobby.0, ip, port, server.server.0) }
    }

    fn list_servers(
        &self,
        app: u32,
        scope: ServerScope,
        filters: &[(&'static str, String)],
    ) -> Option<ServerList> {
        let filters: Vec<Filter> = filters.iter().map(|(k, v)| Filter::new(k, v)).collect();
        let mut pointers: Vec<*const Filter> = filters.iter().map(|f| f as *const _).collect();
        let count = pointers.len() as u32;
        // So that there is always something to point at.
        pointers.push(std::ptr::null());
        // SAFETY: a live interface, as many pointers to filters as it is told, which Steam copies
        // before it returns, and a listener that lives for good.
        let list = unsafe {
            match scope {
                ServerScope::Internet => {
                    (self.f.list_internet)(self.servers, app, pointers.as_ptr(), count, &LISTENER)
                }
                // Steam takes no filters here.
                ServerScope::LocalNetwork => (self.f.list_local)(self.servers, app, &LISTENER),
            }
        };
        (!list.is_null()).then_some(ServerList(list))
    }

    fn is_searching(&self, list: &ServerList) -> bool {
        // SAFETY: a live interface and a list not yet given back.
        unsafe { (self.f.list_going)(self.servers, list.0) != 0 }
    }

    fn servers_found(&self, list: &ServerList) -> usize {
        // SAFETY: a live interface and a list not yet given back.
        usize::try_from(unsafe { (self.f.list_count)(self.servers, list.0) }).unwrap_or(0)
    }

    /// The server at `place`, once it answered.
    fn server(&self, list: &ServerList, place: usize) -> Option<[u8; layout::ITEM_SIZE]> {
        // SAFETY: a live interface, a list not yet given back and a place under its count. The
        // item Steam points at is `ITEM_SIZE` bytes and stays until the list is given back.
        let item = unsafe {
            let item = (self.f.list_server)(self.servers, list.0, place as i32);
            if item.is_null() {
                return None;
            }
            item.cast::<[u8; layout::ITEM_SIZE]>().read()
        };
        (item[layout::ITEM_ANSWERED] != 0).then_some(item)
    }

    fn end_list(&self, list: ServerList) {
        // SAFETY: a live interface and a list given back once: this takes it.
        unsafe {
            (self.f.list_stop)(self.servers, list.0);
            (self.f.list_end)(self.servers, list.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_news_is_passed_over() {
        for id in [163, 168, 333, 337, 505, 506, 509] {
            assert!(decode(id, Fields(&[1, 2, 3])).is_none(), "{id}");
        }
    }

    #[test]
    fn a_servers_item_is_read_where_its_fields_lie() {
        let mut item = [0u8; layout::ITEM_SIZE];
        let mut put = |at: usize, bytes: &[u8]| item[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, &40000u16.to_ne_bytes());
        put(4, &0xcb00_7105u32.to_ne_bytes());
        put(8, &31i32.to_ne_bytes());
        put(144, &480u32.to_ne_bytes());
        put(148, &(-5i32).to_ne_bytes());
        put(172, b"Bad\nname");
        put(236, b"duel,,eu");
        put(364, &9u64.to_ne_bytes());
        let s = read_server(480, &item).unwrap();
        assert_eq!(s.server.to_string(), "euc1/9/203.0.113.5:40000");
        assert_eq!((s.players, s.ping.as_millis()), (0, 31));
        assert_eq!(s.name, "Badname");
        assert_eq!(s.tags, ["duel", "eu"]);
        assert!(read_server(481, &item).is_none());
    }
}
