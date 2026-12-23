//! `InputFrame`: everything simulation needs from one player for one tick, and its bit-packed
//! wire codec.
//!
//! A frame carries the tick, a bit per net button, up to three press and release edges with
//! sub-tick times, quantised axes, absolute view angles, the aim-assist contribution, the
//! device kind and flags. [`InputFrame::write`] delta-codes against the previous frame (or a
//! zero frame), so a typical frame is about 6 bytes. [`InputFrame::write_redundant`] packs the
//! newest frame with the ones before it, for netcode's redundancy; netcode owns the history
//! and how many frames to send.
//!
//! The layout follows the input spec's wire table:
//!
//! | Field | Bits |
//! |---|---|
//! | tick delta | 2 (1 to 3), or 0 then a varint |
//! | buttons | 1 changed flag + N if changed |
//! | edges | 2 count + count x (6 button + 1 pressed + 8 sub-tick) |
//! | axes | per axis 1 changed flag + its bits if changed |
//! | view | 16 yaw (wrapping) + 15 pitch, absolute |
//! | aim assist | 1 flag; if set 2 x 10 + 1 target flag; with a target, 1 bit "the reference frame's" (the frame this one is coded against) or 0 then the net id as a varint, in its shortest form |
//! | device kind and flags | 2 + 4 |
//!
//! The target is the held target's net id (version 3; an index into the client's candidate list
//! before), so the server matches it in its own list whatever order the game gives it there. A
//! frame holding the target its previous frame named spends 2 bits on it; a new one up to 127
//! spends 10, and the widest net id 42.
//!
//! Device kind 3 is a gamepad whose view came from its gyro ([`InputFrameFlags::GYRO_LOOK`]):
//! the four wire flags stay as they were, and frames without gyro look keep their bytes.

use euc_math::bits::{unzigzag, zigzag};
use euc_math::quant::{dequantize_f32, quantize_f32};
use euc_math::{BitError, BitReader, BitWriter};
use euc_platform::DeviceKind;

use crate::InputError;

/// The most net buttons a schema holds (one `u64`).
pub const MAX_NET_BUTTONS: usize = 64;
/// The most edges one frame carries on the wire; further edges spill into the next frame.
pub const MAX_EDGES_PER_FRAME: usize = 3;
/// The most net axes a schema holds.
pub const MAX_NET_AXES: usize = 16;
/// Buttons a schema may mark as taps ([`InputSchema::with_taps`]), each with a 4-bit press
/// counter on the wire (NETC-33).
pub const MAX_TAP_BUTTONS: usize = 16;
/// The most frames [`InputFrame::write_redundant`] packs.
pub const MAX_REDUNDANT_FRAMES: usize = 15;
/// Aim assist per tick is clamped to this many radians on each angle.
pub const AIM_ASSIST_MAX_RAD: f32 = 0.05;
/// Bumped on any change to the wire layout; part of every schema hash. 2: gyro look as device
/// kind 3; 3: the aim-assist target as a net id (ACHT-21).
pub const INPUT_FRAME_VERSION: u16 = 3;
/// The name the input schema takes in a transport channel layout (INPUT-09): netcode adds
/// `ChannelLayoutBuilder::schema(INPUT_SCHEMA_NAME, schema.hash())` to both ends, so a client
/// whose actions differ from the server's is refused at connect with `LayoutMismatch`.
pub const INPUT_SCHEMA_NAME: &str = "euc.input";

/// Where in its tick an edge happened, in 1/255ths of the tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubTick(pub u8);

impl SubTick {
    /// `((t_event - t_tick_start) / tick_dt) * 255`, clamped to the tick.
    pub fn from_times(t_event_ns: u64, t_tick_start_ns: u64, tick_dt_ns: u64) -> Self {
        if tick_dt_ns == 0 {
            return Self(0);
        }
        let into = t_event_ns.saturating_sub(t_tick_start_ns).min(tick_dt_ns);
        Self(((u128::from(into) * 255 + u128::from(tick_dt_ns) / 2) / u128::from(tick_dt_ns)) as u8)
    }

    /// The position in the tick, 0.0 to 1.0.
    pub fn fraction(self) -> f32 {
        f32::from(self.0) / 255.0
    }
}

/// One net axis: its name and its bits on the wire (2 to 16). Values are in `[-1, 1]`; zero is
/// exact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisDesc {
    pub name: String,
    pub bits: u8,
}

/// The game's net buttons and axes, in order. Both ends of a connection must agree, which
/// netcode checks with [`InputSchema::hash`] at connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSchema {
    buttons: Vec<String>,
    axes: Vec<AxisDesc>,
    /// A bit per button marked a tap (NETC-33); 0 for none.
    taps: u64,
    hash: u64,
}

impl InputSchema {
    /// A schema of up to 64 buttons and 16 axes of 2 to 16 bits each.
    pub fn new(buttons: &[&str], axes: &[(&str, u8)]) -> Result<Self, InputError> {
        if buttons.len() > MAX_NET_BUTTONS {
            return Err(InputError::Encode(format!(
                "{} net buttons; at most {MAX_NET_BUTTONS}",
                buttons.len()
            )));
        }
        if axes.len() > MAX_NET_AXES {
            return Err(InputError::Encode(format!(
                "{} net axes; at most {MAX_NET_AXES}",
                axes.len()
            )));
        }
        // Names are hashed with a NUL after each, so a NUL inside one could make two schemas
        // with different meanings hash alike; empty and repeated names are refused too
        // (INPUT-16).
        check_names("button", buttons.iter().copied())?;
        check_names("axis", axes.iter().map(|(name, _)| *name))?;
        if let Some((name, bits)) = axes.iter().find(|(_, b)| !(2..=16).contains(b)) {
            return Err(InputError::Encode(format!(
                "axis {name} has {bits} bits; use 2 to 16"
            )));
        }
        let mut hash = Fnv::new();
        hash.write(&INPUT_FRAME_VERSION.to_le_bytes());
        hash.write(&(buttons.len() as u32).to_le_bytes());
        for b in buttons {
            hash.write(b.as_bytes());
            hash.write(&[0]);
        }
        hash.write(&(axes.len() as u32).to_le_bytes());
        for (name, bits) in axes {
            hash.write(name.as_bytes());
            hash.write(&[0, *bits]);
        }
        Ok(Self {
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            axes: axes
                .iter()
                .map(|(name, bits)| AxisDesc {
                    name: name.to_string(),
                    bits: *bits,
                })
                .collect(),
            taps: 0,
            hash: hash.0,
        })
    }

