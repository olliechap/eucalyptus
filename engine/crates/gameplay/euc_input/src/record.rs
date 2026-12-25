//! Recording and replay of raw input, for tests, bots and repro bundles.
//!
//! A recording keeps every sample's timestamp, hot-plug events and raw events exactly (float
//! bits included), so replaying it through the same contexts reproduces every action state.
//! The `.mrec` encoding here is the raw-event stream; `InputFrame` streams use the same header
//! and are in `frame_record`.

use euc_platform::{
    DeviceEvent, DeviceId, DeviceInfo, DeviceKind, InputEvent, KeyCode, MouseButton, PadAxis,
    PadButton, RawInputEvent, RawInputKind, TouchPhase,
};

use crate::map::{ActionMap, PlayerSlot};
use crate::InputError;

/// One sample: what the device side delivered before the map evaluated at `now_ns`.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedSample {
    pub now_ns: u64,
    pub devices: Vec<DeviceEvent>,
    pub events: Vec<RawInputEvent>,
}

/// A finished recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputRecording {
    pub seed: u64,
    pub start_tick: u64,
    pub samples: Vec<RecordedSample>,
}

/// Records samples. The phase 1 API ([`InputRecorder::record`], [`InputRecorder::replay`])
/// keeps untimed slices; [`InputRecorder::start`] records timestamped raw samples.
#[derive(Clone, Debug, Default)]
pub struct InputRecorder {
    samples: Vec<Vec<InputEvent>>,
    raw: Option<InputRecording>,
}

impl InputRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Phase 1: keeps one untimed slice.
    pub fn record(&mut self, events: &[InputEvent]) {
        self.samples.push(events.to_vec());
    }

    /// Phase 1: the untimed slices.
    pub fn samples(&self) -> &[Vec<InputEvent>] {
        &self.samples
    }

    /// Phase 1: feeds the untimed slices to a map, `dt` apart.
    pub fn replay(&self, map: &mut ActionMap, player: PlayerSlot, dt: f32) {
        for sample in &self.samples {
            map.sample(player, sample, dt);
        }
    }

    /// Starts a raw recording.
    pub fn start(&mut self, seed: u64, start_tick: u64) {
        self.raw = Some(InputRecording {
            seed,
            start_tick,
            samples: Vec::new(),
        });
    }

    pub fn is_recording(&self) -> bool {
        self.raw.is_some()
    }

    /// Adds a sample to the raw recording, if one is running.
    pub fn record_sample(
        &mut self,
        now_ns: u64,
        devices: &[DeviceEvent],
        events: &[RawInputEvent],
    ) {
        if let Some(recording) = &mut self.raw {
            recording.samples.push(RecordedSample {
                now_ns,
                devices: devices.to_vec(),
                events: events.to_vec(),
            });
        }
    }

    /// Ends the raw recording.
    pub fn stop(&mut self) -> Option<InputRecording> {
        self.raw.take()
    }
}

const MAGIC: &[u8; 4] = b"MREC";
/// The `.mrec` version this crate writes for raw streams. Version 3 (PLAT-10) stores a device's
/// flags in one byte, adding `motion` and `handheld`; versions 1 and 2 still read, with both new
/// flags false. Version 2 is also the frame recording version (`MREC_FRAMES_VERSION`).
pub const MREC_VERSION: u16 = 3;
const FLAG_RAW: u16 = 1;

/// A version 3 device record's flag bits. Any other bit is malformed.
const DEVICE_VIRTUAL: u8 = 1;
const DEVICE_RUMBLE: u8 = 1 << 1;
const DEVICE_MOTION: u8 = 1 << 2;
const DEVICE_HANDHELD: u8 = 1 << 3;

