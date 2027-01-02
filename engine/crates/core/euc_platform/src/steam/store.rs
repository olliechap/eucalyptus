//! [`SteamStore`]: Steam for a player's game.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr, CString};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::finding::{self, FindingApi, FindingFunctions, MAX_PRESENCE};
use super::flat::{
    all_found, both, functions, library_path, open_library, start_message, text, Answer, CBool,
    Claim, Fields, MessageFunctions, Messages, Pipe, PipeFunctions, This, MESSAGE_LEN,
};
use crate::joining::{
    clean_text, JoinTarget, LobbyKind, LobbyMember, LobbyQuery, ServerQuery, StoreId,
    StoreMessages, MAX_LOBBY_VALUE, MAX_PLAYER_NAME,
};
use crate::services::{
    cloud_name, cloud_size, score_details, service_name, OverlayPage, PlatformServices,
    PostedScore, ScoreDisplay, ScoreEntry, ScoreOrder, ScorePage, ScoresWaiting, ServiceError,
    ServiceEvent, ServiceRequest, StoreKind, MAX_CLOUD_FILE_BYTES, MAX_SCORE_DETAILS,
    MAX_SCORE_ENTRIES,
};

/// The interface versions this module calls. A library without them is refused.
pub const SUPPORTED: &str = "SteamUser v023, SteamUserStats v013, SteamRemoteStorage v016, \
                             SteamFriends v018, SteamUtils v010, SteamMatchmaking v009, \
                             SteamMatchmakingServers v002, SteamApps v009 and \
                             SteamNetworkingMessages v002";

/// Steam takes this many scores from one player in [`UPLOAD_WINDOW`]
/// (<https://partner.steamgames.com/doc/api/ISteamUserStats#UploadLeaderboardScore>).
const UPLOADS: usize = 10;
const UPLOAD_WINDOW: Duration = Duration::from_secs(10 * 60);

/// What [`SteamStore::start`] needs.
#[derive(Clone, Debug)]
pub struct SteamDesc {
    /// The game's id on Steam.
    pub app_id: u32,
    /// The library's full path. `None` is [`LIBRARY_NAME`](super::LIBRARY_NAME) beside the executable.
    pub library: Option<PathBuf>,
    /// Ask Steam to start the game again when it was not started from Steam. Turn it off for a
    /// developer's own runs.
    pub restart_through_steam: bool,
}

impl SteamDesc {
    pub fn new(app_id: u32) -> Self {
        Self {
            app_id,
            library: None,
            restart_through_steam: true,
        }
    }
}

/// How [`SteamStore::start`] went when nothing failed.
pub enum SteamStart {
    Ready(Box<SteamStore>),
    /// Steam is starting the game again. The game should save nothing and exit; the engine never
    /// exits for it.
    RestartingThroughSteam,
}

/// A question waiting for Steam.
struct Pending {
    call: u64,
    ask: Ask,
}

enum Ask {
    /// Looking up a board, then doing this with it.
    Find {
        board: String,
        then: BoardAsk,
    },
    Upload {
        request: ServiceRequest,
    },
    Download {
        request: ServiceRequest,
    },
    Finding(finding::Ask),
}

enum BoardAsk {
    Post {
        request: ServiceRequest,
        score: i32,
        details: Vec<i32>,
    },
    Read {
        request: ServiceRequest,
        page: ScorePage,
    },
}

/// A score waiting its turn.
struct Upload {
    request: ServiceRequest,
    board: u64,
    score: i32,
    details: Vec<i32>,
}

impl Ask {
    /// The callback id and size of the answer.
    fn answer(&self) -> (i32, usize) {
        match self {
            Ask::Find { .. } => (layout::FOUND, layout::FOUND_SIZE),
            Ask::Upload { .. } => (layout::UPLOADED, layout::UPLOADED_SIZE),
            Ask::Download { .. } => (layout::DOWNLOADED, layout::DOWNLOADED_SIZE),
            Ask::Finding(ask) => ask.answer(),
        }
    }
}

/// Keeps the uploads inside Steam's limit. Steam doesn't say whether its 10 minutes slide or start
/// afresh; no more than ten in any 10 minutes is right for both.
#[derive(Default)]
struct UploadLimit {
    /// When the last uploads went, oldest first, never more than [`UPLOADS`].
    sent: VecDeque<Instant>,
}

impl UploadLimit {
    /// How long until one more may go.
    fn wait(&self, now: Instant) -> Duration {
        if self.sent.len() < UPLOADS {
            return Duration::ZERO;
        }
        UPLOAD_WINDOW.saturating_sub(now.saturating_duration_since(self.sent[0]))
    }

    fn sent(&mut self, now: Instant) {
        if self.sent.len() == UPLOADS {
            self.sent.pop_front();
        }
        self.sent.push_back(now);
    }

    /// The last upload was answered. Steam may have counted it at any moment until now.
    fn answered(&mut self, now: Instant) {
        if let Some(last) = self.sent.back_mut() {
            *last = now;
        }
    }
}

/// Steam, started. Dropping it shuts Steam down. The library stays loaded until the process
/// ends, because Steam's own threads may still be running in it.
pub struct SteamStore {
    api: raw::Api,
    player: u64,
    /// Boards already found, by name.
    boards: Vec<(String, u64)>,
    /// How to make the boards that may be missing.
    declared: Vec<(String, ScoreOrder, ScoreDisplay)>,
    pending: Vec<Pending>,
    /// Steam takes one upload at a time, so the rest wait here.
    uploads: VecDeque<Upload>,
    uploading: bool,
    limit: UploadLimit,
    /// Time the tests skipped.
    skipped: Duration,
    /// An achievement changed since Steam last took them to its servers.
    unsaved: bool,
    next: u64,
    /// Tickets, lobbies and the search for servers.
    finding: finding::Finding,
    /// Failures found outside [`PlatformServices::pump`].
    events: Vec<ServiceEvent>,
    /// Given back after Steam is shut down.
    _claim: Claim,
    /// Steam is pumped and called on the thread that started it.
    _one_thread: PhantomData<*const ()>,
}

