//! The in-process crash handler (PLAT-02): a panic, segfault, bus error, illegal instruction,
//! floating-point trap or abort writes a report in diagnostics' `CrashReport` JSON format into
//! the folder given at install, as `report.json` (or `report-2.json` and on).
//!
//! Platform sits below diagnostics, so it writes the format itself. A report from a signal has
//! the signal number, the faulting thread's name, the stack as return addresses (`0x...`) and an
//! empty log tail. The panic hook runs on an ordinary stack and may allocate; the signal path may
//! not. Everything the signal path touches is made at install: the report's fixed head, the file
//! names, a scratch buffer and the alternate signal stack. In the handler it only copies bytes,
//! writes digits by hand, and calls async-signal-safe functions (`open`, `write`, `close`,
//! `clock_gettime`, `nanosleep`, `prctl`, `signal`, `raise`), plus two calls POSIX does not
//! list as async-signal-safe: glibc's `backtrace`, warmed up at install so it has loaded what it
//! needs, and `pthread_self`, which on glibc, musl and macOS only reads the thread register and
//! takes no lock. Then it puts the default action back and raises the signal again, so the
//! process still dies of it (and dumps core where that is on).
//!
//! One thread writes the report: the first into the handler. A thread that crashes while it is
//! writing waits in the handler, up to [`CONCURRENT_CRASH_WAIT_MS`], for the first thread's
//! raise to end the process, so the report is whole and the process dies of the signal the
//! report names. If the first thread is stuck past that bound the waiting thread raises its own
//! signal, so a crashed process always ends. A second fault on the writing thread itself (a
//! different signal inside the handler) raises at once and never waits.
//!
//! A report also names every loaded image that has a GNU build-id as a module: the executable
//! first (TELE-06), then each shared library, a game's plugins and the system's own (PLAT-17).
//! Each has its file name without a folder, its build-id, its load bias and the range of its
//! executable segments, so a reader can turn an address into an offset that image's symbol
//! table knows. The list is gathered at install and built into the report's head, never in the
//! signal handler (`dl_iterate_phdr` takes the loader's lock). [`refresh_crash_modules`] gathers
//! it again and swaps in a new head; [`crate::DynLib`] calls it after it loads or unloads a
//! library. A library some other code loads (a C library's own `dlopen`, a driver) is listed
//! only after the next refresh: until then a frame inside it stays an absolute address. The
//! handler reads the head through one atomic load, and a replaced head is never freed, since a
//! handler on another thread may still be copying it; a refresh that finds the same list keeps
//! the head it has. Linux only: elsewhere `modules` is empty (macOS is PLAT-16, Windows
//! PLAT-15).
//!
//! A stack overflow is a `SIGSEGV` the handler can only run for on an alternate signal stack
//! (PLAT-20). [`guard_current_thread`] gives the calling thread one of
//! [`CRASH_SIGNAL_STACK_BYTES`] below a guard page, unless it already has one that big, and frees
//! it when the thread ends; [`spawn_guarded`] starts a thread that calls it first. Install calls
//! it for the installing thread, and every thread the engine starts goes through one of the two.
//! A thread made by foreign code (a C library, a driver) has whatever its creator gave it: with
//! no alternate stack, any other fault there is still reported, but an overflow cannot be
//! delivered and the kernel ends the process with `SIGSEGV` and no report. A game or library
//! that owns such a thread calls [`guard_current_thread`] on it. Rust's own threads have std's
//! alternate stack (`SIGSTKSZ`, 8 KiB on x86-64 Linux), too small for glibc's unwinder to be
//! sure of, so they are guarded as well.
//!
//! On Windows (PLAT-21) a vectored exception handler and the C runtime's `SIGABRT` handler take
//! the signal path's place, with the same buffers made at install and the same two-threads
//! rule; [`guard_current_thread`] there reserves stack for the handler past the guard page
//! (`SetThreadStackGuarantee`) and records the thread's name. See the `windows` module for
//! what it cannot see. The out-of-process handler is still to do.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::PlatformError;

/// Return addresses kept per report.
#[cfg(any(unix, windows))]
const MAX_FRAMES: usize = 64;
/// The most a signal report holds; the rest of a long thread name or stack is cut.
#[cfg(any(unix, windows))]
const SCRATCH_BYTES: usize = 8 * 1024;
/// Report file names tried in turn, as diagnostics names them.
const REPORT_NAMES: usize = 8;
/// Hang reports have names of their own (`hang.json`, `hang-2.json`, …) and at most this many,
/// so repeated stalls (a debugger break) never take a crash report's slot (PLAT-22). A stall
/// past the cap is counted by the watchdog and not written.
pub const HANG_REPORT_NAMES: usize = 4;
/// How long a second crashing thread waits for the first to finish its report and end the
/// process, before it ends the process itself. A report takes milliseconds; a slow disk can
/// take seconds. Not a setting: it is a safety bound, and the handler reads no settings.
#[cfg(any(unix, windows))]
pub const CONCURRENT_CRASH_WAIT_MS: u64 = 5_000;

/// The alternate signal stack [`guard_current_thread`] gives a thread: the handler's frames and
/// glibc's unwinder, with room to spare. Its pages are committed only as the handler touches
/// them, so an idle thread pays address space, not memory.
pub const CRASH_SIGNAL_STACK_BYTES: usize = 64 * 1024;

/// Gives the calling thread an alternate signal stack of [`CRASH_SIGNAL_STACK_BYTES`] below a
/// guard page, so a stack overflow on it writes a crash report, unless it already has one at
/// least that big. The stack is freed when the thread ends. Calling it again is cheap and keeps
/// the stack. It works whether or not a [`CrashHook`] is installed, so a thread can be guarded
/// before the hook is. On Windows it reserves [`CRASH_SIGNAL_STACK_BYTES`] past the thread's
/// guard page for the exception handler (`SetThreadStackGuarantee`) and records the thread's
/// name for a report (PLAT-21). Elsewhere it does nothing, and so it does under Miri, which
/// delivers no signals and cannot map a signal stack: the kernel's job workers start through
/// [`spawn_guarded`], and its scoped-job tests run under Miri (KERN-42).
///
/// Call it at the top of a thread the engine did not start, such as a C library's worker or an
/// audio driver's callback thread; [`spawn_guarded`] calls it for threads the caller starts.
pub fn guard_current_thread() -> Result<(), PlatformError> {
    #[cfg(all(unix, not(miri)))]
    {
        unix::guard_current_thread()
    }
    #[cfg(all(windows, not(miri)))]
    {
        windows::guard_current_thread()
    }
    #[cfg(any(miri, not(any(unix, windows))))]
    {
        Ok(())
    }
}

/// `builder.spawn(f)`, with [`guard_current_thread`] called first on the new thread. If the
/// stack cannot be mapped the thread still runs, without it (an overflow then ends the process
/// unreported, as before).
pub fn spawn_guarded<F, T>(
    builder: std::thread::Builder,
    f: F,
) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    builder.spawn(move || {
        let _ = guard_current_thread();
        f()
    })
}

/// The installed crash handler. Installed once per process; dropping it leaves it installed.
pub struct CrashHook {
    dir: PathBuf,
}

impl CrashHook {
    /// Installs the panic hook and, on Unix, the signal handlers; on Windows, a vectored
    /// exception handler and a C runtime `SIGABRT` handler (PLAT-21). Reports go into `dir`, made
    /// if missing, and carry `build_id`: the release id read from the installed manifest at
    /// start (32 hex digits, PKG-14), or `dev`. A second call returns an error and changes
    /// nothing.
    pub fn install(dir: PathBuf, build_id: &str) -> Result<Self, PlatformError> {
        std::fs::create_dir_all(&dir).map_err(|err| PlatformError::io(&dir, err))?;
        let session = session_id();
        let state = State::new(&dir, build_id, &session);
        if STATE.set(state).is_err() {
            return Err(PlatformError::Unsupported(
                "the crash handler is already installed",
            ));
        }
        install_panic_hook();
        #[cfg(unix)]
        unix::install();
        #[cfg(windows)]
        windows::install();
        Ok(Self { dir })
    }

    /// Where reports go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

static STATE: OnceLock<State> = OnceLock::new();

/// Everything a report needs that is known at install.
struct State {
    /// `{"build_id":"…","session":"…","modules":[`, the part of the head a refresh keeps.
    prefix: Vec<u8>,
    /// `prefix`, the modules, then `],"kind":`. Points at a leaked `Vec` that is never freed: a
    /// refresh swaps in another and leaks the old one, so a reader on any thread, the signal
    /// handler included, can hold it for as long as it likes.
    head: AtomicPtr<Vec<u8>>,
    /// `<dir>/report.json`, `<dir>/report-2.json`, …
    files: Vec<PathBuf>,
    /// `<dir>/hang.json`, `<dir>/hang-2.json`, … up to [`HANG_REPORT_NAMES`].
    hang_files: Vec<PathBuf>,
    /// The same paths as bytes ending in a NUL, for `open` in the signal handler.
    #[cfg_attr(not(unix), allow(dead_code))]
    paths: Vec<Vec<u8>>,
    /// The same paths as UTF-16 ending in a NUL, for `CreateFileW` in the exception handler.
    #[cfg(windows)]
    wide_paths: Vec<Vec<u16>>,
    #[cfg(any(unix, windows))]
    scratch: Scratch,
}

impl State {
    fn new(dir: &Path, build_id: &str, session: &str) -> Self {
        let mut prefix = Vec::new();
        prefix.extend_from_slice(b"{\"build_id\":");
        json_str(&mut prefix, build_id.as_bytes());
        prefix.extend_from_slice(b",\"session\":");
        json_str(&mut prefix, session.as_bytes());
        prefix.extend_from_slice(b",\"modules\":[");
        let head = Box::leak(Box::new(head_with_modules(&prefix)));
        let names = |stem: &str, count: usize| -> Vec<PathBuf> {
            (1..=count)
                .map(|n| {
                    dir.join(if n == 1 {
                        format!("{stem}.json")
                    } else {
                        format!("{stem}-{n}.json")
                    })
                })
                .collect()
        };
        let files = names("report", REPORT_NAMES);
        let hang_files = names("hang", HANG_REPORT_NAMES);
        let paths = files
            .iter()
            .map(|file| {
                let mut path = file.clone().into_os_string().into_encoded_bytes();
                path.push(0);
                path
            })
            .collect();
        #[cfg(windows)]
        let wide_paths = files
            .iter()
            .map(|file| {
                use std::os::windows::ffi::OsStrExt;
                file.as_os_str().encode_wide().chain([0]).collect()
            })
            .collect();
        Self {
            prefix,
            head: AtomicPtr::new(head),
            files,
            hang_files,
            paths,
            #[cfg(windows)]
            wide_paths,
            #[cfg(any(unix, windows))]
            scratch: Scratch::new(),
        }
    }
}

impl State {
    /// The report's head as it stands: the prefix, the modules and `"kind":`.
    fn head(&self) -> &'static [u8] {
        // SAFETY: the pointer is always one from `Box::leak` (in `new` or `refresh`), and no
        // head is ever freed, so it is valid for the rest of the process.
        unsafe { &*self.head.load(Ordering::Acquire) }
    }
}

