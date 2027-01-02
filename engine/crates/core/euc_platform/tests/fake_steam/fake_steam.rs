//! A stand-in for Valve's library, for tests/steam.rs, which builds it with `rustc` as a C
//! library. It is written from the same public pages as `src/steam.rs`, so it proves the module
//! calls what it says it calls, not that Steam does the same. `fake_mode` chooses what goes
//! wrong. Built with `--cfg missing_symbols` it lacks two functions.

#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Mutex, MutexGuard};

pub const NO_CLIENT: i32 = 1;
pub const OLD_LIBRARY_MESSAGE: i32 = 2;
pub const RESTART: i32 = 3;
pub const WRONG_SIZE: i32 = 4;
pub const CALL_FAILS: i32 = 5;
pub const NOT_STORED: i32 = 6;
pub const NO_INTERFACE: i32 = 7;
pub const NO_OVERLAY: i32 = 8;

pub const NO_TICKET: i32 = 9;
pub const LOBBY_FULL: i32 = 10;
pub const WRONG_APP: i32 = 11;

const ME: u64 = 76_561_197_960_287_930;

#[derive(Default)]
struct Fake {
    mode: i32,
    running: bool,
    starts: i32,
    pipe_frames: i32,
    achievements: BTreeMap<String, bool>,
    files: BTreeMap<String, Vec<u8>>,
    best: Option<i32>,
    best_details: Vec<i32>,
    /// Boards made, each with its order and display.
    made: BTreeMap<String, (i32, i32)>,
    /// Pages the overlay was asked for.
    pages: Vec<String>,
    next_call: u64,
    results: BTreeMap<u64, (i32, Vec<u8>)>,
    messages: VecDeque<(i32, Vec<u8>)>,
    /// The callback handed out and not freed.
    held: Option<Vec<u8>>,
    /// What else was asked of it, in order, for the test to read.
    log: Vec<String>,
    launch_line: String,
    lobby_data: BTreeMap<String, String>,
    /// How many of its servers have answered the search, and whether it goes on.
    answered: i32,
    searching: bool,
    inbox: VecDeque<(u64, Vec<u8>)>,
    /// Messages handed out and not released.
    out: i32,
    uploads_waiting: i32,
    most_uploads_waiting: i32,
}

static FAKE: Mutex<Option<Fake>> = Mutex::new(None);

struct Held(MutexGuard<'static, Option<Fake>>);

fn fake() -> Held {
    let mut guard = FAKE.lock().unwrap();
    guard.get_or_insert_with(Fake::default);
    Held(guard)
}

impl std::ops::Deref for Held {
    type Target = Fake;
    fn deref(&self) -> &Fake {
        self.0.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Fake {
        self.0.as_mut().unwrap()
    }
}

/// One answer's bytes, packed as the SDK packs them on this system.
#[derive(Default)]
struct Packed(Vec<u8>);

impl Packed {
    const PACK: usize = if cfg!(windows) { 8 } else { 4 };

    fn pad(&mut self, size: usize) {
        while self.0.len() % size.min(Self::PACK) != 0 {
            self.0.push(0xcd);
        }
    }
    fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn i32(mut self, v: i32) -> Self {
        self.pad(4);
        self.0.extend(v.to_ne_bytes());
        self
    }
    fn u64(mut self, v: u64) -> Self {
        self.pad(8);
        self.0.extend(v.to_ne_bytes());
        self
    }
    /// One of Steam's ids, which lies wherever the last field ended.
    fn id(mut self, v: u64) -> Self {
        self.0.extend(v.to_ne_bytes());
        self
    }
    /// An answer that holds ids and nothing wider than 4 bytes beside them.
    fn done_ids(mut self) -> Vec<u8> {
        self.pad(4);
        self.0
    }
    fn done(mut self) -> Vec<u8> {
        self.pad(8);
        self.0
    }
}

impl Fake {
    /// Keeps the answer to a new call and says it is done.
    fn answer(&mut self, id: i32, bytes: Vec<u8>) -> u64 {
        self.next_call += 1;
        let call = self.next_call;
        let size = bytes.len() as i32 + if self.mode == WRONG_SIZE { 4 } else { 0 };
        let done = Packed::default().u64(call).i32(id).i32(size).done();
        self.messages.push_back((703, done));
        self.results.insert(call, (id, bytes));
        call
    }
}

unsafe fn name(at: *const c_char) -> String {
    unsafe { CStr::from_ptr(at) }.to_str().unwrap().to_owned()
}

/// Forgets everything and sets what goes wrong.
#[no_mangle]
pub extern "C" fn fake_mode(mode: i32) {
    *fake() = Fake {
        mode,
        achievements: BTreeMap::from([("ACH_FIRST".into(), false)]),
        ..Fake::default()
    };
}

/// Sets what goes wrong from now on, and forgets nothing.
#[no_mangle]
pub extern "C" fn fake_turns(mode: i32) {
    fake().mode = mode;
}

#[no_mangle]
pub extern "C" fn fake_say(id: i32, first: i32, second: i32, size: i32) {
    let mut bytes = Vec::new();
    bytes.extend(first.to_ne_bytes());
    bytes.extend([0; 4]);
    bytes.extend(second.to_ne_bytes());
    bytes.extend([0; 12]);
    bytes.truncate(size as usize);
    fake().messages.push_back((id, bytes));
}

/// Starts less stops, then frames pumped, then the most uploads ever waiting at once.
#[no_mangle]
pub extern "C" fn fake_count(which: i32) -> i32 {
    let f = fake();
    match which {
        0 => f.starts,
        1 => f.pipe_frames,
        3 => f.out,
        _ => f.most_uploads_waiting,
    }
}

/// The pages asked for and the boards made, for the test to read.
#[no_mangle]
pub unsafe extern "C" fn fake_seen(out: *mut u8, most: usize) -> usize {
    let f = fake();
    let text = format!("{:?} {:?}", f.pages, f.made);
    let n = text.len().min(most);
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, n) };
    n
}

