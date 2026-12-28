//! Windows Raw Input for the raw input thread: a message-only window registered for the mouse
//! (`RIDEV_INPUTSINK`, so it reads while another window has focus), read in a tight
//! `GetRawInputBuffer` loop woken by `MsgWaitForMultipleObjectsEx`. Raw Input has no per-event
//! time, so each read is stamped with [`now_ns`] (the performance counter) as it is read. The
//! thread joins MMCSS's "Games" task where the service runs.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputBuffer, GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx,
    PeekMessageW, RegisterClassExW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    WM_INPUT, WNDCLASSEXW,
};

use crate::input::{now_ns, DeviceId, RawInputEvent};
use crate::raw_mouse::{decode_raw_mouse, RawSink, RawSource};
use crate::MouseButton;

/// HID usage page and usage of a mouse.
const USAGE_PAGE_GENERIC: u16 = 0x01;
const USAGE_MOUSE: u16 = 0x02;

// The layouts the block walk relies on, as in the x64 SDK.
const _: () = assert!(std::mem::size_of::<RAWINPUTHEADER>() == 24);
const _: () = assert!(std::mem::size_of::<RAWINPUT>() == 48);
const _: () = assert!(std::mem::align_of::<RAWINPUT>() == 8);

/// Bytes of raw input read per `GetRawInputBuffer` call: about a hundred mouse packets.
const BUFFER_BYTES: usize = 8 * 1024;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments are the ones Windows passed to this window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The Raw Input backend: its message-only window and read buffer, on the raw input thread.
pub(crate) struct WindowsRawInput {
    hwnd: HWND,
    /// 8-byte aligned, as `RAWINPUT` blocks are on 64-bit Windows.
    buffer: Vec<u64>,
    /// The thread's MMCSS "Games" task.
    _mmcss: MmcssGames,
}

/// The calling thread's membership of MMCSS's "Games" task, left when dropped. Optional:
/// without the MMCSS service the thread runs at its normal priority. The raw input thread and
/// the pad thread (PLAT-10) both join.
pub(crate) struct MmcssGames(HANDLE);

impl MmcssGames {
    /// Joins "Games" from the calling thread.
    pub(crate) fn join() -> Self {
        let games = wide("Games");
        let mut task = 0u32;
        // SAFETY: a NUL-terminated task name and a valid out pointer; the handle is the calling
        // thread's and is reverted on the same thread when dropped.
        Self(unsafe { AvSetMmThreadCharacteristicsW(games.as_ptr(), &mut task) })
    }
}