/// `prefix`, every loaded module, then `],"kind":`.
fn head_with_modules(prefix: &[u8]) -> Vec<u8> {
    let mut head = prefix.to_vec();
    for (i, module) in modules::loaded().iter().enumerate() {
        if i > 0 {
            head.push(b',');
        }
        module.write_json(&mut head);
    }
    head.extend_from_slice(b"],\"kind\":");
    head
}

/// Reads the loaded images again and makes the installed crash hook's reports list them
/// (PLAT-17). [`crate::DynLib`] calls it after it loads a library and after it unloads one; a
/// loader the engine does not own (a C library's `dlopen`) calls it afterwards, or that
/// library's frames stay absolute addresses until the next refresh. Runs on the caller's
/// thread, never in a signal handler. Does nothing when no hook is installed; off Linux the
/// list is empty and stays so.
pub fn refresh_crash_modules() {
    /// Only refreshes take it, so two cannot leak a head between them; the handler never does.
    static REFRESH: Mutex<()> = Mutex::new(());
    let Some(state) = STATE.get() else {
        return;
    };
    let _one = REFRESH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let head = head_with_modules(&state.prefix);
    if head.as_slice() == state.head() {
        return;
    }
    // The old head is leaked, not freed: a handler on another thread may be writing it out.
    state
        .head
        .store(Box::leak(Box::new(head)), Ordering::Release);
}

/// A number unlikely to repeat across runs: the start time mixed with the process id.
fn session_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos ^ (u64::from(std::process::id()) << 32);
    // splitmix64's finaliser.
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    (x ^ (x >> 31)).to_string()
}

// ---------- modules ----------

/// The GNU build-id in a run of ELF notes (a `PT_NOTE` segment or a `.note.gnu.build-id`
/// section): the descriptor of the first note of type `NT_GNU_BUILD_ID` named `GNU`. The crash
/// hook reads the loaded image with it and the packer reads the file with it, so both see the
/// same id. Returns `None` for bytes that hold no such note, however they are malformed.
pub fn gnu_build_id(notes: &[u8]) -> Option<&[u8]> {
    const NT_GNU_BUILD_ID: u32 = 3;
    let word = |at: usize| -> Option<u32> {
        let bytes = notes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    // Each field is padded to four bytes.
    let pad = |n: usize| n.checked_add(3).map(|n| n & !3);
    let mut at = 0usize;
    loop {
        let name_len = word(at)? as usize;
        let desc_len = word(at.checked_add(4)?)? as usize;
        let kind = word(at.checked_add(8)?)?;
        let name_at = at.checked_add(12)?;
        let desc_at = name_at.checked_add(pad(name_len)?)?;
        let next = desc_at.checked_add(pad(desc_len)?)?;
        let name = notes.get(name_at..name_at.checked_add(name_len)?)?;
        let desc = notes.get(desc_at..desc_at.checked_add(desc_len)?)?;
        if kind == NT_GNU_BUILD_ID && name == b"GNU\0" && !desc.is_empty() {
            return Some(desc);
        }
        at = next;
    }
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
pub(crate) use modules::image_containing;

mod modules {
    /// A loaded image as a crash report names it.
    #[derive(Debug, Default)]
    pub(super) struct Module {
        /// The file name only: the folder can hold the player's user name.
        pub name: String,
        /// The GNU build-id, as bytes.
        pub id: Vec<u8>,
        /// The load bias (`dlpi_addr`): a symbol's value plus this is its address.
        pub base: u64,
        /// The lowest address of an executable segment, before the bias.
        pub start: u64,
        /// From `start` to the end of the highest executable segment.
        pub size: u64,
        /// Every loadable segment, before the bias: its start and end (SCRIPT-31).
        #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
        pub loads: Vec<(u64, u64)>,
    }

    impl Module {
        pub(super) fn write_json(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(b"{\"name\":");
            super::json_str(out, self.name.as_bytes());
            out.extend_from_slice(b",\"id\":\"");
            for byte in &self.id {
                out.extend_from_slice(format!("{byte:02x}").as_bytes());
            }
            out.extend_from_slice(
                format!(
                    "\",\"base\":{},\"start\":{},\"size\":{}}}",
                    self.base, self.start, self.size
                )
                .as_bytes(),
            );
        }
    }

    /// The part of a loader's path after its last `/`: the file name, never the folder.
    #[cfg(target_os = "linux")]
    pub(super) fn file_name(path: &[u8]) -> &[u8] {
        path.rsplit(|&b| b == b'/').next().unwrap_or(path)
    }

    /// Every loaded image with a build-id and code, in the loader's order, so the executable
    /// is first. Empty where this is not read (anything but Linux).
    pub(super) fn loaded() -> Vec<Module> {
        #[cfg(target_os = "linux")]
        {
            let mut found = walk();
            let exe = std::env::current_exe()
                .ok()
                .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
            let mut first = true;
            found.retain_mut(|module| {
                let is_first = std::mem::take(&mut first);
                if is_first && module.name.is_empty() {
                    match &exe {
                        Some(name) => module.name.clone_from(name),
                        None => return false,
                    }
                }
                !module.name.is_empty() && !module.id.is_empty() && module.size > 0
            });
            found
        }
        #[cfg(not(target_os = "linux"))]
        {
            Vec::new()
        }
    }

    /// Every image the loader reports, in its order, unfiltered.
    #[cfg(target_os = "linux")]
    fn walk() -> Vec<Module> {
        let mut found: Vec<Module> = Vec::new();
        // SAFETY: the callback only reads the `dl_phdr_info` it is handed and the program
        // headers, name and note segments of a loaded image, which stay mapped while the
        // loader's lock is held for the walk, and `found` outlives the call.
        unsafe {
            libc::dl_iterate_phdr(Some(linux::visit), (&raw mut found).cast());
        }
        found
    }

    /// The address span of the loaded image one of whose loadable segments holds `addr`: from
    /// its lowest loadable segment to the end of its highest (SCRIPT-31). The loader reserves
    /// the gaps between one image's segments, so no other image lies inside the span. `None`
    /// where this is not read (anything but Linux) or when no image holds `addr`.
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    pub(crate) fn image_containing(addr: usize) -> Option<std::ops::Range<usize>> {
        #[cfg(all(target_os = "linux", not(miri)))]
        {
            let addr = addr as u64;
            walk().into_iter().find_map(|module| {
                let base = module.base;
                let holds = module.loads.iter().any(|&(start, end)| {
                    (base.wrapping_add(start)..base.wrapping_add(end)).contains(&addr)
                });
                if !holds {
                    return None;
                }
                let start = module.loads.iter().map(|load| load.0).min()?;
                let end = module.loads.iter().map(|load| load.1).max()?;
                Some(
                    usize::try_from(base.wrapping_add(start)).ok()?
                        ..usize::try_from(base.wrapping_add(end)).ok()?,
                )
            })
        }
        #[cfg(not(all(target_os = "linux", not(miri))))]
        {
            let _ = addr;
            None
        }
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::Module;

        /// Reads one image `dl_iterate_phdr` reports into the `Vec<Module>` behind `data`, and
        /// goes on to the next.
        // The casts widen on 32-bit targets, where these fields are `u32`.
        #[allow(clippy::unnecessary_cast)]
        pub(super) unsafe extern "C" fn visit(
            info: *mut libc::dl_phdr_info,
            _size: libc::size_t,
            data: *mut libc::c_void,
        ) -> libc::c_int {
            // SAFETY: `data` is the `Vec<Module>` the caller passed, and `info` is valid for
            // the call; `dlpi_phdr` points at `dlpi_phnum` program headers of a loaded image.
            let (found, info) = unsafe { (&mut *data.cast::<Vec<Module>>(), &*info) };
            let mut module = Module::default();
            if !info.dlpi_name.is_null() {
                // SAFETY: a non-null `dlpi_name` is the loader's NUL-terminated name of the
                // image, valid during the call.
                let path = unsafe { std::ffi::CStr::from_ptr(info.dlpi_name) }.to_bytes();
                module.name = String::from_utf8_lossy(super::file_name(path)).into_owned();
            }
            if info.dlpi_phdr.is_null() {
                found.push(module);
                return 0;
            }
            // SAFETY: as above.
            let headers =
                unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
            let bias = info.dlpi_addr as u64;
            module.base = bias;
            let mut start = u64::MAX;
            let mut end = 0u64;
            for header in headers {
                let vaddr = header.p_vaddr as u64;
                let memsz = header.p_memsz as u64;
                if header.p_type == libc::PT_LOAD {
                    module.loads.push((vaddr, vaddr.saturating_add(memsz)));
                }
                if header.p_type == libc::PT_LOAD && header.p_flags & libc::PF_X != 0 {
                    start = start.min(vaddr);
                    end = end.max(vaddr.saturating_add(memsz));
                }
                if header.p_type == libc::PT_NOTE && module.id.is_empty() {
                    // SAFETY: a `PT_NOTE` segment of a loaded image is mapped at its address
                    // plus the bias for `p_memsz` bytes while the image is loaded, which it is
                    // for the walk.
                    let notes = unsafe {
                        std::slice::from_raw_parts(
                            bias.wrapping_add(vaddr) as *const u8,
                            memsz as usize,
                        )
                    };
                    if let Some(id) = super::super::gnu_build_id(notes) {
                        module.id = id.to_vec();
                    }
                }
            }
            if start < end {
                module.start = start;
                module.size = end - start;
            }
            found.push(module);
            0
        }
    }
}

// ---------- writing without allocating ----------

/// Bytes appended to a fixed buffer; what does not fit is dropped.
struct Fixed<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Fixed<'_> {
    fn push(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
    }

    fn decimal(&mut self, value: i64) {
        if value < 0 {
            self.push(b"-");
        }
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        let mut v = value.unsigned_abs();
        loop {
            at -= 1;
            digits[at] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.push(&digits[at..]);
    }

    fn hex(&mut self, value: usize) {
        let mut digits = [0u8; 18];
        digits[0] = b'0';
        digits[1] = b'x';
        let width = (usize::BITS as usize / 4).max(1);
        let mut at = 2;
        let mut started = false;
        for shift in (0..width).rev() {
            let nibble = (value >> (shift * 4)) & 0xf;
            if nibble != 0 || started || shift == 0 {
                started = true;
                digits[at] = b"0123456789abcdef"[nibble];
                at += 1;
            }
        }
        self.push(&digits[..at]);
    }

    /// `text` as a JSON string, with quotes, backslashes and control bytes escaped.
    fn json_str(&mut self, text: &[u8]) {
        self.push(b"\"");
        for &byte in text {
            match byte {
                b'"' => self.push(b"\\\""),
                b'\\' => self.push(b"\\\\"),
                0..=0x1f => {
                    let hex = b"0123456789abcdef";
                    self.push(&[
                        b'\\',
                        b'u',
                        b'0',
                        b'0',
                        hex[usize::from(byte >> 4)],
                        hex[usize::from(byte & 0xf)],
                    ]);
                }
                _ => self.push(&[byte]),
            }
        }
        self.push(b"\"");
    }
}

/// [`Fixed::json_str`] into a growing buffer, for install and the panic hook.
fn json_str(out: &mut Vec<u8>, text: &[u8]) {
    let mut buf = vec![0u8; text.len() * 6 + 2];
    let mut fixed = Fixed {
        buf: &mut buf,
        len: 0,
    };
    fixed.json_str(text);
    let len = fixed.len;
    out.extend_from_slice(&buf[..len]);
}

/// The report after the head: kind, message, thread, frames, an empty tail and the time.
fn write_body(
    out: &mut Fixed<'_>,
    kind: &[u8],
    message: &[u8],
    thread: &[u8],
    frames: &[usize],
    time_unix_ms: i64,
) {
    out.push(kind);
    out.push(b",\"message\":");
    out.json_str(message);
    out.push(b",\"thread\":");
    out.json_str(thread);
    out.push(b",\"frames\":[");
    for (i, frame) in frames.iter().enumerate() {
        if i > 0 {
            out.push(b",");
        }
        out.push(b"\"");
        out.hex(*frame);
        out.push(b"\"");
    }
    out.push(b"],\"tail\":[],\"time_unix_ms\":");
    out.decimal(time_unix_ms);
    out.push(b"}\n");
}

// ---------- panics ----------

thread_local! {
    /// How many [`catch_expected`] calls this thread is inside.
    static EXPECTING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The report of a panic inside [`catch_expected`], held until the caller says whether it
    /// recovered.
    static HELD: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
}

/// Whether the panic hook holds a panic's report for [`catch_expected`] instead of writing it:
/// only inside a `catch_expected` call, and never in a build with `panic = "abort"`, where the
/// process aborts as soon as the hook returns and a held report would be lost (review A-S3). A
/// game's release profile may set abort even though the engine's do not.
fn holds_report(expecting: u32, aborts: bool) -> bool {
    expecting > 0 && !aborts
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(state) = STATE.get() {
            let report = panic_report(state, info);
            if holds_report(EXPECTING.with(|n| n.get()), cfg!(panic = "abort")) {
                // A panic caught inside the call, before this one, was not the expected one.
                if let Some(earlier) = HELD.with(|held| held.borrow_mut().replace(report)) {
                    write_new(&state.files, &earlier);
                }
            } else {
                write_new(&state.files, &report);
            }
        }
        previous(info);
    }));
}

