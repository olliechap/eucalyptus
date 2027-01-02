//! What a game asks of the store it was bought from while it runs: achievements, cloud files,
//! leaderboards and the overlay (PLAT-46). [`PlatformServices`] is the one interface;
//! [`LocalStore`] is the stand-in that keeps everything on this machine, so a game without a
//! store runs the same code, and `steam::SteamStore` (the `steam` feature) talks to Steam.
//!
//! Call [`PlatformServices::pump`] once a frame. Slow answers (a posted score, a page of a
//! leaderboard) and news (the overlay opened) come back from it as [`ServiceEvent`]s, for a local
//! store too, so a game cannot come to depend on an answer arriving at once.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::joining::{
    JoinNews, JoinTarget, LobbyKind, LobbyMember, LobbyQuery, LobbyRefusal, ServerQuery, StoreId,
    StoreMessages,
};
use crate::local_town::{LocalTown, Townsman};
use crate::{known_dir, read_file, write_atomic, KnownDir, PlatformError};

/// The most bytes one cloud file may hold: 100 MiB, Steam's limit for one write.
pub const MAX_CLOUD_FILE_BYTES: usize = 100 << 20;
/// The longest cloud file, achievement or leaderboard name, in bytes.
pub const MAX_SERVICE_NAME: usize = 120;
/// The most entries one [`ScorePage`] gives.
pub const MAX_SCORE_ENTRIES: u32 = 100;
/// The most whole numbers kept with one score, Steam's limit
/// ([`PlatformServices::post_score_with`]).
pub const MAX_SCORE_DETAILS: usize = 64;

/// Which store answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKind {
    /// [`LocalStore`]: this machine only.
    Local,
    Steam,
}

/// Why a store call failed. A store never panics: a game with no Steam client, no licence or a
/// missing library gets one of these and chooses what to do.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum ServiceError {
    /// This store does not have it.
    #[error("this store has no {0}")]
    Unsupported(&'static str),
    /// The store's library is not there or the system could not load it.
    #[error("the store library {path} did not load: {message}")]
    Library { path: String, message: String },
    /// The library is another version: it lacks these functions.
    #[error("the store library {path} is not a version this engine supports ({supported}); it lacks {}", missing.join(", "))]
    WrongVersion {
        path: String,
        supported: &'static str,
        missing: Vec<String>,
    },
    /// The store's client program is not running, or the player is not signed in to it.
    #[error("the store's client is not running: {0}")]
    ClientNotRunning(String),
    /// The store refused to start: the player has no licence, or the client is too old.
    #[error("the store did not start: {0}")]
    NotStarted(String),
    /// The store says this is another game than the one set up.
    #[error("the store runs app {found}, not {expected}")]
    WrongApp { expected: u32, found: u32 },
    /// One store at a time: the last one is still alive.
    #[error("a store is already running in this process")]
    AlreadyStarted,
    /// A name with characters a store or a file system does not take.
    #[error("{0:?} is not a name a store takes")]
    BadName(String),
    /// A cloud file with nothing in it, or over [`MAX_CLOUD_FILE_BYTES`].
    #[error("a cloud file holds 1 byte to 100 MiB, not {0}")]
    BadSize(usize),
    /// More numbers with a score than [`MAX_SCORE_DETAILS`].
    #[error("a score keeps at most 64 numbers with it, not {0}")]
    TooManyDetails(usize),
    /// The store has no such leaderboard.
    #[error("the store has no leaderboard {0:?}")]
    NoBoard(String),
    /// The store let the player into no lobby.
    #[error("{0}")]
    Lobby(LobbyRefusal),
    /// The store said no and gives no reason.
    #[error("the store refused: {0}")]
    Refused(&'static str),
    /// The store answered with something this engine does not understand.
    #[error("the store's answer was not understood: {0}")]
    BadAnswer(String),
    /// The local store could not read or write its files.
    #[error("{0}")]
    Storage(String),
}

impl From<PlatformError> for ServiceError {
    fn from(err: PlatformError) -> Self {
        ServiceError::Storage(err.to_string())
    }
}

/// Names one question to a store; its answer carries the same id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServiceRequest(pub u64);

/// Which entries of a leaderboard to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScorePage {
    /// `count` entries from rank `first` (1 is the best).
    Ranks { first: u32, count: u32 },
    /// The player's entry with up to this many above and below it.
    AroundPlayer { above: u32, below: u32 },
    /// The player and their friends.
    Friends,
}