    /// The schema with these buttons marked taps (NETC-33): each frame carries a 4-bit
    /// wrapping count of their presses, so a press made while the server ran the client's
    /// ticks on synthesised frames is applied when real input returns. At most
    /// [`MAX_TAP_BUTTONS`]. A schema with no taps writes the same frames and has the same hash
    /// as before; marking taps changes the hash, so both ends must agree.
    pub fn with_taps(mut self, names: &[&str]) -> Result<Self, InputError> {
        let mut taps = 0u64;
        for name in names {
            let index = self
                .button_index(name)
                .ok_or_else(|| InputError::Encode(format!("tap {name} is not a button")))?;
            taps |= 1u64 << index;
        }
        if taps.count_ones() as usize > MAX_TAP_BUTTONS {
            return Err(InputError::Encode(format!(
                "{} taps; at most {MAX_TAP_BUTTONS}",
                taps.count_ones()
            )));
        }
        if taps != 0 {
            let mut hash = Fnv(self.hash);
            hash.write(b"taps\0");
            hash.write(&taps.to_le_bytes());
            self.hash = hash.0;
        }
        self.taps = taps;
        Ok(self)
    }

    /// The buttons marked taps, a bit each.
    pub fn tap_mask(&self) -> u64 {
        self.taps
    }

    pub fn buttons(&self) -> &[String] {
        &self.buttons
    }

    pub fn axes(&self) -> &[AxisDesc] {
        &self.axes
    }

    /// The schema's identity: version, names and bit widths. Stable across builds.
    pub fn hash(&self) -> u64 {
        self.hash
    }

    pub fn button_index(&self, name: &str) -> Option<u8> {
        self.buttons.iter().position(|b| b == name).map(|i| i as u8)
    }

    pub fn axis_index(&self, name: &str) -> Option<usize> {
        self.axes.iter().position(|a| a.name == name)
    }

    fn button_mask(&self) -> u64 {
        if self.buttons.len() >= 64 {
            u64::MAX
        } else {
            (1u64 << self.buttons.len()) - 1
        }
    }
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }
}

/// A press or release of a net button inside a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionEdge {
    /// Index into the schema's buttons.
    pub button: u8,
    pub pressed: bool,
    pub sub_tick: SubTick,
}

/// Absolute view angles in radians, as gameplay reads them: yaw 0 looks along -Z and grows to
/// the left (a turn about +Y, so +X is at -pi/2), and positive pitch looks up. Yaw wraps; pitch
/// is clamped to +-pi/2.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewAngles {
    pub yaw: f32,
    pub pitch: f32,
}

/// What aim assist added this tick, kept apart from the player's own look so the server can
/// audit it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AimAssistDelta {
    pub yaw: f32,
    pub pitch: f32,
    /// The net id ([`crate::AimTarget::net_id`]) of the target assist held this tick, if any.
    /// A net id, not an index, so the server finds it in its own list in any order.
    pub target: Option<u32>,
}

impl AimAssistDelta {
    fn is_zero(&self) -> bool {
        self.yaw == 0.0 && self.pitch == 0.0 && self.target.is_none()
    }
}

/// Frame flags: four on the wire, and [`Self::GYRO_LOOK`] in the device kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InputFrameFlags(pub u8);

impl InputFrameFlags {
    /// Replayed from a recording.
    pub const RECORDED: u8 = 1;
    /// Produced by a bot.
    pub const BOT: u8 = 2;
    /// A hold assist (toggle or repeated presses) held a net button during this frame.
    pub const ACCESSIBILITY_TOGGLE: u8 = 4;
    /// Made up by the server for a tick whose input never arrived.
    pub const SYNTHESIZED: u8 = 8;
    /// The view came from a gamepad's gyro ([`crate::LookSource::Gyro`]), not its stick: the
    /// server holds it to no stick turn rate. Only on a `Gamepad` frame; it travels as device
    /// kind 3.
    pub const GYRO_LOOK: u8 = 16;

    pub fn contains(self, flag: u8) -> bool {
        self.0 & flag == flag
    }
}

/// Everything simulation needs from one player for one tick.
#[derive(Clone, Debug, PartialEq)]
pub struct InputFrame {
    pub tick: u64,
    /// A bit per net button, in schema order.
    pub buttons: u64,
    /// Edges this tick, oldest first; at most [`MAX_EDGES_PER_FRAME`] go on the wire.
    pub edges: Vec<ActionEdge>,
    /// One value in `[-1, 1]` per schema axis.
    pub axes: Vec<f32>,
    pub view: ViewAngles,
    pub aim_assist: AimAssistDelta,
    pub device_kind: DeviceKind,
    pub flags: InputFrameFlags,
    /// A 4-bit wrapping press count per tap button of the schema, in button order, the
    /// lowest nibble first (NETC-33; [`InputFrame::count_taps`]). 0 for a schema with none.
    pub tap_counts: u64,
}