impl SteamStore {
    /// Opens the library and starts Steam for this app. Every failure is an error the game can
    /// show or log before it falls back to a [`LocalStore`](crate::LocalStore).
    pub fn start(desc: &SteamDesc) -> Result<SteamStart, ServiceError> {
        let claim = Claim::take()?;
        let api = raw::Api::open(&library_path(desc.library.as_deref())?)?;
        if desc.restart_through_steam && api.restart_if_needed(desc.app_id) {
            return Ok(SteamStart::RestartingThroughSteam);
        }
        let api = api.init()?;
        let found = api.app_id();
        if found != desc.app_id {
            api.shutdown();
            return Err(ServiceError::WrongApp {
                expected: desc.app_id,
                found,
            });
        }
        let player = api.player_id();
        let mut events = Vec::new();
        let finding = finding::Finding::new(desc.app_id, &api.finding, &mut events);
        Ok(SteamStart::Ready(Box::new(Self {
            api,
            player,
            boards: Vec::new(),
            declared: Vec::new(),
            pending: Vec::new(),
            uploads: VecDeque::new(),
            uploading: false,
            limit: UploadLimit::default(),
            skipped: Duration::ZERO,
            unsaved: false,
            next: 0,
            finding,
            events,
            _claim: claim,
            _one_thread: PhantomData,
        })))
    }

    /// Acts as if `time` had passed, so a test need not wait for Steam's limit.
    #[doc(hidden)]
    pub fn skip_time(&mut self, time: Duration) {
        self.skipped += time;
    }

    fn now(&self) -> Instant {
        Instant::now() + self.skipped
    }

    fn request(&mut self) -> ServiceRequest {
        self.next += 1;
        ServiceRequest(self.next)
    }

    /// Looks `board` up, or goes straight on when it was found before.
    fn with_board(&mut self, board: &str, then: BoardAsk) -> Result<(), ServiceError> {
        if let Some(&(_, id)) = self.boards.iter().find(|(name, _)| name == board) {
            self.on_board(id, then);
            return Ok(());
        }
        let name = c_name(board)?;
        let call = match self
            .declared
            .iter()
            .find(|(declared, ..)| declared == board)
        {
            Some(&(_, order, display)) => self.api.find_or_make_board(&name, order, display),
            None => self.api.find_board(&name),
        };
        let ask = Ask::Find {
            board: board.into(),
            then,
        };
        if call == 0 {
            return Err(ServiceError::Refused("the leaderboard lookup"));
        }
        self.pending.push(Pending { call, ask });
        Ok(())
    }

    fn on_board(&mut self, board: u64, then: BoardAsk) {
        match then {
            BoardAsk::Post {
                request,
                score,
                details,
            } => {
                self.uploads.push_back(Upload {
                    request,
                    board,
                    score,
                    details,
                });
                self.next_upload();
            }
            BoardAsk::Read { request, page } => {
                let call = self.api.download(board, page);
                let ask = Ask::Download { request };
                if call == 0 {
                    self.fail(ask, ServiceError::Refused("the leaderboard page"));
                } else {
                    self.pending.push(Pending { call, ask });
                }
            }
        }
    }

    fn next_upload(&mut self) {
        while !self.uploading && self.limit.wait(self.now()).is_zero() {
            let Some(next) = self.uploads.pop_front() else {
                return;
            };
            let call = self.api.upload(next.board, next.score, &next.details);
            let ask = Ask::Upload {
                request: next.request,
            };
            if call == 0 {
                self.fail(ask, ServiceError::Refused("the score"));
            } else {
                self.limit.sent(self.now());
                self.uploading = true;
                self.pending.push(Pending { call, ask });
            }
        }
    }

    /// Answers the game's question with `err`.
    fn fail(&mut self, ask: Ask, err: ServiceError) {
        let scores = |request, err| ServiceEvent::Scores {
            request,
            result: Err(err),
        };
        let posted = |request, err| ServiceEvent::ScorePosted {
            request,
            result: Err(err),
        };
        self.events.push(match ask {
            Ask::Find { then, .. } => match then {
                BoardAsk::Post { request, .. } => posted(request, err),
                BoardAsk::Read { request, .. } => scores(request, err),
            },
            Ask::Upload { request } => posted(request, err),
            Ask::Download { request } => scores(request, err),
            Ask::Finding(ask) => ask.failed(err),
        });
    }

    /// Steam finished `call`, whose answer is callback `id` of `size` bytes.
    fn finished(&mut self, call: u64, id: i32, size: usize) {
        let Some(at) = self.pending.iter().position(|p| p.call == call) else {
            return;
        };
        let Pending { ask, .. } = self.pending.remove(at);
        let upload = matches!(ask, Ask::Upload { .. });
        if upload {
            self.uploading = false;
            self.limit.answered(self.now());
        }
        let want = ask.answer();
        if (id, size) != want {
            let what = format!(
                "callback {id} of {size} bytes, not {} of {}",
                want.0, want.1
            );
            self.fail(ask, ServiceError::BadAnswer(what));
        } else {
            match self.api.pipe.call_result(call, id, size) {
                Some(answer) => self.answered(ask, &answer),
                None => self.fail(ask, ServiceError::Refused("Steam could not answer")),
            }
        }
        if upload {
            self.next_upload();
        }
    }

