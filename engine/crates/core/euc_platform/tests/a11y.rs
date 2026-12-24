//! The AccessKit conversions (UI-12), on every target: updates fed to AccessKit's own tree,
//! which panics on a malformed one, and requests converted back.

use accesskit::{Action, ActionData, ActionRequest, NodeId, Role, Toggled, TreeId};
use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};
use euc_platform::a11y::{
    request_from_accesskit, to_accesskit, A11yAction, A11yActions, A11yLive, A11yNodeId, A11yRange,
    A11yRect, A11yRequest, A11yRole, A11yUpdate, AccessibilityNode, TOOLKIT_NAME,
};

fn node(id: u64, role: A11yRole, label: &str, children: &[u64]) -> AccessibilityNode {
    AccessibilityNode {
        id: A11yNodeId(id),
        role,
        name: None,
        label: label.to_string(),
        value: None,
        range: None,
        checked: None,
        disabled: false,
        modal: false,
        live: A11yLive::Off,
        spoken: false,
        bounds: A11yRect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 30.0,
        },
        actions: A11yActions::NONE,
        children: children.iter().map(|c| A11yNodeId(*c)).collect(),
    }
}

/// A window with a menu screen holding a button, a toggle and a slider, and a modal dialog.
fn menu() -> A11yUpdate {
    let mut button = node(3, A11yRole::Button, "Play", &[]);
    button.actions = A11yActions::FOCUS | A11yActions::ACTIVATE;
    let mut toggle = node(4, A11yRole::CheckBox, "Subtitles", &[]);
    toggle.checked = Some(true);
    let mut slider = node(5, A11yRole::Slider, "Volume", &[]);
    slider.range = Some(A11yRange {
        value: 4.0,
        min: 0.0,
        max: 10.0,
        step: 2.0,
    });
    slider.value = Some("4".into());
    slider.actions = A11yActions::FOCUS
        | A11yActions::INCREMENT
        | A11yActions::DECREMENT
        | A11yActions::SET_VALUE;
    let mut dialog = node(6, A11yRole::Screen, "", &[7]);
    dialog.modal = true;
    let mut toast = node(7, A11yRole::Text, "Saved", &[]);
    toast.live = A11yLive::Polite;
    A11yUpdate {
        root: A11yNodeId(1),
        focus: A11yNodeId(3),
        language: "en".into(),
        nodes: vec![
            node(1, A11yRole::Window, "", &[2, 6]),
            node(2, A11yRole::Screen, "", &[3, 4, 5]),
            button,
            toggle,
            slider,
            dialog,
            toast,
        ],
        full: true,
    }
}

struct Changes(Vec<String>);

impl TreeChangeHandler for Changes {
    fn node_added(&mut self, node: &NodeRef) {
        self.0.push(format!("added {:?}", node.locate().0));
    }
    fn node_updated(&mut self, _: &NodeRef, new: &NodeRef) {
        self.0.push(format!("updated {:?}", new.locate().0));
    }
    fn focus_moved(&mut self, _: Option<&NodeRef>, new: Option<&NodeRef>) {
        self.0
            .push(format!("focus {:?}", new.map(|n| n.locate().0)));
    }
    fn node_removed(&mut self, node: &NodeRef) {
        self.0.push(format!("removed {:?}", node.locate().0));
    }
}

fn find<'a>(tree: &'a Tree, id: u64) -> Option<NodeRef<'a>> {
    let mut stack = vec![tree.state().root()];
    while let Some(n) = stack.pop() {
        if n.locate().0 == NodeId(id) {
            return Some(n);
        }
        stack.extend(n.children());
    }
    None
}

#[test]
fn updates_build_a_valid_accesskit_tree() {
    let update = to_accesskit(&menu(), "Sample game");
    let info = update.tree.clone().expect("a full update carries the tree");
    assert_eq!(info.root, NodeId(1));
    assert_eq!(info.toolkit_name.as_deref(), Some(TOOLKIT_NAME));
    let tree = Tree::new(update, true);
    let state = tree.state();
    let root = state.root();
    assert_eq!(root.role(), Role::Window);
    assert_eq!(
        root.label().as_deref(),
        Some("Sample game"),
        "the title names the window"
    );
    assert_eq!(root.data().language(), Some("en"));
    assert_eq!(state.focus().map(|n| n.locate().0), Some(NodeId(3)));

    let pane = find(&tree, 2).unwrap();
    assert_eq!(pane.role(), Role::Pane);
    let button = find(&tree, 3).unwrap();
    assert_eq!(button.role(), Role::Button);
    assert_eq!(button.label().as_deref(), Some("Play"));
    assert!(button.data().supports_action(Action::Click));
    assert!(button.data().supports_action(Action::Focus));
    assert!(!button.data().supports_action(Action::Increment));
    let bounds = button.data().bounds().unwrap();
    assert_eq!(
        (bounds.x0, bounds.y0, bounds.x1, bounds.y1),
        (10.0, 20.0, 110.0, 50.0)
    );
    assert_eq!(find(&tree, 4).unwrap().toggled(), Some(Toggled::True));
    let slider = find(&tree, 5).unwrap();
    assert_eq!(slider.role(), Role::Slider);
    assert_eq!(slider.numeric_value(), Some(4.0));
    assert_eq!(slider.data().min_numeric_value(), Some(0.0));
    assert_eq!(slider.data().max_numeric_value(), Some(10.0));
    assert_eq!(slider.numeric_value_step(), Some(2.0));
    assert!(slider.data().supports_action(Action::SetValue));
    let dialog = find(&tree, 6).unwrap();
    assert_eq!(dialog.role(), Role::Dialog);
    assert!(dialog.is_modal());
    let toast = find(&tree, 7).unwrap();
    assert_eq!(toast.data().live(), Some(accesskit::Live::Polite));
    assert_eq!(
        toast.data().value(),
        Some("Saved"),
        "AccessKit names static text by its value"
    );
    assert!(toast.label_comes_from_value());
}