/// The nibbles `tap_counts` uses for `taps` tap buttons.
fn tap_bits(taps: u64) -> u32 {
    taps.count_ones() * 4
}

/// The mask of the nibbles in use.
fn tap_counts_mask(taps: u64) -> u64 {
    let bits = tap_bits(taps);
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

impl InputFrame {
    /// An empty frame for `tick` with `axes` zeroed axes.
    pub fn new(tick: u64, axes: usize) -> Self {
        Self {
            tick,
            buttons: 0,
            edges: Vec::new(),
            axes: vec![0.0; axes],
            view: ViewAngles::default(),
            aim_assist: AimAssistDelta::default(),
            device_kind: DeviceKind::Keyboard,
            flags: InputFrameFlags::default(),
            tap_counts: 0,
        }
    }

    /// Sets this frame's tap counts (NETC-33) from `prev`'s, the frame before it: each tap
    /// button's count grows by its pressed edges this frame or, with no edge for it, by one
    /// where it is down here and was up in `prev`. Wraps at 16.
    pub fn count_taps(&mut self, prev: Option<&InputFrame>, taps: u64) {
        let mut out = 0u64;
        let mut nibble = 0;
        for button in 0..64u8 {
            if taps & (1u64 << button) == 0 {
                continue;
            }
            let before = prev.map_or(0, |p| (p.tap_counts >> nibble) & 0xf);
            let edges = self.edges.iter().filter(|e| e.button == button).count();
            let presses = if edges > 0 {
                self.edges
                    .iter()
                    .filter(|e| e.button == button && e.pressed)
                    .count() as u64
            } else {
                u64::from(self.button(button) && !prev.is_some_and(|p| p.button(button)))
            };
            out |= ((before + presses) & 0xf) << nibble;
            nibble += 4;
        }
        self.tap_counts = out;
    }

    /// Tap button `button`'s count in this frame, if the schema marks it a tap.
    pub fn tap_count(&self, button: u8, taps: u64) -> Option<u8> {
        if button >= 64 || taps & (1u64 << button) == 0 {
            return None;
        }
        let nibble = (taps & ((1u64 << button) - 1)).count_ones() * 4;
        Some(((self.tap_counts >> nibble) & 0xf) as u8)
    }

    pub fn button(&self, index: u8) -> bool {
        index < 64 && self.buttons & (1u64 << index) != 0
    }

    pub fn set_button(&mut self, index: u8, down: bool) {
        if index < 64 {
            if down {
                self.buttons |= 1u64 << index;
            } else {
                self.buttons &= !(1u64 << index);
            }
        }
    }

    /// The frame as the far side decodes it: axes, angles and aim assist quantised, buttons
    /// masked to the schema. `decode(encode(f)) == f.quantized(schema)`.
    pub fn quantized(&self, schema: &InputSchema) -> InputFrame {
        let mut q = self.clone();
        q.buttons &= schema.button_mask();
        q.tap_counts &= tap_counts_mask(schema.taps);
        for (v, desc) in q.axes.iter_mut().zip(schema.axes()) {
            *v = signed_dequantize(
                signed_quantize(*v, 1.0, desc.bits.into()),
                1.0,
                desc.bits.into(),
            );
        }
        q.view.yaw = yaw_decode(yaw_encode(q.view.yaw));
        q.view.pitch = pitch_decode(pitch_encode(q.view.pitch));
        if !q.aim_assist.is_zero() {
            q.aim_assist.yaw = aim_decode(aim_encode(q.aim_assist.yaw));
            q.aim_assist.pitch = aim_decode(aim_encode(q.aim_assist.pitch));
        }
        q
    }

    /// Encodes the frame, delta-coded against `prev` (or a zero frame when `None`; the tick is
    /// then sent whole).
    pub fn write(
        &self,
        prev: Option<&InputFrame>,
        w: &mut impl InputBitWriter,
        schema: &InputSchema,
    ) -> Result<(), InputError> {
        if self.axes.len() != schema.axes().len() {
            return Err(InputError::Encode(format!(
                "frame has {} axes; the schema has {}",
                self.axes.len(),
                schema.axes().len()
            )));
        }
        if self.edges.len() > MAX_EDGES_PER_FRAME {
            return Err(InputError::Encode(format!(
                "{} edges; at most {MAX_EDGES_PER_FRAME} per frame",
                self.edges.len()
            )));
        }
        if self.flags.0 > 0x1f {
            return Err(InputError::Encode("flags use more than 5 bits".into()));
        }
        let gyro = self.flags.contains(InputFrameFlags::GYRO_LOOK);
        if gyro && self.device_kind != DeviceKind::Gamepad {
            return Err(InputError::Encode(
                "gyro look on a frame that is not a gamepad's".into(),
            ));
        }
        // Tick.
        match prev {
            Some(p) if (1..=3).contains(&self.tick.wrapping_sub(p.tick)) => {
                w.write_bits(self.tick.wrapping_sub(p.tick), 2)?;
            }
            Some(p) => {
                w.write_bits(0, 2)?;
                write_varuint(w, zigzag(self.tick.wrapping_sub(p.tick) as i64))?;
            }
            None => {
                w.write_bits(0, 2)?;
                write_varuint(w, self.tick)?;
            }
        }
        // Buttons.
        let mask = schema.button_mask();
        let buttons = self.buttons & mask;
        let prev_buttons = prev.map_or(0, |p| p.buttons & mask);
        w.write_bits(u64::from(buttons != prev_buttons), 1)?;
        if buttons != prev_buttons {
            w.write_bits(buttons, schema.buttons().len() as u32)?;
        }
        // Tap counts (NETC-33), only for a schema with taps.
        if schema.taps != 0 {
            let mask = tap_counts_mask(schema.taps);
            let counts = self.tap_counts & mask;
            let changed = counts != prev.map_or(0, |p| p.tap_counts & mask);
            w.write_bits(u64::from(changed), 1)?;
            if changed {
                w.write_bits(counts, tap_bits(schema.taps))?;
            }
        }
        // Edges.
        w.write_bits(self.edges.len() as u64, 2)?;
        for e in &self.edges {
            if usize::from(e.button) >= schema.buttons().len() {
                return Err(InputError::Encode(format!(
                    "edge on button {} outside the schema",
                    e.button
                )));
            }
            w.write_bits(u64::from(e.button), 6)?;
            w.write_bits(u64::from(e.pressed), 1)?;
            w.write_bits(u64::from(e.sub_tick.0), 8)?;
        }
        // Axes.
        for (i, desc) in schema.axes().iter().enumerate() {
            let bits = u32::from(desc.bits);
            let code = signed_quantize(self.axes[i], 1.0, bits);
            let prev_code = signed_quantize(
                prev.and_then(|p| p.axes.get(i).copied()).unwrap_or(0.0),
                1.0,
                bits,
            );
            w.write_bits(u64::from(code != prev_code), 1)?;
            if code != prev_code {
                w.write_bits(code, bits)?;
            }
        }
        // View, absolute.
        w.write_bits(yaw_encode(self.view.yaw), 16)?;
        w.write_bits(pitch_encode(self.view.pitch), 15)?;
        // Aim assist.
        if self.aim_assist.is_zero() {
            w.write_bits(0, 1)?;
        } else {
            w.write_bits(1, 1)?;
            w.write_bits(aim_encode(self.aim_assist.yaw), 10)?;
            w.write_bits(aim_encode(self.aim_assist.pitch), 10)?;
            match self.aim_assist.target {
                Some(t) => {
                    w.write_bits(1, 1)?;
                    let held = prev.is_some_and(|p| p.aim_assist.target == Some(t));
                    w.write_bits(u64::from(held), 1)?;
                    if !held {
                        write_varuint(w, u64::from(t))?;
                    }
                }
                None => w.write_bits(0, 1)?,
            }
        }
        // Device kind and flags.
        let kind = match self.device_kind {
            DeviceKind::Keyboard => 0,
            DeviceKind::Mouse => 1,
            DeviceKind::Gamepad if gyro => 3,
            DeviceKind::Gamepad => 2,
        };
        w.write_bits(kind, 2)?;
        w.write_bits(u64::from(self.flags.0 & 0xf), 4)?;
        Ok(())
    }

    /// Decodes a frame written by [`InputFrame::write`] with the same `prev` and schema.
    /// Malformed input is an error, never a panic.
    pub fn read(
        prev: Option<&InputFrame>,
        r: &mut impl InputBitReader,
        schema: &InputSchema,
    ) -> Result<InputFrame, InputError> {
        let code = r.read_bits(2)?;
        let tick = match (code, prev) {
            (1..=3, Some(p)) => p.tick.wrapping_add(code),
            (0, Some(p)) => p.tick.wrapping_add(unzigzag(read_varuint(r)?) as u64),
            (0, None) => read_varuint(r)?,
            _ => return Err(malformed("tick delta without a previous frame")),
        };
        let mask = schema.button_mask();
        let prev_buttons = prev.map_or(0, |p| p.buttons & mask);
        let buttons = if r.read_bits(1)? == 1 {
            let b = r.read_bits(schema.buttons().len() as u32)?;
            if b == prev_buttons {
                return Err(malformed("buttons flagged changed but equal"));
            }
            b
        } else {
            prev_buttons
        };
        let tap_counts = if schema.taps == 0 {
            0
        } else {
            let prev_counts = prev.map_or(0, |p| p.tap_counts & tap_counts_mask(schema.taps));
            if r.read_bits(1)? == 1 {
                let counts = r.read_bits(tap_bits(schema.taps))?;
                if counts == prev_counts {
                    return Err(malformed("tap counts flagged changed but equal"));
                }
                counts
            } else {
                prev_counts
            }
        };
        let edge_count = r.read_bits(2)? as usize;
        let mut edges = Vec::with_capacity(edge_count);
        for _ in 0..edge_count {
            let button = r.read_bits(6)? as u8;
            if usize::from(button) >= schema.buttons().len() {
                return Err(malformed("edge on a button outside the schema"));
            }
            let pressed = r.read_bits(1)? == 1;
            let sub_tick = SubTick(r.read_bits(8)? as u8);
            edges.push(ActionEdge {
                button,
                pressed,
                sub_tick,
            });
        }
        let mut axes = Vec::with_capacity(schema.axes().len());
        for (i, desc) in schema.axes().iter().enumerate() {
            let bits = u32::from(desc.bits);
            if r.read_bits(1)? == 1 {
                let code = r.read_bits(bits)?;
                if code > signed_max_code(bits) {
                    return Err(malformed("axis code out of range"));
                }
                axes.push(signed_dequantize(code, 1.0, bits));
            } else {
                let base = prev.and_then(|p| p.axes.get(i).copied()).unwrap_or(0.0);
                axes.push(signed_dequantize(
                    signed_quantize(base, 1.0, bits),
                    1.0,
                    bits,
                ));
            }
        }
        let yaw = yaw_decode(r.read_bits(16)?);
        let pitch = pitch_decode(r.read_bits(15)?);
        let aim_assist = if r.read_bits(1)? == 1 {
            let (y, p) = (r.read_bits(10)?, r.read_bits(10)?);
            if y > signed_max_code(10) || p > signed_max_code(10) {
                return Err(malformed("aim assist code out of range"));
            }
            let target = if r.read_bits(1)? == 1 {
                if r.read_bits(1)? == 1 {
                    match prev.and_then(|p| p.aim_assist.target) {
                        Some(t) => Some(t),
                        None => return Err(malformed("the previous frame held no target")),
                    }
                } else {
                    let id = u32::try_from(read_varuint(r)?)
                        .map_err(|_| malformed("aim target net id past u32"))?;
                    if prev.is_some_and(|p| p.aim_assist.target == Some(id)) {
                        return Err(malformed("the previous frame's target sent whole"));
                    }
                    Some(id)
                }
            } else {
                None
            };
            AimAssistDelta {
                yaw: aim_decode(y),
                pitch: aim_decode(p),
                target,
            }
        } else {
            AimAssistDelta::default()
        };
        let (device_kind, gyro) = match r.read_bits(2)? {
            0 => (DeviceKind::Keyboard, 0),
            1 => (DeviceKind::Mouse, 0),
            2 => (DeviceKind::Gamepad, 0),
            _ => (DeviceKind::Gamepad, InputFrameFlags::GYRO_LOOK),
        };
        let flags = InputFrameFlags(r.read_bits(4)? as u8 | gyro);
        Ok(InputFrame {
            tick,
            buttons,
            edges,
            axes,
            view: ViewAngles { yaw, pitch },
            aim_assist,
            device_kind,
            flags,
            tap_counts,
        })
    }

    /// Packs up to 15 frames, oldest first: the first against `baseline`, each later one
    /// against the frame before it. Ticks must increase.
    pub fn write_redundant(
        frames: &[InputFrame],
        baseline: Option<&InputFrame>,
        w: &mut impl InputBitWriter,
        schema: &InputSchema,
    ) -> Result<(), InputError> {
        if frames.is_empty() || frames.len() > MAX_REDUNDANT_FRAMES {
            return Err(InputError::Encode(format!(
                "{} frames; send 1 to {MAX_REDUNDANT_FRAMES}",
                frames.len()
            )));
        }
        if frames.windows(2).any(|pair| pair[1].tick <= pair[0].tick) {
            return Err(InputError::Encode("frame ticks must increase".into()));
        }
        w.write_bits(frames.len() as u64, 4)?;
        let mut prev = baseline;
        for frame in frames {
            frame.write(prev, w, schema)?;
            prev = Some(frame);
        }
        Ok(())
    }

    /// Unpacks frames written by [`InputFrame::write_redundant`] with the same baseline.
    pub fn read_redundant(
        baseline: Option<&InputFrame>,
        r: &mut impl InputBitReader,
        schema: &InputSchema,
    ) -> Result<Vec<InputFrame>, InputError> {
        let count = r.read_bits(4)? as usize;
        if count == 0 {
            return Err(malformed("no frames"));
        }
        let mut out: Vec<InputFrame> = Vec::with_capacity(count);
        for i in 0..count {
            let prev = if i == 0 { baseline } else { out.last() };
            let frame = InputFrame::read(prev, r, schema)?;
            if out.last().is_some_and(|last| frame.tick <= last.tick) {
                return Err(malformed("frame ticks do not increase"));
            }
            out.push(frame);
        }
        Ok(out)
    }
}

fn malformed(what: &str) -> InputError {
    InputError::Malformed(format!("input frame: {what}"))
}

/// Where encoded frames go. `euc_math`'s [`BitWriter`] implements it, so netcode can write
/// frames straight into transport messages.
pub trait InputBitWriter {
    fn write_bits(&mut self, value: u64, bits: u32) -> Result<(), InputError>;
}

/// Where encoded frames come from. `euc_math`'s [`BitReader`] implements it.
pub trait InputBitReader {
    fn read_bits(&mut self, bits: u32) -> Result<u64, InputError>;
}

fn bit_error(e: BitError) -> InputError {
    match e {
        BitError::Overrun => InputError::Malformed("input frame: out of bits".into()),
        BitError::OutOfRange => InputError::Encode("value wider than its field".into()),
    }
}

impl InputBitWriter for BitWriter<'_> {
    fn write_bits(&mut self, value: u64, bits: u32) -> Result<(), InputError> {
        BitWriter::write_bits(self, value, bits).map_err(bit_error)
    }
}

