//! The Controls page's binding rows: each action the game lists, with its two keyboard slots and
//! its gamepad slots (one, unless the game asks for more), rebound through input's listen mode.
//!
//! A rebind listens with [`ActionMap::listen_slot`] and is polled each frame. A captured control
//! is saved in the profile at once. A control another action already uses stops as a conflict,
//! which the screen shows with Swap and Cancel; a swap gives the other action this slot's old
//! control. A session lock on [`BINDINGS_LOCK_KEY`] keeps every binding as it is, with the lock's
//! reason under each row.

use euc_input::{
    ActionId, ActionMap, ConflictChoice, Control, DeviceFamily, PlayerSlot, RebindStatus,
    RebindTicket,
};
use euc_platform::PadMake;
use euc_ui::{LocArg, LocKey, TextSource};

use crate::{PlayerSettings, SettingsError};

/// The key a session lock uses to keep the bindings as they are (any rule locks them all).
pub const BINDINGS_LOCK_KEY: &str = "input.bindings";
/// Keyboard and mouse slots per action on the Controls page.
pub const KEYBOARD_SLOTS: u8 = 2;
/// Gamepad slots per action on the Controls page, unless the game asks for more
/// ([`crate::PlayerSettingsDesc::with_gamepad_slots`]).
pub const GAMEPAD_SLOTS: u8 = 1;
/// The most gamepad slots a game can ask for.
pub const MAX_GAMEPAD_SLOTS: u8 = 4;

/// One slot of one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingSlot {
    pub action: ActionId,
    pub family: DeviceFamily,
    pub slot: u8,
}

/// A slot as the page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingCell {
    pub at: BindingSlot,
    pub control: Option<Control>,
    /// The control's name, "Empty", or "Press a control" while it listens.
    pub text: TextSource,
    pub listening: bool,
}

/// An action on the Controls page.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingRow {
    pub action: ActionId,
    /// The action's qualified name as a string id (`game.jump`); the game's string table names
    /// it.
    pub name: TextSource,
    pub cells: Vec<BindingCell>,
    /// The conflict to settle, or the lock's reason.
    pub note: Option<TextSource>,
    /// A captured control waits for Swap or Cancel.
    pub conflict: bool,
    pub locked: bool,
}

/// Where a rebind stands.
#[derive(Clone, Debug, PartialEq)]
pub enum RebindProgress {
    Listening,
    /// The cancel control was pressed once; a second press binds it.
    CancelPending,
    /// Bound and saved.
    Bound(Control),
    /// `control` is already bound to `with`: answer with [`PlayerSettings::answer_conflict`].
    Conflict {
        control: Control,
        with: Vec<ActionId>,
    },
    Canceled,
}

#[derive(Clone, Debug)]
pub(crate) struct Rebinding {
    ticket: RebindTicket,
    at: BindingSlot,
    player: PlayerSlot,
    conflict: Option<Control>,
}

fn families(gamepad_slots: u8) -> impl Iterator<Item = (DeviceFamily, u8)> {
    (0..KEYBOARD_SLOTS)
        .map(|s| (DeviceFamily::KeyboardMouse, s))
        .chain((0..gamepad_slots).map(|s| (DeviceFamily::Gamepad, s)))
}

fn control_text(control: &Control, make: PadMake) -> TextSource {
    euc_ui::control_label_for(std::slice::from_ref(control), control.family(), make)
}

fn input_error(at: BindingSlot, map: &ActionMap, e: impl std::fmt::Display) -> SettingsError {
    SettingsError::Invalid {
        key: map
            .action(at.action)
            .map_or_else(|| format!("{:?}", at.action), |a| a.name.to_string()),
        message: e.to_string(),
    }
}

impl PlayerSettings {
    fn bindings_lock(&self) -> Option<LocKey> {
        self.store.locks().get(BINDINGS_LOCK_KEY).map(|l| l.reason)
    }

