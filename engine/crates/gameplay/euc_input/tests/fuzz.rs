//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::collections::BTreeMap;

use euc_input::{
    ActionEdge, AimAssistDelta, InputFrame, InputFrameFlags, InputFrameRecording, InputRecording,
    InputSchema, PlayerSlot, RecordedSample, SubTick, ViewAngles,
};
use euc_math::{BitReader, BitWriter};
use euc_memory::CountingAllocator;
use euc_platform::{
    DeviceEvent, DeviceId, DeviceInfo, DeviceKind, KeyCode, MouseButton, PadAxis, PadButton,
    RawInputEvent, RawInputKind, TouchPhase,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn raw_recordings() -> Vec<Vec<u8>> {
    let event = |t_ns, kind| RawInputEvent {
        device: DeviceId(2),
        t_ns,
        kind,
    };
    let events = vec![
        event(
            10,
            RawInputKind::Key {
                key: KeyCode::W,
                pressed: true,
                repeat: false,
            },
        ),
        event(11, RawInputKind::MouseMove { dx: 0.1, dy: -3.5 }),
        event(12, RawInputKind::MousePosition { x: 4.0, y: 5.0 }),
        event(
            13,
            RawInputKind::MouseButton {
                button: MouseButton::Forward,
                pressed: false,
            },
        ),
        event(14, RawInputKind::MouseWheel { dx: 0.0, dy: 1.0 }),
        event(
            15,
            RawInputKind::PadButton {
                button: PadButton::DPadLeft,
                pressed: true,
            },
        ),
        event(
            16,
            RawInputKind::PadAxis {
                axis: PadAxis::RightTrigger,
                value: 0.25,
            },
        ),
        event(17, RawInputKind::Char('é')),
        event(18, RawInputKind::ImeCommit { id: 3 }),
        event(
            19,
            RawInputKind::PadMotion {
                gyro: [0.1, -0.25, 3.0],
                accel: [0.5, 9.81, -1.5],
            },
        ),
        event(
            20,
            RawInputKind::Touch {
                id: u64::MAX - 1,
                phase: TouchPhase::Cancelled,
                x: 12.5,
                y: -3.0,
                primary: true,
            },
        ),
    ];
    let rich = InputRecording {
        seed: 7,
        start_tick: 3,
        samples: vec![
            RecordedSample {
                now_ns: 20,
                devices: vec![
                    DeviceEvent::Added(DeviceInfo {
                        id: DeviceId(2),
                        name: "Pad ü".into(),
                        kind: DeviceKind::Gamepad,
                        virtual_device: true,
                        rumble: true,
                        motion: true,
                        handheld: false,
                        make: euc_platform::PadMake::default(),
                    }),
                    DeviceEvent::Removed(DeviceId(9)),
                ],
                events,
            },
            RecordedSample {
                now_ns: 40,
                devices: Vec::new(),
                events: Vec::new(),
            },
        ],
    };
    let empty = InputRecording {
        seed: 0,
        start_tick: 0,
        samples: Vec::new(),
    };
    vec![empty.encode(), rich.encode()]
}

fn schema() -> InputSchema {
    InputSchema::new(
        &["fire", "jump", "crouch", "use", "reload"],
        &[("move_x", 8), ("move_y", 8), ("throttle", 12)],
    )
    .unwrap()
}

/// Frames that use every field: edges, axes, aim assist, each device kind and gyro look.
fn frames(schema: &InputSchema, start: u64) -> Vec<InputFrame> {
    let axes = schema.axes().len();
    let mut out = Vec::new();
    for (i, kind) in [DeviceKind::Keyboard, DeviceKind::Mouse, DeviceKind::Gamepad]
        .into_iter()
        .enumerate()
    {
        let tick = start + [1, 3, 40][i];
        let mut f = InputFrame::new(tick, axes);
        f.buttons = [0b1, 0b101, 0b11111][i];
        f.edges.push(ActionEdge {
            button: i as u8,
            pressed: i != 1,
            sub_tick: SubTick(17 * i as u8),
        });
        f.axes[0] = 0.5 - i as f32 * 0.5;
        f.axes[2] = 1.0;
        f.view = ViewAngles {
            yaw: 1.25 * i as f32,
            pitch: -0.5,
        };
        if i == 1 {
            f.aim_assist = AimAssistDelta {
                yaw: 0.01,
                pitch: -0.02,
                target: Some(4),
            };
        }
        f.device_kind = kind;
        f.flags = InputFrameFlags(i as u8);
        if kind == DeviceKind::Gamepad {
            f.flags.0 |= InputFrameFlags::GYRO_LOOK;
        }
        out.push(f);
    }
    out
}

fn frame_recordings(schema: &InputSchema) -> Vec<Vec<u8>> {
    let empty = InputFrameRecording {
        schema_hash: schema.hash(),
        seed: 1,
        start_tick: 0,
        players: BTreeMap::new(),
    };
    let mut players = BTreeMap::new();
    players.insert(PlayerSlot(0), frames(schema, 0));
    players.insert(PlayerSlot(3), frames(schema, 1_000_000));
    players.insert(PlayerSlot(4), Vec::new());
    let rich = InputFrameRecording {
        schema_hash: schema.hash(),
        seed: 99,
        start_tick: 5,
        players,
    };
    vec![empty.encode(schema).unwrap(), rich.encode(schema).unwrap()]
}

fn write_redundant(
    frames: &[InputFrame],
    baseline: Option<&InputFrame>,
    schema: &InputSchema,
) -> Vec<u8> {
    let mut buf = vec![0u8; 4096];
    let mut w = BitWriter::new(&mut buf);
    InputFrame::write_redundant(frames, baseline, &mut w, schema).unwrap();
    let used = w.finish();
    buf.truncate(used);
    buf
}

/// What a server reads from a client's input message: up to 15 frames, against no baseline or
/// against the last frame it acknowledged.
fn redundant(schema: &InputSchema, baseline: &InputFrame) -> Vec<Vec<u8>> {
    let all = frames(schema, 10);
    vec![
        write_redundant(&all[..1], None, schema),
        write_redundant(&all, None, schema),
        write_redundant(&all, Some(baseline), schema),
    ]
}

#[test]
fn fuzz_decoders() {
    let schema = schema();
    let baseline = frames(&schema, 0).remove(0);
    let (raw, recorded, packed) = (
        raw_recordings(),
        frame_recordings(&schema),
        redundant(&schema, &baseline),
    );
    for seed in &raw {
        assert!(InputRecording::decode(seed).is_ok());
    }
    for seed in &recorded {
        assert!(InputFrameRecording::decode(seed, &schema).is_ok());
    }
    for (i, seed) in packed.iter().enumerate() {
        let base = (i == 2).then_some(&baseline);
        assert!(InputFrame::read_redundant(base, &mut BitReader::new(seed), &schema).is_ok());
    }
    let record_schema = schema.clone();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("input_raw_recording", raw, |bytes| {
            round_trip(bytes, InputRecording::decode, InputRecording::encode);
        }))
        .target(Target::new(
            "input_frame_recording",
            recorded,
            move |bytes| {
                let schema = &record_schema;
                round_trip(
                    bytes,
                    |b| InputFrameRecording::decode(b, schema),
                    |rec| rec.encode(schema).unwrap(),
                );
                // A loaded recording is replayed and compared next.
                if let Ok(rec) = InputFrameRecording::decode(bytes, schema) {
                    let _ = rec.replay_source();
                    assert!(InputFrameRecording::diff(&rec, &rec).is_none());
                }
            },
        ))
        .target(Target::new(
            "input_redundant_frames",
            packed,
            move |bytes| {
                for base in [None, Some(&baseline)] {
                    round_trip(
                        bytes,
                        |b| InputFrame::read_redundant(base, &mut BitReader::new(b), &schema),
                        |frames| write_redundant(frames, base, &schema),
                    );
                }
            },
        ))
        .run_or_panic();
}
