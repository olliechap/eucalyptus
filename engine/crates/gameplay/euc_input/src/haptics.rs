//! Haptics playback: rumble effects per player with envelopes and priorities, mixed, scaled by
//! the player's vibration setting and sent to the player's pads as platform rumble.
//!
//! A game says how its events rumble with [`HapticCue`]s and plays them with
//! [`HapticsPlayer::play_cue`]; [`LowWarning`] cues a rumble once as a value such as grip or
//! health runs low. Everything else is here: the envelope over each effect's duration, the mix
//! of what is playing, the `input.haptics.vibration` scale (0 is off: the pads stop and get
//! nothing more), and sending each pad its rumble only when it changes. Authored effects with a
//! track per motor and adaptive-trigger effects are [`HapticAsset`]s
//! ([`HapticsPlayer::play_asset`]); each pad gets what its [`HapticCaps`] can play.
//!
//! A player on a phone's touch screen feels the same rumble through the phone's own vibration
//! where the browser allows it (INPUT-23): the mix of the body motors, as time on and off.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_platform::{
    DeviceId, DeviceKind, HapticsCommand, PadTriggerEffect, PlatformError, PointerKind, RawInput,
    Side,
};
use serde::{Deserialize, Serialize};

use crate::device::DeviceManager;
use crate::haptic_asset::{HapticAsset, HapticCaps, TriggerEffect};
use crate::map::PlayerSlot;
use crate::phone_haptics::{pattern, PhoneState};

/// How an effect's strength rises and falls over its duration: up from nothing over
/// `attack_ms`, full until `release_ms` before the end, then down to nothing. Both 0 (the
/// default) is a flat rumble. When the two are longer than the effect, it peaks below full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HapticEnvelope {
    pub attack_ms: u32,
    pub release_ms: u32,
}

impl HapticEnvelope {
    /// No attack or release.
    pub const FLAT: Self = Self {
        attack_ms: 0,
        release_ms: 0,
    };

    /// The share of full strength, 0 to 1, `elapsed_ms` into an effect `duration_ms` long.
    pub fn level(&self, elapsed_ms: f32, duration_ms: u32) -> f32 {
        let d = duration_ms as f32;
        if !(0.0..d).contains(&elapsed_ms) {
            return 0.0;
        }
        let up = if self.attack_ms > 0 {
            elapsed_ms / self.attack_ms as f32
        } else {
            1.0
        };
        let down = if self.release_ms > 0 {
            (d - elapsed_ms) / self.release_ms as f32
        } else {
            1.0
        };
        up.min(down).clamp(0.0, 1.0)
    }
}

/// A rumble: motor strengths 0 to 1 for a duration, shaped by an envelope. The low motor is the
/// heavy one. A [`HapticAsset`] adds a track per motor, trigger motors and adaptive triggers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HapticEffect {
    pub low: f32,
    pub high: f32,
    pub duration_ms: u32,
    #[serde(default)]
    pub envelope: HapticEnvelope,
}

impl HapticEffect {
    /// A flat rumble.
    pub const fn new(low: f32, high: f32, duration_ms: u32) -> Self {
        Self {
            low,
            high,
            duration_ms,
            envelope: HapticEnvelope::FLAT,
        }
    }

    /// The same rumble rising over `attack_ms` and falling over the last `release_ms`.
    pub const fn with_envelope(mut self, attack_ms: u32, release_ms: u32) -> Self {
        self.envelope = HapticEnvelope {
            attack_ms,
            release_ms,
        };
        self
    }

    /// Motor strengths `elapsed_ms` after the effect started, before any scale.
    pub fn strength_at(&self, elapsed_ms: f32) -> (f32, f32) {
        let k = self.envelope.level(elapsed_ms, self.duration_ms);
        (self.low * k, self.high * k)
    }
}

/// How something rumbles: an effect, how strong (0 to 1) and its priority. A game keeps one
/// for each event that rumbles and plays it with [`HapticsPlayer::play_cue`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HapticCue {
    pub effect: HapticEffect,
    pub intensity: f32,
    pub priority: u8,
}

impl HapticCue {
    /// `effect` at full strength.
    pub const fn new(effect: HapticEffect, priority: u8) -> Self {
        Self {
            effect,
            intensity: 1.0,
            priority,
        }
    }