/// A panic [`catch_expected`] caught. Its crash report is held, not written: call
/// [`Self::recovered`] when the caller handled it, so no `Panic` report is written, or
/// [`Self::resume`] to write the report and go on unwinding. Dropped without either, it
/// writes the report.
pub struct ExpectedPanic {
    payload: Option<Box<dyn std::any::Any + Send>>,
    report: Option<Vec<u8>>,
}

impl ExpectedPanic {
    /// What the panic carried.
    pub fn payload(&self) -> Option<&(dyn std::any::Any + Send)> {
        self.payload.as_deref()
    }

    /// The caller recovered: the held report is dropped, unwritten.
    pub fn recovered(mut self) {
        self.report = None;
    }

    /// Not recovered after all: writes the held report, then unwinds with the panic's payload.
    pub fn resume(mut self) -> ! {
        self.write();
        let payload = self
            .payload
            .take()
            .unwrap_or_else(|| Box::new("expected panic"));
        std::panic::resume_unwind(payload)
    }

    fn write(&mut self) {
        if let (Some(report), Some(state)) = (self.report.take(), STATE.get()) {
            write_new(&state.files, &report);
        }
    }
}

impl Drop for ExpectedPanic {
    fn drop(&mut self) {
        self.write();
    }
}

impl std::fmt::Debug for ExpectedPanic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExpectedPanic")
            .field("report_held", &self.report.is_some())
            .finish_non_exhaustive()
    }
}

/// `catch_unwind` for a panic the caller may recover from, such as a GPU driver's when the
/// device is lost (RHI-30). The installed [`CrashHook`] holds the panic's report instead of
/// writing it, and the [`ExpectedPanic`] decides: [`ExpectedPanic::recovered`] drops it,
/// anything else writes it. The previous panic hook (the message on stderr) still runs. In a
/// build with `panic = "abort"` nothing can be recovered, so the hook writes the report at once.
pub fn catch_expected<T>(call: impl FnOnce() -> T) -> Result<T, ExpectedPanic> {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            EXPECTING.with(|n| n.set(n.get().saturating_sub(1)));
        }
    }
    EXPECTING.with(|n| n.set(n.get() + 1));
    let caught = {
        let _leave = Leave;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
    };
    let held = HELD.with(|held| held.borrow_mut().take());
    match caught {
        Ok(value) => {
            // A panic the call caught itself is reported as any caught panic is.
            if let (Some(report), Some(state)) = (held, STATE.get()) {
                write_new(&state.files, &report);
            }
            Ok(value)
        }
        Err(payload) => Err(ExpectedPanic {
            payload: Some(payload),
            report: held,
        }),
    }
}

fn panic_report(state: &State, info: &std::panic::PanicHookInfo<'_>) -> Vec<u8> {
    let payload = info.payload();
    let text = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a non-text panic".into());
    let message = match info.location() {
        Some(at) => format!("{text} at {}:{}:{}", at.file(), at.line(), at.column()),
        None => text,
    };
    // The player's home folder, which names their account, as `~` (PLAT-30).
    let message = home_to_tilde(&message, &home_dirs());
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string();
    let frames = stack();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let head = state.head();
    let mut buf = vec![0u8; head.len() + message.len() * 6 + thread.len() * 6 + 4096];
    let mut out = Fixed {
        buf: &mut buf,
        len: 0,
    };
    out.push(head);
    write_body(
        &mut out,
        b"\"Panic\"",
        message.as_bytes(),
        thread.as_bytes(),
        &frames,
        time,
    );
    let len = out.len;
    buf.truncate(len);
    buf
}

/// Writes a hang report (`"kind":"Hang"`) into the installed hook's folder, with one frame
/// line per thread naming its last zone. Returns the path, or `None` when no hook is installed
/// or the write failed. Runs on the watchdog's thread, so it may allocate.
pub(crate) fn write_hang_report(message: &str, frames: &[String]) -> Option<PathBuf> {
    let state = STATE.get()?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let home = home_dirs();
    let mut json = state.head().to_vec();
    json.extend_from_slice(b"\"Hang\",\"message\":");
    json_str(&mut json, home_to_tilde(message, &home).as_bytes());
    json.extend_from_slice(b",\"thread\":\"euc-watchdog\",\"frames\":[");
    for (i, frame) in frames.iter().enumerate() {
        if i > 0 {
            json.push(b',');
        }
        json_str(&mut json, home_to_tilde(frame, &home).as_bytes());
    }
    json.extend_from_slice(b"],\"tail\":[],\"time_unix_ms\":");
    json.extend_from_slice(time.to_string().as_bytes());
    json.extend_from_slice(b"}\n");
    write_new(&state.hang_files, &json)
}

