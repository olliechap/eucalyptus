//! Device assignment: which local player each device drives, hot-plug, and the device kind
//! each player used last (for UI glyphs).

use std::collections::BTreeMap;

use euc_platform::{DeviceEvent, DeviceId, DeviceKind, RawInputEvent};

use crate::map::PlayerSlot;

/// A player's last-used device kind changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceKindChanged {
    pub player: PlayerSlot,
    pub kind: DeviceKind,
}

/// Maps devices to local players.
#[derive(Clone, Debug)]
pub struct DeviceManager {
    assignments: BTreeMap<DeviceId, PlayerSlot>,
    kinds: BTreeMap<DeviceId, DeviceKind>,
    connected: BTreeMap<DeviceId, bool>,
    last_kind: BTreeMap<PlayerSlot, DeviceKind>,
    changes: Vec<DeviceKindChanged>,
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
            connected: BTreeMap::new(),
            last_kind: BTreeMap::new(),
            changes: Vec::new(),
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

    pub fn assign(&mut self, device: DeviceId, player: PlayerSlot) {
        self.assignments.insert(device, player);
    }

    pub fn unassign(&mut self, device: DeviceId) {
        self.assignments.remove(&device);
    }

    /// The player a device drives. Phase 1 pads (`DeviceId::FIRST_PAD` before any hot-plug)
    /// go to the default player.
    pub fn player_for(&self, device: DeviceId) -> Option<PlayerSlot> {
        self.assignments
            .get(&device)
            .copied()
            .or(self.default_player)
    }

    pub fn is_connected(&self, device: DeviceId) -> bool {
        self.connected.get(&device).copied().unwrap_or(false)
    }

    /// Connected gamepads assigned to a player, for haptics.
    pub fn pads_for(&self, player: PlayerSlot) -> Vec<DeviceId> {
        self.assignments
            .iter()
            .filter(|(id, p)| {
                **p == player
                    && self.is_connected(**id)
                    && self.kinds.get(id) == Some(&DeviceKind::Gamepad)
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Players with at least one device.
    pub fn players(&self) -> Vec<PlayerSlot> {
        let mut players: Vec<PlayerSlot> = self.assignments.values().copied().collect();
        players.extend(self.default_player);
        players.sort();
        players.dedup();
        players
    }

    /// Notes which device kind a player just used. Motion counts only past a small threshold,
    /// so a resting stick does not flip glyphs.
    pub fn note(&mut self, event: &RawInputEvent) {
        use euc_platform::RawInputKind as K;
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
        if self.last_kind.insert(player, kind) != Some(kind) {
            self.changes.push(DeviceKindChanged { player, kind });
        }
    }

    /// The device kind a player used last.
    pub fn last_kind(&self, player: PlayerSlot) -> Option<DeviceKind> {
        self.last_kind.get(&player).copied()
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
                kind: DeviceKind::Gamepad
            }]
        );
        devices.handle(&DeviceEvent::Removed(pad));
        assert!(devices.pads_for(PlayerSlot(0)).is_empty());
        devices.assign(pad, PlayerSlot(1));
        assert_eq!(devices.player_for(pad), Some(PlayerSlot(1)));
        assert_eq!(devices.players(), [PlayerSlot(0), PlayerSlot(1)]);
    }
}