impl InputRecording {
    /// Encodes the recording as `.mrec` bytes. The same recording always gives the same bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(MAGIC);
        w.extend_from_slice(&MREC_VERSION.to_le_bytes());
        w.extend_from_slice(&FLAG_RAW.to_le_bytes());
        // No input schema yet: net actions and their hash arrive with the wire codec.
        w.extend_from_slice(&0u64.to_le_bytes());
        w.extend_from_slice(&self.seed.to_le_bytes());
        w.extend_from_slice(&self.start_tick.to_le_bytes());
        w.push(0);
        w.extend_from_slice(&(self.samples.len() as u32).to_le_bytes());
        for sample in &self.samples {
            w.extend_from_slice(&sample.now_ns.to_le_bytes());
            w.extend_from_slice(&(sample.devices.len() as u32).to_le_bytes());
            for device in &sample.devices {
                write_device(&mut w, device);
            }
            w.extend_from_slice(&(sample.events.len() as u32).to_le_bytes());
            for event in &sample.events {
                write_event(&mut w, event);
            }
        }
        w
    }

    /// Decodes `.mrec` bytes. Truncated or unknown data is an error, never a panic.
    pub fn decode(bytes: &[u8]) -> Result<Self, InputError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(InputError::Malformed("not an .mrec file".into()));
        }
        let version = r.u16()?;
        // Version 2 files hold `InputFrame` streams (`InputFrameRecording`); a raw stream in
        // any version reads here.
        if !(1..=MREC_VERSION).contains(&version) {
            return Err(InputError::Malformed(format!("version {version}")));
        }
        let flags = r.u16()?;
        if flags & FLAG_RAW == 0 {
            return Err(InputError::Malformed("no raw event stream".into()));
        }
        let _schema = r.u64()?;
        let seed = r.u64()?;
        let start_tick = r.u64()?;
        let _players = r.u8()?;
        let count = r.u32()?;
        let mut samples = Vec::new();
        for _ in 0..count {
            let now_ns = r.u64()?;
            let device_count = r.u32()?;
            let mut devices = Vec::new();
            for _ in 0..device_count {
                devices.push(read_device(&mut r, version)?);
            }
            let event_count = r.u32()?;
            let mut events = Vec::new();
            for _ in 0..event_count {
                events.push(read_event(&mut r)?);
            }
            samples.push(RecordedSample {
                now_ns,
                devices,
                events,
            });
        }
        if r.at != bytes.len() {
            return Err(InputError::Malformed("trailing bytes".into()));
        }
        Ok(Self {
            seed,
            start_tick,
            samples,
        })
    }
}

fn kind_code(kind: DeviceKind) -> u8 {
    match kind {
        DeviceKind::Keyboard => 0,
        DeviceKind::Mouse => 1,
        DeviceKind::Gamepad => 2,
    }
}

fn write_device(w: &mut Vec<u8>, event: &DeviceEvent) {
    match event {
        DeviceEvent::Added(info) => {
            w.push(0);
            w.extend_from_slice(&info.id.0.to_le_bytes());
            w.push(kind_code(info.kind));
            let mut flags = 0;
            for (on, bit) in [
                (info.virtual_device, DEVICE_VIRTUAL),
                (info.rumble, DEVICE_RUMBLE),
                (info.motion, DEVICE_MOTION),
                (info.handheld, DEVICE_HANDHELD),
            ] {
                if on {
                    flags |= bit;
                }
            }
            w.push(flags);
            let name = info.name.as_bytes();
            let len = name.len().min(usize::from(u16::MAX));
            w.extend_from_slice(&(len as u16).to_le_bytes());
            w.extend_from_slice(&name[..len]);
        }
        DeviceEvent::Removed(id) => {
            w.push(1);
            w.extend_from_slice(&id.0.to_le_bytes());
        }
    }
}

fn read_device(r: &mut Reader, version: u16) -> Result<DeviceEvent, InputError> {
    let tag = r.u8()?;
    let id = DeviceId(r.u32()?);
    match tag {
        0 => {
            let kind = match r.u8()? {
                0 => DeviceKind::Keyboard,
                1 => DeviceKind::Mouse,
                2 => DeviceKind::Gamepad,
                other => return Err(InputError::Malformed(format!("device kind {other}"))),
            };
            let flags = if version >= 3 {
                let flags = r.u8()?;
                if flags & !(DEVICE_VIRTUAL | DEVICE_RUMBLE | DEVICE_MOTION | DEVICE_HANDHELD) != 0
                {
                    return Err(InputError::Malformed(format!("device flags {flags:#04x}")));
                }
                flags
            } else {
                // Versions 1 and 2: a byte each for virtual and rumble.
                let virtual_device = r.u8()? != 0;
                let rumble = r.u8()? != 0;
                (u8::from(virtual_device) * DEVICE_VIRTUAL) | (u8::from(rumble) * DEVICE_RUMBLE)
            };
            let len = usize::from(r.u16()?);
            let name = String::from_utf8(r.take(len)?.to_vec())
                .map_err(|_| InputError::Malformed("device name".into()))?;
            Ok(DeviceEvent::Added(DeviceInfo {
                id,
                // Not in the file: the name tells most makes, and only pictures follow it.
                make: euc_platform::PadMake::from_name(&name),
                name,
                kind,
                virtual_device: flags & DEVICE_VIRTUAL != 0,
                rumble: flags & DEVICE_RUMBLE != 0,
                motion: flags & DEVICE_MOTION != 0,
                handheld: flags & DEVICE_HANDHELD != 0,
            }))
        }
        1 => Ok(DeviceEvent::Removed(id)),
        other => Err(InputError::Malformed(format!("device event {other}"))),
    }
}