/// The player's home folder in every form this process's environment names it (PLAT-35): what
/// platform's crash reports and diagnostics' redaction write as `~`. Read when a report is
/// written, never in a signal handler. See [`home_dirs_from`] for the rule.
pub fn home_dirs() -> Vec<String> {
    let home = std::env::var("HOME").ok();
    let profile = std::env::var("USERPROFILE").ok();
    home_dirs_from(cfg!(windows), home.as_deref(), profile.as_deref())
}

/// The home-folder rule, with the environment given (PLAT-35). Elsewhere: `HOME`. On Windows:
/// `USERPROFILE`, then `HOME`, and each one's other spelling, so an MSYS or Git Bash `HOME` of
/// `/c/Users/jo` also finds `C:\Users\jo` and a `USERPROFILE` of `C:\Users\jo` also finds
/// `/c/Users/jo`. Trailing separators are dropped, a root or empty value is left out, and a
/// form already listed (ASCII case aside on Windows) is not listed twice.
pub fn home_dirs_from(windows: bool, home: Option<&str>, userprofile: Option<&str>) -> Vec<String> {
    let named: Vec<&str> = if windows {
        [userprofile, home].into_iter().flatten().collect()
    } else {
        home.into_iter().collect()
    };
    let mut out: Vec<String> = Vec::new();
    let mut add = |form: String| {
        let listed = out.iter().any(|have| {
            if windows {
                have.eq_ignore_ascii_case(&form)
            } else {
                *have == form
            }
        });
        if !listed {
            out.push(form);
        }
    };
    for value in named {
        let value = value.trim_end_matches(['/', '\\']);
        // `C:` alone is a drive's root, as `/` is.
        if value.is_empty() || (windows && value.len() == 2 && value.ends_with(':')) {
            continue;
        }
        add(value.to_string());
        if windows && let Some(other) = other_windows_form(value) {
            add(other);
        }
    }
    out
}

/// A Windows home folder's other spelling: `/c/Users/jo` (MSYS) for `C:\Users\jo` and the
/// reverse. `None` for a value that is in neither form.
fn other_windows_form(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    if bytes.len() > 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b'/' {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        return Some(format!("{drive}:\\{}", value[3..].replace('/', "\\")));
    }
    if bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return Some(format!("/{drive}/{}", value[3..].replace('\\', "/")));
    }
    None
}

/// `text` with every one of `homes` in it written `~` (PLAT-30): `<home>/x` becomes `~/x`, and
/// `<home>` standing alone becomes `~`. A longer name that starts the same
/// (`/home/jo` in `/home/joan/x`) is left alone. Where two homes start at the same place the
/// longer is taken. On Windows the match ignores ASCII case.
pub fn home_to_tilde<'a>(text: &'a str, homes: &[String]) -> std::borrow::Cow<'a, str> {
    let mut homes: Vec<&str> = homes
        .iter()
        .map(String::as_str)
        .filter(|h| !h.is_empty())
        .collect();
    if homes.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    homes.sort_by_key(|h| std::cmp::Reverse(h.len()));
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let at = |i: usize| {
        homes.iter().find_map(|home| {
            let ends = i + home.len();
            (ends <= text.len()
                && text.is_char_boundary(i)
                && text.is_char_boundary(ends)
                && same(&text[i..ends], home)
                && text[ends..]
                    .chars()
                    .next()
                    .is_none_or(|c| matches!(c, '/' | '\\' | '"' | '\'' | ' ' | ':' | ')' | ']')))
            .then_some(ends)
        })
    };
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    let mut changed = false;
    while i < text.len() {
        if let Some(ends) = at(i) {
            out.push_str(&text[last..i]);
            out.push('~');
            last = ends;
            i = ends;
            changed = true;
        } else {
            i += 1;
        }
    }
    if !changed {
        return std::borrow::Cow::Borrowed(text);
    }
    out.push_str(&text[last..]);
    std::borrow::Cow::Owned(out)
}

