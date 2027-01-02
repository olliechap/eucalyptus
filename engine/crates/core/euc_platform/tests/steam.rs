//! The Steam store (PLAT-46) over a fake library, `tests/fake_steam/fake_steam.rs`. It has never
//! run against Steam itself: the person checks in PLAT-46 cover that.
#![cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(windows, target_os = "linux", target_os = "macos")
))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use euc_platform::joining::{
    JoinAsk, JoinNews, JoinTarget, LobbyKind, LobbyQuery, LobbyRefusal, ServerListing, ServerQuery,
    StoreId, StoreMessages, Ticket, TicketChecks, TicketRefusal,
};
use euc_platform::steam::{
    AccountToken, SteamDesc, SteamServer, SteamServerDesc, SteamServerNews, SteamStart, SteamStore,
};
use euc_platform::{
    OverlayPage, PlatformServices, PostedScore, ScoreDisplay, ScoreOrder, ScorePage, ScoresWaiting,
    ServiceError, ServiceEvent, StoreKind, MAX_SCORE_DETAILS,
};

const NO_CLIENT: i32 = 1;
const NO_LICENCE: i32 = 2;
const RESTART: i32 = 3;
const WRONG_SIZE: i32 = 4;
const CALL_FAILS: i32 = 5;
const NOT_STORED: i32 = 6;
const NO_INTERFACE: i32 = 7;
const NO_OVERLAY: i32 = 8;
const NO_TICKET: i32 = 9;
const LOBBY_FULL: i32 = 10;
const WRONG_APP: i32 = 11;

fn build(name: &str, flags: &[&str]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let out = dir.join(format!("{name}_{}.lib", std::process::id()));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_steam/fake_steam.rs");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "cdylib",
            "-A",
            "warnings",
        ])
        .args(["--crate-name", name])
        .args(flags)
        .arg(&source)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

fn library() -> &'static Path {
    static LIB: OnceLock<PathBuf> = OnceLock::new();
    LIB.get_or_init(|| build("fake_steam", &[]))
}

/// The fake's own switches.
struct Switches(libloading::Library);

impl Switches {
    fn set(&self, mode: i32) {
        // SAFETY: the fake declares `extern "C" fn fake_mode(i32)`.
        unsafe {
            self.0
                .get::<unsafe extern "C" fn(i32)>(b"fake_mode")
                .unwrap()(mode)
        }
    }

    /// What goes wrong from now on, while Steam runs.
    fn turns(&self, mode: i32) {
        // SAFETY: the fake declares `extern "C" fn fake_turns(i32)`.
        unsafe {
            self.0
                .get::<unsafe extern "C" fn(i32)>(b"fake_turns")
                .unwrap()(mode)
        }
    }

    fn say(&self, id: i32, first: i32, second: i32, size: i32) {
        type Say = unsafe extern "C" fn(i32, i32, i32, i32);
        // SAFETY: the fake declares `fake_say` with four `i32`s.
        unsafe { self.0.get::<Say>(b"fake_say").unwrap()(id, first, second, size) }
    }

    /// The overlay pages asked for and the boards made.
    fn seen(&self) -> String {
        type Seen = unsafe extern "C" fn(*mut u8, usize) -> usize;
        let mut out = vec![0; 1024];
        // SAFETY: the fake declares `fake_seen`, which writes at most the bytes it is given.
        let n = unsafe { self.0.get::<Seen>(b"fake_seen").unwrap()(out.as_mut_ptr(), out.len()) };
        out.truncate(n);
        String::from_utf8(out).unwrap()
    }