impl InputBitReader for BitReader<'_> {
    fn read_bits(&mut self, bits: u32) -> Result<u64, InputError> {
        BitReader::read_bits(self, bits).map_err(bit_error)
    }
}

fn write_varuint(w: &mut impl InputBitWriter, mut v: u64) -> Result<(), InputError> {
    loop {
        let group = v & 0x7f;
        v >>= 7;
        w.write_bits(group, 7)?;
        w.write_bits(u64::from(v != 0), 1)?;
        if v == 0 {
            return Ok(());
        }
    }
}

/// Reads [`write_varuint`]'s encoding, and only its canonical form: a final group of zero after
/// the first (a value padded with empty groups) is refused, so each value has one encoding and
/// a net id is at most 42 bits.
fn read_varuint(r: &mut impl InputBitReader) -> Result<u64, InputError> {
    let mut v = 0u64;
    for group in 0..10u32 {
        let bits = r.read_bits(7)?;
        if group == 9 && bits > 1 {
            return Err(malformed("varint too long"));
        }
        v |= bits << (group * 7);
        if r.read_bits(1)? == 0 {
            if group > 0 && bits == 0 {
                return Err(malformed("varint not in its shortest form"));
            }
            return Ok(v);
        }
    }
    Err(malformed("varint too long"))
}

