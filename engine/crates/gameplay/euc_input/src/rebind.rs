//! Rebinding: listen for the next control, conflicts and swaps, required actions, presets,
//! and the per-player `BindingProfile` document. Keyboard and gamepad overrides are stored
//! apart, so a keyboard write never touches the pad bindings.

use std::collections::BTreeMap;

use euc_math::Vec2;
use euc_platform::{DeviceId, KeyCode, PadButton, RawInputEvent, RawInputKind};
use serde::{Deserialize, Serialize};

use crate::access::{AccessibilityProfile, ActionAssist};
use crate::action::{ActionId, ActionValueKind};
use crate::context::{Binding, InputContext};
use crate::control::{axis_side, Control, ControlKey, DeviceFamily, CAPTURE_AXIS};
use crate::map::{ActionMap, PlayerSlot};
use crate::InputError;

/// `(action, family, slot)` to a control, or `None` for a slot the player cleared.
pub(crate) type Overrides = BTreeMap<(ActionId, DeviceFamily, u8), Option<Control>>;

/// Mouse motion in one event this large captures `MouseDelta` for a 2D action.
const MOUSE_CAPTURE_COUNTS: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RebindTicket(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindStatus {
    /// Listening for a control.
    Waiting,
    /// The cancel control was pressed once. A second press binds it; otherwise listening
    /// stops when the cancel window ends.
    CancelPending,
    Captured(Control),
    /// The control is already bound to other actions in the same contexts. Resolve with
    /// [`ActionMap::resolve_conflict`].
    Conflict {
        control: Control,
        with: Vec<ActionId>,
    },
    Canceled,
}

/// How to settle a rebind conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    /// The other actions take this action's old control.
    Swap,
    /// Keep the old bindings.
    Cancel,
}

/// Listen-mode rules.
#[derive(Clone, Debug, PartialEq)]
pub struct RebindOptions {
    /// Controls that abort listening. Their press does not become the binding; a second
    /// press inside the window binds them.
    pub cancel: Vec<Control>,
    pub cancel_window_secs: f32,
}

impl Default for RebindOptions {
    fn default() -> Self {
        Self {
            cancel: vec![
                Control::Key(KeyCode::Escape),
                Control::Gamepad(PadButton::East),
            ],
            cancel_window_secs: 0.5,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PendingRebind {
    ticket: RebindTicket,
    player: PlayerSlot,
    action: ActionId,
    family: Option<DeviceFamily>,
    slot: u8,
    cancel: Option<(Control, u64)>,
    conflict: Option<(Control, DeviceFamily, u8)>,
}

/// One saved binding change: the action by name, the slot within its device family, and the
/// control, or `None` for a cleared slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingOverride {
    pub action: String,
    #[serde(default)]
    pub slot: u8,
    pub control: Option<Control>,
}

/// A player's bindings document: the preset plus the player's own changes, keyboard and
/// gamepad apart, and the player's hold assist for each holdable action (version 2). RON or
/// JSON; a version 1 document reads with no assists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingProfile {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    #[serde(default = "default_preset")]
    pub preset: String,
    #[serde(default)]
    pub keyboard: Vec<BindingOverride>,
    #[serde(default)]
    pub gamepad: Vec<BindingOverride>,
    /// The player's hold assist per action (INPUT-11), sorted by action name.
    #[serde(default)]
    pub accessibility: AccessibilityProfile,
}

/// The binding profile format version. 2 added `accessibility` (INPUT-11).
pub const BINDING_PROFILE_VERSION: u32 = 2;

fn schema_version() -> u32 {
    BINDING_PROFILE_VERSION
}

fn default_preset() -> String {
    "default".into()
}

impl Default for BindingProfile {
    fn default() -> Self {
        Self {
            schema_version: BINDING_PROFILE_VERSION,
            preset: default_preset(),
            keyboard: Vec::new(),
            gamepad: Vec::new(),
            accessibility: AccessibilityProfile::default(),
        }
    }
}

impl BindingProfile {
    pub fn to_ron(&self) -> Result<String, InputError> {
        euc_reflect::to_ron(self).map_err(|err| InputError::Document(err.to_string()))
    }

