//! The accessibility tree a screen reader reads, and the bridge that hands it to the OS (UI-12).
//!
//! The tree is plain data and needs no feature: the UI builds it ([`A11yUpdate`], from
//! `euc_ui_core`'s `UiTree::accessibility_tree` and `A11yTracker`), tests and agents read it with
//! no OS, and requests from assistive technology come back as [`A11yRequest`]s that the UI applies
//! as frame input.
//!
//! [`ScreenReaderBridge`] (feature `window`) mirrors the tree to the OS through AccessKit with the
//! `accessibility` feature, on Windows (UI Automation), macOS (NSAccessibility) and Linux (AT-SPI
//! over D-Bus, UI-28). Elsewhere, and without the feature, it is the same type and does nothing,
//! so callers carry no `cfg`. The browser waits on UI-29. [`to_accesskit`] and
//! [`request_from_accesskit`] build on every target with the feature.
//!
//! On Linux the adapter runs AccessKit's own D-Bus threads (`async-io`), which sleep while no
//! screen reader is in use. They are the one exception to "no async runtime in a client"
//! (reviews/ui28-ruling.md), so nothing else may use them. With no session bus the adapter stops
//! by itself and the bridge stays inactive.

/// A node's identity in the accessibility tree. It holds for the node's life; a reused slot gets
/// a new one (the UI's node generation is the high half, its slot the low half).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct A11yNodeId(pub u64);

/// What a node is, for a screen reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum A11yRole {
    /// The tree's root, the window. Only the root has it.
    Window,
    /// A screen: a pane, or a dialog when it is modal.
    Screen,
    Group,
    Text,
    Button,
    CheckBox,
    Slider,
    /// One of several options, stepped left and right (a carousel, no drop-down).
    ComboBox,
    List,
    ProgressBar,
    Image,
    TextField,
}

/// A node's bounds, in the window's physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl A11yRect {
    /// True when the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// A numeric value and its range: a slider's or a meter's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yRange {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// The step between values; 0 when the value is continuous.
    pub step: f64,
}

/// How a screen reader announces changes to a node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum A11yLive {
    /// Changes are not announced.
    #[default]
    Off,
    /// Changes are announced when the reader is idle (toasts, subtitles).
    Polite,
    /// Changes interrupt what the reader is saying.
    Assertive,
}

/// The actions a node takes from assistive technology: a set of flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct A11yActions(pub u8);

impl A11yActions {
    pub const NONE: A11yActions = A11yActions(0);
    pub const FOCUS: A11yActions = A11yActions(1);
    pub const ACTIVATE: A11yActions = A11yActions(1 << 1);
    pub const INCREMENT: A11yActions = A11yActions(1 << 2);
    pub const DECREMENT: A11yActions = A11yActions(1 << 3);
    pub const SET_VALUE: A11yActions = A11yActions(1 << 4);
    pub const SCROLL_INTO_VIEW: A11yActions = A11yActions(1 << 5);

    /// True when every action of `other` is in the set.
    pub fn contains(self, other: A11yActions) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: A11yActions) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for A11yActions {
    type Output = A11yActions;
    fn bitor(self, rhs: A11yActions) -> A11yActions {
        A11yActions(self.0 | rhs.0)
    }
}

/// One node of the accessibility tree. Relations are parent and children only: tree order is
/// reading order. Focus is [`A11yUpdate::focus`].
#[derive(Clone, Debug, PartialEq)]
pub struct AccessibilityNode {
    pub id: A11yNodeId,
    pub role: A11yRole,
    /// The localised name's key, when there is one.
    pub name: Option<euc_reflect::LocKey>,
    /// The name in the current locale.
    pub label: String,
    pub value: Option<String>,
    pub range: Option<A11yRange>,
    pub checked: Option<bool>,
    pub disabled: bool,
    /// A modal screen: a dialog that keeps focus until it closes.
    pub modal: bool,
    pub live: A11yLive,
    /// The node's text is already heard (a subtitle), so menu narration leaves it out (UI-31).
    /// Screen readers are not affected.
    pub spoken: bool,
    pub bounds: A11yRect,
    pub actions: A11yActions,
    pub children: Vec<A11yNodeId>,
}

