//! The mapper: raw events in, per-player action states out.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use euc_math::Vec2;
use euc_platform::{InputEvent, PadAxis, RawInputEvent, Side};

use crate::action::{
    ActionId, ActionPhase, ActionState, ActionValue, ActionValueKind, InputAction,
};
use crate::context::{Binding, ConsumePolicy, ContextStack, InputContext};
use crate::control::{stick_axes, ControlKey, PlayerControls};
use crate::modifier::InputTuning;
use crate::rebind::{Overrides, PendingRebind, RebindOptions, RebindStatus, RebindTicket};
use crate::touch::{TouchButtonId, TouchControls, TouchLayout, TouchSetup, TouchView};
use crate::trigger::{Edges, TriggerState};

/// A local player index. Network identity belongs to gameplay and netcode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerSlot(pub u8);

/// A stick used as a button counts as pressed past this deflection.
pub const STICK_PRESS: f32 = 0.5;

/// Presses kept per action in the input buffer.
const BUFFER_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug)]
struct ActionRecord {
    state: ActionState,
    /// The context whose binding drove the action while it was active.
    source: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
struct BufferedPress {
    t_ns: u64,
    consumed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct PlayerRuntime {
    pub controls: PlayerControls,
    triggers: BTreeMap<(u64, usize), TriggerState>,
    states: BTreeMap<ActionId, ActionRecord>,
    buffer: BTreeMap<ActionId, VecDeque<BufferedPress>>,
    now_ns: u64,
}

/// One context with the player's binding overrides applied.
pub(crate) struct ResolvedContext {
    pub id: u64,
    pub consume: ConsumePolicy,
    pub context_name: String,
    pub bindings: Vec<Binding>,
    consumes: Vec<bool>,
}

/// Per-player action state for the contexts currently on the stack.
pub struct ActionMap {
    pub(crate) actions: BTreeMap<ActionId, InputAction>,
    shared: ContextStack,
    player_stacks: BTreeMap<PlayerSlot, ContextStack>,
    pub(crate) overrides: BTreeMap<PlayerSlot, Overrides>,
    pub(crate) presets: BTreeMap<String, Overrides>,
    pub(crate) player_preset: BTreeMap<PlayerSlot, String>,
    tuning: BTreeMap<PlayerSlot, InputTuning>,
    default_tuning: InputTuning,
    pub(crate) players: BTreeMap<PlayerSlot, PlayerRuntime>,
    pub(crate) rebind: Option<PendingRebind>,
    pub(crate) rebind_results: BTreeMap<RebindTicket, RebindStatus>,
    pub(crate) next_ticket: u64,
    pub(crate) rebind_options: RebindOptions,
    touch: TouchSetup,
}

impl ActionMap {
    pub fn new(actions: &[InputAction]) -> Self {
        Self {
            actions: actions.iter().map(|a| (a.id, *a)).collect(),
            shared: ContextStack::default(),
            player_stacks: BTreeMap::new(),
            overrides: BTreeMap::new(),
            presets: BTreeMap::new(),
            player_preset: BTreeMap::new(),
            tuning: BTreeMap::new(),
            default_tuning: InputTuning::default(),
            players: BTreeMap::new(),
            rebind: None,
            rebind_results: BTreeMap::new(),
            next_ticket: 1,
            rebind_options: RebindOptions::default(),
            touch: TouchSetup::default(),
        }
    }

    /// Registers more actions.
    pub fn add_actions(&mut self, actions: &[InputAction]) {
        for action in actions {
            self.actions.insert(action.id, *action);
        }
    }

    pub fn action(&self, id: ActionId) -> Option<&InputAction> {
        self.actions.get(&id)
    }

    pub fn actions(&self) -> impl Iterator<Item = &InputAction> {
        self.actions.values()
    }

    /// Pushes a context for every local player.
    pub fn push_context(&mut self, context: InputContext) {
        self.shared.push(context);
    }

    /// Removes the most recently pushed shared context.
    pub fn pop_context(&mut self) -> Option<InputContext> {
        self.shared.pop()
    }

    /// Removes the most recently pushed shared context with this name.
    pub fn remove_context(&mut self, name: &str) -> bool {
        self.shared.remove(name)
    }

    /// Pushes a context for one local player only.
    pub fn push_player_context(&mut self, player: PlayerSlot, context: InputContext) {
        self.player_stacks
            .entry(player)
            .or_insert_with(|| ContextStack::with_id_base((u64::from(player.0) + 1) << 40))
            .push(context);
    }

