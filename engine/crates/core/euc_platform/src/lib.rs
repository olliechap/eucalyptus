//! `euc_platform`: window description and display modes, keyboard, mouse and gamepad input,
//! rumble, a monotonic clock, save storage, portable non-blocking UDP sockets, and dynamic
//! libraries.
//!
//! The `window` feature (winit) and the `gamepads` feature (SDL3) are on by default and are
//! the only external presentation dependencies here. Servers and sim crates depend on this
//! crate with `default-features = false`: every type stays, and only the functions that touch
//! a window or the OS gamepad backend go away.
//!
//! Event loops live in the apps because winit 0.30 creates windows inside the application
//! handler. Apps describe their window with [`WindowDesc`] and build it with
//! [`window_attributes`], or with [`DisplaySettings::window_attributes`] to honour the player's
//! display rows.
//!
//! Raw input goes through [`RawInput`]: apps push keyboard and mouse events from their window
//! (see [`raw_from_window_event`]), gamepads arrive from SDL3 on the pad thread (PLAT-10), from
//! gilrs on macOS, or from injected events in headless runs, and every event carries a
//! timestamp on the [`now_ns`] timeline. SDL and gilrs are wrapped here and nowhere else.

// The accessibility tree and the screen-reader bridge (UI-12).
pub mod a11y;
mod clipboard;
mod crash;
mod display;
mod entropy;
pub mod env;
// gilrs, macOS's gamepad backend until PLAT-13. Linux and Windows link no gilrs (PLAT-11), and
// without its feature neither does a macOS server.
#[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
mod gamepad;
mod input;
mod keys;
mod locale;
// Sockets need an OS; a browser build (wasm32) has none.
#[cfg(not(target_arch = "wasm32"))]
mod net;
// The SDL backend's pure-Rust half. Where SDL is not built only the ring types are used, by
// `RawInput` and its tests.
#[cfg_attr(
    not(all(feature = "gamepads", any(target_os = "linux", windows))),
    allow(dead_code)
)]
mod pad_map;
pub mod page;
mod power;
#[cfg(target_arch = "wasm32")]
mod vibrate;
// SDL3 on the pad thread (PLAT-10): Linux and Windows. Without the `gamepads` feature, and on
// macOS (PLAT-13), it never starts, so servers link no SDL.
#[cfg(all(feature = "gamepads", any(target_os = "linux", windows)))]
mod pad_sdl;
#[cfg(not(all(feature = "gamepads", any(target_os = "linux", windows))))]
#[cfg_attr(all(feature = "gamepads", target_arch = "wasm32"), allow(dead_code))]
#[path = "gamepad_off.rs"]
mod pad_sdl;
// The page's Gamepad API in a browser (PLAT-25), and its pure-Rust half, tested natively.
#[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
mod pad_web;
#[cfg(any(test, all(feature = "gamepads", target_arch = "wasm32")))]
mod pad_web_map;
mod raw_mouse;
#[cfg(target_os = "linux")]
mod raw_mouse_evdev;
#[cfg(windows)]
mod raw_mouse_windows;
mod report;
pub mod running_test;
// Menu narration's voice: the hook and the system voices (UI-31).
pub mod speech;
// Batched file reads under io-streaming (IO-07): portable everywhere, io_uring on Linux.
mod reads;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod reads_uring;
// The store a game runs under (PLAT-46): the interface, the local stand-in, and Steam.
pub mod joining;
mod local_town;
mod services;
#[cfg(all(
    any(feature = "steam", feature = "steam-server"),
    target_pointer_width = "64",
    any(windows, target_os = "linux", target_os = "macos")
))]
pub mod steam;
mod stop;
mod storage;
pub mod time;
mod watchdog;
#[cfg(feature = "window")]
mod winit_input;

use std::path::Path;

use time::Instant;

