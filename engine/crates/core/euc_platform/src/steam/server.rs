//! [`SteamServer`]: Steam for a dedicated server. It signs the server in, lists it for players to
//! find, checks the tickets of players who want in, and carries the messages they ask with
//! (PLAT-54, the `steam-server` feature).

use std::ffi::{c_char, c_void, CStr, CString};
use std::fmt;
use std::marker::PhantomData;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use super::flat::{
    all_found, functions, library_path, open_library, start_message, CBool, Claim, Fields,
    MessageFunctions, Messages, Pipe, PipeFunctions, This, MESSAGE_LEN, SESSION_REQUEST,
};
use crate::joining::{
    clean_text, tag_line, ServerListing, StoreId, StoreMessages, TicketChecks, TicketRefusal,
    TicketVerdict, MAX_SERVER_MAP, MAX_SERVER_NAME, MAX_TICKET_BYTES,
};
use crate::ServiceError;

/// The interface versions [`SteamServer`] calls. A library without them is refused.
pub const SERVER_SUPPORTED: &str =
    "SteamGameServer v015, SteamUtils v010 and SteamNetworkingMessages v002";

/// The same as Steam names them, each with a zero at its end and one more after the last.
const INTERFACES: &[u8] = b"SteamGameServer015\0SteamUtils010\0SteamNetworkingMessages002\0\0";

/// The most session requests taken in one pump. Steam asks again for the rest.
const MOST_ACCEPTED: usize = 64;

/// The token of the server's own account on Steam, which keeps its id from one start to the
/// next. A secret: `Debug` never shows it.
#[derive(Clone)]
pub struct AccountToken(pub String);

impl fmt::Debug for AccountToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountToken(..)")
    }
}

/// Where the library hears the app id from, in a process that Steam did not start.
const APP_ID_VARIABLE: &str = "SteamAppId";

/// Makes sure that Steam's library hears the app id, which it does not take from
/// [`SteamServerDesc`]. Call it first in `main`. When the variable is not there, the program
/// starts itself again with it, and what comes after this call runs there.
///
/// Changing its own environment is unsafe in a program that may have threads, so it starts again.
/// On Linux and macOS that is in its own place, with the same process id. On Windows this process
/// waits and then ends with the same code: the one place where the engine ends a process, since
/// going on here would be a second server.
pub fn run_with_app_id(app_id: u32) -> std::io::Result<()> {
    let app_id = app_id.to_string();
    if std::env::var(APP_ID_VARIABLE).is_ok_and(|id| id == app_id) {
        return Ok(());
    }
    let mut again = std::process::Command::new(std::env::current_exe()?);
    again
        .args(std::env::args_os().skip(1))
        .env(APP_ID_VARIABLE, app_id);
    #[cfg(unix)]
    {
        // It comes back only when it failed.
        Err(std::os::unix::process::CommandExt::exec(&mut again))
    }
    #[cfg(not(unix))]
    {
        std::process::exit(again.status()?.code().unwrap_or(1))
    }
}

/// What [`SteamServer::start`] needs.
///
/// The library also has to hear the app id from outside: [`run_with_app_id`], the `SteamAppId`
/// environment variable, or a `steam_appid.txt` in the working folder. The engine never writes
/// that file.
#[derive(Clone, Debug)]
pub struct SteamServerDesc {
    /// The game's id on Steam.
    pub app_id: u32,
    /// The library's full path. `None` is [`LIBRARY_NAME`](super::LIBRARY_NAME) beside the
    /// executable.
    pub library: Option<PathBuf>,
    /// The address to listen on for Steam; unspecified is every one.
    pub ip: Ipv4Addr,
    /// Where the game's own traffic comes in, for the listing.
    pub game_port: u16,
    /// A second port, for Steam's server list to ask on. It has to be open too.
    pub query_port: u16,
    /// The server's version, four numbers with points between. Steam leaves old ones out of its
    /// list when the game's page says so.
    pub version: String,
    /// The game's name on Steam for its servers, usually the app id, and its folder's name.
    pub product: String,
    /// One line that says which game this is.
    pub description: String,
    /// Steam's own anti-cheat watches the players.
    pub secure: bool,
    /// The server's own account. `None` signs in as nobody in particular: its id is new at each
    /// start, so a player's list of favourites loses it.
    pub account: Option<AccountToken>,
}