/// Writes `bytes` to the first of `files` not taken yet.
fn write_new(files: &[PathBuf], bytes: &[u8]) -> Option<PathBuf> {
    for path in files {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(bytes).ok()?;
                return Some(path.clone());
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Return addresses of the current stack, innermost first.
fn stack() -> Vec<usize> {
    #[cfg(any(unix, windows))]
    {
        let mut frames = [0usize; MAX_FRAMES];
        #[cfg(unix)]
        let n = unix::backtrace(&mut frames);
        #[cfg(windows)]
        let n = windows::backtrace(&mut frames);
        frames[..n].to_vec()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

// ---------- the report's owner and buffers, shared by the signal and exception paths ----------

/// How a thread came into the handler.
#[cfg(any(unix, windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// First in: this thread writes the report.
    Won,
    /// The writing thread faulted again inside the handler.
    Nested,
    /// Another thread is writing the report.
    Lost,
}

/// Claims `owner` for thread `me` (never 0), or says who holds it.
#[cfg(any(unix, windows))]
pub(crate) fn enter(owner: &std::sync::atomic::AtomicUsize, me: usize) -> Entry {
    match owner.compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Entry::Won,
        Err(holder) if holder == me => Entry::Nested,
        Err(_) => Entry::Lost,
    }
}

/// The handler's buffers, made at install.
#[cfg(any(unix, windows))]
struct Scratch {
    report: std::cell::UnsafeCell<Box<[u8]>>,
    frames: std::cell::UnsafeCell<[usize; MAX_FRAMES]>,
}

// SAFETY: only the thread that owns the handler's `OWNER` touches `report` and `frames`.
#[cfg(any(unix, windows))]
unsafe impl Sync for Scratch {}

#[cfg(any(unix, windows))]
impl Scratch {
    fn new() -> Self {
        Self {
            report: std::cell::UnsafeCell::new(vec![0u8; SCRATCH_BYTES].into_boxed_slice()),
            frames: std::cell::UnsafeCell::new([0; MAX_FRAMES]),
        }
    }
}

// ---------- signals ----------

#[cfg(unix)]
mod unix {
    use std::sync::atomic::AtomicUsize;

    use super::{
        enter, write_body, Entry, Fixed, CONCURRENT_CRASH_WAIT_MS, CRASH_SIGNAL_STACK_BYTES,
        MAX_FRAMES, STATE,
    };
    use crate::PlatformError;

    /// The signals a crash raises.
    const SIGNALS: [libc::c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    /// The thread writing the report: [`current_thread`] of the first thread into the handler,
    /// or 0 while no thread has crashed. Any other crashing thread waits for that thread to end
    /// the process ([`wait_for_the_owner`]) instead of writing over the same buffer; the owner
    /// itself, faulting again inside the handler, raises at once.
    static OWNER: AtomicUsize = AtomicUsize::new(0);

    // `pthread_t` is an integer on Linux (glibc and musl) and a pointer on macOS; either fits.
    const _: () = assert!(std::mem::size_of::<libc::pthread_t>() <= std::mem::size_of::<usize>());

    /// This thread's id, never 0. POSIX promises neither that `pthread_t` is a number nor that
    /// it is non-zero; this rests on Linux (glibc and musl) and macOS, where it is the address
    /// of the thread's control block, so 0 is free to mean "none". There `pthread_self` only
    /// reads the thread register (`fs`, `tpidr_el0`, the TSD base): no lock, no allocation. Ids
    /// are only compared with the caller's own while the process dies, so reuse cannot matter.
    fn current_thread() -> usize {
        // SAFETY: `pthread_self` has no preconditions and always succeeds.
        unsafe { libc::pthread_self() as usize }
    }

    /// `CLOCK_MONOTONIC` in milliseconds.
    fn monotonic_ms() -> u64 {
        // SAFETY: `clock_gettime` fills the zeroed struct it is given, and is async-signal-safe.
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
            timespec_ms(ts.tv_sec as u64, ts.tv_nsec as u64)
        }
    }

    /// Whole milliseconds in `seconds` and `nanoseconds`.
    pub(super) fn timespec_ms(seconds: u64, nanoseconds: u64) -> u64 {
        seconds
            .saturating_mul(1000)
            .saturating_add(nanoseconds / 1_000_000)
    }

    /// Sleeps until `wait_ms` have passed. The owner's raise normally ends the process under
    /// this. The deadline is read once and checked every turn; a sleep cut short by another
    /// signal (`EINTR`) just checks it again, and sleeps are never counted.
    fn wait_for_the_owner(wait_ms: u64) {
        let deadline = monotonic_ms().saturating_add(wait_ms);
        #[cfg(feature = "test-crash-gate")]
        let mut told = false;
        while monotonic_ms() < deadline {
            let turn = libc::timespec {
                tv_sec: 0,
                tv_nsec: 1_000_000,
            };
            // SAFETY: `nanosleep` reads the struct it is given and is async-signal-safe; its
            // result is ignored on purpose.
            unsafe { libc::nanosleep(&turn, std::ptr::null_mut()) };
            // Tell the test, once, that this thread is waiting and has not raised.
            #[cfg(feature = "test-crash-gate")]
            if !told {
                told = true;
                gate::entered(b'S');
            }
        }
    }

    /// The seam `tests/crash.rs` drives the handler through. It exists only under the
    /// `test-crash-gate` feature, which only dev-dependencies turn on (`xtask check-test-hooks`
    /// refuses it in a normal build): a shipped handler has none of it.
    #[cfg(feature = "test-crash-gate")]
    pub mod gate {
        use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

        static ENTERED_FD: AtomicI32 = AtomicI32::new(-1);
        static HOLD_FD: AtomicI32 = AtomicI32::new(-1);
        static NESTED_SIGNAL: AtomicI32 = AtomicI32::new(0);
        static WAIT_MS: AtomicU64 = AtomicU64::new(super::CONCURRENT_CRASH_WAIT_MS);

        /// What a test asks of the handler.
        #[derive(Clone, Copy, Debug)]
        pub struct CrashTestGate {
            /// Each handler entry writes one byte here once it knows how it came in: `W` for
            /// the thread that writes the report, `L` for one that waits, `N` for a nested
            /// fault. A waiting thread writes `S` after its first sleep. -1 for none.
            pub entered_fd: i32,
            /// The writing thread reads one byte from here before it builds the report. -1
            /// for none.
            pub hold_fd: i32,
            /// The writing thread faults with this signal once the report is built, before it
            /// is written: `SIGILL` is a real illegal instruction on x86-64 and aarch64, as a
            /// bug in the handler would be, and any other signal is raised. 0 for none.
            pub nested_signal: i32,
            /// How long a waiting thread waits, in place of `CONCURRENT_CRASH_WAIT_MS`.
            pub wait_ms: u64,
        }

        /// Sets the gate for this process.
        pub fn set_crash_test_gate(gate: CrashTestGate) {
            ENTERED_FD.store(gate.entered_fd, Ordering::SeqCst);
            HOLD_FD.store(gate.hold_fd, Ordering::SeqCst);
            NESTED_SIGNAL.store(gate.nested_signal, Ordering::SeqCst);
            WAIT_MS.store(gate.wait_ms, Ordering::SeqCst);
        }

        pub(super) fn entered(how: u8) {
            let fd = ENTERED_FD.load(Ordering::SeqCst);
            if fd >= 0 {
                // SAFETY: one byte from a live local; `write` is async-signal-safe.
                unsafe { libc::write(fd, (&raw const how).cast(), 1) };
            }
        }

        pub(super) fn hold() {
            let fd = HOLD_FD.load(Ordering::SeqCst);
            if fd >= 0 {
                let mut byte = 0u8;
                // SAFETY: one byte into a live local; `read` is async-signal-safe.
                unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
            }
        }

        pub(super) fn nested_fault() {
            let signal = NESTED_SIGNAL.load(Ordering::SeqCst);
            #[cfg(target_arch = "x86_64")]
            if signal == libc::SIGILL {
                // SAFETY: `ud2` traps at once with SIGILL, the synchronous fault the test wants
                // inside the handler; it never returns.
                unsafe { std::arch::asm!("ud2", options(noreturn)) };
            }
            #[cfg(target_arch = "aarch64")]
            if signal == libc::SIGILL {
                // SAFETY: `udf #0` traps at once with SIGILL, as `ud2` does on x86-64.
                unsafe { std::arch::asm!("udf #0", options(noreturn)) };
            }
            if signal != 0 {
                // SAFETY: raising a signal is how the test faults inside the handler.
                unsafe { libc::raise(signal) };
            }
        }

        pub(super) fn wait_ms() -> u64 {
            WAIT_MS.load(Ordering::SeqCst)
        }
    }

    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos"))]
    unsafe extern "C" {
        #[link_name = "backtrace"]
        fn c_backtrace(buffer: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
    }

    /// Fills `frames` with return addresses, innermost first, and returns how many.
    pub(super) fn backtrace(frames: &mut [usize; MAX_FRAMES]) -> usize {
        #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos"))]
        {
            // SAFETY: `usize` and `*mut c_void` have the same size and alignment on every
            // supported target, and `backtrace` writes at most `MAX_FRAMES` pointers.
            let n = unsafe {
                c_backtrace(
                    frames.as_mut_ptr().cast::<*mut libc::c_void>(),
                    MAX_FRAMES as libc::c_int,
                )
            };
            n.clamp(0, MAX_FRAMES as libc::c_int) as usize
        }
        #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
        {
            let _ = frames;
            0
        }
    }

    pub(super) fn install() {
        // Load the unwinder now: glibc's first `backtrace` call can allocate.
        let mut warm = [0usize; MAX_FRAMES];
        backtrace(&mut warm);
        // This thread's own stack overflowing is reported too. Without one (no memory to map),
        // every other crash still is.
        let _ = guard_current_thread();
        for signal in SIGNALS {
            // SAFETY: `sigaction` is given a zeroed struct with a valid handler of the
            // `SA_SIGINFO` shape and a mask of the crash signals; the old action is not needed.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handle
                    as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
                    as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                // Every crash signal is blocked while the handler runs, on the faulting thread
                // only. A fault inside the handler is then a fault on a blocked signal, which
                // the kernel ends the process with at once, rather than a second handler frame
                // on the signal stack: on a thread whose signal stack std made (8 KiB), two
                // kernel signal frames and the handler do not fit, and the process died of a
                // fault in the nested handler instead (PLAT-02's nested-fault case).
                libc::sigemptyset(&mut action.sa_mask);
                for blocked in SIGNALS {
                    libc::sigaddset(&mut action.sa_mask, blocked);
                }
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }

    // ---------- the alternate signal stack (PLAT-20) ----------

    /// One thread's alternate signal stack: a `PROT_NONE` guard page, then
    /// [`CRASH_SIGNAL_STACK_BYTES`] the handler runs on. The guard page makes an overflow of the
    /// signal stack itself fault instead of writing over whatever is mapped below it.
    pub(super) struct SignalStack {
        /// The start of the mapping: the guard page.
        mapping: *mut libc::c_void,
        /// The guard page and the stack.
        mapping_len: usize,
    }

    impl SignalStack {
        fn page_size() -> usize {
            // SAFETY: `sysconf` has no preconditions.
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            if page > 0 {
                page as usize
            } else {
                4096
            }
        }

        /// Maps a guard page and the stack.
        fn map() -> Result<Self, PlatformError> {
            let page = Self::page_size();
            let mapping_len = page + CRASH_SIGNAL_STACK_BYTES.next_multiple_of(page);
            // SAFETY: an anonymous private mapping at an address the kernel picks touches no
            // existing memory; the result is checked before use.
            let mapping = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    mapping_len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANON,
                    -1,
                    0,
                )
            };
            if mapping == libc::MAP_FAILED {
                return Err(os_error("mmap"));
            }
            let stack = Self {
                mapping,
                mapping_len,
            };
            // SAFETY: the first page of the mapping made above; nothing has used it.
            if unsafe { libc::mprotect(mapping, page, libc::PROT_NONE) } != 0 {
                // `stack` is dropped here, which unmaps it: it was never set.
                return Err(os_error("mprotect"));
            }
            Ok(stack)
        }

        /// Where the handler's stack starts (above the guard page) and how long it is.
        fn usable(&self) -> (*mut libc::c_void, usize) {
            let page = Self::page_size();
            // SAFETY: `page` is less than `mapping_len`, so the pointer stays in the mapping.
            (
                unsafe { self.mapping.cast::<u8>().add(page).cast() },
                self.mapping_len - page,
            )
        }

        /// The start of the mapping, for tests that check it is gone.
        #[cfg(test)]
        pub(super) fn range(&self) -> (usize, usize) {
            (self.mapping as usize, self.mapping_len)
        }
    }

    impl Drop for SignalStack {
        fn drop(&mut self) {
            let (sp, _) = self.usable();
            // SAFETY: `sigaltstack` with a null new stack only reads the current one into the
            // zeroed struct. If it is this one and the thread is not running on it, it is
            // disabled before the mapping goes; if the thread is on it, or it cannot be
            // disabled, the mapping is leaked rather than pulled from under the kernel.
            unsafe {
                let mut current: libc::stack_t = std::mem::zeroed();
                if libc::sigaltstack(std::ptr::null(), &mut current) != 0 {
                    return;
                }
                if current.ss_sp == sp && current.ss_flags & libc::SS_DISABLE == 0 {
                    if current.ss_flags & libc::SS_ONSTACK != 0 {
                        return;
                    }
                    let off = libc::stack_t {
                        ss_sp: std::ptr::null_mut(),
                        ss_flags: libc::SS_DISABLE,
                        ss_size: CRASH_SIGNAL_STACK_BYTES,
                    };
                    if libc::sigaltstack(&off, std::ptr::null_mut()) != 0 {
                        return;
                    }
                }
                libc::munmap(self.mapping, self.mapping_len);
            }
            #[cfg(test)]
            UNMAPPED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(self.mapping as usize);
        }
    }

    /// The mappings [`SignalStack`]'s `Drop` unmapped, for the unit tests.
    #[cfg(test)]
    pub(super) static UNMAPPED: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

    /// This thread's guarded stack's mapping, if it has one of ours.
    #[cfg(test)]
    pub(super) fn own_signal_stack() -> Option<(usize, usize)> {
        SIGNAL_STACK.with(|slot| slot.borrow().as_ref().map(SignalStack::range))
    }

    #[cfg(test)]
    pub(super) fn read_signal_stack() -> libc::stack_t {
        current_signal_stack().expect("sigaltstack reads")
    }

    fn os_error(call: &str) -> PlatformError {
        PlatformError::Io {
            path: "alternate signal stack".into(),
            message: format!("{call}: {}", std::io::Error::last_os_error()),
        }
    }

    thread_local! {
        /// This thread's [`SignalStack`], unmapped when the thread ends. Std disables its own
        /// alternate stack (the current one) as its thread start returns, before thread-local
        /// destructors run, so by then this one is out of use.
        static SIGNAL_STACK: std::cell::RefCell<Option<SignalStack>> =
            const { std::cell::RefCell::new(None) };
    }

    /// The calling thread's alternate signal stack, read without changing it.
    fn current_signal_stack() -> Result<libc::stack_t, PlatformError> {
        // SAFETY: a null new stack only reads the current one into the zeroed struct.
        unsafe {
            let mut current: libc::stack_t = std::mem::zeroed();
            if libc::sigaltstack(std::ptr::null(), &mut current) != 0 {
                return Err(os_error("sigaltstack"));
            }
            Ok(current)
        }
    }

    /// Whether `current` already serves: enabled and big enough. Running on it counts too:
    /// it cannot be changed then.
    pub(super) fn signal_stack_serves(current: &libc::stack_t) -> bool {
        current.ss_flags & libc::SS_ONSTACK != 0
            || (current.ss_flags & libc::SS_DISABLE == 0
                && current.ss_size >= CRASH_SIGNAL_STACK_BYTES)
    }

    pub(super) fn guard_current_thread() -> Result<(), PlatformError> {
        if signal_stack_serves(&current_signal_stack()?) {
            return Ok(());
        }
        let stack = SignalStack::map()?;
        let (sp, len) = stack.usable();
        let alt = libc::stack_t {
            ss_sp: sp,
            ss_flags: 0,
            ss_size: len,
        };
        // SAFETY: the stack is a live mapping owned by this thread's `SIGNAL_STACK` from here
        // on, unmapped only once it is no longer the thread's alternate stack (`Drop`).
        if unsafe { libc::sigaltstack(&alt, std::ptr::null_mut()) } != 0 {
            return Err(os_error("sigaltstack"));
        }
        // An earlier stack of ours that something since replaced is unmapped by the replace:
        // it is no longer in use. If the thread-local is already gone (a destructor guarding
        // late), the closure is dropped with the stack, whose `Drop` disables and unmaps it.
        SIGNAL_STACK
            .try_with(|slot| drop(slot.replace(Some(stack))))
            .map_err(|_| PlatformError::Unsupported("the thread is ending"))
    }

    fn signal_name(signal: libc::c_int) -> &'static [u8] {
        match signal {
            libc::SIGSEGV => b"SIGSEGV: invalid memory access",
            libc::SIGBUS => b"SIGBUS: bus error",
            libc::SIGILL => b"SIGILL: illegal instruction",
            libc::SIGFPE => b"SIGFPE: arithmetic trap",
            libc::SIGABRT => b"SIGABRT: abort",
            _ => b"signal",
        }
    }

    /// Writes the faulting thread's name into `out` and returns its length.
    fn thread_name(out: &mut [u8; 32]) -> usize {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: PR_GET_NAME writes at most 16 bytes, NUL included, into the buffer.
            let ok = unsafe { libc::prctl(libc::PR_GET_NAME, out.as_mut_ptr(), 0, 0, 0) } == 0;
            if ok {
                return out.iter().position(|b| *b == 0).unwrap_or(16);
            }
        }
        let unknown = b"unknown";
        out[..unknown.len()].copy_from_slice(unknown);
        unknown.len()
    }

    fn now_unix_ms() -> i64 {
        // SAFETY: `clock_gettime` fills the zeroed struct it is given.
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_REALTIME, &mut ts);
            ts.tv_sec as i64 * 1000 + ts.tv_nsec as i64 / 1_000_000
        }
    }

    extern "C" fn handle(signal: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
        let entry = enter(&OWNER, current_thread());
        #[cfg(feature = "test-crash-gate")]
        gate::entered(match entry {
            Entry::Won => b'W',
            Entry::Nested => b'N',
            Entry::Lost => b'L',
        });
        match entry {
            Entry::Won => {
                // The tests still running, when a test recorded one (VER-59): written once per
                // process, before the report.
                crate::running_test::write_running();
                if let Some(state) = STATE.get() {
                    write_report(state, signal);
                }
            }
            // The report cannot be finished by a thread that faulted while writing it.
            Entry::Nested => {}
            Entry::Lost => {
                #[cfg(feature = "test-crash-gate")]
                let wait_ms = gate::wait_ms();
                #[cfg(not(feature = "test-crash-gate"))]
                let wait_ms = CONCURRENT_CRASH_WAIT_MS;
                // The owner's raise ends the process during this wait. Past the bound the
                // owner is stuck, and this thread ends the process below.
                wait_for_the_owner(wait_ms);
            }
        }
        // SAFETY: putting the default action back and raising again are async-signal-safe; the
        // process then ends of the signal as it would have without the handler.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// Writes all of `bytes` to `fd` with `write` alone; false if a write fails.
    fn write_all(fd: libc::c_int, bytes: &[u8]) -> bool {
        let mut written = 0;
        while written < bytes.len() {
            let rest = &bytes[written..];
            // SAFETY: `rest` is a live slice, and `write` is async-signal-safe.
            let n = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
            if n <= 0 {
                return false;
            }
            written += n as usize;
        }
        true
    }

    fn write_report(state: &super::State, signal: libc::c_int) {
        #[cfg(feature = "test-crash-gate")]
        gate::hold();
        // SAFETY: this thread owns `OWNER`, so it is the only one using the scratch buffers;
        // they were made at install and live as long as the process.
        let (report, frames) = unsafe {
            (
                &mut **state.scratch.report.get(),
                &mut *state.scratch.frames.get(),
            )
        };
        let depth = backtrace(frames);
        let mut name = [0u8; 32];
        let name_len = thread_name(&mut name);
        // The head is written straight from where it lives, so a long module list cannot crowd
        // the frames out of the scratch buffer (PLAT-17). One load: a refresh on another thread
        // swaps in a new head but never frees the old one.
        let head = state.head();
        let mut out = Fixed {
            buf: report,
            len: 0,
        };
        let mut kind = [0u8; 32];
        let mut kind_out = Fixed {
            buf: &mut kind,
            len: 0,
        };
        kind_out.push(b"{\"Signal\":");
        kind_out.decimal(i64::from(signal));
        kind_out.push(b"}");
        let kind_len = kind_out.len;
        write_body(
            &mut out,
            &kind[..kind_len],
            signal_name(signal),
            &name[..name_len],
            &frames[..depth],
            now_unix_ms(),
        );
        let len = out.len;
        #[cfg(feature = "test-crash-gate")]
        gate::nested_fault();
        for path in &state.paths {
            // SAFETY: `path` ends in a NUL (made at install); the flags and mode are plain
            // integers, and `open` is async-signal-safe.
            let fd = unsafe {
                libc::open(
                    path.as_ptr().cast(),
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC,
                    0o644 as libc::c_uint,
                )
            };
            if fd < 0 {
                continue;
            }
            if write_all(fd, head) {
                write_all(fd, &report[..len]);
            }
            // SAFETY: `fd` was opened above and is closed once.
            unsafe { libc::close(fd) };
            return;
        }
    }
}

