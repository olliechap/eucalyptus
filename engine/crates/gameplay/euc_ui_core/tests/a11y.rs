//! The accessibility tree, its incremental updates and screen-reader requests (UI-12), with no
//! OS. The standard widgets are `euc_ui`'s, so these tests bring small ones of their own.

use std::any::Any;

use euc_ui_core::{
    A11yAction, A11yNodeId, A11yRange, A11yRequest, A11yRole, A11yTracker, A11yUpdate, Dir,
    EventResult, MeasureCx, Panel, PropValue, ReactiveCx, Rect, ScreenLayer, Size, StringTable,
    TextSource, UiAction, UiCommand, UiEvent, UiFrameInput, UiNodeId, UiRootDesc, UiTree, Widget,
};

struct Btn(TextSource);

impl Widget for Btn {
    fn type_name(&self) -> &'static str {
        "Button"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        cx.text_size(&self.0, max_width)
    }
    fn event(&mut self, ev: &UiEvent, _: Rect, _: f32) -> EventResult {
        match ev {
            UiEvent::Activate => EventResult::Activated,
            _ => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("label", PropValue::Text(t)) = (name, value) {
            self.0 = t;
            return true;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Button
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.0)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

struct Sld {
    value: f32,
    min: f32,
    max: f32,
    step: f32,
}

impl Sld {
    fn set(&mut self, v: f32) -> EventResult {
        let v = v.clamp(self.min, self.max);
        let v =
            (self.min + ((v - self.min) / self.step).round() * self.step).clamp(self.min, self.max);
        if v == self.value {
            return EventResult::Handled;
        }
        self.value = v;
        EventResult::Changed(PropValue::Float(v))
    }
}

impl Widget for Sld {
    fn type_name(&self) -> &'static str {
        "Slider"
    }
    fn measure(&self, _: &mut MeasureCx, _: Option<f32>) -> Size {
        Size { w: 100.0, h: 20.0 }
    }
    fn event(&mut self, ev: &UiEvent, _: Rect, _: f32) -> EventResult {
        match ev {
            UiEvent::Adjust(d) => self.set(self.value + self.step * *d as f32),
            UiEvent::SetValue(v) => self.set(*v),
            _ => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn role(&self) -> A11yRole {
        A11yRole::Slider
    }
    fn value(&self) -> Option<String> {
        Some(self.value.to_string())
    }
    fn range(&self) -> Option<A11yRange> {
        Some(A11yRange {
            value: f64::from(self.value),
            min: f64::from(self.min),
            max: f64::from(self.max),
            step: f64::from(self.step),
        })
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// An unlabelled image: decoration unless something names it.
struct Pic;

impl Widget for Pic {
    fn type_name(&self) -> &'static str {
        "Image"
    }
    fn measure(&self, _: &mut MeasureCx, _: Option<f32>) -> Size {
        Size { w: 16.0, h: 16.0 }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn raw(s: &str) -> TextSource {
    TextSource::Raw(s.into())
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx, input: &UiFrameInput) -> Vec<UiCommand> {
    ui.update(cx, input).commands
}

fn idle(ui: &mut UiTree, cx: &mut ReactiveCx) {
    frame(ui, cx, &UiFrameInput::default());
}

struct Menu {
    ui: UiTree,
    cx: ReactiveCx,
    panel: UiNodeId,
    play: UiNodeId,
    quit: UiNodeId,
    volume: UiNodeId,
}

/// A menu screen: a panel with two buttons and a slider.
fn menu() -> Menu {
    let mut ui = UiTree::new(UiRootDesc::default());
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(screen, Panel).unwrap();
    let play = ui.insert(panel, Btn(raw("Play"))).unwrap();
    let quit = ui.insert(panel, Btn(raw("Quit"))).unwrap();
    let volume = ui
        .insert(
            panel,
            Sld {
                value: 4.0,
                min: 0.0,
                max: 10.0,
                step: 2.0,
            },
        )
        .unwrap();
    let mut cx = ReactiveCx::new();
    idle(&mut ui, &mut cx);
    Menu {
        ui,
        cx,
        panel,
        play,
        quit,
        volume,
    }
}

fn request(ui: &UiTree, node: UiNodeId, action: A11yAction) -> UiFrameInput {
    UiFrameInput {
        a11y: vec![A11yRequest {
            target: ui.a11y_id(node),
            action,
        }],
        ..Default::default()
    }
}

fn act(ui: &mut UiTree, cx: &mut ReactiveCx, node: UiNodeId, action: A11yAction) -> Vec<UiCommand> {
    let input = request(ui, node, action);
    frame(ui, cx, &input)
}

fn ids(update: &A11yUpdate) -> Vec<A11yNodeId> {
    update.nodes.iter().map(|n| n.id).collect()
}

#[test]
fn a11y_ids_hold_across_frames_and_change_on_reuse() {
    let mut m = menu();
    let before = m.ui.accessibility_tree();
    idle(&mut m.ui, &mut m.cx);
    m.ui.navigate(Dir::Down);
    idle(&mut m.ui, &mut m.cx);
    assert_eq!(ids(&before), ids(&m.ui.accessibility_tree()));

    let old = m.ui.a11y_id(m.quit);
    m.ui.remove(m.quit);
    let again = m.ui.insert(m.panel, Btn(raw("Quit"))).unwrap();
    idle(&mut m.ui, &mut m.cx);
    assert_eq!(again.index, m.quit.index, "the slot is reused");
    assert_ne!(m.ui.a11y_id(again), old, "a reused slot gets a new id");
    assert_eq!(m.ui.a11y_node(old), None, "the old id is stale");
    assert_eq!(m.ui.a11y_node(m.ui.a11y_id(again)), Some(again));
    assert!(m.ui.accessibility_tree().node(old).is_none());
}

#[test]
fn a11y_tree_has_one_root_and_matching_children() {
    let mut m = menu();
    // A HUD under the menu and a world layer that is never read.
    let (_, hud) = m.ui.push_screen(ScreenLayer::Hud);
    m.ui.insert(hud, Btn(raw("Map"))).unwrap();
    let (_, world) = m.ui.push_screen(ScreenLayer::World);
    let nameplate = m.ui.insert(world, Btn(raw("Nameplate"))).unwrap();
    idle(&mut m.ui, &mut m.cx);
    let t = m.ui.accessibility_tree();
    assert!(t.full);
    assert_eq!(t.root, m.ui.a11y_id(m.ui.root()));
    let windows: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| n.role == A11yRole::Window)
        .collect();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].id, t.root);
    assert_eq!(t.nodes[0].id, t.root, "the root comes first");
    assert!(t.node(m.ui.a11y_id(nameplate)).is_none(), "no world layer");
    for (at, n) in t.nodes.iter().enumerate().skip(1) {
        let parents: Vec<usize> = t
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.children.contains(&n.id))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(parents.len(), 1, "{n:?} has one parent");
        assert!(parents[0] < at, "parents before children");
    }
    for n in &t.nodes {
        for c in &n.children {
            assert!(t.node(*c).is_some(), "every child is in the tree");
        }
    }
    let screens = &t.nodes[0].children;
    assert_eq!(screens.len(), 2, "the HUD and the menu");
    assert_eq!(t.focus, t.root, "nothing focused: the root");
}

#[test]
fn a11y_update_is_none_when_nothing_changed() {
    let mut m = menu();
    let mut tracker = A11yTracker::new();
    let first = tracker.update(&m.ui).expect("the first update");
    assert!(first.full);
    assert_eq!(first.nodes.len(), m.ui.accessibility_tree().nodes.len());
    assert_eq!(tracker.update(&m.ui), None);
    idle(&mut m.ui, &mut m.cx);
    idle(&mut m.ui, &mut m.cx);
    assert_eq!(tracker.update(&m.ui), None, "frames that change nothing");
    tracker.reset();
    assert!(tracker.update(&m.ui).expect("full after reset").full);
}

#[test]
fn a11y_update_sends_only_changed_nodes() {
    let mut m = menu();
    let mut tracker = A11yTracker::new();
    tracker.update(&m.ui);
    m.ui.set_prop(m.quit, "label", PropValue::Text(raw("Exit")));
    idle(&mut m.ui, &mut m.cx);
    let u = tracker.update(&m.ui).expect("a change");
    assert!(!u.full);
    assert_eq!(ids(&u), [m.ui.a11y_id(m.quit)]);
    assert_eq!(u.nodes[0].label, "Exit");

    // Focus alone: no node changes, the focus does.
    m.ui.focus(m.play);
    idle(&mut m.ui, &mut m.cx);
    let u = tracker.update(&m.ui).expect("a focus move");
    assert_eq!(u.focus, m.ui.a11y_id(m.play));

    // A removed node leaves its parent: the parent is sent, the node is not.
    m.ui.remove(m.quit);
    idle(&mut m.ui, &mut m.cx);
    let u = tracker.update(&m.ui).expect("a removal");
    assert!(u.node(m.ui.a11y_id(m.panel)).is_some());
    assert!(!u.node(m.ui.a11y_id(m.panel)).unwrap().children.is_empty());
    assert!(u.nodes.iter().all(|n| n.label != "Exit"));
}

#[test]
fn a11y_label_override_and_hidden_subtree() {
    let mut m = menu();
    let icon = m.ui.insert(m.panel, Pic).unwrap();
    idle(&mut m.ui, &mut m.cx);
    assert!(
        m.ui.accessibility_tree().node(m.ui.a11y_id(icon)).is_none(),
        "an unnamed image is decoration"
    );
    m.ui.set_a11y_label(icon, Some(TextSource::key("menu.health")));
    let t = m.ui.accessibility_tree();
    let node = t.node(m.ui.a11y_id(icon)).expect("a named image is read");
    assert_eq!(node.role, A11yRole::Image);
    assert_eq!(node.name, TextSource::key("menu.health").loc_key());
    m.ui.set_a11y_label(m.play, Some(raw("Start the game")));
    let t = m.ui.accessibility_tree();
    assert_eq!(
        t.node(m.ui.a11y_id(m.play)).unwrap().label,
        "Start the game"
    );

    let rev = m.ui.a11y_revision();
    m.ui.set_a11y_hidden(m.panel, true);
    assert!(m.ui.a11y_revision() > rev);
    let t = m.ui.accessibility_tree();
    for node in [m.panel, m.play, m.quit, m.volume, icon] {
        assert!(t.node(m.ui.a11y_id(node)).is_none());
    }
    // A hidden node takes no request either.
    let out = act(&mut m.ui, &mut m.cx, m.play, A11yAction::Activate);
    assert!(out.is_empty());
}

#[test]
fn a11y_requests_match_keys_and_clicks() {
    // Accept on the focused button.
    let mut keys = menu();
    let mut reader = menu();
    keys.ui.focus(keys.quit);
    let by_key = frame(
        &mut keys.ui,
        &mut keys.cx,
        &UiFrameInput {
            accept: true,
            ..Default::default()
        },
    );
    let by_reader = act(
        &mut reader.ui,
        &mut reader.cx,
        reader.quit,
        A11yAction::Activate,
    );
    assert_eq!(by_key.len(), 1);
    assert_eq!(by_key[0].action, UiAction::Activated);
    assert_eq!(by_key, by_reader);
    assert_eq!(
        reader.ui.focused(),
        Some(reader.quit),
        "as a click, it focuses"
    );

    // Right on the focused slider.
    keys.ui.focus(keys.volume);
    let by_key = frame(
        &mut keys.ui,
        &mut keys.cx,
        &UiFrameInput {
            navigate: Some(Dir::Right),
            ..Default::default()
        },
    );
    let by_reader = act(
        &mut reader.ui,
        &mut reader.cx,
        reader.volume,
        A11yAction::Adjust(1),
    );
    assert_eq!(by_key[0].action, UiAction::Changed(PropValue::Float(6.0)));
    assert_eq!(by_key, by_reader);

    // A click on the play button.
    let mut clicks = menu();
    let mut reader = menu();
    let (x, y) = clicks.ui.layout_rect(clicks.play).unwrap().center();
    let by_click = clicks.ui.click(x, y).into_iter().collect::<Vec<_>>();
    let by_reader = act(
        &mut reader.ui,
        &mut reader.cx,
        reader.play,
        A11yAction::Activate,
    );
    assert_eq!(by_click.len(), 1);
    assert_eq!(by_click, by_reader);
}

#[test]
fn a11y_set_value_clamps_and_snaps() {
    let mut m = menu();
    let set = |m: &mut Menu, v: f64| {
        let input = request(&m.ui, m.volume, A11yAction::SetValue(v));
        frame(&mut m.ui, &mut m.cx, &input)
    };
    assert_eq!(
        set(&mut m, 5.1)[0].action,
        UiAction::Changed(PropValue::Float(6.0))
    );
    assert_eq!(
        set(&mut m, 99.0)[0].action,
        UiAction::Changed(PropValue::Float(10.0))
    );
    assert_eq!(
        set(&mut m, -3.0)[0].action,
        UiAction::Changed(PropValue::Float(0.0))
    );
    assert!(set(&mut m, f64::NAN).is_empty());
    assert_eq!(m.ui.focused(), Some(m.volume));
    let t = m.ui.accessibility_tree();
    assert_eq!(
        t.node(m.ui.a11y_id(m.volume)).unwrap().range.unwrap().value,
        0.0
    );
    // A button takes no value.
    assert!(set_on(&mut m, A11yAction::SetValue(1.0)).is_empty());
}

fn set_on(m: &mut Menu, action: A11yAction) -> Vec<UiCommand> {
    let input = request(&m.ui, m.play, action);
    frame(&mut m.ui, &mut m.cx, &input)
}

#[test]
fn a11y_requests_outside_scope_are_ignored() {
    let mut m = menu();
    // A stale id.
    let stale = A11yRequest {
        target: A11yNodeId(u64::MAX),
        action: A11yAction::Activate,
    };
    let input = UiFrameInput {
        a11y: vec![stale],
        ..Default::default()
    };
    assert!(frame(&mut m.ui, &mut m.cx, &input).is_empty());
    // A disabled button.
    m.ui.set_disabled(m.quit, true);
    assert!(act(&mut m.ui, &mut m.cx, m.quit, A11yAction::Activate).is_empty());
    m.ui.set_disabled(m.quit, false);

    // A HUD button while the menu is open, and its focus at any time.
    let (_, hud) = m.ui.push_screen(ScreenLayer::Hud);
    let map = m.ui.insert(hud, Btn(raw("Map"))).unwrap();
    idle(&mut m.ui, &mut m.cx);
    assert!(act(&mut m.ui, &mut m.cx, map, A11yAction::Activate).is_empty());

    // The menu under a modal is covered.
    let (modal, dialog) = m.ui.push_screen(ScreenLayer::Modal);
    let ok = m.ui.insert(dialog, Btn(raw("OK"))).unwrap();
    idle(&mut m.ui, &mut m.cx);
    assert!(act(&mut m.ui, &mut m.cx, m.play, A11yAction::Activate).is_empty());
    assert!(act(&mut m.ui, &mut m.cx, m.play, A11yAction::Focus).is_empty());
    assert_ne!(m.ui.focused(), Some(m.play));
    let t = m.ui.accessibility_tree();
    let dialog_node = t.node(m.ui.a11y_id(dialog)).unwrap();
    assert!(dialog_node.modal && dialog_node.role == A11yRole::Screen);
    assert!(t.node(m.ui.a11y_id(m.play)).unwrap().actions.is_empty());
    assert_eq!(act(&mut m.ui, &mut m.cx, ok, A11yAction::Activate).len(), 1);

    // With the menu and modal closed, the HUD button takes a press but never focus (UI-21).
    m.ui.pop_screen(modal);
    m.ui.back();
    idle(&mut m.ui, &mut m.cx);
    assert!(!m.ui.wants_input());
    act(&mut m.ui, &mut m.cx, map, A11yAction::Focus);
    assert_eq!(m.ui.focused(), None);
    let out = act(&mut m.ui, &mut m.cx, map, A11yAction::Activate);
    assert_eq!(out.len(), 1);
    assert_eq!(m.ui.focused(), None);
}

#[test]
fn a11y_locale_switch_renames_nodes() {
    let mut ui = UiTree::new(UiRootDesc::default());
    let mut en = StringTable::new("en");
    en.insert("menu.play", "Play").unwrap();
    let mut fr = StringTable::new("fr");
    fr.insert("menu.play", "Jouer").unwrap();
    ui.strings_mut().add(en);
    ui.strings_mut().add(fr);
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let play = ui
        .insert(screen, Btn(TextSource::key("menu.play")))
        .unwrap();
    let mut cx = ReactiveCx::new();
    idle(&mut ui, &mut cx);
    let mut tracker = A11yTracker::new();
    let first = tracker.update(&ui).unwrap();
    assert_eq!(first.language, "en");
    assert_eq!(first.node(ui.a11y_id(play)).unwrap().label, "Play");
    ui.strings_mut().set_locale("fr").unwrap();
    idle(&mut ui, &mut cx);
    let u = tracker.update(&ui).expect("renamed");
    assert!(!u.full);
    assert_eq!(u.language, "fr");
    assert_eq!(u.node(ui.a11y_id(play)).unwrap().label, "Jouer");
    assert!(u.node(u.root).is_some(), "the root carries the language");
}