    fn answered(&mut self, ask: Ask, answer: &Answer) {
        match ask {
            Ask::Find { board, then } => {
                let id = answer.u64_at(layout::FOUND_BOARD);
                if answer.u8_at(layout::FOUND_OK) == 0 || id == 0 {
                    let err = ServiceError::NoBoard(board.clone());
                    self.fail(Ask::Find { board, then }, err);
                } else {
                    if !self.boards.iter().any(|(name, _)| *name == board) {
                        self.boards.push((board, id));
                    }
                    self.on_board(id, then);
                }
            }
            Ask::Upload { request } => {
                if answer.u8_at(layout::UPLOADED_OK) == 0 {
                    self.fail(ask, ServiceError::Refused("the score"));
                    return;
                }
                let improved = answer.u8_at(layout::UPLOADED_CHANGED) != 0;
                let rank = answer.i32_at(layout::UPLOADED_RANK);
                self.events.push(ServiceEvent::ScorePosted {
                    request,
                    result: Ok(PostedScore {
                        improved,
                        // The rank is only filled in when the score changed.
                        rank: u32::try_from(rank).ok().filter(|&r| improved && r > 0),
                    }),
                });
            }
            Ask::Finding(ask) => {
                let event = ask.answered(answer, &self.api.finding);
                self.events.push(event);
            }
            Ask::Download { request } => {
                let entries = answer.u64_at(layout::DOWNLOADED_ENTRIES);
                let count = answer.i32_at(layout::DOWNLOADED_COUNT);
                // Friends have no limit of their own; the first hundred are enough for a page.
                let count = count.clamp(0, MAX_SCORE_ENTRIES as i32);
                let mut page = Vec::with_capacity(count as usize);
                for index in 0..count {
                    let mut details = [0; MAX_SCORE_DETAILS];
                    let Some(entry) = self.api.score_entry(entries, index, &mut details) else {
                        self.fail(ask, ServiceError::Refused("a leaderboard entry"));
                        return;
                    };
                    let who = entry.u64_at(layout::ENTRY_PLAYER);
                    let kept = entry.i32_at(layout::ENTRY_DETAILS);
                    let kept = kept.clamp(0, MAX_SCORE_DETAILS as i32) as usize;
                    page.push(ScoreEntry {
                        rank: u32::try_from(entry.i32_at(layout::ENTRY_RANK)).unwrap_or(0),
                        score: entry.i32_at(layout::ENTRY_SCORE),
                        name: self.api.name_of(who),
                        is_player: who == self.player,
                        details: details[..kept].to_vec(),
                    });
                }
                self.events.push(ServiceEvent::Scores {
                    request,
                    result: Ok(page),
                });
            }
        }
    }

    /// Keeps a question to Steam until it is answered.
    fn ask(
        &mut self,
        call: u64,
        ask: impl FnOnce(ServiceRequest) -> finding::Ask,
        what: &'static str,
    ) -> Result<ServiceRequest, ServiceError> {
        if call == 0 {
            return Err(ServiceError::Refused(what));
        }
        let request = self.request();
        let ask = Ask::Finding(ask(request));
        self.pending.push(Pending { call, ask });
        Ok(request)
    }

    fn save_achievements(&mut self) -> Result<(), ServiceError> {
        self.unsaved = true;
        if !self.api.store_stats() {
            return Err(ServiceError::Refused("saving the achievements"));
        }
        self.unsaved = false;
        Ok(())
    }
}

impl Drop for SteamStore {
    fn drop(&mut self) {
        self.finding.end(&self.api.finding);
        self.api.shutdown();
    }
}

fn c_name(name: &str) -> Result<CString, ServiceError> {
    CString::new(name).map_err(|_| ServiceError::BadName(name.into()))
}

impl PlatformServices for SteamStore {
    fn kind(&self) -> StoreKind {
        StoreKind::Steam
    }

    fn player_name(&self) -> String {
        self.api.own_name()
    }

    fn pump(&mut self, out: &mut Vec<ServiceEvent>) {
        self.api.pipe.run_frame();
        while let Some(message) = self.api.pipe.next(raw::decode) {
            match message {
                raw::Message::CallDone { call, id, size } => self.finished(call, id, size),
                raw::Message::Overlay { open } => {
                    self.events.push(ServiceEvent::Overlay { open });
                }
                raw::Message::StatsStored { result } => {
                    if result != layout::RESULT_OK {
                        self.unsaved = true;
                        self.events.push(ServiceEvent::AchievementsNotSaved(
                            ServiceError::Refused("saving the achievements"),
                        ));
                    }
                }
                raw::Message::Closing => self.events.push(ServiceEvent::StoreClosing),
                raw::Message::Finding(news) => {
                    self.finding.news(news, &self.api.finding, &mut self.events);
                }
                raw::Message::Other => {}
            }
            self.api.pipe.free();
        }
        let now = self.now();
        self.finding.pump(&self.api.finding, now, &mut self.events);
        // The limit may have run out since the last frame.
        self.next_upload();
        out.append(&mut self.events);
    }

    fn unlock_achievement(&mut self, name: &str) -> Result<(), ServiceError> {
        let c = c_name(service_name(name)?)?;
        if self.api.achievement(&c) == Some(true) && !self.unsaved {
            return Ok(());
        }
        if !self.api.set_achievement(&c) {
            return Err(ServiceError::Refused("the achievement"));
        }
        self.save_achievements()
    }

    fn has_achievement(&mut self, name: &str) -> Result<bool, ServiceError> {
        self.api
            .achievement(&c_name(service_name(name)?)?)
            .ok_or(ServiceError::Refused("the achievement"))
    }