    /// What else was asked of it since the last look.
    fn log(&self) -> Vec<String> {
        type Log = unsafe extern "C" fn(*mut u8, usize) -> usize;
        let mut out = vec![0; 4096];
        // SAFETY: the fake declares `fake_log`, which writes at most the bytes it is given.
        let n = unsafe { self.0.get::<Log>(b"fake_log").unwrap()(out.as_mut_ptr(), out.len()) };
        out.truncate(n);
        let text = String::from_utf8(out).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    fn say_bytes(&self, id: i32, bytes: &[u8]) {
        type Say = unsafe extern "C" fn(i32, *const u8, usize);
        // SAFETY: the fake declares `fake_say_bytes`, which reads as many bytes as it is told.
        unsafe { self.0.get::<Say>(b"fake_say_bytes").unwrap()(id, bytes.as_ptr(), bytes.len()) }
    }

    fn message(&self, from: u64, bytes: &[u8]) {
        type Message = unsafe extern "C" fn(u64, *const u8, usize);
        // SAFETY: the fake declares `fake_message`, which reads as many bytes as it is told.
        unsafe {
            self.0.get::<Message>(b"fake_message").unwrap()(from, bytes.as_ptr(), bytes.len())
        }
    }

    fn servers(&self, answered: i32, searching: bool) {
        type Servers = unsafe extern "C" fn(i32, i32);
        // SAFETY: the fake declares `fake_servers` with two `i32`s.
        unsafe { self.0.get::<Servers>(b"fake_servers").unwrap()(answered, searching.into()) }
    }

    fn launch_line(&self, line: &std::ffi::CStr) {
        type Line = unsafe extern "C" fn(*const std::ffi::c_char);
        // SAFETY: the fake declares `fake_launch_line`, which reads a zero-ended text.
        unsafe { self.0.get::<Line>(b"fake_launch_line").unwrap()(line.as_ptr()) }
    }

    fn count(&self, which: i32) -> i32 {
        // SAFETY: the fake declares `extern "C" fn fake_count(i32) -> i32`.
        unsafe {
            self.0
                .get::<unsafe extern "C" fn(i32) -> i32>(b"fake_count")
                .unwrap()(which)
        }
    }
}

/// Steam is one per process, so the tests take turns.
fn turn(mode: i32) -> (MutexGuard<'static, ()>, Switches) {
    static TURN: Mutex<()> = Mutex::new(());
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the library was built by this test and its start-up code does nothing.
    let switches = Switches(unsafe { libloading::Library::new(library()) }.unwrap());
    switches.set(mode);
    (guard, switches)
}

fn desc(app_id: u32) -> SteamDesc {
    SteamDesc {
        library: Some(library().into()),
        ..SteamDesc::new(app_id)
    }
}

fn start() -> SteamStore {
    match SteamStore::start(&desc(480)) {
        Ok(SteamStart::Ready(store)) => *store,
        Ok(SteamStart::RestartingThroughSteam) => panic!("asked to restart"),
        Err(err) => panic!("{err}"),
    }
}

fn refused(desc: &SteamDesc) -> ServiceError {
    match SteamStore::start(desc) {
        Err(err) => err,
        Ok(_) => panic!("it started"),
    }
}

/// Pumps until nothing more is said.
fn pump(store: &mut SteamStore) -> Vec<ServiceEvent> {
    let mut out = Vec::new();
    for _ in 0..4 {
        store.pump(&mut out);
    }
    out
}

#[test]
fn a_player_unlocks_saves_and_posts() {
    let (_turn, fake) = turn(0);
    let mut s = start();
    assert_eq!(s.kind(), StoreKind::Steam);
    assert_eq!(s.player_name(), "Ash");

    assert!(!s.has_achievement("ACH_FIRST").unwrap());
    s.unlock_achievement("ACH_FIRST").unwrap();
    assert!(s.has_achievement("ACH_FIRST").unwrap());
    assert!(matches!(
        s.unlock_achievement("ACH_NOBODY"),
        Err(ServiceError::Refused(_))
    ));
    s.clear_achievement("ACH_FIRST").unwrap();
    assert!(!s.has_achievement("ACH_FIRST").unwrap());

    assert_eq!(s.read_cloud_file("run.sav").unwrap(), None);
    s.write_cloud_file("run.sav", b"wave 12").unwrap();
    assert_eq!(s.read_cloud_file("run.sav").unwrap().unwrap(), b"wave 12");
    assert!(s.delete_cloud_file("run.sav").unwrap());
    assert!(!s.delete_cloud_file("run.sav").unwrap());

    assert_eq!(pump(&mut s), []);
    // Three at once: Steam sees one at a time, and the answers keep their order.
    let asked: Vec<_> = [10, 30, 20]
        .map(|score| s.post_score("Kills", score).unwrap())
        .into();
    let improved = PostedScore {
        improved: true,
        rank: Some(2),
    };
    let kept = PostedScore {
        improved: false,
        rank: None,
    };
    let want: Vec<_> = asked
        .into_iter()
        .zip([improved, improved, kept])
        .map(|(request, posted)| ServiceEvent::ScorePosted {
            request,
            result: Ok(posted),
        })
        .collect();
    assert_eq!(pump(&mut s), want);
    assert_eq!(fake.count(2), 1);

    for page in [
        ScorePage::Ranks {
            first: 1,
            count: 10,
        },
        ScorePage::AroundPlayer { above: 1, below: 0 },
        ScorePage::Friends,
    ] {
        let asked = s.read_scores("Kills", page).unwrap();
        let events = pump(&mut s);
        let [ServiceEvent::Scores {
            request,
            result: Ok(entries),
        }] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(*request, asked);
        let rows: Vec<_> = entries
            .iter()
            .map(|e| (e.rank, e.score, e.name.as_str(), e.is_player))
            .collect();
        assert_eq!(rows, [(1, 900, "Rowan", false), (2, 30, "Ash", true)]);
    }
    drop(s);
    assert_eq!(fake.count(0), 0, "Steam was shut down once");
}

#[test]
fn scores_past_steams_limit_wait_their_turn() {
    let (_turn, _fake) = turn(0);
    let mut s = start();
    let asked: Vec<_> = (0..12)
        .map(|score| s.post_score("Kills", score).unwrap())
        .collect();
    let answered = |s: &mut SteamStore| {
        let mut out = Vec::new();
        for _ in 0..15 {
            s.pump(&mut out);
        }
        out.iter()
            .map(|event| match event {
                ServiceEvent::ScorePosted {
                    request,
                    result: Ok(_),
                } => *request,
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(answered(&mut s), asked[..10]);
    let ScoresWaiting { count, next } = s.scores_waiting();
    assert_eq!(count, 2);
    assert!(next > Duration::from_secs(590) && next <= Duration::from_secs(600));

    s.skip_time(Duration::from_secs(500));
    assert_eq!(answered(&mut s), []);
    s.skip_time(Duration::from_secs(100));
    assert_eq!(answered(&mut s), asked[10..]);
    assert_eq!(s.scores_waiting(), ScoresWaiting::default());
}

#[test]
fn a_daily_board_is_made_and_keeps_details_with_a_score() {
    let (_turn, fake) = turn(0);
    let mut s = start();
    s.declare_board(
        "Daily 7",
        ScoreOrder::LowestFirst,
        ScoreDisplay::Milliseconds,
    )
    .unwrap();
    assert_eq!(fake.seen(), "[] {}", "nothing is made until it is used");
    let most: Vec<i32> = (0..MAX_SCORE_DETAILS as i32).map(|n| n - 9).collect();
    s.post_score_with("Daily 7", 10, &most).unwrap();
    s.post_score_with("Daily 7", 5, &[1]).unwrap();
    pump(&mut s);
    assert_eq!(fake.seen(), "[] {\"Daily 7\": (1, 3)}");
    s.read_scores("Daily 7", ScorePage::Friends).unwrap();
    let events = pump(&mut s);
    let [ServiceEvent::Scores {
        result: Ok(rows), ..
    }] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert!(rows[0].details.is_empty());
    assert_eq!(rows[1].details, most, "those of the score that was kept");
    assert_eq!(
        s.post_score_with("Daily 7", 11, &[0; MAX_SCORE_DETAILS + 1]),
        Err(ServiceError::TooManyDetails(MAX_SCORE_DETAILS + 1))
    );
}

#[test]
fn the_overlay_opens_at_a_page_or_says_it_cannot() {
    let (_turn, fake) = turn(0);
    let mut s = start();
    for page in [
        OverlayPage::Store(570),
        OverlayPage::Achievements,
        OverlayPage::Friends,
    ] {
        s.open_overlay(page).unwrap();
    }
    let pages = r#"["store 570 0", "achievements", "friends"] {}"#;
    assert_eq!(fake.seen(), pages);
    drop(s);

    fake.set(NO_OVERLAY);
    let mut s = start();
    assert!(matches!(
        s.open_overlay(OverlayPage::Store(570)),
        Err(ServiceError::Refused(_))
    ));
    assert_eq!(fake.seen(), "[] {}");
}

#[test]
fn the_overlay_and_a_closing_client_are_events() {
    let (_turn, fake) = turn(0);
    let mut s = start();
    // The overlay's first byte is the answer; the callback after it is one nobody knows.
    fake.say(331, 1, 0, 12);
    fake.say(9999, 1, 1, 24);
    fake.say(331, 0, 0, 12);
    fake.say(704, 0, 0, 1);
    assert_eq!(
        pump(&mut s),
        [
            ServiceEvent::Overlay { open: true },
            ServiceEvent::Overlay { open: false },
            ServiceEvent::StoreClosing,
        ]
    );
    // One too short for its fields says nothing.
    fake.say(331, 1, 0, 0);
    fake.say(703, 1, 1104, 12);
    fake.say(1102, 1, 2, 8);
    assert_eq!(pump(&mut s), []);
    assert_eq!(fake.count(1), 8, "one Steam frame a pump");
}

#[test]
fn a_question_that_goes_wrong_is_answered_with_an_error() {
    let (_turn, fake) = turn(0);
    let mut s = start();
    let asked = s.post_score("Nobody", 1).unwrap();
    assert_eq!(
        pump(&mut s),
        [ServiceEvent::ScorePosted {
            request: asked,
            result: Err(ServiceError::NoBoard("Nobody".into())),
        }]
    );
    drop(s);

    for mode in [WRONG_SIZE, CALL_FAILS] {
        fake.set(mode);
        let mut s = start();
        let asked = s
            .read_scores("Kills", ScorePage::Ranks { first: 1, count: 5 })
            .unwrap();
        let events = pump(&mut s);
        let [ServiceEvent::Scores {
            request,
            result: Err(err),
        }] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(*request, asked);
        let bad_size = matches!(err, ServiceError::BadAnswer(_));
        assert_eq!(bad_size, mode == WRONG_SIZE, "{err}");
    }

    fake.set(NOT_STORED);
    let mut s = start();
    s.unlock_achievement("ACH_FIRST").unwrap();
    // Not saved, so unlocking again tries again, though the player has it.
    for _ in 0..2 {
        assert!(matches!(
            pump(&mut s).as_slice(),
            [ServiceEvent::AchievementsNotSaved(_)]
        ));
        s.unlock_achievement("ACH_FIRST").unwrap();
    }
}

#[test]
fn every_way_not_to_start_is_an_error_and_the_next_start_works() {
    let (_turn, fake) = turn(NO_CLIENT);
    assert_eq!(
        refused(&desc(480)),
        ServiceError::ClientNotRunning("Cannot create IPC pipe".into())
    );
    fake.set(NO_LICENCE);
    assert_eq!(
        refused(&desc(480)),
        ServiceError::NotStarted("No license (result 1)".into())
    );
    fake.set(NO_INTERFACE);
    assert!(matches!(refused(&desc(480)), ServiceError::NotStarted(_)));
    assert_eq!(fake.count(0), 0, "a start that fails late shuts Steam down");
    fake.set(0);
    assert_eq!(
        refused(&desc(481)),
        ServiceError::WrongApp {
            expected: 481,
            found: 480
        }
    );
    assert_eq!(fake.count(0), 0);

    fake.set(RESTART);
    assert!(matches!(
        SteamStore::start(&desc(480)),
        Ok(SteamStart::RestartingThroughSteam)
    ));
    // A developer's run does not ask.
    drop(SteamStore::start(&SteamDesc {
        restart_through_steam: false,
        ..desc(480)
    }));

    fake.set(0);
    let first = start();
    assert_eq!(refused(&desc(480)), ServiceError::AlreadyStarted);
    drop(first);
    drop(start());
}

#[test]
fn a_library_that_is_missing_or_another_version_is_named() {
    let (_turn, _fake) = turn(0);
    // Not beside this test program.
    assert!(matches!(
        refused(&SteamDesc::new(480)),
        ServiceError::Library { .. }
    ));
    // A bare name would be looked for along the system's path.
    let bare = SteamDesc {
        library: Some("libsteam_api.so".into()),
        ..desc(480)
    };
    assert!(matches!(&refused(&bare),
        ServiceError::Library { message, .. } if message.contains("full")));

    let old = SteamDesc {
        library: Some(build("fake_steam_old", &["--cfg", "missing_symbols"])),
        ..desc(480)
    };
    let ServiceError::WrongVersion { missing, .. } = refused(&old) else {
        panic!("another version was taken");
    };
    assert_eq!(
        missing,
        [
            "SteamAPI_ManualDispatch_Init",
            "SteamAPI_ISteamUserStats_StoreStats"
        ]
    );
}

/// The news of finding and joining since the last look.
fn news(store: &mut SteamStore) -> Vec<JoinNews> {
    pump(store)
        .into_iter()
        .filter_map(|e| match e {
            ServiceEvent::Join(news) => Some(news),
            _ => None,
        })
        .collect()
}

const LOBBY: StoreId = StoreId(0x0186_0000_0000_0007);

fn target() -> JoinTarget {
    "euc1/90071992547409921/203.0.113.5:40000".parse().unwrap()
}

#[test]
fn a_ticket_is_kept_until_the_player_leaves() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    let request = store.session_ticket(StoreId(77)).unwrap();
    let result = Ok(Ticket(b"TICKET".to_vec()));
    assert_eq!(news(&mut store), [JoinNews::Ticket { request, result }]);
    assert_eq!(fake.log(), ["ticket for 77"]);
    store.take_back_ticket(request);
    store.take_back_ticket(request);
    assert_eq!(fake.log(), ["cancel 31"]);

    let request = store.sign_in_token("accounts").unwrap();
    let result = Ok(Ticket(b"TOKEN".to_vec()));
    assert_eq!(news(&mut store), [JoinNews::Ticket { request, result }]);
    assert_eq!(fake.log(), ["token for accounts"]);
    // One still held is taken back when the game ends.
    drop(store);
    assert_eq!(fake.log(), ["cancel 32"]);
}

#[test]
fn a_ticket_steam_never_confirms_is_given_up() {
    let (_turn, fake) = turn(NO_TICKET);
    let mut store = start();
    let request = store.session_ticket(StoreId(77)).unwrap();
    assert!(news(&mut store).is_empty());
    store.skip_time(Duration::from_secs(21));
    let said = news(&mut store);
    assert!(
        matches!(&said[..], [JoinNews::Ticket { request: r, result: Err(_) }] if *r == request)
    );
    assert_eq!(fake.log(), ["ticket for 77", "cancel 31"]);
    fake.turns(CALL_FAILS);
    assert!(store.session_ticket(StoreId(77)).is_err());
}

#[test]
fn presence_and_add_ons() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    store.set_presence("In a duel").unwrap();
    store.set_presence("#InDuel").unwrap();
    store.set_joinable(Some(target())).unwrap();
    store.set_joinable(None).unwrap();
    assert_eq!(
        fake.log(),
        [
            "status=In a duel",
            "steam_display=",
            "status=#InDuel",
            "steam_display=#InDuel",
            "connect=euc1/90071992547409921/203.0.113.5:40000",
            "connect=",
        ]
    );
    assert_eq!(store.check_entitlement("990"), Ok(true));
    assert_eq!(store.check_entitlement("991"), Ok(false));
    assert!(store.check_entitlement("hats").is_err());
}

#[test]
fn a_lobby_from_making_it_to_picking_the_server() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    let request = store.make_lobby(LobbyKind::Friends, 900).unwrap();
    let result = Ok(LOBBY);
    assert_eq!(
        news(&mut store),
        [JoinNews::LobbyEntered { request, result }]
    );
    let members = store.lobby_members(LOBBY).unwrap();
    assert_eq!(members.len(), 2);
    assert!(members[0].is_owner && members[0].is_player && members[0].name == "Ash");
    assert!(!members[1].is_owner && members[1].name == "Rowan");
    store.set_lobby_data(LOBBY, "mode", "du\u{202e}el").unwrap();
    assert_eq!(store.lobby_data(LOBBY, "mode").unwrap(), "duel");
    assert_eq!(store.lobby_data(LOBBY, "map").unwrap(), "");
    assert!(store.set_lobby_data(StoreId(3), "mode", "duel").is_err());
    store.set_lobby_open(LOBBY, false).unwrap();
    store.invite_to_lobby(LOBBY).unwrap();
    store.set_lobby_server(LOBBY, target()).unwrap();
    assert!(store.set_lobby_server(StoreId(3), target()).is_err());
    let (lobby, server) = (LOBBY, target());
    assert_eq!(news(&mut store), [JoinNews::LobbyServer { lobby, server }]);
    store.leave_lobby(LOBBY).unwrap();
    assert_eq!(fake.log(), ["lobby 1 250", "open false", "invite", "leave"]);
    fake.turns(NO_OVERLAY);
    assert!(store.invite_to_lobby(LOBBY).is_err());
}

#[test]
fn finding_and_joining_a_lobby() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    let query = LobbyQuery {
        with: vec![("mode".into(), "duel".into())],
        places: 2,
    };
    let request = store.find_lobbies(&query).unwrap();
    let result = Ok(vec![LOBBY, StoreId(LOBBY.0 + 1)]);
    assert_eq!(news(&mut store), [JoinNews::Lobbies { request, result }]);
    assert_eq!(fake.log(), ["with mode duel 0", "places 2"]);
    let request = store.join_lobby(LOBBY).unwrap();
    let result = Ok(LOBBY);
    assert_eq!(
        news(&mut store),
        [JoinNews::LobbyEntered { request, result }]
    );
    fake.turns(LOBBY_FULL);
    let request = store.join_lobby(LOBBY).unwrap();
    let result = Err(ServiceError::Lobby(LobbyRefusal::Full));
    assert_eq!(
        news(&mut store),
        [JoinNews::LobbyEntered { request, result }]
    );
}

