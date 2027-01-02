//! A dedicated server that players run themselves (ONLN-35): a settings file and a ban file they
//! edit, a console they type in, and a store that lists the server and vouches for who comes.
//!
//! ```text
//! let settings = HostedSettings::load_or_create(&beside_program("server.txt")?, &game)?;
//! let bans = BanFile::at(beside_program("bans.txt")?);
//! let hosted = HostedServer::start(settings, bans, game)?;
//! let endpoint = Endpoint::bind_udp(hosted.endpoint_desc(layout), hosted.bind_address())?;
//! let mut host = DedicatedServerHost::new(/* with that endpoint */)?;
//! hosted.run(&mut host, &mut SystemLoopClock::new(euc_platform::now_ns), |_, _| {})?;
//! ```
//!
//! A player's id at the store is personal. It goes to the ban file and to the console, where the
//! operator asks for it, and never to a log or to telemetry.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write as _};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, PoisonError};

use euc_direct_join::{DeskDesc, DeskHandle, DeskNews, DirectJoinPlugin, JoinDesk, Refusal};
use euc_kernel::{KernelError, LoopClock, ServerRunSummary, TickReport};
use euc_platform::joining::{ServerListing, MAX_PLAYER_NAME};
use euc_platform::{report, LocalServer, PlatformError, ServiceError, StoreKind};
use euc_transport::{
    ChannelLayout, ConnectionId, DisconnectReason, EndpointDesc, PlayerIdentity, TransportError,
};

use crate::DedicatedServerHost;

mod bans;
mod settings;

pub use bans::BanFile;
pub use settings::HostedSettings;

/// How long a player has to connect once they are let in, in seconds.
const TOKEN_S: u64 = 30;
/// How long a player may be silent before they are gone, in seconds.
const TIMEOUT_S: u16 = 10;
/// Connections beyond the players' own, for those who come back before the old one is gone.
const SPARE_CONNECTIONS: u32 = 16;
/// The most connections an endpoint holds.
const MOST_CONNECTIONS: u32 = 10_000;
/// The most console lines waiting for a tick.
const MOST_LINES: usize = 64;

const HELP: &str = "\
players              who is in, with the id to ban or kick them by
kick <id>            send a player away; they may come back
ban <id> [note]      send a player away and keep them out
unban <id>           let a banned player in again
password [text]      change the password for the next players; with no text, ask for none
reload               read the ban file again
status               how many came and were refused
stop                 close the server";

/// A setting of the game's own in the settings file.
#[derive(Clone, Copy, Debug)]
pub struct GameKey {
    pub key: &'static str,
    /// One line, written above it in a new file.
    pub help: &'static str,
    pub default: &'static str,
}

/// What the game says of itself.
#[derive(Clone, Debug)]
pub struct HostedGame {
    /// The game's id at the store.
    pub app_id: u32,
    /// The one its endpoints use.
    pub protocol_id: u64,
    /// Four numbers with points between, such as `1.4.0.0`.
    pub version: String,
    /// One line that says which game this is.
    pub description: String,
    /// The most players a server may have.
    pub most_players: u32,
    /// The map, ports and own settings a new settings file starts with.
    pub map: String,
    pub port: u16,
    pub query_port: u16,
    pub keys: Vec<GameKey>,
}

/// A file in the program's own folder. A server that a system service starts runs in some other
/// one, and would find no settings and no bans there.
pub fn beside_program(name: &str) -> Result<PathBuf, HostedError> {
    std::env::current_exe()
        .map(|program| program.with_file_name(name))
        .map_err(|err| HostedError::File(format!("where the program is: {err}")))
}