    fn clear_achievement(&mut self, name: &str) -> Result<(), ServiceError> {
        if !self.api.clear_achievement(&c_name(service_name(name)?)?) {
            return Err(ServiceError::Refused("the achievement"));
        }
        self.save_achievements()
    }

    fn write_cloud_file(&mut self, name: &str, data: &[u8]) -> Result<(), ServiceError> {
        cloud_size(data)?;
        if self.api.file_write(&c_name(cloud_name(name)?)?, data) {
            Ok(())
        } else {
            Err(ServiceError::Refused("the cloud file"))
        }
    }

    fn read_cloud_file(&mut self, name: &str) -> Result<Option<Vec<u8>>, ServiceError> {
        let c = c_name(cloud_name(name)?)?;
        if !self.api.file_exists(&c) {
            return Ok(None);
        }
        let size = self.api.file_size(&c);
        let size = usize::try_from(size)
            .ok()
            .filter(|&n| n <= MAX_CLOUD_FILE_BYTES)
            .ok_or_else(|| ServiceError::BadAnswer(format!("a cloud file of {size} bytes")))?;
        let mut data = vec![0; size];
        if self.api.file_read(&c, &mut data) != size as i32 {
            return Err(ServiceError::Refused("reading the cloud file"));
        }
        Ok(Some(data))
    }

    fn delete_cloud_file(&mut self, name: &str) -> Result<bool, ServiceError> {
        let c = c_name(cloud_name(name)?)?;
        if !self.api.file_exists(&c) {
            return Ok(false);
        }
        if self.api.file_delete(&c) {
            Ok(true)
        } else {
            Err(ServiceError::Refused("deleting the cloud file"))
        }
    }

    fn declare_board(
        &mut self,
        board: &str,
        order: ScoreOrder,
        display: ScoreDisplay,
    ) -> Result<(), ServiceError> {
        let board = service_name(board)?;
        self.declared.retain(|(name, ..)| name != board);
        self.declared.push((board.into(), order, display));
        Ok(())
    }

    fn post_score_with(
        &mut self,
        board: &str,
        score: i32,
        details: &[i32],
    ) -> Result<ServiceRequest, ServiceError> {
        let board = service_name(board)?;
        let details = score_details(details)?.to_vec();
        let request = self.request();
        self.with_board(
            board,
            BoardAsk::Post {
                request,
                score,
                details,
            },
        )?;
        Ok(request)
    }

    fn scores_waiting(&self) -> ScoresWaiting {
        let count = self.uploads.len();
        let next = match count {
            0 => Duration::ZERO,
            _ => self.limit.wait(self.now()),
        };
        ScoresWaiting { count, next }
    }

    fn open_overlay(&mut self, page: OverlayPage) -> Result<(), ServiceError> {
        // Without one Steam does nothing and says nothing.
        if !self.api.overlay_enabled() {
            return Err(ServiceError::Refused("the overlay is not running"));
        }
        self.api.open_overlay(page);
        Ok(())
    }

    fn read_scores(
        &mut self,
        board: &str,
        page: ScorePage,
    ) -> Result<ServiceRequest, ServiceError> {
        let board = service_name(board)?;
        let request = self.request();
        self.with_board(board, BoardAsk::Read { request, page })?;
        Ok(request)
    }

    fn player_id(&self) -> Result<StoreId, ServiceError> {
        Ok(StoreId(self.player))
    }

    fn sign_in_token(&mut self, service: &str) -> Result<ServiceRequest, ServiceError> {
        let service = c_name(service_name(service)?)?;
        let request = self.request();
        let now = self.now();
        self.finding
            .token(&self.api.finding, request, &service, now)?;
        Ok(request)
    }

    fn session_ticket(&mut self, server: StoreId) -> Result<ServiceRequest, ServiceError> {
        let request = self.request();
        let now = self.now();
        let server = self.api.messages.identity(server);
        self.finding
            .ticket(&self.api.finding, request, &server, now)?;
        Ok(request)
    }

    fn take_back_ticket(&mut self, request: ServiceRequest) {
        self.finding.take_back(&self.api.finding, request);
    }

    fn check_entitlement(&mut self, id: &str) -> Result<bool, ServiceError> {
        let app = id.parse().map_err(|_| ServiceError::BadName(id.into()))?;
        Ok(self.api.finding.has_add_on(app))
    }

    fn set_presence(&mut self, text: &str) -> Result<(), ServiceError> {
        let shown = c_name(&clean_text(text, MAX_PRESENCE))?;
        let friends_list = if text.starts_with('#') {
            shown.as_c_str()
        } else {
            c""
        };
        // Both keys are set each time, so an old line never stays beside a new one.
        if self.api.finding.set_presence(c"status", &shown)
            && self
                .api
                .finding
                .set_presence(c"steam_display", friends_list)
        {
            Ok(())
        } else {
            Err(ServiceError::Refused("the presence text"))
        }
    }

    fn set_joinable(&mut self, server: Option<JoinTarget>) -> Result<(), ServiceError> {
        let line = match server {
            Some(server) if !server.can_be_joined() => {
                return Err(ServiceError::Refused("no address to join"))
            }
            Some(server) => server.to_string(),
            None => String::new(),
        };
        if self.api.finding.set_presence(c"connect", &c_name(&line)?) {
            Ok(())
        } else {
            Err(ServiceError::Refused("the server to join"))
        }
    }

    fn make_lobby(&mut self, kind: LobbyKind, most: u32) -> Result<ServiceRequest, ServiceError> {
        let call = self.api.finding.make_lobby(kind, most);
        self.ask(
            call,
            |request| finding::Ask::Make { request },
            "a new lobby",
        )
    }

