//! Phase 1 slice of `mer_input`: actions, contexts, rebinding, and event replay.
//!
//! Axes, gamepad, bit-packed `InputFrame`, aim assist, and haptics are still to do.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use mer_kernel::{App, EnginePlugin, FramePhase};
use mer_math::Vec2;
use mer_platform::{GamepadButton, InputEvent, KeyCode};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ActionId(pub u32);

impl ActionId {
    pub fn from_name(name: &str) -> Self {
        let mut hash = 2166136261u32;
        for byte in name.bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(16777619);
        }
        Self(hash)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionValueKind {
    Button,
    Axis1D,
    Axis2D,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputAction {
    pub id: ActionId,
    pub name: &'static str,
    pub kind: ActionValueKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionValue {
    Button(bool),
    Axis1D(f32),
    Axis2D(Vec2),
}

impl ActionValue {
    pub fn button(kind: ActionValueKind) -> Self {
        match kind {
            ActionValueKind::Button => Self::Button(false),
            ActionValueKind::Axis1D => Self::Axis1D(0.0),
            ActionValueKind::Axis2D => Self::Axis2D(Vec2::ZERO),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionPhase {
    Idle,
    Started,
    Ongoing,
    Triggered,
    Completed,
    Canceled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionState {
    pub value: ActionValue,
    pub phase: ActionPhase,
    pub held_secs: f32,
}

impl ActionState {
    fn idle(kind: ActionValueKind) -> Self {
        Self {
            value: ActionValue::button(kind),
            phase: ActionPhase::Idle,
            held_secs: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Key(KeyCode),
    Gamepad(GamepadButton),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Down,
    Pressed,
    Released,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub action: ActionId,
    pub control: Control,
    pub trigger: Trigger,
}

#[derive(Clone, Debug)]
pub struct InputContext {
    pub name: &'static str,
    pub priority: i16,
    pub bindings: Vec<Binding>,
}

#[derive(Clone, Debug, Default)]
pub struct ContextStack {
    contexts: Vec<InputContext>,
}

impl ContextStack {
    pub fn push(&mut self, context: InputContext) {
        self.contexts.push(context);
    }

    pub fn pop(&mut self) -> Option<InputContext> {
        self.contexts.pop()
    }

    pub fn top(&self) -> Option<&InputContext> {
        self.contexts.last()
    }

    fn by_priority(&self) -> Vec<&InputContext> {
        let mut contexts: Vec<_> = self.contexts.iter().collect();
        contexts.sort_by(|a, b| b.priority.cmp(&a.priority));
        contexts
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlayerSlot(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RebindTicket(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindStatus {
    Waiting,
    Captured(Control),
    Canceled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BindingProfile {
    pub bindings: Vec<Binding>,
}

#[derive(Clone, Copy)]
struct KeyTrack {
    down: bool,
    pressed: bool,
    released: bool,
}

fn press<K: Eq + std::hash::Hash>(map: &mut HashMap<K, KeyTrack>, key: K, down: bool) {
    let track = map.entry(key).or_insert(KeyTrack {
        down: false,
        pressed: false,
        released: false,
    });
    if down {
        if !track.down {
            track.pressed = true;
        }
        track.down = true;
    } else {
        if track.down {
            track.released = true;
        }
        track.down = false;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AxisCurve {
    pub deadzone: f32,
    pub exponent: f32,
}

impl AxisCurve {
    pub fn apply(self, raw: f32) -> f32 {
        let sign = if raw < 0.0 { -1.0 } else { 1.0 };
        let mag = raw.abs();
        if mag <= self.deadzone || self.deadzone >= 1.0 {
            return 0.0;
        }
        let scaled = ((mag - self.deadzone) / (1.0 - self.deadzone)).clamp(0.0, 1.0);
        sign * scaled.powf(self.exponent.max(0.01))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HapticPulse {
    pub low_freq: f32,
    pub high_freq: f32,
    pub seconds: f32,
}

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

struct PendingRebind {
    ticket: RebindTicket,
    player: PlayerSlot,
    action: ActionId,
}

/// Per-player action state for the contexts currently on the stack.
pub struct ActionMap {
    actions: HashMap<ActionId, ActionValueKind>,
    stack: ContextStack,
    overrides: HashMap<(PlayerSlot, ActionId), Control>,
    keys: HashMap<(PlayerSlot, KeyCode), KeyTrack>,
    pads: HashMap<(PlayerSlot, GamepadButton), KeyTrack>,
    states: HashMap<(PlayerSlot, ActionId), ActionState>,
    rebind: Option<PendingRebind>,
    captured: HashMap<RebindTicket, Control>,
    next_ticket: u64,
}

impl ActionMap {
    pub fn new(actions: &[InputAction]) -> Self {
        let actions = actions
            .iter()
            .map(|action| (action.id, action.kind))
            .collect();
        Self {
            actions,
            stack: ContextStack::default(),
            overrides: HashMap::new(),
            keys: HashMap::new(),
            pads: HashMap::new(),
            states: HashMap::new(),
            rebind: None,
            captured: HashMap::new(),
            next_ticket: 1,
        }
    }

    pub fn push_context(&mut self, context: InputContext) {
        self.stack.push(context);
    }

    pub fn pop_context(&mut self) -> Option<InputContext> {
        self.stack.pop()
    }

    pub fn state(&self, player: PlayerSlot, action: ActionId) -> ActionState {
        self.states
            .get(&(player, action))
            .copied()
            .unwrap_or_else(|| {
                ActionState::idle(
                    self.actions
                        .get(&action)
                        .copied()
                        .unwrap_or(ActionValueKind::Button),
                )
            })
    }

    pub fn pressed(&self, player: PlayerSlot, action: ActionId) -> bool {
        let state = self.state(player, action);
        matches!(
            state.phase,
            ActionPhase::Started | ActionPhase::Ongoing | ActionPhase::Triggered
        ) && matches!(state.value, ActionValue::Button(true))
    }

    pub fn listen(&mut self, player: PlayerSlot, action: ActionId) -> RebindTicket {
        let ticket = RebindTicket(self.next_ticket);
        self.next_ticket += 1;
        self.rebind = Some(PendingRebind {
            ticket,
            player,
            action,
        });
        ticket
    }

    pub fn poll(&self, ticket: RebindTicket) -> RebindStatus {
        if self
            .rebind
            .as_ref()
            .is_some_and(|pending| pending.ticket == ticket)
        {
            return RebindStatus::Waiting;
        }
        match self.captured.get(&ticket) {
            Some(control) => RebindStatus::Captured(control.clone()),
            None => RebindStatus::Canceled,
        }
    }

    pub fn profile(&self, player: PlayerSlot) -> BindingProfile {
        let mut bindings = Vec::new();
        if let Some(context) = self.stack.top() {
            for binding in &context.bindings {
                let control = self
                    .overrides
                    .get(&(player, binding.action))
                    .cloned()
                    .unwrap_or_else(|| binding.control.clone());
                bindings.push(Binding {
                    action: binding.action,
                    control,
                    trigger: binding.trigger,
                });
            }
        }
        BindingProfile { bindings }
    }

    /// Apply one slice of device events. `dt` is seconds since the previous sample.
    pub fn sample(&mut self, player: PlayerSlot, events: &[InputEvent], dt: f32) {
        for track in self.keys.values_mut() {
            track.pressed = false;
            track.released = false;
        }
        for track in self.pads.values_mut() {
            track.pressed = false;
            track.released = false;
        }
        for event in events {
            match event {
                InputEvent::KeyDown { key, .. } => {
                    if self.capture_rebind(player, Control::Key(*key)) {
                        continue;
                    }
                    press(&mut self.keys, (player, *key), true);
                }
                InputEvent::KeyUp { key } => press(&mut self.keys, (player, *key), false),
                InputEvent::GamepadDown { button } => {
                    if self.capture_rebind(player, Control::Gamepad(*button)) {
                        continue;
                    }
                    press(&mut self.pads, (player, *button), true);
                }
                InputEvent::GamepadUp { button } => press(&mut self.pads, (player, *button), false),
                InputEvent::Pointer { .. }
                | InputEvent::MouseDown { .. }
                | InputEvent::MouseUp { .. }
                | InputEvent::GamepadAxis { .. } => {}
            }
        }
        self.eval(player, dt);
    }

    fn capture_rebind(&mut self, player: PlayerSlot, control: Control) -> bool {
        let Some(pending) = &self.rebind else {
            return false;
        };
        if pending.player != player {
            return false;
        }
        let ticket = pending.ticket;
        let action = pending.action;
        self.overrides.insert((player, action), control.clone());
        self.captured.insert(ticket, control);
        self.rebind = None;
        true
    }

    fn eval(&mut self, player: PlayerSlot, dt: f32) {
        let bindings: Vec<Binding> = self
            .stack
            .by_priority()
            .into_iter()
            .flat_map(|context| context.bindings.clone())
            .collect();
        let mut claimed = Vec::new();
        for binding in bindings {
            if claimed.contains(&binding.action) {
                continue;
            }
            let control = self
                .overrides
                .get(&(player, binding.action))
                .cloned()
                .unwrap_or(binding.control);
            let track = match control {
                Control::Key(key) => self.keys.get(&(player, key)).copied().unwrap_or(KeyTrack {
                    down: false,
                    pressed: false,
                    released: false,
                }),
                Control::Gamepad(button) => {
                    self.pads
                        .get(&(player, button))
                        .copied()
                        .unwrap_or(KeyTrack {
                            down: false,
                            pressed: false,
                            released: false,
                        })
                }
            };
            let previous = self.state(player, binding.action);
            let state = match binding.trigger {
                Trigger::Pressed if track.pressed => ActionState {
                    value: ActionValue::Button(true),
                    phase: ActionPhase::Triggered,
                    held_secs: 0.0,
                },
                Trigger::Released if track.released => ActionState {
                    value: ActionValue::Button(false),
                    phase: ActionPhase::Triggered,
                    held_secs: 0.0,
                },
                Trigger::Down if track.down => ActionState {
                    value: ActionValue::Button(true),
                    phase: if track.pressed {
                        ActionPhase::Started
                    } else {
                        ActionPhase::Ongoing
                    },
                    held_secs: previous.held_secs + dt,
                },
                Trigger::Down if track.released => ActionState {
                    value: ActionValue::Button(false),
                    phase: ActionPhase::Completed,
                    held_secs: 0.0,
                },
                _ => ActionState::idle(
                    self.actions
                        .get(&binding.action)
                        .copied()
                        .unwrap_or(ActionValueKind::Button),
                ),
            };
            self.states.insert((player, binding.action), state);
            claimed.push(binding.action);
        }
    }
}

/// Records the raw events a sample consumed, so a later map can replay them.
#[derive(Clone, Debug, Default)]
pub struct InputRecorder {
    samples: Vec<Vec<InputEvent>>,
}

impl InputRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, events: &[InputEvent]) {
        self.samples.push(events.to_vec());
    }

    pub fn samples(&self) -> &[Vec<InputEvent>] {
        &self.samples
    }

    pub fn replay(&self, map: &mut ActionMap, player: PlayerSlot, dt: f32) {
        for sample in &self.samples {
            map.sample(player, sample, dt);
        }
    }
}

/// Registers the input sample phase. The [`ActionMap`] stays with the game.
pub struct InputPlugin;

impl EnginePlugin for InputPlugin {
    fn name(&self) -> &'static str {
        "input"
    }

    fn build(&self, app: &mut App) {
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::InputSample, 0, "input");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_kernel::{AppDesc, KernelError};
    use mer_platform::Modifiers;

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

    fn actions() -> [InputAction; 1] {
        [InputAction {
            id: ActionId::from_name("toss"),
            name: "toss",
            kind: ActionValueKind::Button,
        }]
    }

    fn map_with_space() -> ActionMap {
        let mut map = ActionMap::new(&actions());
        map.push_context(InputContext {
            name: "ring",
            priority: 0,
            bindings: vec![Binding {
                action: ActionId::from_name("toss"),
                control: Control::Key(KeyCode::Space),
                trigger: Trigger::Pressed,
            }],
        });
        map
    }

    #[test]
    fn pressed_fires_once_per_key_down() {
        let mut map = map_with_space();
        let player = PlayerSlot(0);
        let action = ActionId::from_name("toss");
        map.sample(player, &[press(KeyCode::Space)], 1.0 / 120.0);
        assert!(map.pressed(player, action));
        assert_eq!(map.state(player, action).phase, ActionPhase::Triggered);
        map.sample(player, &[], 1.0 / 120.0);
        assert!(!map.pressed(player, action));
    }

    #[test]
    fn rebind_replaces_the_key_and_replay_matches() {
        let mut map = map_with_space();
        let player = PlayerSlot(0);
        let action = ActionId::from_name("toss");
        let ticket = map.listen(player, action);
        assert_eq!(map.poll(ticket), RebindStatus::Waiting);
        map.sample(player, &[press(KeyCode::Enter)], 0.0);
        assert_eq!(
            map.poll(ticket),
            RebindStatus::Captured(Control::Key(KeyCode::Enter))
        );
        map.sample(player, &[press(KeyCode::Space)], 0.0);
        assert!(!map.pressed(player, action));
        map.sample(player, &[press(KeyCode::Enter)], 0.0);
        assert!(map.pressed(player, action));

        let mut recorder = InputRecorder::new();
        recorder.record(&[press(KeyCode::Enter)]);
        let mut replay = map_with_space();
        replay
            .overrides
            .insert((player, action), Control::Key(KeyCode::Enter));
        recorder.replay(&mut replay, player, 0.0);
        assert!(replay.pressed(player, action));
    }

    #[test]
    fn higher_priority_context_wins() {
        let mut map = ActionMap::new(&actions());
        let action = ActionId::from_name("toss");
        map.push_context(InputContext {
            name: "play",
            priority: 0,
            bindings: vec![Binding {
                action,
                control: Control::Key(KeyCode::Space),
                trigger: Trigger::Pressed,
            }],
        });
        map.push_context(InputContext {
            name: "pause",
            priority: 10,
            bindings: vec![Binding {
                action,
                control: Control::Key(KeyCode::Escape),
                trigger: Trigger::Pressed,
            }],
        });
        let player = PlayerSlot(0);
        map.sample(player, &[press(KeyCode::Space)], 0.0);
        assert!(!map.pressed(player, action));
        map.sample(player, &[press(KeyCode::Escape)], 0.0);
        assert!(map.pressed(player, action));
    }

    #[test]
    fn plugin_registers_the_sample_phase() -> Result<(), KernelError> {
        let mut app = mer_kernel::App::new(AppDesc::default())?;
        app.add_plugin(&InputPlugin)?;
        assert_eq!(app.plugins(), &["input"]);
        Ok(())
    }

    #[test]
    fn gamepad_binding_and_axis_curve() {
        let mut map = ActionMap::new(&actions());
        let action = ActionId::from_name("toss");
        map.push_context(InputContext {
            name: "pad",
            priority: 0,
            bindings: vec![Binding {
                action,
                control: Control::Gamepad(GamepadButton::South),
                trigger: Trigger::Pressed,
            }],
        });
        let player = PlayerSlot(0);
        map.sample(
            player,
            &[InputEvent::GamepadDown {
                button: GamepadButton::South,
            }],
            0.0,
        );
        assert!(map.pressed(player, action));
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
