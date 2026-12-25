//! macOS's gamepad backend (`gamepads-gilrs`, [`crate::GamepadBackend::Gilrs`]): gilrs, wrapped
//! here and nowhere else, buttons and sticks only. SDL3 is the backend on Linux and Windows
//! (PLAT-10), where this module is not built (PLAT-11); PLAT-13 moves macOS to SDL and removes it.
//!
//! gilrs reads IOKit on macOS, and carries the SDL controller mapping database for generic pads. Its dead-zone and
//! jitter filters are off: input applies the player's own dead zones to raw values. Pads are
//! polled when [`crate::RawInput::pump`] runs; a dedicated high-rate input thread is phase 3.

use std::collections::HashMap;
use std::time::SystemTime;

use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Replay, Ticks};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs, GilrsBuilder};

use crate::input::{
    now_ns, DeviceDesc, DeviceId, DeviceKind, HapticsCommand, PadAxis, PadButton, PadMake,
    RawInput, RawInputEvent, RawInputKind,
};
use crate::PlatformError;

pub(crate) struct GilrsPads {
    gilrs: Gilrs,
    ids: HashMap<GamepadId, DeviceId>,
    effects: HashMap<DeviceId, Effect>,
    /// Last D-pad axis value per pad, for pads that report the D-pad as two axes.
    dpad: HashMap<(DeviceId, bool), f32>,
}

impl GilrsPads {
    pub(crate) fn new() -> Result<Self, PlatformError> {
        let gilrs = GilrsBuilder::new()
            .with_default_filters(false)
            .build()
            .map_err(|err| PlatformError::Gamepad(err.to_string()))?;
        Ok(Self {
            gilrs,
            ids: HashMap::new(),
            effects: HashMap::new(),
            dpad: HashMap::new(),
        })
    }

    pub(crate) fn poll(&mut self, input: &mut RawInput) {
        // Pads already connected when gilrs started do not send `Connected`.
        let known: Vec<GamepadId> = self.gilrs.gamepads().map(|(id, _)| id).collect();
        for id in known {
            self.device_for(id, input);
        }
        while let Some(event) = self.gilrs.next_event() {
            let t_ns = engine_time(event.time);
            match event.event {
                EventType::Connected => {
                    self.device_for(event.id, input);
                }
                EventType::Disconnected => {
                    if let Some(device) = self.ids.remove(&event.id) {
                        self.effects.remove(&device);
                        input.disconnect(device);
                    }
                }
                other => {
                    let device = self.device_for(event.id, input);
                    for kind in self.translate(device, other) {
                        input.push(RawInputEvent { device, t_ns, kind });
                    }
                }
            }
        }
    }

    fn device_for(&mut self, id: GamepadId, input: &mut RawInput) -> DeviceId {
        if let Some(device) = self.ids.get(&id) {
            return *device;
        }
        let pad = self.gilrs.gamepad(id);
        let uuid: String = pad
            .uuid()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let device = input.connect(DeviceDesc {
            name: pad.name().to_string(),
            kind: DeviceKind::Gamepad,
            serial: format!("{uuid}:{}", pad.os_name()),
            // gilrs reports what the OS presents; Steam Input's virtual pad is that device.
            virtual_device: pad.os_name().contains("Steam"),
            rumble: pad.is_ff_supported(),
            // gilrs has no motion sensors.
            motion: false,
            handheld: false,
            make: pad
                .vendor_id()
                .map_or_else(|| PadMake::from_name(pad.name()), PadMake::from_vendor),
        });
        self.ids.insert(id, device);
        device
    }

    fn translate(&mut self, device: DeviceId, event: EventType) -> Vec<RawInputKind> {
        match event {
            EventType::ButtonPressed(button, _) | EventType::ButtonReleased(button, _) => {
                let pressed = matches!(event, EventType::ButtonPressed(..));
                map_button(button)
                    .map(|button| vec![RawInputKind::PadButton { button, pressed }])
                    .unwrap_or_default()
            }
            EventType::ButtonChanged(button, value, _) => match map_trigger(button) {
                Some(axis) => vec![RawInputKind::PadAxis {
                    axis,
                    value: value.clamp(0.0, 1.0),
                }],
                None => Vec::new(),
            },
            EventType::AxisChanged(axis, value, _) => match axis {
                Axis::DPadX | Axis::DPadY => self.dpad_axis(device, axis == Axis::DPadX, value),
                _ => map_axis(axis)
                    .map(|axis| {
                        let value = if axis.is_trigger() {
                            value.clamp(0.0, 1.0)
                        } else {
                            value.clamp(-1.0, 1.0)
                        };
                        vec![RawInputKind::PadAxis { axis, value }]
                    })
                    .unwrap_or_default(),
            },
            _ => Vec::new(),
        }
    }

    /// Pads that report the D-pad as axes still give D-pad presses and releases.
    fn dpad_axis(&mut self, device: DeviceId, x: bool, value: f32) -> Vec<RawInputKind> {
        let (negative, positive) = if x {
            (PadButton::DPadLeft, PadButton::DPadRight)
        } else {
            (PadButton::DPadDown, PadButton::DPadUp)
        };
        let old = self.dpad.insert((device, x), value).unwrap_or(0.0);
        let side = |v: f32| {
            if v < -0.5 {
                Some(negative)
            } else if v > 0.5 {
                Some(positive)
            } else {
                None
            }
        };
        let mut out = Vec::new();
        if side(old) != side(value) {
            if let Some(button) = side(old) {
                out.push(RawInputKind::PadButton {
                    button,
                    pressed: false,
                });
            }
            if let Some(button) = side(value) {
                out.push(RawInputKind::PadButton {
                    button,
                    pressed: true,
                });
            }
        }
        out
    }

