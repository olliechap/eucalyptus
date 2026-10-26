//! Linux evdev for the raw input thread: every `/dev/input/event*` device with relative X and Y
//! axes is read as the mouse, with the kernel's own event times on `CLOCK_MONOTONIC`.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::input::{now_ns, DeviceId, RawInputEvent, RawInputKind};
use crate::raw_mouse::{RawSink, RawSource};
use crate::MouseButton;

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_HWHEEL: u16 = 0x06;
const REL_WHEEL: u16 = 0x08;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_SIDE: u16 = 0x113;
const BTN_EXTRA: u16 = 0x114;

/// `struct input_event` on 64-bit Linux: a `timeval`, then type, code and value.
const EVENT_BYTES: usize = std::mem::size_of::<libc::input_event>();

/// Look for newly plugged mice this often.
const RESCAN: Duration = Duration::from_secs(2);

/// `_IOC(dir, 'E', nr, size)`.
const fn eviocg(dir: libc::c_ulong, nr: libc::c_ulong, size: libc::c_ulong) -> libc::c_ulong {
    (dir << 30) | (size << 16) | ((b'E' as libc::c_ulong) << 8) | nr
}
const IOC_WRITE: libc::c_ulong = 1;
const IOC_READ: libc::c_ulong = 2;
/// `EVIOCGBIT(EV_REL, 8)`: which relative axes a device has.
const EVIOCGBIT_REL: libc::c_ulong = eviocg(IOC_READ, 0x20 + EV_REL as libc::c_ulong, 8);
/// `EVIOCSCLOCKID`: the clock event times are on.
const EVIOCSCLOCKID: libc::c_ulong = eviocg(
    IOC_WRITE,
    0xa0,
    std::mem::size_of::<libc::c_int>() as libc::c_ulong,
);

/// Turns one device's evdev events into raw input kinds: relative motion and the wheel add up
/// until each `SYN_REPORT`, and buttons go out as they come, after the motion before them.
#[derive(Default)]
pub(crate) struct EvdevDecoder {
    dx: i32,
    dy: i32,
    wheel: i32,
    hwheel: i32,
}

impl EvdevDecoder {
    pub(crate) fn feed(
        &mut self,
        kind: u16,
        code: u16,
        value: i32,
        out: &mut impl FnMut(RawInputKind),
    ) {
        match (kind, code) {
            (EV_REL, REL_X) => self.dx += value,
            (EV_REL, REL_Y) => self.dy += value,
            (EV_REL, REL_WHEEL) => self.wheel += value,
            (EV_REL, REL_HWHEEL) => self.hwheel += value,
            (EV_KEY, code) => {
                let Some(button) = mouse_button(code) else {
                    return;
                };
                // 2 is autorepeat, which mouse buttons do not have.
                if value > 1 {
                    return;
                }
                self.flush(out);
                out(RawInputKind::MouseButton {
                    button,
                    pressed: value == 1,
                });
            }
            (EV_SYN, SYN_REPORT) => self.flush(out),
            // The kernel's buffer overflowed: what was summed is incomplete.
            (EV_SYN, SYN_DROPPED) => *self = Self::default(),
            _ => {}
        }
    }

    fn flush(&mut self, out: &mut impl FnMut(RawInputKind)) {
        if self.dx != 0 || self.dy != 0 {
            out(RawInputKind::MouseMove {
                dx: self.dx as f32,
                dy: self.dy as f32,
            });
        }
        if self.wheel != 0 || self.hwheel != 0 {
            out(RawInputKind::MouseWheel {
                dx: self.hwheel as f32,
                dy: self.wheel as f32,
            });
        }
        self.dx = 0;
        self.dy = 0;
        self.wheel = 0;
        self.hwheel = 0;
    }
}

fn mouse_button(code: u16) -> Option<MouseButton> {
    Some(match code {
        BTN_LEFT => MouseButton::Left,
        BTN_RIGHT => MouseButton::Right,
        BTN_MIDDLE => MouseButton::Middle,
        BTN_SIDE => MouseButton::Back,
        BTN_EXTRA => MouseButton::Forward,
        _ => return None,
    })
}

struct Device {
    path: PathBuf,
    file: File,
    decoder: EvdevDecoder,
}

/// The evdev backend: the open mice, rescanned for hot-plug.
pub(crate) struct Evdev {
    devices: Vec<Device>,
    dir: Option<PathBuf>,
    last_scan: Instant,
    /// `CLOCK_MONOTONIC` minus [`now_ns`], both in nanoseconds.
    offset_ns: i128,
    buf: Vec<u8>,
}

fn monotonic_ns() -> i128 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    i128::from(ts.tv_sec) * 1_000_000_000 + i128::from(ts.tv_nsec)
}