pub use clipboard::Clipboard;
#[cfg(unix)]
pub use crash::CONCURRENT_CRASH_WAIT_MS;
pub use crash::{
    catch_expected, gnu_build_id, guard_current_thread, home_dirs, home_dirs_from, home_to_tilde,
    refresh_crash_modules, spawn_guarded, CrashHook, ExpectedPanic, CRASH_SIGNAL_STACK_BYTES,
    HANG_REPORT_NAMES,
};
#[cfg(all(unix, feature = "test-crash-gate"))]
pub use crash::{set_crash_test_gate, CrashTestGate};
#[cfg(feature = "window")]
pub use display::monitors;
pub use display::{
    capped_output_size, capped_pixel_ratio, parse_resolution, pick_mode, DisplaySettings,
    MonitorInfo, VideoMode, WindowMode, MAX_PIXEL_RATIO_KEY, MONITOR_KEY, REFRESH_KEY,
    RESOLUTION_KEY, WINDOW_MODE_KEY,
};
pub use entropy::{entropy_seed, try_entropy_seed, EntropyError};
pub use input::{
    now_ns, DeviceDesc, DeviceEvent, DeviceId, DeviceInfo, DeviceKind, GamepadBackend,
    HapticsCommand, PadAxis, PadButton, PadMake, PadTriggerEffect, PointerKind, RawInput,
    RawInputDesc, RawInputEvent, RawInputKind, RingStats, Side, TouchPhase, IME_TEXT_RING,
    INPUT_RING_KEY, MOUSE_RAW_KEY, RING_GROWTH,
};
pub use keys::KeyCode;
pub use local_town::{LocalServer, LocalTown};
pub use locale::preferred_locales;
#[cfg(not(target_arch = "wasm32"))]
pub use net::reuse_port_balances;
#[cfg(not(target_arch = "wasm32"))]
pub use net::{open_udp, DatagramBuf, PlatformUdp, UdpOptions};
pub use power::{
    decode_power_status, power_poll_s, PowerEvent, PowerMonitor, PowerState, ThermalState,
    POWER_POLL_S_DEFAULT, POWER_POLL_S_RANGE,
};
pub use raw_mouse::{
    decode_raw_mouse, event_ring, EventConsumer, EventProducer, MouseBackend, RawMouseThread,
    RawOpener, RawSink, RawSource, BACKLOG_LIMIT,
};
pub use reads::{
    native_available, ReadBackendChoice, ReadBackendKind, ReadCompletion, ReadError, ReadOp,
    ReadQueue,
};
#[doc(hidden)]
pub use report::report_line;
pub use report::{open_report_file, report_unseen, set_report_hook, ReportHook};
pub use services::{
    LocalStore, OverlayPage, PlatformServices, PostedScore, ScoreDisplay, ScoreEntry, ScoreOrder,
    ScorePage, ScoresWaiting, ServiceError, ServiceEvent, ServiceRequest, StoreKind,
    MAX_CLOUD_FILE_BYTES, MAX_SCORE_DETAILS, MAX_SCORE_ENTRIES, MAX_SERVICE_NAME,
};
pub use stop::{install_stop_signals, stop_requested, StopSignal};
pub use storage::{
    known_dir, load_or_quarantine, read_file, write_atomic, KnownDir, Loaded, MAX_SAVE_BYTES,
};
#[cfg(target_arch = "wasm32")]
pub use storage::{open_web_storage, WebStorage};
pub use watchdog::{mark_zone, Watchdog, WatchdogClock};
#[cfg(feature = "window")]
pub use winit_input::{
    fetch_input, push_text_from_window_event, raw_from_device_event, raw_from_window_event,
    set_text_input,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// winit attributes for a window. Sizes are logical pixels.
#[cfg(feature = "window")]
pub fn window_attributes(desc: &WindowDesc) -> winit::window::WindowAttributes {
    winit::window::Window::default_attributes()
        .with_title(desc.title.clone())
        .with_inner_size(winit::dpi::LogicalSize::new(desc.width, desc.height))
}

/// The drawing size of a canvas or a window, in device pixels: its CSS (logical) size times the
/// device pixel ratio, rounded, then scaled down evenly, keeping its shape, so that neither side
/// passes `max_side` (the device's `max_texture_dimension_2d`). Each side is at least 1. A ratio
/// that is not finite and positive counts as 1, and so does a `max_side` of 0.
pub fn canvas_drawing_size(css: [f64; 2], ratio: f64, max_side: u32) -> [u32; 2] {
    let ratio = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.0
    };
    let max_side = f64::from(max_side.max(1));
    let side = |css: f64| {
        let px = (css * ratio).round();
        if px.is_finite() {
            px.max(1.0)
        } else {
            1.0
        }
    };
    let (w, h) = (side(css[0]), side(css[1]));
    let long = w.max(h);
    // The long side takes the limit exactly; the short one keeps the shape.
    let fit = |px: f64| {
        if long <= max_side {
            px
        } else if px == long {
            max_side
        } else {
            (px * max_side / long).round().max(1.0)
        }
    };
    [fit(w) as u32, fit(h) as u32]
}

