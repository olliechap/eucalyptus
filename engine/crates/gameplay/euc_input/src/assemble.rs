//! Assembling one [`InputFrame`] per player per fixed tick from the action map, so gameplay,
//! recordings and netcode read one source.
//!
//! [`InputFrameAssembler::observe`] runs after every sample and turns changes of each net
//! button action into timestamped press and release edges. [`InputFrameAssembler::assemble`]
//! runs once per tick: it takes the edges before the tick's end, oldest first, up to
//! [`MAX_EDGES_PER_FRAME`], and leaves the rest for the next frame, where they count from the
//! tick's start. A frame's button bits are the state after the edges it carries, so a receiver
//! that applies each frame's edges in turn always agrees with its bits.

use std::collections::{BTreeMap, VecDeque};

use crate::action::{ActionId, ActionValue, ActionValueKind};
use crate::error::InputError;
use crate::frame::{
    ActionEdge, InputFrame, InputFrameFlags, InputSchema, SubTick, MAX_EDGES_PER_FRAME,
};
use crate::map::{ActionMap, PlayerSlot};

/// The frame a player's entity carries for the current tick.
#[derive(Clone, Debug, PartialEq)]
pub struct InputFrameComponent(pub InputFrame);

impl euc_ecs::Component for InputFrameComponent {}

