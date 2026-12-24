//! Driving a UI the way a player does. [`UiDriver::press`] sends a key down and up through an
//! [`ActionMap`] holding the menu context and the [`UiInputBridge`], so an agent or a test moves
//! focus and activates widgets through the same bindings as a keyboard. The `ui_*` agent
//! tools use it.

use euc_input::{ActionMap, PlayerSlot};
use euc_platform::a11y::A11yRequest;
use euc_platform::{InputEvent, KeyCode, Modifiers};
use euc_ui_core::{MenuNarrator, Utterance};

use crate::bridge::{ui_actions, UiInputBridge};
use crate::geom::Rect;
use crate::reactive::ReactiveCx;
use crate::tree::{UiCommand, UiNodeId, UiTree};

/// The player whose input the driver sends.
const PLAYER: PlayerSlot = PlayerSlot(0);
/// Seconds per driven frame.
const FRAME_DT: f32 = 1.0 / 60.0;

/// A key the driver presses, with the keyboard key the default menu context binds to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKey {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
}

impl UiKey {
    pub const ALL: [UiKey; 6] = [
        UiKey::Up,
        UiKey::Down,
        UiKey::Left,
        UiKey::Right,
        UiKey::Accept,
        UiKey::Back,
    ];

    pub fn name(self) -> &'static str {
        match self {
            UiKey::Up => "up",
            UiKey::Down => "down",
            UiKey::Left => "left",
            UiKey::Right => "right",
            UiKey::Accept => "accept",
            UiKey::Back => "back",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    pub fn key_code(self) -> KeyCode {
        match self {
            UiKey::Up => KeyCode::Up,
            UiKey::Down => KeyCode::Down,
            UiKey::Left => KeyCode::Left,
            UiKey::Right => KeyCode::Right,
            UiKey::Accept => KeyCode::Enter,
            UiKey::Back => KeyCode::Escape,
        }
    }
}

/// One node of [`UiDriver::dump`], in tree order.
#[derive(Clone, Debug, PartialEq)]
pub struct UiNodeInfo {
    pub node: UiNodeId,
    /// Steps below the tree's root; screens are at 1.
    pub depth: u32,
    pub widget: &'static str,
    /// The `#id`, when it has one.
    pub id: Option<String>,
    /// The label or text in the current locale.
    pub label: Option<String>,
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub rect: Rect,
    pub focusable: bool,
    pub focused: bool,
    pub disabled: bool,
}

/// A tree, its signals, and the input path a player's keyboard takes into it.
pub struct UiDriver {
    pub tree: UiTree,
    pub cx: ReactiveCx,
    map: ActionMap,
    bridge: UiInputBridge,
    frames: u64,
    narrator: MenuNarrator,
}

impl UiDriver {
    /// Drives `tree`, and runs one frame so it is laid out and painted.
    pub fn new(tree: UiTree, cx: ReactiveCx) -> Self {
        let mut driver = Self {
            tree,
            cx,
            map: ActionMap::new(&ui_actions()),
            bridge: UiInputBridge::new(PLAYER),
            frames: 0,
            narrator: MenuNarrator::new(),
        };
        driver.step(&[]);
        driver
    }

    /// Frames run so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// One frame: the menu context follows whether the tree wants input, the action map takes
    /// `events`, the bridge turns the actions into UI input and the tree updates.
    pub fn step(&mut self, events: &[InputEvent]) -> Vec<UiCommand> {
        self.step_with(events, Vec::new())
    }

    fn step_with(&mut self, events: &[InputEvent], a11y: Vec<A11yRequest>) -> Vec<UiCommand> {
        self.bridge.sync(&mut self.map, self.tree.wants_input());
        self.map.sample(PLAYER, events, FRAME_DT);
        let mut input = self.bridge.frame(&self.map, FRAME_DT);
        input.a11y = a11y;
        self.frames += 1;
        self.tree.update(&mut self.cx, &input).commands
    }

    /// Runs one frame with a screen reader's request in its input, as a platform bridge
    /// delivers it (UI-12). Returns the commands the UI sent: the same a key or click makes.
    pub fn a11y(&mut self, request: A11yRequest) -> Vec<UiCommand> {
        self.step_with(&[], vec![request])
    }

    /// What menu narration says of the tree since the last call (UI-31); the first call says the
    /// screen that is open. Nothing is spoken.
    pub fn narrate(&mut self) -> Vec<Utterance> {
        self.narrator.update(&self.tree)
    }

    /// Presses and releases `key` over two frames. Returns the commands the UI sent.
    pub fn press(&mut self, key: UiKey) -> Vec<UiCommand> {
        let key = key.key_code();
        let mods = Modifiers {
            ctrl: false,
            shift: false,
            alt: false,
        };
        let mut commands = self.step(&[InputEvent::KeyDown { key, mods }]);
        commands.extend(self.step(&[InputEvent::KeyUp { key }]));
        commands
    }

    /// Focuses the first node matching `selector` (see [`UiTree::find`]) and runs a frame.
    /// `None` when nothing matches or the match cannot take focus.
    pub fn focus(&mut self, selector: &str) -> Option<UiNodeId> {
        let node = self
            .tree
            .find(selector)
            .into_iter()
            .find(|n| self.tree.focus(*n))?;
        self.step(&[]);
        Some(node)
    }

    /// Every node under the root, in tree order.
    pub fn dump(&self) -> Vec<UiNodeInfo> {
        let mut out = Vec::new();
        let focused = self.tree.focused();
        let mut stack: Vec<(UiNodeId, u32)> = self
            .tree
            .children(self.tree.root())
            .into_iter()
            .rev()
            .map(|n| (n, 1))
            .collect();
        while let Some((node, depth)) = stack.pop() {
            let Some(widget) = self.tree.widget(node) else {
                continue;
            };
            out.push(UiNodeInfo {
                node,
                depth,
                widget: widget.type_name(),
                id: self.tree.node_id(node).map(str::to_string),
                label: self.tree.label(node),
                value: widget.value(),
                checked: widget.checked(),
                rect: self.tree.layout_rect(node).unwrap_or_default(),
                focusable: widget.focusable(),
                focused: focused == Some(node),
                disabled: self.tree.is_disabled(node),
            });
            stack.extend(
                self.tree
                    .children(node)
                    .into_iter()
                    .rev()
                    .map(|c| (c, depth + 1)),
            );
        }
        out
    }

    /// The label or text of each node matching `selector` that has one.
    pub fn text(&self, selector: &str) -> Vec<(UiNodeId, String)> {
        self.tree
            .find(selector)
            .into_iter()
            .filter_map(|n| self.tree.label(n).map(|t| (n, t)))
            .collect()
    }
}
