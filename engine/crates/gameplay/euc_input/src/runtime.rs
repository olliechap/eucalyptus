//! The input runtime and its kernel plugin: each frame, pump the platform, drain events up to
//! the sample time, route them to players, evaluate actions, record, and drive haptics.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_math::Vec2;
use euc_platform::{now_ns, DeviceEvent, DeviceId, PadAxis, RawInput, RawInputEvent, RawInputKind};
use euc_reflect::settings::SettingValue;
use euc_reflect::CVarRegistry;

use crate::assemble::InputFrameAssembler;
use crate::device::DeviceManager;
use crate::edge_look::EdgeLook;
use crate::frame::InputFrame;
use crate::gyro::{GyroLook, GyroSettings, GYRO_KEYS};
use crate::haptics::HapticsPlayer;
use crate::latch::{LatchedView, LookLatch};
use crate::map::{ActionMap, PlayerSlot};
use crate::modifier::InputTuning;
use crate::modifier::LOOK_INVERT_Y_KEY;
use crate::mouse::{
    AimZoom, MouseSensitivity, AIM_RATIO_KEY, CM_PER_360_KEY, DPI_KEY, MONITOR_MATCH_KEY,
};
use crate::record::{InputRecorder, InputRecording};

/// Everything input keeps between frames.
pub struct InputRuntime {
    pub map: ActionMap,
    pub devices: DeviceManager,
    pub haptics: HapticsPlayer,
    pub recorder: InputRecorder,
    /// Builds each player's [`InputFrame`] per tick when set: every sample feeds it.
    pub frames: Option<InputFrameAssembler>,
    /// The local player's late-latched look when set: samples feed it, each assembled frame
    /// takes its view from it, and the `LateLatch` phase latches the camera's view.
    pub look: Option<LookLatch>,
    /// Aim assist on each assembled frame when set (INPUT-17): the game registers its
    /// [`crate::AimAssist`] callback here.
    pub assist: Option<crate::AimAssistRunner>,
    /// The look player's gyro and flick stick, which turn the [`LookLatch`] when there is one.
    /// The `input.gyro.*` settings apply to it ([`Self::apply_cvars`]); off by default.
    pub gyro: GyroLook,
    /// The mouse look the settings last applied ([`Self::apply_cvars`]).
    mouse: MouseSensitivity,
    /// How a mouse that cannot be captured turns the view (PLAT-43).
    edge_look: EdgeLook,
    /// The zoom the game is aiming through, or `None` at the hip.
    aim: Option<AimZoom>,
    peeked: Vec<RawInputEvent>,
    events: Vec<RawInputEvent>,
    device_events: Vec<DeviceEvent>,
    now_ns: u64,
}

impl InputRuntime {
    pub fn new(map: ActionMap) -> Self {
        Self {
            map,
            devices: DeviceManager::new(),
            haptics: HapticsPlayer::new(),
            recorder: InputRecorder::new(),
            frames: None,
            look: None,
            assist: None,
            gyro: GyroLook::default(),
            mouse: MouseSensitivity::default(),
            edge_look: EdgeLook::default(),
            aim: None,
            peeked: Vec::new(),
            events: Vec::new(),
            device_events: Vec::new(),
            now_ns: 0,
        }
    }

    /// Applies a player's tuning: dead zones, curves, look, vibration and binding preset.
    pub fn apply_tuning(&mut self, player: PlayerSlot, tuning: InputTuning) {
        self.haptics.set_vibration(player, tuning.vibration);
        self.map.set_preset(player, &tuning.bindings_preset);
        self.devices.seek_copilot(player, tuning.access.copilot);
        self.map.set_tuning(player, tuning);
    }

