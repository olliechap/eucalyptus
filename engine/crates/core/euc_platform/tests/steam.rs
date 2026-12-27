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

use euc_platform::steam::{SteamDesc, SteamStart, SteamStore};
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
