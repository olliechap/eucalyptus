//! The mapper: raw events in, per-player action states out.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use euc_math::Vec2;
use euc_platform::{DeviceId, InputEvent, PadAxis, RawInputEvent, Side};

use crate::access::{HoldAssist, Latch, LatchEvent};
use crate::action::{
    ActionId, ActionPhase, ActionState, ActionValue, ActionValueKind, InputAction,
};
use crate::context::{Binding, ConsumePolicy, ContextStack, InputContext};
use crate::control::{Control, ControlKey, PlayerControls};
use crate::modifier::InputTuning;
use crate::rebind::{Overrides, PendingRebind, RebindOptions, RebindStatus, RebindTicket};
use crate::remap::{ControlRemap, Hand, ReachedBy, Routes};
use crate::touch::{TouchButtonId, TouchControls, TouchLayout, TouchSetup, TouchView};
use crate::trigger::{Edges, Trigger, TriggerState};
use crate::InputError;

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

/// A binding that pass 1 of [`ActionMap::evaluate`] found live, with its reading.
#[derive(Clone, Copy, Debug)]
struct LiveBinding {
    /// Index of its context in the sample's resolved contexts.
    context: usize,
    /// Index of the binding in its context.
    binding: usize,
    action: ActionId,
    kind: ActionValueKind,
    value: Vec2,
    /// The physical edges.
    edges: Edges,
    /// The control was touched this sample.
    fresh: bool,
}

/// Where a player's remap comes from (INPUT-21), compared each sample to see it change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RemapSource {
    #[default]
    None,
    /// The `input.access.stick_swap` and `input.access.one_handed` rows.
    Rows(bool, Option<Hand>),
    /// [`ActionMap::set_control_remap`], by the number of the call.
    Game(u64),
}

/// A remap a game or player set, checked.
#[derive(Clone, Debug)]
struct PlayerRemap {
    call: u64,
    remap: ControlRemap,
    routes: Routes,
}

#[derive(Debug, Default)]
pub(crate) struct PlayerRuntime {
    pub controls: PlayerControls,
    triggers: BTreeMap<(u64, usize), TriggerState>,
    states: BTreeMap<ActionId, ActionRecord>,
    buffer: BTreeMap<ActionId, VecDeque<BufferedPress>>,
    now_ns: u64,
    /// Hold assist latches, one per assisted action (INPUT-11).
    latches: BTreeMap<ActionId, Latch>,
    /// Whether each binding feeding a latch was actuated at its last sample, and that
    /// sample's number.
    feed_actuated: BTreeMap<(u64, usize), (bool, u64)>,
    /// `ActionMap::release_assists` was called: every latch clears at the next sample.
    release_assists: bool,
    /// Samples evaluated.
    sample: u64,
    /// Which remap `controls` has (INPUT-21).
    remap: RemapSource,
    /// Devices that stopped driving the player since the last sample (INPUT-22).
    dropped: Vec<DeviceId>,
    // Buffers reused by every sample, so the passes allocate nothing once warm.
    live: Vec<LiveBinding>,
    latch_events: Vec<LatchEvent>,
    latch_down: Vec<bool>,
    keys: Vec<ControlKey>,
    hold_keys: Vec<ControlKey>,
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
    /// Each player's own hold assist per action, over their tuning's default (INPUT-11).
    pub(crate) hold_assists: BTreeMap<PlayerSlot, BTreeMap<ActionId, HoldAssist>>,
    /// Each player's own control remap, over the `input.access.*` rows (INPUT-21).
    remaps: BTreeMap<PlayerSlot, PlayerRemap>,
    /// Calls of [`ActionMap::set_control_remap`].
    remap_calls: u64,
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
            hold_assists: BTreeMap::new(),
            remaps: BTreeMap::new(),
            remap_calls: 0,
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

    /// The raw position of a physical stick, before any remap or dead zone: of the player's
    /// pads, the one pushed furthest. The dead-zone visualizer reads it.
    pub fn raw_stick(&self, player: PlayerSlot, side: Side) -> Vec2 {
        self.players
            .get(&player)
            .map(|p| p.controls.physical_stick(side))
            .unwrap_or(Vec2::ZERO)
    }

