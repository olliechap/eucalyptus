//! Keyframe animations (UI-42) and the opacity that fades what is under an element.

use euc_ui::{
    Color, DrawCmd, Panel, ReactiveCx, ScreenLayer, StyleSheet, Text, TextSource, UiAction,
    UiFrameInput, UiNodeId, UiRootDesc, UiTree,
};

const BANNER: &str = "@keyframes banner {
    from { opacity: 0; transform: translate(-80, 0); }
    25%, 75% { opacity: 1; transform: none; }
    to { opacity: 0; }
}
.banner { animation: banner 2s both; }
.plain { padding: 0; border-width: 0; corner-radius: 0; background: #ffffff; }";

struct Ui {
    tree: UiTree,
    cx: ReactiveCx,
    screen: UiNodeId,
}

impl Ui {
    fn new(sheet: &str) -> Self {
        let mut tree = UiTree::new(UiRootDesc {
            width: 200.0,
            height: 100.0,
            scale: 1.0,
        });
        let font = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../content/fonts/Ubuntu-Light.ttf"
        );
        tree.text_system()
            .add_font("ui", std::fs::read(font).unwrap())
            .unwrap();
        tree.add_style_sheet(sheet).unwrap();
        let (_, screen) = tree.push_screen(ScreenLayer::Hud);
        tree.set_style(screen, "background", "transparent");
        Self {
            tree,
            cx: ReactiveCx::new(),
            screen,
        }
    }

    fn panel(&mut self, parent: UiNodeId, classes: &[&str]) -> UiNodeId {
        let p = self.tree.insert(parent, Panel).unwrap();
        for c in classes {
            self.tree.add_class(p, c);
        }
        p
    }

    fn update(&mut self) -> Vec<UiAction> {
        let out = self.tree.update(&mut self.cx, &UiFrameInput::default());
        out.commands.into_iter().map(|c| c.action).collect()
    }

    fn step(&mut self, dt: f32) -> Vec<UiAction> {
        self.tree.advance(dt);
        self.update()
    }

    fn opacity(&self, n: UiNodeId) -> f32 {
        self.tree.shown_style(n).unwrap().opacity
    }

    fn x(&self, n: UiNodeId) -> f32 {
        self.tree.shown_style(n).unwrap().translate.0
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn ended(name: &str) -> Vec<UiAction> {
    vec![UiAction::AnimationEnded(name.into())]
}

#[test]
fn keyframes_parse_and_bad_ones_name_their_line() {
    assert!(StyleSheet::parse(BANNER).is_ok());
    assert!(StyleSheet::parse(
        ":root { --hot: #ff0000; }
        @keyframes glow { 50% { background: var(--hot); animation-timing-function: ease-in; } }
        .a { animation: 200ms glow ease-out infinite alternate 50ms, glow 1s 3 forwards; }
        .b { animation: none; }"
    )
    .is_ok());
    for (sheet, line, says) in [
        (
            "@keyframes a {\n 10% { width: 4; }\n}",
            2,
            "width cannot be animated",
        ),
        ("@keyframes a {\n\n 110% { opacity: 1; }\n}", 3, "110%"),
        ("@keyframes a {\n from { opacity: lots; }\n}", 2, "lots"),
        (
            "@keyframes a {\n from { opacity: inherit; }\n}",
            2,
            "inherit",
        ),
        ("\n@media wide { }", 2, "@media"),
        ("\n@keyframes 9a { }", 2, "@keyframes"),
        ("@keyframes a { from { opacity: 1; }", 1, "no closing brace"),
        (".a {\n animation: x;\n}", 2, "needs a duration"),
        (".a {\n animation: 1s;\n}", 2, "needs a name"),
        (".a {\n animation: x 1s 0;\n}", 2, "no times"),
        (".a {\n animation: x 0s infinite;\n}", 2, "needs a duration"),
        (".a {\n animation: x 1s sideways;\n}", 2, "sideways"),
        // The rule after a `@keyframes` still knows its line.
        (
            "@keyframes a {\n from { opacity: 1; }\n}\n.b { nope: 1; }",
            4,
            "nope",
        ),
    ] {
        let errs = StyleSheet::parse(sheet).unwrap_err();
        assert_eq!(errs[0].line, line, "{sheet}: {errs:?}");
        assert!(errs[0].message.contains(says), "{sheet}: {errs:?}");
    }
}

#[test]
fn a_banner_enters_holds_and_leaves() {
    let mut ui = Ui::new(BANNER);
    let b = ui.panel(ui.screen, &["plain", "banner"]);
    assert_eq!(ui.update(), []);
    assert!(
        near(ui.opacity(b), 0.0) && near(ui.x(b), -80.0),
        "it starts on its first style"
    );
    assert!(ui.tree.animating());
    let layouts = ui.tree.stats().layouts;
    assert_eq!(ui.step(0.25), []);
    assert!(near(ui.opacity(b), 0.5) && near(ui.x(b), -40.0));
    assert_eq!(ui.step(0.25), []);
    assert!(near(ui.opacity(b), 1.0) && near(ui.x(b), 0.0));
    assert_eq!(ui.step(0.7), []);
    assert!(near(ui.opacity(b), 1.0), "it holds");
    assert_eq!(ui.step(0.55), []);
    assert!(near(ui.opacity(b), 0.5));
    // `transform` is not in the last keyframe, so it goes to the element's own.
    assert!(near(ui.x(b), 0.0));
    assert_eq!(ui.step(0.25), ended("banner"));
    assert!(near(ui.opacity(b), 0.0));
    assert_eq!(ui.tree.stats().layouts, layouts, "no layout while it plays");
    // The style and layout never saw it.
    assert!(near(ui.tree.style(b).unwrap().opacity, 1.0));
}

#[test]
fn counts_alternate_and_infinite() {
    let sheet = |tail: &str| {
        format!("@keyframes a {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }} .a {{ animation: a 1s {tail}; }}")
    };
    let mut ui = Ui::new(&sheet("2 alternate forwards"));
    let n = ui.panel(ui.screen, &["a"]);
    ui.update();
    ui.step(0.75);
    assert!(near(ui.opacity(n), 0.75));
    assert_eq!(ui.step(0.5), []);
    assert!(near(ui.opacity(n), 0.75), "the second run goes back");
    assert_eq!(ui.step(1.0), ended("a"));
    assert!(near(ui.opacity(n), 0.0), "two runs end where they began");

    let mut ui = Ui::new(&sheet("infinite"));
    let n = ui.panel(ui.screen, &["a"]);
    ui.update();
    for _ in 0..1000 {
        assert_eq!(ui.step(1.25), []);
    }
    assert!(near(ui.opacity(n), 0.0), "{}", ui.opacity(n));
    ui.step(0.25);
    assert!(near(ui.opacity(n), 0.25));
}

#[test]
fn fill_modes_before_and_after() {
    for (fill, before, after) in [
        ("", 1.0, 1.0),
        ("backwards", 0.2, 1.0),
        ("forwards", 1.0, 0.6),
        ("both", 0.2, 0.6),
    ] {
        let mut ui = Ui::new(&format!(
            "@keyframes a {{ from {{ opacity: 0.2; }} to {{ opacity: 0.6; }} }} .a {{ animation: a 1s 1s {fill}; }}"
        ));
        let n = ui.panel(ui.screen, &["a"]);
        ui.update();
        ui.step(0.5);
        assert!(near(ui.opacity(n), before), "{fill} before");
        ui.step(1.0);
        assert!(near(ui.opacity(n), 0.4), "{fill} during");
        ui.step(1.0);
        assert!(near(ui.opacity(n), after), "{fill} after");
    }
}

#[test]
fn an_end_is_reported_once_and_with_its_id() {
    let mut ui = Ui::new(BANNER);
    let b = ui.panel(ui.screen, &["banner"]);
    ui.tree.set_id(b, "round");
    ui.tree.set_disabled(b, true);
    ui.update();
    ui.tree.advance(5.0);
    let out = ui.tree.update(&mut ui.cx, &UiFrameInput::default());
    assert_eq!(out.commands.len(), 1);
    assert_eq!(out.commands[0].id.as_deref(), Some("round"));
    assert_eq!(out.commands[0].node, b);
    assert_eq!(ui.step(5.0), []);
    assert!(!ui.tree.animating());
    // A removed element reports nothing.
    ui.tree.replay(b);
    ui.tree.advance(5.0);
    ui.tree.remove(b);
    assert_eq!(ui.update(), []);
}

#[test]
fn restyles_leave_a_running_animation_alone_and_replay_restarts() {
    let mut ui = Ui::new(BANNER);
    let b = ui.panel(ui.screen, &["banner"]);
    ui.update();
    ui.step(0.25);
    ui.tree.set_style(b, "border-width", "2");
    ui.update();
    assert!(near(ui.opacity(b), 0.5), "still where it was");
    assert_eq!(ui.step(5.0), ended("banner"));
    ui.tree.set_style(b, "border-width", "3");
    ui.update();
    assert_eq!(ui.step(5.0), [], "a restyle does not start an ended one");
    ui.tree.replay(b);
    ui.update();
    assert!(near(ui.opacity(b), 0.0));
    ui.step(0.25);
    assert!(near(ui.opacity(b), 0.5));
    // Taking the class away stops it without a report; giving it back starts it.
    ui.tree.remove_class(b, "banner");
    ui.update();
    assert!(near(ui.opacity(b), 1.0));
    assert_eq!(ui.step(5.0), []);
    ui.tree.add_class(b, "banner");
    ui.update();
    assert!(near(ui.opacity(b), 0.0));
}

#[test]
fn hidden_animations_wait_or_start_over() {
    let mut ui = Ui::new(BANNER);
    let outer = ui.panel(ui.screen, &[]);
    let b = ui.panel(outer, &["banner"]);
    ui.update();
    ui.step(0.25);
    ui.tree.set_style(outer, "display", "none");
    ui.update();
    assert_eq!(ui.step(10.0), [], "hidden: it neither plays nor ends");
    ui.tree.set_style(outer, "display", "flex");
    ui.update();
    assert!(near(ui.opacity(b), 0.0), "shown again: from the start");
    ui.step(0.25);
    assert!(near(ui.opacity(b), 0.5));

    // On a menu under another menu it waits.
    let (_, menu) = ui.tree.push_screen(ScreenLayer::Menu);
    let m = ui.panel(menu, &["banner"]);
    ui.update();
    ui.step(0.25);
    let (top, _) = ui.tree.push_screen(ScreenLayer::Menu);
    ui.update();
    ui.step(0.1);
    ui.tree.pop_screen(top);
    ui.update();
    assert!(near(ui.opacity(m), 0.5));
}

#[test]
fn reduced_motion_keeps_time_and_drops_movement() {
    let mut ui = Ui::new(&format!(
        "{BANNER} @keyframes pulse {{ to {{ opacity: 0; }} }} .pulse {{ animation: pulse 1s infinite; }}"
    ));
    let b = ui.panel(ui.screen, &["banner"]);
    let p = ui.panel(ui.screen, &["pulse"]);
    ui.update();
    ui.step(0.25);
    ui.tree.set_reduced_motion(true);
    ui.update();
    assert!(near(ui.opacity(b), 0.5) && near(ui.x(b), 0.0));
    assert!(near(ui.opacity(p), 1.0), "one without an end does not play");
    ui.step(0.25);
    assert!(near(ui.opacity(b), 1.0), "the banner is still seen");
    assert_eq!(ui.step(1.5), ended("banner"), "and ends on time");
    assert!(!ui.tree.animating());
}

#[test]
fn an_idle_tree_repaints_nothing() {
    let mut ui = Ui::new(BANNER);
    let b = ui.panel(ui.screen, &["banner"]);
    ui.panel(ui.screen, &[]);
    ui.update();
    let painted = ui.tree.stats().nodes_painted;
    ui.step(0.1);
    assert_eq!(
        ui.tree.stats().nodes_painted,
        painted + 1,
        "only the banner"
    );
    ui.step(5.0);
    ui.tree.advance(0.1);
    let out = ui.tree.update(&mut ui.cx, &UiFrameInput::default());
    assert!(!out.repainted, "an ended one costs nothing");
    let _ = b;
}

#[test]
fn a_later_animation_wins_and_a_later_block_replaces() {
    let mut ui = Ui::new(
        "@keyframes a { from, to { opacity: 0.2; } } @keyframes b { from, to { opacity: 0.4; } }
         .n { animation: a 1s, b 1s, missing 1s; }",
    );
    let n = ui.panel(ui.screen, &["n"]);
    ui.update();
    assert!(near(ui.opacity(n), 0.4));
    ui.tree
        .add_style_sheet("@keyframes b { from, to { opacity: 0.6; } }")
        .unwrap();
    ui.update();
    assert!(near(ui.opacity(n), 0.6));
}

#[test]
fn a_keyframe_can_set_its_own_curve() {
    let mut ui = Ui::new(
        "@keyframes a { from { opacity: 0; animation-timing-function: ease-in; } 50% { opacity: 1; } to { opacity: 0; } }
         .n { animation: a 2s; }",
    );
    let n = ui.panel(ui.screen, &["n"]);
    ui.update();
    ui.step(0.5);
    assert!(near(ui.opacity(n), 0.125), "{}", ui.opacity(n));
    ui.step(1.0);
    assert!(near(ui.opacity(n), 0.5), "the rest is linear");
}

fn alphas(ui: &Ui) -> (Vec<f32>, Vec<f32>) {
    let mut boxes = Vec::new();
    let mut glyphs = Vec::new();
    for c in &ui.tree.draw_list().cmds {
        match c {
            DrawCmd::Rect { color, .. } => boxes.push(color.a),
            DrawCmd::Glyph { color, .. } => glyphs.push(color.a),
            _ => {}
        }
    }
    (boxes, glyphs)
}

#[test]
fn opacity_fades_everything_under_an_element_once() {
    let mut ui = Ui::new(BANNER);
    let outer = ui.panel(ui.screen, &["plain"]);
    let inner = ui.panel(outer, &["plain"]);
    ui.tree
        .insert(inner, Text::new(TextSource::Raw("Hi".into())))
        .unwrap();
    ui.tree.set_style(outer, "opacity", "0.5");
    ui.tree.set_style(inner, "opacity", "0.5");
    ui.tree.set_style(inner, "overflow", "hidden");
    ui.update();
    let (boxes, glyphs) = alphas(&ui);
    assert_eq!(boxes, [0.5, 0.25]);
    assert!(
        !glyphs.is_empty() && glyphs.iter().all(|a| near(*a, 0.25)),
        "{glyphs:?}"
    );
    let cmds = &ui.tree.draw_list().cmds;
    let count = |f: fn(&DrawCmd) -> bool| cmds.iter().filter(|c| f(c)).count();
    assert_eq!(
        count(|c| matches!(c, DrawCmd::PushClip(_))),
        count(|c| matches!(c, DrawCmd::PopClip))
    );
}

#[test]
fn a_bordered_panel_at_zero_shows_nothing_and_a_banner_fades_its_lines() {
    let mut ui = Ui::new(BANNER);
    let b = ui.panel(ui.screen, &["plain", "banner"]);
    ui.tree.set_style(b, "border-width", "2");
    ui.tree.set_style(b, "border-color", "#ff0000");
    for line in ["Round 2", "Get ready"] {
        ui.tree
            .insert(b, Text::new(TextSource::Raw(line.into())))
            .unwrap();
    }
    ui.update();
    let lit = |ui: &Ui| {
        let mut c = euc_ui::Canvas::new(200, 100, Color::BLACK);
        c.draw(
            ui.tree.draw_list(),
            ui.tree.text().atlas(),
            ui.tree.images(),
        );
        c.pixels.iter().filter(|p| p[0] > 0 || p[1] > 0).count()
    };
    assert_eq!(lit(&ui), 0);
    let (painted, layouts) = (ui.tree.stats().nodes_painted, ui.tree.stats().layouts);
    ui.step(0.25);
    assert!(lit(&ui) > 0);
    let (_, glyphs) = alphas(&ui);
    assert!(glyphs.len() > 10 && glyphs.iter().all(|a| near(*a, 0.5)));
    assert_eq!(ui.tree.stats().nodes_painted, painted + 1);
    assert_eq!(ui.tree.stats().layouts, layouts);
}