    /// The Controls page's rows for `actions`, in that order, as `player` has them bound. An
    /// action the map does not know is left out.
    pub fn binding_rows(
        &self,
        map: &ActionMap,
        player: PlayerSlot,
        actions: &[ActionId],
    ) -> Vec<BindingRow> {
        let lock = self.bindings_lock();
        actions
            .iter()
            .filter_map(|&action| {
                let info = map.action(action)?;
                let pending = self
                    .rebinding
                    .as_ref()
                    .filter(|r| r.player == player && r.at.action == action);
                let cells = families(self.gamepad_slots)
                    .map(|(family, slot)| {
                        let at = BindingSlot {
                            action,
                            family,
                            slot,
                        };
                        let control = map.binding_in_slot(player, action, family, slot);
                        let listening = pending.is_some_and(|r| r.at == at);
                        let text = match (&control, listening) {
                            (_, true) => TextSource::key("settings.bind.listening"),
                            (Some(c), false) => control_text(c, self.pad_make),
                            (None, false) => TextSource::key("settings.bind.none"),
                        };
                        BindingCell {
                            at,
                            control,
                            text,
                            listening,
                        }
                    })
                    .collect();
                let conflict = pending.and_then(|r| r.conflict.as_ref());
                let note = match (conflict, lock) {
                    (Some(control), _) => {
                        let name = control_text(control, self.pad_make);
                        let name = match name {
                            TextSource::Raw(text) => text,
                            TextSource::Loc(..) => String::new(),
                        };
                        Some(TextSource::Loc(
                            LocKey::from_id("settings.bind.conflict"),
                            vec![("control".to_string(), LocArg::Str(name))],
                        ))
                    }
                    (None, Some(reason)) => Some(TextSource::from(reason)),
                    (None, None) => None,
                };
                Some(BindingRow {
                    action,
                    name: TextSource::key(info.name),
                    cells,
                    note,
                    conflict: conflict.is_some(),
                    locked: lock.is_some(),
                })
            })
            .collect()
    }

    /// Listens for the next control for one slot, replacing any rebind in progress. Refused
    /// while a session lock keeps the bindings.
    pub fn start_rebind(
        &mut self,
        map: &mut ActionMap,
        player: PlayerSlot,
        at: BindingSlot,
    ) -> Result<(), SettingsError> {
        if let Some(reason) = self.bindings_lock() {
            return Err(SettingsError::Locked {
                key: BINDINGS_LOCK_KEY.to_string(),
                reason,
            });
        }
        let ticket = map
            .listen_slot(player, at.action, at.family, at.slot)
            .map_err(|e| input_error(at, map, e))?;
        self.rebinding = Some(Rebinding {
            ticket,
            at,
            player,
            conflict: None,
        });
        Ok(())
    }

    /// The slot listening now, if any.
    pub fn rebinding(&self) -> Option<BindingSlot> {
        self.rebinding.as_ref().map(|r| r.at)
    }

    /// Where the rebind stands after input has seen this frame's events; `None` with no rebind.
    /// A captured control is saved in the profile.
    pub fn poll_rebind(
        &mut self,
        map: &ActionMap,
    ) -> Result<Option<RebindProgress>, SettingsError> {
        let Some(rebind) = self.rebinding.as_mut() else {
            return Ok(None);
        };
        let progress = match map.poll(rebind.ticket) {
            RebindStatus::Waiting => RebindProgress::Listening,
            RebindStatus::CancelPending => RebindProgress::CancelPending,
            RebindStatus::Conflict { control, with } => {
                rebind.conflict = Some(control.clone());
                RebindProgress::Conflict { control, with }
            }
            RebindStatus::Captured(control) => {
                let player = rebind.player;
                self.rebinding = None;
                self.store.set_bindings(map.profile(player))?;
                RebindProgress::Bound(control)
            }
            RebindStatus::Canceled => {
                self.rebinding = None;
                RebindProgress::Canceled
            }
        };
        Ok(Some(progress))
    }

    /// Settles a conflict: a swap binds the control here and gives the other actions this
    /// slot's old control, then saves; Cancel keeps the old bindings.
    pub fn answer_conflict(
        &mut self,
        map: &mut ActionMap,
        choice: ConflictChoice,
    ) -> Result<RebindProgress, SettingsError> {
        let Some(rebind) = self.rebinding.clone() else {
            return Ok(RebindProgress::Canceled);
        };
        if let Err(e) = map.resolve_conflict(rebind.ticket, choice) {
            // A refused swap (it would leave a required action unbound) keeps the old bindings.
            map.cancel_rebind(rebind.ticket);
            self.rebinding = None;
            return Err(input_error(rebind.at, map, e));
        }
        Ok(self.poll_rebind(map)?.unwrap_or(RebindProgress::Canceled))
    }

    /// Stops listening without binding.
    pub fn cancel_rebind(&mut self, map: &mut ActionMap) {
        if let Some(rebind) = self.rebinding.take() {
            map.cancel_rebind(rebind.ticket);
        }
    }
}