    /// The same cue at `intensity`.
    pub const fn at(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self
    }
}

/// A warning that fires once as a value falls under `below`, and again only after the value
/// has been back at `rearm` or over, or has gone (`None`, such as between rounds). For grip,
/// health or fuel running low, so a value that hovers at the line does not buzz on and on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowWarning {
    pub below: f32,
    pub rearm: f32,
    armed: bool,
}

impl LowWarning {
    pub const fn new(below: f32, rearm: f32) -> Self {
        Self {
            below,
            rearm,
            armed: true,
        }
    }

    /// Takes this frame's value. True on the frame the warning fires.
    pub fn update(&mut self, value: Option<f32>) -> bool {
        match value {
            Some(v) if v < self.below && self.armed => {
                self.armed = false;
                true
            }
            Some(v) if v >= self.rearm => {
                self.armed = true;
                false
            }
            None => {
                self.armed = true;
                false
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HapticHandle(u64);

/// Where rumble goes. [`RawInput`] is the real one; tests may record instead.
pub trait HapticsSink {
    fn send(&mut self, device: DeviceId, command: HapticsCommand) -> Result<(), PlatformError>;

    /// Whether the player last used a touch screen, whose phone may vibrate (INPUT-23).
    fn touch_in_use(&self) -> bool {
        false
    }

    /// Vibrates the phone: milliseconds on, off, on and so on, in place of what was playing.
    /// Empty stops it.
    fn vibrate(&mut self, pattern_ms: &[u32]) {
        let _ = pattern_ms;
    }
}

impl HapticsSink for RawInput {
    fn send(&mut self, device: DeviceId, command: HapticsCommand) -> Result<(), PlatformError> {
        self.send_haptics(device, command)
    }

    fn touch_in_use(&self) -> bool {
        self.pointer_kind() == PointerKind::Touch
    }

    fn vibrate(&mut self, pattern_ms: &[u32]) {
        RawInput::vibrate(self, pattern_ms);
    }
}

#[derive(Clone, Debug)]
struct Playing {
    handle: HapticHandle,
    player: PlayerSlot,
    asset: Arc<HapticAsset>,
    intensity: f32,
    priority: u8,
    start_ns: u64,
    end_ns: u64,
}

impl Playing {
    fn elapsed_ms(&self, now_ns: u64) -> f32 {
        now_ns.saturating_sub(self.start_ns) as f32 / 1e6
    }

    fn motors(&self, now_ns: u64) -> [f32; 4] {
        self.asset
            .motors_at(self.elapsed_ms(now_ns))
            .map(|m| m * self.intensity)
    }

    fn two_motors(&self, now_ns: u64, adaptive: bool) -> [f32; 2] {
        self.asset
            .two_motors_at(self.elapsed_ms(now_ns), adaptive)
            .map(|m| m * self.intensity)
    }

    fn effect(&self, side: Side) -> TriggerEffect {
        match side {
            Side::Left => self.asset.left_effect,
            Side::Right => self.asset.right_effect,
        }
    }
}

/// What one pad was last sent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PadState {
    body: [f32; 2],
    triggers: [f32; 2],
    effects: [PadTriggerEffect; 2],
}

impl PadState {
    fn is_off(&self) -> bool {
        self.body == [0.0; 2]
            && self.triggers == [0.0; 2]
            && self.effects == [PadTriggerEffect::Off; 2]
    }
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

/// Plays effects and drives the pads. Call [`HapticsPlayer::update`] once per frame
/// ([`crate::InputRuntime::sample`] does).
///
/// The mix: of the effects playing for a player, the highest priority plays, and effects at
/// that priority mix, each motor taking the strongest. Then the player's vibration setting
/// scales the result.
#[derive(Clone, Debug, Default)]
pub struct HapticsPlayer {
    playing: Vec<Playing>,
    next: u64,
    vibration: BTreeMap<PlayerSlot, f32>,
    caps: BTreeMap<DeviceId, HapticCaps>,
    sent: BTreeMap<DeviceId, PadState>,
    phone: PhoneState,
    errors: Vec<String>,
}

impl HapticsPlayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an effect. `intensity` scales it (0 to 1); the player's vibration setting
    /// scales it again. Among overlapping effects the highest priority plays, and effects at
    /// one priority mix.
    pub fn play(
        &mut self,
        player: PlayerSlot,
        effect: HapticEffect,
        intensity: f32,
        priority: u8,
        now_ns: u64,
    ) -> HapticHandle {
        self.play_asset(
            player,
            Arc::new(HapticAsset::from(effect)),
            intensity,
            priority,
            now_ns,
        )
    }

    /// Starts an asset, mixed with everything else the same way as [`HapticsPlayer::play`].
    pub fn play_asset(
        &mut self,
        player: PlayerSlot,
        asset: Arc<HapticAsset>,
        intensity: f32,
        priority: u8,
        now_ns: u64,
    ) -> HapticHandle {
        self.next += 1;
        let handle = HapticHandle(self.next);
        let end_ns = now_ns.saturating_add(u64::from(asset.duration_ms) * 1_000_000);
        self.playing.push(Playing {
            handle,
            player,
            asset,
            intensity: intensity.clamp(0.0, 1.0),
            priority,
            start_ns: now_ns,
            end_ns,
        });
        handle
    }

    /// What a pad can play beyond two body motors. A pad without caps gets two motors.
    pub fn set_caps(&mut self, pad: DeviceId, caps: HapticCaps) {
        self.caps.insert(pad, caps);
    }

    pub fn caps(&self, pad: DeviceId) -> HapticCaps {
        self.caps.get(&pad).copied().unwrap_or_default()
    }

    /// Starts a cue's effect at its intensity and priority.
    pub fn play_cue(&mut self, player: PlayerSlot, cue: HapticCue, now_ns: u64) -> HapticHandle {
        self.play(player, cue.effect, cue.intensity, cue.priority, now_ns)
    }

    /// Plays a phase 1 pulse at full intensity.
    pub fn play_pulse(
        &mut self,
        player: PlayerSlot,
        pulse: HapticPulse,
        now_ns: u64,
    ) -> HapticHandle {
        let effect = HapticEffect::new(
            pulse.low_freq,
            pulse.high_freq,
            (pulse.seconds.max(0.0) * 1000.0) as u32,
        );
        self.play(player, effect, 1.0, 0, now_ns)
    }

    pub fn stop(&mut self, handle: HapticHandle) {
        self.playing.retain(|p| p.handle != handle);
    }

    /// Stops everything a player has playing, such as when the game pauses.
    pub fn stop_all(&mut self, player: PlayerSlot) {
        self.playing.retain(|p| p.player != player);
    }

    /// The player's vibration setting, 0 to 1 (`input.haptics.vibration` / 100). 0 is off.
    pub fn set_vibration(&mut self, player: PlayerSlot, scale: f32) {
        self.vibration.insert(player, scale.clamp(0.0, 1.0));
    }

    pub fn vibration(&self, player: PlayerSlot) -> f32 {
        self.vibration.get(&player).copied().unwrap_or(1.0)
    }

    /// The effects that play for a player now: those at the highest priority still running.
    fn top(&self, player: PlayerSlot, now_ns: u64) -> impl Iterator<Item = &Playing> {
        let live = move |p: &&Playing| p.player == player && p.end_ns > now_ns;
        let top = self.playing.iter().filter(live).map(|p| p.priority).max();
        self.playing
            .iter()
            .filter(live)
            .filter(move |p| Some(p.priority) == top)
    }

    /// Body motor strengths a player's pads get now, after the envelopes, the mix and every
    /// scale.
    pub fn strength(&self, player: PlayerSlot, now_ns: u64) -> (f32, f32) {
        let [low, high, _, _] = self.motors(player, now_ns);
        (low, high)
    }

    /// All four motors (low, high, left and right trigger) after the mix and every scale.
    pub fn motors(&self, player: PlayerSlot, now_ns: u64) -> [f32; 4] {
        let scale = self.vibration(player);
        let mut out = [0.0f32; 4];
        for p in self.top(player, now_ns) {
            for (o, m) in out.iter_mut().zip(p.motors(now_ns)) {
                *o = o.max(m);
            }
        }
        out.map(|m| (m * scale).clamp(0.0, 1.0))
    }

    /// What a pad with `caps` gets now.
    fn pad_state(&self, player: PlayerSlot, now_ns: u64, caps: HapticCaps) -> PadState {
        let scale = self.vibration(player);
        let mut state = PadState::default();
        if caps.trigger_motors {
            let [low, high, left, right] = self.motors(player, now_ns);
            state.body = [low, high];
            state.triggers = [left, right];
        } else {
            for p in self.top(player, now_ns) {
                for (o, m) in state
                    .body
                    .iter_mut()
                    .zip(p.two_motors(now_ns, caps.adaptive_triggers))
                {
                    *o = o.max(m);
                }
            }
            state.body = state.body.map(|m| (m * scale).clamp(0.0, 1.0));
        }
        // Each trigger takes the newest top-priority effect that does anything; without
        // adaptive triggers a vibration goes to that trigger's motor instead.
        for (i, side) in [Side::Left, Side::Right].into_iter().enumerate() {
            let Some(p) = self
                .top(player, now_ns)
                .filter(|p| p.effect(side) != TriggerEffect::Off)
                .max_by_key(|p| (p.start_ns, p.handle))
            else {
                continue;
            };
            let k = p.intensity * scale;
            if caps.adaptive_triggers {
                state.effects[i] = p.effect(side).scaled(k);
            } else if caps.trigger_motors {
                let v = (p.effect(side).fallback_strength() * k).clamp(0.0, 1.0);
                state.triggers[i] = state.triggers[i].max(v);
            }
        }
        state
    }

    /// Ends finished effects and sends each pad the rumble it should have now. Unchanged
    /// pads get nothing; a pad whose rumble ends, or whose player turned vibration off, gets
    /// `Stop`, and so does one that stopped driving the player it rumbled for (INPUT-22).
    pub fn update(&mut self, now_ns: u64, devices: &DeviceManager, sink: &mut dyn HapticsSink) {
        for (pad, sent) in &mut self.sent {
            if sent.is_off() || devices.player_for(*pad).is_some() || !devices.is_connected(*pad) {
                continue;
            }
            match sink.send(*pad, HapticsCommand::Stop) {
                Ok(()) => *sent = PadState::default(),
                Err(err) => self.errors.push(err.to_string()),
            }
        }
        for player in devices.players() {
            let remaining_ms = self
                .top(player, now_ns)
                .map(|p| ((p.end_ns - now_ns) / 1_000_000).max(1) as u32)
                .max()
                .unwrap_or(0);
            for pad in devices.pads_for(player) {
                let want = self.pad_state(player, now_ns, self.caps(pad));
                let before = self.sent.get(&pad).copied().unwrap_or_default();
                let mut commands = Vec::new();
                if want.is_off() {
                    if !before.is_off() {
                        commands.push(HapticsCommand::Stop);
                    }
                } else {
                    if !near(before.body, want.body) {
                        commands.push(HapticsCommand::Rumble {
                            low: want.body[0],
                            high: want.body[1],
                            duration_ms: remaining_ms.max(1),
                        });
                    }
                    if !near(before.triggers, want.triggers) {
                        commands.push(HapticsCommand::TriggerRumble {
                            left: want.triggers[0],
                            right: want.triggers[1],
                            duration_ms: remaining_ms.max(1),
                        });
                    }
                    for (i, side) in [Side::Left, Side::Right].into_iter().enumerate() {
                        if before.effects[i] != want.effects[i] {
                            commands.push(HapticsCommand::TriggerEffect {
                                side,
                                effect: want.effects[i],
                            });
                        }
                    }
                }
                let mut ok = true;
                for command in commands {
                    if let Err(err) = sink.send(pad, command) {
                        self.errors.push(err.to_string());
                        ok = false;
                    }
                }
                if ok {
                    self.sent.insert(pad, want);
                }
            }
        }
        self.update_phone(now_ns, devices, sink);
        self.playing.retain(|p| p.end_ns > now_ns);
    }

    /// Sends the phone the rumble of the player who touches its screen, when it changes or the
    /// last pattern ran out before the effects did. A player on a pad or a mouse gets none.
    fn update_phone(&mut self, now_ns: u64, devices: &DeviceManager, sink: &mut dyn HapticsSink) {
        let player = devices
            .player_for(DeviceId::MOUSE)
            .filter(|&p| sink.touch_in_use() && devices.last_kind(p) != Some(DeviceKind::Gamepad))
            .filter(|&p| self.vibration(p) > 0.0);
        let end_ns = player.and_then(|p| self.top(p, now_ns).map(|e| e.end_ns).max());
        let (Some(player), Some(end_ns)) = (player, end_ns) else {
            if self.phone.playing.take().is_some() {
                sink.vibrate(&[]);
            }
            return;
        };
        // Which effects, and how strong the player has them, as one number.
        let mix = |hash: u64, value: u64| (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        let playing = self
            .top(player, now_ns)
            .fold(u64::from(self.vibration(player).to_bits()), |hash, p| {
                mix(hash, p.handle.0)
            });
        if self.phone.playing == Some(playing) && now_ns < self.phone.until_ns {
            return;
        }
        let left_ms = u32::try_from((end_ns - now_ns).div_ceil(1_000_000)).unwrap_or(u32::MAX);
        let (pattern_ms, covered_ms) = pattern(left_ms, |ms| {
            let at_ns = now_ns + u64::from(ms) * 1_000_000;
            let [low, high] = self.pad_state(player, at_ns, HapticCaps::default()).body;
            low.max(high)
        });
        self.phone = PhoneState {
            playing: Some(playing),
            until_ns: now_ns + u64::from(covered_ms) * 1_000_000,
        };
        sink.vibrate(&pattern_ms);
    }

    /// Send failures since the last call.
    pub fn drain_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }
}

/// The phase 1 haptic pulse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HapticPulse {
    pub low_freq: f32,
    pub high_freq: f32,
    pub seconds: f32,
}

/// The phase 1 queue. [`HapticsPlayer::play_pulse`] plays what it drains.
#[derive(Clone, Debug, Default)]
pub struct HapticQueue {
    pulses: Vec<HapticPulse>,
}

impl HapticQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, pulse: HapticPulse) {
        self.pulses.push(pulse);
    }

