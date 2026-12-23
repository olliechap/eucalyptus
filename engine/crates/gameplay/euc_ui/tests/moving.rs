//! Widgets that move by themselves (UI-43): the counter and the reel.

use euc_ui::*;

fn tree() -> (UiTree, ReactiveCx, UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: 300.0,
        height: 200.0,
        scale: 1.0,
    });
    let font = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../content/fonts/Ubuntu-Light.ttf"
    );
    ui.text_system()
        .add_font("ui", std::fs::read(font).unwrap())
        .unwrap();
    let mut table = StringTable::new("en");
    table.insert("t.coins", "{$n :integer} coins").unwrap();
    ui.strings_mut().add(table);
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    ui.set_style(screen, "align-items", "start");
    ui.set_style(screen, "padding", "0");
    (ui, ReactiveCx::new(), screen)
}

fn update(ui: &mut UiTree, cx: &mut ReactiveCx) -> Vec<UiAction> {
    let out = ui.update(cx, &UiFrameInput::default());
    out.commands.into_iter().map(|c| c.action).collect()
}

fn step(ui: &mut UiTree, cx: &mut ReactiveCx, dt: f32) -> Vec<UiAction> {
    ui.advance(dt);
    update(ui, cx)
}

fn shown(ui: &UiTree, n: UiNodeId) -> f64 {
    ui.widget_as::<Counter>(n).unwrap().shown()
}

fn linear(value: f64) -> Counter {
    let mut w = Counter::new(value);
    w.seconds = 1.0;
    w.easing = Easing::Linear;
    w
}

#[test]
fn a_counter_counts_to_its_new_value_and_reports_once() {
    let (mut ui, mut cx, screen) = tree();
    let score = cx.signal(10_i64);
    let c = ui
        .insert(screen, {
            let mut w = Counter::default();
            w.seconds = 1.0;
            w.easing = Easing::Linear;
            w
        })
        .unwrap();
    ui.bind(&cx, c, "value", move |cx| PropValue::Int(score.get(cx)))
        .unwrap();
    assert_eq!(update(&mut ui, &mut cx), []);
    assert_eq!(shown(&ui, c), 10.0, "the first value shows at once");
    assert!(!ui.animating());
    score.set(&mut cx, 110);
    assert_eq!(update(&mut ui, &mut cx), []);
    assert!(ui.animating());
    assert_eq!(shown(&ui, c), 10.0);
    assert_eq!(step(&mut ui, &mut cx, 0.25), []);
    assert_eq!(shown(&ui, c), 35.0);
    assert_eq!(step(&mut ui, &mut cx, 1.0), [UiAction::Finished]);
    assert_eq!(shown(&ui, c), 110.0);
    assert_eq!(step(&mut ui, &mut cx, 1.0), []);
    let painted = ui.stats().nodes_painted;
    step(&mut ui, &mut cx, 1.0);
    assert_eq!(ui.stats().nodes_painted, painted, "still: no work");
    // `jump` shows at once and reports nothing.
    ui.set_prop(c, "jump", PropValue::Float(5.0));
    assert_eq!(step(&mut ui, &mut cx, 0.1), []);
    assert_eq!(shown(&ui, c), 5.0);
}

#[test]
fn a_counter_changes_course_mid_count() {
    let (mut ui, mut cx, screen) = tree();
    let c = ui.insert(screen, linear(0.0)).unwrap();
    ui.set_prop(c, "value", PropValue::Int(100));
    update(&mut ui, &mut cx);
    step(&mut ui, &mut cx, 0.5);
    ui.set_prop(c, "value", PropValue::Int(0));
    update(&mut ui, &mut cx);
    assert_eq!(shown(&ui, c), 50.0, "from the number on screen");
    step(&mut ui, &mut cx, 0.5);
    assert_eq!(shown(&ui, c), 25.0);
    assert_eq!(step(&mut ui, &mut cx, 0.5), [UiAction::Finished]);
}