/// [`canvas_drawing_size`] of the window's logical inner size and scale factor. In a browser,
/// of the canvas's CSS box (`getBoundingClientRect`, so a border or padding the page gives it
/// counts) and `devicePixelRatio`: winit's own measure, the canvas's device-pixel box, stays at
/// the CSS size where a browser only emulates the ratio. There a canvas draws at `max_ratio`
/// pixels a point at most ([`capped_pixel_ratio`]) and the browser enlarges it to its box; a
/// native window always draws at its own size.
#[cfg(feature = "window")]
pub fn window_drawing_size(
    window: &winit::window::Window,
    max_ratio: f64,
    max_side: u32,
) -> [u32; 2] {
    let ratio = window.scale_factor();
    #[cfg(target_arch = "wasm32")]
    if let Some(css) = page::canvas_css_size(window) {
        return canvas_drawing_size(css, capped_pixel_ratio(ratio, max_ratio), max_side);
    }
    let _ = max_ratio;
    let css = window.inner_size().to_logical::<f64>(ratio);
    canvas_drawing_size([css.width, css.height], ratio, max_side)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub const ALL: [MouseButton; 5] = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::Back,
        MouseButton::Forward,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "Left",
            MouseButton::Right => "Right",
            MouseButton::Middle => "Middle",
            MouseButton::Back => "Back",
            MouseButton::Forward => "Forward",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name() == name)
    }
}

/// The phase 1 gamepad button name. [`PadButton`] is the full set.
pub type GamepadButton = PadButton;
/// The phase 1 gamepad axis name. [`PadAxis`] is the full set.
pub type GamepadAxis = PadAxis;

/// A device event without a timestamp or device, as phase 1 apps report them.
/// [`InputEvent::to_raw`] turns one into a [`RawInputKind`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    KeyDown {
        key: KeyCode,
        mods: Modifiers,
    },
    KeyUp {
        key: KeyCode,
    },
    Pointer {
        x: i32,
        y: i32,
    },
    MouseDown {
        button: MouseButton,
    },
    MouseUp {
        button: MouseButton,
    },
    GamepadDown {
        button: GamepadButton,
    },
    GamepadUp {
        button: GamepadButton,
    },
    /// Axis in thousandths, from -1000 to 1000. Kept as an integer so events stay comparable.
    GamepadAxis {
        axis: GamepadAxis,
        thousandths: i16,
    },
}

impl InputEvent {
    /// The same event as a raw input kind.
    pub fn to_raw(&self) -> RawInputKind {
        match *self {
            InputEvent::KeyDown { key, .. } => RawInputKind::Key {
                key,
                pressed: true,
                repeat: false,
            },
            InputEvent::KeyUp { key } => RawInputKind::Key {
                key,
                pressed: false,
                repeat: false,
            },
            InputEvent::Pointer { x, y } => RawInputKind::MousePosition {
                x: x as f32,
                y: y as f32,
            },
            InputEvent::MouseDown { button } => RawInputKind::MouseButton {
                button,
                pressed: true,
            },
            InputEvent::MouseUp { button } => RawInputKind::MouseButton {
                button,
                pressed: false,
            },
            InputEvent::GamepadDown { button } => RawInputKind::PadButton {
                button,
                pressed: true,
            },
            InputEvent::GamepadUp { button } => RawInputKind::PadButton {
                button,
                pressed: false,
            },
            InputEvent::GamepadAxis { axis, thousandths } => RawInputKind::PadAxis {
                axis,
                value: f32::from(thousandths.clamp(-1000, 1000)) / 1000.0,
            },
        }
    }

    /// The device a phase 1 event comes from: the keyboard, the mouse, or the first pad.
    pub fn device(&self) -> DeviceId {
        match self {
            InputEvent::KeyDown { .. } | InputEvent::KeyUp { .. } => DeviceId::KEYBOARD,
            InputEvent::Pointer { .. }
            | InputEvent::MouseDown { .. }
            | InputEvent::MouseUp { .. } => DeviceId::MOUSE,
            InputEvent::GamepadDown { .. }
            | InputEvent::GamepadUp { .. }
            | InputEvent::GamepadAxis { .. } => DeviceId::FIRST_PAD,
        }
    }
}

pub struct Timer {
    start: Instant,
}

impl Timer {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("dynamic library: {0}")]
    Load(String),
    #[error("platform feature unsupported on this backend: {0}")]
    Unsupported(&'static str),
    #[error("device {0:?} is not connected")]
    DeviceGone(DeviceId),
    #[error("gamepad backend: {0}")]
    Gamepad(String),
    #[error("io error on {path}: {message}")]
    Io { path: String, message: String },
    #[error("clipboard: {0}")]
    Clipboard(String),
}

impl PlatformError {
    pub(crate) fn io(path: &Path, err: impl std::fmt::Display) -> Self {
        PlatformError::Io {
            path: path.display().to_string(),
            message: err.to_string(),
        }
    }
}