    fn join_lobby(&mut self, lobby: StoreId) -> Result<ServiceRequest, ServiceError> {
        let call = self.api.finding.join_lobby(lobby);
        self.ask(call, |request| finding::Ask::Enter { request }, "the lobby")
    }

    fn leave_lobby(&mut self, lobby: StoreId) -> Result<(), ServiceError> {
        self.api.finding.leave_lobby(lobby);
        Ok(())
    }

    fn find_lobbies(&mut self, query: &LobbyQuery) -> Result<ServiceRequest, ServiceError> {
        let mut with = Vec::new();
        for (key, value) in &query.with {
            with.push((lobby_key(key)?, lobby_value(value)?));
        }
        let call = self.api.finding.find_lobbies(&with, query.places);
        self.ask(
            call,
            |request| finding::Ask::Find { request },
            "the search for lobbies",
        )
    }

    fn lobby_members(&self, lobby: StoreId) -> Result<Vec<LobbyMember>, ServiceError> {
        let owner = self.api.finding.lobby_owner(lobby);
        Ok(self
            .api
            .finding
            .lobby_members(lobby)
            .into_iter()
            .map(|id| LobbyMember {
                id,
                name: self.api.name_of(id.0),
                is_owner: id == owner,
                is_player: id.0 == self.player,
            })
            .collect())
    }

    fn set_lobby_data(
        &mut self,
        lobby: StoreId,
        key: &str,
        value: &str,
    ) -> Result<(), ServiceError> {
        let (key, value) = (lobby_key(key)?, lobby_value(value)?);
        done(
            self.api.finding.set_lobby_data(lobby, &key, &value),
            "the lobby's data",
        )
    }

    fn lobby_data(&self, lobby: StoreId, key: &str) -> Result<String, ServiceError> {
        let value = self.api.finding.lobby_data(lobby, &lobby_key(key)?);
        Ok(clean_text(&value, MAX_LOBBY_VALUE))
    }

    fn set_lobby_open(&mut self, lobby: StoreId, open: bool) -> Result<(), ServiceError> {
        done(self.api.finding.set_lobby_open(lobby, open), "the lobby")
    }

    fn set_lobby_server(&mut self, lobby: StoreId, server: JoinTarget) -> Result<(), ServiceError> {
        // Steam says nothing when the player is not the owner.
        let owns = self.api.finding.lobby_owner(lobby).0 == self.player;
        if !owns || !server.can_be_joined() {
            return Err(ServiceError::Refused("the lobby's server"));
        }
        self.api.finding.set_lobby_server(lobby, server);
        Ok(())
    }

    fn invite_to_lobby(&mut self, lobby: StoreId) -> Result<(), ServiceError> {
        if !self.api.overlay_enabled() {
            return Err(ServiceError::Refused("the overlay is not running"));
        }
        self.api.finding.invite(lobby);
        Ok(())
    }

    fn find_servers(&mut self, query: &ServerQuery) -> Result<ServiceRequest, ServiceError> {
        let request = self.request();
        let now = self.now();
        self.finding
            .find_servers(&self.api.finding, request, query, now)?;
        Ok(request)
    }

    fn messages(&mut self) -> Option<&mut dyn StoreMessages> {
        Some(self)
    }
}

impl StoreMessages for SteamStore {
    fn send_message(&mut self, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        self.api.messages.send(to, data)
    }

    fn take_messages(&mut self, out: &mut Vec<(StoreId, Vec<u8>)>) {
        self.api.messages.take(out);
    }

    fn end_messages(&mut self, with: StoreId) {
        self.api.messages.close(with);
    }
}

fn done(ok: bool, what: &'static str) -> Result<(), ServiceError> {
    if ok {
        Ok(())
    } else {
        Err(ServiceError::Refused(what))
    }
}

fn lobby_key(key: &str) -> Result<CString, ServiceError> {
    c_name(service_name(key)?)
}

fn lobby_value(value: &str) -> Result<CString, ServiceError> {
    if value.len() > MAX_LOBBY_VALUE {
        return Err(ServiceError::Refused("a lobby value that long"));
    }
    c_name(value)
}

/// Where each field lies in Steam's answers; see [`super::flat::PACK`].
mod layout {
    pub use crate::steam::flat::RESULT_OK;
    use crate::steam::flat::{at, PACK};

    pub const OVERLAY: i32 = 331;
    pub const CALL_DONE: i32 = 703;
    pub const CLOSING: i32 = 704;
    pub const STATS_STORED: i32 = 1102;
    pub const FOUND: i32 = 1104;
    pub const DOWNLOADED: i32 = 1105;
    pub const UPLOADED: i32 = 1106;

    /// `SteamAPICallCompleted_t`: call u64, callback i32, size u32.
    pub const CALL_DONE_SIZE: usize = 16;
    /// `UserStatsStored_t`: game u64, result i32.
    pub const STATS_STORED_RESULT: usize = 8;

    /// `LeaderboardFindResult_t`: board u64, found u8.
    pub const FOUND_BOARD: usize = 0;
    pub const FOUND_OK: usize = 8;
    pub const FOUND_SIZE: usize = at(FOUND_OK + 1, 8);

    /// `LeaderboardScoresDownloaded_t`: board u64, entries u64, count i32.
    pub const DOWNLOADED_ENTRIES: usize = 8;
    pub const DOWNLOADED_COUNT: usize = 16;
    pub const DOWNLOADED_SIZE: usize = at(DOWNLOADED_COUNT + 4, 8);