    pub(crate) fn send_haptics(
        &mut self,
        device: DeviceId,
        cmd: &HapticsCommand,
    ) -> Result<(), PlatformError> {
        let Some((&id, _)) = self.ids.iter().find(|(_, d)| **d == device) else {
            // A simulated device: nothing to drive.
            return Ok(());
        };
        if !self.gilrs.gamepad(id).is_ff_supported() {
            return Ok(());
        }
        // gilrs drives the two body motors only; trigger motors and adaptive triggers have no
        // desktop backend yet, so those commands leave the rumble playing.
        if matches!(
            cmd,
            HapticsCommand::TriggerRumble { .. } | HapticsCommand::TriggerEffect { .. }
        ) {
            return Ok(());
        }
        // Replacing or dropping the old effect stops it.
        self.effects.remove(&device);
        let HapticsCommand::Rumble {
            low,
            high,
            duration_ms,
        } = *cmd
        else {
            return Ok(());
        };
        let magnitude = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        let scheduling = Replay {
            play_for: Ticks::from_ms(duration_ms.max(1)),
            ..Default::default()
        };
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong {
                    magnitude: magnitude(low),
                },
                scheduling,
                envelope: Default::default(),
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak {
                    magnitude: magnitude(high),
                },
                scheduling,
                envelope: Default::default(),
            })
            .gamepads(&[id])
            .repeat(gilrs::ff::Repeat::For(Ticks::from_ms(duration_ms.max(1))))
            .finish(&mut self.gilrs)
            .map_err(|err| PlatformError::Gamepad(err.to_string()))?;
        effect
            .play()
            .map_err(|err| PlatformError::Gamepad(err.to_string()))?;
        self.effects.insert(device, effect);
        Ok(())
    }
}

/// gilrs stamps events with wall time; this moves the stamp onto the engine clock.
fn engine_time(time: SystemTime) -> u64 {
    let age = SystemTime::now()
        .duration_since(time)
        .map(|age| u64::try_from(age.as_nanos()).unwrap_or(0))
        .unwrap_or(0);
    now_ns().saturating_sub(age)
}

pub(crate) fn map_button(button: Button) -> Option<PadButton> {
    Some(match button {
        Button::South => PadButton::South,
        Button::East => PadButton::East,
        Button::West => PadButton::West,
        Button::North => PadButton::North,
        Button::Start => PadButton::Start,
        Button::Select => PadButton::Select,
        Button::Mode => PadButton::Guide,
        Button::LeftTrigger => PadButton::LeftShoulder,
        Button::RightTrigger => PadButton::RightShoulder,
        Button::LeftThumb => PadButton::LeftStick,
        Button::RightThumb => PadButton::RightStick,
        Button::DPadUp => PadButton::DPadUp,
        Button::DPadDown => PadButton::DPadDown,
        Button::DPadLeft => PadButton::DPadLeft,
        Button::DPadRight => PadButton::DPadRight,
        // The analog triggers arrive as axes through `ButtonChanged`.
        Button::LeftTrigger2 | Button::RightTrigger2 => return None,
        Button::C | Button::Z | Button::Unknown => return None,
    })
}

fn map_trigger(button: Button) -> Option<PadAxis> {
    match button {
        Button::LeftTrigger2 => Some(PadAxis::LeftTrigger),
        Button::RightTrigger2 => Some(PadAxis::RightTrigger),
        _ => None,
    }
}

pub(crate) fn map_axis(axis: Axis) -> Option<PadAxis> {
    match axis {
        Axis::LeftStickX => Some(PadAxis::LeftX),
        Axis::LeftStickY => Some(PadAxis::LeftY),
        Axis::RightStickX => Some(PadAxis::RightX),
        Axis::RightStickY => Some(PadAxis::RightY),
        Axis::LeftZ => Some(PadAxis::LeftTrigger),
        Axis::RightZ => Some(PadAxis::RightTrigger),
        Axis::DPadX | Axis::DPadY | Axis::Unknown => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gilrs_names_map_to_engine_names() {
        assert_eq!(map_button(Button::South), Some(PadButton::South));
        assert_eq!(map_button(Button::Mode), Some(PadButton::Guide));
        assert_eq!(
            map_button(Button::LeftTrigger),
            Some(PadButton::LeftShoulder)
        );
        assert_eq!(map_button(Button::LeftTrigger2), None);
        assert_eq!(
            map_trigger(Button::RightTrigger2),
            Some(PadAxis::RightTrigger)
        );
        assert_eq!(map_axis(Axis::RightStickY), Some(PadAxis::RightY));
        assert_eq!(map_axis(Axis::DPadX), None);
    }

    #[test]
    fn gilrs_pads_are_send() {
        fn assert_send<T: Send>() {}
        assert_send::<GilrsPads>();
        assert_send::<RawInput>();
    }
}
