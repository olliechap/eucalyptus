//! `euc_input`: raw device events in, named actions out.
//!
//! - [`ActionMap`] maps timestamped [`euc_platform::RawInputEvent`]s through a stack of
//!   [`InputContext`]s to per-player [`ActionState`]s. Button, 1D and 2D actions; composite
//!   bindings; modifiers ([`DeadZone`] radial and axial, [`ResponseCurve`], scale, invert, and
//!   the player's own tuning from the `input.*` settings); timestamp-driven [`Trigger`]s.
//! - Contexts have priorities and a [`ConsumePolicy`]. A menu pushed over play with
//!   `ConsumePolicy::All` gets the stick and the buttons; play sees nothing, and an action held
//!   when the menu opened is `Canceled`.
//! - Rebinding listens for keys, mouse buttons, pad buttons, triggers and sticks, detects
//!   conflicts and offers a swap, refuses to strip a required action, and keeps keyboard and
//!   gamepad overrides apart in a [`BindingProfile`].
//! - [`HapticsPlayer`] plays rumble effects with envelopes and priorities, mixes what plays at
//!   the top priority, scales it by the player's vibration setting (0 is off) and sends it to
//!   the player's pads through platform haptics. A game says how its events rumble with
//!   [`HapticCue`]s, and [`LowWarning`] cues one once as a value runs low.
//! - [`InputRecorder`] records raw samples; [`InputRuntime::replay`] reproduces every action
//!   state bit for bit.
//! - [`InputPlugin`] samples devices once per frame in the kernel's `InputSample` phase, and
//!   late-latches look for the camera in its `LateLatch` phase ([`LookLatch`]).
//! - [`InputFrame`] is one player's input for one tick (buttons, edges with [`SubTick`] times,
//!   quantised axes, absolute view angles, aim assist, device kind, flags) with a bit-packed
//!   codec that delta-codes against the previous frame, packs redundant frames for netcode,
//!   and is checked against an [`InputSchema`] hash. [`InputFrameRecorder`] records frame
//!   streams in the same encoding, and [`InputSource`] plays them (or bots) back.
//!
//! - [`InputFrameAssembler`] builds each player's [`InputFrame`] every tick from the action map,
//!   with edges past three spilling into the next frame; [`InputRuntime::assemble_frames`] and
//!   [`InputFrameComponent`] carry it to gameplay.
//!
//! - [`GyroLook`] turns pad motion into look: stationary calibration, local, player and world
//!   space, real-world sensitivity, and [`FlickStick`], off by default.
//!
//! - [`TouchLayout`] puts floating sticks and buttons on a touch screen as bound controls,
//!   several fingers at once ([`ActionMap::set_touch_layout`], INPUT-19).
//!
//! - Hold assists ([`HoldAssist`]: toggle or repeated presses, per holdable action) and timing
//!   leniency run in the mapper before [`InputFrame`] (INPUT-11); assisted frames carry
//!   [`InputFrameFlags::ACCESSIBILITY_TOGGLE`].
//!
//! Not built yet: chords and combos, smoothing, and late latch for gyro still in the ring.

#![forbid(unsafe_code)]

mod access;
mod action;
#[cfg(feature = "tools")]
mod agent_surface;
mod assemble;
mod assist;
mod context;
mod control;
mod device;
mod driving;
mod edge_look;
mod error;
mod frame;
mod frame_record;
mod glyphs;
mod gyro;
mod haptic_asset;
mod haptics;
mod inject;
mod latch;
mod map;
mod modifier;
mod mouse;
mod phone_haptics;
mod rebind;
mod record;
mod remap;
mod runtime;
mod touch;
mod trigger;