/// Largest code of a symmetric signed quantiser: codes `0..=2M` with `M` meaning zero.
fn signed_max_code(bits: u32) -> u64 {
    (1u64 << bits) - 2
}

/// Quantises `v` in `[-max, max]` to `bits` bits so that zero is exact.
fn signed_quantize(v: f32, max: f32, bits: u32) -> u64 {
    let m = ((1u64 << (bits - 1)) - 1) as f64;
    let t = if v.is_nan() {
        0.0
    } else {
        (f64::from(v) / f64::from(max)).clamp(-1.0, 1.0)
    };
    ((t * m).round() + m) as u64
}

fn signed_dequantize(code: u64, max: f32, bits: u32) -> f32 {
    let m = ((1u64 << (bits - 1)) - 1) as f64;
    let code = code.min(signed_max_code(bits)) as f64;
    ((code - m) / m * f64::from(max)) as f32
}

fn yaw_encode(yaw: f32) -> u64 {
    if !yaw.is_finite() {
        return 0;
    }
    let tau = std::f64::consts::TAU;
    let t = (f64::from(yaw) + std::f64::consts::PI).rem_euclid(tau) / tau;
    ((t * 65536.0).round() as u64) & 0xffff
}

fn yaw_decode(code: u64) -> f32 {
    ((code as f64) / 65536.0 * std::f64::consts::TAU - std::f64::consts::PI) as f32
}

