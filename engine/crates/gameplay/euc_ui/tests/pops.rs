//! Numbers that pop out of the world (UI-41).

use euc_math::{DVec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_ui::*;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3 { x, y: 0.0, z })
}

/// 10 px a metre sideways about (100, 100), looking down +Z.
fn project(p: WorldPos) -> Option<Projected> {
    let v = p.0;
    Some(Projected {
        x: 100.0 + v.x as f32 * 10.0,
        y: 100.0,
        depth: v.z as f32,
    })
}

struct Scene {
    ui: UiTree,
    cx: ReactiveCx,
    pops: NumberPops,
    node: UiNodeId,
    reduced: bool,
}

impl Scene {
    fn new(desc: PopDesc) -> Self {
        let mut ui = UiTree::new(UiRootDesc {
            width: 200.0,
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
        let mut cx = ReactiveCx::new();
        let (_, screen) = ui.push_screen(ScreenLayer::World);
        let node = ui.insert(screen, FloatingNumbers::default()).unwrap();
        let pops = NumberPops::new(&mut cx, desc);
        pops.bind(&mut ui, &cx, node).unwrap();
        Self {
            ui,
            cx,
            pops,
            node,
            reduced: false,
        }
    }

    fn step(&mut self, dt: f32) -> Vec<ScreenPop> {
        self.pops.tick(dt);
        let view = ProjectionDesc::new(Rect::new(0.0, 0.0, 200.0, 200.0), WorldPos::ORIGIN);
        self.pops.show(&mut self.cx, &view, self.reduced, project);
        self.ui.update(&mut self.cx, &UiFrameInput::default());
        self.ui
            .widget_as::<FloatingNumbers>(self.node)
            .unwrap()
            .pops
            .clone()
    }
}

#[test]
fn quick_hits_on_one_target_add_up() {
    let mut s = Scene::new(PopDesc::default());
    s.pops.add(1, at(0.0, 5.0), 10.4, 0);
    s.step(0.1);
    s.pops.add(1, at(1.0, 5.0), 10.4, 0);
    s.pops.add(2, at(3.0, 5.0), 7.0, 0);
    s.step(0.1);
    // Each hit opens the window again.
    s.step(0.1);
    s.pops.add(1, at(2.0, 5.0), 10.4, 0);
    let shown = s.step(0.0);
    assert_eq!(shown.len(), 2);
    assert!((shown[0].amount - 31.2).abs() < 1e-9, "summed unrounded");
    assert_eq!(shown[0].x, 120.0, "at the newest point");
    assert_eq!(shown[1].amount, 7.0);
    assert_eq!(shown[0].scale, 1.6, "each hit pops");
    s.pops.follow(1, at(-2.0, 5.0));
    assert_eq!(s.step(0.0)[0].x, 80.0);
}

#[test]
fn a_late_hit_starts_a_new_number() {
    let mut s = Scene::new(PopDesc::default());
    s.pops.add(1, at(0.0, 5.0), 5.0, 0);
    s.step(0.3);
    s.pops.add(1, at(0.0, 5.0), 6.0, 0);
    let shown = s.step(0.0);
    assert_eq!(
        shown.iter().map(|p| p.amount).collect::<Vec<_>>(),
        [5.0, 6.0]
    );
    // The next joins the newest.
    s.pops.add(1, at(0.0, 5.0), 1.0, 0);
    assert_eq!(s.step(0.0)[1].amount, 7.0);
    let mut never = Scene::new(PopDesc {
        merge_s: 0.0,
        ..PopDesc::default()
    });
    never.pops.add(1, at(0.0, 5.0), 5.0, 0);
    never.pops.add(1, at(0.0, 5.0), 5.0, 0);
    assert_eq!(never.pops.len(), 2);
}

#[test]
fn groups_do_not_mix_and_a_critical_keeps_its_look() {
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let mut desc = PopDesc::default();
    desc.looks.push(PopLook {
        color: Some(green),
        group: 1,
        ..PopLook::default()
    });
    let mut s = Scene::new(desc);
    s.pops.add(1, at(0.0, 5.0), 10.0, 1);
    s.pops.add(1, at(0.0, 5.0), 10.0, 0);
    s.pops.add(1, at(0.0, 5.0), 25.0, 2);
    s.pops.add(1, at(0.0, 5.0), 1.0, 99);
    s.pops.add(1, at(0.0, 5.0), f64::NAN, 0);
    let shown = s.step(0.0);
    assert_eq!(shown.len(), 2);
    assert_eq!((shown[0].amount, shown[0].look), (21.0, 1));
    assert_eq!(shown[0].size, 1.5);
    assert_eq!((shown[1].amount, shown[1].color), (25.0, Some(green)));
    // No looks at all still shows a number.
    let mut s = Scene::new(PopDesc {
        looks: Vec::new(),
        ..PopDesc::default()
    });
    s.pops.add(1, at(0.0, 5.0), 3.0, 4);
    assert_eq!(s.step(0.0)[0].look, 0);
}

#[test]
fn numbers_pop_rise_and_fade() {
    let mut s = Scene::new(PopDesc::default());
    s.pops.add(1, at(0.0, 5.0), 5.0, 0);
    let a = s.step(0.0)[0].clone();
    assert_eq!((a.offset, a.scale, a.alpha), ((0.0, 0.0), 1.6, 1.0));
    let b = s.step(0.15)[0].clone();
    assert!((b.scale - 1.0).abs() < 1e-5 && b.offset.1 < -10.0 && b.alpha == 1.0);
    let c = s.step(0.6)[0].clone();
    assert!(c.offset.1 < b.offset.1 && c.offset.1 >= -40.0);
    assert!((c.alpha - 0.5).abs() < 1e-4, "{}", c.alpha);
    assert!(s.step(0.2).is_empty());
    assert!(s.pops.is_empty() && s.ui.draw_list().is_empty());
    let painted = s.ui.stats().nodes_painted;
    s.step(0.1);
    assert_eq!(s.ui.stats().nodes_painted, painted, "idle: no work");
}

#[test]
fn a_merged_number_never_jumps_down() {
    let mut s = Scene::new(PopDesc::default());
    let mut last = 0.0;
    for _ in 0..60 {
        s.pops.add(1, at(0.0, 5.0), 1.0, 0);
        let p = s.step(0.05)[0].clone();
        assert!(p.offset.1 <= last && p.offset.1 >= -40.0, "{}", p.offset.1);
        last = p.offset.1;
    }
    assert_eq!(last, -40.0, "sustained fire rises no further");
}

#[test]
fn the_pool_replaces_the_oldest_and_never_grows() {
    let get = |k: &str| (k == "ui.numbers.max").then_some(SettingValue::Int(3));
    let mut s = Scene::new(PopDesc::default().with_settings(get));
    for t in 0..3 {
        s.pops.add(t, at(0.0, 5.0), t as f64, 0);
        s.step(0.05);
    }
    // Target 0 is hit again, so target 1 is the stalest.
    s.pops.add(0, at(0.0, 5.0), 10.0, 0);
    s.pops.add(9, at(0.0, 5.0), 9.0, 0);
    let amounts = |v: Vec<ScreenPop>| v.iter().map(|p| p.amount).collect::<Vec<_>>();
    assert_eq!(amounts(s.step(0.0)), [10.0, 2.0, 9.0]);
    s.pops.set_max(1);
    assert_eq!(s.pops.len(), 1);
    s.pops.set_max(0);
    s.pops.add(1, at(0.0, 5.0), 1.0, 0);
    assert!(s.pops.is_empty() && s.step(0.0).is_empty());
    s.pops.set_max(2);
    s.pops.add(1, at(0.0, 5.0), 1.0, 0);
    assert_eq!(s.pops.len(), 1);
}

#[test]
fn numbers_behind_the_camera_or_out_of_range_are_not_drawn() {
    let mut s = Scene::new(PopDesc {
        occluded: true,
        ..PopDesc::default()
    });
    s.pops.add(1, at(0.0, -5.0), 1.0, 0);
    s.pops.add(2, at(30.0, 5.0), 2.0, 0);
    s.pops.add(3, at(0.0, 60.0), 3.0, 0);
    s.pops.add(4, at(0.0, 40.0), 4.0, 0);
    let shown = s.step(0.0);
    assert_eq!(shown.len(), 1);
    assert!(
        (shown[0].alpha - 0.5).abs() < 1e-3,
        "it fades with distance"
    );
    let o = shown[0].occluder.unwrap();
    assert_eq!((o.anchor, o.depth), ((100.0, 100.0), 40.0));
    let (list, _) = s.ui.layer_list(ScreenLayer::World);
    assert!(matches!(list.cmds[0], DrawCmd::Occlude(Some(_))));
    assert_eq!(list.cmds.last(), Some(&DrawCmd::Occlude(None)));
}

#[test]
fn reduced_motion_holds_and_fades() {
    let mut s = Scene::new(PopDesc::default());
    s.reduced = true;
    s.pops.add(1, at(0.0, 5.0), 1.0, 0);
    s.pops.add(2, at(0.0, 5.0), 1.0, 0);
    for p in s.step(0.75) {
        assert_eq!((p.offset, p.scale), ((0.0, 0.0), 1.0));
        assert!((p.alpha - 0.5).abs() < 1e-4);
    }
}

#[test]
fn numbers_use_the_locale_and_a_message() {
    let mut desc = PopDesc::default();
    desc.looks[1].message = Some(LocKey::from_id("t.heal"));
    let mut s = Scene::new(desc);
    for (locale, text) in [("en", "+{$n :integer}!"), ("de", "{$n :integer} dazu")] {
        let mut t = StringTable::new(locale);
        t.insert("t.heal", text).unwrap();
        s.ui.strings_mut().add(t);
    }
    assert_eq!(s.ui.strings().number(1234.5, 2), "1,234.50");
    assert_eq!(s.ui.strings().number(-0.2, 0), "0");
    let glyphs = |s: &mut Scene| {
        s.pops.clear();
        s.pops.add(1, at(0.0, 5.0), 1234.4, 1);
        s.step(0.0);
        let cmds = &s.ui.draw_list().cmds;
        // Each glyph is drawn with its shadow.
        cmds.iter()
            .filter(|c| matches!(c, DrawCmd::FieldGlyph { .. }))
            .count()
            / 2
    };
    assert_eq!(glyphs(&mut s), "+1,234!".len());
    s.ui.strings_mut().set_locale("de").unwrap();
    assert_eq!(s.ui.strings().number(1234.5, 1), "1.234,5");
    assert_eq!(glyphs(&mut s), "1.234dazu".len());
}
