//! Input from agents and scripts: frames made from action values, the source that hands them to
//! their ticks, and the debug overlay's page of live action values (INPUT-03).
//!
//! An injected frame goes the same way as a device's (INPUT-D7): it is an [`InputFrame`] in the
//! assembler's schema, handed out through [`InputSource`]. It always carries
//! [`InputFrameFlags::SYNTHESIZED`], so a recording, a server audit or a replay diff can tell it
//! from a player's.

use std::collections::BTreeMap;

use crate::action::{ActionId, ActionValue, ActionValueKind, InputAction};
use crate::assemble::InputFrameAssembler;
use crate::context::{BindingDef, ContextDef};
use crate::error::InputError;
use crate::frame::{ActionEdge, InputFrame, InputFrameFlags, SubTick, MAX_EDGES_PER_FRAME};
use crate::frame_record::InputSource;
use crate::map::{ActionMap, PlayerSlot};

impl InputFrameAssembler {
    /// A frame for `tick` holding `values`, with every other net action at rest. Buttons that
    /// differ from `previous` get an edge at the tick's start, so the frame's edges and bits
    /// agree; more than [`MAX_EDGES_PER_FRAME`] changes in one tick are refused rather than
    /// spilled. Axes are clamped to `[-1, 1]`. The frame is flagged `SYNTHESIZED`.
    pub fn synthesize(
        &self,
        previous: Option<&InputFrame>,
        tick: u64,
        values: &[(ActionId, ActionValue)],
    ) -> Result<InputFrame, InputError> {
        let mut frame = InputFrame::new(tick, self.schema().axes().len());
        for &(action, value) in values {
            if let Some(button) = self.button_of(action) {
                frame.set_button(button, value.is_active());
            } else if let Some((x, y)) = self.axes_of(action) {
                let v = value.as_vec2();
                frame.axes[x] = v.x.clamp(-1.0, 1.0);
                if let Some(y) = y {
                    frame.axes[y] = v.y.clamp(-1.0, 1.0);
                }
            } else {
                return Err(InputError::UnknownAction(action));
            }
        }
        let before = previous.map_or(0, |p| p.buttons);
        let changed = before ^ frame.buttons;
        if changed.count_ones() as usize > MAX_EDGES_PER_FRAME {
            return Err(InputError::Encode(format!(
                "{} buttons change in one injected tick; at most {MAX_EDGES_PER_FRAME}",
                changed.count_ones()
            )));
        }
        for button in 0..64u8 {
            if changed & (1u64 << button) != 0 {
                frame.edges.push(ActionEdge {
                    button,
                    pressed: frame.button(button),
                    sub_tick: SubTick(0),
                });
            }
        }
        if let Some(previous) = previous {
            frame.view = previous.view;
            frame.device_kind = previous.device_kind;
        }
        frame.flags = InputFrameFlags(InputFrameFlags::SYNTHESIZED);
        Ok(frame)
    }

    /// Each of the map's net actions with its value in `frame`, in name order.
    pub fn frame_values<'m>(
        &self,
        map: &'m ActionMap,
        frame: &InputFrame,
    ) -> Vec<(&'m InputAction, ActionValue)> {
        let mut out: Vec<_> = map
            .actions()
            .filter(|a| a.net)
            .filter_map(|action| {
                let value = if let Some(button) = self.button_of(action.id) {
                    ActionValue::Button(frame.button(button))
                } else {
                    let (x, y) = self.axes_of(action.id)?;
                    let at = |i: usize| frame.axes.get(i).copied().unwrap_or(0.0);
                    match (action.kind, y) {
                        (ActionValueKind::Axis2D, Some(y)) => {
                            ActionValue::Axis2D(euc_math::Vec2::new(at(x), at(y)))
                        }
                        _ => ActionValue::Axis1D(at(x)),
                    }
                };
                Some((action, value))
            })
            .collect();
        out.sort_by(|a, b| a.0.name.cmp(b.0.name));
        out
    }
}

