//! Copilot (INPUT-22): a second pad's controls merged into one player's, through the public API
//! with a headless platform and simulated events.

use std::sync::Arc;

use euc_input::*;
use euc_math::Vec2;
use euc_platform::{
    DeviceDesc, DeviceEvent, DeviceId, DeviceInfo, DeviceKind, HapticsCommand, PadAxis, PadButton,
    RawInput, RawInputEvent, RawInputKind, Side,
};
use euc_reflect::CVarRegistry;

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);
const P1: PlayerSlot = PlayerSlot(1);
const A: DeviceId = DeviceId(10);
const B: DeviceId = DeviceId(11);
const C: DeviceId = DeviceId(12);

const JUMP: InputAction = InputAction::button("play.jump");
const PREV: InputAction = InputAction::button("play.prev");
const MOVE: InputAction = InputAction::axis2d("play.move");
const LOOK: InputAction = InputAction::axis2d("play.look");
const FIRE: InputAction = InputAction::button("play.fire");

fn map() -> ActionMap {
    let mut map = ActionMap::new(&[JUMP, PREV, MOVE, LOOK, FIRE]);
    let mut context = InputContext::new("play", 0);
    for (action, control) in [
        (JUMP, Control::Gamepad(PadButton::South)),
        (PREV, Control::Gamepad(PadButton::LeftShoulder)),
        (MOVE, Control::PadStick(Side::Left)),
        (LOOK, Control::PadStick(Side::Right)),
        (FIRE, Control::PadTrigger(Side::Right)),
    ] {
        context = context.bind(Binding::new(action.id, control, Trigger::Down));
    }
    map.push_context(context);
    map
}

fn added(id: DeviceId) -> DeviceEvent {
    DeviceEvent::Added(DeviceInfo {
        id,
        name: "Pad".into(),
        kind: DeviceKind::Gamepad,
        virtual_device: false,
        rumble: true,
        motion: false,
        handheld: false,
        make: euc_platform::PadMake::default(),
    })
}

fn pad(device: DeviceId, t_ns: u64, button: PadButton, pressed: bool) -> RawInputEvent {
    RawInputEvent {
        device,
        t_ns,
        kind: RawInputKind::PadButton { button, pressed },
    }
}

fn axis(device: DeviceId, t_ns: u64, axis: PadAxis, value: f32) -> RawInputEvent {
    RawInputEvent {
        device,
        t_ns,
        kind: RawInputKind::PadAxis { axis, value },
    }
}

/// A game that hands out its own player slots: three pads plugged in, `A` given to player 0.
fn split_screen() -> InputRuntime {
    let mut runtime = InputRuntime::new(map());
    runtime.devices.default_player = None;
    runtime.feed(&[added(A), added(B), added(C)], &[], 1);
    runtime.devices.assign(A, P0);
    runtime
}

fn copilot_row(runtime: &mut InputRuntime, on: bool) {
    let mut cvars = CVarRegistry::new();
    cvars.set(COPILOT_KEY, "bool", &on).unwrap();
    runtime.apply_cvars(&cvars);
}

#[test]
fn copilot_merges_buttons_and_the_larger_stick() {
    let mut runtime = split_screen();
    runtime.devices.set_copilot(P0, Some(B));
    assert_eq!(runtime.devices.copilot(P0), Some(B));
    let state = |r: &InputRuntime| r.map.state(P0, JUMP.id);
    let south = PadButton::South;

    // Down while either holds it, as one press: the first pad's, let go with the last.
    runtime.feed(&[], &[pad(A, 10 * MS, south, true)], 11 * MS);
    runtime.feed(&[], &[pad(B, 20 * MS, south, true)], 21 * MS);
    assert_eq!(state(&runtime).pressed_ns, Some(10 * MS));
    runtime.feed(&[], &[pad(A, 30 * MS, south, false)], 31 * MS);
    assert!(runtime.map.pressed(P0, JUMP.id));
    assert_eq!(state(&runtime).released_ns, None);
    runtime.feed(&[], &[pad(B, 40 * MS, south, false)], 41 * MS);
    assert!(!runtime.map.pressed(P0, JUMP.id));
    assert_eq!(state(&runtime).released_ns, Some(40 * MS));

    // The stick pushed further wins whole, not axis by axis.
    let sticks = [
        axis(A, 50 * MS, PadAxis::LeftX, 0.5),
        axis(B, 50 * MS, PadAxis::LeftX, 0.1),
        axis(B, 50 * MS, PadAxis::LeftY, 0.8),
    ];
    runtime.feed(&[], &sticks, 51 * MS);
    assert_eq!(runtime.map.axis2d(P0, MOVE.id), Vec2::new(0.1, 0.8));
    runtime.feed(&[], &[axis(B, 60 * MS, PadAxis::LeftY, 0.0)], 61 * MS);
    assert_eq!(runtime.map.axis2d(P0, MOVE.id), Vec2::new(0.5, 0.0));
    // One pad's resting trigger does not let go of the other's.
    let triggers = [
        axis(A, 70 * MS, PadAxis::RightTrigger, 1.0),
        axis(B, 71 * MS, PadAxis::RightTrigger, 0.01),
    ];
    runtime.feed(&[], &triggers, 72 * MS);
    assert!(runtime.map.pressed(P0, FIRE.id));

    // Ended while it holds things: it lets go of them, and the player's own pad does not.
    let held = [
        pad(B, 80 * MS, south, true),
        axis(B, 80 * MS, PadAxis::LeftY, 1.0),
    ];
    runtime.feed(&[], &held, 81 * MS);
    assert!(runtime.map.pressed(P0, JUMP.id));
    runtime.devices.set_copilot(P0, None);
    runtime.feed(&[], &[], 90 * MS);
    assert!(!runtime.map.pressed(P0, JUMP.id));
    assert_eq!(runtime.map.axis2d(P0, MOVE.id), Vec2::new(0.5, 0.0));
    assert!(runtime.map.pressed(P0, FIRE.id));
    runtime.feed(&[], &[pad(B, 91 * MS, south, true)], 92 * MS);
    assert!(!runtime.map.pressed(P0, JUMP.id));
}