    pub fn from_ron(text: &str) -> Result<Self, InputError> {
        euc_reflect::from_ron(text).map_err(|err| InputError::Document(err.to_string()))
    }

    pub fn to_json(&self) -> Result<String, InputError> {
        euc_reflect::to_json(self).map_err(|err| InputError::Document(err.to_string()))
    }

    pub fn from_json(text: &str) -> Result<Self, InputError> {
        euc_reflect::from_json(text).map_err(|err| InputError::Document(err.to_string()))
    }

    /// The overrides of one family.
    pub fn family(&self, family: DeviceFamily) -> &[BindingOverride] {
        match family {
            DeviceFamily::KeyboardMouse => &self.keyboard,
            DeviceFamily::Gamepad => &self.gamepad,
        }
    }

    /// True with no binding changes and no hold assists.
    pub fn is_empty(&self) -> bool {
        self.keyboard.is_empty() && self.gamepad.is_empty() && self.accessibility.is_empty()
    }
}

impl ActionMap {
    /// Listens for the next control of any family for slot 0. The phase 1 entry point.
    pub fn listen(&mut self, player: PlayerSlot, action: ActionId) -> RebindTicket {
        self.start_listen(player, action, None, 0)
    }

    /// Listens for the next control of `family` for `slot` (two keyboard slots per action
    /// is the usual menu).
    pub fn listen_slot(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        slot: u8,
    ) -> Result<RebindTicket, InputError> {
        if !self.actions.contains_key(&action) {
            return Err(InputError::UnknownAction(action));
        }
        Ok(self.start_listen(player, action, Some(family), slot))
    }

    fn start_listen(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        family: Option<DeviceFamily>,
        slot: u8,
    ) -> RebindTicket {
        if let Some(old) = self.rebind.take() {
            self.rebind_results
                .insert(old.ticket, RebindStatus::Canceled);
        }
        let ticket = RebindTicket(self.next_ticket);
        self.next_ticket += 1;
        self.rebind = Some(PendingRebind {
            ticket,
            player,
            action,
            family,
            slot,
            cancel: None,
            conflict: None,
        });
        ticket
    }

    pub fn poll(&self, ticket: RebindTicket) -> RebindStatus {
        if let Some(pending) = self.rebind.as_ref().filter(|p| p.ticket == ticket) {
            if pending.conflict.is_some()
                && let Some(status) = self.rebind_results.get(&ticket)
            {
                return status.clone();
            }
            if pending.cancel.is_some() {
                return RebindStatus::CancelPending;
            }
            return RebindStatus::Waiting;
        }
        self.rebind_results
            .get(&ticket)
            .cloned()
            .unwrap_or(RebindStatus::Canceled)
    }

    /// Stops listening.
    pub fn cancel_rebind(&mut self, ticket: RebindTicket) {
        if self.rebind.as_ref().is_some_and(|p| p.ticket == ticket) {
            self.rebind = None;
            self.rebind_results.insert(ticket, RebindStatus::Canceled);
        }
    }

    /// Sets the listen-mode rules.
    pub fn set_rebind_options(&mut self, options: RebindOptions) {
        self.rebind_options = options;
    }