/// Whether the device at `file` has relative X and Y axes.
fn is_mouse(file: &File) -> bool {
    let mut bits = [0u8; 8];
    // SAFETY: EVIOCGBIT writes at most 8 bytes, the size encoded in the request, into `bits`.
    let n = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGBIT_REL, bits.as_mut_ptr()) };
    n > 0 && bits[0] & (1 << REL_X) != 0 && bits[0] & (1 << REL_Y) != 0
}

impl Evdev {
    /// Opens every mouse under `/dev/input`, or says why none could be read.
    pub(crate) fn open() -> Result<Self, String> {
        let mut evdev = Self::empty(Some(PathBuf::from("/dev/input")));
        let denied = evdev.scan();
        if evdev.devices.is_empty() {
            return Err(if denied > 0 {
                format!(
                    "no permission to read {denied} input device(s) in /dev/input (join the \
                     `input` group); using window events"
                )
            } else {
                "no mouse found in /dev/input; using window events".into()
            });
        }
        Ok(evdev)
    }

    /// Reads already-open event streams (tests feed pipes), with no rescans.
    #[cfg(test)]
    pub(crate) fn from_files(files: Vec<File>) -> Self {
        let mut evdev = Self::empty(None);
        for file in files {
            evdev.devices.push(Device {
                path: PathBuf::new(),
                file,
                decoder: EvdevDecoder::default(),
            });
        }
        evdev.offset_ns = 0;
        evdev
    }

    fn empty(dir: Option<PathBuf>) -> Self {
        Self {
            devices: Vec::new(),
            dir,
            last_scan: Instant::now(),
            offset_ns: monotonic_ns() - i128::from(now_ns()),
            buf: vec![0; EVENT_BYTES * 64],
        }
    }

    /// Opens mice not open yet. Returns how many devices could not be opened for permission.
    fn scan(&mut self) -> usize {
        self.last_scan = Instant::now();
        let Some(dir) = self.dir.clone() else {
            return 0;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return 0;
        };
        let mut denied = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            let is_event = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"));
            if !is_event || self.devices.iter().any(|d| d.path == path) {
                continue;
            }
            match open_device(&path) {
                Ok(file) if is_mouse(&file) => {
                    let clock: libc::c_int = libc::CLOCK_MONOTONIC;
                    // SAFETY: EVIOCSCLOCKID reads one c_int from the pointer.
                    unsafe { libc::ioctl(file.as_raw_fd(), EVIOCSCLOCKID, &clock) };
                    self.devices.push(Device {
                        path,
                        file,
                        decoder: EvdevDecoder::default(),
                    });
                }
                Ok(_) => {}
                Err(err) if err.kind() == ErrorKind::PermissionDenied => denied += 1,
                Err(_) => {}
            }
        }
        denied
    }

    fn event_time(&self, sec: i64, usec: i64) -> u64 {
        let t = i128::from(sec) * 1_000_000_000 + i128::from(usec) * 1_000 - self.offset_ns;
        u64::try_from(t.max(0)).unwrap_or(u64::MAX)
    }
}

fn open_device(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
}