#[test]
fn counting_moves_no_layout() {
    let (mut ui, mut cx, screen) = tree();
    let c = ui.insert(screen, linear(7.0)).unwrap();
    update(&mut ui, &mut cx);
    let narrow = ui.layout_rect(c).unwrap().w;
    ui.set_prop(c, "value", PropValue::Int(12_345));
    update(&mut ui, &mut cx);
    let (rect, layouts) = (ui.layout_rect(c).unwrap(), ui.stats().layouts);
    assert!(rect.w > narrow * 3.0);
    for _ in 0..25 {
        step(&mut ui, &mut cx, 0.05);
        // Every number on the way fits the box.
        for cmd in &ui.draw_list().cmds {
            if let DrawCmd::Glyph { rect: g, .. } = cmd {
                assert!(g.right() <= rect.right() + 1.0);
            }
        }
    }
    assert_eq!(ui.stats().layouts, layouts);
    assert_eq!(
        ui.layout_rect(c).unwrap(),
        rect,
        "the box stays after the count"
    );
}

#[test]
fn a_counter_reads_its_end_value_to_a_screen_reader() {
    let (mut ui, mut cx, screen) = tree();
    let c = ui
        .insert(screen, linear(0.0).with_message(LocKey::from_id("t.coins")))
        .unwrap();
    ui.set_prop(c, "value", PropValue::Int(1500));
    update(&mut ui, &mut cx);
    step(&mut ui, &mut cx, 0.1);
    assert!((shown(&ui, c) - 150.0).abs() < 1e-3);
    assert_eq!(ui.label(c).as_deref(), Some("1,500 coins"));
    assert_eq!(ui.widget(c).unwrap().value().as_deref(), Some("1500"));
    assert!(a11y_audit(&ui.accessibility_tree()).is_empty());
}

fn items(n: usize) -> Vec<ReelItem> {
    (0..n)
        .map(|i| ReelItem::new(TextSource::Raw(format!("Item {i}"))))
        .collect()
}

fn reel(ui: &mut UiTree, screen: UiNodeId, n: usize) -> UiNodeId {
    ui.insert(screen, {
        let mut w = Reel::new(items(n));
        w.seconds = 1.0;
        w.turns = 2;
        w
    })
    .unwrap()
}

fn read(ui: &UiTree, n: UiNodeId) -> &Reel {
    ui.widget_as::<Reel>(n).unwrap()
}

#[test]
fn a_reel_stops_on_the_chosen_item_from_anywhere() {
    let (mut ui, mut cx, screen) = tree();
    let r = reel(&mut ui, screen, 7);
    assert_eq!(update(&mut ui, &mut cx), []);
    assert_eq!(read(&ui, r).stopped_on(), None);
    assert_eq!(ui.label(r), None);
    for stop in [3, 0, 6, 5, 1] {
        ui.set_prop(r, "stop", PropValue::Int(stop));
        assert_eq!(update(&mut ui, &mut cx), []);
        let from = read(&ui, r).position();
        assert_eq!(ui.label(r), None, "nothing to read while it spins");
        let mut last = from;
        for _ in 0..9 {
            assert_eq!(step(&mut ui, &mut cx, 0.1), []);
            let at = read(&ui, r).position();
            assert!(at > last, "it only goes forward");
            last = at;
        }
        assert_eq!(step(&mut ui, &mut cx, 0.2), [UiAction::Finished]);
        assert_eq!(read(&ui, r).stopped_on(), Some(stop as usize));
        assert!(read(&ui, r).position() - from >= 14.0, "at least two turns");
        assert_eq!(ui.label(r), Some(format!("Item {stop}")));
        assert_eq!(step(&mut ui, &mut cx, 0.2), []);
    }
    // Not an item: ignored.
    for stop in [-1, 7] {
        ui.set_prop(r, "stop", PropValue::Int(stop));
        assert_eq!(update(&mut ui, &mut cx), []);
        assert!(!read(&ui, r).spinning());
    }
}

#[test]
fn the_same_item_can_win_twice() {
    let (mut ui, mut cx, screen) = tree();
    let r = reel(&mut ui, screen, 4);
    for spin in 1..4 {
        ui.set_prop(r, "spin", PropValue::Int(spin));
        ui.set_prop(r, "stop", PropValue::Int(2));
        update(&mut ui, &mut cx);
        assert!(read(&ui, r).spinning());
        assert_eq!(step(&mut ui, &mut cx, 1.0), [UiAction::Finished]);
        assert_eq!(read(&ui, r).stopped_on(), Some(2));
    }
    // The same values again, as a binding sends them, start nothing.
    ui.set_prop(r, "spin", PropValue::Int(3));
    update(&mut ui, &mut cx);
    assert!(!read(&ui, r).spinning());
}

