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
    on(this, 0x40);
    480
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
    if who == ME { c"Ash" } else { c"Rowan" }.as_ptr()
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