    pub fn remove_player_context(&mut self, player: PlayerSlot, name: &str) -> bool {
        self.player_stacks
            .get_mut(&player)
            .is_some_and(|stack| stack.remove(name))
    }

    /// The shared stack.
    pub fn contexts(&self) -> &ContextStack {
        &self.shared
    }

    /// Context names active for a player, highest priority first.
    pub fn context_names(&self, player: PlayerSlot) -> Vec<String> {
        self.ordered_contexts(player)
            .into_iter()
            .map(|(_, c)| c.name.to_string())
            .collect()
    }

    /// Sets a player's stick, look and haptics tuning.
    pub fn set_tuning(&mut self, player: PlayerSlot, tuning: InputTuning) {
        self.tuning.insert(player, tuning);
    }

    /// Sets the tuning every player without their own uses.
    pub fn set_default_tuning(&mut self, tuning: InputTuning) {
        self.default_tuning = tuning;
    }

    pub fn tuning(&self, player: PlayerSlot) -> &InputTuning {
        self.tuning.get(&player).unwrap_or(&self.default_tuning)
    }

    /// The state of an action after the latest sample.
    pub fn state(&self, player: PlayerSlot, action: ActionId) -> ActionState {
        self.players
            .get(&player)
            .and_then(|p| p.states.get(&action))
            .map(|r| r.state)
            .unwrap_or_else(|| ActionState::idle(self.kind(action)))
    }

    /// True while a button action is down, or on the sample a press trigger fires.
    pub fn pressed(&self, player: PlayerSlot, action: ActionId) -> bool {
        let state = self.state(player, action);
        state.phase.is_active() && matches!(state.value, ActionValue::Button(true))
    }

    /// True on the sample the action's trigger fired.
    pub fn triggered(&self, player: PlayerSlot, action: ActionId) -> bool {
        self.state(player, action).phase == ActionPhase::Triggered
    }

    pub fn axis1d(&self, player: PlayerSlot, action: ActionId) -> f32 {
        self.state(player, action).value.as_f32()
    }

    pub fn axis2d(&self, player: PlayerSlot, action: ActionId) -> Vec2 {
        self.state(player, action).value.as_vec2()
    }

    /// The raw position of a stick, before any dead zone. The dead-zone visualizer reads it.
    pub fn raw_stick(&self, player: PlayerSlot, side: Side) -> Vec2 {
        let (x, y) = stick_axes(side);
        self.players
            .get(&player)
            .map(|p| Vec2::new(p.controls.axis(x), p.controls.axis(y)))
            .unwrap_or(Vec2::ZERO)
    }

    /// The raw value of one pad axis.
    pub fn raw_axis(&self, player: PlayerSlot, axis: PadAxis) -> f32 {
        self.players
            .get(&player)
            .map(|p| p.controls.axis(axis))
            .unwrap_or(0.0)
    }

    /// The game's on-screen touch controls (INPUT-19), in window pixels: bind
    /// `Control::TouchStick`, `TouchButton` and `TouchAim` to them by index. Set a new one when
    /// the window resizes; a finger on a control keeps it while the control is still there.
    pub fn set_touch_layout(&mut self, layout: TouchLayout) {
        self.touch.layout = layout;
    }

    pub fn touch_layout(&self) -> &TouchLayout {
        &self.touch.layout
    }

    /// Whether the touch controls take fingers (`input.touch_controls`; `Auto` by default).
    pub fn set_touch_controls(&mut self, mode: TouchControls) {
        self.touch.mode = mode;
    }

    pub fn touch_controls(&self) -> TouchControls {
        self.touch.mode
    }

    /// Hides or shows one button of the touch layout (INPUT-20), so a game shows buttons by
    /// its state without swapping layouts. A hidden button takes no fingers, a finger holding
    /// it lets go (the button is released at the next sample or touch), and its view says
    /// `hidden` so it is not drawn. Buttons are shown unless hidden; the choice outlives a new
    /// layout.
    pub fn set_touch_button_hidden(&mut self, button: TouchButtonId, hidden: bool) {
        if hidden {
            self.touch.hidden.insert(button.0);
        } else {
            self.touch.hidden.remove(&button.0);
        }
    }

    /// Whether the game hid `button`.
    pub fn touch_button_hidden(&self, button: TouchButtonId) -> bool {
        self.touch.hidden.contains(&button.0)
    }

