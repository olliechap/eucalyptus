//! What menu narration says (UI-31): the screen that opened, the control that has focus, a value
//! that changed and the live regions, for a player without a screen reader.
//!
//! [`MenuNarrator`] reads the accessibility tree and gives [`Utterance`]s; a client hands them to
//! `euc_platform::speech::Speech`. It speaks nothing itself, builds nothing while
//! [`UiTree::a11y_revision`] holds, and keeps its own memory of the tree, apart from a screen
//! reader's [`crate::A11yTracker`].
//!
//! The phrases ("Play, button") are messages in the UI's language, by the ids of
//! [`NARRATION_STRINGS`]. A game translates them in its own tables; without them the built-in
//! English is spoken.

use std::collections::BTreeMap;

use euc_platform::a11y::{
    A11yActions, A11yLive, A11yNodeId, A11yRange, A11yRole, A11yUpdate, AccessibilityNode,
};
use euc_platform::speech::Utterance;
use euc_reflect::LocKey;

use crate::loc::{LocArg, Message, StringTable, Strings};
use crate::tree::UiTree;
use crate::UiError;

/// Narration's phrases in English, by string id. `$label` is a control's name, `$value` its
/// value and `$percent` how full a bar is. [`add_narration_strings`] adds them to a table.
pub const NARRATION_STRINGS: [(&str, &str); 12] = [
    ("narration.button", "{$label}, button"),
    ("narration.on", "{$label}, on"),
    ("narration.off", "{$label}, off"),
    ("narration.state_on", "on"),
    ("narration.state_off", "off"),
    ("narration.slider", "{$label}, slider, {$value}"),
    ("narration.choice", "{$label}, {$value}"),
    ("narration.meter", "{$label}, {$value}"),
    ("narration.field", "{$label}, text field, {$value}"),
    ("narration.field_empty", "{$label}, text field, empty"),
    ("narration.list", "{$label}, list"),
    ("narration.percent", "{$percent :integer}%"),
];

/// Adds [`NARRATION_STRINGS`] to a string table, a game's source table, so its translators and
/// its string checks see them.
pub fn add_narration_strings(table: &mut StringTable) -> Result<(), UiError> {
    for (id, text) in NARRATION_STRINGS {
        table.insert(id, text)?;
    }
    Ok(())
}

/// Turns a [`UiTree`] into what menu narration says, one update at a time.
#[derive(Debug, Default)]
pub struct MenuNarrator {
    /// The tree's revision when it was last read.
    revision: Option<u64>,
    /// The tree has been read since `new` or `reset`, so a live region that appears is news.
    primed: bool,
    screen: Option<A11yNodeId>,
    /// The focused node as it was last spoken.
    focus: Option<AccessibilityNode>,
    /// The live regions' labels and values.
    live: BTreeMap<A11yNodeId, (String, Option<String>)>,
    /// The built-in phrases, parsed at the first tree read.
    phrases: Vec<(LocKey, Message)>,
}

impl MenuNarrator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets what was spoken: the next update says the open screen and the focus again.
    pub fn reset(&mut self) {
        *self = Self {
            phrases: std::mem::take(&mut self.phrases),
            ..Self::default()
        };
    }

    /// What to say of `tree` since the last update, in order; empty when nothing changed.
    ///
    /// A new screen comes first (the one that holds the focus, or with no focus the top modal):
    /// its name and, for a modal, the text above its first control. Then a new focus, or what
    /// changed at the same one, and last the live regions that changed.
    pub fn update(&mut self, tree: &UiTree) -> Vec<Utterance> {
        let revision = tree.a11y_revision();
        if self.revision == Some(revision) {
            return Vec::new();
        }
        self.revision = Some(revision);
        if self.phrases.is_empty() {
            self.phrases = NARRATION_STRINGS
                .iter()
                .filter_map(|(id, text)| Some((LocKey::from_id(id), Message::parse(text).ok()?)))
                .collect();
        }
        let now = tree.accessibility_tree();
        let phrases = Phrases {
            english: &self.phrases,
            strings: tree.strings(),
        };
        let mut out = Vec::new();
        let mut say = |text: String, interrupt: bool| {
            if !text.trim().is_empty() {
                out.push(Utterance {
                    text,
                    language: now.language.clone(),
                    interrupt,
                });
                return true;
            }
            false
        };
        let nodes: BTreeMap<A11yNodeId, &AccessibilityNode> =
            now.nodes.iter().map(|n| (n.id, n)).collect();
        let focus = (now.focus != now.root)
            .then(|| nodes.get(&now.focus).copied())
            .flatten();

        // Something was said in this update, so what follows waits for it.
        let mut spoke = false;
        // Live regions this update has said already.
        let mut said: Vec<A11yNodeId> = Vec::new();

        let screen = screen_of(&now, focus);
        if let Some(s) = screen
            && self.screen != Some(s.id)
        {
            spoke |= say(s.label.clone(), true);
            if s.modal {
                for n in text_before_controls(s, &nodes) {
                    spoke |= say(n.label.clone(), !spoke);
                    said.push(n.id);
                }
            }
        }

        if let Some(f) = focus {
            match &self.focus {
                Some(old) if old.id == f.id => {
                    if old.label != f.label {
                        spoke |= say(f.label.clone(), !spoke);
                    }
                    if old.checked != f.checked
                        && let Some(on) = f.checked
                    {
                        let id = if on {
                            "narration.state_on"
                        } else {
                            "narration.state_off"
                        };
                        spoke |= say(phrases.format(id, &[]), !spoke);
                    }
                    // A field's text is what the player types: never read back.
                    if f.role != A11yRole::TextField && value_changed(old, f) {
                        say(phrases.value(f).unwrap_or_default(), !spoke);
                    }
                }
                _ => {
                    say(phrases.node(f), !spoke);
                }
            }
            said.push(f.id);
        }

        let mut live = BTreeMap::new();
        for n in &now.nodes {
            if n.live == A11yLive::Off || n.spoken {
                continue;
            }
            let state = (n.label.clone(), n.value.clone());
            let changed = self.live.get(&n.id) != Some(&state);
            if self.primed && changed && !n.label.trim().is_empty() && !said.contains(&n.id) {
                say(phrases.node(n), n.live == A11yLive::Assertive);
            }
            live.insert(n.id, state);
        }

        self.screen = screen.map(|s| s.id);
        self.focus = focus.cloned();
        self.live = live;
        self.primed = true;
        out
    }
}