#[test]
fn an_accepted_invite_says_what_to_join() {
    let (_turn, fake) = turn(0);
    fake.launch_line(c"+connect_lobby 7");
    let mut store = start();
    let asked = |ask| [JoinNews::JoinAsked(ask)];
    assert_eq!(news(&mut store), asked(JoinAsk::Lobby(StoreId(7))));
    fake.say_bytes(333, &[7u64.to_ne_bytes(), 5u64.to_ne_bytes()].concat());
    assert_eq!(news(&mut store), asked(JoinAsk::Lobby(StoreId(7))));
    let line = |text: &str| {
        let mut bytes = 5u64.to_ne_bytes().to_vec();
        bytes.extend(text.as_bytes());
        bytes.resize(8 + 256, 0);
        bytes
    };
    fake.say_bytes(337, &line(&target().to_string()));
    assert_eq!(news(&mut store), asked(JoinAsk::Server(target())));
    // A friend's game can write anything there.
    fake.say_bytes(337, &line("+exec evil"));
    fake.say_bytes(337, &[1; 20]);
    assert!(news(&mut store).is_empty());
}

#[test]
fn servers_come_as_they_answer() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    let query = ServerQuery {
        map: Some("harbour".into()),
        tags: vec!["duel".into(), "eu".into()],
        not_full: true,
        ..ServerQuery::default()
    };
    let request = store.find_servers(&query).unwrap();
    assert!(news(&mut store).is_empty());
    assert_eq!(
        fake.log(),
        [
            "filter map=harbour",
            "filter gametagsand=duel,eu",
            "filter notfull=1",
            "list 480"
        ]
    );
    let mut next = |answered, searching| {
        fake.servers(answered, searching);
        store.skip_time(Duration::from_millis(300));
        news(&mut store)
    };
    let said = next(1, true);
    let [JoinNews::Servers {
        request: r,
        found,
        done: false,
    }] = &said[..]
    else {
        panic!("{said:?}");
    };
    assert_eq!(*r, request);
    let [server] = &found[..] else {
        panic!("{found:?}")
    };
    assert_eq!((&*server.name, &*server.map), ("North", "harbour"));
    assert_eq!(
        (server.players, server.max_players, server.bots),
        (12, 100, 2)
    );
    assert!(server.password);
    assert_eq!(server.server.address, "203.0.113.5:40000".parse().unwrap());
    assert!(next(1, true).is_empty());
    // Two more answered as it ended; each comes once.
    let said = next(3, false);
    assert!(matches!(&said[..], [JoinNews::Servers { found, done: true, .. }] if found.len() == 2));
    assert_eq!(fake.log(), ["list over"]);
    assert!(next(3, false).is_empty());
}