/// Why a hosted server does not start, or a file of its operator's was not read or written.
#[derive(Debug, thiserror::Error)]
pub enum HostedError {
    #[error("{file}, line {line}: {why}")]
    Line {
        file: String,
        line: usize,
        why: String,
    },
    #[error("{0} names a player of another store than this server's")]
    OtherStore(String),
    #[error("a server has at most {most} players, and the game asks for {asked}")]
    TooManyPlayers { asked: u32, most: u32 },
    #[error("{0}")]
    File(String),
    #[error("{0}")]
    Platform(#[from] PlatformError),
    #[error("the store: {0}")]
    Store(#[from] ServiceError),
    #[error("{0}")]
    Transport(#[from] TransportError),
    #[error("{0}")]
    Kernel(#[from] KernelError),
}

/// The store the server belongs to.
enum Store {
    #[cfg(feature = "hosted-steam")]
    Steam(Box<euc_platform::steam::SteamServer>),
    Town(LocalServer),
}

/// How many came, for `status`.
#[derive(Clone, Debug, Default)]
struct Counts {
    let_in: u32,
    sent_away: u32,
    refused: BTreeMap<String, u32>,
}

/// A server that a player runs: see the [module](self)'s note.
pub struct HostedServer {
    settings: HostedSettings,
    game: HostedGame,
    bans: BanFile,
    store: Store,
    /// Until [`Self::open`] gives it to the host.
    new_desk: Option<JoinDesk>,
    key: euc_transport::Key,
    desk: Option<DeskHandle>,
    /// Bans that could not be written.
    unwritten: BTreeSet<PlayerIdentity>,
    names: BTreeMap<ConnectionId, String>,
    bots: u32,
    counts: Counts,
    news: Vec<DeskNews>,
    lines: Option<Receiver<String>>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for HostedServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostedServer")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl HostedServer {
    /// Starts the store's side of the server on Steam, and reads the ban file. Steam signs in
    /// while the server runs. Call
    /// [`run_with_app_id`](euc_platform::steam::run_with_app_id) first in `main`.
    #[cfg(feature = "hosted-steam")]
    pub fn start(
        settings: HostedSettings,
        bans: BanFile,
        game: HostedGame,
    ) -> Result<Self, HostedError> {
        use euc_platform::steam::{AccountToken, SteamServer, SteamServerDesc};
        let token = settings.account_token.clone();
        let steam = SteamServer::start(&SteamServerDesc {
            ip: settings.address,
            version: game.version.clone(),
            description: game.description.clone(),
            account: (!token.is_empty()).then_some(AccountToken(token)),
            ..SteamServerDesc::new(game.app_id, settings.port, settings.query_port)
        })?;
        Self::new(settings, bans, game, Store::Steam(Box::new(steam)))
    }

    /// The same in a [`LocalTown`](euc_platform::LocalTown), for tests and for work on the game
    /// with no store.
    pub fn start_in_town(
        settings: HostedSettings,
        bans: BanFile,
        game: HostedGame,
        town: LocalServer,
    ) -> Result<Self, HostedError> {
        Self::new(settings, bans, game, Store::Town(town))
    }

    fn new(
        settings: HostedSettings,
        bans: BanFile,
        game: HostedGame,
        store: Store,
    ) -> Result<Self, HostedError> {
        let most = MOST_CONNECTIONS - SPARE_CONNECTIONS;
        if game.most_players > most {
            let asked = game.most_players;
            return Err(HostedError::TooManyPlayers { asked, most });
        }
        let mut desk = JoinDesk::new(DeskDesc {
            protocol_id: game.protocol_id,
            store: store.kind(),
            max_players: settings.max_players as usize,
            password: settings.password.clone(),
            token_s: TOKEN_S,
            timeout_s: TIMEOUT_S,
        })?;
        let banned = store.bans(&bans)?;
        report!("{} bans in {}", banned.len(), settings::full(bans.path()));
        for player in banned {
            desk.ban(player);
        }
        Ok(Self {
            settings,
            game,
            bans,
            store,
            key: desk.endpoint_key(),
            new_desk: Some(desk),
            desk: None,
            unwritten: BTreeSet::new(),
            names: BTreeMap::new(),
            bots: 0,
            counts: Counts::default(),
            news: Vec::new(),
            lines: None,
            stop: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn settings(&self) -> &HostedSettings {
        &self.settings
    }

    /// Where to bind the endpoint.
    pub fn bind_address(&self) -> SocketAddr {
        self.settings.bind_address().into()
    }

    /// What to bind the endpoint with. Only tokens this server makes open it.
    pub fn endpoint_desc(&self, channels: ChannelLayout) -> EndpointDesc {
        let mut desc = EndpointDesc::server(self.game.protocol_id, channels, self.key);
        desc.public_addrs = vec![JoinDesk::public_address()];
        let places = self.settings.max_players.saturating_add(SPARE_CONNECTIONS);
        desc.config.max_connections = desc.config.max_connections.max(places);
        desc
    }

    /// Lets players in to `host`, which has the endpoint made with [`Self::endpoint_desc`], and
    /// lists the server. [`Self::run`] does this.
    pub fn open(&mut self, host: &mut DedicatedServerHost) -> Result<(), HostedError> {
        let Some(desk) = self.new_desk.take() else {
            return Ok(());
        };
        let plugin = DirectJoinPlugin::new(
            host.endpoint().clone(),
            host.events().clone(),
            host.poll_time().clone(),
            desk,
        );
        host.app_mut().add_plugin(&plugin)?;
        self.desk = Some(plugin.handle());
        self.list()
    }

    /// Says the map and the number of bots in the list, when they change.
    pub fn set_match(&mut self, map: &str, bots: u32) -> Result<(), HostedError> {
        self.settings.map = map.into();
        self.bots = bots;
        self.list()
    }

    fn list(&mut self) -> Result<(), HostedError> {
        let s = &self.settings;
        let listing = ServerListing {
            name: s.name.clone(),
            map: s.map.clone(),
            max_players: s.max_players,
            bots: self.bots,
            password: !s.password.is_empty(),
            tags: s.tags.clone(),
        };
        match &mut self.store {
            #[cfg(feature = "hosted-steam")]
            Store::Steam(steam) => {
                steam.set_listing(&listing)?;
                steam.set_listed(s.listed);
            }
            Store::Town(town) => town.set_listing(s.listed.then_some(&listing))?,
        }
        Ok(())
    }

    /// Runs the host until `stop` is typed or the process is asked to end, with a console on
    /// standard input. `on_tick` is the game's, after the server's own work each tick.
    pub fn run(
        mut self,
        host: &mut DedicatedServerHost,
        clock: &mut impl LoopClock,
        mut on_tick: impl FnMut(&mut Self, &TickReport),
    ) -> Result<ServerRunSummary, HostedError> {
        self.open(host)?;
        self.open_console();
        // Windows has no such signal; there, the operator types `stop`.
        let _ = euc_platform::install_stop_signals();
        report!(
            "{} is open on UDP port {}. Type `help` for what you can do here.",
            self.settings.name,
            self.settings.port
        );
        let stop = self.stop_flag();
        let done = host.run(
            clock,
            || stop.load(Ordering::Relaxed) || euc_platform::stop_requested().is_some(),
            |tick| {
                self.tick();
                on_tick(&mut self, tick);
            },
        );
        self.close(host);
        Ok(done?)
    }

    /// Set it to close the server at the next tick.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }

    /// Takes lines from standard input as commands from now on.
    pub fn open_console(&mut self) {
        let (to, lines) = sync_channel(MOST_LINES);
        // It waits in a read until the process ends, or standard input does.
        let thread = std::thread::Builder::new().name("euc-console".into());
        let started = thread.spawn(move || {
            for line in std::io::stdin().lines() {
                let line = match line {
                    Ok(line) => line,
                    // One line in another encoding is no reason to stop listening.
                    Err(err) if err.kind() == ErrorKind::InvalidData => {
                        report!("that line is not UTF-8 text, so nothing was done");
                        continue;
                    }
                    Err(err) => {
                        report!("the console ended: {err}");
                        return;
                    }
                };
                if to.send(line).is_err() {
                    return;
                }
            }
        });
        match started {
            Ok(_) => self.lines = Some(lines),
            Err(err) => report!("no console: {err}"),
        }
    }

    /// The server's own work, once a tick: the store, players on their way in, and the console.
    /// [`Self::run`] calls it.
    pub fn tick(&mut self) {
        let Some(desk) = &self.desk else { return };
        match &mut self.store {
            #[cfg(feature = "hosted-steam")]
            Store::Steam(steam) => {
                let mut said = Vec::new();
                steam.pump(&mut said);
                for news in said {
                    report!("{}", steam_line(news));
                }
                desk.pump(&mut **steam, &mut self.news);
            }
            Store::Town(town) => desk.pump(town, &mut self.news),
        }
        for news in self.news.drain(..) {
            match news {
                DeskNews::LetIn => self.counts.let_in += 1,
                DeskNews::SentAway(_) => self.counts.sent_away += 1,
                DeskNews::Refused(why) => {
                    *self.counts.refused.entry(why.to_string()).or_default() += 1;
                    if why == Refusal::StoreAway {
                        tracing::warn!("a player could not be checked: the store is away");
                    }
                }
            }
        }
        while let Some(Ok(line)) = self.lines.as_ref().map(Receiver::try_recv) {
            // Standard output is the operator's window, not a log.
            // It may be gone, as a closed pipe is.
            let _ = writeln!(std::io::stdout(), "{}", self.command(&line));
        }
    }

    /// What `players` calls a connection: the name the game knows them by.
    pub fn set_name(&mut self, connection: ConnectionId, name: &str) {
        let name = euc_platform::joining::clean_text(name, MAX_PLAYER_NAME);
        if let Some(desk) = &self.desk {
            let desk = desk.desk();
            self.names.retain(|c, _| desk.player(*c).is_some());
        }
        self.names.insert(connection, name);
    }

    /// Who a connection is.
    pub fn player(&self, connection: ConnectionId) -> Option<PlayerIdentity> {
        self.desk.as_ref()?.desk().player(connection)
    }

    /// Does what the operator typed and says how it went. The answer may hold players' ids: show
    /// it to the operator and keep it nowhere.
    pub fn command(&mut self, line: &str) -> String {
        let line = line.trim();
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let Some(desk) = self.desk.clone() else {
            return "the server is not open yet".into();
        };
        let (id, note) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let who = id.parse::<PlayerIdentity>();
        let who = match who {
            Ok(who) if !self.store.knows(who) => Err("that is a player of another store".into()),
            who => who.map_err(|_| format!("`{word}` takes an id, such as steam:1234")),
        };
        match word {
            "" => String::new(),
            "help" => HELP.into(),
            "players" => {
                let players: Vec<_> = desk.desk().players().collect();
                let mut out = format!("{} of {}", players.len(), self.settings.max_players);
                for (connection, who) in players {
                    let name = self.names.get(&connection).map_or("", String::as_str);
                    out.push_str(format!("\n{who} {name}").trim_end());
                }
                out
            }
            "kick" => match who {
                Ok(who) => {
                    let mut desk = desk.desk();
                    if desk.players().any(|(_, player)| player == who) {
                        desk.kick(who);
                        "done".into()
                    } else {
                        "they are not in".into()
                    }
                }
                Err(why) => why,
            },
            "ban" => match who {
                Ok(who) => {
                    desk.desk().ban(who);
                    match self.bans.add(who, note) {
                        Ok(()) => "done".into(),
                        Err(err) => {
                            self.unwritten.insert(who);
                            format!("banned until the server stops, not written: {err}")
                        }
                    }
                }
                Err(why) => why,
            },
            "unban" => match who {
                Ok(who) => {
                    desk.desk().unban(who);
                    self.unwritten.remove(&who);
                    match self.bans.remove(who) {
                        Ok(true) => "done".into(),
                        Ok(false) => "they were not in the ban file".into(),
                        Err(err) => format!("may come in until the server stops: {err}"),
                    }
                }
                Err(why) => why,
            },
            "reload" => match self.store.bans(&self.bans) {
                Ok(bans) => {
                    let mut desk = desk.desk();
                    for old in desk.bans().collect::<Vec<_>>() {
                        desk.unban(old);
                    }
                    let n = bans.len();
                    for player in bans.into_iter().chain(self.unwritten.iter().copied()) {
                        desk.ban(player);
                    }
                    format!("{n} in the ban file")
                }
                Err(err) => format!("the bans stay as they were: {err}"),
            },
            "password" => match desk.desk().set_password(rest) {
                Ok(()) => {
                    self.settings.password = rest.into();
                    match self.list() {
                        Ok(()) => "done, until the server stops".into(),
                        Err(err) => format!("done, but the list does not show it: {err}"),
                    }
                }
                Err(err) => err.to_string(),
            },
            "status" => {
                let mut out = format!(
                    "{} of {} players; {} let in, {} sent away",
                    desk.desk().players().count(),
                    self.settings.max_players,
                    self.counts.let_in,
                    self.counts.sent_away
                );
                for (why, n) in &self.counts.refused {
                    out.push_str(&format!("\n{n} refused: {why}"));
                }
                out
            }
            "stop" => {
                self.stop.store(true, Ordering::Relaxed);
                "closing".into()
            }
            _ => format!("no command `{word}`; type `help`"),
        }
    }

    /// Says goodbye to everyone, ends every ticket's check and takes the server off the list.
    /// [`Self::run`] does this when the loop has ended.
    pub fn close(&mut self, host: &DedicatedServerHost) {
        let Some(desk) = self.desk.take() else {
            return;
        };
        match &mut self.store {
            #[cfg(feature = "hosted-steam")]
            Store::Steam(steam) => {
                steam.set_listed(false);
                desk.desk().close(&mut **steam);
            }
            Store::Town(town) => desk.desk().close(town),
        }
        let now = *host
            .poll_time()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Ok(mut endpoint) = host.endpoint().lock() else {
            return;
        };
        let all: Vec<_> = endpoint.connections().map(|c| c.id()).collect();
        for connection in all {
            endpoint.disconnect(connection, DisconnectReason::Closed);
        }
        if let Err(err) = endpoint.flush(now) {
            report!("players were not told that the server closes: {err}");
        }
    }
}

impl Store {
    fn kind(&self) -> StoreKind {
        match self {
            #[cfg(feature = "hosted-steam")]
            Store::Steam(_) => StoreKind::Steam,
            Store::Town(_) => StoreKind::Local,
        }
    }

    /// Whether `who` can be one of this store's players.
    fn knows(&self, who: PlayerIdentity) -> bool {
        match self.kind() {
            StoreKind::Steam => matches!(who, PlayerIdentity::Steam(_)),
            StoreKind::Local => matches!(who, PlayerIdentity::Local(_)),
        }
    }

    /// The ban file's players. One of another store is an error, since that ban would hold for
    /// nobody.
    fn bans(&self, bans: &BanFile) -> Result<Vec<PlayerIdentity>, HostedError> {
        let players = bans.read()?;
        if players.iter().all(|who| self.knows(*who)) {
            Ok(players)
        } else {
            Err(HostedError::OtherStore(bans.path().display().to_string()))
        }
    }
}

#[cfg(feature = "hosted-steam")]
fn steam_line(news: euc_platform::steam::SteamServerNews) -> &'static str {
    use euc_platform::steam::SteamServerNews;
    match news {
        SteamServerNews::SignedIn(_) => "Steam knows this server. Players can come in.",
        SteamServerNews::NotSignedIn { trying: true } => {
            "Steam did not take the server yet, and is trying again."
        }
        SteamServerNews::NotSignedIn { trying: false } => {
            "Steam did not take the server. Check `account_token`, then start again."
        }
        SteamServerNews::SignedOut => {
            "Steam is out of reach. Players stay; new ones have to wait until it is back."
        }
    }
}