pub use access::{
    AccessTuning, AccessibilityProfile, ActionAssist, HoldAssist, COPILOT_KEY, HOLD_ASSIST_KEY,
    REPEAT_PRESS_SECS_DEFAULT, REPEAT_PRESS_SECS_KEY, TIMING_LENIENCY_KEY, TIMING_LENIENCY_MAX,
};
pub use action::{ActionId, ActionPhase, ActionState, ActionValue, ActionValueKind, InputAction};
#[cfg(feature = "tools")]
pub use agent_surface::{InputSurface, SessionInput, SANDBOX_ACTIONS};
pub use assemble::{InputFrameAssembler, InputFrameComponent};
pub use assist::{
    aim_assist, aim_assist_step, assist_moving, audit_check, audit_step, AimAssist, AimAssistAudit,
    AimAssistRunner, AimAssistSettings, AimAssistState, AimAssistStep, AimAssistTraceRow,
    AimTarget, AssistInput, AssistTier, AuditVerdict, LookSource, AIM_ASSIST_GYRO_KEY,
    AIM_ASSIST_INNER_KEY, AIM_ASSIST_MAX_DEG_PER_S_KEY, AIM_ASSIST_MAX_TIER_KEY,
    AIM_ASSIST_OUTER_KEY, AIM_ASSIST_ROTATION_KEY, AIM_ASSIST_SLOWDOWN_KEY,
    AIM_ASSIST_SWITCH_MARGIN_KEY, AIM_ASSIST_TIER_KEY, AIM_ASSIST_TRACE_TICKS, MAX_AIM_TARGETS,
    MAX_ROTATION_SHARE,
};
pub use context::{Binding, BindingDef, ConsumePolicy, ContextDef, ContextStack, InputContext};
pub use control::{stick_axes, trigger_axis, Control, ControlKey, DeviceFamily};
pub use device::{DeviceKindChanged, DeviceManager};
pub use driving::{
    driving_actions, driving_context, ControlMode, ControlModes, BRAKE, CLUTCH, DRIVING_CONTEXT,
    DRIVING_PRIORITY, GEAR_DOWN, GEAR_UP, HANDBRAKE, HORN, STEER, STEER_LEFT, STEER_RIGHT,
    THROTTLE,
};
pub use edge_look::{EdgeLook, EDGE_LOOK_SPEED_KEY};
pub use error::InputError;
pub use frame::{
    ActionEdge, AimAssistDelta, AxisDesc, InputBitReader, InputBitWriter, InputFrame,
    InputFrameFlags, InputSchema, SubTick, ViewAngles, AIM_ASSIST_MAX_RAD, INPUT_FRAME_VERSION,
    INPUT_SCHEMA_NAME, MAX_EDGES_PER_FRAME, MAX_NET_AXES, MAX_NET_BUTTONS, MAX_REDUNDANT_FRAMES,
    MAX_TAP_BUTTONS,
};
pub use frame_record::{
    InputFrameRecorder, InputFrameRecording, InputSource, RecordingDiff, RecordingSource,
    MREC_FRAMES_VERSION,
};
pub use glyphs::{glyph_label, glyph_label_for, Glyph, GlyphSet, InputGlyphs};
pub use gyro::{
    space_rates, FlickStick, GyroCalibration, GyroLook, GyroMode, GyroSettings, GyroSpace,
    CALIBRATION_RESET_SECS, CALIBRATION_STILL_SECS, FLICK_THRESHOLD, GYRO_AIM_ONLY_KEY,
    GYRO_AUTO_CALIBRATE_KEY, GYRO_FLICK_STICK_KEY, GYRO_FLICK_TIME_KEY, GYRO_KEYS, GYRO_MODE_KEY,
    GYRO_SENSITIVITY_KEY, GYRO_SPACE_KEY,
};
pub use haptic_asset::{HapticAsset, HapticCaps, MotorTrack, TriggerEffect, TwoMotorFallback};
pub use haptics::{
    HapticCue, HapticEffect, HapticEnvelope, HapticHandle, HapticPulse, HapticQueue, HapticsPlayer,
    HapticsSink, LowWarning,
};
pub use inject::{InjectedFrames, InputOverlay};
pub use latch::{LatchedView, LookLatch};
pub use map::{ActionMap, PlayerSlot, STICK_PRESS};
pub use modifier::{
    AxisCurve, DeadZone, DeadZoneKind, InputTuning, Modifier, ResponseCurve, StickPreview,
    BINDINGS_PRESET_KEY, BUFFER_SECS_KEY, DRIVE_PEDAL_CURVE_KEY, DRIVE_PEDAL_INNER_KEY,
    DRIVE_STEER_CURVE_KEY, HAPTICS_VIBRATION_KEY, LOOK_INVERT_X_KEY, LOOK_INVERT_Y_KEY,
    PAD_CURVE_KEY, PAD_DEAD_ZONE_SHAPE_KEY, PAD_LEFT_INNER_KEY, PAD_LEFT_OUTER_KEY,
    PAD_LOOK_SPEED_KEY, PAD_RIGHT_INNER_KEY, PAD_RIGHT_OUTER_KEY, PAD_TRIGGER_THRESHOLD_KEY,
    POWER_CURVE_EXPONENT,
};
pub use mouse::{
    aim_scale, counts_per_turn, degrees_per_count, AimZoom, MouseSensitivity, AIM_RATIO_KEY,
    CM_PER_360_KEY, CM_PER_INCH, DPI_KEY, MONITOR_MATCH_KEY,
};
pub use rebind::{
    BindingOverride, BindingProfile, ConflictChoice, RebindOptions, RebindStatus, RebindTicket,
    BINDING_PROFILE_VERSION,
};
pub use record::{InputRecorder, InputRecording, RecordedSample, MREC_VERSION};
pub use remap::{
    ControlPair, ControlRemap, Hand, ReachedBy, RemapLayer, ONE_HANDED_KEY, SHIFT_TAP_SECS,
    STICK_SWAP_KEY,
};
pub use runtime::{InputClock, InputPlugin, InputRuntime, INPUT_PLUGIN, LATE_LATCH_KEY};
pub use touch::{
    stick_value, touch_tap_secs, turn_to_landscape, TouchButton, TouchButtonId, TouchButtonView,
    TouchControls, TouchLayout, TouchRect, TouchStick, TouchStickId, TouchStickView, TouchView,
    TOUCH_CONTROLS_KEY, TOUCH_TAP_SECS_DEFAULT, TOUCH_TAP_SECS_KEY,
};
pub use trigger::Trigger;

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::{GamepadButton, InputEvent, KeyCode, Modifiers};

    fn press(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown {
            key,
            mods: Modifiers {
                ctrl: false,
                shift: false,
                alt: false,
            },
        }
    }

    const TOSS: InputAction = InputAction::button("toss");

    fn map_with_space() -> ActionMap {
        let mut map = ActionMap::new(&[TOSS]);
        map.push_context(InputContext::new("ring", 0).bind(Binding::new(
            TOSS.id,
            Control::Key(KeyCode::Space),
            Trigger::Pressed,
        )));
        map
    }

    #[test]
    fn pressed_fires_once_per_key_down() {
        let mut map = map_with_space();
        let player = PlayerSlot(0);
        map.sample(player, &[press(KeyCode::Space)], 1.0 / 120.0);
        assert!(map.pressed(player, TOSS.id));
        assert_eq!(map.state(player, TOSS.id).phase, ActionPhase::Triggered);
        map.sample(player, &[], 1.0 / 120.0);
        assert!(!map.pressed(player, TOSS.id));
    }

    #[test]
    fn rebind_replaces_the_key_and_replay_matches() {
        let mut map = map_with_space();
        let player = PlayerSlot(0);
        let ticket = map.listen(player, TOSS.id);
        assert_eq!(map.poll(ticket), RebindStatus::Waiting);
        map.sample(player, &[press(KeyCode::Enter)], 0.0);
        assert_eq!(
            map.poll(ticket),
            RebindStatus::Captured(Control::Key(KeyCode::Enter))
        );
        map.sample(player, &[press(KeyCode::Space)], 0.0);
        assert!(!map.pressed(player, TOSS.id));
        map.sample(
            player,
            &[InputEvent::KeyUp {
                key: KeyCode::Enter,
            }],
            0.0,
        );
        map.sample(player, &[press(KeyCode::Enter)], 0.0);
        assert!(map.pressed(player, TOSS.id));

        let mut recorder = InputRecorder::new();
        recorder.record(&[press(KeyCode::Enter)]);
        let mut replay = map_with_space();
        replay.apply_profile(player, &map.profile(player));
        recorder.replay(&mut replay, player, 0.0);
        assert!(replay.pressed(player, TOSS.id));
    }

    #[test]
    fn higher_priority_context_wins() {
        let mut map = ActionMap::new(&[TOSS]);
        map.push_context(InputContext::new("play", 0).bind(Binding::new(
            TOSS.id,
            Control::Key(KeyCode::Space),
            Trigger::Pressed,
        )));
        map.push_context(InputContext::new("pause", 10).bind(Binding::new(
            TOSS.id,
            Control::Key(KeyCode::Escape),
            Trigger::Pressed,
        )));
        let player = PlayerSlot(0);
        map.sample(player, &[press(KeyCode::Space)], 0.0);
        assert!(!map.pressed(player, TOSS.id));
        map.sample(player, &[press(KeyCode::Escape)], 0.0);
        assert!(map.pressed(player, TOSS.id));
    }

    #[test]
    fn gamepad_binding_and_axis_curve() {
        let mut map = ActionMap::new(&[TOSS]);
        map.push_context(InputContext::new("pad", 0).bind(Binding::new(
            TOSS.id,
            Control::Gamepad(GamepadButton::South),
            Trigger::Pressed,
        )));
        let player = PlayerSlot(0);
        map.sample(
            player,
            &[InputEvent::GamepadDown {
                button: GamepadButton::South,
            }],
            0.0,
        );
        assert!(map.pressed(player, TOSS.id));
        let curve = AxisCurve {
            deadzone: 0.2,
            exponent: 1.0,
        };
        assert_eq!(curve.apply(0.1), 0.0);
        assert!(curve.apply(1.0) > 0.9);
        let mut haptics = HapticQueue::new();
        haptics.push(HapticPulse {
            low_freq: 0.2,
            high_freq: 0.0,
            seconds: 0.05,
        });
        assert_eq!(haptics.drain().len(), 1);
    }
}