impl SteamServerDesc {
    pub fn new(app_id: u32, game_port: u16, query_port: u16) -> Self {
        Self {
            app_id,
            library: None,
            ip: Ipv4Addr::UNSPECIFIED,
            game_port,
            query_port,
            version: "1.0.0.0".into(),
            product: app_id.to_string(),
            description: String::new(),
            secure: false,
            account: None,
        }
    }
}

/// What [`SteamServer::pump`] hands back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteamServerNews {
    /// Steam knows the server, by this id. Players can find it from now on.
    SignedIn(StoreId),
    /// Steam did not take the server, and whether it tries again by itself.
    NotSignedIn { trying: bool },
    /// Steam is out of reach. Players stay; new ones cannot be checked until it is back.
    SignedOut,
}

/// Steam, started for a server. Dropping it takes the server off the list and shuts Steam down.
/// The library stays loaded until the process ends.
pub struct SteamServer {
    api: Api,
    signed_in: bool,
    verdicts: Vec<TicketVerdict>,
    /// Given back after Steam is shut down.
    _claim: Claim,
    /// Steam is pumped and called on the thread that started it.
    _one_thread: PhantomData<*const ()>,
}

impl SteamServer {
    /// Opens the library, starts Steam and begins to sign in; [`SteamServerNews::SignedIn`] says
    /// when that is done.
    pub fn start(desc: &SteamServerDesc) -> Result<Self, ServiceError> {
        let claim = Claim::take()?;
        let api = Api::start(desc)?;
        let found = api.app_id();
        if found != desc.app_id {
            // `Api`'s drop shuts Steam down.
            return Err(ServiceError::WrongApp {
                expected: desc.app_id,
                found,
            });
        }
        let line = |text: &str, most| c_line(&clean_text(text, most));
        api.describe(
            &line(&desc.product, MAX_SERVER_NAME)?,
            &line(&desc.description, MAX_SERVER_NAME)?,
        );
        match &desc.account {
            Some(AccountToken(token)) => api.sign_in(Some(
                // The error would hold the token.
                &CString::new(token.as_str())
                    .map_err(|_| ServiceError::BadName("the account token".into()))?,
            )),
            None => api.sign_in(None),
        }
        Ok(Self {
            api,
            signed_in: false,
            verdicts: Vec::new(),
            _claim: claim,
            _one_thread: PhantomData,
        })
    }

    /// The server's id, once it is signed in. A player needs it to ask for a ticket.
    pub fn id(&self) -> Option<StoreId> {
        self.signed_in.then(|| self.api.id()).filter(|id| id.0 != 0)
    }

    /// Says what players see in the list. Names are cut to what Steam keeps. Steam counts the
    /// players by itself, from the tickets being checked.
    pub fn set_listing(&mut self, listing: &ServerListing) -> Result<(), ServiceError> {
        let tags = c_line(&tag_line(&listing.tags)?)?;
        let name = c_line(&clean_text(&listing.name, MAX_SERVER_NAME))?;
        let map = c_line(&clean_text(&listing.map, MAX_SERVER_MAP))?;
        self.api.list(listing, &name, &map, &tags);
        Ok(())
    }

    /// Whether Steam lists the server at all. It does not until this is called.
    pub fn set_listed(&mut self, listed: bool) {
        self.api.set_listed(listed);
    }