fn index_of<T: PartialEq + Copy>(all: &[T], item: T) -> u16 {
    all.iter()
        .position(|x| *x == item)
        .map(|i| i as u16)
        .unwrap_or(u16::MAX)
}

fn write_event(w: &mut Vec<u8>, event: &RawInputEvent) {
    w.extend_from_slice(&event.device.0.to_le_bytes());
    w.extend_from_slice(&event.t_ns.to_le_bytes());
    let f = |w: &mut Vec<u8>, v: f32| w.extend_from_slice(&v.to_bits().to_le_bytes());
    match event.kind {
        RawInputKind::Key {
            key,
            pressed,
            repeat,
        } => {
            w.push(0);
            w.extend_from_slice(&index_of(KeyCode::ALL, key).to_le_bytes());
            w.push(u8::from(pressed));
            w.push(u8::from(repeat));
        }
        RawInputKind::MouseMove { dx, dy } => {
            w.push(1);
            f(w, dx);
            f(w, dy);
        }
        RawInputKind::MousePosition { x, y } => {
            w.push(2);
            f(w, x);
            f(w, y);
        }
        RawInputKind::MouseButton { button, pressed } => {
            w.push(3);
            w.push(index_of(&MouseButton::ALL, button) as u8);
            w.push(u8::from(pressed));
        }
        RawInputKind::MouseWheel { dx, dy } => {
            w.push(4);
            f(w, dx);
            f(w, dy);
        }
        RawInputKind::PadButton { button, pressed } => {
            w.push(5);
            w.push(index_of(&PadButton::ALL, button) as u8);
            w.push(u8::from(pressed));
        }
        RawInputKind::PadAxis { axis, value } => {
            w.push(6);
            w.push(index_of(&PadAxis::ALL, axis) as u8);
            f(w, value);
        }
        RawInputKind::Char(c) => {
            w.push(7);
            w.extend_from_slice(&u32::from(c).to_le_bytes());
        }
        // The id names a string in the live `RawInput`'s side ring, not in the recording.
        RawInputKind::ImePreedit { id } => {
            w.push(8);
            w.extend_from_slice(&id.to_le_bytes());
        }
        RawInputKind::ImeCommit { id } => {
            w.push(9);
            w.extend_from_slice(&id.to_le_bytes());
        }
        RawInputKind::PadMotion { gyro, accel } => {
            w.push(10);
            for v in gyro.into_iter().chain(accel) {
                f(w, v);
            }
        }
        RawInputKind::Touch {
            id,
            phase,
            x,
            y,
            primary,
        } => {
            w.push(11);
            w.extend_from_slice(&id.to_le_bytes());
            w.push(index_of(&TOUCH_PHASES, phase) as u8);
            f(w, x);
            f(w, y);
            w.push(u8::from(primary));
        }
    }
}

/// A touch's phases, by their index in a recording.
const TOUCH_PHASES: [TouchPhase; 4] = [
    TouchPhase::Started,
    TouchPhase::Moved,
    TouchPhase::Ended,
    TouchPhase::Cancelled,
];

fn pick<T: Copy>(all: &[T], index: usize, what: &str) -> Result<T, InputError> {
    all.get(index)
        .copied()
        .ok_or_else(|| InputError::Malformed(format!("{what} index {index}")))
}