// ---------- Windows exceptions (PLAT-21) ----------

/// The Windows half of the handler. A vectored exception handler sees a fatal exception
/// (an access violation, an illegal or privileged instruction, a stack overflow, an integer
/// or floating-point trap, a misaligned access, an in-page error or a heap corruption) on the
/// faulting thread, before any frame's own handler, and the C runtime's `SIGABRT` handler sees
/// `abort()`. Every other code (a C++ or Rust unwind, a breakpoint, a debugger's notice) is
/// passed on untouched. As on Unix the handler only copies bytes into buffers made at install
/// and calls kernel32 functions that take no heap lock and allocate nothing
/// (`GetCurrentThreadId`, `RtlCaptureStackBackTrace`, `GetSystemTimeAsFileTime`,
/// `CreateFileW`, `WriteFile`, `CloseHandle`, `GetTickCount64`, `Sleep`, `TerminateProcess`).
/// It reads the thread's name from a thread-local buffer [`super::guard_current_thread`] filled.
///
/// The first thread in writes the report and passes the exception on, so the process still
/// dies of it with its code as the exit code; a second thread waits, bounded by
/// [`CONCURRENT_CRASH_WAIT_MS`], for that, then ends the process with its own code. A fault on
/// the writing thread inside the handler is passed on at once.
///
/// A vectored handler runs before a frame's `__try`, so a foreign library that probes memory
/// and handles its own access violation would get a report written for a crash that never
/// happened. Rust code has no `__try`; a library that does this is a reason to move these
/// codes to an unhandled-exception filter. `std::process::abort` and `__fastfail` end the process
/// without raising anything an in-process handler sees: only the panic hook reports a panic
/// under `panic = "abort"`, and only an out-of-process handler can report a fast fail.
#[cfg(windows)]
mod windows {
    use std::cell::Cell;
    use std::sync::atomic::AtomicUsize;

    use windows_sys::Win32::Foundation::{
        CloseHandle, FILETIME, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, WriteFile, CREATE_NEW, FILE_ATTRIBUTE_NORMAL,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, RtlCaptureStackBackTrace, EXCEPTION_POINTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThreadId, SetThreadStackGuarantee, Sleep, TerminateProcess,
    };

    use super::{
        enter, write_body, Entry, Fixed, State, CONCURRENT_CRASH_WAIT_MS, CRASH_SIGNAL_STACK_BYTES,
        MAX_FRAMES, STATE,
    };
    use crate::PlatformError;

    /// Pass the exception on to the next handler (`EXCEPTION_CONTINUE_SEARCH`).
    const CONTINUE_SEARCH: i32 = 0;
    /// The C runtime's `SIGABRT`.
    const SIGABRT: i32 = 22;
    /// The C runtime's `SIG_DFL`.
    const SIG_DFL: usize = 0;

