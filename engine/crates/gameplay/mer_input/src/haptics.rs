//! Haptics playback: effects per player with priorities, scaled by the player's vibration
//! setting and sent to the player's pads as platform rumble.

use std::collections::BTreeMap;

use mer_platform::{DeviceId, HapticsCommand, PlatformError, RawInput};
use serde::{Deserialize, Serialize};

use crate::device::DeviceManager;
use crate::map::PlayerSlot;

/// A rumble: motor strengths 0 to 1 for a duration. The low motor is the heavy one.
/// Envelopes and adaptive triggers are phase 3.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HapticEffect {
    pub low: f32,
    pub high: f32,
    pub duration_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HapticHandle(u64);

/// Where rumble goes. [`RawInput`] is the real one; tests may record instead.
pub trait HapticsSink {
    fn send(&mut self, device: DeviceId, command: HapticsCommand) -> Result<(), PlatformError>;
}

impl HapticsSink for RawInput {
    fn send(&mut self, device: DeviceId, command: HapticsCommand) -> Result<(), PlatformError> {
        self.send_haptics(device, command)
    }
}

#[derive(Clone, Copy, Debug)]
struct Playing {
    handle: HapticHandle,
    player: PlayerSlot,
    effect: HapticEffect,
    intensity: f32,
    priority: u8,
    end_ns: u64,
}

/// Plays effects and drives the pads. Call [`HapticsPlayer::update`] once per frame.
#[derive(Clone, Debug, Default)]
pub struct HapticsPlayer {
    playing: Vec<Playing>,
    next: u64,
    vibration: BTreeMap<PlayerSlot, f32>,
    sent: BTreeMap<DeviceId, (f32, f32)>,
    errors: Vec<String>,
}

impl HapticsPlayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an effect. `intensity` scales it (0 to 1); the player's vibration setting
    /// scales it again. Among overlapping effects the highest priority plays.
    pub fn play(
        &mut self,
        player: PlayerSlot,
        effect: HapticEffect,
        intensity: f32,
        priority: u8,
        now_ns: u64,
    ) -> HapticHandle {
        self.next += 1;
        let handle = HapticHandle(self.next);
        self.playing.push(Playing {
            handle,
            player,
            effect,
            intensity: intensity.clamp(0.0, 1.0),
            priority,
            end_ns: now_ns.saturating_add(u64::from(effect.duration_ms) * 1_000_000),
        });
        handle
    }

    /// Plays a phase 1 pulse at full intensity.
    pub fn play_pulse(
        &mut self,
        player: PlayerSlot,
        pulse: HapticPulse,
        now_ns: u64,
    ) -> HapticHandle {
        let effect = HapticEffect {
            low: pulse.low_freq,
            high: pulse.high_freq,
            duration_ms: (pulse.seconds.max(0.0) * 1000.0) as u32,
        };
        self.play(player, effect, 1.0, 0, now_ns)
    }

    pub fn stop(&mut self, handle: HapticHandle) {
        self.playing.retain(|p| p.handle != handle);
    }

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

    /// Motor strengths a player's pads get now, after every scale.
    pub fn strength(&self, player: PlayerSlot, now_ns: u64) -> (f32, f32) {
        let scale = self.vibration(player);
        self.playing
            .iter()
            .filter(|p| p.player == player && p.end_ns > now_ns)
            .max_by_key(|p| (p.priority, p.handle))
            .map(|p| {
                let k = scale * p.intensity;
                (
                    (p.effect.low * k).clamp(0.0, 1.0),
                    (p.effect.high * k).clamp(0.0, 1.0),
                )
            })
            .unwrap_or((0.0, 0.0))
    }

    /// Ends finished effects and sends each pad the rumble it should have now. Unchanged
    /// pads get nothing; a pad whose rumble ends gets `Stop`.
    pub fn update(&mut self, now_ns: u64, devices: &DeviceManager, sink: &mut dyn HapticsSink) {
        for player in devices.players() {
            let (low, high) = self.strength(player, now_ns);
            let remaining_ms = self
                .playing
                .iter()
                .filter(|p| p.player == player && p.end_ns > now_ns)
                .max_by_key(|p| (p.priority, p.handle))
                .map(|p| ((p.end_ns - now_ns) / 1_000_000).max(1) as u32)
                .unwrap_or(0);
            for pad in devices.pads_for(player) {
                let before = self.sent.get(&pad).copied().unwrap_or((0.0, 0.0));
                let same = (before.0 - low).abs() < 1e-4 && (before.1 - high).abs() < 1e-4;
                if same {
                    continue;
                }
                let off = low <= 0.0 && high <= 0.0;
                let command = if off {
                    HapticsCommand::Stop
                } else {
                    HapticsCommand::Rumble {
                        low,
                        high,
                        duration_ms: remaining_ms,
                    }
                };
                match sink.send(pad, command) {
                    Ok(()) => {
                        self.sent.insert(pad, (low, high));
                    }
                    Err(err) => self.errors.push(err.to_string()),
                }
            }
        }
        self.playing.retain(|p| p.end_ns > now_ns);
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
    use mer_platform::{DeviceDesc, DeviceEvent, DeviceKind};

    const MS: u64 = 1_000_000;

    fn setup() -> (RawInput, DeviceManager, DeviceId) {
        let mut raw = RawInput::headless();
        let pad = raw.connect(DeviceDesc {
            name: "Pad".into(),
            kind: DeviceKind::Gamepad,
            serial: "pad-1".into(),
            virtual_device: false,
            rumble: true,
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
        let hit = HapticEffect {
            low: 1.0,
            high: 0.5,
            duration_ms: 200,
        };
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

    #[test]
    fn higher_priority_effect_wins() {
        let (mut raw, devices, pad) = setup();
        let mut haptics = HapticsPlayer::new();
        let player = PlayerSlot(0);
        let soft = HapticEffect {
            low: 0.2,
            high: 0.2,
            duration_ms: 1000,
        };
        let hard = HapticEffect {
            low: 0.9,
            high: 0.0,
            duration_ms: 100,
        };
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
}
