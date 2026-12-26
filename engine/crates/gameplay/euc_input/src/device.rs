//! Device assignment: which local player each device drives, hot-plug, and the device kind
//! each player used last (for UI glyphs).
//!
//! A player may have a copilot (INPUT-22): a second device, usually a helper's pad, whose
//! controls merge with their own ([`DeviceManager::set_copilot`]). The player's
//! `input.access.copilot` setting asks for one, and the next pad pressed that no player has
//! becomes it ([`DeviceManager::seek_copilot`]).

use std::collections::{BTreeMap, BTreeSet};

use euc_platform::{DeviceEvent, DeviceId, DeviceKind, PadMake, RawInputEvent};

use crate::map::PlayerSlot;

/// A player's last-used device kind changed, or the make of the pad they use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceKindChanged {
    pub player: PlayerSlot,
    pub kind: DeviceKind,
    /// The pad's make; `Generic` for a keyboard or mouse.
    pub make: PadMake,
}

/// Maps devices to local players.
#[derive(Clone, Debug)]
pub struct DeviceManager {
    assignments: BTreeMap<DeviceId, PlayerSlot>,
    kinds: BTreeMap<DeviceId, DeviceKind>,
    makes: BTreeMap<DeviceId, PadMake>,
    connected: BTreeMap<DeviceId, bool>,
    last_kind: BTreeMap<PlayerSlot, (DeviceKind, PadMake)>,
    changes: Vec<DeviceKindChanged>,
    /// Each player's copilot device, over its assignment (INPUT-22).
    copilots: BTreeMap<PlayerSlot, DeviceId>,
    /// Players whose copilot setting is on.
    seeking: BTreeSet<PlayerSlot>,
    /// Devices given to a player by [`Self::assign`], not by [`Self::default_player`].
    chosen: BTreeSet<DeviceId>,
    /// The pad each player with pads from [`Self::default_player`] plays on.
    main_pads: BTreeMap<PlayerSlot, DeviceId>,
    /// Devices that stopped driving a player since the last drain.
    rerouted: Vec<(PlayerSlot, DeviceId)>,
    /// New devices go to this player. `None` leaves them unassigned until [`assign`] is called.
    ///
    /// [`assign`]: DeviceManager::assign
    pub default_player: Option<PlayerSlot>,
}

impl Default for DeviceManager {
    /// One local player: every device drives player 0.
    fn default() -> Self {
        let mut manager = Self {
            assignments: BTreeMap::new(),
            kinds: BTreeMap::new(),
            makes: BTreeMap::new(),
            connected: BTreeMap::new(),
            last_kind: BTreeMap::new(),
            changes: Vec::new(),
            copilots: BTreeMap::new(),
            seeking: BTreeSet::new(),
            chosen: BTreeSet::new(),
            main_pads: BTreeMap::new(),
            rerouted: Vec::new(),
            default_player: Some(PlayerSlot(0)),
        };
        for (id, kind) in [
            (DeviceId::KEYBOARD, DeviceKind::Keyboard),
            (DeviceId::MOUSE, DeviceKind::Mouse),
        ] {
            manager.kinds.insert(id, kind);
            manager.connected.insert(id, true);
            manager.assignments.insert(id, PlayerSlot(0));
        }
        manager
    }
}