    /// Runs Steam's work. Called often, ten times a second or more, such as once a tick.
    pub fn pump(&mut self, out: &mut Vec<SteamServerNews>) {
        self.api.pipe.run_frame();
        let mut accepted = 0;
        while let Some(said) = self.api.pipe.next(decode) {
            match said {
                Said::News(SteamServerNews::SignedIn(_)) => {
                    self.signed_in = true;
                    out.extend(self.id().map(SteamServerNews::SignedIn));
                }
                Said::News(news) => {
                    self.signed_in = false;
                    out.push(news);
                }
                Said::Verdict(verdict) => self.verdicts.push(verdict),
                Said::Asks(who) if accepted < MOST_ACCEPTED => {
                    accepted += 1;
                    self.api.messages.accept(&who);
                }
                Said::Asks(_) | Said::Other => {}
            }
            self.api.pipe.free();
        }
    }
}

impl StoreMessages for SteamServer {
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

impl TicketChecks for SteamServer {
    fn can_check(&self) -> bool {
        self.signed_in
    }

    fn begin_ticket(&mut self, player: StoreId, ticket: &[u8]) -> Result<(), TicketRefusal> {
        if ticket.is_empty() || ticket.len() > MAX_TICKET_BYTES {
            return Err(TicketRefusal::Invalid);
        }
        // `EBeginAuthSessionResult`.
        match self.api.begin_ticket(player, ticket) {
            0 => Ok(()),
            2 | 5 => Err(TicketRefusal::Used),
            3 | 4 => Err(TicketRefusal::WrongPlace),
            _ => Err(TicketRefusal::Invalid),
        }
    }

    fn end_ticket(&mut self, player: StoreId) {
        self.api.end_ticket(player);
    }