    /// `LeaderboardScoreUploaded_t`: success u8, board u64, score i32, changed u8, new rank i32,
    /// old rank i32.
    pub const UPLOADED_OK: usize = 0;
    const UPLOADED_BOARD: usize = at(1, 8);
    const UPLOADED_SCORE: usize = UPLOADED_BOARD + 8;
    pub const UPLOADED_CHANGED: usize = UPLOADED_SCORE + 4;
    pub const UPLOADED_RANK: usize = at(UPLOADED_CHANGED + 1, 4);
    pub const UPLOADED_SIZE: usize = at(UPLOADED_RANK + 8, 8);

    /// `LeaderboardEntry_t`: player u64, rank i32, score i32, details i32, attachment u64.
    pub const ENTRY_PLAYER: usize = 0;
    pub const ENTRY_RANK: usize = 8;
    pub const ENTRY_SCORE: usize = 12;
    pub const ENTRY_DETAILS: usize = 16;

    // The sizes the public bindings give for each packing.
    const _: () = assert!(FOUND_SIZE == if PACK == 8 { 16 } else { 12 });
    const _: () = assert!(DOWNLOADED_SIZE == if PACK == 8 { 24 } else { 20 });
    const _: () = assert!(UPLOADED_SIZE == if PACK == 8 { 32 } else { 28 });
    const _: () = assert!(UPLOADED_CHANGED == if PACK == 8 { 20 } else { 16 });
}

/// Every `unsafe` call into the library, each behind a safe function.
mod raw {
    use super::*;

    const _: () = assert!(layout::FOUND_SIZE <= Answer::LEN);
    const _: () = assert!(layout::DOWNLOADED_SIZE <= Answer::LEN);
    const _: () = assert!(layout::UPLOADED_SIZE <= Answer::LEN);

    pub enum Message {
        /// A question's answer is ready: callback `id` of `size` bytes.
        CallDone {
            call: u64,
            id: i32,
            size: usize,
        },
        Overlay {
            open: bool,
        },
        StatsStored {
            result: i32,
        },
        Finding(finding::News),
        Closing,
        Other,
    }

    functions! {
        Functions:
        restart = "SteamAPI_RestartAppIfNecessary": fn(u32) -> CBool;
        init = "SteamAPI_InitFlat": fn(*mut c_char) -> i32;
        shutdown = "SteamAPI_Shutdown": fn();
        pipe = "SteamAPI_GetHSteamPipe": fn() -> i32;
        user_stats = "SteamAPI_SteamUserStats_v013": fn() -> This;
        storage = "SteamAPI_SteamRemoteStorage_v016": fn() -> This;
        friends = "SteamAPI_SteamFriends_v018": fn() -> This;
        utils = "SteamAPI_SteamUtils_v010": fn() -> This;
        user = "SteamAPI_SteamUser_v023": fn() -> This;
        steam_id = "SteamAPI_ISteamUser_GetSteamID": fn(This) -> u64;
        app_id = "SteamAPI_ISteamUtils_GetAppID": fn(This) -> u32;
        own_name = "SteamAPI_ISteamFriends_GetPersonaName": fn(This) -> *const c_char;
        name_of = "SteamAPI_ISteamFriends_GetFriendPersonaName": fn(This, u64) -> *const c_char;
        overlay_enabled = "SteamAPI_ISteamUtils_IsOverlayEnabled": fn(This) -> CBool;
        overlay = "SteamAPI_ISteamFriends_ActivateGameOverlay": fn(This, *const c_char);
        overlay_store = "SteamAPI_ISteamFriends_ActivateGameOverlayToStore": fn(This, u32, i32);
        get_achievement = "SteamAPI_ISteamUserStats_GetAchievement":
            fn(This, *const c_char, *mut CBool) -> CBool;
        set_achievement = "SteamAPI_ISteamUserStats_SetAchievement":
            fn(This, *const c_char) -> CBool;
        clear_achievement = "SteamAPI_ISteamUserStats_ClearAchievement":
            fn(This, *const c_char) -> CBool;
        store_stats = "SteamAPI_ISteamUserStats_StoreStats": fn(This) -> CBool;
        find_board = "SteamAPI_ISteamUserStats_FindLeaderboard": fn(This, *const c_char) -> u64;
        find_or_make_board = "SteamAPI_ISteamUserStats_FindOrCreateLeaderboard":
            fn(This, *const c_char, i32, i32) -> u64;
        upload = "SteamAPI_ISteamUserStats_UploadLeaderboardScore":
            fn(This, u64, i32, i32, *const i32, i32) -> u64;
        download = "SteamAPI_ISteamUserStats_DownloadLeaderboardEntries":
            fn(This, u64, i32, i32, i32) -> u64;
        entry = "SteamAPI_ISteamUserStats_GetDownloadedLeaderboardEntry":
            fn(This, u64, i32, *mut c_void, *mut i32, i32) -> CBool;
        file_write = "SteamAPI_ISteamRemoteStorage_FileWrite":
            fn(This, *const c_char, *const c_void, i32) -> CBool;
        file_read = "SteamAPI_ISteamRemoteStorage_FileRead":
            fn(This, *const c_char, *mut c_void, i32) -> i32;
        file_exists = "SteamAPI_ISteamRemoteStorage_FileExists": fn(This, *const c_char) -> CBool;
        file_size = "SteamAPI_ISteamRemoteStorage_GetFileSize": fn(This, *const c_char) -> i32;
        file_delete = "SteamAPI_ISteamRemoteStorage_FileDelete": fn(This, *const c_char) -> CBool;
    }

    /// The library, open, with every function found and Steam not started.
    pub struct Opened {
        f: Functions,
        pipe: PipeFunctions,
        finding: FindingFunctions,
        messages: MessageFunctions,
    }