    /// How quickly a finger lifts from a stick, never having left its dead zone, for it to be
    /// a tap (`Control::TouchTap`, INPUT-20); `input.touch_tap_secs`, 0.25 s by default.
    pub fn set_touch_tap_secs(&mut self, secs: f32) {
        let secs = if secs.is_finite() { secs } else { 0.0 };
        self.touch.tap_ns = crate::trigger::secs_to_ns(secs);
    }

    pub fn touch_tap_secs(&self) -> f32 {
        (self.touch.tap_ns as f64 / 1e9) as f32
    }

    /// A player's touch controls as they stand, for the game to draw: whether they show, each
    /// stick's base, knob, value and facing, and each button's press and aim.
    pub fn touch_view(&self, player: PlayerSlot) -> TouchView {
        match self.players.get(&player) {
            Some(p) => p.controls.touch.view(&self.touch),
            None => crate::touch::TouchState::default().view(&self.touch),
        }
    }

    /// The latest cursor position, in window pixels.
    pub fn cursor(&self, player: PlayerSlot) -> Option<Vec2> {
        self.players.get(&player).and_then(|p| p.controls.cursor)
    }

    /// Returns the newest unconsumed press of `action` within `within_secs` of the latest
    /// sample and marks it consumed, so one press fires one ability. `within_secs <= 0` uses
    /// the action's `buffer_secs`, then `input.buffer_secs_default`.
    pub fn consume_buffered(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        within_secs: f32,
    ) -> Option<u64> {
        let window = if within_secs > 0.0 {
            within_secs
        } else {
            match self.actions.get(&action) {
                Some(a) if a.buffer_secs > 0.0 => a.buffer_secs,
                _ => self.tuning(player).buffer_secs_default,
            }
        };
        let window_ns = crate::trigger::secs_to_ns(window);
        let runtime = self.players.get_mut(&player)?;
        let now = runtime.now_ns;
        let presses = runtime.buffer.get_mut(&action)?;
        let press = presses
            .iter_mut()
            .rev()
            .find(|p| !p.consumed && now.saturating_sub(p.t_ns) <= window_ns)?;
        press.consumed = true;
        Some(press.t_ns)
    }

    /// Applies one slice of timestamped events for a player and evaluates every action at
    /// `now_ns`. Events should be in timestamp order, as [`euc_platform::RawInput`] drains
    /// them.
    pub fn process(&mut self, player: PlayerSlot, events: &[RawInputEvent], now_ns: u64) {
        self.players
            .entry(player)
            .or_default()
            .controls
            .begin_sample();
        // A button the game hid since the last sample lets its finger go.
        let first_ns = events.first().map_or(now_ns, |e| e.t_ns);
        if let Some(runtime) = self.players.get_mut(&player) {
            runtime.controls.fit_touch(&self.touch, first_ns);
        }
        for event in events {
            if self.try_capture(player, event) {
                continue;
            }
            if let Some(runtime) = self.players.get_mut(&player) {
                runtime
                    .controls
                    .apply_with_touch(&event.kind, event.t_ns, &self.touch);
            }
        }
        self.expire_rebind(now_ns);
        self.evaluate(player, now_ns);
    }

    /// The phase 1 entry point: one slice of untimed events, `dt` seconds after the
    /// previous sample. Events are stamped at the end of the slice.
    pub fn sample(&mut self, player: PlayerSlot, events: &[InputEvent], dt: f32) {
        let last = self.players.get(&player).map(|p| p.now_ns).unwrap_or(0);
        let now = last + (f64::from(dt.max(0.0)) * 1e9) as u64;
        let raw: Vec<RawInputEvent> = events
            .iter()
            .map(|e| RawInputEvent {
                device: e.device(),
                t_ns: now,
                kind: e.to_raw(),
            })
            .collect();
        self.process(player, &raw, now);
    }

    /// A hash of every player's action states. Replays compare it sample by sample.
    pub fn digest(&self) -> u64 {
        let mut h = Fnv64::default();
        for (player, runtime) in &self.players {
            h.u64(u64::from(player.0));
            for (id, record) in &runtime.states {
                let s = record.state;
                h.u64(u64::from(id.0));
                h.u64(s.phase as u64);
                let (x, y) = match s.value {
                    ActionValue::Button(b) => (f32::from(u8::from(b)), 0.0),
                    ActionValue::Axis1D(v) => (v, 0.0),
                    ActionValue::Axis2D(v) => (v.x, v.y),
                };
                h.u64(u64::from(x.to_bits()));
                h.u64(u64::from(y.to_bits()));
                h.u64(u64::from(s.held_secs.to_bits()));
                h.u64(s.pressed_ns.unwrap_or(u64::MAX));
                h.u64(s.released_ns.unwrap_or(u64::MAX));
            }
        }
        h.finish()
    }