/// A loaded dynamic library. Native only: a browser build (wasm32) loads no libraries.
///
/// Opening one and dropping one each refresh the installed crash hook's module list
/// ([`refresh_crash_modules`], PLAT-17), so a crash inside a plugin names the plugin's module
/// and an unloaded plugin's range is not left in the list.
#[cfg(not(target_arch = "wasm32"))]
pub struct DynLib {
    /// Dropped by hand in `Drop`, so the module list is read again after the unload.
    lib: std::mem::ManuallyDrop<libloading::Library>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DynLib {
    fn drop(&mut self) {
        // SAFETY: `drop` runs once and `lib` is not used after this line.
        unsafe { std::mem::ManuallyDrop::drop(&mut self.lib) };
        refresh_crash_modules();
    }
}

/// The symbols a plugin library exports for [`DynLib::create_plugin`].
#[derive(Clone, Copy, Debug)]
pub struct PluginSymbols<'a> {
    /// A [`PluginHeader`] static.
    pub header: &'a [u8],
    /// The entry point, `fn() -> Box<T>`.
    pub create: &'a [u8],
    /// `fn() -> &'static str`, returning `std::any::type_name::<T>()` as the library sees it.
    pub type_name: &'a [u8],
    /// `fn(&'static L)`, called with the host's `L` before `create` (SCRIPT-31: the host's
    /// code pin registry). A library without it is refused.
    pub link: &'a [u8],
}