fn pitch_encode(pitch: f32) -> u64 {
    let half_pi = std::f32::consts::FRAC_PI_2;
    u64::from(quantize_f32(pitch, -half_pi, half_pi, 15))
}

fn pitch_decode(code: u64) -> f32 {
    let half_pi = std::f32::consts::FRAC_PI_2;
    dequantize_f32(code as u32, -half_pi, half_pi, 15)
}

fn aim_encode(v: f32) -> u64 {
    signed_quantize(v, AIM_ASSIST_MAX_RAD, 10)
}

fn aim_decode(code: u64) -> f32 {
    signed_dequantize(code, AIM_ASSIST_MAX_RAD, 10)
}

#[cfg(test)]
mod tests {
    #[test]
    fn schema_hash_is_pinned() {
        // The hash goes into `.mrec` headers and the transport handshake: it must never move
        // for the same actions.
        let schema =
            super::InputSchema::new(&["fire", "jump", "use"], &[("move_x", 8), ("move_y", 8)])
                .unwrap();
        // Version 2 (gyro look as device kind 3) moved it from 0x8363_f601_ab5d_c31f; version 3
        // (ACHT-21: the aim-assist target as a net id, not an index) from 0xc198_2d6b_8530_f85c.
        assert_eq!(schema.hash(), 0xb94f_d140_3cfd_d009);
    }

    #[test]
    fn gyro_look_travels_as_device_kind_3_and_only_on_a_gamepad() {
        let schema = schema();
        let bytes = |f: &InputFrame| {
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            f.write(None, &mut w, &schema)?;
            let used = w.finish();
            Ok::<_, InputError>(buf[..used].to_vec())
        };
        let mut f = InputFrame::new(9, schema.axes().len());
        f.device_kind = DeviceKind::Gamepad;
        let plain = bytes(&f).unwrap();
        f.flags.0 |= InputFrameFlags::BOT;
        crate::LookSource::Gyro.mark(&mut f);
        let gyro = bytes(&f).unwrap();
        // The same length: only the device kind's code differs.
        assert_eq!(gyro.len(), plain.len());
        assert_ne!(gyro, plain);
        let (back, _) = round_trip(&f, None, &schema);
        assert_eq!(back, f.quantized(&schema));
        assert_eq!(crate::LookSource::of_frame(&back), crate::LookSource::Gyro);
        f.device_kind = DeviceKind::Mouse;
        assert!(bytes(&f).is_err(), "gyro look on a mouse frame");
        crate::LookSource::Gyro.mark(&mut f);
        assert!(!f.flags.contains(InputFrameFlags::GYRO_LOOK));
        assert!(f.flags.contains(InputFrameFlags::BOT));
    }

    use super::*;
    use euc_math::{Rng, StreamId};

