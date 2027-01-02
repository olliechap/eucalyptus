//! What both halves of the Steam module share: opening the library, finding its functions, the
//! layout of its answers, its queue of callbacks and its messages between users. Every `unsafe`
//! call here is behind a safe function.

use std::ffi::{c_char, c_void, CStr};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::joining::{StoreId, MAX_STORE_MESSAGE};
use crate::ServiceError;

/// The library's file name on this system.
pub const LIBRARY_NAME: &str = if cfg!(windows) {
    "steam_api64.dll"
} else if cfg!(target_os = "macos") {
    "libsteam_api.dylib"
} else {
    "libsteam_api.so"
};

/// One Steam at a time, a player's or a server's: its own state is one per process.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Holds the process's one place while it lives.
pub struct Claim(());

impl Claim {
    pub fn take() -> Result<Self, ServiceError> {
        if RUNNING.swap(true, Ordering::AcqRel) {
            Err(ServiceError::AlreadyStarted)
        } else {
            Ok(Claim(()))
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// The library's full path: `given`, or [`LIBRARY_NAME`] beside the executable.
pub fn library_path(given: Option<&Path>) -> Result<PathBuf, ServiceError> {
    let fail = |path: String, message: String| ServiceError::Library { path, message };
    let path = match given {
        Some(path) => path.to_owned(),
        None => std::env::current_exe()
            .map_err(|e| fail(LIBRARY_NAME.into(), e.to_string()))?
            .with_file_name(LIBRARY_NAME),
    };
    // A bare name would be looked up along the system's search path, where anyone can put
    // a library.
    if !path.is_absolute() {
        return Err(fail(
            path.display().to_string(),
            "the path must be a full one".into(),
        ));
    }
    Ok(path)
}

/// Opens the library for good.
pub fn open_library(path: &Path) -> Result<ManuallyDrop<libloading::Library>, ServiceError> {
    // SAFETY: opening a library runs its start-up code. The path is a full one, given by the
    // game or beside its own executable, so it is the library the game shipped.
    let lib = unsafe { libloading::Library::new(path) }.map_err(|e| ServiceError::Library {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    // Never unloaded, whatever happens next: Steam starts threads of its own in it.
    let lib = ManuallyDrop::new(lib);
    crate::refresh_crash_modules();
    Ok(lib)
}

/// Joins tables of functions, or lists everything any of them lacks.
pub fn all_found<A, B, C>(
    path: &Path,
    supported: &'static str,
    a: Result<A, Vec<String>>,
    b: Result<B, Vec<String>>,
    c: Result<C, Vec<String>>,
) -> Result<(A, B, C), ServiceError> {
    match (a, b, c) {
        (Ok(a), Ok(b), Ok(c)) => Ok((a, b, c)),
        (a, b, c) => {
            let lists = [a.err(), b.err(), c.err()];
            Err(ServiceError::WrongVersion {
                path: path.display().to_string(),
                supported,
                missing: lists.into_iter().flatten().flatten().collect(),
            })
        }
    }
}

/// Two tables as one.
pub fn both<A, B>(
    a: Result<A, Vec<String>>,
    b: Result<B, Vec<String>>,
) -> Result<(A, B), Vec<String>> {
    match (a, b) {
        (Ok(a), Ok(b)) => Ok((a, b)),
        (a, b) => Err([a.err(), b.err()].into_iter().flatten().flatten().collect()),
    }
}

/// The SDK packs its callback structs to 4 bytes on Linux and macOS and to 8 on Windows
/// (unverified, see the module's note), so fields are read by offset from bytes and no struct
/// here claims a layout.
pub const PACK: usize = if cfg!(windows) { 8 } else { 4 };

/// The offset of a field of `size` bytes after `end` bytes of others.
pub const fn at(end: usize, size: usize) -> usize {
    let align = if size < PACK { size } else { PACK };
    end.div_ceil(align) * align
}

/// `EResult`'s "OK".
pub const RESULT_OK: i32 = 1;

/// `SteamErrMsg`: a buffer the library writes a zero-ended message into.
pub const MESSAGE_LEN: usize = 1024;

/// Reads a callback's bytes. A field past their end is `None`, never read.
#[derive(Clone, Copy)]
pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Fields<'a> {
    fn array<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }

    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }

    pub fn u16(self, at: usize) -> Option<u16> {
        self.array(at).map(u16::from_ne_bytes)
    }

    pub fn i32(self, at: usize) -> Option<i32> {
        self.array(at).map(i32::from_ne_bytes)
    }

    pub fn u32(self, at: usize) -> Option<u32> {
        self.array(at).map(u32::from_ne_bytes)
    }

    pub fn u64(self, at: usize) -> Option<u64> {
        self.array(at).map(u64::from_ne_bytes)
    }

    /// A zero-ended text in a field of `len` bytes; one with no zero is the whole field.
    pub fn text(self, at: usize, len: usize) -> Option<String> {
        let field: &'a [u8] = self.0.get(at..at.checked_add(len)?)?;
        let end = field.iter().position(|&b| b == 0).unwrap_or(len);
        Some(String::from_utf8_lossy(&field[..end]).into_owned())
    }
}

/// An answer's bytes, aligned for any field and larger than any answer.
#[repr(C, align(8))]
pub struct Answer(pub [u8; Self::LEN]);

impl Answer {
    pub const LEN: usize = 64;

    fn bytes<const N: usize>(&self, at: usize) -> [u8; N] {
        let mut out = [0; N];
        out.copy_from_slice(&self.0[at..at + N]);
        out
    }

    pub fn u8_at(&self, at: usize) -> u8 {
        self.0[at]
    }

    pub fn i32_at(&self, at: usize) -> i32 {
        i32::from_ne_bytes(self.bytes(at))
    }

    pub fn u64_at(&self, at: usize) -> u64 {
        u64::from_ne_bytes(self.bytes(at))
    }
}

/// An interface pointer.
pub type This = *mut c_void;
/// C++'s `bool`, read as a byte so that no value the library returns is undefined.
pub type CBool = u8;

/// Declares the functions, finds them all, and lists every one that is missing.
macro_rules! functions {
    ($table:ident: $($name:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[derive(Clone, Copy)]
        pub struct $table { $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl $table {
            pub fn find(lib: &libloading::Library) -> Result<Self, Vec<String>> {
                let mut missing = Vec::new();
                // SAFETY: each symbol is taken as the C function of that name in Valve's public
                // documentation (the module's note lists the pages). `open_library` never
                // unloads the library, so the copied pointers stay valid.
                $(let $name = unsafe {
                    lib.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                        concat!($symbol, "\0").as_bytes(),
                    )
                }
                .map(|symbol| *symbol)
                .map_err(|_| missing.push($symbol.to_string()));)*
                match ($($name,)*) {
                    ($(Ok($name),)*) => Ok(Self { $($name,)* }),
                    _ => Err(missing),
                }
            }
        }
    };
}
pub(super) use functions;

/// Copies a zero-ended string; null is an empty one.
///
/// # Safety
///
/// `at` is null or points at a string with a zero at its end that lives for this call.
pub unsafe fn text(at: *const c_char) -> String {
    if at.is_null() {
        return String::new();
    }
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned()
}

/// The message Steam left for a failed start. The library ends it itself; the last byte is made
/// sure of here.
pub fn start_message(mut message: [c_char; MESSAGE_LEN]) -> String {
    message[MESSAGE_LEN - 1] = 0;
    // SAFETY: the buffer is ours, live, and has a zero at its end.
    unsafe { text(message.as_ptr()) }
}

/// `CallbackMsg_t`. Every field lies at the same offset for either packing.
#[repr(C)]
pub struct RawMessage {
    user: i32,
    id: i32,
    data: *const u8,
    size: i32,
}

const _: () = assert!(std::mem::offset_of!(RawMessage, data) == 8);
const _: () = assert!(std::mem::offset_of!(RawMessage, size) == 16);

functions! {
    PipeFunctions:
    dispatch_init = "SteamAPI_ManualDispatch_Init": fn();
    run_frame = "SteamAPI_ManualDispatch_RunFrame": fn(i32);
    next_callback = "SteamAPI_ManualDispatch_GetNextCallback": fn(i32, *mut RawMessage) -> CBool;
    free_callback = "SteamAPI_ManualDispatch_FreeLastCallback": fn(i32);
    call_result = "SteamAPI_ManualDispatch_GetAPICallResult":
        fn(i32, u64, *mut c_void, i32, i32, *mut CBool) -> CBool;
}

/// Steam's queue of callbacks. Only a started Steam makes one.
pub struct Pipe {
    f: PipeFunctions,
    pipe: i32,
}

impl Pipe {
    /// # Safety
    ///
    /// Steam is started and stays so while this is used, on one thread, and `pipe` is what it
    /// gave for the half that was started.
    pub unsafe fn new(f: PipeFunctions, pipe: i32) -> Self {
        // SAFETY: Steam is started, which is all it needs.
        unsafe { (f.dispatch_init)() };
        Self { f, pipe }
    }

    pub fn run_frame(&self) {
        // SAFETY: the pipe came from the started library, and manual dispatch is on.
        unsafe { (self.f.run_frame)(self.pipe) }
    }

    /// The next thing Steam has to say, as `decode` reads its id and bytes, or `None` when there
    /// is no more. Each is given back with [`Self::free`] once it is dealt with, a finished
    /// call's answer taken before.
    pub fn next<T>(&self, decode: impl FnOnce(i32, &[u8]) -> T) -> Option<T> {
        let mut raw = RawMessage {
            user: 0,
            id: 0,
            data: std::ptr::null(),
            size: 0,
        };
        // SAFETY: `raw` has the message's layout and room for either packing.
        if unsafe { (self.f.next_callback)(self.pipe, &mut raw) } == 0 {
            return None;
        }
        let size = usize::try_from(raw.size).unwrap_or(0);
        let data: &[u8] = if raw.data.is_null() || size == 0 {
            &[]
        } else {
            // SAFETY: Steam says `size` bytes lie at `data`, which stay until the free in
            // `free`; the slice ends with this function.
            unsafe { std::slice::from_raw_parts(raw.data, size) }
        };
        Some(decode(raw.id, data))
    }

    /// Gives the last message back. Called once after each [`Self::next`] that gave one.
    pub fn free(&self) {
        // SAFETY: called once for the callback just taken, as the documentation asks.
        unsafe { (self.f.free_callback)(self.pipe) }
    }

    /// The answer to `call`, or `None` when Steam failed to get one.
    pub fn call_result(&self, call: u64, id: i32, size: usize) -> Option<Answer> {
        if size > Answer::LEN {
            return None;
        }
        let mut answer = Answer([0; Answer::LEN]);
        let mut failed: CBool = 0;
        // SAFETY: the buffer has at least `size` bytes (checked above), and Steam writes no
        // more than the size it is given.
        let ok = unsafe {
            (self.f.call_result)(
                self.pipe,
                call,
                answer.0.as_mut_ptr().cast(),
                size as i32,
                id,
                &mut failed,
            )
        };
        (ok != 0 && failed == 0).then_some(answer)
    }
}

/// `SteamNetworkingIdentity`, kept as bytes: only the library's own functions write and read it.
/// It is 136 bytes in the public bindings; the room past that is for a later library's.
#[repr(C, align(8))]
pub struct Identity([u8; 256]);

functions! {
    MessageFunctions:
    identity_clear = "SteamAPI_SteamNetworkingIdentity_Clear": fn(*mut Identity);
    identity_set = "SteamAPI_SteamNetworkingIdentity_SetSteamID64": fn(*mut Identity, u64);
    identity_get = "SteamAPI_SteamNetworkingIdentity_GetSteamID64": fn(*const c_void) -> u64;
    send = "SteamAPI_ISteamNetworkingMessages_SendMessageToUser":
        fn(This, *const Identity, *const c_void, u32, i32, i32) -> i32;
    receive = "SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel":
        fn(This, i32, *mut *mut ReceivedMessage, i32) -> i32;
    accept = "SteamAPI_ISteamNetworkingMessages_AcceptSessionWithUser":
        fn(This, *const Identity) -> CBool;
    close = "SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser":
        fn(This, *const Identity) -> CBool;
    release = "SteamAPI_SteamNetworkingMessage_t_Release": fn(*mut ReceivedMessage);
}

/// The front of `SteamNetworkingMessage_t`. The sender's identity starts right after these.
#[repr(C)]
pub struct ReceivedMessage {
    data: *const u8,
    size: i32,
    connection: u32,
}

const _: () = assert!(std::mem::offset_of!(ReceivedMessage, size) == 8);
const _: () = assert!(std::mem::size_of::<ReceivedMessage>() == 16);

/// The channel the engine's join messages use.
const CHANNEL: i32 = 0;
/// `k_nSteamNetworkingSend_Reliable`.
const RELIABLE: i32 = 8;
/// How many messages are taken from Steam at once, and the most taken in one call.
const BATCH: usize = 32;
const MOST_TAKEN: usize = 256;

/// `SteamNetworkingMessagesSessionRequest_t`: an identity, and nothing else.
pub const SESSION_REQUEST: i32 = 1251;

/// Steam's messages between users, for a player or a server.
pub struct Messages {
    f: MessageFunctions,
    this: This,
}

impl Messages {
    /// # Safety
    ///
    /// Steam is started and stays so while this is used, on one thread, and `this` is the
    /// messages interface of the half that was started, not null.
    pub unsafe fn new(f: MessageFunctions, this: This) -> Self {
        Self { f, this }
    }

    pub fn identity(&self, who: StoreId) -> Identity {
        let mut identity = Identity([0; 256]);
        // SAFETY: the library's own functions write its own type, for which there is room.
        unsafe {
            (self.f.identity_clear)(&mut identity);
            (self.f.identity_set)(&mut identity, who.0);
        }
        identity
    }

    pub fn send(&self, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        if data.is_empty() || data.len() > MAX_STORE_MESSAGE {
            return Err(ServiceError::Refused("a message of that size"));
        }
        let identity = self.identity(to);
        // SAFETY: a live interface, an identity the library filled, and readable bytes that
        // Steam copies before it returns.
        let result = unsafe {
            (self.f.send)(
                self.this,
                &identity,
                data.as_ptr().cast(),
                data.len() as u32,
                RELIABLE,
                CHANNEL,
            )
        };
        if result == RESULT_OK {
            Ok(())
        } else {
            Err(ServiceError::Refused("the message"))
        }
    }

    pub fn take(&self, out: &mut Vec<(StoreId, Vec<u8>)>) {
        let mut taken = 0;
        while taken < MOST_TAKEN {
            let mut batch = [std::ptr::null_mut::<ReceivedMessage>(); BATCH];
            // SAFETY: a live interface and room for as many pointers as it is told.
            let n =
                unsafe { (self.f.receive)(self.this, CHANNEL, batch.as_mut_ptr(), BATCH as i32) };
            let n = usize::try_from(n).unwrap_or(0).min(BATCH);
            for &message in batch[..n].iter().filter(|m| !m.is_null()) {
                // SAFETY: Steam gave `message`, which is ours until it is released below. The
                // sender's identity lies after the front this reads, and the library reads it.
                let (front, from) = unsafe {
                    let front = message.read();
                    (front, (self.f.identity_get)(message.add(1).cast()))
                };
                let size = usize::try_from(front.size).unwrap_or(0);
                if from != 0 && !front.data.is_null() && (1..=MAX_STORE_MESSAGE).contains(&size) {
                    // SAFETY: Steam says `size` bytes lie at `data` until the release.
                    let data = unsafe { std::slice::from_raw_parts(front.data, size) };
                    out.push((StoreId(from), data.to_vec()));
                }
                // SAFETY: released once, and not used after.
                unsafe { (self.f.release)(message) };
            }
            taken += n;
            if n < BATCH {
                break;
            }
        }
    }

    /// Takes the messages of the user whose [`SESSION_REQUEST`] holds `data`.
    pub fn accept(&self, data: &[u8]) {
        let mut identity = Identity([0; 256]);
        if data.is_empty() || data.len() > identity.0.len() {
            return;
        }
        identity.0[..data.len()].copy_from_slice(data);
        // SAFETY: a live interface and an identity, which is all the callback holds.
        unsafe { (self.f.accept)(self.this, &identity) };
    }

    /// Lets go of what Steam keeps for talking to `who`.
    pub fn close(&self, who: StoreId) {
        let identity = self.identity(who);
        // SAFETY: a live interface and an identity the library filled.
        unsafe { (self.f.close)(self.this, &identity) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_past_the_end_are_none() {
        let f = Fields(&[1, 0, 0, 0, b'h', b'i']);
        assert_eq!((f.u8(0), f.i32(0), f.u64(0)), (Some(1), Some(1), None));
        assert_eq!(f.text(4, 2).as_deref(), Some("hi"));
        assert_eq!(f.text(4, 3), None);
        assert_eq!(f.u8(usize::MAX), None);
        assert_eq!(f.u32(usize::MAX), None);
    }
}