    /// The exception codes a crash raises, with their messages.
    const FATAL: [(u32, &[u8]); 14] = [
        (
            0xC000_0005,
            b"EXCEPTION_ACCESS_VIOLATION: invalid memory access",
        ),
        (
            0xC000_0006,
            b"EXCEPTION_IN_PAGE_ERROR: a page could not be read in",
        ),
        (
            0xC000_001D,
            b"EXCEPTION_ILLEGAL_INSTRUCTION: illegal instruction",
        ),
        (
            0xC000_0096,
            b"EXCEPTION_PRIV_INSTRUCTION: privileged instruction",
        ),
        (0xC000_00FD, b"EXCEPTION_STACK_OVERFLOW: stack overflow"),
        (
            0xC000_0094,
            b"EXCEPTION_INT_DIVIDE_BY_ZERO: integer division by zero",
        ),
        (0xC000_0095, b"EXCEPTION_INT_OVERFLOW: integer overflow"),
        (
            0x8000_0002,
            b"EXCEPTION_DATATYPE_MISALIGNMENT: misaligned access",
        ),
        (
            0xC000_008C,
            b"EXCEPTION_ARRAY_BOUNDS_EXCEEDED: array bounds exceeded",
        ),
        (
            0xC000_008E,
            b"EXCEPTION_FLT_DIVIDE_BY_ZERO: floating-point division by zero",
        ),
        (
            0xC000_0090,
            b"EXCEPTION_FLT_INVALID_OPERATION: floating-point invalid operation",
        ),
        (
            0xC000_0091,
            b"EXCEPTION_FLT_OVERFLOW: floating-point overflow",
        ),
        (0xC000_0374, b"STATUS_HEAP_CORRUPTION: heap corruption"),
        (
            0xC000_0409,
            b"STATUS_STACK_BUFFER_OVERRUN: stack buffer overrun",
        ),
    ];

    /// The thread writing the report: the first thread into either handler's
    /// `GetCurrentThreadId`, which is never 0, or 0 while no thread has crashed.
    static OWNER: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// This thread's name and its length, recorded by `guard_current_thread`, for the
        /// handler, which may not ask std (it allocates and locks). A `const` thread-local with
        /// no destructor is a plain read of the thread's TLS block.
        static NAME: Cell<([u8; 32], usize)> = const { Cell::new(([0; 32], 0)) };
    }

    unsafe extern "C" {
        /// The C runtime's `signal`, from the UCRT every Rust MSVC or GNU program links.
        fn signal(signum: i32, handler: usize) -> usize;
        /// The C runtime's `raise`.
        fn raise(signum: i32) -> i32;
    }

    /// Fills `frames` with return addresses, innermost first, and returns how many.
    pub(super) fn backtrace(frames: &mut [usize; MAX_FRAMES]) -> usize {
        // SAFETY: `usize` and `*mut c_void` have the same size and alignment, and
        // `RtlCaptureStackBackTrace` writes at most `MAX_FRAMES` pointers; it takes no lock and
        // allocates nothing.
        let n = unsafe {
            RtlCaptureStackBackTrace(
                0,
                MAX_FRAMES as u32,
                frames.as_mut_ptr().cast(),
                std::ptr::null_mut(),
            )
        };
        usize::from(n).min(MAX_FRAMES)
    }

    pub(super) fn install() {
        // Load what the stack walk needs now, so the handler never loads it.
        let mut warm = [0usize; MAX_FRAMES];
        backtrace(&mut warm);
        let _ = guard_current_thread();
        // SAFETY: `handle` has the `PVECTORED_EXCEPTION_HANDLER` shape and lives for the
        // process; it is added first and never removed.
        unsafe { AddVectoredExceptionHandler(1, Some(handle)) };
        // SAFETY: `on_abort` has the shape the C runtime calls a handler with, and lives for
        // the process.
        unsafe { signal(SIGABRT, on_abort as extern "C" fn(i32) as usize) };
    }

    pub(super) fn guard_current_thread() -> Result<(), PlatformError> {
        let name = std::thread::current();
        let name = name.name().unwrap_or("unnamed").as_bytes();
        let mut buf = [0u8; 32];
        let len = name.len().min(buf.len());
        buf[..len].copy_from_slice(&name[..len]);
        NAME.with(|slot| slot.set((buf, len)));
        let mut guarantee = CRASH_SIGNAL_STACK_BYTES as u32;
        // SAFETY: `SetThreadStackGuarantee` reads the size and writes the previous one back.
        // It only grows the guarantee: a thread that already has a bigger one keeps it.
        if unsafe { SetThreadStackGuarantee(&mut guarantee) } == 0 {
            return Err(PlatformError::Io {
                path: "stack guarantee".into(),
                message: format!(
                    "SetThreadStackGuarantee: {}",
                    std::io::Error::last_os_error()
                ),
            });
        }
        Ok(())
    }

    fn message(code: u32) -> Option<&'static [u8]> {
        FATAL.iter().find(|(c, _)| *c == code).map(|(_, m)| *m)
    }

    /// The vectored exception handler.
    unsafe extern "system" fn handle(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes a valid `EXCEPTION_POINTERS` whose record is valid for the
        // handler's call.
        let code = unsafe {
            match info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) {
                Some(record) => record.ExceptionCode as u32,
                None => return CONTINUE_SEARCH,
            }
        };
        let Some(text) = message(code) else {
            return CONTINUE_SEARCH;
        };
        crash(code, b"Exception", text);
        CONTINUE_SEARCH
    }

    /// The C runtime's `SIGABRT` handler: `abort()` and `raise(SIGABRT)`.
    extern "C" fn on_abort(signum: i32) {
        crash(signum as u32, b"Signal", b"SIGABRT: abort");
        // SAFETY: putting the default action back and raising again end the process as
        // `abort` would have without the handler.
        unsafe {
            signal(SIGABRT, SIG_DFL);
            raise(SIGABRT);
        }
    }

    /// The two-threads rule, then the report. Returns when the caller should let the crash
    /// end the process.
    fn crash(code: u32, kind: &[u8], text: &[u8]) {
        // SAFETY: `GetCurrentThreadId` reads the thread's TEB.
        let me = unsafe { GetCurrentThreadId() } as usize;
        match enter(&OWNER, me) {
            Entry::Won => {
                if let Some(state) = STATE.get() {
                    write_report(state, code, kind, text);
                }
            }
            // The report cannot be finished by a thread that faulted while writing it.
            Entry::Nested => {}
            Entry::Lost => {
                // SAFETY: `GetTickCount64` and `Sleep` have no preconditions.
                let deadline = unsafe { GetTickCount64() }.saturating_add(CONCURRENT_CRASH_WAIT_MS);
                while unsafe { GetTickCount64() } < deadline {
                    unsafe { Sleep(1) };
                }
                // The owner is stuck: end the process with this thread's own code.
                // SAFETY: terminating the current process through its pseudo-handle.
                unsafe { TerminateProcess(GetCurrentProcess(), code) };
            }
        }
    }

    fn now_unix_ms() -> i64 {
        let mut now = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        // SAFETY: `GetSystemTimeAsFileTime` fills the struct it is given.
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        let ticks = (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime);
        // 100 ns ticks since 1601-01-01; the Unix epoch is 11,644,473,600 s later.
        (ticks / 10_000) as i64 - 11_644_473_600_000
    }

    fn write_report(state: &State, code: u32, kind_name: &[u8], text: &[u8]) {
        // SAFETY: this thread owns `OWNER`, so it is the only one using the scratch buffers;
        // they were made at install and live as long as the process.
        let (report, frames) = unsafe {
            (
                &mut **state.scratch.report.get(),
                &mut *state.scratch.frames.get(),
            )
        };
        let depth = backtrace(frames);
        let (name, name_len) = NAME.with(Cell::get);
        let (name, name_len) = if name_len == 0 {
            let mut unknown = [0u8; 32];
            unknown[..7].copy_from_slice(b"unknown");
            (unknown, 7)
        } else {
            (name, name_len)
        };
        let head = state.head();
        let mut out = Fixed {
            buf: report,
            len: 0,
        };
        let mut kind = [0u8; 48];
        let mut kind_out = Fixed {
            buf: &mut kind,
            len: 0,
        };
        kind_out.push(b"{\"");
        kind_out.push(kind_name);
        kind_out.push(b"\":");
        kind_out.decimal(i64::from(code));
        kind_out.push(b"}");
        let kind_len = kind_out.len;
        write_body(
            &mut out,
            &kind[..kind_len],
            text,
            &name[..name_len],
            &frames[..depth],
            now_unix_ms(),
        );
        let len = out.len;
        for path in &state.wide_paths {
            // SAFETY: `path` is UTF-16 ending in a NUL (made at install); `CREATE_NEW` fails
            // when the file exists, so a report is never written over.
            let file = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    CREATE_NEW,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if file == INVALID_HANDLE_VALUE {
                continue;
            }
            if write_all(file, head) {
                write_all(file, &report[..len]);
            }
            // SAFETY: `file` was opened above and is closed once.
            unsafe { CloseHandle(file) };
            return;
        }
    }

    /// Writes all of `bytes` with `WriteFile` alone; false if a write fails.
    fn write_all(file: windows_sys::Win32::Foundation::HANDLE, bytes: &[u8]) -> bool {
        let mut written = 0;
        while written < bytes.len() {
            let rest = &bytes[written..];
            let mut n = 0u32;
            let chunk = rest.len().min(u32::MAX as usize) as u32;
            // SAFETY: `rest` is a live slice of at least `chunk` bytes, `n` a live local.
            let ok = unsafe { WriteFile(file, rest.as_ptr(), chunk, &mut n, std::ptr::null_mut()) };
            if ok == 0 || n == 0 {
                return false;
            }
            written += n as usize;
        }
        true
    }
}

#[cfg(feature = "test-crash-gate")]
#[cfg(unix)]
pub use unix::gate::{set_crash_test_gate, CrashTestGate};