/// One line of a leaderboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoreEntry {
    /// 1 is the best.
    pub rank: u32,
    pub score: i32,
    /// The player's name as the store shows it. A store may still be fetching a stranger's name
    /// and gives its own placeholder until then.
    pub name: String,
    /// The entry belongs to the player of this game.
    pub is_player: bool,
    /// The numbers posted with the score ([`PlatformServices::post_score_with`]), often none.
    pub details: Vec<i32>,
}

/// What a leaderboard's numbers are, for the store's own pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScoreDisplay {
    #[default]
    Number,
    Seconds,
    Milliseconds,
}

/// A page the store shows over the game ([`PlatformServices::open_overlay`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayPage {
    /// The store page of the game with this id, such as the full game from its demo.
    Store(u32),
    /// The player's achievements in this game.
    Achievements,
    /// The player's friends.
    Friends,
}

/// Where the player's best score stands after a post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostedScore {
    /// The score beat the player's earlier best and was kept.
    pub improved: bool,
    /// The player's rank now, when the store says it (it does when the score improved).
    pub rank: Option<u32>,
}

/// Scores posted and still waiting to be sent ([`PlatformServices::scores_waiting`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScoresWaiting {
    pub count: usize,
    /// How long until the store's limit lets the next one go. Zero when only the one before it
    /// is in the way, or none waits.
    pub next: Duration,
}

/// What [`PlatformServices::pump`] hands back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceEvent {
    /// The store's overlay opened or closed over the game. The game decides whether to pause.
    Overlay { open: bool },
    /// The answer to [`PlatformServices::post_score`].
    ScorePosted {
        request: ServiceRequest,
        result: Result<PostedScore, ServiceError>,
    },
    /// The answer to [`PlatformServices::read_scores`], best first.
    Scores {
        request: ServiceRequest,
        result: Result<Vec<ScoreEntry>, ServiceError>,
    },
    /// The store could not save achievements to its servers. Unlock again to try once more.
    AchievementsNotSaved(ServiceError),
    /// The store's client is closing; later calls will fail.
    StoreClosing,
    /// News of tickets, lobbies, servers and invites (PLAT-47).
    Join(JoinNews),
}

/// The store a game runs under. One per process, used from one thread and pumped once a frame;
/// no call waits for a network.
pub trait PlatformServices {
    fn kind(&self) -> StoreKind;

    /// The player's name as the store shows it.
    fn player_name(&self) -> String;

    /// Runs the store's work for this frame and appends what happened to `out`, in order.
    fn pump(&mut self, out: &mut Vec<ServiceEvent>);

    /// Unlocks the achievement the store knows as `name`. Unlocking it again does nothing.
    fn unlock_achievement(&mut self, name: &str) -> Result<(), ServiceError>;

    /// Whether the player has the achievement.
    fn has_achievement(&mut self, name: &str) -> Result<bool, ServiceError>;

    /// Takes an achievement back, for a developer's test menu.
    fn clear_achievement(&mut self, name: &str) -> Result<(), ServiceError>;

    /// Replaces the cloud file `name` with `data`. A name is lower-case letters, digits,
    /// spaces and `-_./`, the same rule in every store.
    fn write_cloud_file(&mut self, name: &str, data: &[u8]) -> Result<(), ServiceError>;

    /// The cloud file `name`, or `None` when there is none.
    fn read_cloud_file(&mut self, name: &str) -> Result<Option<Vec<u8>>, ServiceError>;