    /// ACHT-21: the aim-assist target travels as its net id. A frame that holds its previous
    /// frame's target spends 2 bits on it; any other net id goes whole, up to `u32::MAX`; a
    /// "previous" bit with no previous target, a net id past `u32`, and the previous frame's
    /// target sent whole are refused.
    #[test]
    fn the_aim_target_travels_as_a_net_id() {
        let schema = schema();
        let bytes = |f: &InputFrame, prev: Option<&InputFrame>| {
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            f.write(prev, &mut w, &schema).unwrap();
            let used = w.bits_written();
            (buf, used)
        };
        let mut a = InputFrame::new(10, 3);
        a.device_kind = DeviceKind::Gamepad;
        a.aim_assist = AimAssistDelta {
            yaw: 0.01,
            pitch: 0.0,
            target: Some(70_000),
        };
        let mut b = a.clone();
        b.tick = 11;
        let mut none = b.clone();
        none.aim_assist.target = None;
        // Held: 2 bits for the target, where no target is 1.
        let (_, held) = bytes(&b, Some(&a));
        let (_, untargeted) = bytes(&none, Some(&a));
        assert_eq!(held, untargeted + 1);
        let (got, _) = round_trip(&b, Some(&a), &schema);
        assert_eq!(got.aim_assist.target, Some(70_000));
        // Another target goes whole: 70,000 is a three-group varint.
        let mut c = b.clone();
        c.tick = 12;
        c.aim_assist.target = Some(69_999);
        let (_, whole) = bytes(&c, Some(&b));
        assert_eq!(whole, untargeted + 1 + 24);
        for id in [0, 1, 127, 128, u32::MAX] {
            let mut f = c.clone();
            f.aim_assist.target = Some(id);
            for prev in [None, Some(&b)] {
                let (got, _) = round_trip(&f, prev, &schema);
                assert_eq!(got, f.quantized(&schema), "{id} {:?}", prev.map(|p| p.tick));
            }
        }
        // Malformed: hand-write a frame whose aim assist ends in the given target bits.
        let forge = |target_bits: &dyn Fn(&mut BitWriter<'_>), prev: Option<&InputFrame>| {
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            let mut head = none.clone();
            head.aim_assist = AimAssistDelta::default();
            // Everything up to the aim-assist flag, as `write` lays it out.
            match prev {
                Some(p) => w.write_bits(head.tick - p.tick, 2).unwrap(),
                None => {
                    w.write_bits(0, 2).unwrap();
                    write_varuint(&mut w, head.tick).unwrap();
                }
            }
            w.write_bits(0, 1).unwrap();
            w.write_bits(0, 2).unwrap();
            for _ in schema.axes() {
                w.write_bits(0, 1).unwrap();
            }
            w.write_bits(yaw_encode(0.0), 16).unwrap();
            w.write_bits(pitch_encode(0.0), 15).unwrap();
            w.write_bits(1, 1).unwrap();
            w.write_bits(aim_encode(0.01), 10).unwrap();
            w.write_bits(aim_encode(0.0), 10).unwrap();
            w.write_bits(1, 1).unwrap();
            target_bits(&mut w);
            w.write_bits(2, 2).unwrap();
            w.write_bits(0, 4).unwrap();
            let used = w.finish();
            InputFrame::read(prev, &mut BitReader::new(&buf[..used]), &schema)
        };
        let mut plain = a.clone();
        plain.aim_assist = AimAssistDelta::default();
        plain.tick = 10;
        // The forge itself is sound: a whole net id after no target reads.
        let ok = forge(
            &|w| {
                w.write_bits(0, 1).unwrap();
                write_varuint(w, 5).unwrap();
            },
            Some(&plain),
        )
        .unwrap();
        assert_eq!(ok.aim_assist.target, Some(5));
        // "The previous frame's", with none before it, or a previous frame holding none.
        for prev in [None, Some(&plain)] {
            assert!(forge(&|w| w.write_bits(1, 1).unwrap(), prev).is_err());
        }
        // A net id past u32.
        assert!(forge(
            &|w| {
                w.write_bits(0, 1).unwrap();
                write_varuint(w, u64::from(u32::MAX) + 1).unwrap();
            },
            None,
        )
        .is_err());
        // The previous frame's target sent whole.
        assert!(forge(
            &|w| {
                w.write_bits(0, 1).unwrap();
                write_varuint(w, 70_000).unwrap();
            },
            Some(&a),
        )
        .is_err());
        // A net id padded with an empty group: 5 in two groups, not its one.
        assert!(forge(
            &|w| {
                w.write_bits(0, 1).unwrap();
                w.write_bits(5, 7).unwrap();
                w.write_bits(1, 1).unwrap();
                w.write_bits(0, 7).unwrap();
                w.write_bits(0, 1).unwrap();
            },
            Some(&plain),
        )
        .is_err());
        // Zero is one empty group, which stays canonical.
        let zero = forge(
            &|w| {
                w.write_bits(0, 1).unwrap();
                write_varuint(w, 0).unwrap();
            },
            Some(&plain),
        )
        .unwrap();
        assert_eq!(zero.aim_assist.target, Some(0));
    }

    fn schema() -> InputSchema {
        InputSchema::new(
            &["fire", "jump", "crouch", "use", "reload"],
            &[("move_x", 8), ("move_y", 8), ("throttle", 12)],
        )
        .unwrap()
    }

    fn random_frame(rng: &mut Rng, tick: u64, schema: &InputSchema) -> InputFrame {
        let mut f = InputFrame::new(tick, schema.axes().len());
        f.buttons = u64::from(rng.next_u32()) & 0x1f;
        for _ in 0..rng.range_u32(0..4) {
            f.edges.push(ActionEdge {
                button: rng.range_u32(0..5) as u8,
                pressed: rng.chance(0.5),
                sub_tick: SubTick(rng.next_u32() as u8),
            });
        }
        for a in &mut f.axes {
            *a = if rng.chance(0.3) {
                0.0
            } else {
                rng.f32() * 2.4 - 1.2
            };
        }
        f.view = ViewAngles {
            yaw: rng.f32() * 20.0 - 10.0,
            pitch: rng.f32() * 4.0 - 2.0,
        };
        if rng.chance(0.3) {
            f.aim_assist = AimAssistDelta {
                yaw: rng.f32() * 0.1 - 0.05,
                pitch: rng.f32() * 0.1 - 0.05,
                target: rng.chance(0.5).then(|| rng.next_u32()),
            };
        }
        f.device_kind = [DeviceKind::Keyboard, DeviceKind::Mouse, DeviceKind::Gamepad]
            [rng.range_u32(0..3) as usize];
        f.flags = InputFrameFlags(rng.range_u32(0..16) as u8);
        if f.device_kind == DeviceKind::Gamepad && rng.chance(0.5) {
            f.flags.0 |= InputFrameFlags::GYRO_LOOK;
        }
        f
    }

    fn round_trip(
        frame: &InputFrame,
        prev: Option<&InputFrame>,
        schema: &InputSchema,
    ) -> (InputFrame, usize) {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        frame.write(prev, &mut w, schema).unwrap();
        let used = w.finish();
        let mut r = BitReader::new(&buf[..used]);
        (InputFrame::read(prev, &mut r, schema).unwrap(), used)
    }