/// What a screen reader asks a node to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum A11yAction {
    Focus,
    /// Press it, as accept or a click does.
    Activate,
    /// Step the value: +1 up or right, -1 down or left.
    Adjust(i32),
    /// Set a numeric value, clamped and snapped by the widget.
    SetValue(f64),
    ScrollIntoView,
}

/// One request from assistive technology, applied by the UI as frame input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct A11yRequest {
    pub target: A11yNodeId,
    pub action: A11yAction,
}

/// A change to the accessibility tree: the whole tree (`full`), or the nodes that changed since
/// the last update. A node removed from the tree drops out by leaving its parent's children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct A11yUpdate {
    pub root: A11yNodeId,
    /// The focused node, or the root when nothing has focus.
    pub focus: A11yNodeId,
    /// The UI's locale, as a language tag.
    pub language: String,
    /// New and changed nodes, parents before children.
    pub nodes: Vec<AccessibilityNode>,
    pub full: bool,
}

impl A11yUpdate {
    /// The node with `id`, when this update holds it.
    pub fn node(&self, id: A11yNodeId) -> Option<&AccessibilityNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

#[cfg(feature = "accessibility")]
pub use accesskit_glue::{request_from_accesskit, to_accesskit, TOOLKIT_NAME};

#[cfg(feature = "accessibility")]
mod accesskit_glue {
    use super::*;
    use accesskit::{
        Action, ActionData, ActionRequest, Live, Node, NodeId, Rect, Role, Toggled, TreeId,
        TreeInfo, TreeUpdate,
    };

    /// The toolkit name a screen reader sees.
    pub const TOOLKIT_NAME: &str = "Eucalyptus";

    /// The AccessKit role of a node (the "role mapping" table of the ui-runtime spec).
    fn role(node: &AccessibilityNode) -> Role {
        match node.role {
            A11yRole::Window => Role::Window,
            A11yRole::Screen if node.modal => Role::Dialog,
            A11yRole::Screen => Role::Pane,
            A11yRole::Group => Role::GenericContainer,
            A11yRole::Text => Role::Label,
            A11yRole::Button => Role::Button,
            A11yRole::CheckBox => Role::CheckBox,
            A11yRole::Slider => Role::Slider,
            A11yRole::ComboBox => Role::SpinButton,
            A11yRole::List => Role::List,
            A11yRole::ProgressBar => Role::ProgressIndicator,
            A11yRole::Image => Role::Image,
            A11yRole::TextField => Role::TextInput,
        }
    }