    /// Players the map has seen.
    pub fn players(&self) -> Vec<PlayerSlot> {
        self.players.keys().copied().collect()
    }

    fn kind(&self, action: ActionId) -> ActionValueKind {
        self.actions
            .get(&action)
            .map(|a| a.kind)
            .unwrap_or(ActionValueKind::Button)
    }

    pub(crate) fn ordered_contexts(&self, player: PlayerSlot) -> Vec<(u64, &InputContext)> {
        let mut out = self.shared.ordered();
        if let Some(stack) = self.player_stacks.get(&player) {
            out.extend(stack.ordered());
        }
        out.sort_by_key(|(id, c)| std::cmp::Reverse((c.priority, *id)));
        out
    }

    /// Contexts for a player, highest first, with binding overrides applied.
    pub(crate) fn resolved_contexts(&self, player: PlayerSlot) -> Vec<ResolvedContext> {
        self.ordered_contexts(player)
            .into_iter()
            .map(|(id, context)| {
                let bindings = self.effective_bindings(player, context);
                let consumes = bindings
                    .iter()
                    .map(|b| context.consumes(b.action))
                    .collect();
                ResolvedContext {
                    id,
                    consume: context.consume.clone(),
                    context_name: context.name.to_string(),
                    bindings,
                    consumes,
                }
            })
            .collect()
    }