    /// The library with Steam started: the interface pointers are set and not null. Only
    /// `SteamStore` holds one, on one thread, and calls nothing after [`Api::shutdown`].
    pub struct Api {
        f: Functions,
        pub pipe: Pipe,
        user_stats: This,
        storage: This,
        friends: This,
        utils: This,
        user: This,
        pub finding: FindingApi,
        pub messages: Messages,
    }

    impl Api {
        pub fn open(path: &std::path::Path) -> Result<Opened, ServiceError> {
            let lib = open_library(path)?;
            let ((pipe, f), finding, messages) = all_found(
                path,
                SUPPORTED,
                both(PipeFunctions::find(&lib), Functions::find(&lib)),
                FindingFunctions::find(&lib),
                MessageFunctions::find(&lib),
            )?;
            Ok(Opened {
                f,
                pipe,
                finding,
                messages,
            })
        }
    }

    impl Opened {
        pub fn restart_if_needed(&self, app_id: u32) -> bool {
            // SAFETY: documented as the first call a game makes, before starting Steam.
            unsafe { (self.f.restart)(app_id) != 0 }
        }

        pub fn init(self) -> Result<Api, ServiceError> {
            let f = self.f;
            let mut message = [0 as c_char; MESSAGE_LEN];
            // SAFETY: the buffer is the 1,024 bytes the function writes its message into.
            let result = unsafe { (f.init)(message.as_mut_ptr()) };
            if result != 0 {
                let text = start_message(message);
                return Err(if result == 2 {
                    ServiceError::ClientNotRunning(text)
                } else {
                    ServiceError::NotStarted(format!("{text} (result {result})"))
                });
            }
            // SAFETY: Steam started, which these all need; none takes a pointer.
            let (pipe, user_stats, storage, friends, utils, user) = unsafe {
                (
                    Pipe::new(self.pipe, (f.pipe)()),
                    (f.user_stats)(),
                    (f.storage)(),
                    (f.friends)(),
                    (f.utils)(),
                    (f.user)(),
                )
            };
            // SAFETY: as above.
            let (this, finding) = unsafe {
                (
                    (self.finding.messages)(),
                    FindingApi::new(self.finding, user, friends),
                )
            };
            let (Some(finding), false) = (
                finding,
                [user_stats, storage, friends, utils, user, this]
                    .iter()
                    .any(|p| p.is_null()),
            ) else {
                // SAFETY: Steam is started and nothing uses it after this.
                unsafe { (f.shutdown)() };
                return Err(ServiceError::NotStarted(
                    "Steam gave no interface of the version asked for".into(),
                ));
            };
            Ok(Api {
                f,
                pipe,
                user_stats,
                storage,
                friends,
                utils,
                user,
                finding,
                // SAFETY: Steam is started, and the interface is its messages, not null.
                messages: unsafe { Messages::new(self.messages, this) },
            })
        }
    }

    // What each SAFETY comment below leans on: an `Api` exists only while Steam is started, its
    // interface pointers came from the library and are not null, and it stays on one thread.
    impl Api {
        pub fn shutdown(&self) {
            // SAFETY: Steam is started, and the callers drop this `Api` next.
            unsafe { (self.f.shutdown)() }
        }

        pub fn app_id(&self) -> u32 {
            // SAFETY: a call on a live interface.
            unsafe { (self.f.app_id)(self.utils) }
        }

        pub fn player_id(&self) -> u64 {
            // SAFETY: a call on a live interface.
            unsafe { (self.f.steam_id)(self.user) }
        }

        pub fn own_name(&self) -> String {
            // SAFETY: a call on a live interface; Steam keeps the string it returns alive past
            // this copy.
            unsafe { text((self.f.own_name)(self.friends)) }
        }

        pub fn name_of(&self, player: u64) -> String {
            // SAFETY: as `own_name`; an unknown id gives a placeholder or an empty name.
            let name = unsafe { text((self.f.name_of)(self.friends, player)) };
            // The player wrote it.
            clean_text(&name, MAX_PLAYER_NAME)
        }

        /// Whether the player has it, or `None` for a name Steam does not know.
        pub fn achievement(&self, name: &CStr) -> Option<bool> {
            let mut has: CBool = 0;
            // SAFETY: a live interface, a zero-ended name and a place for the one-byte answer.
            let known =
                unsafe { (self.f.get_achievement)(self.user_stats, name.as_ptr(), &mut has) };
            (known != 0).then_some(has != 0)
        }