    /// Deletes the cloud file `name`; `false` when there was none.
    fn delete_cloud_file(&mut self, name: &str) -> Result<bool, ServiceError>;

    /// Says that `board` may be missing and how to make it: one a day for a daily run, say. A
    /// post or a read makes it when the store has none by that name; one that is there keeps
    /// the order and the display it has. Call it before the board is first used. A
    /// [`LocalStore`] keeps no order with its scores, so there the last one given counts.
    ///
    /// On Steam such a board shows on its community pages only once it is given a name there.
    fn declare_board(
        &mut self,
        board: &str,
        order: ScoreOrder,
        display: ScoreDisplay,
    ) -> Result<(), ServiceError>;

    /// Posts a score to `board`, which keeps each player's best. The answer is a
    /// [`ServiceEvent::ScorePosted`].
    ///
    /// A store may limit how often scores are sent: Steam takes 10 in 10 minutes. More than that
    /// wait their turn while the game pumps ([`Self::scores_waiting`]). What still waits when
    /// the game closes is not sent, so a game that must not lose one keeps it in its save until
    /// it is answered and posts it again at the next start.
    fn post_score(&mut self, board: &str, score: i32) -> Result<ServiceRequest, ServiceError> {
        self.post_score_with(board, score, &[])
    }

    /// [`Self::post_score`] with up to [`MAX_SCORE_DETAILS`] whole numbers the game gives meaning
    /// to, such as the character and the time. They are kept with the score, so a score that is
    /// no better changes neither, and come back as [`ScoreEntry::details`].
    fn post_score_with(
        &mut self,
        board: &str,
        score: i32,
        details: &[i32],
    ) -> Result<ServiceRequest, ServiceError>;

    /// The posted scores not sent yet, and how long the next has to wait. A results page can say
    /// so instead of showing a rank that is not there.
    fn scores_waiting(&self) -> ScoresWaiting {
        ScoresWaiting::default()
    }

    /// Reads a page of `board`. The answer is a [`ServiceEvent::Scores`].
    fn read_scores(&mut self, board: &str, page: ScorePage)
        -> Result<ServiceRequest, ServiceError>;