#[test]
fn a_copilot_device_does_not_join_as_a_player() {
    let mut runtime = split_screen();
    // Without the setting a free pad is one join-on-press may offer a slot.
    runtime.feed(&[], &[pad(B, 2 * MS, PadButton::South, true)], 3 * MS);
    runtime.feed(&[], &[pad(B, 4 * MS, PadButton::South, false)], 5 * MS);
    assert_eq!(runtime.devices.player_for(B), None);
    assert!(!runtime.map.pressed(P0, JUMP.id));

    copilot_row(&mut runtime, true);
    assert_eq!(runtime.devices.copilot(P0), None, "nothing pressed yet");
    // A pad that has a player is not free, and a push is not a press.
    let events = [
        pad(A, 6 * MS, PadButton::South, true),
        pad(A, 7 * MS, PadButton::South, false),
        axis(B, 7 * MS, PadAxis::LeftX, 1.0),
    ];
    runtime.feed(&[], &events, 8 * MS);
    assert_eq!(runtime.devices.copilot(P0), None);
    // The next free pad pressed is the copilot, and that press counts for the player.
    runtime.feed(&[], &[pad(B, 9 * MS, PadButton::South, true)], 10 * MS);
    assert_eq!(runtime.devices.copilot(P0), Some(B));
    assert!(runtime.map.pressed(P0, JUMP.id));
    assert_eq!(runtime.devices.player_for(B), Some(P0));
    assert_eq!(runtime.devices.players(), [P0]);
    assert_eq!(runtime.map.players(), [P0]);
    // One copilot: a third pad is still free to join.
    runtime.feed(&[], &[pad(C, 11 * MS, PadButton::South, true)], 12 * MS);
    assert_eq!(runtime.devices.copilot(P0), Some(B));
    assert_eq!(runtime.devices.player_for(C), None);
    // Applying the settings again changes nothing; turning the row off frees the pad.
    copilot_row(&mut runtime, true);
    assert_eq!(runtime.devices.copilot(P0), Some(B));
    copilot_row(&mut runtime, false);
    assert_eq!(runtime.devices.player_for(B), None);
    // A copilot the game set itself is not the row's to end.
    runtime.devices.set_copilot(P0, Some(C));
    copilot_row(&mut runtime, false);
    assert_eq!(runtime.devices.copilot(P0), Some(C));
}

#[test]
fn a_one_player_game_takes_its_other_pad_as_the_copilot() {
    // Every pad is player 0's by default, so "free" is the pad they are not playing on.
    let mut runtime = InputRuntime::new(map());
    runtime.feed(&[added(A), added(B)], &[], 1);
    runtime.feed(&[], &[pad(B, 2 * MS, PadButton::South, true)], 3 * MS);
    copilot_row(&mut runtime, true);
    runtime.feed(&[], &[pad(B, 4 * MS, PadButton::North, true)], 5 * MS);
    assert_eq!(runtime.devices.copilot(P0), None, "the player's own pad");
    runtime.feed(&[], &[pad(A, 6 * MS, PadButton::East, true)], 7 * MS);
    assert_eq!(runtime.devices.copilot(P0), Some(A));
    copilot_row(&mut runtime, false);
    assert_eq!(runtime.devices.copilot(P0), None);
    assert_eq!(runtime.devices.player_for(A), Some(P0), "as before");
}