#[cfg(test)]
mod tests {
    /// PLAT-30: home folders become `~`, whole names only.
    #[test]
    fn home_folders_become_a_tilde() {
        let home = ["/home/jo".to_string()];
        let tilde = |t| super::home_to_tilde(t, &home).into_owned();
        assert_eq!(tilde("/home/jo/saves/a.sav"), "~/saves/a.sav");
        assert_eq!(tilde("at /home/jo"), "at ~");
        assert_eq!(tilde("\"/home/jo/x\" and /home/jo/y"), "\"~/x\" and ~/y");
        assert_eq!(tilde("/home/joan/x"), "/home/joan/x");
        assert_eq!(tilde("nothing here"), "nothing here");
        assert_eq!(super::home_to_tilde("/home/jo/x", &[]), "/home/jo/x");
        assert_eq!(
            super::home_to_tilde("/home/jo/x", &[String::new()]),
            "/home/jo/x"
        );
    }

    /// PLAT-35: one rule for every crate. Elsewhere only `HOME` counts; on Windows both
    /// `USERPROFILE` and `HOME`, each in its drive and MSYS spellings, so a report naming either
    /// form of the folder writes `~`. The rule is pure, so this runs on every host; reading the
    /// real variables on a Windows runner is carried to VER-23.
    #[test]
    fn windows_reads_both_home_variables_in_both_forms() {
        let from = super::home_dirs_from;
        assert_eq!(
            from(false, Some("/home/jo/"), Some("C:\\Users\\jo")),
            ["/home/jo"]
        );
        assert!(from(false, Some("/"), None).is_empty());
        assert!(from(false, None, None).is_empty());
        // MSYS `HOME` alone still finds the drive form.
        assert_eq!(
            from(true, Some("/c/Users/jo"), None),
            ["/c/Users/jo", "C:\\Users\\jo"]
        );
        // Both set, as under Git Bash: `USERPROFILE` first, no form twice.
        let both = from(true, Some("/c/Users/jo"), Some("C:\\Users\\jo\\"));
        assert_eq!(both, ["C:\\Users\\jo", "/c/Users/jo"]);
        assert_eq!(
            from(true, Some("C:\\Users\\Jo"), Some("c:\\users\\jo")),
            ["c:\\users\\jo", "/c/users/jo"]
        );
        assert!(from(true, Some("C:\\"), Some("")).is_empty());
        let report = "panicked at C:\\Users\\jo\\game\\src\\main.rs:3:1 \
                      reading /c/Users/jo/saves/a.sav";
        assert_eq!(
            super::home_to_tilde(report, &both),
            "panicked at ~\\game\\src\\main.rs:3:1 reading ~/saves/a.sav"
        );
    }

    use super::*;

    #[test]
    fn an_abort_build_writes_an_expected_panics_report_at_once() {
        // Outside catch_expected the report is always written.
        assert!(!holds_report(0, false));
        assert!(!holds_report(0, true));
        // Inside, it is held for the caller to decide, unless the process aborts next.
        assert!(holds_report(1, false));
        assert!(holds_report(2, false));
        assert!(!holds_report(1, true));
    }

    #[test]
    fn the_build_id_note_is_found_and_bad_notes_are_not_read_past() {
        let note = |name: &[u8], kind: u32, desc: &[u8]| {
            let mut out = Vec::new();
            out.extend_from_slice(&(name.len() as u32).to_le_bytes());
            out.extend_from_slice(&(desc.len() as u32).to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(name);
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend_from_slice(desc);
            out.resize(out.len().next_multiple_of(4), 0);
            out
        };
        let id = [0xabu8; 20];
        let mut notes = note(b"GNU\0", 1, &[0; 16]);
        notes.extend(note(b"Other\0", 3, &[1; 5]));
        notes.extend(note(b"GNU\0", 3, &id));
        assert_eq!(gnu_build_id(&notes), Some(&id[..]));
        // Cut anywhere, it is found whole or not at all.
        for cut in 0..notes.len() {
            assert_eq!(gnu_build_id(&notes[..cut]), None, "cut at {cut}");
        }
        // Lengths that run past the end, or overflow, are refused.
        let mut huge = notes.clone();
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(gnu_build_id(&huge), None);
        assert_eq!(gnu_build_id(&[]), None);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn the_first_thread_in_owns_the_report_and_only_it_is_nested() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use super::{enter, Entry};

        let owner = AtomicUsize::new(0);
        assert_eq!(enter(&owner, 7), Entry::Won);
        assert_eq!(
            owner.load(Ordering::SeqCst),
            7,
            "the winner's own id is kept"
        );
        assert_eq!(enter(&owner, 7), Entry::Nested, "the owner, faulting again");
        assert_eq!(enter(&owner, 9), Entry::Lost, "another thread");
        assert_eq!(owner.load(Ordering::SeqCst), 7, "a loser changes nothing");
    }

    #[cfg(unix)]
    #[test]
    fn the_wait_deadline_counts_whole_milliseconds() {
        use super::unix::timespec_ms;

        assert_eq!(timespec_ms(0, 0), 0);
        assert_eq!(timespec_ms(0, 999_999), 0);
        assert_eq!(timespec_ms(0, 7_000_000), 7);
        assert_eq!(timespec_ms(3, 0), 3_000);
        assert_eq!(timespec_ms(3, 250_999_999), 3_250);
    }

    /// PLAT-20: a second call keeps the first stack, and the stack is at least the size.
    #[cfg(unix)]
    #[test]
    fn guarding_a_thread_twice_keeps_one_stack() {
        std::thread::spawn(|| {
            guard_current_thread().unwrap();
            let first = unix::read_signal_stack();
            assert_eq!(first.ss_flags & libc::SS_DISABLE, 0, "enabled");
            assert!(first.ss_size >= CRASH_SIGNAL_STACK_BYTES);
            let mapping = unix::own_signal_stack().expect("ours");
            guard_current_thread().unwrap();
            assert_eq!(unix::read_signal_stack().ss_sp, first.ss_sp);
            assert_eq!(unix::own_signal_stack(), Some(mapping));
        })
        .join()
        .unwrap();
    }

    /// PLAT-20: a thread that already has a big enough alternate stack keeps it.
    #[cfg(unix)]
    #[test]
    fn a_big_enough_stack_is_kept() {
        // SAFETY: `stack_t` is plain data; all zeroes is an enabled, empty stack.
        let mut enabled: libc::stack_t = unsafe { std::mem::zeroed() };
        enabled.ss_size = CRASH_SIGNAL_STACK_BYTES;
        assert!(unix::signal_stack_serves(&enabled));
        enabled.ss_size = CRASH_SIGNAL_STACK_BYTES - 1;
        assert!(!unix::signal_stack_serves(&enabled), "too small");
        enabled.ss_flags = libc::SS_DISABLE;
        enabled.ss_size = CRASH_SIGNAL_STACK_BYTES;
        assert!(!unix::signal_stack_serves(&enabled), "disabled");
        enabled.ss_flags = libc::SS_ONSTACK;
        enabled.ss_size = 0;
        assert!(
            unix::signal_stack_serves(&enabled),
            "on it: it cannot change"
        );

        std::thread::spawn(|| {
            let bytes: &'static mut [u8] =
                Box::leak(vec![0u8; 2 * CRASH_SIGNAL_STACK_BYTES].into_boxed_slice());
            let own = libc::stack_t {
                ss_sp: bytes.as_mut_ptr().cast(),
                ss_flags: 0,
                ss_size: bytes.len(),
            };
            // SAFETY: the leaked buffer outlives the thread, and is disabled below.
            assert_eq!(unsafe { libc::sigaltstack(&own, std::ptr::null_mut()) }, 0);
            guard_current_thread().unwrap();
            assert_eq!(unix::read_signal_stack().ss_sp, own.ss_sp, "kept");
            assert_eq!(unix::own_signal_stack(), None, "nothing mapped");
            let off = libc::stack_t {
                ss_sp: std::ptr::null_mut(),
                ss_flags: libc::SS_DISABLE,
                ss_size: 0,
            };
            // SAFETY: disabling this thread's alternate stack; it is not running on it.
            assert_eq!(unsafe { libc::sigaltstack(&off, std::ptr::null_mut()) }, 0);
        })
        .join()
        .unwrap();
    }

    /// PLAT-20: a guarded thread's stack is unmapped when the thread ends, after std has
    /// taken it out of use, and the thread was on it until then.
    #[cfg(unix)]
    #[test]
    fn a_guarded_threads_stack_is_unmapped_when_it_ends() {
        let mapping = spawn_guarded(std::thread::Builder::new(), || {
            let (start, len) = unix::own_signal_stack().expect("guarded");
            let current = unix::read_signal_stack();
            let sp = current.ss_sp as usize;
            assert!(
                start < sp && sp + current.ss_size <= start + len,
                "it is the current one"
            );
            start
        })
        .unwrap()
        .join()
        .unwrap();
        let unmapped = unix::UNMAPPED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(unmapped.contains(&mapping), "unmapped at thread end");
    }

    #[test]
    fn fixed_writer_formats_without_allocating() {
        let mut buf = [0u8; 64];
        let mut out = Fixed {
            buf: &mut buf,
            len: 0,
        };
        out.decimal(-42);
        out.push(b" ");
        out.hex(0x2010);
        out.push(b" ");
        out.json_str(b"a\"b\\c\n");
        let len = out.len;
        assert_eq!(&buf[..len], b"-42 0x2010 \"a\\\"b\\\\c\\u000a\"");

        let mut small = [0u8; 4];
        let mut out = Fixed {
            buf: &mut small,
            len: 0,
        };
        out.push(b"too long");
        assert_eq!(out.len, 4, "what does not fit is dropped");
    }
}