    /// Opens a page of the store over the game; [`ServiceEvent::Overlay`] says when it is up. An
    /// error when there is no overlay, as with [`LocalStore`], or not yet, in the first seconds,
    /// or when the player turned it off: a game may then open a link instead.
    fn open_overlay(&mut self, _page: OverlayPage) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("overlay"))
    }

    /// Asks for a token that proves who the player is to the online service named `service`. The
    /// answer is a [`JoinNews::Ticket`]. A token is for that one service: a game server takes a
    /// [`Self::session_ticket`].
    fn sign_in_token(&mut self, _service: &str) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("sign-in token"))
    }

    /// Asks for a ticket that proves who the player is to the game server `server` and no other.
    /// The answer is a [`JoinNews::Ticket`]. The ticket stands for the player's stay: keep it
    /// until they leave the server, then [`Self::take_back_ticket`].
    fn session_ticket(&mut self, _server: StoreId) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("session ticket"))
    }

    /// Takes the ticket or token of `request` back, which tells its server the player left. One
    /// that is already gone is no error.
    fn take_back_ticket(&mut self, _request: ServiceRequest) {}

    /// The player's id in the store.
    fn player_id(&self) -> Result<StoreId, ServiceError> {
        Err(ServiceError::Unsupported("player id"))
    }

    /// Whether the player owns the add-on `id` and it is there.
    fn check_entitlement(&mut self, _id: &str) -> Result<bool, ServiceError> {
        Err(ServiceError::Unsupported("entitlement check"))
    }

    /// Shows `text` beside the player's name to their friends; an empty text takes it away. On
    /// Steam, text that starts with `#` names a line translated on the Steamworks site and shows
    /// in the friends list; any other shows only in a friend's "View game info".
    fn set_presence(&mut self, _text: &str) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("presence text"))
    }

    /// Lets friends press "Join game" to come to `server`, or takes that away. The server's
    /// address is then known to the player's friends.
    fn set_joinable(&mut self, _server: Option<JoinTarget>) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("join game"))
    }

    /// Makes a lobby for up to `most` players and puts the player in it. The answer is a
    /// [`JoinNews::LobbyEntered`].
    fn make_lobby(&mut self, _kind: LobbyKind, _most: u32) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Joins a lobby. The answer is a [`JoinNews::LobbyEntered`].
    fn join_lobby(&mut self, _lobby: StoreId) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    fn leave_lobby(&mut self, _lobby: StoreId) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Looks for public lobbies. The answer is a [`JoinNews::Lobbies`].
    fn find_lobbies(&mut self, _query: &LobbyQuery) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// The players in a lobby the player is in.
    fn lobby_members(&self, _lobby: StoreId) -> Result<Vec<LobbyMember>, ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Keeps `value` under `key` for everyone in the lobby to read. Only its owner may, and
    /// anyone who finds the lobby can read it: no password, no address of a player.
    fn set_lobby_data(
        &mut self,
        _lobby: StoreId,
        _key: &str,
        _value: &str,
    ) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// What the lobby keeps under `key`; empty when it keeps nothing. Its owner wrote it, who
    /// may be a stranger.
    fn lobby_data(&self, _lobby: StoreId, _key: &str) -> Result<String, ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Opens a lobby to new players or closes it. Only its owner may.
    fn set_lobby_open(&mut self, _lobby: StoreId, _open: bool) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Tells everyone in the lobby which server to play on. Each hears
    /// [`JoinNews::LobbyServer`]. Only its owner may.
    fn set_lobby_server(
        &mut self,
        _lobby: StoreId,
        _server: JoinTarget,
    ) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Opens the store's page for inviting friends to a lobby. It needs the overlay, as
    /// [`Self::open_overlay`] does.
    fn invite_to_lobby(&mut self, _lobby: StoreId) -> Result<(), ServiceError> {
        Err(ServiceError::Unsupported("lobbies"))
    }

    /// Looks for servers of this game. They come in parts, as [`JoinNews::Servers`]. A new search
    /// ends the one before it, which then says nothing more.
    fn find_servers(&mut self, _query: &ServerQuery) -> Result<ServiceRequest, ServiceError> {
        Err(ServiceError::Unsupported("server list"))
    }

    /// The store's messages to and from servers, for joining one. `None` when it has none.
    fn messages(&mut self) -> Option<&mut dyn StoreMessages> {
        None
    }
}

/// Checks a cloud file's name: every store and file system takes the same ones.
pub(crate) fn cloud_name(name: &str) -> Result<&str, ServiceError> {
    let chars = name
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b' ' | b'-' | b'_' | b'.' | b'/'));
    let parts = name
        .split('/')
        .all(|p| !p.is_empty() && p != "." && p != "..");
    if name.len() <= MAX_SERVICE_NAME && chars && parts {
        Ok(name)
    } else {
        Err(ServiceError::BadName(name.into()))
    }
}

/// Checks an achievement's or a leaderboard's name: printable, without a line break or a zero.
pub(crate) fn service_name(name: &str) -> Result<&str, ServiceError> {
    if name.is_empty() || name.len() > MAX_SERVICE_NAME || name.chars().any(char::is_control) {
        Err(ServiceError::BadName(name.into()))
    } else {
        Ok(name)
    }
}

pub(crate) fn score_details(details: &[i32]) -> Result<&[i32], ServiceError> {
    if details.len() > MAX_SCORE_DETAILS {
        Err(ServiceError::TooManyDetails(details.len()))
    } else {
        Ok(details)
    }
}

