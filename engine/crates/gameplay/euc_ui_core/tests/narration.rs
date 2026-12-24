//! What menu narration says (UI-31), utterance by utterance, with no voice and no OS.

use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use euc_ui_core::{
    A11yLive, A11yRange, A11yRole, LocKey, MeasureCx, MenuNarrator, PropValue, PseudoLoc,
    ReactiveCx, ScreenLayer, Size, StringTable, TextSource, UiFrameInput, UiNodeId, UiRootDesc,
    UiTree, Utterance, Widget,
};

/// A widget that is whatever a test needs. `label`, `value` and `checked` are properties.
#[derive(Default)]
struct Stub {
    role: Option<A11yRole>,
    label: Option<TextSource>,
    value: Option<String>,
    range: Option<A11yRange>,
    checked: Option<bool>,
    live: A11yLive,
    spoken: bool,
    /// Counts the reads of the accessibility tree.
    reads: Option<Arc<AtomicUsize>>,
}

impl Widget for Stub {
    fn type_name(&self) -> &'static str {
        "Stub"
    }
    fn measure(&self, _: &mut MeasureCx, _: Option<f32>) -> Size {
        Size { w: 40.0, h: 10.0 }
    }
    fn focusable(&self) -> bool {
        self.live == A11yLive::Off && self.role != Some(A11yRole::Text)
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("label", PropValue::Text(t)) => self.label = Some(t),
            ("value", PropValue::Text(TextSource::Raw(t))) => self.value = Some(t),
            ("checked", PropValue::Bool(on)) => self.checked = Some(on),
            _ => return false,
        }
        true
    }
    fn role(&self) -> A11yRole {
        self.role.unwrap_or(A11yRole::Button)
    }
    fn label(&self) -> Option<&TextSource> {
        self.label.as_ref()
    }
    fn value(&self) -> Option<String> {
        self.value.clone()
    }
    fn range(&self) -> Option<A11yRange> {
        self.range
    }
    fn checked(&self) -> Option<bool> {
        self.checked
    }
    fn live(&self) -> A11yLive {
        if let Some(reads) = &self.reads {
            reads.fetch_add(1, Ordering::Relaxed);
        }
        self.live
    }
    fn spoken(&self) -> bool {
        self.spoken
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

fn widget(role: A11yRole, label: &str) -> Stub {
    Stub {
        role: Some(role),
        label: Some(raw(label)),
        ..Stub::default()
    }
}

struct Rig {
    ui: UiTree,
    cx: ReactiveCx,
    narrator: MenuNarrator,
}

impl Rig {
    fn new() -> Self {
        Self {
            ui: UiTree::new(UiRootDesc::default()),
            cx: ReactiveCx::new(),
            narrator: MenuNarrator::new(),
        }
    }

    fn screen(&mut self, layer: ScreenLayer, name: &str) -> UiNodeId {
        let (_, screen) = self.ui.push_screen(layer);
        self.ui.set_a11y_label(screen, Some(raw(name)));
        screen
    }

    fn add(&mut self, parent: UiNodeId, w: Stub) -> UiNodeId {
        self.ui.insert(parent, w).unwrap()
    }

    fn set(&mut self, node: UiNodeId, prop: &str, value: PropValue) {
        self.ui.set_prop(node, prop, value);
    }

    /// One frame, and what narration says after it.
    fn hear(&mut self) -> Vec<Utterance> {
        self.ui.update(&mut self.cx, &UiFrameInput::default());
        self.narrator.update(&self.ui)
    }

    fn focus(&mut self, node: UiNodeId) -> Vec<Utterance> {
        assert!(self.ui.focus(node));
        self.hear()
    }
}

/// Interrupts, in a tree with no string tables (so no language).
fn now(text: &str) -> Utterance {
    Utterance {
        text: text.into(),
        language: String::new(),
        interrupt: true,
    }
}

/// Waits its turn.
fn then(text: &str) -> Utterance {
    Utterance {
        interrupt: false,
        ..now(text)
    }
}

#[test]
fn opening_a_menu_speaks_its_title_then_the_focus() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Main menu");
    let play = rig.add(menu, widget(A11yRole::Button, "Play"));
    assert_eq!(rig.focus(play), [now("Main menu"), then("Play, button")]);
    // Another screen, then back: each is named.
    let options = rig.screen(ScreenLayer::Menu, "Options");
    let back = rig.add(options, widget(A11yRole::Button, "Back"));
    assert_eq!(rig.focus(back), [now("Options"), then("Back, button")]);
    // A screen with no name says only the focus.
    let unnamed = rig.screen(ScreenLayer::Menu, "");
    let ok = rig.add(unnamed, widget(A11yRole::Button, "OK"));
    assert_eq!(rig.focus(ok), [now("OK, button")]);
}