    fn take_verdicts(&mut self, out: &mut Vec<TicketVerdict>) {
        out.append(&mut self.verdicts);
    }
}

fn c_line(text: &str) -> Result<CString, ServiceError> {
    CString::new(text).map_err(|_| ServiceError::BadName(text.into()))
}

/// A callback, read.
enum Said {
    News(SteamServerNews),
    Verdict(TicketVerdict),
    /// A user wants to send messages: their identity's bytes.
    Asks(Vec<u8>),
    Other,
}

/// `ValidateAuthTicketResponse_t`: player, response i32, owner. Steam's id type is packed tighter
/// than a number of its size (the server list has one at 364), so the owner comes right after the
/// response on every system. Unverified, see the module's note.
const VERDICT_OWNER: usize = 12;
const VERDICT_SIZE: usize = 20;

fn decode(id: i32, data: &[u8]) -> Said {
    let f = Fields(data);
    match id {
        101 => Said::News(SteamServerNews::SignedIn(StoreId(0))),
        // `SteamServerConnectFailure_t`: result i32, still trying u8.
        102 => Said::News(SteamServerNews::NotSignedIn {
            trying: f.u8(4).unwrap_or(0) != 0,
        }),
        103 => Said::News(SteamServerNews::SignedOut),
        143 if data.len() == VERDICT_SIZE => match (f.u64(0), f.i32(8), f.u64(VERDICT_OWNER)) {
            (Some(player), Some(response), Some(owner)) => Said::Verdict(TicketVerdict {
                player: StoreId(player),
                owner: StoreId(owner),
                result: verdict(response),
            }),
            _ => Said::Other,
        },
        SESSION_REQUEST => Said::Asks(data.to_vec()),
        _ => Said::Other,
    }
}

/// `EAuthSessionResponse`. A number this engine does not know is no yes.
fn verdict(response: i32) -> Result<(), TicketRefusal> {
    Err(match response {
        0 => return Ok(()),
        // Not connected to Steam, or Steam's anti-cheat did not hear from them in time.
        1 | 5 => TicketRefusal::Unreachable,
        2 => TicketRefusal::NoLicence,
        3 | 9 => TicketRefusal::Banned,
        4 => TicketRefusal::SignedInElsewhere,
        6 => TicketRefusal::TakenBack,
        7 => TicketRefusal::Used,
        10 => TicketRefusal::WrongPlace,
        _ => TicketRefusal::Invalid,
    })
}

functions! {
    Functions:
    init = "SteamInternal_GameServer_Init_V2":
        fn(u32, u16, u16, i32, *const c_char, *const c_char, *mut c_char) -> i32;
    shutdown = "SteamGameServer_Shutdown": fn();
    pipe = "SteamGameServer_GetHSteamPipe": fn() -> i32;
    server = "SteamAPI_SteamGameServer_v015": fn() -> This;
    utils = "SteamAPI_SteamGameServerUtils_v010": fn() -> This;
    messages = "SteamAPI_SteamGameServerNetworkingMessages_SteamAPI_v002": fn() -> This;
    app_id = "SteamAPI_ISteamUtils_GetAppID": fn(This) -> u32;
    id = "SteamAPI_ISteamGameServer_GetSteamID": fn(This) -> u64;
    set_product = "SteamAPI_ISteamGameServer_SetProduct": fn(This, *const c_char);
    set_description = "SteamAPI_ISteamGameServer_SetGameDescription": fn(This, *const c_char);
    set_folder = "SteamAPI_ISteamGameServer_SetModDir": fn(This, *const c_char);
    set_dedicated = "SteamAPI_ISteamGameServer_SetDedicatedServer": fn(This, CBool);
    sign_in = "SteamAPI_ISteamGameServer_LogOn": fn(This, *const c_char);
    sign_in_as_nobody = "SteamAPI_ISteamGameServer_LogOnAnonymous": fn(This);
    sign_out = "SteamAPI_ISteamGameServer_LogOff": fn(This);
    set_most = "SteamAPI_ISteamGameServer_SetMaxPlayerCount": fn(This, i32);
    set_bots = "SteamAPI_ISteamGameServer_SetBotPlayerCount": fn(This, i32);
    set_name = "SteamAPI_ISteamGameServer_SetServerName": fn(This, *const c_char);
    set_map = "SteamAPI_ISteamGameServer_SetMapName": fn(This, *const c_char);
    set_password = "SteamAPI_ISteamGameServer_SetPasswordProtected": fn(This, CBool);
    set_tags = "SteamAPI_ISteamGameServer_SetGameTags": fn(This, *const c_char);
    set_listed = "SteamAPI_ISteamGameServer_SetAdvertiseServerActive": fn(This, CBool);
    begin_ticket = "SteamAPI_ISteamGameServer_BeginAuthSession":
        fn(This, *const c_void, i32, u64) -> i32;
    end_ticket = "SteamAPI_ISteamGameServer_EndAuthSession": fn(This, u64);
}

/// The library with a server's Steam started: the interface pointers are set and not null. Only
/// [`SteamServer`] holds one, on one thread; its drop shuts Steam down.
struct Api {
    f: Functions,
    pipe: Pipe,
    server: This,
    utils: This,
    messages: Messages,
}

// What each SAFETY comment below leans on: an `Api` exists only while Steam is started, its
// interface pointers came from the library and are not null, and it stays on one thread.
impl Api {
    fn start(desc: &SteamServerDesc) -> Result<Self, ServiceError> {
        let path = library_path(desc.library.as_deref())?;
        let lib = open_library(&path)?;
        let (f, pipe, messages) = all_found(
            &path,
            SERVER_SUPPORTED,
            Functions::find(&lib),
            PipeFunctions::find(&lib),
            MessageFunctions::find(&lib),
        )?;
        let version = c_line(&desc.version)?;
        // `EServerMode`: check the players and list the server, and watch them too.
        let mode = if desc.secure { 3 } else { 2 };
        let mut message = [0 as c_char; MESSAGE_LEN];
        // SAFETY: numbers, a zero-ended version, a list of zero-ended names with one more zero
        // after the last, and the 1,024 bytes the function writes its message into.
        let result = unsafe {
            (f.init)(
                u32::from(desc.ip),
                desc.game_port,
                desc.query_port,
                mode,
                version.as_ptr(),
                INTERFACES.as_ptr().cast(),
                message.as_mut_ptr(),
            )
        };
        if result != 0 {
            let text = start_message(message);
            return Err(ServiceError::NotStarted(format!(
                "{text} (result {result})"
            )));
        }
        // SAFETY: Steam started, which these all need; none takes a pointer.
        let (pipe, server, utils, this) = unsafe {
            (
                Pipe::new(pipe, (f.pipe)()),
                (f.server)(),
                (f.utils)(),
                (f.messages)(),
            )
        };
        if [server, utils, this].iter().any(|p| p.is_null()) {
            // SAFETY: Steam is started and nothing uses it after this.
            unsafe { (f.shutdown)() };
            return Err(ServiceError::NotStarted(
                "Steam gave no interface of the version asked for".into(),
            ));
        }
        Ok(Self {
            f,
            pipe,
            server,
            utils,
            // SAFETY: Steam is started, and the interface is the server's messages, not null.
            messages: unsafe { Messages::new(messages, this) },
        })
    }