/// A value made by a plugin library's entry point, holding that library. The value's code lives
/// in the library, and so does the code of everything the value makes: closures, vtables and
/// `'static` text it hands to the host.
///
/// Unloading is explicit (SCRIPT-14). [`Self::unload`] drops the value and then unmaps the
/// library; a plain drop drops the value and leaks the library, which stays mapped until the
/// process exits. So an implicit drop (an unwind, an early return, an owner dropped before
/// what the value's code made) can leak a library but never unmap code that is still held.
#[cfg(not(target_arch = "wasm32"))]
pub struct PluginInstance<T: ?Sized> {
    value: std::mem::ManuallyDrop<Box<T>>,
    lib: std::mem::ManuallyDrop<DynLib>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<T: ?Sized> PluginInstance<T> {
    /// Drops the value, then unmaps the library. If the value's drop panics, the library is
    /// leaked. Dropping the instance instead is always safe: it leaks the library.
    ///
    /// # Safety
    ///
    /// Nothing the value's code made may still be alive: no closure, trait object, vtable or
    /// `'static` reference from the library is held anywhere (a world it registered into has
    /// been dropped or replaced), and no thread it started is running. Otherwise later use of
    /// any of them runs or reads unmapped memory. This is an `unsafe fn` (review N1 of
    /// SCRIPT-14) so that only a crate allowed `unsafe` (README §7.3), today `euc_script`, can
    /// unmap a library, each call with its own `// SAFETY:` comment.
    pub unsafe fn unload(self) {
        let library = self.into_library();
        // SAFETY: the caller's contract is this one's.
        unsafe { library.unload() }
    }

    /// Drops the value and keeps the library mapped, for a caller that checks something
    /// between the two (SCRIPT-31: that no code pin lies in the library). If the value's drop
    /// panics, the library is leaked.
    pub fn into_library(self) -> PluginLibrary {
        let mut this = std::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never used again and its own `Drop` does not run, so each field is
        // taken or dropped exactly once here: the value first, while its library is mapped;
        // the library moves out unread into a `PluginLibrary`. If the value's drop unwinds,
        // the library field is never taken (leaked).
        unsafe {
            std::mem::ManuallyDrop::drop(&mut this.value);
            PluginLibrary {
                lib: std::mem::ManuallyDrop::new(std::mem::ManuallyDrop::take(&mut this.lib)),
            }
        }
    }

    /// The address span of the library's image, found from its exported symbol `symbol`
    /// ([`DynLib::image_range`]).
    pub fn image_range(&self, symbol: &[u8]) -> Option<std::ops::Range<usize>> {
        self.lib.image_range(symbol)
    }
}

/// A plugin library whose value has been dropped ([`PluginInstance::into_library`]). Like a
/// [`PluginInstance`], a plain drop leaks the library; only [`Self::unload`] unmaps it.
#[cfg(not(target_arch = "wasm32"))]
pub struct PluginLibrary {
    lib: std::mem::ManuallyDrop<DynLib>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PluginLibrary {
    /// Unmaps the library.
    ///
    /// # Safety
    ///
    /// As [`PluginInstance::unload`]: nothing the library's code made may still be alive or
    /// running anywhere.
    pub unsafe fn unload(self) {
        let mut this = std::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never used again and its own `Drop` does not run, so the library
        // is dropped exactly once; the caller vouches that none of its code is still held.
        unsafe { std::mem::ManuallyDrop::drop(&mut this.lib) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<T: ?Sized> Drop for PluginInstance<T> {
    fn drop(&mut self) {
        // SAFETY: `drop` runs once and the value is not touched after this line. The library
        // field is left undropped on purpose: the library stays mapped for good, so code it
        // put anywhere else stays valid (SCRIPT-14).
        unsafe { std::mem::ManuallyDrop::drop(&mut self.value) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<T: ?Sized> std::ops::Deref for PluginInstance<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

/// `PluginHeader::magic`: "EUCP".
pub const PLUGIN_MAGIC: u32 = u32::from_le_bytes(*b"EUCP");

/// The C-layout header a plugin library exports as a static, read before the host calls into the
/// library (the loader has already run the library's initialisers by then).
/// `abi_version` names the entry point's signature and `fingerprint` the build (toolchain,
/// target, profile, flags and dependency lock), which must equal the host's.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginHeader {
    pub magic: u32,
    pub abi_version: u32,
    pub fingerprint: [u8; 32],
}

/// The span of the image holding `addr` (SCRIPT-31). Linux reads the loader's list
/// (`dl_iterate_phdr`), Windows the module's size (`GetModuleInformation`).
#[cfg(all(not(target_arch = "wasm32"), not(windows)))]
fn image_containing(addr: usize) -> Option<std::ops::Range<usize>> {
    crash::image_containing(addr)
}

#[cfg(all(windows, not(miri)))]
fn image_containing(addr: usize) -> Option<std::ops::Range<usize>> {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    use windows_sys::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: with `FROM_ADDRESS` the name argument is an address inside a module, read only
    // to find that module; `UNCHANGED_REFCOUNT` takes no reference, so nothing is released.
    // `module` is a valid out pointer.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            addr as *const u16,
            &mut module,
        )
    };
    if found == 0 || module.is_null() {
        return None;
    }
    let mut info = MODULEINFO {
        lpBaseOfDll: std::ptr::null_mut(),
        SizeOfImage: 0,
        EntryPoint: std::ptr::null_mut(),
    };
    // SAFETY: `module` is a module of this process, which the caller's open library keeps
    // loaded; `info` is a valid out pointer of the size passed.
    let ok = unsafe {
        K32GetModuleInformation(
            GetCurrentProcess(),
            module,
            &mut info,
            std::mem::size_of::<MODULEINFO>() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let start = info.lpBaseOfDll as usize;
    Some(start..start.checked_add(info.SizeOfImage as usize)?)
}

#[cfg(all(windows, miri))]
fn image_containing(_addr: usize) -> Option<std::ops::Range<usize>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
impl DynLib {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, PlatformError> {
        // SAFETY: the caller names the library path. A missing or invalid file returns an error
        // from the loader. Symbol use stays inside this type.
        let lib = unsafe { libloading::Library::new(path.as_ref()) }
            .map_err(|err| PlatformError::Load(err.to_string()))?;
        refresh_crash_modules();
        Ok(Self {
            lib: std::mem::ManuallyDrop::new(lib),
        })
    }

    pub fn contains(&self, name: &[u8]) -> bool {
        // SAFETY: we only test for the symbol's presence and immediately drop the symbol.
        unsafe { self.lib.get::<*mut ()>(name).is_ok() }
    }

    /// Copies the [`PluginHeader`] static named `name`.
    pub fn plugin_header(&self, name: &[u8]) -> Result<PluginHeader, PlatformError> {
        // SAFETY: the symbol is read as a `PluginHeader` static, a plain C-layout value with no
        // pointers, and copied out; every bit pattern is a valid header, and the magic is
        // checked by the caller. The library stays loaded for the lifetime of `self`.
        unsafe {
            let symbol: libloading::Symbol<*const PluginHeader> =
                self.lib.get(name).map_err(|err| {
                    PlatformError::Load(format!("no {}: {err}", String::from_utf8_lossy(name)))
                })?;
            let at: *const PluginHeader = *symbol;
            if at.is_null() {
                return Err(PlatformError::Load("plugin header is null".into()));
            }
            Ok(at.read_unaligned())
        }
    }

    /// Calls the Rust-ABI entry point `symbols.create`, `fn() -> Box<T>`, once the
    /// [`PluginHeader`] named `symbols.header` matches `expected` exactly and the library's
    /// `symbols.type_name`, `fn() -> &'static str`, names the same `T` as the host's
    /// [`std::any::type_name`]. The library moves into the returned [`PluginInstance`], which
    /// drops the boxed value, whose code lives in the library, before the library (SCRIPT-13),
    /// and unmaps the library only when told to ([`PluginInstance::unload`], SCRIPT-14).
    ///
    /// A header proves the library was built by the same toolchain, flags and dependency lock
    /// as the host, so Rust types have the same layout and the same type names on both sides;
    /// `abi_version` fixes the signatures of `create` and `type_name`. The type name check is
    /// defence in depth beside the header: it compares names, which are not unique (two
    /// versions of one crate in a lock give the same name), so it catches a caller naming a
    /// different `T` by mistake but does not prove the types are one.
    ///
    /// Before `create`, and after every check, it calls `symbols.link`, `fn(&'static L)`, with
    /// `link`, so the library can reach host state before any of its own code runs (SCRIPT-31).
    /// The caller names an `L` whose `fn(&'static L)` the header's ABI version defines; like
    /// `T`'s, its layout is the same on both sides because the header matched.
    pub fn create_plugin<T: ?Sized, L: Sync + 'static>(
        self,
        symbols: &PluginSymbols<'_>,
        expected: &PluginHeader,
        link: &'static L,
    ) -> Result<PluginInstance<T>, PlatformError> {
        let found = self.plugin_header(symbols.header)?;
        if found.magic != PLUGIN_MAGIC {
            return Err(PlatformError::Load("not a plugin header".into()));
        }
        if found.abi_version != expected.abi_version {
            return Err(PlatformError::Load(format!(
                "plugin ABI {} (host {})",
                found.abi_version, expected.abi_version
            )));
        }
        if found.fingerprint != expected.fingerprint {
            return Err(PlatformError::Load(
                "build fingerprint mismatch: built with another toolchain, flags, dependencies \
                 or engine source"
                    .into(),
            ));
        }
        let host = std::any::type_name::<T>();
        // SAFETY: the header matched, and its ABI version defines `type_name` as
        // `fn() -> &'static str` built by the host's toolchain. The returned text lives in the
        // library, which stays loaded while it is compared here, and is not kept.
        let same_type = unsafe {
            let symbol: libloading::Symbol<fn() -> &'static str> = self
                .lib
                .get(symbols.type_name)
                .map_err(|err| PlatformError::Load(err.to_string()))?;
            symbol() == host
        };
        if !same_type {
            return Err(PlatformError::Load(format!(
                "the plugin's entry point does not return {host}"
            )));
        }
        // SAFETY: the header matched, and its ABI version defines `link` as
        // `fn(&'static L)` for the `L` the caller passes, built by the host's toolchain from
        // the same source, so `L` has one layout on both sides. `link` lives for the process.
        unsafe {
            let symbol: libloading::Symbol<fn(&'static L)> =
                self.lib.get(symbols.link).map_err(|err| {
                    PlatformError::Load(format!(
                        "no {}: {err}",
                        String::from_utf8_lossy(symbols.link)
                    ))
                })?;
            symbol(link);
        }
        // SAFETY: the header matched: same toolchain, target, flags and dependency lock, and
        // the ABI version that defines `create` as `fn() -> Box<T>`; the library's own
        // `type_name` names this `T`. The box moves into a `PluginInstance` beside the library,
        // which drops the box first and unmaps the library only in `unload`.
        let value = unsafe {
            let symbol: libloading::Symbol<fn() -> Box<T>> = self
                .lib
                .get(symbols.create)
                .map_err(|err| PlatformError::Load(err.to_string()))?;
            symbol()
        };
        Ok(PluginInstance {
            value: std::mem::ManuallyDrop::new(value),
            lib: std::mem::ManuallyDrop::new(self),
        })
    }

    /// Whether the library at `path` is mapped in this process now, without loading it: `dlopen`
    /// with `RTLD_NOLOAD`. `None` where this is not supported (only Linux, Android and macOS
    /// are), so a test can say it skipped the check. `path` must name the library the way it
    /// was opened.
    pub fn is_loaded(path: impl AsRef<Path>) -> Option<bool> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const RTLD_NOLOAD: std::ffi::c_int = 0x4;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        const RTLD_NOLOAD: std::ffi::c_int = 0x10;
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios"
        ))]
        {
            use libloading::os::unix::{Library, RTLD_LAZY};
            // SAFETY: with `RTLD_NOLOAD` the loader maps nothing and runs no initialiser: it
            // only returns a handle, adding a reference, when the library is already loaded.
            // Dropping that handle at once gives the reference back.
            let found = unsafe { Library::open(Some(path.as_ref()), RTLD_LAZY | RTLD_NOLOAD) };
            Some(found.is_ok())
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios"
        )))]
        {
            let _ = path;
            None
        }
    }