#[test]
fn a_search_ends_by_itself_and_for_the_next_one() {
    let (_turn, fake) = turn(0);
    let mut store = start();
    store.find_servers(&ServerQuery::default()).unwrap();
    store.find_servers(&ServerQuery::default()).unwrap();
    assert_eq!(fake.log(), ["list 480", "list over", "list 480"]);
    store.skip_time(Duration::from_secs(31));
    assert!(
        matches!(&news(&mut store)[..], [JoinNews::Servers { found, done: true, .. }] if found.is_empty())
    );
    store.find_servers(&ServerQuery::default()).unwrap();
    fake.log();
    drop(store);
    assert_eq!(fake.log(), ["list over"]);
}

fn server_desc() -> SteamServerDesc {
    SteamServerDesc {
        library: Some(library().into()),
        description: "A game".into(),
        ..SteamServerDesc::new(480, 40000, 40100)
    }
}

fn pump_server(server: &mut SteamServer) -> Vec<SteamServerNews> {
    let mut out = Vec::new();
    server.pump(&mut out);
    out
}

#[test]
fn a_server_signs_in_and_is_listed() {
    let (_turn, fake) = turn(0);
    let mut server = SteamServer::start(&server_desc()).unwrap();
    assert_eq!(server.id(), None);
    assert!(!server.can_check());
    // One Steam to a process, whichever half.
    assert_eq!(refused(&desc(480)), ServiceError::AlreadyStarted);
    let id = StoreId(0x0140_0000_0000_0001);
    assert_eq!(pump_server(&mut server), [SteamServerNews::SignedIn(id)]);
    assert!(server.can_check() && server.id() == Some(id));
    let interfaces = r#"["SteamGameServer015", "SteamUtils010", "SteamNetworkingMessages002"]"#;
    assert_eq!(
        fake.log(),
        [
            &format!("start 0 40000 40100 2 1.0.0.0 {interfaces}"),
            "SetProduct 480",
            "SetModDir 480",
            "SetGameDescription A game",
            "SetDedicatedServer true",
        ]
    );
    let listing = ServerListing {
        name: format!("North\n{}", "x".repeat(80)),
        map: "harbour".into(),
        max_players: 100,
        bots: 2,
        password: true,
        tags: vec!["duel".into(), "eu".into()],
    };
    server.set_listing(&listing).unwrap();
    server.set_listed(true);
    assert_eq!(
        fake.log(),
        [
            "SetMaxPlayerCount 100",
            "SetBotPlayerCount 2",
            "SetPasswordProtected true",
            &format!("SetServerName North{}", "x".repeat(58)),
            "SetMapName harbour",
            "SetGameTags duel,eu",
            "SetAdvertiseServerActive true",
        ]
    );
    let bad = ServerListing {
        tags: vec!["a b".into()],
        ..listing
    };
    assert!(server.set_listing(&bad).is_err());
    fake.say_bytes(103, &3i32.to_ne_bytes());
    assert_eq!(pump_server(&mut server), [SteamServerNews::SignedOut]);
    assert!(!server.can_check());
    drop(server);
    assert_eq!(fake.log(), ["SetAdvertiseServerActive false", "LogOff"]);
    assert_eq!(fake.count(0), 0);
}