    fn app_id(&self) -> u32 {
        // SAFETY: a call on a live interface.
        unsafe { (self.f.app_id)(self.utils) }
    }

    fn id(&self) -> StoreId {
        // SAFETY: a call on a live interface.
        StoreId(unsafe { (self.f.id)(self.server) })
    }

    /// What has to be said before the server signs in.
    fn describe(&self, product: &CStr, description: &CStr) {
        // SAFETY: a live interface and zero-ended texts, which Steam copies.
        unsafe {
            (self.f.set_product)(self.server, product.as_ptr());
            (self.f.set_folder)(self.server, product.as_ptr());
            (self.f.set_description)(self.server, description.as_ptr());
            (self.f.set_dedicated)(self.server, 1);
        }
    }

    fn sign_in(&self, token: Option<&CStr>) {
        // SAFETY: a live interface and a zero-ended text, which Steam copies.
        unsafe {
            match token {
                Some(token) => (self.f.sign_in)(self.server, token.as_ptr()),
                None => (self.f.sign_in_as_nobody)(self.server),
            }
        }
    }

    fn list(&self, listing: &ServerListing, name: &CStr, map: &CStr, tags: &CStr) {
        let number = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        // SAFETY: a live interface, numbers and zero-ended texts, which Steam copies.
        unsafe {
            (self.f.set_most)(self.server, number(listing.max_players));
            (self.f.set_bots)(self.server, number(listing.bots));
            (self.f.set_password)(self.server, listing.password.into());
            (self.f.set_name)(self.server, name.as_ptr());
            (self.f.set_map)(self.server, map.as_ptr());
            (self.f.set_tags)(self.server, tags.as_ptr());
        }
    }

    fn set_listed(&self, listed: bool) {
        // SAFETY: a live interface and a 0 or 1.
        unsafe { (self.f.set_listed)(self.server, listed.into()) }
    }

    /// `ticket` is at most [`MAX_TICKET_BYTES`].
    fn begin_ticket(&self, player: StoreId, ticket: &[u8]) -> i32 {
        // SAFETY: a live interface, as many readable bytes as it is told, and a number.
        unsafe {
            (self.f.begin_ticket)(
                self.server,
                ticket.as_ptr().cast(),
                ticket.len() as i32,
                player.0,
            )
        }
    }

    fn end_ticket(&self, player: StoreId) {
        // SAFETY: a live interface and a number.
        unsafe { (self.f.end_ticket)(self.server, player.0) }
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        // SAFETY: Steam is started, and nothing uses it after this.
        unsafe {
            (self.f.set_listed)(self.server, 0);
            (self.f.sign_out)(self.server);
            (self.f.shutdown)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_yes_lets_a_player_in() {
        assert_eq!(verdict(0), Ok(()));
        for response in (1..=12).chain([-1]) {
            assert!(verdict(response).is_err(), "{response}");
        }
        assert!(!TicketRefusal::Unreachable.ends_a_stay());
        assert!(TicketRefusal::Banned.ends_a_stay());
    }

    #[test]
    fn short_news_is_passed_over() {
        assert!(matches!(decode(143, &[0; 12]), Said::Other));
    }

    #[test]
    fn a_token_stays_out_of_logs() {
        let desc = SteamServerDesc {
            account: Some(AccountToken("SECRET".into())),
            ..SteamServerDesc::new(480, 1, 2)
        };
        assert!(!format!("{desc:?}").contains("SECRET"));
    }
}