    #[test]
    fn random_frames_round_trip_to_their_quantised_selves() {
        let schema = schema();
        let mut rng = Rng::stream(1, StreamId::from_name("input.frame"));
        let mut prev_sent: Option<InputFrame> = None;
        let mut prev_got: Option<InputFrame> = None;
        let mut tick = 100;
        for _ in 0..20_000 {
            tick += u64::from(rng.range_u32(1..5));
            let frame = random_frame(&mut rng, tick, &schema);
            let mut buf = [0u8; 64];
            let mut w = BitWriter::new(&mut buf);
            frame.write(prev_sent.as_ref(), &mut w, &schema).unwrap();
            let used = w.finish();
            let mut r = BitReader::new(&buf[..used]);
            let got = InputFrame::read(prev_got.as_ref(), &mut r, &schema).unwrap();
            assert_eq!(got, frame.quantized(&schema));
            assert!(used <= 25, "{used} bytes");
            prev_sent = Some(frame);
            prev_got = Some(got);
        }
    }

    #[test]
    fn a_typical_frame_is_small_and_rest_is_exact() {
        let schema = schema();
        let mut a = InputFrame::new(41, 3);
        a.view = ViewAngles {
            yaw: 1.0,
            pitch: -0.2,
        };
        let mut b = a.clone();
        b.tick = 42;
        b.axes[0] = 0.75;
        let (got, used) = round_trip(&b, Some(&a), &schema);
        assert_eq!(got.axes[1], 0.0);
        assert_eq!(got.axes[2], 0.0);
        assert!(used <= 7, "{used} bytes");
        let (first, used) = round_trip(&a, None, &schema);
        assert_eq!(first.tick, 41);
        assert!(used <= 12, "{used} bytes");
    }

    #[test]
    fn redundant_packs_survive_and_bad_frames_are_refused() {
        let schema = schema();
        let mut rng = Rng::stream(2, StreamId::from_name("input.redundant"));
        let frames: Vec<InputFrame> = (0..6)
            .map(|i| random_frame(&mut rng, 10 + i, &schema))
            .collect();
        let base = random_frame(&mut rng, 9, &schema).quantized(&schema);
        let mut buf = [0u8; 256];
        let mut w = BitWriter::new(&mut buf);
        InputFrame::write_redundant(&frames, Some(&base), &mut w, &schema).unwrap();
        let used = w.finish();
        let mut r = BitReader::new(&buf[..used]);
        let got = InputFrame::read_redundant(Some(&base), &mut r, &schema).unwrap();
        let want: Vec<InputFrame> = frames.iter().map(|f| f.quantized(&schema)).collect();
        assert_eq!(got, want);

        let mut w = BitWriter::new(&mut buf);
        assert!(InputFrame::write_redundant(&[], None, &mut w, &schema).is_err());
        let mut too_many = frames[0].clone();
        too_many.edges = vec![
            too_many.edges.first().copied().unwrap_or(ActionEdge {
                button: 0,
                pressed: true,
                sub_tick: SubTick(0),
            });
            4
        ];
        assert!(too_many.write(None, &mut w, &schema).is_err());
        let mut tiny = [0u8; 2];
        let mut w = BitWriter::new(&mut tiny);
        assert!(frames[0].write(None, &mut w, &schema).is_err());
    }

    #[test]
    fn garbage_never_panics() {
        let schema = schema();
        let mut rng = Rng::stream(3, StreamId::from_name("input.garbage"));
        let base = InputFrame::new(5, 3);
        for _ in 0..20_000 {
            let len = rng.range_u32(0..40) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            let _ = InputFrame::read(None, &mut BitReader::new(&bytes), &schema);
            let _ = InputFrame::read(Some(&base), &mut BitReader::new(&bytes), &schema);
            let _ = InputFrame::read_redundant(Some(&base), &mut BitReader::new(&bytes), &schema);
        }
    }

    #[test]
    fn schemas_hash_their_layout_and_sub_ticks_scale() {
        let a = schema();
        let b = InputSchema::new(&["fire"], &[("move_x", 8)]).unwrap();
        assert_ne!(a.hash(), b.hash());
        assert_eq!(a.hash(), schema().hash());
        assert_eq!(a.button_index("use"), Some(3));
        assert!(InputSchema::new(&[], &[("x", 1)]).is_err());
        assert_eq!(SubTick::from_times(1_500, 1_000, 1_000), SubTick(128));
        assert_eq!(SubTick::from_times(9_000, 1_000, 1_000), SubTick(255));
        assert_eq!(SubTick::from_times(500, 1_000, 1_000), SubTick(0));
    }
}

/// Refuses an empty name, a name holding NUL, and a name given twice.
fn check_names<'a>(kind: &str, names: impl Iterator<Item = &'a str>) -> Result<(), InputError> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        if name.is_empty() {
            return Err(InputError::Encode(format!(
                "a net {kind} has an empty name"
            )));
        }
        if name.contains('\0') {
            return Err(InputError::Encode(format!(
                "net {kind} {name:?} holds a NUL character"
            )));
        }
        if !seen.insert(name) {
            return Err(InputError::Encode(format!(
                "net {kind} {name} is named twice"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod name_tests {
    use super::InputSchema;

    #[test]
    fn empty_duplicate_and_nul_names_are_refused() {
        for (buttons, axes) in [
            (vec![""], vec![]),
            (vec!["fire", "fire"], vec![]),
            (vec!["a\0", "b"], vec![]),
            (vec!["fire"], vec![("", 8u8)]),
            (vec!["fire"], vec![("move", 8), ("move", 8)]),
            (vec!["fire"], vec![("mo\0ve", 8)]),
        ] {
            assert!(
                InputSchema::new(&buttons, &axes).is_err(),
                "{buttons:?} {axes:?}"
            );
        }
        // The two NUL schemas that once hashed alike are both refused; a button and an axis
        // may still share a name.
        assert!(InputSchema::new(&["a", "\0b"], &[]).is_err());
        assert!(InputSchema::new(&["move"], &[("move", 8)]).is_ok());
    }
}