#[test]
fn an_unplugged_copilot_lets_go_and_can_be_replaced() {
    let mut runtime = split_screen();
    copilot_row(&mut runtime, true);
    let held = [
        pad(B, 2 * MS, PadButton::South, true),
        axis(B, 2 * MS, PadAxis::LeftX, 1.0),
    ];
    runtime.feed(&[], &held, 3 * MS);
    assert!(runtime.map.pressed(P0, JUMP.id));
    runtime.feed(&[DeviceEvent::Removed(B)], &[], 4 * MS);
    assert!(!runtime.map.pressed(P0, JUMP.id));
    assert_eq!(runtime.map.axis2d(P0, MOVE.id), Vec2::ZERO);
    // Plugged back in, it is the copilot still.
    runtime.feed(&[added(B)], &[], 5 * MS);
    runtime.feed(&[], &[pad(C, 6 * MS, PadButton::South, true)], 7 * MS);
    assert_eq!(runtime.devices.copilot(P0), Some(B));
    runtime.feed(&[], &[pad(C, 8 * MS, PadButton::South, false)], 9 * MS);
    // Gone, the next free pad takes its place.
    runtime.feed(&[DeviceEvent::Removed(B)], &[], 10 * MS);
    runtime.feed(&[], &[pad(C, 11 * MS, PadButton::South, true)], 12 * MS);
    assert_eq!(runtime.devices.copilot(P0), Some(C));
}

#[test]
fn a_players_own_pad_goes_back_to_them() {
    let mut devices = DeviceManager::new();
    devices.default_player = None;
    for id in [A, B] {
        devices.handle(&added(id));
    }
    devices.assign(A, P0);
    devices.assign(B, P1);
    devices.set_copilot(P0, Some(B));
    assert_eq!(devices.pads_for(P0), [A, B]);
    assert!(devices.pads_for(P1).is_empty());
    assert_eq!(devices.players(), [P0]);
    devices.set_copilot(P0, None);
    assert_eq!(devices.player_for(B), Some(P1));
    // A device copilots one player, and assigning it ends that.
    devices.set_copilot(P0, Some(B));
    devices.set_copilot(P1, Some(B));
    assert_eq!((devices.copilot(P0), devices.copilot(P1)), (None, Some(B)));
    devices.assign(B, P0);
    assert_eq!(devices.copilot(P1), None);
    assert_eq!(devices.player_for(B), Some(P0));
}

#[test]
fn haptics_reach_both_pads() {
    let mut raw = RawInput::headless();
    let ids: Vec<DeviceId> = (0..2)
        .map(|i| {
            raw.connect(DeviceDesc {
                name: format!("Pad {i}"),
                kind: DeviceKind::Gamepad,
                serial: format!("pad-{i}"),
                virtual_device: false,
                rumble: true,
                motion: false,
                handheld: false,
                make: euc_platform::PadMake::default(),
            })
        })
        .collect();
    let mut runtime = InputRuntime::new(map());
    runtime.devices.default_player = None;
    runtime.sample(&mut raw, MS);
    runtime.devices.assign(ids[0], P0);
    runtime.devices.set_copilot(P0, Some(ids[1]));
    let asset = HapticAsset::from(HapticEffect::new(0.5, 0.25, 1_000));
    runtime.haptics.play_asset(P0, Arc::new(asset), 1.0, 0, MS);
    runtime.sample(&mut raw, 2 * MS);
    let sent = |raw: &RawInput, id: DeviceId| -> Vec<HapticsCommand> {
        raw.sent_haptics()
            .iter()
            .filter(|(d, _)| *d == id)
            .map(|(_, c)| *c)
            .collect()
    };
    for id in &ids {
        assert!(
            matches!(
                sent(&raw, *id)[..],
                [HapticsCommand::Rumble { low, high, .. }] if low == 0.5 && high == 0.25
            ),
            "{:?}",
            sent(&raw, *id)
        );
    }
    // The pad that stops being the copilot stops; the player's plays on.
    runtime.devices.set_copilot(P0, None);
    runtime.sample(&mut raw, 3 * MS);
    runtime.sample(&mut raw, 4 * MS);
    assert_eq!(sent(&raw, ids[1])[1..], [HapticsCommand::Stop]);
    assert_eq!(sent(&raw, ids[0]).len(), 1);
}