#[test]
fn moving_focus_interrupts() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Main menu");
    let play = rig.add(menu, widget(A11yRole::Button, "Play"));
    let quit = rig.add(menu, widget(A11yRole::Button, "Quit"));
    rig.focus(play);
    assert_eq!(rig.focus(quit), [now("Quit, button")]);
    assert_eq!(rig.focus(play), [now("Play, button")]);
}

#[test]
fn each_role_has_its_phrase() {
    let range = |value| A11yRange {
        value,
        min: 10.0,
        max: 20.0,
        step: 1.0,
    };
    let with = |role, value: Option<&str>, r: Option<f64>, checked| Stub {
        value: value.map(String::from),
        range: r.map(range),
        checked,
        ..widget(role, "Name")
    };
    let cases = [
        (with(A11yRole::Button, None, None, None), "Name, button"),
        (with(A11yRole::CheckBox, None, None, Some(true)), "Name, on"),
        (
            with(A11yRole::CheckBox, None, None, Some(false)),
            "Name, off",
        ),
        (
            with(A11yRole::Slider, Some("4"), Some(12.0), None),
            "Name, slider, 4",
        ),
        (
            with(A11yRole::Slider, None, Some(12.5), None),
            "Name, slider, 25%",
        ),
        (
            with(A11yRole::ComboBox, Some("High"), None, None),
            "Name, High",
        ),
        (
            with(A11yRole::ProgressBar, None, Some(20.0), None),
            "Name, 100%",
        ),
        (with(A11yRole::ProgressBar, None, None, None), "Name"),
        (
            with(A11yRole::TextField, Some("Ann"), None, None),
            "Name, text field, Ann",
        ),
        (
            with(A11yRole::TextField, Some(""), None, None),
            "Name, text field, empty",
        ),
        (with(A11yRole::List, None, None, None), "Name, list"),
        (with(A11yRole::Image, None, None, None), "Name"),
        // What a player typed is not a message: nothing in it is read as one.
        (
            with(A11yRole::TextField, Some("{$label}"), None, None),
            "Name, text field, {$label}",
        ),
    ];
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "");
    for (w, phrase) in cases {
        let node = rig.add(menu, w);
        assert_eq!(rig.focus(node), [now(phrase)]);
    }
}

#[test]
fn a_changed_slider_speaks_only_its_value() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Options");
    let mut w = widget(A11yRole::Slider, "Volume");
    w.value = Some("4".into());
    let volume = rig.add(menu, w);
    let mut w = widget(A11yRole::CheckBox, "Subtitles");
    w.checked = Some(false);
    let subtitles = rig.add(menu, w);
    rig.focus(volume);
    rig.set(volume, "value", PropValue::Text(raw("5")));
    assert_eq!(rig.hear(), [now("5")]);
    // One without focus changes in silence.
    rig.set(subtitles, "checked", PropValue::Bool(true));
    assert_eq!(rig.hear(), []);
    rig.focus(subtitles);
    rig.set(subtitles, "checked", PropValue::Bool(false));
    assert_eq!(rig.hear(), [now("off")]);
    rig.set(subtitles, "label", PropValue::Text(raw("Captions")));
    assert_eq!(rig.hear(), [now("Captions")]);
}

#[test]
fn a_modal_reads_its_text_before_the_focus() {
    let mut rig = Rig::new();
    let modal = rig.screen(ScreenLayer::Modal, "Quit?");
    rig.add(modal, widget(A11yRole::Text, "Unsaved progress is lost."));
    let mut toast = widget(A11yRole::Text, "Saving");
    toast.live = A11yLive::Polite;
    rig.add(modal, toast);
    let quit = rig.add(modal, widget(A11yRole::Button, "Quit"));
    rig.add(modal, widget(A11yRole::Text, "Below the button."));
    let text = [
        now("Quit?"),
        then("Unsaved progress is lost."),
        then("Saving"),
    ];
    // Heard as soon as it opens, before anything has focus, and once.
    assert_eq!(rig.hear(), text);
    assert_eq!(rig.focus(quit), [now("Quit, button")]);
    rig.narrator.reset();
    let mut all = text.to_vec();
    all.push(then("Quit, button"));
    assert_eq!(rig.hear(), all);
}

#[test]
fn typing_is_not_read_back() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Profile");
    let mut w = widget(A11yRole::TextField, "Player name");
    w.value = Some(String::new());
    let field = rig.add(menu, w);
    assert_eq!(
        rig.focus(field),
        [now("Profile"), then("Player name, text field, empty")]
    );
    for text in ["A", "An", "Ann"] {
        rig.set(field, "value", PropValue::Text(raw(text)));
        assert_eq!(rig.hear(), []);
    }
}