#[test]
fn a_server_checks_tickets_and_talks_to_players() {
    let (_turn, fake) = turn(0);
    let desc = SteamServerDesc {
        account: Some(AccountToken("SECRET".into())),
        ..server_desc()
    };
    let mut server = SteamServer::start(&desc).unwrap();
    assert!(fake.log().contains(&"LogOn SECRET".into()));
    let player = StoreId(5);
    assert_eq!(
        server.begin_ticket(player, b""),
        Err(TicketRefusal::Invalid)
    );
    assert_eq!(
        server.begin_ticket(player, b"FORGED"),
        Err(TicketRefusal::Invalid)
    );
    server.begin_ticket(player, b"TICKET").unwrap();
    pump_server(&mut server);
    let mut verdicts = Vec::new();
    server.take_verdicts(&mut verdicts);
    let [verdict] = &verdicts[..] else {
        panic!("{verdicts:?}")
    };
    assert_eq!((verdict.player, verdict.owner), (player, StoreId(6)));
    assert_eq!(verdict.result, Ok(()));
    server.end_ticket(player);

    let mut identity = [0u8; 136];
    identity[0] = 16;
    identity[8] = 5;
    fake.say_bytes(1251, &identity);
    pump_server(&mut server);
    fake.message(5, b"let me in");
    fake.message(5, &[0; 9000]);
    fake.message(0, b"from nobody");
    let mut came = Vec::new();
    server.take_messages(&mut came);
    assert_eq!(came, [(player, b"let me in".to_vec())]);
    assert_eq!(fake.count(3), 0, "every message was given back");
    server.send_message(player, b"come in").unwrap();
    assert!(server.send_message(player, &[0; 9000]).is_err());
    server.end_messages(player);
    assert_eq!(
        fake.log(),
        ["EndAuthSession 5", "accept 5", "to 5: come in", "close 5"]
    );
}