impl ActionMap {
    /// The contexts active for `player`, highest priority first, as data. A binding to an
    /// action the map does not know names it by its id.
    pub fn active_contexts(&self, player: PlayerSlot) -> Vec<ContextDef> {
        self.ordered_contexts(player)
            .into_iter()
            .map(|(_, context)| ContextDef {
                name: context.name.to_string(),
                priority: context.priority,
                consume: context.consume.clone(),
                bindings: context
                    .bindings
                    .iter()
                    .map(|b| BindingDef {
                        action: self
                            .action(b.action)
                            .map_or_else(|| format!("#{:08x}", b.action.0), |a| a.name.into()),
                        control: b.control.clone(),
                        trigger: b.trigger,
                        modifiers: b.modifiers.clone(),
                    })
                    .collect(),
            })
            .collect()
    }
}

/// Frames queued by tick for each player, handed out once each.
#[derive(Clone, Debug, Default)]
pub struct InjectedFrames {
    frames: BTreeMap<PlayerSlot, BTreeMap<u64, InputFrame>>,
}

impl InjectedFrames {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues `frame` for its tick, replacing one already queued there.
    pub fn push(&mut self, player: PlayerSlot, frame: InputFrame) {
        self.frames
            .entry(player)
            .or_default()
            .insert(frame.tick, frame);
    }

    /// The frame queued for `player` at `tick`, left in the queue.
    pub fn peek(&self, player: PlayerSlot, tick: u64) -> Option<&InputFrame> {
        self.frames.get(&player)?.get(&tick)
    }

    /// The last frame queued for `player` at or before `tick`.
    pub fn latest(&self, player: PlayerSlot, tick: u64) -> Option<&InputFrame> {
        self.frames
            .get(&player)?
            .range(..=tick)
            .next_back()
            .map(|(_, f)| f)
    }

    /// The players with frames queued or held, in slot order.
    pub fn players(&self) -> impl Iterator<Item = PlayerSlot> + '_ {
        self.frames.keys().copied()
    }

    /// Frames still queued for `player`.
    pub fn queued(&self, player: PlayerSlot) -> usize {
        self.frames.get(&player).map_or(0, BTreeMap::len)
    }

    /// Drops every frame before `tick`.
    pub fn discard_before(&mut self, tick: u64) {
        for frames in self.frames.values_mut() {
            *frames = frames.split_off(&tick);
        }
    }
}

impl InputSource for InjectedFrames {
    fn frame(&mut self, player: PlayerSlot, tick: u64) -> Option<InputFrame> {
        self.frames.get_mut(&player)?.remove(&tick)
    }
}

/// The input debug overlay's page: one player's frame flags and every action's live value.
#[derive(Clone, Debug, PartialEq)]
pub struct InputOverlay {
    pub player: PlayerSlot,
    pub tick: u64,
    pub synthesized: bool,
    /// `(action, value)` in name order: net actions from the frame, local actions from the map.
    pub actions: Vec<(String, ActionValue)>,
    pub contexts: Vec<String>,
}

impl InputOverlay {
    pub fn new(
        map: &ActionMap,
        assembler: &InputFrameAssembler,
        player: PlayerSlot,
        frame: &InputFrame,
    ) -> Self {
        let mut actions: Vec<(String, ActionValue)> = assembler
            .frame_values(map, frame)
            .into_iter()
            .map(|(a, v)| (a.name.to_string(), v))
            .collect();
        actions.extend(
            map.actions()
                .filter(|a| !a.net)
                .map(|a| (a.name.to_string(), map.state(player, a.id).value)),
        );
        actions.sort_by(|a, b| a.0.cmp(&b.0));
        Self {
            player,
            tick: frame.tick,
            synthesized: frame.flags.contains(InputFrameFlags::SYNTHESIZED),
            actions,
            contexts: map.context_names(player),
        }
    }

