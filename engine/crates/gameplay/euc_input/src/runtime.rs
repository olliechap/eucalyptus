//! The input runtime and its kernel plugin: each frame, pump the platform, drain events up to
//! the sample time, route them to players, evaluate actions, record, and drive haptics.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_platform::{now_ns, DeviceEvent, RawInput, RawInputEvent};
use euc_reflect::CVarRegistry;

use crate::assemble::InputFrameAssembler;
use crate::device::DeviceManager;
use crate::frame::InputFrame;
use crate::haptics::HapticsPlayer;
use crate::map::{ActionMap, PlayerSlot};
use crate::modifier::InputTuning;
use crate::record::{InputRecorder, InputRecording};

/// Everything input keeps between frames.
pub struct InputRuntime {
    pub map: ActionMap,
    pub devices: DeviceManager,
    pub haptics: HapticsPlayer,
    pub recorder: InputRecorder,
    /// Builds each player's [`InputFrame`] per tick when set: every sample feeds it.
    pub frames: Option<InputFrameAssembler>,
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
            events: Vec::new(),
            device_events: Vec::new(),
            now_ns: 0,
        }
    }

    /// Applies a player's tuning: dead zones, curves, look, vibration and binding preset.
    pub fn apply_tuning(&mut self, player: PlayerSlot, tuning: InputTuning) {
        self.haptics.set_vibration(player, tuning.vibration);
        self.map.set_preset(player, &tuning.bindings_preset);
        self.map.set_tuning(player, tuning);
    }

    /// Reads the `input.*` cvars player settings wrote and applies them to every player.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        let tuning = InputTuning::from_cvars(cvars);
        for player in self.devices.players() {
            self.haptics.set_vibration(player, tuning.vibration);
            self.map.set_preset(player, &tuning.bindings_preset);
        }
        self.map.set_default_tuning(tuning);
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
        for event in devices {
            self.devices.handle(event);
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
        for (player, events) in by_player {
            self.map.process(player, &events, now_ns);
            if let Some(frames) = self.frames.as_mut() {
                frames.observe(&self.map, player, now_ns);
            }
        }
    }

    /// Every player's frame for `tick`, which starts at `tick_start_ns` and lasts
    /// `tick_dt_ns`, in player order. Empty without an assembler.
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
        players
            .into_iter()
            .map(|p| (p, frames.assemble(p, tick, tick_start_ns, tick_dt_ns)))
            .collect()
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

/// Which clock the plugin samples at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputClock {
    /// The platform's monotonic clock, the one event timestamps use.
    Platform,
    /// The sum of frame times, for headless runs that inject events at known times.
    Simulated,
}

/// Registers `input.sample` in the kernel's `InputSample` phase.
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
        let mut simulated_ns: u64 = 0;
        app.frame_loop_mut().add_phase_callback(
            FramePhase::InputSample,
            0,
            "input.sample",
            move |ctx| {
                let now = match clock {
                    InputClock::Platform => now_ns(),
                    InputClock::Simulated => {
                        simulated_ns += (ctx.frame.dt.max(0.0) * 1e9) as u64;
                        simulated_ns
                    }
                };
                // A poisoned lock means another thread panicked mid-frame; skip the sample.
                let (Ok(mut runtime), Ok(mut raw)) = (runtime.lock(), raw.lock()) else {
                    return;
                };
                runtime.sample(&mut raw, now);
            },
        );
    }
}