    /// The address span of this library's image: the loaded image that holds the exported
    /// symbol `symbol`, from its lowest loaded segment to the end of its highest (SCRIPT-31).
    /// Code the library defines, and generic code instantiated in it, lies inside; a function
    /// it imports from another image does not. `None` where this is not read (macOS, and Miri)
    /// or when the symbol is missing: a caller must treat that as unknown, never as empty.
    pub fn image_range(&self, symbol: &[u8]) -> Option<std::ops::Range<usize>> {
        // SAFETY: the symbol's address is only read as a number, never dereferenced or called.
        // The library stays loaded for the lifetime of `self`.
        let addr = unsafe {
            let found: libloading::Symbol<*const u8> = self.lib.get(symbol).ok()?;
            *found as usize
        };
        image_containing(addr)
    }

    /// Calls a nullary `extern "C"` symbol that returns `u32`.
    pub fn symbol_u32(&self, name: &[u8]) -> Result<u32, PlatformError> {
        // SAFETY: the symbol is invoked as the declared C ABI and the result is copied out.
        // The library stays loaded for the lifetime of `self`.
        unsafe {
            let symbol: libloading::Symbol<unsafe extern "C" fn() -> u32> = self
                .lib
                .get(name)
                .map_err(|err| PlatformError::Load(err.to_string()))?;
            Ok(symbol())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "window")]
    fn window_attributes_carry_the_title() {
        let desc = WindowDesc {
            title: "Eucalyptus".into(),
            width: 1280,
            height: 800,
        };
        assert_eq!(window_attributes(&desc).title, "Eucalyptus");
    }

