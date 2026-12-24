//! Input glyphs (INPUT-08): the button a HUD prompt shows for an action, for the device the
//! player used last.
//!
//! [`InputGlyphs`] follows each player's last device kind (`DeviceKindChanged` from
//! [`DeviceManager`](crate::DeviceManager)) and answers "what does `interact` look like now?"
//! from the player's resolved bindings: a [`Glyph`] per bound control of the current family,
//! with a text label the engine makes and an image path when a [`GlyphSet`] names one. The
//! engine ships no glyph art: a game (or an engine content pack) supplies each set as data with
//! its licence recorded, and the label stands in for any control the set leaves out.

use std::collections::BTreeMap;

use euc_platform::DeviceKind;
use serde::{Deserialize, Serialize};

use crate::{
    ActionId, ActionMap, Control, DeviceFamily, DeviceKindChanged, InputError, PlayerSlot,
};

/// Glyph art for one device family, as data: control text form (`Key:E`, `Pad:South`) to an
/// image asset path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlyphSet {
    pub name: String,
    pub family: DeviceFamily,
    /// Where the art comes from and its licence. Required: a set without one is refused.
    pub licence: String,
    pub images: BTreeMap<String, String>,
}

impl GlyphSet {
    pub fn from_ron(text: &str) -> Result<Self, InputError> {
        let set: Self =
            euc_reflect::from_ron(text).map_err(|e| InputError::Document(e.to_string()))?;
        set.validate()?;
        Ok(set)
    }

    pub fn validate(&self) -> Result<(), InputError> {
        if self.licence.trim().is_empty() {
            return Err(InputError::Document(format!(
                "glyph set {:?} has no licence",
                self.name
            )));
        }
        for key in self.images.keys() {
            let control: Control = key.parse()?;
            if control.family() != self.family {
                return Err(InputError::Document(format!(
                    "glyph set {:?} is for {:?} but has {key}",
                    self.name, self.family
                )));
            }
        }
        Ok(())
    }
}

/// What a prompt shows for one bound control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub control: Control,
    /// Text for the control, always present: `E`, `Mouse Left`, `South`, `Left Stick`.
    pub label: String,
    /// The set's image for it, if the set has one. `None` when it takes a shift or a hold to
    /// reach the control, which one image cannot say: draw `chord`, or the label.
    pub image: Option<String>,
    /// Under a one-handed layout (INPUT-21), the shift and then `control`, each with its own
    /// label and image, when the shift must be held with it. Empty otherwise.
    pub chord: Vec<Glyph>,
}

/// A short text label for `control`.
pub fn glyph_label(control: &Control) -> String {
    let side = |s: euc_platform::Side| match s {
        euc_platform::Side::Left => "Left",
        euc_platform::Side::Right => "Right",
    };
    match control {
        Control::Key(key) => key.name().to_string(),
        Control::MouseButton(button) => format!("Mouse {}", button.name()),
        Control::MouseDelta => "Mouse".into(),
        Control::MouseWheel => "Wheel".into(),
        Control::Gamepad(button) => button.name().to_string(),
        Control::PadStick(s) => format!("{} Stick", side(*s)),
        Control::PadAxis(axis) => axis.name().to_string(),
        Control::PadTrigger(s) => format!("{} Trigger", side(*s)),
        Control::TouchStick(id) => format!("Touch Stick {}", id.0),
        Control::TouchButton(id) => format!("Touch Button {}", id.0),
        Control::TouchAim(id) => format!("Touch Aim {}", id.0),
        Control::TouchTap(id) => format!("Touch Tap {}", id.0),
        Control::Composite2D {
            up,
            down,
            left,
            right,
        } => [up, left, down, right]
            .iter()
            .map(|c| glyph_label(c))
            .collect::<Vec<_>>()
            .join("/"),
    }
}

/// Each local player's current glyph family, and the sets to draw from.
#[derive(Clone, Debug, Default)]
pub struct InputGlyphs {
    sets: BTreeMap<DeviceFamily, GlyphSet>,
    families: BTreeMap<PlayerSlot, DeviceFamily>,
}

impl InputGlyphs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `set` for its family, replacing any set there.
    pub fn set(&mut self, set: GlyphSet) {
        self.sets.insert(set.family, set);
    }

    /// Follows device kind changes. Returns the players whose family changed, so a HUD redraws
    /// only their prompts.
    pub fn observe(&mut self, changes: &[DeviceKindChanged]) -> Vec<PlayerSlot> {
        let mut changed = Vec::new();
        for c in changes {
            let family = DeviceFamily::of_kind(c.kind);
            if self.families.insert(c.player, family) != Some(family) {
                changed.push(c.player);
            }
        }
        changed.sort();
        changed.dedup();
        changed
    }

    /// The player's current family; keyboard and mouse until they use something else.
    pub fn family(&self, player: PlayerSlot) -> DeviceFamily {
        self.families
            .get(&player)
            .copied()
            .unwrap_or(DeviceFamily::KeyboardMouse)
    }

    /// Sets a player's family directly, as a game does from a saved preference.
    pub fn set_kind(&mut self, player: PlayerSlot, kind: DeviceKind) {
        self.families.insert(player, DeviceFamily::of_kind(kind));
    }

    /// What a prompt for `action` shows for `player` now: each control bound to it in the
    /// player's active contexts and current family, in binding order, as the physical control
    /// that reaches it under the player's remap ([`ActionMap::reached_by`]). Empty when the
    /// action has no binding on that family.
    pub fn glyphs(&self, map: &ActionMap, player: PlayerSlot, action: ActionId) -> Vec<Glyph> {
        let family = self.family(player);
        let set = self.sets.get(&family);
        map.bindings_for(player, action)
            .into_iter()
            .filter(|c| c.family() == family)
            .map(|bound| {
                let one = |control: Control| Glyph {
                    label: glyph_label(&control),
                    image: set.and_then(|s| s.images.get(&control.to_string()).cloned()),
                    control,
                    chord: Vec::new(),
                };
                let reached = map.reached_by(player, &bound);
                if reached.shift.is_none() && !reached.hold {
                    return one(reached.control);
                }
                Glyph {
                    label: reached.label(),
                    image: None,
                    chord: match reached.shift {
                        Some(shift) => vec![one(shift), one(reached.control.clone())],
                        None => Vec::new(),
                    },
                    control: reached.control,
                }
            })
            .collect()
    }
}