pub(crate) fn cloud_size(data: &[u8]) -> Result<(), ServiceError> {
    if data.is_empty() || data.len() > MAX_CLOUD_FILE_BYTES {
        Err(ServiceError::BadSize(data.len()))
    } else {
        Ok(())
    }
}

/// Which end of a leaderboard is the best. A real store keeps this with the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScoreOrder {
    #[default]
    HighestFirst,
    /// For times.
    LowestFirst,
}

/// The stand-in for a store: achievements, cloud files and the player's own best scores, in a
/// folder on this machine. Its leaderboards hold one entry, the player's. Nothing kept here is
/// ever sent to a real store later.
pub struct LocalStore {
    dir: PathBuf,
    player: String,
    lowest_first: Vec<String>,
    next: u64,
    events: Vec<ServiceEvent>,
    /// The town it is in, and who it is there.
    town: Option<Townsman>,
}

impl LocalStore {
    /// The store of the application `app`, in `local_store` beside its saves folder. It is outside
    /// [`KnownDir::Saves`], so a store's automatic cloud set up for the saves never copies it.
    pub fn for_app(app: &str) -> Result<Self, ServiceError> {
        let saves = known_dir(app, KnownDir::Saves)?;
        let beside = saves.parent().unwrap_or(&saves);
        Ok(Self::at(beside.join("local_store")))
    }