/// Where a schema axis reads its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisSource {
    One(ActionId),
    X(ActionId),
    Y(ActionId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingEdge {
    t_ns: u64,
    button: u8,
    pressed: bool,
}

#[derive(Clone, Debug, Default)]
struct PlayerFrames {
    /// Button bits after every edge seen so far.
    seen: u64,
    /// Button bits after every edge sent in a frame.
    sent: u64,
    pending: VecDeque<PendingEdge>,
    last_press: Vec<Option<u64>>,
    last_release: Vec<Option<u64>>,
    axes: Vec<f32>,
    /// A hold assist held a net button at a sample since the last frame (INPUT-11).
    assisted: bool,
}

/// Builds each player's [`InputFrame`] for every tick from an [`ActionMap`].
#[derive(Clone, Debug)]
pub struct InputFrameAssembler {
    schema: InputSchema,
    buttons: Vec<ActionId>,
    axes: Vec<AxisSource>,
    players: BTreeMap<PlayerSlot, PlayerFrames>,
}

impl InputFrameAssembler {
    /// An assembler for the map's net actions, in name order: each button action is a net
    /// button, each 1D action an axis, and each 2D action two axes named `<name>.x` and
    /// `<name>.y`, all quantised to `axis_bits`. Fails past the wire's 64 buttons or 16 axes.
    pub fn from_map(map: &ActionMap, axis_bits: u8) -> Result<Self, InputError> {
        let mut actions: Vec<_> = map.actions().filter(|a| a.net).collect();
        actions.sort_by(|a, b| a.name.cmp(b.name));
        let mut button_names = Vec::new();
        let mut buttons = Vec::new();
        let mut axis_names: Vec<String> = Vec::new();
        let mut axes = Vec::new();
        for action in actions {
            match action.kind {
                ActionValueKind::Button => {
                    button_names.push(action.name);
                    buttons.push(action.id);
                }
                ActionValueKind::Axis1D => {
                    axis_names.push(action.name.to_string());
                    axes.push(AxisSource::One(action.id));
                }
                ActionValueKind::Axis2D => {
                    axis_names.push(format!("{}.x", action.name));
                    axes.push(AxisSource::X(action.id));
                    axis_names.push(format!("{}.y", action.name));
                    axes.push(AxisSource::Y(action.id));
                }
            }
        }
        let axis_desc: Vec<(&str, u8)> =
            axis_names.iter().map(|n| (n.as_str(), axis_bits)).collect();
        let schema = InputSchema::new(&button_names, &axis_desc)?;
        Ok(Self {
            schema,
            buttons,
            axes,
            players: BTreeMap::new(),
        })
    }

    /// The schema the frames follow, for the wire and for recordings.
    pub fn schema(&self) -> &InputSchema {
        &self.schema
    }

    /// The frame button that carries a button action.
    pub fn button_of(&self, action: ActionId) -> Option<u8> {
        self.buttons
            .iter()
            .position(|&id| id == action)
            .map(|i| i as u8)
    }

    /// The frame axes that carry an action: its one axis, or a 2D action's x and y.
    pub fn axes_of(&self, action: ActionId) -> Option<(usize, Option<usize>)> {
        let first = self.axes.iter().position(|source| match *source {
            AxisSource::One(id) | AxisSource::X(id) => id == action,
            AxisSource::Y(_) => false,
        })?;
        let y = matches!(self.axes[first], AxisSource::X(_)).then_some(first + 1);
        Some((first, y))
    }

    /// Edges seen for `player` that no frame has carried yet.
    pub fn pending_edges(&self, player: PlayerSlot) -> usize {
        self.players.get(&player).map_or(0, |p| p.pending.len())
    }

    /// Reads `player`'s actions after a sample at `now_ns` and queues the press and release
    /// edges since the last one. An edge takes its control's timestamp; a change with none
    /// (a context switch, a trigger) takes `now_ns`. A net button a hold assist held
    /// ([`ActionMap::assisted`]) marks the next frame `ACCESSIBILITY_TOGGLE`.
    pub fn observe(&mut self, map: &ActionMap, player: PlayerSlot, now_ns: u64) {
        let count = self.buttons.len();
        let frames = self.players.entry(player).or_insert_with(|| PlayerFrames {
            last_press: vec![None; count],
            last_release: vec![None; count],
            axes: vec![0.0; self.axes.len()],
            ..PlayerFrames::default()
        });
        let mut seen: Vec<(u64, u8, bool)> = Vec::new();
        let mut held = Vec::with_capacity(count);
        for (i, &id) in self.buttons.iter().enumerate() {
            frames.assisted |= map.assisted(player, id);
            let state = map.state(player, id);
            held.push(matches!(state.value, ActionValue::Button(true)));
            if let Some(t) = state.pressed_ns
                && frames.last_press[i].is_none_or(|last| t > last)
            {
                frames.last_press[i] = Some(t);
                seen.push((t, i as u8, true));
            }
            if let Some(t) = state.released_ns
                && frames.last_release[i].is_none_or(|last| t > last)
            {
                frames.last_release[i] = Some(t);
                seen.push((t, i as u8, false));
            }
        }
        // Oldest first; a press and release at one instant is a tap, press first.
        seen.sort_by_key(|&(t, button, pressed)| (t, button, !pressed));
        let edged: Vec<u8> = seen.iter().map(|&(_, button, _)| button).collect();
        for (t_ns, button, pressed) in seen {
            frames.push(t_ns, button, pressed);
        }
        // A button with no timestamped edge this sample changed some other way (a context
        // switch, a trigger): follow the action. One with edges ends as its last edge says,
        // since an action keeps a tap inside one sample down until the next.
        for (i, held) in held.into_iter().enumerate() {
            if !edged.contains(&(i as u8)) {
                frames.push(now_ns, i as u8, held);
            }
        }
        // A 2D action goes on the wire inside the unit disc: a raw square-gate pad's corner
        // reads (1, 1), and the server's anti-cheat reports a stick pair longer than 1
        // (ACHT-04).
        for (value, source) in frames.axes.iter_mut().zip(&self.axes) {
            *value = match *source {
                AxisSource::One(id) => map.state(player, id).value.as_f32(),
                AxisSource::X(id) => unit_disc(map.state(player, id).value.as_vec2()).x,
                AxisSource::Y(id) => unit_disc(map.state(player, id).value.as_vec2()).y,
            }
            .clamp(-1.0, 1.0);
        }
    }

    /// `player`'s frame for `tick`, which starts at `tick_start_ns` and lasts `tick_dt_ns`.
    pub fn assemble(
        &mut self,
        player: PlayerSlot,
        tick: u64,
        tick_start_ns: u64,
        tick_dt_ns: u64,
    ) -> InputFrame {
        let mut frame = InputFrame::new(tick, self.axes.len());
        let Some(frames) = self.players.get_mut(&player) else {
            return frame;
        };
        let end = tick_start_ns.saturating_add(tick_dt_ns);
        while frame.edges.len() < MAX_EDGES_PER_FRAME {
            let Some(edge) = frames.pending.front().copied().filter(|e| e.t_ns < end) else {
                break;
            };
            frames.pending.pop_front();
            frame.edges.push(ActionEdge {
                button: edge.button,
                pressed: edge.pressed,
                sub_tick: SubTick::from_times(edge.t_ns, tick_start_ns, tick_dt_ns),
            });
            set_bit(&mut frames.sent, edge.button, edge.pressed);
        }
        frame.buttons = frames.sent;
        frame.axes.clone_from(&frames.axes);
        if std::mem::take(&mut frames.assisted) {
            frame.flags.0 |= InputFrameFlags::ACCESSIBILITY_TOGGLE;
        }
        frame
    }
}

impl PlayerFrames {
    /// Queues an edge when it changes the button, and ignores it otherwise.
    fn push(&mut self, t_ns: u64, button: u8, pressed: bool) {
        if (self.seen >> button) & 1 == u64::from(pressed) {
            return;
        }
        set_bit(&mut self.seen, button, pressed);
        // A change found at the end of a sample cannot be older than an edge already queued.
        let t_ns = self.pending.back().map_or(t_ns, |last| t_ns.max(last.t_ns));
        self.pending.push_back(PendingEdge {
            t_ns,
            button,
            pressed,
        });
    }
}

/// `v`, shortened to length 1 when it is longer; a non-finite pair is zero.
fn unit_disc(v: euc_math::Vec2) -> euc_math::Vec2 {
    if !(v.x.is_finite() && v.y.is_finite()) {
        return euc_math::Vec2::ZERO;
    }
    let len = v.length();
    if len > 1.0 {
        v * (1.0 / len)
    } else {
        v
    }
}

fn set_bit(bits: &mut u64, button: u8, on: bool) {
    if on {
        *bits |= 1u64 << button;
    } else {
        *bits &= !(1u64 << button);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Binding, Control, InputAction, InputContext, Trigger};
    use euc_math::{Rng, StreamId};
    use euc_platform::{DeviceId, KeyCode, RawInputEvent, RawInputKind};

    const A: InputAction = InputAction::button("a");
    const B: InputAction = InputAction::button("b");
    const C: InputAction = InputAction::button("c");
    const D: InputAction = InputAction::button("d");
    const MENU: InputAction = InputAction::button("menu").local();
    const KEYS: [KeyCode; 4] = [KeyCode::A, KeyCode::B, KeyCode::C, KeyCode::D];
    const TICK_NS: u64 = 1_000_000_000 / 60;

    fn map() -> ActionMap {
        let mut map = ActionMap::new(&[A, B, C, D, MENU]);
        let mut ctx = InputContext::new("play", 0);
        for (action, key) in [A, B, C, D].iter().zip(KEYS) {
            ctx = ctx.bind(Binding::new(action.id, Control::Key(key), Trigger::Down));
        }
        map.push_context(ctx);
        map
    }

    fn key(t_ns: u64, key: KeyCode, pressed: bool) -> RawInputEvent {
        RawInputEvent {
            device: DeviceId::KEYBOARD,
            t_ns,
            kind: RawInputKind::Key {
                key,
                pressed,
                repeat: false,
            },
        }
    }

    #[test]
    fn schema_lists_net_actions_by_name() {
        let assembler = InputFrameAssembler::from_map(&map(), 8).unwrap();
        assert_eq!(assembler.schema().buttons(), ["a", "b", "c", "d"]);
        assert!(assembler.schema().axes().is_empty());
    }

    #[test]
    fn edges_past_three_spill_to_next_frame() {
        let mut map = map();
        let mut assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
        let p = PlayerSlot(0);
        // Five presses inside tick 0, then nothing.
        let events: Vec<_> = (0..4)
            .map(|i| key(1_000 + i * 1_000_000, KEYS[i as usize], true))
            .chain([key(5_000_000, KeyCode::A, false)])
            .collect();
        map.process(p, &events, 6_000_000);
        assembler.observe(&map, p, 6_000_000);
        assert_eq!(assembler.pending_edges(p), 5);
        let f0 = assembler.assemble(p, 0, 0, TICK_NS);
        assert_eq!(f0.edges.len(), 3);
        assert!(f0.edges.iter().all(|e| e.pressed));
        assert_eq!(
            f0.edges.iter().map(|e| e.button).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        // The bits agree with the edges carried, not with the keys still to come.
        assert_eq!(f0.buttons, 0b0111);
        assert!(f0.edges[0].sub_tick.0 < f0.edges[2].sub_tick.0);
        let f1 = assembler.assemble(p, 1, TICK_NS, TICK_NS);
        assert_eq!(f1.edges.len(), 2);
        // Spilled edges count from the start of the tick that carries them.
        assert!(f1.edges.iter().all(|e| e.sub_tick.0 == 0));
        assert_eq!((f1.edges[0].button, f1.edges[0].pressed), (3, true));
        assert_eq!((f1.edges[1].button, f1.edges[1].pressed), (0, false));
        assert_eq!(f1.buttons, 0b1110);
        assert_eq!(assembler.pending_edges(p), 0);
        let f2 = assembler.assemble(p, 2, 2 * TICK_NS, TICK_NS);
        assert!(f2.edges.is_empty());
        assert_eq!(f2.buttons, 0b1110);
    }

    #[test]
    fn a_tap_inside_one_sample_is_two_edges() {
        let mut map = map();
        let mut assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
        let p = PlayerSlot(0);
        map.process(
            p,
            &[key(1_000, KeyCode::B, true), key(2_000, KeyCode::B, false)],
            3_000,
        );
        assembler.observe(&map, p, 3_000);
        let f = assembler.assemble(p, 0, 0, TICK_NS);
        assert_eq!(
            f.edges
                .iter()
                .map(|e| (e.button, e.pressed))
                .collect::<Vec<_>>(),
            [(1, true), (1, false)]
        );
        assert_eq!(f.buttons, 0);
    }

    /// Frame bits after applying each frame's edges in turn, as a receiver does.
    fn apply(bits: &mut u64, frame: &InputFrame) {
        for e in &frame.edges {
            set_bit(bits, e.button, e.pressed);
        }
    }

    #[test]
    fn frame_matches_actions() {
        for seed in 0..40 {
            let mut rng = Rng::stream(seed, StreamId::from_name("input.frames"));
            let mut map = map();
            let mut assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
            let p = PlayerSlot(0);
            let mut down = [false; 4];
            let frame_ns = 1_000_000_000 / 144;
            let (mut now, mut tick, mut received) = (0u64, 0u64, 0u64);
            for _ in 0..600 {
                let mut events = Vec::new();
                let n = rng.next_u32() % 4;
                let mut t = now;
                for _ in 0..n {
                    t += 1 + u64::from(rng.next_u32()) % (frame_ns / 4);
                    let k = (rng.next_u32() % 4) as usize;
                    down[k] = !down[k];
                    events.push(key(t, KEYS[k], down[k]));
                }
                now += frame_ns;
                map.process(p, &events, now);
                assembler.observe(&map, p, now);
                while (tick + 1) * TICK_NS <= now {
                    let frame = assembler.assemble(p, tick, tick * TICK_NS, TICK_NS);
                    assert_eq!(frame.tick, tick);
                    assert!(frame.edges.len() <= MAX_EDGES_PER_FRAME);
                    apply(&mut received, &frame);
                    assert_eq!(received, frame.buttons, "seed {seed} tick {tick}");
                    tick += 1;
                }
                // Once every edge has gone out, the bits are the buttons as pressed. The
                // actions agree except on a sample that held a whole tap, which they keep
                // down for that sample so it is not lost; the frame carries it as two edges.
                if assembler.pending_edges(p) == 0 {
                    let keys = down
                        .iter()
                        .enumerate()
                        .fold(0u64, |bits, (i, d)| bits | u64::from(*d) << i);
                    assert_eq!(received, keys, "seed {seed} at {now}");
                    let tapped: Vec<KeyCode> = KEYS
                        .iter()
                        .copied()
                        .filter(|k| {
                            events.iter().filter(|e| {
                                matches!(e.kind, RawInputKind::Key { key, .. } if key == *k)
                            }).count()
                                >= 2
                        })
                        .collect();
                    for (i, action) in [A, B, C, D].iter().enumerate() {
                        if !tapped.contains(&KEYS[i]) {
                            let held = map.state(p, action.id).value == ActionValue::Button(true);
                            assert_eq!(held, down[i], "seed {seed} action {i}");
                        }
                    }
                }
            }
        }
    }

    /// Feeds `samples` to `runtime`, assembling every tick that ends by each sample.
    fn run(
        runtime: &mut crate::InputRuntime,
        samples: &[(u64, Vec<RawInputEvent>)],
    ) -> Vec<(PlayerSlot, InputFrame)> {
        let mut out = Vec::new();
        let mut tick = 0;
        for (now, events) in samples {
            runtime.feed(&[], events, *now);
            while (tick + 1) * TICK_NS <= *now {
                out.extend(runtime.assemble_frames(tick, tick * TICK_NS, TICK_NS));
                tick += 1;
            }
        }
        out
    }

    #[test]
    fn recorded_raw_events_replay_to_the_same_frames() {
        let mut rng = Rng::stream(3, StreamId::from_name("input.replay"));
        let frame_ns = 1_000_000_000 / 90;
        let mut down = [false; 4];
        let samples: Vec<(u64, Vec<RawInputEvent>)> = (1..=300u64)
            .map(|k| {
                let mut events = Vec::new();
                for _ in 0..rng.next_u32() % 3 {
                    let t = (k - 1) * frame_ns + 1 + u64::from(rng.next_u32()) % frame_ns;
                    let i = (rng.next_u32() % 4) as usize;
                    down[i] = !down[i];
                    events.push(key(t, KEYS[i], down[i]));
                }
                events.sort_by_key(|e| e.t_ns);
                (k * frame_ns, events)
            })
            .collect();
        let runtime = |map: ActionMap| {
            let mut runtime = crate::InputRuntime::new(map);
            runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
            runtime
        };
        let mut live = runtime(map());
        live.recorder.start(3, 0);
        let frames = run(&mut live, &samples);
        let recording = live.recorder.stop().unwrap();
        assert!(frames.iter().any(|(_, f)| !f.edges.is_empty()));
        let replayed: Vec<(u64, Vec<RawInputEvent>)> = recording
            .samples
            .iter()
            .map(|s| (s.now_ns, s.events.clone()))
            .collect();
        let mut again = runtime(map());
        assert_eq!(run(&mut again, &replayed), frames);
    }
}