impl DeviceManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies a hot-plug event. A pad that reconnects keeps its player.
    pub fn handle(&mut self, event: &DeviceEvent) {
        match event {
            DeviceEvent::Added(info) => {
                self.kinds.insert(info.id, info.kind);
                self.makes.insert(info.id, info.make);
                self.connected.insert(info.id, true);
                if !self.assignments.contains_key(&info.id)
                    && let Some(player) = self.default_player
                {
                    self.assignments.insert(info.id, player);
                }
            }
            DeviceEvent::Removed(id) => {
                self.connected.insert(*id, false);
            }
        }
    }

    /// Gives a device to a player. A copilot becomes that player's own device.
    pub fn assign(&mut self, device: DeviceId, player: PlayerSlot) {
        self.reroute(device, |devices| {
            devices.copilots.retain(|_, d| *d != device);
            devices.assignments.insert(device, player);
            devices.chosen.insert(device);
        });
    }

    pub fn unassign(&mut self, device: DeviceId) {
        self.reroute(device, |devices| {
            devices.assignments.remove(&device);
            devices.chosen.remove(&device);
        });
    }

    /// The player a device drives: the one it is the copilot of, else the one it is assigned
    /// to. Phase 1 pads (`DeviceId::FIRST_PAD` before any hot-plug) go to the default player.
    /// Only a device this answers `None` for may be offered a player slot of its own, so a
    /// copilot never is.
    pub fn player_for(&self, device: DeviceId) -> Option<PlayerSlot> {
        self.copilots
            .iter()
            .find(|(_, d)| **d == device)
            .map(|(player, _)| *player)
            .or_else(|| self.assignments.get(&device).copied())
            .or(self.default_player)
    }

    /// Makes `device` drive `player` beside the player's own devices, in place of any copilot
    /// they had; `None` ends it. A button is down while either device holds it, a stick or
    /// axis is the one pushed further, and rumble plays on both. A device with a player of its
    /// own goes back to them when it stops being a copilot.
    pub fn set_copilot(&mut self, player: PlayerSlot, device: Option<DeviceId>) {
        if self.copilot(player) == device {
            return;
        }
        if let Some(old) = self.copilot(player) {
            self.reroute(old, |devices| {
                devices.copilots.remove(&player);
            });
        }
        if let Some(device) = device {
            self.reroute(device, |devices| {
                devices.copilots.retain(|_, d| *d != device);
                devices.copilots.insert(player, device);
            });
        }
    }

    /// The player's copilot device.
    pub fn copilot(&self, player: PlayerSlot) -> Option<DeviceId> {
        self.copilots.get(&player).copied()
    }

    /// Turns the player's copilot on or off (`input.access.copilot`). Turning it on makes the
    /// next free pad pressed the copilot: one with no player, or one that has this player only
    /// because it is the default, when they play on another pad. A copilot that is unplugged
    /// keeps its place until another free pad is pressed. Turning it off ends the copilot;
    /// leaving it off changes nothing, so a copilot the game set stays.
    pub fn seek_copilot(&mut self, player: PlayerSlot, on: bool) {
        if on {
            self.seeking.insert(player);
        } else if self.seeking.remove(&player) {
            self.set_copilot(player, None);
        }
    }

    /// A pad button went down: the pad may become a copilot.
    fn pad_pressed(&mut self, pad: DeviceId) {
        if self.chosen.contains(&pad) || self.copilots.values().any(|d| *d == pad) {
            return;
        }
        let gone = |devices: &Self, d: DeviceId| devices.connected.get(&d) == Some(&false);
        let wants = |devices: &Self, player: PlayerSlot| {
            devices.seeking.contains(&player)
                && devices.copilot(player).is_none_or(|d| gone(devices, d))
        };
        match self.player_for(pad) {
            None => {
                let player = self.seeking.iter().find(|p| wants(self, **p)).copied();
                if let Some(player) = player {
                    self.set_copilot(player, Some(pad));
                }
            }
            Some(player) => {
                let other = self
                    .main_pads
                    .get(&player)
                    .is_some_and(|main| *main != pad && !gone(self, *main));
                if other && wants(self, player) {
                    self.set_copilot(player, Some(pad));
                } else {
                    self.main_pads.insert(player, pad);
                }
            }
        }
    }

    /// Runs `change` and notes the player `device` drove before it, if it no longer does.
    fn reroute(&mut self, device: DeviceId, change: impl FnOnce(&mut Self)) {
        let before = self.player_for(device);
        change(self);
        if before != self.player_for(device) {
            self.rerouted.extend(before.map(|player| (player, device)));
        }
    }

    /// Devices that stopped driving a player since the last call, for the mapper to let go of
    /// what they held.
    pub(crate) fn drain_rerouted(&mut self) -> Vec<(PlayerSlot, DeviceId)> {
        std::mem::take(&mut self.rerouted)
    }

    pub fn is_connected(&self, device: DeviceId) -> bool {
        self.connected.get(&device).copied().unwrap_or(false)
    }

    /// Every device given to a player, copilots included, with the player it drives.
    fn driving(&self) -> impl Iterator<Item = (DeviceId, PlayerSlot)> + '_ {
        let devices: BTreeSet<DeviceId> = self
            .assignments
            .keys()
            .chain(self.copilots.values())
            .copied()
            .collect();
        devices
            .into_iter()
            .filter_map(|id| Some((id, self.player_for(id)?)))
    }

    /// Connected gamepads that drive a player, their copilot's included, for haptics.
    pub fn pads_for(&self, player: PlayerSlot) -> Vec<DeviceId> {
        self.driving()
            .filter(|(id, p)| {
                *p == player
                    && self.is_connected(*id)
                    && self.kinds.get(id) == Some(&DeviceKind::Gamepad)
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Players with at least one device.
    pub fn players(&self) -> Vec<PlayerSlot> {
        let mut players: Vec<PlayerSlot> = self.driving().map(|(_, player)| player).collect();
        players.extend(self.default_player);
        players.sort();
        players.dedup();
        players
    }

    /// Notes which device kind a player just used, and whether a pad pressed now becomes a
    /// copilot ([`Self::seek_copilot`]). Motion counts only past a small threshold,
    /// so a resting stick does not flip glyphs.
    pub fn note(&mut self, event: &RawInputEvent) {
        use euc_platform::RawInputKind as K;
        if matches!(event.kind, K::PadButton { pressed: true, .. }) {
            self.pad_pressed(event.device);
        }
        let Some(player) = self.player_for(event.device) else {
            return;
        };
        let meaningful = match event.kind {
            K::PadAxis { value, .. } => value.abs() > 0.5,
            K::MouseMove { dx, dy } => dx.abs() + dy.abs() > 2.0,
            K::Key { pressed, .. }
            | K::PadButton { pressed, .. }
            | K::MouseButton { pressed, .. } => pressed,
            K::MouseWheel { .. } | K::Char(_) | K::ImeCommit { .. } => true,
            K::Touch { phase, .. } => phase == euc_platform::TouchPhase::Started,
            // A pad in the hand always moves a little; motion alone does not switch glyphs.
            K::MousePosition { .. } | K::PadMotion { .. } | K::ImePreedit { .. } => false,
        };
        if !meaningful {
            return;
        }
        let kind = self
            .kinds
            .get(&event.device)
            .copied()
            .unwrap_or(match event.kind {
                K::PadAxis { .. } | K::PadButton { .. } => DeviceKind::Gamepad,
                K::Key { .. } => DeviceKind::Keyboard,
                _ => DeviceKind::Mouse,
            });
        let make = self.makes.get(&event.device).copied().unwrap_or_default();
        if self.last_kind.insert(player, (kind, make)) != Some((kind, make)) {
            self.changes.push(DeviceKindChanged { player, kind, make });
        }
    }

    /// The device kind a player used last.
    pub fn last_kind(&self, player: PlayerSlot) -> Option<DeviceKind> {
        self.last_kind.get(&player).map(|(kind, _)| *kind)
    }

    /// The make of the pad a player used last; `Generic` when that was not a pad.
    pub fn last_make(&self, player: PlayerSlot) -> PadMake {
        self.last_kind
            .get(&player)
            .map_or(PadMake::Generic, |(_, make)| *make)
    }

    /// Kind changes since the last call.
    pub fn drain_changes(&mut self) -> Vec<DeviceKindChanged> {
        std::mem::take(&mut self.changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::{DeviceInfo, PadButton, RawInputKind};

    #[test]
    fn pads_join_player_zero_and_glyph_kind_follows_use() {
        let mut devices = DeviceManager::new();
        let pad = DeviceId(5);
        devices.handle(&DeviceEvent::Added(DeviceInfo {
            id: pad,
            name: "Pad".into(),
            kind: DeviceKind::Gamepad,
            virtual_device: false,
            rumble: true,
            motion: false,
            handheld: false,
            make: euc_platform::PadMake::default(),
        }));
        assert_eq!(devices.pads_for(PlayerSlot(0)), [pad]);
        devices.note(&RawInputEvent {
            device: pad,
            t_ns: 1,
            kind: RawInputKind::PadButton {
                button: PadButton::South,
                pressed: true,
            },
        });
        assert_eq!(devices.last_kind(PlayerSlot(0)), Some(DeviceKind::Gamepad));
        assert_eq!(
            devices.drain_changes(),
            [DeviceKindChanged {
                player: PlayerSlot(0),
                kind: DeviceKind::Gamepad,
                make: PadMake::Generic,
            }]
        );
        devices.handle(&DeviceEvent::Removed(pad));
        assert!(devices.pads_for(PlayerSlot(0)).is_empty());
        devices.assign(pad, PlayerSlot(1));
        assert_eq!(devices.player_for(pad), Some(PlayerSlot(1)));
        assert_eq!(devices.players(), [PlayerSlot(0), PlayerSlot(1)]);
    }
}