    pub fn drain(&mut self) -> Vec<HapticPulse> {
        std::mem::take(&mut self.pulses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::{DeviceDesc, DeviceEvent, DeviceKind};

    const MS: u64 = 1_000_000;

    fn setup() -> (RawInput, DeviceManager, DeviceId) {
        let mut raw = RawInput::headless();
        let pad = raw.connect(DeviceDesc {
            name: "Pad".into(),
            kind: DeviceKind::Gamepad,
            serial: "pad-1".into(),
            virtual_device: false,
            rumble: true,
            motion: false,
            handheld: false,
            make: euc_platform::PadMake::default(),
        });
        let mut devices = DeviceManager::new();
        let mut events = Vec::new();
        raw.drain_device_events(&mut events);
        for event in &events {
            devices.handle(event);
        }
        assert!(matches!(events[0], DeviceEvent::Added(_)));
        (raw, devices, pad)
    }

    #[test]
    fn vibration_scales_rumble_and_zero_means_off() {
        let (mut raw, devices, pad) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        haptics.set_vibration(player, 0.4);
        let hit = HapticEffect::new(1.0, 0.5, 200);
        haptics.play(player, hit, 0.5, 1, 0);
        haptics.update(0, &devices, &mut raw);
        assert_eq!(
            raw.sent_haptics(),
            &[(
                pad,
                HapticsCommand::Rumble {
                    low: 0.2,
                    high: 0.1,
                    duration_ms: 200
                }
            )]
        );
        // Nothing changed: nothing sent.
        haptics.update(50 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_haptics().len(), 1);
        // The effect ends: the pad stops.
        haptics.update(250 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_haptics()[1], (pad, HapticsCommand::Stop));

        // At 0% nothing rumbles.
        raw.clear_sent_haptics();
        haptics.set_vibration(player, 0.0);
        haptics.play(player, hit, 1.0, 1, 300 * MS);
        haptics.update(300 * MS, &devices, &mut raw);
        assert!(raw.sent_haptics().is_empty());
    }

    fn touch(raw: &mut RawInput, devices: &mut DeviceManager) {
        let event = euc_platform::RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns: 1,
            kind: euc_platform::RawInputKind::Touch {
                id: 1,
                phase: euc_platform::TouchPhase::Started,
                x: 10.0,
                y: 10.0,
                primary: false,
            },
        };
        raw.push(event);
        devices.note(&event);
    }

    #[test]
    fn a_player_on_a_touch_screen_feels_it_through_the_phone() {
        let (mut raw, mut devices, _) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        let hit = HapticEffect::new(1.0, 0.5, 200);
        // On a mouse: the pad rumbles as it always has, and no phone does.
        haptics.play(player, hit, 1.0, 1, 0);
        haptics.update(0, &devices, &mut raw);
        assert_eq!(raw.sent_haptics().len(), 1);
        assert!(raw.sent_vibrations().is_empty());

        touch(&mut raw, &mut devices);
        haptics.update(50 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations(), [vec![150]]);
        // Nothing changed: nothing sent. It ends: the phone stops, once.
        haptics.update(100 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations().len(), 1);
        haptics.update(250 * MS, &devices, &mut raw);
        haptics.update(260 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations(), [vec![150], vec![]]);

        // Half strength is half the time on; a second effect replaces the pattern, and
        // stopping everything stops the phone.
        haptics.set_vibration(player, 0.5);
        haptics.play(player, HapticEffect::new(1.0, 0.0, 80), 1.0, 1, 300 * MS);
        haptics.update(300 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations()[2], [20, 20, 20]);
        haptics.play(player, HapticEffect::new(1.0, 0.0, 40), 1.0, 2, 310 * MS);
        haptics.update(310 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations()[3], [20]);
        haptics.stop_all(player);
        haptics.update(320 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations().len(), 5);
        assert!(raw.sent_vibrations()[4].is_empty());

        // Off means off, and turning it off stops what plays.
        haptics.play(player, hit, 1.0, 1, 400 * MS);
        haptics.update(400 * MS, &devices, &mut raw);
        haptics.set_vibration(player, 0.0);
        haptics.update(410 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations().len(), 7);
        assert!(raw.sent_vibrations()[6].is_empty());
        haptics.play(player, hit, 1.0, 1, 420 * MS);
        haptics.update(420 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_vibrations().len(), 7);
    }

    #[test]
    fn a_long_weak_rumble_is_sent_again_as_its_pattern_runs_out() {
        let (mut raw, mut devices, _) = setup();
        touch(&mut raw, &mut devices);
        let mut haptics = HapticsPlayer::new();
        haptics.play(PlayerSlot(0), HapticEffect::new(0.5, 0.0, 5000), 1.0, 0, 0);
        for frame in 0..320 {
            haptics.update(frame * 16 * MS, &devices, &mut raw);
        }
        let sent = raw.sent_vibrations();
        assert_eq!(sent.len(), 4, "three patterns and a stop: {sent:?}");
    }

    #[test]
    fn higher_priority_effect_wins() {
        let (mut raw, devices, pad) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        let soft = HapticEffect::new(0.2, 0.2, 1000);
        let hard = HapticEffect::new(0.9, 0.0, 100);
        haptics.play(player, soft, 1.0, 0, 0);
        let h = haptics.play(player, hard, 1.0, 5, 0);
        assert_eq!(haptics.strength(player, 0), (0.9, 0.0));
        haptics.stop(h);
        assert_eq!(haptics.strength(player, 0), (0.2, 0.2));
        haptics.update(0, &devices, &mut raw);
        assert!(matches!(
            raw.sent_haptics()[0],
            (p, HapticsCommand::Rumble { .. }) if p == pad
        ));
    }
    #[test]
    fn turning_vibration_off_stops_a_rumble_at_once() {
        let (mut raw, devices, pad) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        haptics.play(player, HapticEffect::new(0.8, 0.8, 1000), 1.0, 0, 0);
        haptics.update(0, &devices, &mut raw);
        haptics.set_vibration(player, 0.0);
        haptics.update(10 * MS, &devices, &mut raw);
        assert_eq!(
            raw.sent_haptics().last(),
            Some(&(pad, HapticsCommand::Stop))
        );
        // Nothing more while it stays off; on again, the rest of the effect plays.
        haptics.update(20 * MS, &devices, &mut raw);
        assert_eq!(raw.sent_haptics().len(), 2);
        haptics.set_vibration(player, 1.0);
        haptics.update(30 * MS, &devices, &mut raw);
        assert!(matches!(
            raw.sent_haptics().last(),
            Some((_, HapticsCommand::Rumble { low, .. })) if (*low - 0.8).abs() < 1e-6
        ));
    }

    #[test]
    fn an_envelope_rises_holds_and_falls() {
        let swell = HapticEffect::new(0.6, 0.3, 1000).with_envelope(200, 400);
        let at = |ms: f32| swell.strength_at(ms);
        assert_eq!(at(0.0), (0.0, 0.0));
        assert_eq!(at(100.0), (0.3, 0.15));
        assert_eq!(at(200.0), (0.6, 0.3));
        assert_eq!(at(600.0), (0.6, 0.3));
        assert_eq!(at(800.0), (0.3, 0.15));
        assert_eq!(at(1000.0), (0.0, 0.0));
        // Flat is full from start to end.
        let flat = HapticEffect::new(1.0, 0.5, 100);
        assert_eq!(flat.strength_at(0.0), (1.0, 0.5));
        assert_eq!(flat.strength_at(99.0), (1.0, 0.5));
        assert_eq!(flat.strength_at(100.0), (0.0, 0.0));
        // Attack and release longer than the effect peak below full.
        let short = HapticEnvelope {
            attack_ms: 100,
            release_ms: 100,
        };
        assert!((short.level(50.0, 100) - 0.5).abs() < 1e-6);

        // The pad follows the envelope frame by frame, scaled by vibration.
        let (mut raw, devices, pad) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        haptics.set_vibration(player, 0.5);
        haptics.play(player, swell, 1.0, 0, 0);
        let mut lows = Vec::new();
        for ms in [0, 100, 200, 600, 800, 1000] {
            haptics.update(ms * MS, &devices, &mut raw);
            lows.push(haptics.strength(player, ms * MS).0);
        }
        assert_eq!(lows, [0.0, 0.15, 0.3, 0.3, 0.15, 0.0]);
        let sent: Vec<_> = raw.sent_haptics().iter().map(|(_, c)| *c).collect();
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert_eq!(sent[3], HapticsCommand::Stop);
        assert!(raw.sent_haptics().iter().all(|(d, _)| *d == pad));
    }

    #[test]
    fn effects_at_one_priority_mix_and_a_higher_one_plays_alone() {
        let player = PlayerSlot(0);
        let mut haptics = HapticsPlayer::new();
        let thud = HapticEffect::new(0.6, 0.1, 300);
        let buzz = HapticEffect::new(0.0, 0.4, 500);
        haptics.play(player, thud, 1.0, 1, 0);
        haptics.play(player, buzz, 1.0, 1, 0);
        assert_eq!(haptics.strength(player, 0), (0.6, 0.4));
        // The thud ends: the buzz goes on alone.
        assert_eq!(haptics.strength(player, 300 * MS), (0.0, 0.4));
        // A higher priority silences both while it plays.
        let slam = HapticCue::new(HapticEffect::new(1.0, 0.8, 100), 4).at(0.5);
        haptics.play_cue(player, slam, 350 * MS);
        assert_eq!(haptics.strength(player, 350 * MS), (0.5, 0.4));
        assert_eq!(haptics.strength(player, 450 * MS), (0.0, 0.4));
        // Another player's effects are its own.
        assert_eq!(haptics.strength(PlayerSlot(1), 0), (0.0, 0.0));
    }

    #[test]
    fn a_low_warning_fires_once_until_the_value_recovers() {
        let mut grip = LowWarning::new(25.0, 40.0);
        let fired: Vec<bool> = [
            Some(30.0),
            Some(24.0),
            Some(20.0),
            Some(30.0),
            Some(10.0),
            Some(41.0),
            Some(10.0),
            None,
            Some(5.0),
        ]
        .into_iter()
        .map(|v| grip.update(v))
        .collect();
        assert_eq!(
            fired,
            [false, true, false, false, false, false, true, false, true]
        );
    }

    #[test]
    fn effects_read_as_data_with_a_flat_envelope_by_default() {
        let cue: HapticCue = euc_reflect::from_ron(
            "(effect: (low: 1.0, high: 0.4, duration_ms: 350), intensity: 0.5, priority: 4)",
        )
        .unwrap();
        assert_eq!(
            cue,
            HapticCue::new(HapticEffect::new(1.0, 0.4, 350), 4).at(0.5)
        );
        let swell: HapticEffect = euc_reflect::from_ron(
            "(low: 0.3, high: 0.0, duration_ms: 3000, envelope: (attack_ms: 500, release_ms: 1000))",
        )
        .unwrap();
        assert_eq!(
            swell,
            HapticEffect::new(0.3, 0.0, 3000).with_envelope(500, 1000)
        );
    }
}