    /// Settles a conflict. A swap gives the other actions this action's old control in the
    /// slot where they held the new one.
    pub fn resolve_conflict(
        &mut self,
        ticket: RebindTicket,
        choice: ConflictChoice,
    ) -> Result<(), InputError> {
        let pending = self
            .rebind
            .clone()
            .filter(|p| p.ticket == ticket)
            .ok_or(InputError::NoRebind)?;
        let (control, family, slot) = pending.conflict.clone().ok_or(InputError::NoRebind)?;
        if choice == ConflictChoice::Cancel {
            self.rebind = None;
            self.rebind_results.insert(ticket, RebindStatus::Canceled);
            return Ok(());
        }
        let player = pending.player;
        let old = self.slot_control(player, pending.action, family, slot);
        let others = self.conflicts(player, pending.action, &control, family, slot);
        for other in &others {
            if old.is_none() && self.actions.get(other).is_some_and(|a| a.required) {
                let name = self.actions.get(other).map(|a| a.name).unwrap_or("?");
                return Err(InputError::RequiredUnbound(name.to_string()));
            }
        }
        for other in others {
            if let Some(other_slot) = self.find_slot(player, other, family, &control) {
                self.set_override(player, other, family, other_slot, old.clone());
            }
        }
        self.set_override(player, pending.action, family, slot, Some(control.clone()));
        self.rebind = None;
        self.rebind_results
            .insert(ticket, RebindStatus::Captured(control));
        Ok(())
    }

    /// Binds a control directly, without listening.
    pub fn set_binding(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        slot: u8,
        control: Control,
    ) -> Result<(), InputError> {
        if !self.actions.contains_key(&action) {
            return Err(InputError::UnknownAction(action));
        }
        let family = control.family();
        self.set_override(player, action, family, slot, Some(control));
        Ok(())
    }

    /// Clears a slot. Refused when it would leave a required action with no binding in that
    /// family.
    pub fn unbind(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        slot: u8,
    ) -> Result<(), InputError> {
        let info = *self
            .actions
            .get(&action)
            .ok_or(InputError::UnknownAction(action))?;
        let key = (action, family, slot);
        let previous = self
            .overrides
            .get(&player)
            .and_then(|o| o.get(&key))
            .cloned();
        self.set_override(player, action, family, slot, None);
        let left = self
            .bindings_for(player, action)
            .iter()
            .filter(|c| c.family() == family)
            .count();
        if info.required && left == 0 {
            let overrides = self.overrides.entry(player).or_default();
            match previous {
                Some(prev) => overrides.insert(key, prev),
                None => overrides.remove(&key),
            };
            return Err(InputError::RequiredUnbound(info.name.to_string()));
        }
        Ok(())
    }

    /// Drops the player's own changes for one family, or for both.
    pub fn reset_bindings(&mut self, player: PlayerSlot, family: Option<DeviceFamily>) {
        if let Some(overrides) = self.overrides.get_mut(&player) {
            overrides.retain(|(_, f, _), _| family.is_some_and(|keep| keep != *f));
        }
    }

    /// The control in one of an action's slots for a device family: the player's own change
    /// when there is one, else the preset's, else the slot-th binding of that family in the
    /// highest context that binds the action. `None` for an empty or cleared slot. A controls
    /// page shows a slot with this.
    pub fn binding_in_slot(
        &self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        slot: u8,
    ) -> Option<Control> {
        self.slot_control(player, action, family, slot)
    }