    /// The raw value of one physical pad axis, before any remap.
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
    /// the action's `buffer_secs`, then `input.buffer_secs_default`, either one multiplied by
    /// the player's timing leniency (`input.access.timing_leniency`); a window passed here is
    /// used as it is.
    pub fn consume_buffered(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        within_secs: f32,
    ) -> Option<u64> {
        let window = if within_secs > 0.0 {
            within_secs
        } else {
            let tuning = self.tuning(player);
            let base = match self.actions.get(&action) {
                Some(a) if a.buffer_secs > 0.0 => a.buffer_secs,
                _ => tuning.buffer_secs_default,
            };
            base * tuning.access.leniency()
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

    /// Sets a player's hold assist for one action (INPUT-11): `Some` is the player's own
    /// choice, `None` goes back to their default (`input.access.hold_assist`). Returns false,
    /// and changes nothing, for an unknown action or one that is not a holdable button
    /// ([`InputAction::holdable`]). A change clears the action's latch at the next sample.
    pub fn set_hold_assist(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        assist: Option<HoldAssist>,
    ) -> bool {
        if !self.actions.get(&action).is_some_and(takes_assist) {
            return false;
        }
        match assist {
            Some(assist) => {
                self.hold_assists
                    .entry(player)
                    .or_default()
                    .insert(action, assist);
            }
            None => {
                if let Some(choices) = self.hold_assists.get_mut(&player) {
                    choices.remove(&action);
                    if choices.is_empty() {
                        self.hold_assists.remove(&player);
                    }
                }
            }
        }
        true
    }

    /// The hold assist in force for a player's action: their own choice, else their default,
    /// and always `Off` for an action that is not a holdable button.
    pub fn hold_assist(&self, player: PlayerSlot, action: ActionId) -> HoldAssist {
        match self.actions.get(&action) {
            Some(info) => assist_in_force(
                info,
                self.hold_assists.get(&player),
                self.tuning(player).access.hold_assist,
            ),
            None => HoldAssist::Off,
        }
    }

    /// True when a hold assist's latch held the action at the latest sample.
    pub fn assisted(&self, player: PlayerSlot, action: ActionId) -> bool {
        self.players
            .get(&player)
            .and_then(|p| p.latches.get(&action))
            .is_some_and(|latch| latch.assisted)
    }

    /// Releases every hold assist of a player at the next sample: each latched action reads
    /// `Canceled`. A game calls it on death, a cutscene, or from the client's focus hook.
    pub fn release_assists(&mut self, player: PlayerSlot) {
        self.players.entry(player).or_default().release_assists = true;
    }

    /// Sets a player's control remap (INPUT-21) from the next sample on, over the one their
    /// `input.access.stick_swap` and `input.access.one_handed` rows ask for; `None` goes back
    /// to the rows, and an empty remap leaves every control alone whatever they say. A button
    /// already down keeps what it reads as until it is let go. Fails, and changes nothing, for
    /// a remap [`ControlRemap::validate`] refuses.
    pub fn set_control_remap(
        &mut self,
        player: PlayerSlot,
        remap: Option<ControlRemap>,
    ) -> Result<(), InputError> {
        match remap {
            Some(remap) => {
                let routes = Routes::new(&remap)?;
                self.remap_calls += 1;
                self.remaps.insert(
                    player,
                    PlayerRemap {
                        call: self.remap_calls,
                        remap,
                        routes,
                    },
                );
            }
            None => {
                self.remaps.remove(&player);
            }
        }
        Ok(())
    }

    /// The remap in force for a player: their own, else the one their settings ask for.
    pub fn control_remap(&self, player: PlayerSlot) -> Option<ControlRemap> {
        match self.remaps.get(&player) {
            Some(own) => Some(own.remap.clone()),
            None => {
                let access = &self.tuning(player).access;
                ControlRemap::from_rows(access.stick_swap, access.one_handed)
            }
        }
    }

    /// The physical control a player uses to reach a bound one under their remap, which is
    /// what a prompt shows ([`crate::InputGlyphs`] does): the bound control itself without a
    /// remap.
    pub fn reached_by(&self, player: PlayerSlot, bound: &Control) -> ReachedBy {
        match self.remaps.get(&player) {
            Some(own) => own.routes.reached_by(bound),
            None => {
                let routes = self
                    .control_remap(player)
                    .and_then(|remap| Routes::new(&remap).ok());
                match routes {
                    Some(routes) => routes.reached_by(bound),
                    None => ReachedBy::itself(bound.clone()),
                }
            }
        }
    }

    /// Hands the player's controls their remap when it changed since the last sample.
    fn apply_remap(&mut self, player: PlayerSlot, t_ns: u64) {
        let access = &self.tuning(player).access;
        let source = match self.remaps.get(&player) {
            Some(own) => RemapSource::Game(own.call),
            None if access.stick_swap || access.one_handed.is_some() => {
                RemapSource::Rows(access.stick_swap, access.one_handed)
            }
            None => RemapSource::None,
        };
        if self.players.get(&player).map(|p| p.remap) == Some(source) {
            return;
        }
        let routes = match self.remaps.get(&player) {
            Some(own) => Some(own.routes.clone()),
            None => self
                .control_remap(player)
                .and_then(|remap| Routes::new(&remap).ok()),
        };
        let runtime = self.players.entry(player).or_default();
        runtime.remap = source;
        runtime.controls.set_remap(routes, t_ns);
    }

    /// Where bindings read a player's right stick after each event of the latest sample, when
    /// a remap makes that differ from the device's own events: what the flick stick turns by.
    pub(crate) fn look_stick(&self, player: PlayerSlot) -> Option<&[(u64, Vec2)]> {
        self.players
            .get(&player)
            .and_then(|p| p.controls.look_stick())
    }

    /// Lets go, at the end of the next sample, of everything `device` holds for a player it no
    /// longer drives: it was unplugged, or it was their copilot (INPUT-22).
    pub(crate) fn drop_device(&mut self, player: PlayerSlot, device: DeviceId) {
        if let Some(runtime) = self.players.get_mut(&player) {
            runtime.dropped.push(device);
        }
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
        self.apply_remap(player, first_ns);
        if let Some(runtime) = self.players.get_mut(&player) {
            runtime.controls.fit_touch(&self.touch, first_ns);
        }
        for event in events {
            if self.try_capture(player, event) {
                continue;
            }
            if let Some(runtime) = self.players.get_mut(&player) {
                runtime.controls.apply_with_touch(
                    event.device,
                    &event.kind,
                    event.t_ns,
                    &self.touch,
                );
                runtime.controls.log_look_stick(event.t_ns);
            }
        }
        if let Some(runtime) = self.players.get_mut(&player) {
            for device in std::mem::take(&mut runtime.dropped) {
                runtime.controls.drop_device(device, now_ns);
            }
            runtime.controls.end_sample(now_ns);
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

    /// Evaluates every action for a player at `now_ns`, in three passes: the live bindings
    /// and their readings, then the hold assist latches, then the triggers.
    pub(crate) fn evaluate(&mut self, player: PlayerSlot, now_ns: u64) {
        let contexts = self.resolved_contexts(player);
        let tuning = self.tuning(player).clone();
        let kinds: BTreeMap<ActionId, ActionValueKind> =
            self.actions.iter().map(|(id, a)| (*id, a.kind)).collect();
        let Self {
            actions,
            players,
            hold_assists,
            ..
        } = self;
        let choices = hold_assists.get(&player);
        let runtime = players.entry(player).or_default();
        runtime.now_ns = now_ns;
        runtime.sample = runtime.sample.wrapping_add(1);
        let sample = runtime.sample;
        let mut live = std::mem::take(&mut runtime.live);
        live.clear();
        let mut keys = std::mem::take(&mut runtime.keys);

        // Pass 1: which bindings are live, and what they read. Blocking and claims depend
        // only on contexts and controls, never on trigger outcomes.
        let mut blocked_all = false;
        let mut blocked: BTreeSet<ControlKey> = BTreeSet::new();
        let mut claimed: BTreeMap<ActionId, Claim> = BTreeMap::new();
        for (ci, context) in contexts.iter().enumerate() {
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
                // A remapped stick keeps its own dead zone (INPUT-21).
                let tuned = reading.tuned_as(&binding.control);
                let control = tuned.as_ref().unwrap_or(&binding.control);
                for modifier in &binding.modifiers {
                    value = modifier.apply(value, control, &tuning, two_d);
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
                claimed.entry(binding.action).or_insert(Claim {
                    context: context.id,
                    phase: ActionPhase::Idle,
                    value: ActionValue::zero(kind),
                    held_secs: 0.0,
                    pressed_ns: None,
                    released_ns: None,
                });
                live.push(LiveBinding {
                    context: ci,
                    binding: i,
                    action: binding.action,
                    kind,
                    value,
                    edges: Edges {
                        actuated,
                        pressed_ns: reading.pressed_ns,
                        released_ns: reading.released_ns,
                    },
                    // A binding seen for the first time (its context was just pushed or
                    // unblocked) treats a control held from before as held, not as a new
                    // press.
                    fresh: runtime.controls.touched_any(&keys),
                });
            }
            blocked.extend(consumed_here);
            if context.consume == ConsumePolicy::All {
                blocked_all = true;
            }
        }

        // Pass 2: each assisted action's latch takes the physical edges of its live `Down`
        // and `Hold` bindings, in timestamp order (INPUT-11).
        let release_all = std::mem::take(&mut runtime.release_assists);
        let window_ns = crate::trigger::secs_to_ns(tuning.access.repeat_press_secs);
        for (id, info) in actions.iter() {
            let assist = assist_in_force(info, choices, tuning.access.hold_assist);
            if assist == HoldAssist::Off && !runtime.latches.contains_key(id) {
                continue;
            }
            // The physical edges of the action's feeding bindings.
            runtime.latch_events.clear();
            runtime.latch_down.clear();
            for b in live.iter().filter(|b| b.action == *id) {
                let context = &contexts[b.context];
                if !context.bindings[b.binding].trigger.feeds_latch() {
                    continue;
                }
                let key = (context.id, b.binding);
                let e = b.edges;
                let was = match runtime.feed_actuated.get(&key) {
                    Some((was, _)) => *was,
                    None => e.actuated && !b.fresh && e.pressed_ns.is_none(),
                };
                runtime.feed_actuated.insert(key, (e.actuated, sample));
                let press = e.pressed_ns.or((!was && e.actuated).then_some(now_ns));
                let release = e
                    .released_ns
                    .or((was && !e.actuated && press.is_none()).then_some(now_ns));
                let index = runtime.latch_down.len();
                runtime.latch_down.push(was);
                for (t_ns, pressed) in [(press, true), (release, false)] {
                    if let Some(t_ns) = t_ns {
                        runtime.latch_events.push(LatchEvent {
                            t_ns,
                            pressed,
                            binding: index,
                            context: context.id,
                        });
                    }
                }
            }
            runtime
                .latch_events
                .sort_unstable_by_key(|e| (e.t_ns, !e.pressed, e.binding));
            let latch = runtime.latches.entry(*id).or_default();
            let changed = latch.assist != assist;
            // The context that latched it no longer provides a live binding of the action:
            // it was popped, or something above consumes it.
            let source_lost = latch.source.is_some_and(|source| {
                !live
                    .iter()
                    .any(|b| b.action == *id && contexts[b.context].id == source)
            });
            let was_active = runtime
                .states
                .get(id)
                .is_some_and(|r| r.source.is_some() && r.state.phase.is_active());
            let clear =
                (latch.on && (release_all || source_lost)) || (changed && (latch.on || was_active));
            latch.assist = assist;
            if clear {
                latch.clear(now_ns);
            } else {
                latch.step(
                    &runtime.latch_events,
                    &mut runtime.latch_down,
                    window_ns,
                    now_ns,
                );
            }
        }
        runtime.feed_actuated.retain(|_, (_, seen)| *seen == sample);

        // Pass 3: the triggers, as before; an assisted action's `Down` and `Hold` bindings see
        // the latch's edges instead of the physical ones.
        let leniency = tuning.access.leniency();
        let mut live_triggers = BTreeSet::new();
        for b in &live {
            let context = &contexts[b.context];
            let binding = &context.bindings[b.binding];
            let latch = runtime.latches.get(&b.action).copied();
            let fed = binding.trigger.feeds_latch() && latch.is_some();
            if fed && latch.is_some_and(|l| l.cleared) {
                // A cleared latch's bindings sit this sample out and start clean.
                continue;
            }
            let edges = match latch {
                Some(l) if fed && l.assist != HoldAssist::Off => l.edges,
                _ => b.edges,
            };
            let trigger = if leniency > 1.0 {
                let cap = match binding.trigger {
                    Trigger::Tap { .. } => {
                        hold_cap(context, b.binding, &mut keys, &mut runtime.hold_keys)
                    }
                    _ => None,
                };
                binding.trigger.lenient(leniency, cap)
            } else {
                binding.trigger
            };
            let key = (context.id, b.binding);
            live_triggers.insert(key);
            let state = runtime.triggers.entry(key).or_insert_with(|| TriggerState {
                was_actuated: edges.actuated && !b.fresh && edges.pressed_ns.is_none(),
                since_ns: now_ns,
                ..TriggerState::default()
            });
            let outcome = trigger.step(state, edges, now_ns);
            let Some(claim) = claimed.get_mut(&b.action) else {
                continue;
            };
            if rank(outcome.phase) > rank(claim.phase) {
                claim.phase = outcome.phase;
            }
            claim.held_secs = claim.held_secs.max(outcome.held_secs);
            if edges.pressed_ns.is_some() || (outcome.phase == ActionPhase::Started) {
                claim.pressed_ns = edges.pressed_ns.or(Some(now_ns));
            }
            if edges.released_ns.is_some() {
                claim.released_ns = edges.released_ns;
            }
            if outcome.fire {
                let value = b.value;
                claim.value = match b.kind {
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
        runtime.live = live;
        runtime.keys = keys;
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
            // A hold assist cleared this sample: a virtual release now.
            let cleared = runtime.latches.get(&id).is_some_and(|l| l.cleared);
            if was_active && (moved || cleared) && !state.phase.is_active() {
                state = ActionState {
                    phase: ActionPhase::Canceled,
                    pressed_ns: state.pressed_ns,
                    released_ns: if cleared {
                        Some(now_ns)
                    } else {
                        state.released_ns
                    },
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
        // Latches of actions whose assist went off are done once they cleared.
        runtime
            .latches
            .retain(|_, latch| latch.assist != HoldAssist::Off);
    }
}

/// Whether an action can take a hold assist: a holdable button.
fn takes_assist(action: &InputAction) -> bool {
    action.holdable && action.kind == ActionValueKind::Button
}

/// The hold assist in force for an action: the player's choice, else their default.
fn assist_in_force(
    action: &InputAction,
    choices: Option<&BTreeMap<ActionId, HoldAssist>>,
    default: HoldAssist,
) -> HoldAssist {
    if !takes_assist(action) {
        return HoldAssist::Off;
    }
    choices
        .and_then(|c| c.get(&action.id))
        .copied()
        .unwrap_or(default)
}

/// The shortest `Hold.secs` among the context's bindings on a control the binding at `index`
/// also reads: a lenient tap on it stops under that hold.
fn hold_cap(
    context: &ResolvedContext,
    index: usize,
    keys: &mut Vec<ControlKey>,
    other: &mut Vec<ControlKey>,
) -> Option<f32> {
    keys.clear();
    context.bindings[index].control.keys(keys);
    let mut cap: Option<f32> = None;
    for binding in &context.bindings {
        let Trigger::Hold { secs } = binding.trigger else {
            continue;
        };
        other.clear();
        binding.control.keys(other);
        if other.iter().any(|k| keys.contains(k)) {
            cap = Some(cap.map_or(secs, |c| c.min(secs)));
        }
    }
    cap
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