#[test]
fn a_server_that_cannot_start_says_why_and_frees_the_place() {
    let (_turn, fake) = turn(NO_LICENCE);
    let why = |desc: &SteamServerDesc| SteamServer::start(desc).err().unwrap();
    assert!(matches!(why(&server_desc()), ServiceError::NotStarted(m) if m.contains("No app id")));
    fake.set(NO_INTERFACE);
    assert!(matches!(why(&server_desc()), ServiceError::NotStarted(_)));
    fake.set(WRONG_APP);
    let wrong = ServiceError::WrongApp {
        expected: 480,
        found: 481,
    };
    assert_eq!(why(&server_desc()), wrong);
    assert_eq!(fake.count(0), 0);
    fake.set(0);
    assert!(SteamServer::start(&server_desc()).is_ok());
}

/// PLAT-54: a server starts itself again once, with the app id where Steam's library looks.
#[cfg(unix)]
#[test]
fn a_server_hears_its_app_id_after_it_ran_again() {
    use std::os::unix::process::ExitStatusExt;
    const CHILD: &str = "EUC_TEST_APP_ID_CHILD";
    if std::env::var_os(CHILD).is_some() {
        // This comes back only in the run that has the variable.
        euc_platform::steam::run_with_app_id(480).unwrap();
        println!("app {}", std::env::var("SteamAppId").unwrap());
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_server_hears_its_app_id_after_it_ran_again"])
        .arg("--nocapture")
        .env(CHILD, "1")
        .env("SteamAppId", "7")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && out.status.signal().is_none());
    assert_eq!(said.matches("app 480").count(), 1, "{said}");
}