    /// The controls bound to an action for a player, in the highest context that binds it.
    /// UI glyphs read this, then [`ActionMap::reached_by`] for the control to show.
    pub fn bindings_for(&self, player: PlayerSlot, action: ActionId) -> Vec<Control> {
        self.resolved_contexts(player)
            .into_iter()
            .find(|c| c.bindings.iter().any(|b| b.action == action))
            .map(|c| {
                c.bindings
                    .into_iter()
                    .filter(|b| b.action == action)
                    .map(|b| b.control)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every binding the player has, context by context, with overrides applied.
    pub fn effective(&self, player: PlayerSlot) -> Vec<(String, Vec<Binding>)> {
        self.resolved_contexts(player)
            .into_iter()
            .map(|c| (c.name().to_string(), c.bindings))
            .collect()
    }

    /// Registers a named preset: a set of overrides under the player's own.
    pub fn add_preset(&mut self, name: &str, preset: &BindingProfile) -> Vec<String> {
        let mut overrides = Overrides::new();
        let skipped = self.collect_overrides(preset, &mut overrides, None);
        self.presets.insert(name.to_string(), overrides);
        skipped
    }

    /// Picks a player's preset. `"default"` means no preset. Unknown names are refused.
    pub fn set_preset(&mut self, player: PlayerSlot, name: &str) -> bool {
        if name != "default" && !self.presets.contains_key(name) {
            return false;
        }
        self.player_preset.insert(player, name.to_string());
        true
    }

    /// The player's bindings document.
    pub fn profile(&self, player: PlayerSlot) -> BindingProfile {
        let mut profile = BindingProfile {
            preset: self
                .player_preset
                .get(&player)
                .cloned()
                .unwrap_or_else(default_preset),
            ..BindingProfile::default()
        };
        if let Some(overrides) = self.overrides.get(&player) {
            for ((action, family, slot), control) in overrides {
                let Some(info) = self.actions.get(action) else {
                    continue;
                };
                let entry = BindingOverride {
                    action: info.name.to_string(),
                    slot: *slot,
                    control: control.clone(),
                };
                match family {
                    DeviceFamily::KeyboardMouse => profile.keyboard.push(entry),
                    DeviceFamily::Gamepad => profile.gamepad.push(entry),
                }
            }
        }
        if let Some(choices) = self.hold_assists.get(&player) {
            for (action, assist) in choices {
                if let Some(info) = self.actions.get(action) {
                    profile.accessibility.actions.push(ActionAssist {
                        action: info.name.to_string(),
                        assist: *assist,
                    });
                }
            }
            profile
                .accessibility
                .actions
                .sort_by(|a, b| a.action.cmp(&b.action));
        }
        profile
    }

    /// Replaces the player's bindings and hold assists with a document. Returns entries that
    /// name unknown actions, put a control in the wrong family, or give an assist to an action
    /// that is not a holdable button; those are skipped.
    pub fn apply_profile(&mut self, player: PlayerSlot, profile: &BindingProfile) -> Vec<String> {
        let mut overrides = Overrides::new();
        let mut skipped = self.collect_overrides(profile, &mut overrides, None);
        if !self.set_preset(player, &profile.preset) {
            self.player_preset.remove(&player);
        }
        self.overrides.insert(player, overrides);
        self.hold_assists.remove(&player);
        for choice in &profile.accessibility.actions {
            let id = ActionId::from_name(&choice.action);
            if !self.set_hold_assist(player, id, Some(choice.assist)) {
                skipped.push(choice.action.clone());
            }
        }
        skipped
    }

    /// Replaces one family's overrides and leaves the other family alone.
    pub fn apply_family(
        &mut self,
        player: PlayerSlot,
        family: DeviceFamily,
        profile: &BindingProfile,
    ) -> Vec<String> {
        let mut fresh = Overrides::new();
        let skipped = self.collect_overrides(profile, &mut fresh, Some(family));
        let overrides = self.overrides.entry(player).or_default();
        overrides.retain(|(_, f, _), _| *f != family);
        overrides.extend(fresh);
        skipped
    }

    fn collect_overrides(
        &self,
        profile: &BindingProfile,
        out: &mut Overrides,
        only: Option<DeviceFamily>,
    ) -> Vec<String> {
        let mut skipped = Vec::new();
        for family in [DeviceFamily::KeyboardMouse, DeviceFamily::Gamepad] {
            if only.is_some_and(|f| f != family) {
                continue;
            }
            for entry in profile.family(family) {
                let id = ActionId::from_name(&entry.action);
                let fits = entry.control.as_ref().is_none_or(|c| c.family() == family);
                if !self.actions.contains_key(&id) || !fits {
                    skipped.push(entry.action.clone());
                    continue;
                }
                out.insert((id, family, entry.slot), entry.control.clone());
            }
        }
        skipped
    }

    pub(crate) fn set_override(
        &mut self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        slot: u8,
        control: Option<Control>,
    ) {
        self.overrides
            .entry(player)
            .or_default()
            .insert((action, family, slot), control);
    }

    fn lookup(
        &self,
        player: PlayerSlot,
        key: (ActionId, DeviceFamily, u8),
    ) -> Option<Option<Control>> {
        if let Some(found) = self.overrides.get(&player).and_then(|o| o.get(&key)) {
            return Some(found.clone());
        }
        self.player_preset
            .get(&player)
            .and_then(|name| self.presets.get(name))
            .and_then(|o| o.get(&key))
            .cloned()
    }

    /// A context's bindings with the player's preset and overrides applied.
    pub(crate) fn effective_bindings(
        &self,
        player: PlayerSlot,
        context: &InputContext,
    ) -> Vec<Binding> {
        let mut out = Vec::with_capacity(context.bindings.len());
        let mut counts: BTreeMap<(ActionId, DeviceFamily), u8> = BTreeMap::new();
        for binding in &context.bindings {
            let family = binding.control.family();
            let slot = counts.entry((binding.action, family)).or_insert(0);
            let key = (binding.action, family, *slot);
            *slot = slot.saturating_add(1);
            match self.lookup(player, key) {
                Some(Some(control)) => out.push(Binding {
                    control,
                    ..binding.clone()
                }),
                Some(None) => {}
                None => out.push(binding.clone()),
            }
        }
        // Slots past the context's own bindings: the player added a second key.
        let mut extra: BTreeMap<(ActionId, DeviceFamily, u8), Control> = BTreeMap::new();
        let preset = self
            .player_preset
            .get(&player)
            .and_then(|name| self.presets.get(name));
        for source in [preset, self.overrides.get(&player)].into_iter().flatten() {
            for (key, control) in source {
                let (action, family, slot) = *key;
                let base = counts.get(&(action, family)).copied().unwrap_or(0);
                if slot < base || !context.bindings.iter().any(|b| b.action == action) {
                    continue;
                }
                match control {
                    Some(control) => extra.insert(*key, control.clone()),
                    None => extra.remove(key),
                };
            }
        }
        for ((action, family, _), control) in extra {
            let template = context
                .bindings
                .iter()
                .find(|b| b.action == action && b.control.family() == family)
                .or_else(|| context.bindings.iter().find(|b| b.action == action));
            if let Some(template) = template {
                out.push(Binding {
                    control,
                    ..template.clone()
                });
            }
        }
        out
    }

    /// The control in one slot: the player's override, the preset's, or the base binding in
    /// the highest context that binds the action.
    fn slot_control(
        &self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        slot: u8,
    ) -> Option<Control> {
        if let Some(found) = self.lookup(player, (action, family, slot)) {
            return found;
        }
        self.resolved_contexts(player)
            .into_iter()
            .find_map(|c| {
                let base: Vec<Control> = c
                    .bindings
                    .iter()
                    .filter(|b| b.action == action && b.control.family() == family)
                    .map(|b| b.control.clone())
                    .collect();
                (!base.is_empty()).then_some(base)
            })
            .and_then(|base| base.get(usize::from(slot)).cloned())
    }

    fn find_slot(
        &self,
        player: PlayerSlot,
        action: ActionId,
        family: DeviceFamily,
        control: &Control,
    ) -> Option<u8> {
        (0..8u8)
            .find(|slot| self.slot_control(player, action, family, *slot).as_ref() == Some(control))
    }

    /// Other actions bound to `control` in any context that also binds `action`.
    fn conflicts(
        &self,
        player: PlayerSlot,
        action: ActionId,
        control: &Control,
        family: DeviceFamily,
        slot: u8,
    ) -> Vec<ActionId> {
        if self.slot_control(player, action, family, slot).as_ref() == Some(control) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for context in self.resolved_contexts(player) {
            if !context.bindings.iter().any(|b| b.action == action) {
                continue;
            }
            for binding in &context.bindings {
                if binding.action != action
                    && &binding.control == control
                    && !out.contains(&binding.action)
                {
                    out.push(binding.action);
                }
            }
        }
        out
    }

    /// Offers an event to a waiting rebind. Returns true if the event was taken.
    pub(crate) fn try_capture(&mut self, player: PlayerSlot, event: &RawInputEvent) -> bool {
        let Some(pending) = self.rebind.clone() else {
            return false;
        };
        if pending.player != player || pending.conflict.is_some() {
            return false;
        }
        let kind = self
            .actions
            .get(&pending.action)
            .map(|a| a.kind)
            .unwrap_or(ActionValueKind::Button);
        let candidate = match event.kind {
            RawInputKind::Key {
                key,
                pressed: true,
                repeat: false,
            } => Some(Control::Key(key)),
            RawInputKind::MouseButton {
                button,
                pressed: true,
            } => Some(Control::MouseButton(button)),
            RawInputKind::PadButton {
                button,
                pressed: true,
            } => Some(Control::Gamepad(button)),
            RawInputKind::PadAxis { axis, value } if value.abs() >= CAPTURE_AXIS => {
                match (axis.is_trigger(), kind) {
                    (true, ActionValueKind::Button | ActionValueKind::Axis1D) => {
                        Some(Control::PadTrigger(axis_side(axis)))
                    }
                    (false, ActionValueKind::Axis2D) => Some(Control::PadStick(axis_side(axis))),
                    (false, ActionValueKind::Axis1D) => Some(Control::PadAxis(axis)),
                    _ => None,
                }
            }
            RawInputKind::MouseWheel { dy, .. } if dy != 0.0 && kind == ActionValueKind::Axis1D => {
                Some(Control::MouseWheel)
            }
            RawInputKind::MouseMove { dx, dy }
                if kind == ActionValueKind::Axis2D
                    && Vec2::new(dx, dy).length() >= MOUSE_CAPTURE_COUNTS =>
            {
                Some(Control::MouseDelta)
            }
            _ => None,
        };
        let Some(physical) = candidate else {
            return false;
        };
        // The binding takes the control the player's remap reads this one as, so the control
        // just used is the one that drives the action (INPUT-21).
        let control = match self.players.get(&player).and_then(|p| p.controls.remap()) {
            Some(remap) => remap.unshifted(&physical),
            None => physical.clone(),
        };
        // A digital control cannot drive a 2D action on its own.
        if kind == ActionValueKind::Axis2D && control.is_digital() {
            return false;
        }
        let is_cancel = self.rebind_options.cancel.contains(&control);
        if pending.family.is_some_and(|f| f != control.family()) && !is_cancel {
            return false;
        }
        self.suppress(player, event.device, &physical);
        if is_cancel {
            let second = pending
                .cancel
                .as_ref()
                .is_some_and(|(first, _)| *first == control);
            if !second {
                if let Some(p) = self.rebind.as_mut() {
                    p.cancel = Some((control, event.t_ns));
                }
                return true;
            }
        }
        let family = control.family();
        let slot = if pending.family == Some(family) {
            pending.slot
        } else {
            0
        };
        let with = self.conflicts(player, pending.action, &control, family, slot);
        if !with.is_empty() {
            if let Some(p) = self.rebind.as_mut() {
                p.conflict = Some((control.clone(), family, slot));
                p.cancel = None;
            }
            self.rebind_results
                .insert(pending.ticket, RebindStatus::Conflict { control, with });
            return true;
        }
        self.set_override(player, pending.action, family, slot, Some(control.clone()));
        self.rebind = None;
        self.rebind_results
            .insert(pending.ticket, RebindStatus::Captured(control));
        true
    }

    fn suppress(&mut self, player: PlayerSlot, device: DeviceId, control: &Control) {
        let mut keys: Vec<ControlKey> = Vec::new();
        control.keys(&mut keys);
        let controls = &mut self.players.entry(player).or_default().controls;
        for key in keys {
            controls.suppress(device, key);
        }
    }

    /// Ends a listen whose cancel window ran out.
    pub(crate) fn expire_rebind(&mut self, now_ns: u64) {
        let window = crate::trigger::secs_to_ns(self.rebind_options.cancel_window_secs);
        if let Some(pending) = &self.rebind
            && let Some((_, t)) = pending.cancel
            && now_ns.saturating_sub(t) > window
        {
            let ticket = pending.ticket;
            self.rebind = None;
            self.rebind_results.insert(ticket, RebindStatus::Canceled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::HoldAssist;
    use crate::action::InputAction;

    const AIM: InputAction = InputAction::button("play.aim").holdable();
    const SPRINT: InputAction = InputAction::button("play.sprint").holdable();
    const JUMP: InputAction = InputAction::button("play.jump");

    #[test]
    fn binding_profile_round_trips_hold_assists() {
        let mut map = ActionMap::new(&[AIM, SPRINT, JUMP]);
        let p = PlayerSlot(0);
        assert!(map.set_hold_assist(p, SPRINT.id, Some(HoldAssist::RepeatedPress)));
        assert!(map.set_hold_assist(p, AIM.id, Some(HoldAssist::Toggle)));
        let profile = map.profile(p);
        assert_eq!(profile.schema_version, 2);
        assert_eq!(
            profile.accessibility.actions,
            [
                ActionAssist {
                    action: "play.aim".into(),
                    assist: HoldAssist::Toggle
                },
                ActionAssist {
                    action: "play.sprint".into(),
                    assist: HoldAssist::RepeatedPress
                },
            ],
            "sorted by action name"
        );
        let ron = profile.to_ron().unwrap();
        assert!(
            ron.contains("repeated_press") && ron.contains("toggle"),
            "{ron}"
        );
        assert_eq!(BindingProfile::from_ron(&ron).unwrap(), profile);
        let json = profile.to_json().unwrap();
        assert!(json.contains("\"repeated_press\""), "{json}");
        assert_eq!(BindingProfile::from_json(&json).unwrap(), profile);

        let mut other = ActionMap::new(&[AIM, SPRINT, JUMP]);
        assert!(other.apply_profile(p, &profile).is_empty());
        assert_eq!(other.hold_assist(p, AIM.id), HoldAssist::Toggle);
        assert_eq!(other.hold_assist(p, SPRINT.id), HoldAssist::RepeatedPress);
        assert_eq!(other.profile(p), profile);

        // A version 1 document reads, with no choices.
        let v1 = r#"(schema_version: 1, preset: "default", keyboard: [], gamepad: [])"#;
        let old = BindingProfile::from_ron(v1).unwrap();
        assert_eq!(old.schema_version, 1);
        assert!(old.accessibility.is_empty());
        let old = BindingProfile::from_json(
            r#"{"schema_version": 1, "preset": "default", "keyboard": [], "gamepad": []}"#,
        )
        .unwrap();
        assert!(old.accessibility.is_empty());
        assert!(other.apply_profile(p, &old).is_empty());
        assert_eq!(other.hold_assist(p, AIM.id), HoldAssist::Off);

        // An unknown action, or one that is not holdable, is skipped and named.
        let mut odd = profile.clone();
        odd.accessibility.actions.push(ActionAssist {
            action: "play.missing".into(),
            assist: HoldAssist::Toggle,
        });
        odd.accessibility.actions.push(ActionAssist {
            action: "play.jump".into(),
            assist: HoldAssist::Toggle,
        });
        assert_eq!(other.apply_profile(p, &odd), ["play.missing", "play.jump"]);
        assert_eq!(other.hold_assist(p, JUMP.id), HoldAssist::Off);
        assert_eq!(other.hold_assist(p, AIM.id), HoldAssist::Toggle);
    }
}