fn read_event(r: &mut Reader) -> Result<RawInputEvent, InputError> {
    let device = DeviceId(r.u32()?);
    let t_ns = r.u64()?;
    let kind = match r.u8()? {
        0 => {
            let index = r.u16()?;
            let key = if index == u16::MAX {
                KeyCode::Unknown
            } else {
                pick(KeyCode::ALL, usize::from(index), "key")?
            };
            RawInputKind::Key {
                key,
                pressed: r.u8()? != 0,
                repeat: r.u8()? != 0,
            }
        }
        1 => RawInputKind::MouseMove {
            dx: r.f32()?,
            dy: r.f32()?,
        },
        2 => RawInputKind::MousePosition {
            x: r.f32()?,
            y: r.f32()?,
        },
        3 => RawInputKind::MouseButton {
            button: pick(&MouseButton::ALL, usize::from(r.u8()?), "mouse button")?,
            pressed: r.u8()? != 0,
        },
        4 => RawInputKind::MouseWheel {
            dx: r.f32()?,
            dy: r.f32()?,
        },
        5 => RawInputKind::PadButton {
            button: pick(&PadButton::ALL, usize::from(r.u8()?), "pad button")?,
            pressed: r.u8()? != 0,
        },
        6 => RawInputKind::PadAxis {
            axis: pick(&PadAxis::ALL, usize::from(r.u8()?), "pad axis")?,
            value: r.f32()?,
        },
        7 => {
            let code = r.u32()?;
            RawInputKind::Char(
                char::from_u32(code)
                    .ok_or_else(|| InputError::Malformed(format!("character {code:#x}")))?,
            )
        }
        8 => RawInputKind::ImePreedit { id: r.u32()? },
        9 => RawInputKind::ImeCommit { id: r.u32()? },
        10 => RawInputKind::PadMotion {
            gyro: [r.f32()?, r.f32()?, r.f32()?],
            accel: [r.f32()?, r.f32()?, r.f32()?],
        },
        11 => RawInputKind::Touch {
            id: r.u64()?,
            phase: pick(&TOUCH_PHASES, usize::from(r.u8()?), "touch phase")?,
            x: r.f32()?,
            y: r.f32()?,
            primary: r.u8()? != 0,
        },
        other => return Err(InputError::Malformed(format!("event kind {other}"))),
    };
    Ok(RawInputEvent { device, t_ns, kind })
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], InputError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| InputError::Malformed("truncated".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], InputError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, InputError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, InputError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, InputError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, InputError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, InputError> {
        Ok(f32::from_bits(self.u32()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mrec_round_trips_every_event_kind_and_rejects_garbage() {
        let events = vec![
            RawInputEvent {
                device: DeviceId::KEYBOARD,
                t_ns: 10,
                kind: RawInputKind::Key {
                    key: KeyCode::W,
                    pressed: true,
                    repeat: false,
                },
            },
            RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: 11,
                kind: RawInputKind::MouseMove { dx: 0.1, dy: -3.5 },
            },
            RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: 12,
                kind: RawInputKind::MousePosition { x: 4.0, y: 5.0 },
            },
            RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: 13,
                kind: RawInputKind::MouseButton {
                    button: MouseButton::Forward,
                    pressed: false,
                },
            },
            RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: 14,
                kind: RawInputKind::MouseWheel { dx: 0.0, dy: 1.0 },
            },
            RawInputEvent {
                device: DeviceId(2),
                t_ns: 15,
                kind: RawInputKind::PadButton {
                    button: PadButton::DPadLeft,
                    pressed: true,
                },
            },
            RawInputEvent {
                device: DeviceId(2),
                t_ns: 16,
                kind: RawInputKind::PadAxis {
                    axis: PadAxis::RightTrigger,
                    value: 0.123_456_79,
                },
            },
            RawInputEvent {
                device: DeviceId(2),
                t_ns: 17,
                kind: RawInputKind::PadMotion {
                    gyro: [0.1, -0.25, 3.0],
                    accel: [0.5, 9.81, -1.5],
                },
            },
            RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: 18,
                kind: RawInputKind::Touch {
                    id: 1 << 40,
                    phase: TouchPhase::Moved,
                    x: 3.5,
                    y: 600.25,
                    primary: true,
                },
            },
        ];
        let recording = InputRecording {
            seed: 7,
            start_tick: 3,
            samples: vec![RecordedSample {
                now_ns: 20,
                devices: vec![
                    DeviceEvent::Added(DeviceInfo {
                        id: DeviceId(2),
                        name: "Pad ü".into(),
                        kind: DeviceKind::Gamepad,
                        virtual_device: true,
                        rumble: true,
                        motion: false,
                        handheld: false,
                        make: euc_platform::PadMake::default(),
                    }),
                    DeviceEvent::Removed(DeviceId(9)),
                ],
                events,
            }],
        };
        let bytes = recording.encode();
        let back = InputRecording::decode(&bytes).unwrap();
        assert_eq!(back, recording);
        assert_eq!(back.encode(), bytes);
        for cut in [0, 3, 10, bytes.len() - 1] {
            assert!(InputRecording::decode(&bytes[..cut]).is_err());
        }
        let mut bad = bytes.clone();
        bad[4] = 9;
        assert!(InputRecording::decode(&bad).is_err());
    }

    fn one_device(info: DeviceInfo) -> InputRecording {
        InputRecording {
            seed: 1,
            start_tick: 0,
            samples: vec![RecordedSample {
                now_ns: 5,
                devices: vec![DeviceEvent::Added(info)],
                events: Vec::new(),
            }],
        }
    }

    #[test]
    fn version_3_round_trips_the_device_flags() {
        for bits in 0u8..16 {
            let info = DeviceInfo {
                id: DeviceId(4),
                name: "Steam Deck".into(),
                kind: DeviceKind::Gamepad,
                virtual_device: bits & 1 != 0,
                rumble: bits & 2 != 0,
                motion: bits & 4 != 0,
                handheld: bits & 8 != 0,
                make: euc_platform::PadMake::Steam,
            };
            let recording = one_device(info);
            let bytes = recording.encode();
            assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 3);
            assert_eq!(InputRecording::decode(&bytes).unwrap(), recording);
        }
        // An unknown flag bit is malformed: the flags byte follows the tag, id and kind.
        let bytes = one_device(DeviceInfo {
            id: DeviceId(4),
            name: String::new(),
            kind: DeviceKind::Gamepad,
            virtual_device: false,
            rumble: false,
            motion: false,
            handheld: false,
            make: euc_platform::PadMake::default(),
        })
        .encode();
        let flags_at = 4 + 2 + 2 + 8 + 8 + 8 + 1 + 4 + 8 + 4 + 1 + 4 + 1;
        assert_eq!(bytes[flags_at], 0);
        let mut bad = bytes.clone();
        bad[flags_at] = 0x10;
        assert!(InputRecording::decode(&bad).is_err());
    }

    #[test]
    fn old_recordings_read_without_the_flags() {
        // Version 1 and version 2 raw files, built byte by byte: a device record has a byte each
        // for virtual and rumble.
        for version in [1u16, 2] {
            let mut b = Vec::new();
            b.extend_from_slice(b"MREC");
            b.extend_from_slice(&version.to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes()); // raw stream
            b.extend_from_slice(&0u64.to_le_bytes()); // schema
            b.extend_from_slice(&1u64.to_le_bytes()); // seed
            b.extend_from_slice(&0u64.to_le_bytes()); // start tick
            b.push(0); // players
            b.extend_from_slice(&1u32.to_le_bytes()); // samples
            b.extend_from_slice(&5u64.to_le_bytes()); // now_ns
            b.extend_from_slice(&1u32.to_le_bytes()); // devices
            b.push(0); // added
            b.extend_from_slice(&4u32.to_le_bytes());
            b.push(2); // gamepad
            b.push(1); // virtual
            b.push(1); // rumble
            b.extend_from_slice(&3u16.to_le_bytes());
            b.extend_from_slice(b"Pad");
            b.extend_from_slice(&0u32.to_le_bytes()); // events
            let back = InputRecording::decode(&b).unwrap();
            assert_eq!(
                back,
                one_device(DeviceInfo {
                    id: DeviceId(4),
                    name: "Pad".into(),
                    kind: DeviceKind::Gamepad,
                    virtual_device: true,
                    rumble: true,
                    motion: false,
                    handheld: false,
                    make: euc_platform::PadMake::default(),
                }),
                "version {version}"
            );
        }
    }
}