#[no_mangle]
pub extern "C" fn SteamAPI_RestartAppIfNecessary(_app: u32) -> bool {
    fake().mode == RESTART
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_InitFlat(message: *mut c_char) -> i32 {
    let mut f = fake();
    let (text, result): (&[u8], i32) = match f.mode {
        NO_CLIENT => (b"Cannot create IPC pipe\0", 2),
        OLD_LIBRARY_MESSAGE => (b"No license\0", 1),
        _ => {
            f.running = true;
            f.starts += 1;
            return 0;
        }
    };
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr().cast(), message, text.len()) };
    result
}

#[no_mangle]
pub extern "C" fn SteamAPI_Shutdown() {
    let mut f = fake();
    assert!(f.running);
    f.running = false;
    f.starts -= 1;
}

#[no_mangle]
pub extern "C" fn SteamAPI_GetHSteamPipe() -> i32 {
    7
}

#[cfg(not(missing_symbols))]
#[no_mangle]
pub extern "C" fn SteamAPI_ManualDispatch_Init() {}

#[no_mangle]
pub extern "C" fn SteamAPI_ManualDispatch_RunFrame(pipe: i32) {
    assert_eq!(pipe, 7);
    fake().pipe_frames += 1;
}

#[repr(C)]
pub struct Message {
    user: i32,
    id: i32,
    data: *const u8,
    size: i32,
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ManualDispatch_GetNextCallback(
    pipe: i32,
    out: *mut Message,
) -> bool {
    assert_eq!(pipe, 7);
    let mut f = fake();
    assert!(f.held.is_none(), "the last callback was not freed");
    let Some((id, bytes)) = f.messages.pop_front() else {
        return false;
    };
    let message = Message {
        user: 1,
        id,
        data: bytes.as_ptr(),
        size: bytes.len() as i32,
    };
    f.held = Some(bytes);
    unsafe { out.write(message) };
    true
}

#[no_mangle]
pub extern "C" fn SteamAPI_ManualDispatch_FreeLastCallback(_pipe: i32) {
    assert!(fake().held.take().is_some());
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ManualDispatch_GetAPICallResult(
    _pipe: i32,
    call: u64,
    out: *mut c_void,
    size: i32,
    id: i32,
    failed: *mut bool,
) -> bool {
    let mut f = fake();
    assert!(f.held.is_some(), "the answer is taken before its callback is freed");
    let (kept, bytes) = f.results.remove(&call).unwrap();
    assert_eq!((kept, bytes.len() as i32), (id, size));
    if id == 1106 {
        f.uploads_waiting -= 1;
    }
    unsafe {
        failed.write(f.mode == CALL_FAILS);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len());
    }
    f.mode != CALL_FAILS
}

/// Each interface is a different pointer, checked by each of its functions.
macro_rules! interfaces {
    ($($name:ident = $at:literal;)*) => {$(
        #[no_mangle]
        pub extern "C" fn $name() -> *mut c_void {
            if fake().mode == NO_INTERFACE { std::ptr::null_mut() } else { $at as *mut c_void }
        }
    )*};
}
interfaces! {
    SteamAPI_SteamUserStats_v013 = 0x10;
    SteamAPI_SteamRemoteStorage_v016 = 0x20;
    SteamAPI_SteamFriends_v018 = 0x30;
    SteamAPI_SteamUtils_v010 = 0x40;
    SteamAPI_SteamUser_v023 = 0x50;
    SteamAPI_SteamMatchmaking_v009 = 0x60;
    SteamAPI_SteamMatchmakingServers_v002 = 0x70;
    SteamAPI_SteamApps_v009 = 0x80;
    SteamAPI_SteamNetworkingMessages_SteamAPI_v002 = 0x90;
    SteamAPI_SteamGameServerUtils_v010 = 0xa0;
    SteamAPI_SteamGameServer_v015 = 0xb0;
    SteamAPI_SteamGameServerNetworkingMessages_SteamAPI_v002 = 0x90;
}

fn on(this: *mut c_void, want: usize) {
    assert_eq!(this as usize, want, "called on another interface");
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUser_GetSteamID(this: *mut c_void) -> u64 {
    on(this, 0x50);
    ME
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUtils_GetAppID(this: *mut c_void) -> u32 {
    assert!([0x40, 0xa0].contains(&(this as usize)));
    if fake().mode == WRONG_APP { 481 } else { 480 }
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUtils_IsOverlayEnabled(this: *mut c_void) -> bool {
    on(this, 0x40);
    fake().mode != NO_OVERLAY
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamFriends_ActivateGameOverlay(
    this: *mut c_void,
    dialog: *const c_char,
) {
    on(this, 0x30);
    fake().pages.push(unsafe { name(dialog) });
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamFriends_ActivateGameOverlayToStore(
    this: *mut c_void,
    app: u32,
    flag: i32,
) {
    on(this, 0x30);
    fake().pages.push(format!("store {app} {flag}"));
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamFriends_GetPersonaName(this: *mut c_void) -> *const c_char {
    on(this, 0x30);
    c"Ash".as_ptr()
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamFriends_GetFriendPersonaName(
    this: *mut c_void,
    who: u64,
) -> *const c_char {
    on(this, 0x30);
    if who == ME { c"Ash" } else { c"Ro\u{202e}wan\n" }.as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_GetAchievement(
    this: *mut c_void,
    id: *const c_char,
    has: *mut bool,
) -> bool {
    on(this, 0x10);
    match fake().achievements.get(&unsafe { name(id) }) {
        Some(&got) => {
            unsafe { has.write(got) };
            true
        }
        None => false,
    }
}

fn set(this: *mut c_void, id: &str, to: bool) -> bool {
    on(this, 0x10);
    match fake().achievements.get_mut(id) {
        Some(got) => {
            *got = to;
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_SetAchievement(
    this: *mut c_void,
    id: *const c_char,
) -> bool {
    set(this, &unsafe { name(id) }, true)
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_ClearAchievement(
    this: *mut c_void,
    id: *const c_char,
) -> bool {
    set(this, &unsafe { name(id) }, false)
}

#[cfg(not(missing_symbols))]
#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUserStats_StoreStats(this: *mut c_void) -> bool {
    on(this, 0x10);
    let mut f = fake();
    let result = if f.mode == NOT_STORED { 2 } else { 1 };
    let bytes = Packed::default().u64(480).i32(result).done();
    f.messages.push_back((1102, bytes));
    true
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_FindLeaderboard(
    this: *mut c_void,
    board: *const c_char,
) -> u64 {
    on(this, 0x10);
    let board = unsafe { name(board) };
    let known = board == "Kills" || fake().made.contains_key(&board);
    let bytes = Packed::default()
        .u64(if known { 0xb0a2d } else { 0 })
        .u8(known.into())
        .done();
    fake().answer(1104, bytes)
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_FindOrCreateLeaderboard(
    this: *mut c_void,
    board: *const c_char,
    order: i32,
    display: i32,
) -> u64 {
    on(this, 0x10);
    let mut f = fake();
    f.made.insert(unsafe { name(board) }, (order, display));
    let bytes = Packed::default().u64(0xb0a2d).u8(1).done();
    f.answer(1104, bytes)
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_UploadLeaderboardScore(
    this: *mut c_void,
    board: u64,
    method: i32,
    score: i32,
    details: *const i32,
    count: i32,
) -> u64 {
    on(this, 0x10);
    assert_eq!((board, method), (0xb0a2d, 1));
    assert_eq!(details.is_null(), count == 0);
    assert!((0..=64).contains(&count));
    let details = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(details, count as usize) }.to_vec()
    };
    let mut f = fake();
    f.uploads_waiting += 1;
    f.most_uploads_waiting = f.most_uploads_waiting.max(f.uploads_waiting);
    let better = f.best.is_none_or(|b| score > b);
    if better {
        f.best = Some(score);
        f.best_details = details;
    }
    let bytes = Packed::default()
        .u8(1)
        .u64(board)
        .i32(score)
        .u8(better.into())
        .i32(if better { 2 } else { 0 })
        .i32(0)
        .done();
    f.answer(1106, bytes)
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUserStats_DownloadLeaderboardEntries(
    this: *mut c_void,
    board: u64,
    request: i32,
    start: i32,
    end: i32,
) -> u64 {
    on(this, 0x10);
    // The range comes back as the number of entries, and the kind of page in the entries' id.
    let count = if request == 0 { end - start + 1 } else { 2 };
    let bytes = Packed::default()
        .u64(board)
        .u64(0xe0 + request as u64)
        .i32(count.min(2))
        .done();
    fake().answer(1105, bytes)
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUserStats_GetDownloadedLeaderboardEntry(
    this: *mut c_void,
    entries: u64,
    index: i32,
    out: *mut c_void,
    details: *mut i32,
    most: i32,
) -> bool {
    on(this, 0x10);
    assert!((0xe0..=0xe2).contains(&entries));
    assert!(!details.is_null() && most == 64);
    let me = index == 1;
    let kept = if me { fake().best_details.clone() } else { Vec::new() };
    unsafe { std::ptr::copy_nonoverlapping(kept.as_ptr(), details, kept.len()) };
    let bytes = Packed::default()
        .u64(if me { ME } else { 5 })
        .i32(index + 1)
        .i32(if me { fake().best.unwrap_or(0) } else { 900 })
        .i32(kept.len() as i32)
        .u64(u64::MAX)
        .done();
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len()) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamRemoteStorage_FileWrite(
    this: *mut c_void,
    file: *const c_char,
    data: *const c_void,
    len: i32,
) -> bool {
    on(this, 0x20);
    let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) };
    fake().files.insert(unsafe { name(file) }, data.to_vec());
    true
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamRemoteStorage_FileRead(
    this: *mut c_void,
    file: *const c_char,
    out: *mut c_void,
    len: i32,
) -> i32 {
    on(this, 0x20);
    let f = fake();
    let data = &f.files[&unsafe { name(file) }];
    let n = data.len().min(len as usize);
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), out.cast(), n) };
    n as i32
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamRemoteStorage_FileExists(
    this: *mut c_void,
    file: *const c_char,
) -> bool {
    on(this, 0x20);
    fake().files.contains_key(&unsafe { name(file) })
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamRemoteStorage_GetFileSize(
    this: *mut c_void,
    file: *const c_char,
) -> i32 {
    on(this, 0x20);
    fake().files[&unsafe { name(file) }].len() as i32
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamRemoteStorage_FileDelete(
    this: *mut c_void,
    file: *const c_char,
) -> bool {
    on(this, 0x20);
    fake().files.remove(&unsafe { name(file) }).is_some()
}

// Finding others: tickets, presence, lobbies and the list of servers.

const LOBBY: u64 = 0x0186_0000_0000_0007;

fn log(text: String) {
    fake().log.push(text);
}

/// What was logged since the last look.
#[no_mangle]
pub unsafe extern "C" fn fake_log(out: *mut u8, most: usize) -> usize {
    let text = std::mem::take(&mut fake().log).join("\n");
    let n = text.len().min(most);
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, n) };
    n
}

/// Says callback `id` with these bytes.
#[no_mangle]
pub unsafe extern "C" fn fake_say_bytes(id: i32, data: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(data, len) }.to_vec();
    fake().messages.push_back((id, bytes));
}

#[no_mangle]
pub unsafe extern "C" fn fake_launch_line(line: *const c_char) {
    fake().launch_line = unsafe { name(line) };
}

/// A message from `from` arrives.
#[no_mangle]
pub unsafe extern "C" fn fake_message(from: u64, data: *const u8, len: usize) {
    let bytes = unsafe { std::slice::from_raw_parts(data, len) }.to_vec();
    fake().inbox.push_back((from, bytes));
}

/// So many servers have answered, and the search goes on or not.
#[no_mangle]
pub extern "C" fn fake_servers(answered: i32, searching: i32) {
    let mut f = fake();
    f.answered = answered;
    f.searching = searching != 0;
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUser_GetAuthSessionTicket(
    this: *mut c_void,
    out: *mut c_void,
    most: i32,
    len: *mut u32,
    server: *const Identity,
) -> u32 {
    on(this, 0x50);
    let server = unsafe { (*server).id };
    log(format!("ticket for {server}"));
    let ticket = b"TICKET";
    assert!(most as usize >= ticket.len());
    unsafe {
        std::ptr::copy_nonoverlapping(ticket.as_ptr(), out.cast(), ticket.len());
        len.write(ticket.len() as u32);
    }
    let mut f = fake();
    if f.mode == CALL_FAILS {
        return 0;
    }
    if f.mode != NO_TICKET {
        f.messages.push_back((163, Packed::default().i32(31).i32(1).done()));
    }
    31
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamUser_GetAuthTicketForWebApi(
    this: *mut c_void,
    service: *const c_char,
) -> u32 {
    on(this, 0x50);
    log(format!("token for {}", unsafe { name(service) }));
    let mut bytes = Packed::default().i32(32).i32(1).i32(5).done();
    bytes.truncate(12);
    bytes.extend(b"TOKEN");
    bytes.resize(12 + 2560, 0);
    fake().messages.push_back((168, bytes));
    32
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamUser_CancelAuthTicket(this: *mut c_void, ticket: u32) {
    on(this, 0x50);
    log(format!("cancel {ticket}"));
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamApps_BIsDlcInstalled(this: *mut c_void, app: u32) -> bool {
    on(this, 0x80);
    app == 990
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamApps_GetLaunchCommandLine(
    this: *mut c_void,
    out: *mut c_char,
    most: i32,
) -> i32 {
    on(this, 0x80);
    let line = fake().launch_line.clone();
    assert!(line.len() < most as usize);
    unsafe { std::ptr::copy_nonoverlapping(line.as_ptr().cast(), out, line.len()) };
    line.len() as i32
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamFriends_SetRichPresence(
    this: *mut c_void,
    key: *const c_char,
    value: *const c_char,
) -> bool {
    on(this, 0x30);
    log(format!("{}={}", unsafe { name(key) }, unsafe { name(value) }));
    true
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamFriends_ActivateGameOverlayInviteDialog(
    this: *mut c_void,
    lobby: u64,
) {
    on(this, 0x30);
    assert_eq!(lobby, LOBBY);
    log("invite".into());
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_CreateLobby(
    this: *mut c_void,
    kind: i32,
    most: i32,
) -> u64 {
    on(this, 0x60);
    log(format!("lobby {kind} {most}"));
    fake().answer(513, Packed::default().i32(1).u64(LOBBY).done())
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_JoinLobby(this: *mut c_void, lobby: u64) -> u64 {
    on(this, 0x60);
    let response = if fake().mode == LOBBY_FULL { 4 } else { 1 };
    let bytes = Packed::default().u64(lobby).i32(0).u8(0).i32(response).done();
    fake().answer(504, bytes)
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_LeaveLobby(this: *mut c_void, lobby: u64) {
    on(this, 0x60);
    assert_eq!(lobby, LOBBY);
    log("leave".into());
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamMatchmaking_AddRequestLobbyListStringFilter(
    this: *mut c_void,
    key: *const c_char,
    value: *const c_char,
    compare: i32,
) {
    on(this, 0x60);
    log(format!("with {} {} {compare}", unsafe { name(key) }, unsafe { name(value) }));
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_AddRequestLobbyListFilterSlotsAvailable(
    this: *mut c_void,
    places: i32,
) {
    on(this, 0x60);
    log(format!("places {places}"));
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_AddRequestLobbyListResultCountFilter(
    this: *mut c_void,
    _most: i32,
) {
    on(this, 0x60);
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_RequestLobbyList(this: *mut c_void) -> u64 {
    on(this, 0x60);
    fake().answer(510, 2i32.to_ne_bytes().to_vec())
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_GetLobbyByIndex(this: *mut c_void, i: i32) -> u64 {
    on(this, 0x60);
    assert!((0..2).contains(&i));
    LOBBY + i as u64
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_GetNumLobbyMembers(this: *mut c_void, _: u64) -> i32 {
    on(this, 0x60);
    2
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex(
    this: *mut c_void,
    _: u64,
    i: i32,
) -> u64 {
    on(this, 0x60);
    [ME, 5][i as usize]
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_GetLobbyOwner(this: *mut c_void, lobby: u64) -> u64 {
    on(this, 0x60);
    if lobby == LOBBY { ME } else { 5 }
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamMatchmaking_GetLobbyData(
    this: *mut c_void,
    _: u64,
    key: *const c_char,
) -> *const c_char {
    on(this, 0x60);
    // Kept for good, as Steam keeps its own for a while.
    let value = fake().lobby_data.get(&unsafe { name(key) }).cloned().unwrap_or_default();
    std::ffi::CString::new(value).unwrap().into_raw()
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamMatchmaking_SetLobbyData(
    this: *mut c_void,
    lobby: u64,
    key: *const c_char,
    value: *const c_char,
) -> bool {
    on(this, 0x60);
    if lobby != LOBBY {
        return false;
    }
    let (key, value) = unsafe { (name(key), name(value)) };
    fake().lobby_data.insert(key, value);
    true
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_SetLobbyJoinable(
    this: *mut c_void,
    lobby: u64,
    open: bool,
) -> bool {
    on(this, 0x60);
    log(format!("open {open}"));
    lobby == LOBBY
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmaking_SetLobbyGameServer(
    this: *mut c_void,
    lobby: u64,
    ip: u32,
    port: u16,
    server: u64,
) {
    on(this, 0x60);
    let mut bytes = Packed::default().u64(lobby).u64(server).i32(ip as i32).done();
    bytes.extend(port.to_ne_bytes());
    bytes.extend([0; 2]);
    fake().messages.push_back((509, bytes));
}

const LIST: usize = 0x700;

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamMatchmakingServers_RequestInternetServerList(
    this: *mut c_void,
    app: u32,
    filters: *const *const [[u8; 256]; 2],
    count: u32,
    listener: *const *const extern "C" fn(*mut c_void, *mut c_void, i32),
) -> *mut c_void {
    on(this, 0x70);
    for i in 0..count as usize {
        let [key, value] = unsafe { **filters.add(i) };
        let text = |b: &[u8]| String::from_utf8(b.split(|b| *b == 0).next().unwrap().into()).unwrap();
        log(format!("filter {}={}", text(&key), text(&value)));
    }
    log(format!("list {app}"));
    // Steam calls the listener's methods: the three it has.
    for method in 0..3 {
        unsafe { (*(*listener).add(method))(listener as *mut c_void, LIST as *mut c_void, 0) };
    }
    fake().searching = true;
    LIST as *mut c_void
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_RequestLANServerList(
    this: *mut c_void,
    app: u32,
    _listener: *const c_void,
) -> *mut c_void {
    on(this, 0x70);
    log(format!("local list {app}"));
    LIST as *mut c_void
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_GetServerCount(
    this: *mut c_void,
    list: *mut c_void,
) -> i32 {
    on(this, 0x70);
    assert_eq!(list as usize, LIST);
    if fake().answered == 0 { 0 } else { 3 }
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_IsRefreshing(
    this: *mut c_void,
    list: *mut c_void,
) -> bool {
    on(this, 0x70);
    assert_eq!(list as usize, LIST);
    fake().searching
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_GetServerDetails(
    this: *mut c_void,
    list: *mut c_void,
    i: i32,
) -> *const u8 {
    on(this, 0x70);
    assert_eq!(list as usize, LIST);
    assert!((0..3).contains(&i));
    let mut text = Vec::new();
    text.extend((40000 + i as u16).to_ne_bytes());
    text.extend(40100u16.to_ne_bytes());
    text.extend(0xcb00_7105u32.to_ne_bytes());
    text.extend(31i32.to_ne_bytes());
    text.extend([(i < fake().answered) as u8, 0]);
    let field = |text: &mut Vec<u8>, value: &str, len: usize| {
        text.extend(value.as_bytes());
        text.extend(vec![0; len - value.len()]);
    };
    field(&mut text, "480", 32);
    field(&mut text, "harbour", 32);
    field(&mut text, "A game", 64);
    text.extend([0; 2]);
    for n in [480, 12, 100, 2] {
        text.extend(i32::to_ne_bytes(n));
    }
    text.extend([1, 0, 0, 0]);
    text.extend([0; 8]);
    field(&mut text, "North\u{7}", 64);
    field(&mut text, "duel,eu", 128);
    text.extend((0x0140_0000_0000_0000u64 + i as u64).to_ne_bytes());
    assert_eq!(text.len(), 372);
    text.leak().as_ptr()
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_CancelQuery(
    this: *mut c_void,
    list: *mut c_void,
) {
    on(this, 0x70);
    assert_eq!(list as usize, LIST);
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamMatchmakingServers_ReleaseRequest(
    this: *mut c_void,
    list: *mut c_void,
) {
    on(this, 0x70);
    assert_eq!(list as usize, LIST);
    log("list over".into());
}

// Messages between users.

#[repr(C)]
pub struct Identity {
    kind: i32,
    size: i32,
    id: u64,
    rest: [u8; 120],
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_SteamNetworkingIdentity_Clear(at: *mut Identity) {
    unsafe { at.write(Identity { kind: 0, size: 0, id: 0, rest: [0; 120] }) };
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_SteamNetworkingIdentity_SetSteamID64(at: *mut Identity, id: u64) {
    unsafe {
        (*at).kind = 16;
        (*at).size = 8;
        (*at).id = id;
    }
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_SteamNetworkingIdentity_GetSteamID64(at: *const Identity) -> u64 {
    unsafe { if (*at).kind == 16 { (*at).id } else { 0 } }
}

#[repr(C)]
pub struct Received {
    data: *mut u8,
    size: i32,
    connection: u32,
    from: Identity,
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamNetworkingMessages_SendMessageToUser(
    this: *mut c_void,
    to: *const Identity,
    data: *const c_void,
    len: u32,
    flags: i32,
    channel: i32,
) -> i32 {
    on(this, 0x90);
    assert_eq!((flags, channel), (8, 0));
    let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) };
    log(format!("to {}: {}", unsafe { (*to).id }, String::from_utf8_lossy(data)));
    1
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel(
    this: *mut c_void,
    channel: i32,
    out: *mut *mut Received,
    most: i32,
) -> i32 {
    on(this, 0x90);
    assert_eq!(channel, 0);
    let mut f = fake();
    let mut n = 0;
    while n < most && !f.inbox.is_empty() {
        let (from, data) = f.inbox.pop_front().unwrap();
        let size = data.len() as i32;
        let message = Received {
            data: data.leak().as_mut_ptr(),
            size,
            connection: 0,
            from: Identity { kind: 16, size: 8, id: from, rest: [0; 120] },
        };
        unsafe { out.add(n as usize).write(Box::leak(Box::new(message))) };
        f.out += 1;
        n += 1;
    }
    n
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_SteamNetworkingMessage_t_Release(message: *mut Received) {
    drop(unsafe { Box::from_raw(message) });
    fake().out -= 1;
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamNetworkingMessages_AcceptSessionWithUser(
    this: *mut c_void,
    who: *const Identity,
) -> bool {
    on(this, 0x90);
    log(format!("accept {}", unsafe { (*who).id }));
    true
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser(
    this: *mut c_void,
    who: *const Identity,
) -> bool {
    on(this, 0x90);
    log(format!("close {}", unsafe { (*who).id }));
    true
}

// A server's half.

#[no_mangle]
pub unsafe extern "C" fn SteamInternal_GameServer_Init_V2(
    ip: u32,
    game: u16,
    query: u16,
    mode: i32,
    version: *const c_char,
    interfaces: *const c_char,
    message: *mut c_char,
) -> i32 {
    let mut f = fake();
    if f.mode == OLD_LIBRARY_MESSAGE {
        let text = b"No app id\0";
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr().cast(), message, text.len()) };
        return 1;
    }
    let mut names = Vec::new();
    let mut at = interfaces;
    while unsafe { at.read() } != 0 {
        let one = unsafe { name(at) };
        at = unsafe { at.add(one.len() + 1) };
        names.push(one);
    }
    f.running = true;
    f.starts += 1;
    f.log.push(format!("start {ip} {game} {query} {mode} {} {names:?}", unsafe { name(version) }));
    0
}

#[no_mangle]
pub extern "C" fn SteamGameServer_Shutdown() {
    SteamAPI_Shutdown();
}

#[no_mangle]
pub extern "C" fn SteamGameServer_GetHSteamPipe() -> i32 {
    7
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamGameServer_GetSteamID(this: *mut c_void) -> u64 {
    on(this, 0xb0);
    0x0140_0000_0000_0001
}

macro_rules! texts {
    ($($name:ident)*) => {$(
        #[no_mangle]
        pub unsafe extern "C" fn $name(this: *mut c_void, text: *const c_char) {
            on(this, 0xb0);
            let what = stringify!($name).rsplit('_').next().unwrap();
            log(format!("{what} {}", unsafe { name(text) }));
        }
    )*};
}
texts! {
    SteamAPI_ISteamGameServer_SetProduct
    SteamAPI_ISteamGameServer_SetGameDescription
    SteamAPI_ISteamGameServer_SetModDir
    SteamAPI_ISteamGameServer_LogOn
    SteamAPI_ISteamGameServer_SetServerName
    SteamAPI_ISteamGameServer_SetMapName
    SteamAPI_ISteamGameServer_SetGameTags
}

macro_rules! numbers {
    ($($name:ident: $kind:ty;)*) => {$(
        #[no_mangle]
        pub extern "C" fn $name(this: *mut c_void, n: $kind) {
            on(this, 0xb0);
            let what = stringify!($name).rsplit('_').next().unwrap();
            log(format!("{what} {n}"));
        }
    )*};
}
numbers! {
    SteamAPI_ISteamGameServer_SetDedicatedServer: bool;
    SteamAPI_ISteamGameServer_SetMaxPlayerCount: i32;
    SteamAPI_ISteamGameServer_SetBotPlayerCount: i32;
    SteamAPI_ISteamGameServer_SetPasswordProtected: bool;
    SteamAPI_ISteamGameServer_SetAdvertiseServerActive: bool;
    SteamAPI_ISteamGameServer_EndAuthSession: u64;
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamGameServer_LogOnAnonymous(this: *mut c_void) {
    on(this, 0xb0);
    fake().messages.push_back((101, Vec::new()));
}

#[no_mangle]
pub extern "C" fn SteamAPI_ISteamGameServer_LogOff(this: *mut c_void) {
    on(this, 0xb0);
    log("LogOff".into());
}

#[no_mangle]
pub unsafe extern "C" fn SteamAPI_ISteamGameServer_BeginAuthSession(
    this: *mut c_void,
    ticket: *const c_void,
    len: i32,
    player: u64,
) -> i32 {
    on(this, 0xb0);
    if unsafe { std::slice::from_raw_parts(ticket.cast::<u8>(), len as usize) } != b"TICKET" {
        return 1;
    }
    let bytes = Packed::default().id(player).i32(0).id(player + 1).done_ids();
    fake().messages.push_back((143, bytes));
    0
}