impl RawSource for Evdev {
    fn read(&mut self, sink: &mut RawSink, timeout_ms: u32) {
        if self.dir.is_some() && self.last_scan.elapsed() >= RESCAN {
            self.scan();
        }
        let mut fds: Vec<libc::pollfd> = self
            .devices
            .iter()
            .map(|d| libc::pollfd {
                fd: d.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: `fds` is a valid array of `fds.len()` pollfds for the call.
        let ready = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                timeout_ms.min(i32::MAX as u32) as i32,
            )
        };
        if ready <= 0 {
            return;
        }
        let mut gone = Vec::new();
        for (i, fd) in fds.iter().enumerate() {
            if fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
                && fd.revents & libc::POLLIN == 0
            {
                gone.push(i);
                continue;
            }
            if fd.revents & libc::POLLIN == 0 {
                continue;
            }
            loop {
                let n = match self.devices[i].file.read(&mut self.buf) {
                    Ok(0) => {
                        gone.push(i);
                        break;
                    }
                    Ok(n) => n,
                    Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => {
                        gone.push(i);
                        break;
                    }
                };
                for chunk in self.buf[..n].as_chunks::<EVENT_BYTES>().0 {
                    // SAFETY: `chunk` is `EVENT_BYTES` long, the size of `input_event`, which
                    // is plain data valid for any bytes; the read is unaligned.
                    let ev: libc::input_event =
                        unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast()) };
                    let t_ns = self.event_time(ev.time.tv_sec, ev.time.tv_usec);
                    self.devices[i]
                        .decoder
                        .feed(ev.type_, ev.code, ev.value, &mut |kind| {
                            sink.offer(RawInputEvent {
                                device: DeviceId::MOUSE,
                                t_ns,
                                kind,
                            })
                        });
                }
                if n < self.buf.len() {
                    break;
                }
            }
        }
        // Unplugged devices go; the rescan finds them again if they come back.
        gone.sort_unstable();
        gone.dedup();
        for i in gone.into_iter().rev() {
            self.devices.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io::Write;
    use std::os::fd::FromRawFd;
    use std::sync::Mutex;

    use super::*;
    use crate::raw_mouse::{MouseBackend, RawMouseThread};

    fn decode(events: &[(u16, u16, i32)]) -> Vec<RawInputKind> {
        let mut decoder = EvdevDecoder::default();
        let mut out = Vec::new();
        for &(kind, code, value) in events {
            decoder.feed(kind, code, value, &mut |k| out.push(k));
        }
        out
    }

    #[test]
    fn decoder_sums_motion_per_report_and_keeps_buttons_in_order() {
        let out = decode(&[
            (EV_REL, REL_X, 3),
            (EV_REL, REL_Y, -2),
            (EV_REL, REL_X, 1),
            (EV_KEY, BTN_LEFT, 1),
            (EV_REL, REL_WHEEL, 1),
            (EV_SYN, SYN_REPORT, 0),
            (EV_KEY, BTN_LEFT, 2),
            (EV_KEY, BTN_SIDE, 0),
            (EV_REL, REL_X, 5),
            (EV_SYN, SYN_DROPPED, 0),
            (EV_SYN, SYN_REPORT, 0),
        ]);
        assert_eq!(
            out,
            [
                RawInputKind::MouseMove { dx: 4.0, dy: -2.0 },
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed: true
                },
                RawInputKind::MouseWheel { dx: 0.0, dy: 1.0 },
                RawInputKind::MouseButton {
                    button: MouseButton::Back,
                    pressed: false
                },
            ]
        );
    }

    fn event_bytes(sec: i64, usec: i64, kind: u16, code: u16, value: i32) -> Vec<u8> {
        let ev = libc::input_event {
            time: libc::timeval {
                tv_sec: sec,
                tv_usec: usec,
            },
            type_: kind,
            code,
            value,
        };
        // SAFETY: `input_event` is plain data; viewing it as bytes is sound.
        unsafe {
            std::slice::from_raw_parts((&ev as *const libc::input_event).cast::<u8>(), EVENT_BYTES)
        }
        .to_vec()
    }

    #[test]
    fn evdev_reads_a_stream_on_the_raw_thread_with_its_event_times() {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors pipe2 returns.
        assert_eq!(
            unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) },
            0
        );
        // SAFETY: pipe2 returned two fresh descriptors that nothing else owns.
        let (reader, mut writer) =
            unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        let reader = Mutex::new(Some(reader));
        let mut thread = RawMouseThread::spawn_with(
            MouseBackend::Test,
            64,
            Box::new(move || {
                let file = reader.lock().unwrap().take().unwrap();
                Ok(Box::new(Evdev::from_files(vec![file])) as Box<dyn RawSource>)
            }),
        )
        .unwrap();
        thread.set_active(true);
        let mut bytes = Vec::new();
        bytes.extend(event_bytes(5, 250, EV_REL, REL_X, 7));
        bytes.extend(event_bytes(5, 250, EV_SYN, SYN_REPORT, 0));
        bytes.extend(event_bytes(5, 1_250, EV_KEY, BTN_RIGHT, 1));
        bytes.extend(event_bytes(5, 1_250, EV_SYN, SYN_REPORT, 0));
        writer.write_all(&bytes).unwrap();
        let mut got = VecDeque::new();
        for _ in 0..2000 {
            got.extend(thread.pop());
            if got.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let got: Vec<_> = got.into_iter().collect();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].t_ns, 5_000_250_000);
        assert_eq!(got[0].kind, RawInputKind::MouseMove { dx: 7.0, dy: 0.0 });
        assert_eq!(got[1].t_ns, 5_001_250_000);
        assert_eq!(
            got[1].kind,
            RawInputKind::MouseButton {
                button: MouseButton::Right,
                pressed: true
            }
        );
    }

    #[test]
    fn ioctl_numbers_match_the_kernel_headers() {
        // From <linux/input.h> on x86_64: EVIOCGBIT(EV_REL, 8) and EVIOCSCLOCKID.
        assert_eq!(EVIOCGBIT_REL, 0x8008_4522);
        assert_eq!(EVIOCSCLOCKID, 0x4004_45a0);
        assert_eq!(EVENT_BYTES, 24);
    }
}