    #[test]
    fn key_names_parse() {
        assert_eq!(KeyCode::from_name("b"), KeyCode::B);
        assert_eq!(KeyCode::from_name("F13"), KeyCode::Unknown);
    }

    #[test]
    fn mouse_and_gamepad_events_round_trip() {
        let mouse = InputEvent::MouseDown {
            button: MouseButton::Left,
        };
        let pad = InputEvent::GamepadAxis {
            axis: GamepadAxis::LeftX,
            thousandths: -250,
        };
        assert_eq!(
            mouse,
            InputEvent::MouseDown {
                button: MouseButton::Left
            }
        );
        assert_ne!(
            mouse,
            InputEvent::MouseUp {
                button: MouseButton::Left
            }
        );
        assert_eq!(
            pad,
            InputEvent::GamepadAxis {
                axis: GamepadAxis::LeftX,
                thousandths: -250
            }
        );
        assert!(matches!(
            InputEvent::GamepadDown {
                button: GamepadButton::South
            },
            InputEvent::GamepadDown { .. }
        ));
    }

    #[test]
    fn phase_one_events_become_raw_kinds() {
        let pad = InputEvent::GamepadAxis {
            axis: PadAxis::LeftX,
            thousandths: -250,
        };
        assert_eq!(
            pad.to_raw(),
            RawInputKind::PadAxis {
                axis: PadAxis::LeftX,
                value: -0.25
            }
        );
        assert_eq!(pad.device(), DeviceId::FIRST_PAD);
        let key = InputEvent::KeyUp {
            key: KeyCode::Space,
        };
        assert_eq!(key.device(), DeviceId::KEYBOARD);
        assert_eq!(
            key.to_raw(),
            RawInputKind::Key {
                key: KeyCode::Space,
                pressed: false,
                repeat: false
            }
        );
        assert_eq!(MouseButton::from_name("Middle"), Some(MouseButton::Middle));
    }

    #[test]
    fn drawing_size_is_the_css_size_times_the_ratio() {
        assert_eq!(canvas_drawing_size([1280.0, 720.0], 1.0, 8192), [1280, 720]);
        assert_eq!(
            canvas_drawing_size([1280.0, 720.0], 2.0, 8192),
            [2560, 1440]
        );
        // A fractional CSS box and ratio round to the nearest device pixel.
        assert_eq!(canvas_drawing_size([333.5, 201.2], 1.5, 8192), [500, 302]);
        assert_eq!(canvas_drawing_size([960.0, 540.0], 1.25, 8192), [1200, 675]);
    }