/// What the platform adapters read and announce for a text node is its value: AccessKit's
/// `Role::Label` takes its name from there, not from its label.
#[test]
fn text_has_a_name_an_adapter_reads() {
    let full = menu();
    let mut tree = Tree::new(to_accesskit(&full, "Sample game"), true);
    let toast = find(&tree, 7).unwrap();
    assert_eq!(toast.role(), Role::Label);
    assert!(toast.label_comes_from_value());
    assert_eq!(toast.value().as_deref(), Some("Saved"));

    // A live text that changes carries its new words.
    let mut changed = full.node(A11yNodeId(7)).unwrap().clone();
    changed.label = "Checkpoint reached".into();
    let partial = A11yUpdate {
        nodes: vec![changed],
        full: false,
        ..full.clone()
    };
    tree.update_and_process_changes(
        to_accesskit(&partial, "Sample game"),
        &mut Changes(Vec::new()),
    );
    let toast = find(&tree, 7).unwrap();
    assert_eq!(toast.value().as_deref(), Some("Checkpoint reached"));
}

#[test]
fn partial_updates_apply() {
    let full = menu();
    let mut tree = Tree::new(to_accesskit(&full, "Sample game"), true);

    // A renamed button and a focus move.
    let mut renamed = full.node(A11yNodeId(3)).unwrap().clone();
    renamed.label = "Continue".into();
    let partial = A11yUpdate {
        focus: A11yNodeId(5),
        nodes: vec![renamed],
        full: false,
        ..full.clone()
    };
    let update = to_accesskit(&partial, "Sample game");
    assert!(
        update.tree.is_none(),
        "a partial update leaves the tree's info"
    );
    let mut changes = Changes(Vec::new());
    tree.update_and_process_changes(update, &mut changes);
    assert_eq!(find(&tree, 3).unwrap().label().as_deref(), Some("Continue"));
    assert_eq!(tree.state().focus().map(|n| n.locate().0), Some(NodeId(5)));
    assert!(
        changes.0.iter().any(|c| c == "updated #3"),
        "{:?}",
        changes.0
    );

    // The dialog closes: it drops out by leaving the window's children.
    let mut window = full.node(A11yNodeId(1)).unwrap().clone();
    window.children.retain(|c| *c != A11yNodeId(6));
    let closed = A11yUpdate {
        focus: A11yNodeId(5),
        nodes: vec![window],
        full: false,
        ..full.clone()
    };
    let mut changes = Changes(Vec::new());
    tree.update_and_process_changes(to_accesskit(&closed, "Sample game"), &mut changes);
    assert!(find(&tree, 6).is_none());
    assert!(find(&tree, 7).is_none());
    assert!(
        changes.0.iter().any(|c| c == "removed #6"),
        "{:?}",
        changes.0
    );

    // A new node arrives with its parent.
    let mut screen = full.node(A11yNodeId(2)).unwrap().clone();
    screen.children.push(A11yNodeId(8));
    let added = A11yUpdate {
        focus: A11yNodeId(8),
        nodes: vec![screen, node(8, A11yRole::Button, "Quit", &[])],
        full: false,
        ..full
    };
    tree.update_and_process_changes(to_accesskit(&added, ""), &mut Changes(Vec::new()));
    assert_eq!(find(&tree, 8).unwrap().label().as_deref(), Some("Quit"));
}

fn request(action: Action, data: Option<ActionData>) -> ActionRequest {
    ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: NodeId(42),
        data,
    }
}

#[test]
fn requests_convert_from_accesskit() {
    let target = A11yNodeId(42);
    let cases = [
        (request(Action::Click, None), Some(A11yAction::Activate)),
        (request(Action::Focus, None), Some(A11yAction::Focus)),
        (
            request(Action::Increment, None),
            Some(A11yAction::Adjust(1)),
        ),
        (
            request(Action::Decrement, None),
            Some(A11yAction::Adjust(-1)),
        ),
        (
            request(Action::SetValue, Some(ActionData::NumericValue(7.5))),
            Some(A11yAction::SetValue(7.5)),
        ),
        (
            request(Action::ScrollIntoView, None),
            Some(A11yAction::ScrollIntoView),
        ),
        (
            request(Action::SetValue, Some(ActionData::Value("7".into()))),
            None,
        ),
        (
            request(Action::SetValue, Some(ActionData::NumericValue(f64::NAN))),
            None,
        ),
        (request(Action::ReplaceSelectedText, None), None),
        (request(Action::ScrollDown, None), None),
        (request(Action::ShowContextMenu, None), None),
    ];
    for (req, want) in cases {
        assert_eq!(
            request_from_accesskit(&req),
            want.map(|action| A11yRequest { target, action }),
            "{req:?}"
        );
    }
}