    /// Reads the `input.*` cvars player settings wrote and applies them to every player. The
    /// copilot row is one player's: the first, whose settings they are.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        let tuning = InputTuning::from_cvars(cvars);
        for player in self.devices.players() {
            self.haptics.set_vibration(player, tuning.vibration);
            self.map.set_preset(player, &tuning.bindings_preset);
        }
        if let Some(first) = self.devices.players().first() {
            self.devices.seek_copilot(*first, tuning.access.copilot);
        }
        self.map.set_default_tuning(tuning);
        if let Some(look) = self.look.as_mut() {
            let flag = |key: &str| {
                cvars
                    .get::<SettingValue>(key)
                    .ok()
                    .and_then(|value| value.as_bool())
            };
            if let Some(on) = flag(LATE_LATCH_KEY) {
                look.enabled = on;
            }
            if let Some(invert) = flag(LOOK_INVERT_Y_KEY) {
                look.invert_y = invert;
            }
        }
        // A registry without the look rows leaves the latch's rate as the game set it.
        let get = |key: &str| cvars.get::<SettingValue>(key).ok();
        if [CM_PER_360_KEY, DPI_KEY, AIM_RATIO_KEY, MONITOR_MATCH_KEY]
            .iter()
            .any(|key| get(key).is_some())
        {
            self.mouse = MouseSensitivity::from_settings(get);
            if let Some(look) = self.look.as_mut() {
                look.set_aim(&self.mouse, self.aim);
            }
        }
        self.edge_look = EdgeLook::from_settings(get);
        if GYRO_KEYS.iter().any(|key| get(key).is_some()) {
            self.gyro.settings = GyroSettings::from_settings(get);
        }
    }

    /// The mouse look the settings last applied.
    pub fn mouse(&self) -> MouseSensitivity {
        self.mouse
    }

    /// How a mouse that cannot be captured turns the view, as the settings last applied say
    /// (PLAT-43).
    pub fn edge_look(&self) -> EdgeLook {
        self.edge_look
    }

    /// Aims through `aim` (the game's hip and zoomed fields of view), or back at the hip for
    /// `None`: look turns at the player's aim ratio and monitor match from now on.
    pub fn set_aim(&mut self, aim: Option<AimZoom>) {
        self.aim = aim;
        if let Some(look) = self.look.as_mut() {
            look.set_aim(&self.mouse, aim);
        }
    }

    /// One frame: pump the platform, take events up to `now_ns`, evaluate, drive haptics.
    pub fn sample(&mut self, raw: &mut RawInput, now_ns: u64) {
        raw.pump();
        let mut devices = std::mem::take(&mut self.device_events);
        let mut events = std::mem::take(&mut self.events);
        devices.clear();
        events.clear();
        raw.drain_device_events(&mut devices);
        raw.drain_until(now_ns, &mut events);
        self.feed(&devices, &events, now_ns);
        self.haptics.update(now_ns, &self.devices, raw);
        self.device_events = devices;
        self.events = events;
    }

    /// Applies hot-plug and raw events directly (injection, bots, replays) and evaluates
    /// every player at `now_ns`.
    pub fn feed(&mut self, devices: &[DeviceEvent], events: &[RawInputEvent], now_ns: u64) {
        self.now_ns = now_ns;
        // A pad that went away lets go of what it held, after its last events.
        let mut gone: Vec<(PlayerSlot, DeviceId)> = Vec::new();
        for event in devices {
            match event {
                DeviceEvent::Removed(id) => {
                    gone.extend(self.devices.player_for(*id).map(|player| (player, *id)));
                }
                DeviceEvent::Added(info) => gone.retain(|(_, id)| *id != info.id),
            }
            self.devices.handle(event);
            self.gyro.device_event(event);
        }
        self.recorder.record_sample(now_ns, devices, events);
        let mut by_player: BTreeMap<PlayerSlot, Vec<RawInputEvent>> = BTreeMap::new();
        for player in self.devices.players().into_iter().chain(self.map.players()) {
            by_player.entry(player).or_default();
        }
        for event in events {
            self.devices.note(event);
            if let Some(player) = self.devices.player_for(event.device) {
                by_player.entry(player).or_default().push(*event);
            }
        }
        gone.extend(self.devices.drain_rerouted());
        for (player, device) in gone {
            self.map.drop_device(player, device);
        }
        for (player, events) in by_player {
            self.map.process(player, &events, now_ns);
            if let Some(look) = self.look.as_mut().filter(|look| look.player == player) {
                look.observe(&events, now_ns);
                let aiming = self.aim.is_some();
                let (yaw, pitch) = match self.map.look_stick(player) {
                    // The flick stick follows the right stick as bindings read it (INPUT-21).
                    Some(stick) if self.gyro.settings.flick_stick => {
                        self.gyro
                            .observe(&with_look_stick(&events, stick), now_ns, aiming)
                    }
                    _ => self.gyro.observe(&events, now_ns, aiming),
                };
                look.add_turn(yaw, pitch);
            }
            if let Some(frames) = self.frames.as_mut() {
                frames.observe(&self.map, player, now_ns);
            }
        }
    }

    /// Every player's frame for `tick`, which starts at `tick_start_ns` and lasts
    /// `tick_dt_ns`, in player order, each with the device kind the player last used and with
    /// aim assist filled in when [`Self::assist`] is set. Empty without an assembler.
    pub fn assemble_frames(
        &mut self,
        tick: u64,
        tick_start_ns: u64,
        tick_dt_ns: u64,
    ) -> Vec<(PlayerSlot, InputFrame)> {
        let Some(frames) = self.frames.as_mut() else {
            return Vec::new();
        };
        let mut players = self.devices.players();
        players.extend(self.map.players());
        players.sort();
        players.dedup();
        let look = &mut self.look;
        let devices = &self.devices;
        let assist = &mut self.assist;
        let dt = tick_dt_ns as f32 * 1e-9;
        players
            .into_iter()
            .map(|p| {
                let mut frame = frames.assemble(p, tick, tick_start_ns, tick_dt_ns);
                // The device the player last used, which aim assist's look source reads.
                if let Some(kind) = devices.last_kind(p) {
                    frame.device_kind = kind;
                }
                if let Some(look) = look.as_mut().filter(|look| look.player == p) {
                    frame.view = look.cut();
                }
                // Aim assist with the frame's own look, each tick (INPUT-17).
                if let Some(assist) = assist.as_mut() {
                    assist.apply(p, &mut frame, dt);
                }
                (p, frame)
            })
            .collect()
    }

    /// The `LateLatch` step at `now_ns`: the camera's view from the look player's motion so
    /// far, including the motion still in `raw`'s ring, which stays there for the next sample.
    /// Changes no action, edge or frame. `None` without a [`LookLatch`].
    pub fn late_latch(&mut self, raw: &mut RawInput, now_ns: u64) -> Option<LatchedView> {
        let look = self.look.as_mut()?;
        raw.pump();
        self.peeked.clear();
        raw.peek_until(now_ns, &mut self.peeked);
        let devices = &self.devices;
        self.peeked
            .retain(|event| devices.player_for(event.device) == Some(look.player));
        Some(look.latch(&self.peeked, now_ns))
    }

    /// Replays a recording into this runtime and returns the action digest after each
    /// sample. A runtime built with the same contexts gives the same digests.
    pub fn replay(&mut self, recording: &InputRecording) -> Vec<u64> {
        recording
            .samples
            .iter()
            .map(|sample| {
                self.feed(&sample.devices, &sample.events, sample.now_ns);
                self.map.digest()
            })
            .collect()
    }

    /// The time of the latest sample.
    pub fn now_ns(&self) -> u64 {
        self.now_ns
    }
}