    #[test]
    fn a_pixel_ratio_is_capped_only_above_the_cap() {
        assert_eq!(capped_pixel_ratio(2.625, 1.75), 1.75);
        assert_eq!(capped_pixel_ratio(1.5, 1.75), 1.5);
        for none in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(capped_pixel_ratio(2.625, none), 2.625);
        }
        // A Pixel 6's page: fewer pixels, the same shape.
        assert_eq!(
            canvas_drawing_size([412.0, 765.0], capped_pixel_ratio(2.625, 1.75), 8192),
            [721, 1339]
        );
    }

    /// POST-40: the short side is held, and the shape kept.
    #[test]
    fn an_output_size_is_held_to_its_short_side() {
        // A 2880 by 1920 tablet held to 1440 and to 1080 lines, and stood upright.
        assert_eq!(capped_output_size([2880, 1920], 1440), [2160, 1440]);
        assert_eq!(capped_output_size([2880, 1920], 1080), [1620, 1080]);
        assert_eq!(capped_output_size([1920, 2880], 1080), [1080, 1620]);
        // No limit, or one the picture is already within.
        for most in [0, 1080, 4320] {
            assert_eq!(capped_output_size([1920, 1080], most), [1920, 1080]);
        }
        // A thin window keeps a pixel of its short side.
        assert_eq!(capped_output_size([4000, 2], 1), [2000, 1]);
        assert_eq!(capped_output_size([0, 0], 1080), [0, 0]);
    }

    #[test]
    fn drawing_size_fits_the_texture_limit_keeping_its_shape() {
        // Wide: the long side takes the limit, the short one keeps 16:9.
        assert_eq!(
            canvas_drawing_size([2560.0, 1440.0], 2.0, 4096),
            [4096, 2304]
        );
        // Tall.
        assert_eq!(
            canvas_drawing_size([1080.0, 2400.0], 3.0, 4096),
            [1843, 4096]
        );
        // Square, and exactly at the limit (untouched).
        assert_eq!(
            canvas_drawing_size([3000.0, 3000.0], 2.0, 4096),
            [4096, 4096]
        );
        assert_eq!(
            canvas_drawing_size([2048.0, 1024.0], 2.0, 4096),
            [4096, 2048]
        );
        // A sliver keeps a pixel.
        assert_eq!(canvas_drawing_size([100_000.0, 1.0], 1.0, 2048), [2048, 1]);
    }

    #[test]
    fn drawing_size_is_at_least_one_pixel() {
        assert_eq!(canvas_drawing_size([0.0, 0.0], 2.0, 8192), [1, 1]);
        assert_eq!(canvas_drawing_size([-5.0, f64::NAN], 1.0, 8192), [1, 1]);
        // A ratio that is not finite and positive counts as 1.
        for ratio in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            assert_eq!(canvas_drawing_size([640.0, 480.0], ratio, 8192), [640, 480]);
        }
        // A limit of 0 counts as 1.
        assert_eq!(canvas_drawing_size([640.0, 480.0], 1.0, 0), [1, 1]);
        assert_eq!(
            canvas_drawing_size([f64::INFINITY, 480.0], 1.0, 8192),
            [1, 480]
        );
    }

    #[test]
    fn timer_moves_forward() {
        let timer = Timer::start();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(timer.elapsed_secs() >= 0.004);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn missing_library_errors() {
        match DynLib::open("/no/such/meridian/lib.so") {
            Err(err) => assert!(err.to_string().contains("dynamic library")),
            Ok(_) => panic!("missing library should not open"),
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn is_loaded_sees_a_mapped_library_without_loading_one() {
        // The test binary links libc, so it is mapped; a missing file never is.
        assert_eq!(DynLib::is_loaded("libc.so.6"), Some(true));
        assert_eq!(DynLib::is_loaded("/no/such/meridian/lib.so"), Some(false));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn libm_exposes_cos() {
        let lib = DynLib::open("libm.so.6").expect("libm");
        assert!(lib.contains(b"cos"));
        assert!(!lib.contains(b"not_a_real_eucalyptus_symbol"));
    }

    #[test]
    #[cfg(all(target_os = "linux", not(miri)))]
    fn image_range_holds_the_library_and_not_the_host() {
        let lib = DynLib::open("libm.so.6").expect("libm");
        let range = lib.image_range(b"cos").expect("libm's span");
        // SAFETY: the symbols' addresses are only read as numbers.
        let (cos, sin) = unsafe {
            (
                *lib.lib.get::<*const u8>(b"cos").expect("cos") as usize,
                *lib.lib.get::<*const u8>(b"sin").expect("sin") as usize,
            )
        };
        assert!(
            range.contains(&cos),
            "{range:x?} does not hold cos at {cos:#x}"
        );
        assert!(range.contains(&sin));
        // Code in this test binary, and libc's, lies in other images.
        let here = image_range_holds_the_library_and_not_the_host as fn() as usize;
        assert!(!range.contains(&here));
        assert!(!range.contains(&(libc::malloc as *const () as usize)));
        assert_eq!(lib.image_range(b"not_a_real_eucalyptus_symbol"), None);
    }
}