#[test]
fn new_items_end_a_spin_and_show_places_without_one() {
    let (mut ui, mut cx, screen) = tree();
    let r = reel(&mut ui, screen, 6);
    ui.set_prop(r, "show", PropValue::Int(4));
    assert_eq!(update(&mut ui, &mut cx), []);
    assert_eq!(read(&ui, r).stopped_on(), Some(4));
    ui.set_prop(r, "stop", PropValue::Int(3));
    update(&mut ui, &mut cx);
    step(&mut ui, &mut cx, 0.2);
    ui.set_prop(r, "items", PropValue::Hud(HudData::Reel(items(5))));
    assert_eq!(update(&mut ui, &mut cx), [UiAction::Finished]);
    assert_eq!(read(&ui, r).stopped_on(), Some(3));
    ui.set_prop(r, "stop", PropValue::Int(4));
    update(&mut ui, &mut cx);
    ui.set_prop(r, "items", PropValue::Hud(HudData::Reel(items(2))));
    assert_eq!(update(&mut ui, &mut cx), [], "its item is gone");
    ui.set_prop(r, "items", PropValue::Hud(HudData::Reel(Vec::new())));
    assert_eq!(update(&mut ui, &mut cx), []);
}

#[test]
fn a_reel_clips_and_centres() {
    for vertical in [false, true] {
        let (mut ui, mut cx, screen) = tree();
        ui.add_style_sheet(
            "Reel { min-width: 0; width: 150; height: 150; padding: 0; gap: 0; corner-radius: 0; stroke-width: 0; background: #000000; }",
        )
        .unwrap();
        let mut list = items(4);
        for (i, item) in list.iter_mut().enumerate() {
            item.label = TextSource::Raw(String::new());
            item.color = Some(Color::rgba8(50 * (i as u8 + 1), 0, 0, 255));
        }
        let r = ui
            .insert(screen, {
                let mut w = Reel::new(list);
                w.visible = 3;
                w.vertical = vertical;
                w
            })
            .unwrap();
        ui.set_prop(r, "show", PropValue::Int(0));
        update(&mut ui, &mut cx);
        let mut c = Canvas::new(300, 200, Color::BLACK);
        c.draw(ui.draw_list(), ui.text().atlas(), ui.images());
        let at = |along: usize| {
            if vertical {
                c.pixel(75, along as _)[0]
            } else {
                c.pixel(along as _, 75)[0]
            }
        };
        // The last item, the first in the middle, and the second.
        assert_eq!([at(25), at(75), at(125)], [200, 50, 100]);
        assert_eq!(at(155), 0, "clipped");
    }
}

#[test]
fn reduced_motion_lands_at_once() {
    let (mut ui, mut cx, screen) = tree();
    let c = ui.insert(screen, linear(0.0)).unwrap();
    let r = reel(&mut ui, screen, 5);
    ui.set_reduced_motion(true);
    ui.set_prop(c, "value", PropValue::Int(9));
    ui.set_prop(r, "stop", PropValue::Int(3));
    assert_eq!(
        update(&mut ui, &mut cx),
        [UiAction::Finished, UiAction::Finished]
    );
    assert_eq!(shown(&ui, c), 9.0);
    assert_eq!(read(&ui, r).stopped_on(), Some(3));
}

#[test]
fn templates_make_counters() {
    let (mut ui, mut cx, screen) = tree();
    let template = UiTemplate::from_ron(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Counter", id: Some("coins"), props: {"message": Key("t.coins"), "value": Int(12)}),
            (widget: "Reel", id: Some("reel"), props: {"turns": Int(1)}),
            (widget: "FloatingNumbers", id: Some("numbers")),
        ]))"#,
    )
    .unwrap();
    template
        .instantiate(
            &mut ui,
            screen,
            &WidgetFactory::standard(),
            &TemplateProps::default(),
        )
        .unwrap();
    update(&mut ui, &mut cx);
    let c = ui.find("#coins")[0];
    assert_eq!(ui.label(c).as_deref(), Some("12 coins"));
    assert_eq!(read(&ui, ui.find("#reel")[0]).turns, 1);
    assert_eq!(ui.find("#numbers").len(), 1);
}