/// The screen to name: the one that holds `focus`, or the top modal when nothing has focus.
fn screen_of<'a>(
    now: &'a A11yUpdate,
    focus: Option<&'a AccessibilityNode>,
) -> Option<&'a AccessibilityNode> {
    let Some(focus) = focus else {
        return now.nodes.iter().rfind(|n| n.modal);
    };
    let mut at = focus;
    while at.role != A11yRole::Screen {
        at = now.nodes.iter().find(|n| n.children.contains(&at.id))?;
    }
    Some(at)
}

/// The text nodes of `screen` before its first focusable node, in reading order.
fn text_before_controls<'a>(
    screen: &AccessibilityNode,
    nodes: &BTreeMap<A11yNodeId, &'a AccessibilityNode>,
) -> Vec<&'a AccessibilityNode> {
    let mut out = Vec::new();
    let mut stack: Vec<A11yNodeId> = screen.children.iter().rev().copied().collect();
    while let Some(n) = stack.pop().and_then(|id| nodes.get(&id).copied()) {
        if n.actions.contains(A11yActions::FOCUS) {
            break;
        }
        if n.role == A11yRole::Text && !n.spoken {
            out.push(n);
        }
        stack.extend(n.children.iter().rev());
    }
    out
}

fn value_changed(old: &AccessibilityNode, new: &AccessibilityNode) -> bool {
    old.value != new.value || (new.value.is_none() && old.range != new.range)
}

/// The phrases in the UI's language.
struct Phrases<'a> {
    english: &'a [(LocKey, Message)],
    strings: &'a Strings,
}

impl Phrases<'_> {
    fn format(&self, id: &str, args: &[(&str, LocArg)]) -> String {
        let key = LocKey::from_id(id);
        match self.english.iter().find(|(k, _)| *k == key) {
            Some((_, english)) => self.strings.format_or(key, english, args),
            None => String::new(),
        }
    }

    /// A node's value, or how full its range is; `None` when it has neither.
    fn value(&self, n: &AccessibilityNode) -> Option<String> {
        if n.value.is_some() {
            return n.value.clone();
        }
        let A11yRange {
            value, min, max, ..
        } = n.range?;
        let part = if max > min {
            ((value - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let percent = LocArg::Int((part * 100.0).round() as i64);
        Some(self.format("narration.percent", &[("percent", percent)]))
    }

    /// The whole phrase for a node: its name, what it is and its state or value.
    fn node(&self, n: &AccessibilityNode) -> String {
        let label = || ("label", LocArg::Str(n.label.clone()));
        let with_value = |id: &str| match self.value(n) {
            Some(value) => self.format(id, &[label(), ("value", LocArg::Str(value))]),
            None => n.label.clone(),
        };
        match (n.role, n.checked) {
            (A11yRole::Button, _) => self.format("narration.button", &[label()]),
            (A11yRole::CheckBox, Some(true)) => self.format("narration.on", &[label()]),
            (A11yRole::CheckBox, Some(false)) => self.format("narration.off", &[label()]),
            (A11yRole::Slider, _) => with_value("narration.slider"),
            (A11yRole::ComboBox, _) => with_value("narration.choice"),
            (A11yRole::ProgressBar, _) => with_value("narration.meter"),
            (A11yRole::TextField, _) if n.value.as_deref().unwrap_or_default().is_empty() => {
                self.format("narration.field_empty", &[label()])
            }
            (A11yRole::TextField, _) => with_value("narration.field"),
            (A11yRole::List, _) => self.format("narration.list", &[label()]),
            _ => n.label.clone(),
        }
    }
}