    /// The page as text lines.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "input  player {}  tick {}{}",
            self.player.0,
            self.tick,
            if self.synthesized {
                "  synthesized"
            } else {
                ""
            }
        )];
        lines.push(format!("contexts  {}", self.contexts.join(" > ")));
        let width = self.actions.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
        for (name, value) in &self.actions {
            let shown = match value {
                ActionValue::Button(down) => (if *down { "down" } else { "up" }).to_string(),
                ActionValue::Axis1D(v) => format!("{v:+.2}"),
                ActionValue::Axis2D(v) => format!("({:+.2}, {:+.2})", v.x, v.y),
            };
            lines.push(format!("{name:<width$}  {shown}"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Binding, Control, InputContext, Trigger};
    use euc_math::Vec2;
    use euc_platform::KeyCode;

    const JUMP: InputAction = InputAction::button("jump");
    const MOVE: InputAction = InputAction::axis2d("move");
    const MENU: InputAction = InputAction::button("menu").local();

    fn map() -> ActionMap {
        let mut map = ActionMap::new(&[JUMP, MOVE, MENU]);
        map.push_context(InputContext::new("play", 0).bind(Binding::new(
            JUMP.id,
            Control::Key(KeyCode::Space),
            Trigger::Down,
        )));
        map
    }

    #[test]
    fn injected_frames_are_synthesized_and_edge_on_change() {
        let map = map();
        let assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
        let values = [
            (JUMP.id, ActionValue::Button(true)),
            (MOVE.id, ActionValue::Axis2D(Vec2::new(0.5, -2.0))),
        ];
        let first = assembler.synthesize(None, 10, &values).unwrap();
        assert!(first.flags.contains(InputFrameFlags::SYNTHESIZED));
        assert_eq!(first.edges.len(), 1);
        assert!(first.edges[0].pressed);
        let held = assembler.synthesize(Some(&first), 11, &values).unwrap();
        assert!(held.edges.is_empty(), "a held button has no new edge");
        let read = assembler.frame_values(&map, &held);
        assert_eq!(read[0], (&JUMP, ActionValue::Button(true)));
        assert_eq!(read[1], (&MOVE, ActionValue::Axis2D(Vec2::new(0.5, -1.0))));
        assert_eq!(
            assembler.synthesize(None, 0, &[(MENU.id, ActionValue::Button(true))]),
            Err(InputError::UnknownAction(MENU.id)),
            "a local action is not in the frame"
        );
    }

    #[test]
    fn injected_frames_feed_their_ticks_once() {
        let map = map();
        let assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
        let mut source = InjectedFrames::new();
        let player = PlayerSlot(0);
        let mut previous = None;
        for tick in 4..7 {
            let frame = assembler
                .synthesize(
                    previous.as_ref(),
                    tick,
                    &[(JUMP.id, ActionValue::Button(true))],
                )
                .unwrap();
            source.push(player, frame.clone());
            previous = Some(frame);
        }
        assert_eq!(source.queued(player), 3);
        assert_eq!(source.latest(player, 100).unwrap().tick, 6);
        assert!(source.frame(player, 4).unwrap().button(0));
        assert!(source.frame(player, 4).is_none());
        source.discard_before(6);
        assert_eq!(source.queued(player), 1);
    }

    #[test]
    fn overlay_lists_live_values_and_contexts() {
        let map = map();
        let assembler = InputFrameAssembler::from_map(&map, 8).unwrap();
        let frame = assembler
            .synthesize(None, 3, &[(JUMP.id, ActionValue::Button(true))])
            .unwrap();
        let lines = InputOverlay::new(&map, &assembler, PlayerSlot(0), &frame).lines();
        assert_eq!(lines[0], "input  player 0  tick 3  synthesized");
        assert_eq!(lines[1], "contexts  play");
        assert_eq!(lines[2], "jump  down");
        assert_eq!(lines[3], "menu  up");
        assert_eq!(lines[4], "move  (+0.00, +0.00)");
        let contexts = map.active_contexts(PlayerSlot(0));
        assert_eq!(contexts[0].bindings[0].action, "jump");
    }
}