#[test]
fn glyphs_and_frames_follow_the_most_recent_input() {
    let mut runtime = split_screen();
    runtime.devices.assign(DeviceId::KEYBOARD, P0);
    runtime.devices.set_copilot(P0, Some(B));
    runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
    let key = RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: 2 * MS,
        kind: RawInputKind::Key {
            key: euc_platform::KeyCode::W,
            pressed: true,
            repeat: false,
        },
    };
    runtime.feed(&[], &[key], 3 * MS);
    assert_eq!(runtime.devices.last_kind(P0), Some(DeviceKind::Keyboard));
    runtime.feed(&[], &[pad(B, 4 * MS, PadButton::South, true)], 5 * MS);
    assert_eq!(runtime.devices.last_kind(P0), Some(DeviceKind::Gamepad));
    let frames = runtime.assemble_frames(0, 0, 10 * MS);
    let (player, frame) = &frames[0];
    assert_eq!((frames.len(), *player), (1, P0));
    assert_eq!(frame.device_kind, DeviceKind::Gamepad);
    assert_eq!(frame.edges.len(), 1);
}

#[test]
fn each_pad_has_its_own_one_handed_shift() {
    let mut runtime = split_screen();
    runtime.devices.set_copilot(P0, Some(B));
    runtime
        .map
        .set_control_remap(P0, Some(ControlRemap::one_handed(Hand::Left)))
        .unwrap();
    let events = [
        pad(A, 2 * MS, PadButton::LeftShoulder, true),
        axis(A, 3 * MS, PadAxis::LeftX, 0.5),
        axis(B, 3 * MS, PadAxis::LeftX, 0.75),
    ];
    runtime.feed(&[], &events, 4 * MS);
    assert_eq!(runtime.map.axis2d(P0, LOOK.id).x, 0.5);
    assert_eq!(runtime.map.axis2d(P0, MOVE.id).x, 0.75);
    // The helper's tap is a tap while the player's shift is in use.
    let tap = [
        pad(B, 5 * MS, PadButton::LeftShoulder, true),
        pad(B, 6 * MS, PadButton::LeftShoulder, false),
    ];
    runtime.feed(&[], &tap, 7 * MS);
    assert!(runtime.map.pressed(P0, PREV.id));
}

#[test]
fn the_flick_stick_takes_the_stick_pushed_further() {
    let turn = |copilot: bool| {
        let mut runtime = split_screen();
        runtime.devices.set_copilot(P0, copilot.then_some(B));
        runtime.look = Some(LookLatch::new(P0, 0.001));
        runtime.gyro.settings.flick_stick = true;
        runtime.gyro.settings.flick_time_ms = 0;
        runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
        runtime.feed(&[], &[axis(A, 2 * MS, PadAxis::RightX, 1.0)], 3 * MS);
        // The helper's stick settles near rest; the player's push is still the one held.
        runtime.feed(&[], &[axis(B, 4 * MS, PadAxis::RightX, 0.02)], 5 * MS);
        runtime.feed(&[], &[], 6 * MS);
        runtime.assemble_frames(0, 0, 10 * MS).remove(0).1.view
    };
    assert_eq!(turn(true), turn(false));
    assert_ne!(turn(true), ViewAngles::default());
}

#[test]
fn raw_replay_with_a_copilot_is_bit_identical() {
    let setup = || {
        let mut runtime = InputRuntime::new(map());
        runtime.devices.default_player = None;
        runtime.devices.assign(A, P0);
        copilot_row(&mut runtime, true);
        runtime
    };
    let mut live = setup();
    live.recorder.start(0, 0);
    let mut rng = euc_math::Rng::stream(22, euc_math::StreamId::from_name("input.copilot"));
    let buttons = [PadButton::South, PadButton::LeftShoulder];
    let axes = [PadAxis::LeftX, PadAxis::LeftY, PadAxis::RightTrigger];
    let mut held = [[false; 2]; 2];
    let mut digests = Vec::new();
    for i in 1..2_000u64 {
        let now = i * 8 * MS;
        let devices = match i {
            1 => vec![added(A), added(B)],
            900 => vec![DeviceEvent::Removed(B)],
            950 => vec![added(B)],
            _ => Vec::new(),
        };
        let who = rng.next_u32() as usize % 2;
        let from = [A, B][who];
        let event = if rng.next_u32().is_multiple_of(2) {
            let b = rng.next_u32() as usize % 2;
            held[who][b] = !held[who][b];
            pad(from, now - MS, buttons[b], held[who][b])
        } else {
            let value = (rng.next_u32() % 11) as f32 / 10.0;
            axis(from, now - MS, axes[rng.next_u32() as usize % 3], value)
        };
        live.feed(&devices, &[event], now);
        digests.push(live.map.digest());
    }
    assert_eq!(live.devices.copilot(P0), Some(B));
    let bytes = live.recorder.stop().unwrap().encode();
    let recording = InputRecording::decode(&bytes).unwrap();
    assert_eq!(setup().replay(&recording), digests);
}