impl Drop for MmcssGames {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle `join` got on this thread.
            unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

/// The mouse buttons the system says are down, bit `button as u8`. Like raw input, it names the
/// physical buttons, whatever the player swapped. It may be called from any thread.
pub(crate) fn buttons_down() -> u8 {
    let keys = [
        (VK_LBUTTON, MouseButton::Left),
        (VK_RBUTTON, MouseButton::Right),
        (VK_MBUTTON, MouseButton::Middle),
        (VK_XBUTTON1, MouseButton::Back),
        (VK_XBUTTON2, MouseButton::Forward),
    ];
    let mut down = 0;
    for (key, button) in keys {
        // SAFETY: a plain query by key code. The top bit, the sign, is "down now".
        if unsafe { GetAsyncKeyState(i32::from(key)) } < 0 {
            down |= 1 << button as u8;
        }
    }
    down
}

impl WindowsRawInput {
    /// Creates the window and registers for the mouse. Runs on the raw input thread.
    pub(crate) fn open() -> Result<Self, String> {
        let class = wide("EucalyptusRawInput");
        // SAFETY: plain Win32 calls with valid, NUL-terminated strings and a zeroed class
        // description whose required fields are set.
        unsafe {
            let instance = GetModuleHandleW(null());
            let mut desc: WNDCLASSEXW = std::mem::zeroed();
            desc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            desc.lpfnWndProc = Some(window_proc);
            desc.hInstance = instance;
            desc.lpszClassName = class.as_ptr();
            // A second registration in the process fails with "class exists", which is fine.
            RegisterClassExW(&desc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(format!(
                    "could not create the raw input window: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let device = RAWINPUTDEVICE {
                usUsagePage: USAGE_PAGE_GENERIC,
                usUsage: USAGE_MOUSE,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            };
            if RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32)
                == 0
            {
                let err = std::io::Error::last_os_error();
                DestroyWindow(hwnd);
                return Err(format!("could not register for raw mouse input: {err}"));
            }
            Ok(Self {
                hwnd,
                buffer: vec![0; BUFFER_BYTES / 8],
                _mmcss: MmcssGames::join(),
            })
        }
    }

    /// Reads every queued raw input block into `sink`.
    fn read_buffer(&mut self, sink: &mut RawSink) {
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        loop {
            let mut size = (self.buffer.len() * 8) as u32;
            let data = self.buffer.as_mut_ptr().cast::<RAWINPUT>();
            // SAFETY: `data` points at `size` writable bytes, aligned for `RAWINPUT`.
            let count = unsafe { GetRawInputBuffer(data, &mut size, header) };
            if count == 0 || count == u32::MAX {
                return;
            }
            let t_ns = now_ns();
            let mut block = data.cast::<u8>().cast_const();
            for _ in 0..count {
                // SAFETY: `GetRawInputBuffer` wrote `count` blocks from `data`, each starting
                // where `NEXTRAWINPUTBLOCK` (the size rounded up to 8 bytes) puts it.
                let size = unsafe { decode_block(block, t_ns, sink) };
                // SAFETY: the next block starts `size` rounded up to 8 bytes on, inside what
                // was written.
                block = unsafe { block.add((size + 7) & !7) };
            }
        }
    }

    /// Reads the packet a `WM_INPUT` message names into `sink`.
    fn read_message(&mut self, handle: HRAWINPUT, sink: &mut RawSink) {
        let mut size = (self.buffer.len() * 8) as u32;
        let data = self.buffer.as_mut_ptr().cast::<core::ffi::c_void>();
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        // SAFETY: `data` points at `size` writable bytes, aligned for `RAWINPUT`, and `handle`
        // came from a WM_INPUT message not yet passed on.
        let read = unsafe { GetRawInputData(handle, RID_INPUT, data, &mut size, header) };
        if read == 0 || read == u32::MAX {
            return;
        }
        // SAFETY: `GetRawInputData` wrote one block at `data`.
        unsafe { decode_block(data.cast::<u8>(), now_ns(), sink) };
    }
}

/// Offers the mouse packet in the raw input block at `block`, if it holds one, and returns
/// the block's size.
///
/// # Safety
/// `block` points at a whole raw input block, aligned for `RAWINPUT`.
unsafe fn decode_block(block: *const u8, t_ns: u64, sink: &mut RawSink) -> usize {
    // SAFETY: every block begins with its header.
    let header = unsafe { block.cast::<RAWINPUTHEADER>().read() };
    if header.dwType == RIM_TYPEMOUSE && header.dwSize as usize >= std::mem::size_of::<RAWINPUT>() {
        // SAFETY: the header says this block holds a whole mouse packet.
        let (mouse, buttons) = unsafe {
            let mouse = (*block.cast::<RAWINPUT>()).data.mouse;
            (mouse, mouse.Anonymous.Anonymous)
        };
        decode_raw_mouse(
            mouse.usFlags,
            buttons.usButtonFlags,
            buttons.usButtonData,
            mouse.lLastX,
            mouse.lLastY,
            &mut |kind| {
                sink.offer(RawInputEvent {
                    device: DeviceId::MOUSE,
                    t_ns,
                    kind,
                })
            },
        );
    }
    header.dwSize as usize
}

impl RawSource for WindowsRawInput {
    fn read(&mut self, sink: &mut RawSink, timeout_ms: u32) {
        // MWMO_INPUTAVAILABLE wakes for input already in the queue too, not only for new
        // input, so a packet that came during the last read is not left for the timeout.
        // SAFETY: waiting on no handles, only on this thread's message queue.
        unsafe {
            MsgWaitForMultipleObjectsEx(0, null(), timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        self.read_buffer(sink);
        // Then the whole thread's queue (thread messages too, or MWMO_INPUTAVAILABLE would wake
        // for them at once, forever). A WM_INPUT here came after the buffered read; its packet
        // is read before the message is passed on, which frees it, so none is lost.
        // SAFETY: `msg` is a valid MSG for PeekMessageW to fill, and each message is
        // dispatched once.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_INPUT {
                    self.read_message(msg.lParam as HRAWINPUT, sink);
                }
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for WindowsRawInput {
    fn drop(&mut self) {
        let device = RAWINPUTDEVICE {
            usUsagePage: USAGE_PAGE_GENERIC,
            usUsage: USAGE_MOUSE,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: null_mut(),
        };
        // SAFETY: unregistering and destroying the window this thread created.
        unsafe {
            RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            DestroyWindow(self.hwnd);
        }
    }
}