#[test]
fn polite_queues_and_assertive_interrupts() {
    let mut rig = Rig::new();
    let hud = rig.screen(ScreenLayer::Hud, "");
    let live = |live| Stub {
        live,
        ..widget(A11yRole::Text, "")
    };
    let polite = rig.add(hud, live(A11yLive::Polite));
    let assertive = rig.add(hud, live(A11yLive::Assertive));
    assert_eq!(rig.hear(), []);
    rig.set(polite, "label", PropValue::Text(raw("Game saved")));
    assert_eq!(rig.hear(), [then("Game saved")]);
    rig.set(assertive, "label", PropValue::Text(raw("Connection lost")));
    assert_eq!(rig.hear(), [now("Connection lost")]);
    // The same message again, after it went away.
    rig.set(polite, "label", PropValue::Text(raw("")));
    assert_eq!(rig.hear(), []);
    rig.set(polite, "label", PropValue::Text(raw("Game saved")));
    assert_eq!(rig.hear(), [then("Game saved")]);
    // One there from the start is old news.
    rig.narrator.reset();
    assert_eq!(rig.hear(), []);
}

#[test]
fn subtitles_are_never_narrated() {
    let mut rig = Rig::new();
    let modal = rig.screen(ScreenLayer::Modal, "Paused");
    let mut w = widget(A11yRole::Text, "Hold the door!");
    (w.live, w.spoken) = (A11yLive::Polite, true);
    let subtitle = rig.add(modal, w);
    assert_eq!(rig.hear(), [now("Paused")]);
    rig.set(subtitle, "label", PropValue::Text(raw("Too late.")));
    assert_eq!(rig.hear(), []);
    // A screen reader still reads it.
    let tree = rig.ui.accessibility_tree();
    let node = tree.node(rig.ui.a11y_id(subtitle)).unwrap();
    assert_eq!((node.label.as_str(), node.spoken), ("Too late.", true));
}

#[test]
fn nothing_is_built_while_the_revision_holds() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Main menu");
    let reads = Arc::new(AtomicUsize::new(0));
    let mut w = widget(A11yRole::Button, "Play");
    w.reads = Some(Arc::clone(&reads));
    let play = rig.add(menu, w);
    rig.focus(play);
    let count = reads.load(Ordering::Relaxed);
    assert!(count > 0);
    for _ in 0..3 {
        assert_eq!(rig.hear(), []);
    }
    assert_eq!(reads.load(Ordering::Relaxed), count);
}

#[test]
fn phrases_follow_the_locale_and_fall_back_to_english_unreported() {
    let mut rig = Rig::new();
    let mut en = StringTable::new("en");
    en.insert("menu.play", "Play").unwrap();
    en.insert("narration.on", "{$label}, enabled").unwrap();
    let mut fr = StringTable::new("fr");
    fr.insert("menu.play", "Jouer").unwrap();
    fr.insert("narration.button", "{$label}, bouton").unwrap();
    rig.ui.strings_mut().add(en);
    rig.ui.strings_mut().add(fr);
    rig.ui.strings_mut().set_locale("fr").unwrap();
    let menu = rig.screen(ScreenLayer::Menu, "");
    let mut w = widget(A11yRole::Button, "");
    w.label = Some(TextSource::key("menu.play"));
    let play = rig.add(menu, w);
    let list = rig.add(menu, widget(A11yRole::List, "Parties"));
    let mut w = widget(A11yRole::CheckBox, "Son");
    w.checked = Some(true);
    let toggle = rig.add(menu, w);
    let french = |text: &str| Utterance {
        language: "fr".into(),
        ..now(text)
    };
    assert_eq!(rig.focus(play), [french("Jouer, bouton")]);
    // No table has this phrase: the built-in English, and nothing is reported.
    assert_eq!(rig.focus(list), [french("Parties, list")]);
    assert_eq!(rig.ui.strings().take_missing(), []);
    // The game's own table has this one and French lacks it: reported as any key is.
    assert_eq!(rig.focus(toggle), [french("Son, enabled")]);
    let on = LocKey::from_id("narration.on");
    assert_eq!(rig.ui.strings().take_missing(), [on]);
    // Only French has this one: English is spoken, and the gap reported.
    rig.ui.strings_mut().set_locale("en").unwrap();
    let english = Utterance {
        language: "en".into(),
        ..now("Play, button")
    };
    assert_eq!(rig.focus(play), [english]);
    let button = LocKey::from_id("narration.button");
    assert_eq!(rig.ui.strings().take_missing(), [button]);
    // The pseudo-locale leaves the built-in phrases alone.
    rig.ui.strings_mut().set_pseudo(PseudoLoc::Expanded);
    assert_eq!(rig.focus(list)[0].text, "Parties, list");
}

#[test]
fn reset_speaks_the_screen_again() {
    let mut rig = Rig::new();
    let menu = rig.screen(ScreenLayer::Menu, "Main menu");
    let play = rig.add(menu, widget(A11yRole::Button, "Play"));
    let said = rig.focus(play);
    assert_eq!(rig.hear(), []);
    rig.narrator.reset();
    assert_eq!(rig.hear(), said);
}
