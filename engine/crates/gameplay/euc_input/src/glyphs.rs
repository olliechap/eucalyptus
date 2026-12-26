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

use euc_platform::{DeviceKind, PadButton, PadMake, Side};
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
    /// For a gamepad set, the make it draws (`xbox`, `playstation`, `nintendo`, `steam`). A
    /// player on that make gets it; a set with none serves every other pad (INPUT-25).
    #[serde(default, with = "make_name", skip_serializing_if = "Option::is_none")]
    pub make: Option<PadMake>,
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
        if self.make.is_some() && self.family != DeviceFamily::Gamepad {
            return Err(InputError::Document(format!(
                "glyph set {:?} names a pad's make but is for {:?}",
                self.name, self.family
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

/// A short text label for `control` as `make` letters its pads: `A`, `Cross` or `B` for
/// [`PadButton::South`]. A generic pad's, and every control that is not a pad's, is
/// [`glyph_label`].
pub fn glyph_label_for(control: &Control, make: PadMake) -> String {
    use PadButton as B;
    use PadMake as M;
    let name = match (control, make) {
        (_, M::Generic) => None,
        (Control::Gamepad(button), _) => Some(match (button, make) {
            (B::South, M::PlayStation) => "Cross",
            (B::East, M::PlayStation) => "Circle",
            (B::West, M::PlayStation) => "Square",
            (B::North, M::PlayStation) => "Triangle",
            (B::South, M::Nintendo) | (B::East, M::Xbox | M::Steam) => "B",
            (B::East, M::Nintendo) | (B::South, M::Xbox | M::Steam) => "A",
            (B::West, M::Nintendo) | (B::North, M::Xbox | M::Steam) => "Y",
            (B::North, M::Nintendo) | (B::West, M::Xbox | M::Steam) => "X",
            (B::LeftShoulder, M::Xbox) => "LB",
            (B::RightShoulder, M::Xbox) => "RB",
            (B::LeftShoulder, M::Nintendo) => "L",
            (B::RightShoulder, M::Nintendo) => "R",
            (B::LeftShoulder, _) => "L1",
            (B::RightShoulder, _) => "R1",
            (B::Start, M::PlayStation) => "Options",
            (B::Start, M::Nintendo) => "+",
            (B::Start, _) => "Menu",
            (B::Select, M::PlayStation) => "Create",
            (B::Select, M::Nintendo) => "-",
            (B::Select, _) => "View",
            (B::LeftStick, M::PlayStation | M::Steam) => "L3",
            (B::RightStick, M::PlayStation | M::Steam) => "R3",
            _ => return glyph_label(control),
        }),
        (Control::PadTrigger(side), _) => Some(match (side, make) {
            (Side::Left, M::Xbox) => "LT",
            (Side::Right, M::Xbox) => "RT",
            (Side::Left, M::Nintendo) => "ZL",
            (Side::Right, M::Nintendo) => "ZR",
            (Side::Left, _) => "L2",
            (Side::Right, _) => "R2",
        }),
        _ => None,
    };
    name.map_or_else(|| glyph_label(control), str::to_string)
}

/// [`GlyphSet::make`] as text.
mod make_name {
    use euc_platform::PadMake;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    const NAMES: [(PadMake, &str); 4] = [
        (PadMake::Xbox, "xbox"),
        (PadMake::PlayStation, "playstation"),
        (PadMake::Nintendo, "nintendo"),
        (PadMake::Steam, "steam"),
    ];

    pub fn serialize<S: Serializer>(make: &Option<PadMake>, s: S) -> Result<S::Ok, S::Error> {
        // `None` is skipped by the field, so a make is written as its bare name.
        NAMES
            .iter()
            .find(|(m, _)| Some(*m) == *make)
            .map_or("", |(_, name)| *name)
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PadMake>, D::Error> {
        let name = String::deserialize(d)?;
        NAMES
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(m, _)| Some(*m))
            .ok_or_else(|| serde::de::Error::custom(format!("no pad make {name:?}")))
    }
}

/// Each local player's current glyph family, and the sets to draw from.
#[derive(Clone, Debug, Default)]
pub struct InputGlyphs {
    sets: BTreeMap<(DeviceFamily, Option<PadMake>), GlyphSet>,
    families: BTreeMap<PlayerSlot, (DeviceFamily, PadMake)>,
}

impl InputGlyphs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `set` for its family and make, replacing any set there.
    pub fn set(&mut self, set: GlyphSet) {
        self.sets.insert((set.family, set.make), set);
    }

    /// Follows device kind changes. Returns the players whose family or pad's make changed, so a HUD redraws
    /// only their prompts.
    pub fn observe(&mut self, changes: &[DeviceKindChanged]) -> Vec<PlayerSlot> {
        let mut changed = Vec::new();
        for c in changes {
            let family = DeviceFamily::of_kind(c.kind);
            if self.families.insert(c.player, (family, c.make)) != Some((family, c.make)) {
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
            .map_or(DeviceFamily::KeyboardMouse, |(family, _)| *family)
    }

    /// The make of the player's current pad; `Generic` when it is not known or not a pad.
    pub fn make(&self, player: PlayerSlot) -> PadMake {
        self.families
            .get(&player)
            .map_or(PadMake::Generic, |(_, make)| *make)
    }

    /// Sets the player's pad family and make directly, as a game does from a "button pictures"
    /// option.
    pub fn set_make(&mut self, player: PlayerSlot, make: PadMake) {
        self.families.insert(player, (DeviceFamily::Gamepad, make));
    }

    /// Sets a player's family directly, as a game does from a saved preference.
    pub fn set_kind(&mut self, player: PlayerSlot, kind: DeviceKind) {
        self.families
            .insert(player, (DeviceFamily::of_kind(kind), PadMake::Generic));
    }

    /// What a prompt for `action` shows for `player` now: each control bound to it in the
    /// player's active contexts and current family, in binding order, as the physical control
    /// that reaches it under the player's remap ([`ActionMap::reached_by`]). Empty when the
    /// action has no binding on that family.
    pub fn glyphs(&self, map: &ActionMap, player: PlayerSlot, action: ActionId) -> Vec<Glyph> {
        let family = self.family(player);
        let make = self.make(player);
        let set = self
            .sets
            .get(&(family, Some(make)))
            .or_else(|| self.sets.get(&(family, None)));
        map.bindings_for(player, action)
            .into_iter()
            .filter(|c| c.family() == family)
            .map(|bound| {
                let one = |control: Control| Glyph {
                    label: glyph_label_for(&control, make),
                    image: set.and_then(|s| s.images.get(&control.to_string()).cloned()),
                    control,
                    chord: Vec::new(),
                };
                let reached = map.reached_by(player, &bound);
                if reached.shift.is_none() && !reached.hold {
                    return one(reached.control);
                }
                Glyph {
                    label: reached.label_for(make),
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