    fn node(n: &AccessibilityNode, update: &A11yUpdate, title: &str) -> Node {
        let mut out = Node::new(role(n));
        // AccessKit names static text (`Role::Label`) by its value and ignores its label.
        let text = n.role == A11yRole::Text && !n.label.is_empty();
        if !n.label.is_empty() && !text {
            out.set_label(n.label.as_str());
        } else if n.id == update.root && !title.is_empty() {
            out.set_label(title);
        }
        if n.id == update.root && !update.language.is_empty() {
            out.set_language(update.language.as_str());
        }
        match &n.value {
            Some(value) if text => out.set_value(format!("{} {value}", n.label)),
            Some(value) => out.set_value(value.as_str()),
            None if text => out.set_value(n.label.as_str()),
            None => {}
        }
        if let Some(r) = n.range {
            out.set_numeric_value(r.value);
            out.set_min_numeric_value(r.min);
            out.set_max_numeric_value(r.max);
            if r.step > 0.0 {
                out.set_numeric_value_step(r.step);
            }
        }
        if let Some(checked) = n.checked {
            out.set_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            });
        }
        if n.disabled {
            out.set_disabled();
        }
        if n.modal {
            out.set_modal();
        }
        match n.live {
            A11yLive::Off => {}
            A11yLive::Polite => out.set_live(Live::Polite),
            A11yLive::Assertive => out.set_live(Live::Assertive),
        }
        let b = n.bounds;
        out.set_bounds(Rect {
            x0: f64::from(b.x),
            y0: f64::from(b.y),
            x1: f64::from(b.x + b.w.max(0.0)),
            y1: f64::from(b.y + b.h.max(0.0)),
        });
        let actions = [
            (A11yActions::FOCUS, Action::Focus),
            (A11yActions::ACTIVATE, Action::Click),
            (A11yActions::INCREMENT, Action::Increment),
            (A11yActions::DECREMENT, Action::Decrement),
            (A11yActions::SET_VALUE, Action::SetValue),
            (A11yActions::SCROLL_INTO_VIEW, Action::ScrollIntoView),
        ];
        for (flag, action) in actions {
            if n.actions.contains(flag) {
                out.add_action(action);
            }
        }
        if !n.children.is_empty() {
            out.set_children(n.children.iter().map(|c| NodeId(c.0)).collect::<Vec<_>>());
        }
        out
    }

    /// The AccessKit update of `update`. `title` names the root (the window) when the UI gave
    /// it no label. A full update carries the tree's root and toolkit.
    pub fn to_accesskit(update: &A11yUpdate, title: &str) -> TreeUpdate {
        TreeUpdate {
            nodes: update
                .nodes
                .iter()
                .map(|n| (NodeId(n.id.0), node(n, update, title)))
                .collect(),
            tree: update.full.then(|| TreeInfo {
                root: NodeId(update.root.0),
                toolkit_name: Some(TOOLKIT_NAME.to_string()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            tree_id: TreeId::ROOT,
            focus: NodeId(update.focus.0),
        }
    }

    /// The UI request an AccessKit action asks for: click, focus, increment, decrement, a
    /// numeric set-value and scroll-into-view. Anything else (text editing, scrolling by
    /// units, custom actions, a subtree's node) is `None`.
    pub fn request_from_accesskit(request: &ActionRequest) -> Option<A11yRequest> {
        if request.target_tree != TreeId::ROOT {
            return None;
        }
        let action = match (request.action, &request.data) {
            (Action::Click, _) => A11yAction::Activate,
            (Action::Focus, _) => A11yAction::Focus,
            (Action::Increment, _) => A11yAction::Adjust(1),
            (Action::Decrement, _) => A11yAction::Adjust(-1),
            (Action::SetValue, Some(ActionData::NumericValue(v))) if v.is_finite() => {
                A11yAction::SetValue(*v)
            }
            (Action::ScrollIntoView, _) => A11yAction::ScrollIntoView,
            _ => return None,
        };
        Some(A11yRequest {
            target: A11yNodeId(request.target_node.0),
            action,
        })
    }
}

#[cfg(feature = "window")]
pub use bridge::ScreenReaderBridge;

#[cfg(feature = "window")]
mod bridge {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use winit::event::WindowEvent;
    use winit::event_loop::ActiveEventLoop;
    use winit::window::Window;

    use super::{A11yRequest, A11yUpdate};

    /// What the OS's handlers share with the bridge: they may run on another thread.
    #[derive(Default)]
    struct Shared {
        /// An assistive technology is connected.
        active: AtomicBool,
        /// It asked for the whole tree.
        wants_full: AtomicBool,
        requests: Mutex<Vec<A11yRequest>>,
    }

    /// Mirrors the UI's accessibility tree to the OS's screen readers, and queues their requests
    /// for the UI. Windows, macOS and Linux with the `accessibility` feature; elsewhere it does
    /// nothing (`is_active` stays false).
    ///
    /// AccessKit needs the bridge made before the window is first shown: open the window with
    /// `with_visible(false)`, make the bridge, then show it. Make one for the window's life: on
    /// Linux AccessKit does not free an adapter that is dropped (AccessKit#877).
    pub struct ScreenReaderBridge {
        shared: Arc<Shared>,
        title: String,
        #[cfg(all(
            feature = "accessibility",
            any(target_os = "windows", target_os = "macos", target_os = "linux")
        ))]
        adapter: Option<accesskit_winit::Adapter>,
    }

    impl std::fmt::Debug for ScreenReaderBridge {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("ScreenReaderBridge")
                .field("title", &self.title)
                .field("active", &self.is_active())
                .finish()
        }
    }

    impl Default for ScreenReaderBridge {
        fn default() -> Self {
            Self::inactive()
        }
    }

    impl ScreenReaderBridge {
        /// Whether this build reaches a screen reader: Windows, macOS and Linux with the
        /// `accessibility` feature. Elsewhere [`ScreenReaderBridge::new`] makes a bridge that
        /// does nothing.
        pub const SUPPORTED: bool = cfg!(all(
            feature = "accessibility",
            any(
                target_os = "windows",
                target_os = "macos",
                target_os = "linux"
            )
        ));

        /// A bridge to `window`'s screen readers, named `title`. The window must not have been
        /// shown yet.
        pub fn new(event_loop: &ActiveEventLoop, window: &Window, title: &str) -> Self {
            let shared = Arc::new(Shared::default());
            #[cfg(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            ))]
            let adapter = Some(accesskit_winit::Adapter::with_direct_handlers(
                event_loop,
                window,
                handlers::Activation(Arc::clone(&shared)),
                handlers::Actions(Arc::clone(&shared)),
                handlers::Deactivation(Arc::clone(&shared)),
            ));
            #[cfg(not(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            )))]
            let _ = (event_loop, window);
            Self {
                shared,
                title: title.to_string(),
                #[cfg(all(
                    feature = "accessibility",
                    any(target_os = "windows", target_os = "macos", target_os = "linux")
                ))]
                adapter,
            }
        }

        /// A bridge to nothing: for a client with `ui.screen_reader` off, offscreen or headless.
        pub fn inactive() -> Self {
            Self {
                shared: Arc::new(Shared::default()),
                title: String::new(),
                #[cfg(all(
                    feature = "accessibility",
                    any(target_os = "windows", target_os = "macos", target_os = "linux")
                ))]
                adapter: None,
            }
        }

        /// Passes a window event to the adapter (focus and size changes). Call it with every
        /// event, before handling it.
        pub fn window_event(&mut self, window: &Window, event: &WindowEvent) {
            #[cfg(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            ))]
            if let Some(adapter) = &mut self.adapter {
                adapter.process_event(window, event);
            }
            #[cfg(not(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            )))]
            let _ = (window, event);
        }

        /// True while an assistive technology is connected: only then is the tree built.
        pub fn is_active(&self) -> bool {
            self.shared.active.load(Ordering::Acquire)
        }

        /// True once after an assistive technology asked for the whole tree: the next update
        /// must be full (`A11yTracker::reset`).
        pub fn take_full_request(&self) -> bool {
            self.shared.wants_full.swap(false, Ordering::AcqRel)
        }

        /// Sends a tree update to the OS, when an assistive technology is connected.
        pub fn update(&mut self, update: A11yUpdate) {
            #[cfg(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            ))]
            if let Some(adapter) = &mut self.adapter {
                let title = &self.title;
                adapter.update_if_active(|| super::to_accesskit(&update, title));
            }
            #[cfg(not(all(
                feature = "accessibility",
                any(target_os = "windows", target_os = "macos", target_os = "linux")
            )))]
            let _ = update;
        }

        /// Moves the requests that arrived since the last call into `out`, in arrival order.
        pub fn take_requests(&mut self, out: &mut Vec<A11yRequest>) {
            if let Ok(mut queue) = self.shared.requests.lock() {
                out.append(&mut queue);
            }
        }
    }

    /// AccessKit's handlers. They run on the thread the OS calls them on, so they only flip
    /// flags and queue requests; the UI applies them on its next frame.
    #[cfg(all(
        feature = "accessibility",
        any(target_os = "windows", target_os = "macos", target_os = "linux")
    ))]
    mod handlers {
        use std::sync::atomic::Ordering;
        use std::sync::Arc;

        use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler};

        use super::Shared;

        pub struct Activation(pub Arc<Shared>);
        pub struct Actions(pub Arc<Shared>);
        pub struct Deactivation(pub Arc<Shared>);

        impl ActivationHandler for Activation {
            fn request_initial_tree(&mut self) -> Option<accesskit::TreeUpdate> {
                // The tree is the UI's, built on its own thread: the next frame sends it whole.
                self.0.wants_full.store(true, Ordering::Release);
                self.0.active.store(true, Ordering::Release);
                None
            }
        }

        impl ActionHandler for Actions {
            fn do_action(&mut self, request: ActionRequest) {
                if let Some(request) = super::super::request_from_accesskit(&request)
                    && let Ok(mut queue) = self.0.requests.lock()
                {
                    queue.push(request);
                }
            }
        }

        impl DeactivationHandler for Deactivation {
            fn deactivate_accessibility(&mut self) {
                self.0.active.store(false, Ordering::Release);
            }
        }
    }
}