/// `events` with `stick`, the right stick as bindings read it, in place of the pads' own axes.
fn with_look_stick(events: &[RawInputEvent], stick: &[(u64, Vec2)]) -> Vec<RawInputEvent> {
    let mut out: Vec<RawInputEvent> = events
        .iter()
        .filter(|e| !matches!(e.kind, RawInputKind::PadAxis { .. }))
        .copied()
        .collect();
    for &(t_ns, value) in stick {
        for (axis, value) in [(PadAxis::RightX, value.x), (PadAxis::RightY, value.y)] {
            out.push(RawInputEvent {
                device: DeviceId::FIRST_PAD,
                t_ns,
                kind: RawInputKind::PadAxis { axis, value },
            });
        }
    }
    out
}

/// Which clock the plugin samples at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputClock {
    /// The platform's monotonic clock, the one event timestamps use.
    Platform,
    /// The sum of frame times, for headless runs that inject events at known times.
    Simulated,
}

/// `input.late_latch`: whether look motion still in the ring reaches the camera at `LateLatch`.
pub const LATE_LATCH_KEY: &str = "input.late_latch";

/// Registers `input.sample` in the kernel's `InputSample` phase, and `input.late_latch` in its
/// `LateLatch` phase for a runtime with a [`LookLatch`].
pub struct InputPlugin {
    runtime: Arc<Mutex<InputRuntime>>,
    raw: Arc<Mutex<RawInput>>,
    clock: InputClock,
}

impl InputPlugin {
    /// The plugin shares the runtime and the raw input with the app, which also pushes window
    /// events into `raw` and reads actions from `runtime`.
    pub fn new(
        runtime: Arc<Mutex<InputRuntime>>,
        raw: Arc<Mutex<RawInput>>,
        clock: InputClock,
    ) -> Self {
        Self {
            runtime,
            raw,
            clock,
        }
    }
}

/// The plugin's name in the kernel.
pub const INPUT_PLUGIN: &str = "euc.input";

impl EnginePlugin for InputPlugin {
    fn name(&self) -> &'static str {
        INPUT_PLUGIN
    }

    fn build(&self, app: &mut App) {
        let runtime = Arc::clone(&self.runtime);
        let raw = Arc::clone(&self.raw);
        let clock = self.clock;
        let simulated = Arc::new(AtomicU64::new(0));
        let sim = Arc::clone(&simulated);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::InputSample,
            0,
            "input.sample",
            move |ctx| {
                let now = match clock {
                    InputClock::Platform => now_ns(),
                    InputClock::Simulated => {
                        let step = (ctx.frame.dt.max(0.0) * 1e9) as u64;
                        sim.fetch_add(step, Ordering::Relaxed) + step
                    }
                };
                // A poisoned lock means another thread panicked mid-frame; skip the sample.
                let (Ok(mut runtime), Ok(mut raw)) = (runtime.lock(), raw.lock()) else {
                    return;
                };
                runtime.sample(&mut raw, now);
            },
        );
        let runtime = Arc::clone(&self.runtime);
        let raw = Arc::clone(&self.raw);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::LateLatch,
            0,
            "input.late_latch",
            move |_| {
                let now = match clock {
                    InputClock::Platform => now_ns(),
                    // Simulated time moves only with frames, so the latch sees the sample's.
                    InputClock::Simulated => simulated.load(Ordering::Relaxed),
                };
                let (Ok(mut runtime), Ok(mut raw)) = (runtime.lock(), raw.lock()) else {
                    return;
                };
                runtime.late_latch(&mut raw, now);
            },
        );
    }
}