        pub fn set_achievement(&self, name: &CStr) -> bool {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.set_achievement)(self.user_stats, name.as_ptr()) != 0 }
        }

        pub fn clear_achievement(&self, name: &CStr) -> bool {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.clear_achievement)(self.user_stats, name.as_ptr()) != 0 }
        }

        pub fn store_stats(&self) -> bool {
            // SAFETY: a call on a live interface.
            unsafe { (self.f.store_stats)(self.user_stats) != 0 }
        }

        pub fn find_board(&self, name: &CStr) -> u64 {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.find_board)(self.user_stats, name.as_ptr()) }
        }

        pub fn find_or_make_board(
            &self,
            name: &CStr,
            order: ScoreOrder,
            display: ScoreDisplay,
        ) -> u64 {
            let order = match order {
                ScoreOrder::LowestFirst => 1,
                ScoreOrder::HighestFirst => 2,
            };
            let display = match display {
                ScoreDisplay::Number => 1,
                ScoreDisplay::Seconds => 2,
                ScoreDisplay::Milliseconds => 3,
            };
            // SAFETY: a live interface, a zero-ended name and plain numbers.
            unsafe { (self.f.find_or_make_board)(self.user_stats, name.as_ptr(), order, display) }
        }

        pub fn overlay_enabled(&self) -> bool {
            // SAFETY: a call on a live interface.
            unsafe { (self.f.overlay_enabled)(self.utils) != 0 }
        }

        pub fn open_overlay(&self, page: OverlayPage) {
            /// `EOverlayToStoreFlag`'s "none": show the page and add nothing to the cart.
            const ONLY_SHOW: i32 = 0;
            let dialog = match page {
                OverlayPage::Store(app) => {
                    // SAFETY: a live interface and plain numbers.
                    unsafe { (self.f.overlay_store)(self.friends, app, ONLY_SHOW) };
                    return;
                }
                OverlayPage::Achievements => c"achievements",
                OverlayPage::Friends => c"friends",
            };
            // SAFETY: a live interface and a zero-ended name that lives for good.
            unsafe { (self.f.overlay)(self.friends, dialog.as_ptr()) }
        }

        /// `details` holds at most [`MAX_SCORE_DETAILS`].
        pub fn upload(&self, board: u64, score: i32, details: &[i32]) -> u64 {
            const KEEP_BEST: i32 = 1;
            let details = &details[..details.len().min(MAX_SCORE_DETAILS)];
            let at = if details.is_empty() {
                std::ptr::null()
            } else {
                details.as_ptr()
            };
            // SAFETY: a live interface; the details are as many numbers as it is told, or null
            // and none, and are read before it returns.
            unsafe {
                (self.f.upload)(
                    self.user_stats,
                    board,
                    KEEP_BEST,
                    score,
                    at,
                    details.len() as i32,
                )
            }
        }

        pub fn download(&self, board: u64, page: ScorePage) -> u64 {
            let most = MAX_SCORE_ENTRIES;
            let (kind, start, end) = match page {
                ScorePage::Ranks { first, count } => {
                    let first = first.clamp(1, i32::MAX as u32 - most) as i32;
                    (0, first, first + count.clamp(1, most) as i32 - 1)
                }
                ScorePage::AroundPlayer { above, below } => {
                    let half = most / 2 - 1;
                    (1, -(above.min(half) as i32), below.min(half) as i32)
                }
                // Steam ignores the range for friends.
                ScorePage::Friends => (2, 0, 0),
            };
            // SAFETY: a call on a live interface with plain numbers.
            unsafe { (self.f.download)(self.user_stats, board, kind, start, end) }
        }

        pub fn score_entry(
            &self,
            entries: u64,
            index: i32,
            details: &mut [i32; MAX_SCORE_DETAILS],
        ) -> Option<Answer> {
            let mut entry = Answer([0; Answer::LEN]);
            // SAFETY: the entry is 28 or 32 bytes by the packing and the buffer 64; the details
            // have room for as many numbers as it is told.
            let ok = unsafe {
                (self.f.entry)(
                    self.user_stats,
                    entries,
                    index,
                    entry.0.as_mut_ptr().cast(),
                    details.as_mut_ptr(),
                    MAX_SCORE_DETAILS as i32,
                )
            };
            (ok != 0).then_some(entry)
        }

        /// `data` is at most [`MAX_CLOUD_FILE_BYTES`].
        pub fn file_write(&self, name: &CStr, data: &[u8]) -> bool {
            let Ok(len) = i32::try_from(data.len()) else {
                return false;
            };
            // SAFETY: a live interface, a zero-ended name, and `len` readable bytes.
            unsafe {
                (self.f.file_write)(self.storage, name.as_ptr(), data.as_ptr().cast(), len) != 0
            }
        }

        /// How many bytes were read into `out`.
        pub fn file_read(&self, name: &CStr, out: &mut [u8]) -> i32 {
            let Ok(len) = i32::try_from(out.len()) else {
                return 0;
            };
            // SAFETY: a live interface, a zero-ended name, and `len` writable bytes.
            unsafe { (self.f.file_read)(self.storage, name.as_ptr(), out.as_mut_ptr().cast(), len) }
        }

        pub fn file_exists(&self, name: &CStr) -> bool {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.file_exists)(self.storage, name.as_ptr()) != 0 }
        }

        pub fn file_size(&self, name: &CStr) -> i32 {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.file_size)(self.storage, name.as_ptr()) }
        }

        pub fn file_delete(&self, name: &CStr) -> bool {
            // SAFETY: a live interface and a zero-ended name.
            unsafe { (self.f.file_delete)(self.storage, name.as_ptr()) != 0 }
        }
    }

    /// Reads a callback's bytes. One shorter than its fields is passed over, never read past.
    pub fn decode(id: i32, data: &[u8]) -> Message {
        let f = Fields(data);
        let message = match id {
            layout::OVERLAY => f.u8(0).map(|open| Message::Overlay { open: open != 0 }),
            layout::CLOSING => Some(Message::Closing),
            layout::STATS_STORED => f
                .i32(layout::STATS_STORED_RESULT)
                .map(|result| Message::StatsStored { result }),
            layout::CALL_DONE if data.len() >= layout::CALL_DONE_SIZE => {
                f.u64(0).map(|call| Message::CallDone {
                    call,
                    id: f.i32(8).unwrap_or(0),
                    size: usize::try_from(f.i32(12).unwrap_or(0)).unwrap_or(0),
                })
            }
            _ => finding::decode(id, f).map(Message::Finding),
        };
        message.unwrap_or(Message::Other)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_short_callback_is_passed_over() {
            for id in [layout::OVERLAY, layout::STATS_STORED, layout::CALL_DONE] {
                assert!(matches!(decode(id, &[]), Message::Other), "{id}");
            }
            assert!(matches!(
                decode(layout::CALL_DONE, &[0; layout::CALL_DONE_SIZE - 1]),
                Message::Other
            ));
            assert!(matches!(
                decode(layout::OVERLAY, &[1]),
                Message::Overlay { open: true }
            ));
        }
    }
}