    /// A store in `dir`, which is made when something is first kept.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            player: "Player".into(),
            lowest_first: Vec::new(),
            next: 0,
            events: Vec::new(),
            town: None,
        }
    }

    /// Puts the player in `town` as `id`, where they find and join the servers that are in it
    /// too. The store answers as a real one does, and nothing leaves this process.
    pub fn in_town(mut self, town: &LocalTown, id: StoreId) -> Self {
        self.town = Some(Townsman::new(town, id));
        self
    }

    fn town(&mut self) -> Result<&mut Townsman, ServiceError> {
        self.town
            .as_mut()
            .ok_or(ServiceError::Unsupported("other players"))
    }

    pub fn with_player_name(mut self, name: impl Into<String>) -> Self {
        self.player = name.into();
        self
    }

    /// Which end of `board` is the best; a board not named here is highest first.
    pub fn with_board(mut self, board: &str, order: ScoreOrder) -> Self {
        self.set_order(board, order);
        self
    }

    fn set_order(&mut self, board: &str, order: ScoreOrder) {
        self.lowest_first.retain(|b| b != board);
        if order == ScoreOrder::LowestFirst {
            self.lowest_first.push(board.into());
        }
    }

    fn achievements_path(&self) -> PathBuf {
        self.dir.join("achievements.txt")
    }

    fn achievements(&self) -> Result<Vec<String>, ServiceError> {
        let bytes = read_if_there(&self.achievements_path())?.unwrap_or_default();
        Ok(String::from_utf8_lossy(&bytes)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    fn keep_achievements(&self, names: &[String]) -> Result<(), ServiceError> {
        let mut text = names.join("\n");
        text.push('\n');
        Ok(write_atomic(&self.achievements_path(), text.as_bytes())?)
    }

    /// One flat file per cloud file. `+` is in no name and stands for `/`; the prefix and the
    /// ending keep a name from being one Windows reserves (`con`) or trims (a last dot).
    fn cloud_path(&self, name: &str) -> PathBuf {
        let flat = name.replace('/', "+");
        self.dir.join("cloud").join(format!("f-{flat}.bin"))
    }

    /// A board's name can hold any character, so its file is named in hex.
    fn board_path(&self, board: &str) -> PathBuf {
        let hex: String = board.bytes().map(|b| format!("{b:02x}")).collect();
        self.dir.join("scores").join(format!("{hex}.txt"))
    }

    /// The player's best and its details: the file is the score, then each detail.
    fn best(&self, board: &str) -> Result<Option<(i32, Vec<i32>)>, ServiceError> {
        let Some(bytes) = read_if_there(&self.board_path(board))? else {
            return Ok(None);
        };
        // A damaged file counts as no score: the next post writes it whole again.
        let text = String::from_utf8_lossy(&bytes);
        let numbers: Option<Vec<i32>> = text.split_whitespace().map(|n| n.parse().ok()).collect();
        Ok(numbers
            .and_then(|n| n.split_first().map(|(&score, rest)| (score, rest.to_vec())))
            .filter(|(_, details)| details.len() <= MAX_SCORE_DETAILS))
    }

    fn keep_score(
        &self,
        board: &str,
        score: i32,
        details: &[i32],
    ) -> Result<PostedScore, ServiceError> {
        let lowest = self.lowest_first.iter().any(|b| b == board);
        let improved =
            self.best(board)?
                .is_none_or(|(best, _)| if lowest { score < best } else { score > best });
        if improved {
            let mut text = score.to_string();
            for detail in details {
                text.push(' ');
                text.push_str(&detail.to_string());
            }
            write_atomic(&self.board_path(board), text.as_bytes())?;
        }
        Ok(PostedScore {
            improved,
            rank: Some(1),
        })
    }

    fn request(&mut self) -> ServiceRequest {
        self.next += 1;
        ServiceRequest(self.next)
    }
}

/// A file's bytes, or `None` when it is not there.
fn read_if_there(path: &Path) -> Result<Option<Vec<u8>>, ServiceError> {
    match read_file(path) {
        Ok(bytes) => Ok(Some(bytes)),
        #[cfg(not(target_arch = "wasm32"))]
        Err(err) if path.exists() => Err(err.into()),
        Err(_) => Ok(None),
    }
}

impl PlatformServices for LocalStore {
    fn kind(&self) -> StoreKind {
        StoreKind::Local
    }

    fn player_name(&self) -> String {
        self.player.clone()
    }

    fn pump(&mut self, out: &mut Vec<ServiceEvent>) {
        out.append(&mut self.events);
    }

    fn unlock_achievement(&mut self, name: &str) -> Result<(), ServiceError> {
        let name = service_name(name)?;
        let mut names = self.achievements()?;
        if names.iter().any(|n| n == name) {
            return Ok(());
        }
        names.push(name.into());
        self.keep_achievements(&names)
    }

    fn has_achievement(&mut self, name: &str) -> Result<bool, ServiceError> {
        let name = service_name(name)?;
        Ok(self.achievements()?.iter().any(|n| n == name))
    }

    fn clear_achievement(&mut self, name: &str) -> Result<(), ServiceError> {
        let name = service_name(name)?;
        let mut names = self.achievements()?;
        let before = names.len();
        names.retain(|n| n != name);
        if names.len() == before {
            return Ok(());
        }
        self.keep_achievements(&names)
    }

    fn write_cloud_file(&mut self, name: &str, data: &[u8]) -> Result<(), ServiceError> {
        cloud_size(data)?;
        Ok(write_atomic(&self.cloud_path(cloud_name(name)?), data)?)
    }

    fn read_cloud_file(&mut self, name: &str) -> Result<Option<Vec<u8>>, ServiceError> {
        // A deleted file is an empty one where the platform has no delete.
        Ok(read_if_there(&self.cloud_path(cloud_name(name)?))?.filter(|b| !b.is_empty()))
    }

    fn delete_cloud_file(&mut self, name: &str) -> Result<bool, ServiceError> {
        if self.read_cloud_file(name)?.is_none() {
            return Ok(false);
        }
        let path = self.cloud_path(name);
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::remove_file(&path).map_err(|e| PlatformError::io(&path, e))?;
        #[cfg(target_arch = "wasm32")]
        write_atomic(&path, &[])?;
        Ok(true)
    }

    fn declare_board(
        &mut self,
        board: &str,
        order: ScoreOrder,
        _display: ScoreDisplay,
    ) -> Result<(), ServiceError> {
        self.set_order(service_name(board)?, order);
        Ok(())
    }

    fn post_score_with(
        &mut self,
        board: &str,
        score: i32,
        details: &[i32],
    ) -> Result<ServiceRequest, ServiceError> {
        let board = service_name(board)?;
        let result = self.keep_score(board, score, score_details(details)?);
        let request = self.request();
        self.events
            .push(ServiceEvent::ScorePosted { request, result });
        Ok(request)
    }

    fn read_scores(
        &mut self,
        board: &str,
        page: ScorePage,
    ) -> Result<ServiceRequest, ServiceError> {
        let board = service_name(board)?;
        let shows_first = match page {
            ScorePage::Ranks { first, count } => first <= 1 && count > 0,
            ScorePage::AroundPlayer { .. } | ScorePage::Friends => true,
        };
        let result = self.best(board).map(|best| {
            best.filter(|_| shows_first)
                .map(|(score, details)| ScoreEntry {
                    rank: 1,
                    score,
                    name: self.player.clone(),
                    is_player: true,
                    details,
                })
                .into_iter()
                .collect()
        });
        let request = self.request();
        self.events.push(ServiceEvent::Scores { request, result });
        Ok(request)
    }

    fn player_id(&self) -> Result<StoreId, ServiceError> {
        self.town
            .as_ref()
            .map(Townsman::id)
            .ok_or(ServiceError::Unsupported("player id"))
    }

    fn session_ticket(&mut self, server: StoreId) -> Result<ServiceRequest, ServiceError> {
        self.town()?;
        let request = self.request();
        let ticket = self.town()?.ticket(request, server);
        self.events.push(ServiceEvent::Join(JoinNews::Ticket {
            request,
            result: Ok(ticket),
        }));
        Ok(request)
    }

    fn take_back_ticket(&mut self, request: ServiceRequest) {
        if let Some(town) = &mut self.town {
            town.take_back(request);
        }
    }

    fn find_servers(&mut self, query: &ServerQuery) -> Result<ServiceRequest, ServiceError> {
        let found = self.town()?.find(query);
        let request = self.request();
        self.events.push(ServiceEvent::Join(JoinNews::Servers {
            request,
            found,
            done: true,
        }));
        Ok(request)
    }

    fn messages(&mut self) -> Option<&mut dyn StoreMessages> {
        self.town.as_mut().map(|t| t as &mut dyn StoreMessages)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn store(name: &str) -> LocalStore {
        let dir = std::env::temp_dir().join(format!("euc_services_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        LocalStore::at(dir).with_player_name("Ash")
    }

    #[test]
    fn a_local_store_keeps_achievements_and_cloud_files() {
        let mut s = store("keeps");
        assert!(!s.has_achievement("ACH_FIRST").unwrap());
        s.unlock_achievement("ACH_FIRST").unwrap();
        s.unlock_achievement("ACH_FIRST").unwrap();
        s.unlock_achievement("ACH_SECOND").unwrap();
        s.clear_achievement("ACH_SECOND").unwrap();
        s.write_cloud_file("runs/con", b"one").unwrap();
        s.write_cloud_file("runs/con", b"two").unwrap();
        // Another start of the game finds them.
        let mut s = LocalStore::at(s.dir.clone());
        assert_eq!(s.achievements().unwrap(), ["ACH_FIRST"]);
        assert_eq!(s.read_cloud_file("runs/con").unwrap().unwrap(), b"two");
        assert_eq!(s.read_cloud_file("runs").unwrap(), None);
        assert!(s.delete_cloud_file("runs/con").unwrap());
        assert!(!s.delete_cloud_file("runs/con").unwrap());
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn a_name_that_not_every_store_takes_is_refused() {
        let mut s = store("names");
        for bad in ["", "/a", "a/", "../a", "a//b", "A", "a\\b", "a+b", "a:b"] {
            let refused = Err(ServiceError::BadName(bad.into()));
            assert_eq!(s.write_cloud_file(bad, b"x"), refused, "{bad:?}");
        }
        assert_eq!(s.write_cloud_file("a", b""), Err(ServiceError::BadSize(0)));
        assert!(s.unlock_achievement("two\nlines").is_err());
        assert!(s.post_score(&"x".repeat(MAX_SERVICE_NAME + 1), 1).is_err());
        assert!(!s.dir.exists());
    }

    #[test]
    fn a_local_board_keeps_the_best_score_and_answers_on_the_next_pump() {
        let mut s = store("scores").with_board("Fastest", ScoreOrder::LowestFirst);
        let mut improved = |board: &str, score| {
            let asked = s.post_score(board, score).unwrap();
            let mut out = Vec::new();
            s.pump(&mut out);
            match out.as_slice() {
                [ServiceEvent::ScorePosted {
                    request,
                    result: Ok(posted),
                }] if *request == asked => posted.improved,
                other => panic!("{other:?}"),
            }
        };
        assert!(improved("Kills", 10));
        assert!(!improved("Kills", 9));
        assert!(improved("Kills", 11));
        assert!(improved("Fastest", 60));
        assert!(!improved("Fastest", 61));
        assert!(improved("Fastest", 59));

        let mut read = |board: &str, page| {
            s.read_scores(board, page).unwrap();
            let mut out = Vec::new();
            s.pump(&mut out);
            match out.pop() {
                Some(ServiceEvent::Scores { result, .. }) => result.unwrap(),
                other => panic!("{other:?}"),
            }
        };
        let page = |first| ScorePage::Ranks { first, count: 10 };
        let entries = read("Kills", page(1));
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].score, entries[0].rank), (11, 1));
        assert_eq!(entries[0].name, "Ash");
        assert_eq!(read("Fastest", ScorePage::Friends)[0].score, 59);
        assert!(read("Kills", page(2)).is_empty());
        assert!(read("Nobody", page(1)).is_empty());
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn a_local_board_keeps_the_details_of_the_best_score() {
        let mut s = store("details");
        s.declare_board("Daily 1", ScoreOrder::LowestFirst, ScoreDisplay::Seconds)
            .unwrap();
        let most = [i32::MIN; MAX_SCORE_DETAILS];
        s.post_score_with("Daily 1", 90, &most).unwrap();
        s.post_score_with("Daily 1", 60, &[3, -7]).unwrap();
        s.post_score_with("Daily 1", 61, &[4]).unwrap();
        s.post_score("Kills", 5).unwrap();
        assert_eq!(
            s.post_score_with("Kills", 6, &[0; MAX_SCORE_DETAILS + 1]),
            Err(ServiceError::TooManyDetails(MAX_SCORE_DETAILS + 1))
        );
        assert_eq!(s.best("Daily 1").unwrap(), Some((60, vec![3, -7])));
        assert_eq!(s.best("Kills").unwrap(), Some((5, vec![])));
        // A damaged file is no score.
        std::fs::write(s.board_path("Kills"), "5 x").unwrap();
        assert_eq!(s.best("Kills").unwrap(), None);
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn what_no_store_does_yet_says_so() {
        let mut s = store("later");
        assert!(matches!(
            s.sign_in_token("accounts"),
            Err(ServiceError::Unsupported(_))
        ));
        assert!(matches!(
            s.check_entitlement("dlc"),
            Err(ServiceError::Unsupported(_))
        ));
        assert!(matches!(
            s.set_presence("In a run"),
            Err(ServiceError::Unsupported(_))
        ));
        assert!(matches!(
            s.open_overlay(OverlayPage::Store(480)),
            Err(ServiceError::Unsupported(_))
        ));
    }

    /// The folder is beside the saves, never inside them.
    #[test]
    fn the_local_store_is_outside_the_saves_folder() {
        let store = LocalStore::for_app("Euc Services Test").unwrap();
        let saves = known_dir("Euc Services Test", KnownDir::Saves).unwrap();
        assert!(!store.dir.starts_with(&saves));
        assert_eq!(store.dir.parent(), saves.parent());
    }
}