    pub(crate) fn evaluate(&mut self, player: PlayerSlot, now_ns: u64) {
        let contexts = self.resolved_contexts(player);
        let tuning = self.tuning(player).clone();
        let kinds: BTreeMap<ActionId, ActionValueKind> =
            self.actions.iter().map(|(id, a)| (*id, a.kind)).collect();
        let runtime = self.players.entry(player).or_default();
        runtime.now_ns = now_ns;

        let mut blocked_all = false;
        let mut blocked: BTreeSet<ControlKey> = BTreeSet::new();
        let mut claimed: BTreeMap<ActionId, Claim> = BTreeMap::new();
        let mut keys = Vec::new();
        let mut live_triggers = BTreeSet::new();
        for context in &contexts {
            if blocked_all {
                break;
            }
            let mut consumed_here = Vec::new();
            for (i, binding) in context.bindings.iter().enumerate() {
                keys.clear();
                binding.control.keys(&mut keys);
                if keys.iter().any(|k| blocked.contains(k)) {
                    continue;
                }
                if context.consumes[i] {
                    consumed_here.extend(keys.iter().copied());
                }
                let Some(kind) = kinds.get(&binding.action).copied() else {
                    continue;
                };
                if claimed
                    .get(&binding.action)
                    .is_some_and(|c| c.context != context.id)
                {
                    continue;
                }
                let reading = runtime.controls.read(&binding.control);
                let two_d = kind == ActionValueKind::Axis2D;
                let mut value = reading.value;
                for modifier in &binding.modifiers {
                    value = modifier.apply(value, &binding.control, &tuning, two_d);
                }
                if !two_d {
                    value.y = 0.0;
                }
                let actuated = if reading.digital {
                    reading.down
                } else if kind == ActionValueKind::Button {
                    match binding.control.pad_side() {
                        Some((_, true)) => reading.value.x > tuning.trigger_threshold,
                        _ => value.length() >= STICK_PRESS,
                    }
                } else {
                    value.x != 0.0 || value.y != 0.0
                };
                let edges = Edges {
                    actuated,
                    pressed_ns: reading.pressed_ns,
                    released_ns: reading.released_ns,
                };
                let key = (context.id, i);
                live_triggers.insert(key);
                // A binding seen for the first time (its context was just pushed or
                // unblocked) treats a control held from before as held, not as a new press.
                let fresh = runtime.controls.touched_any(&keys);
                let state = runtime.triggers.entry(key).or_insert_with(|| TriggerState {
                    was_actuated: actuated && !fresh && edges.pressed_ns.is_none(),
                    since_ns: now_ns,
                    ..TriggerState::default()
                });
                let outcome = binding.trigger.step(state, edges, now_ns);
                let claim = claimed.entry(binding.action).or_insert(Claim {
                    context: context.id,
                    phase: ActionPhase::Idle,
                    value: ActionValue::zero(kind),
                    held_secs: 0.0,
                    pressed_ns: None,
                    released_ns: None,
                });
                if rank(outcome.phase) > rank(claim.phase) {
                    claim.phase = outcome.phase;
                }
                claim.held_secs = claim.held_secs.max(outcome.held_secs);
                if reading.pressed_ns.is_some() || (outcome.phase == ActionPhase::Started) {
                    claim.pressed_ns = reading.pressed_ns.or(Some(now_ns));
                }
                if reading.released_ns.is_some() {
                    claim.released_ns = reading.released_ns;
                }
                if outcome.fire {
                    claim.value = match kind {
                        ActionValueKind::Button => ActionValue::Button(true),
                        ActionValueKind::Axis1D => {
                            let old = claim.value.as_f32();
                            ActionValue::Axis1D(if value.x.abs() > old.abs() {
                                value.x
                            } else {
                                old
                            })
                        }
                        ActionValueKind::Axis2D => {
                            let old = claim.value.as_vec2();
                            ActionValue::Axis2D(if value.length() > old.length() {
                                value
                            } else {
                                old
                            })
                        }
                    };
                }
            }
            blocked.extend(consumed_here);
            if context.consume == ConsumePolicy::All {
                blocked_all = true;
            }
        }
        // Bindings that were not evaluated forget their trigger state, so a context that comes
        // back starts clean.
        runtime
            .triggers
            .retain(|key, _| live_triggers.contains(key));

        for (id, kind) in kinds {
            let prev = runtime.states.get(&id).copied();
            let claim = claimed.get(&id);
            let was_active = prev.is_some_and(|p| p.source.is_some() && p.state.phase.is_active());
            let mut state = match claim {
                Some(c) => ActionState {
                    value: c.value,
                    phase: c.phase,
                    held_secs: c.held_secs,
                    pressed_ns: c.pressed_ns.or(prev.and_then(|p| p.state.pressed_ns)),
                    released_ns: c.released_ns.or(prev.and_then(|p| p.state.released_ns)),
                },
                None => ActionState {
                    pressed_ns: prev.and_then(|p| p.state.pressed_ns),
                    released_ns: prev.and_then(|p| p.state.released_ns),
                    ..ActionState::idle(kind)
                },
            };
            let mut source = claim
                .filter(|c| c.phase.is_active() || c.value.is_active())
                .map(|c| c.context);
            let prev_source = prev.and_then(|p| p.source);
            let moved = claim.map(|c| c.context) != prev_source;
            if was_active && moved && !state.phase.is_active() {
                state = ActionState {
                    phase: ActionPhase::Canceled,
                    pressed_ns: state.pressed_ns,
                    released_ns: state.released_ns,
                    ..ActionState::idle(kind)
                };
                source = None;
            }
            if state.phase == ActionPhase::Triggered
                || (state.phase == ActionPhase::Started && state.value.is_active())
            {
                let presses = runtime.buffer.entry(id).or_default();
                presses.push_back(BufferedPress {
                    t_ns: state.pressed_ns.unwrap_or(now_ns),
                    consumed: false,
                });
                while presses.len() > BUFFER_DEPTH {
                    presses.pop_front();
                }
            }
            runtime.states.insert(id, ActionRecord { state, source });
        }
    }
}

struct Claim {
    context: u64,
    phase: ActionPhase,
    value: ActionValue,
    held_secs: f32,
    pressed_ns: Option<u64>,
    released_ns: Option<u64>,
}

fn rank(phase: ActionPhase) -> u8 {
    match phase {
        ActionPhase::Idle => 0,
        ActionPhase::Canceled => 1,
        ActionPhase::Completed => 2,
        ActionPhase::Ongoing => 3,
        ActionPhase::Started => 4,
        ActionPhase::Triggered => 5,
    }
}

/// 64-bit FNV-1a over little-endian words.
#[derive(Clone, Copy)]
pub(crate) struct Fnv64(u64);

impl Default for Fnv64 {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv64 {
    pub fn u64(&mut self, v: u64) {
        for byte in v.to_le_bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn finish(self) -> u64 {
        self.0
    }
}

impl ResolvedContext {
    pub(crate) fn name(&self) -> &str {
        &self.context_name
    }
}
