//! `bench_locale_switch` (UI-11): a cold locale switch on a 500-widget menu, against the
//! module's "Locale switch at runtime (500-widget menu, table parse included)" row (100 ms
//! target, 300 ms hard limit).
//!
//! The menu is 50 panels of ten labels (Text and Button, 16 px, so bitmaps) over a generated
//! `en` table of 500 ids. One sample parses the generated `fr` table (text 1.4 times longer, 50
//! plural `.match` messages and 50 `:number` ones) from RON, adds it, switches to `fr` and
//! updates the tree to the first painted frame. The font is loaded before the clock starts. A
//! warm switch (both tables loaded) is printed beside it, and so is a cold switch that reads the
//! `fr` table from `.mloc` instead of RON (UI-34).

use std::any::Any;
use std::path::Path;
use std::time::Instant;

use euc_ui_core::{
    LocArg, LocKey, MeasureCx, PaintCx, Panel, PropValue, ReactiveCx, ScreenLayer, Size,
    StringTable, TextSource, UiFrameInput, UiRootDesc, UiTree, Widget,
};

const IDS: usize = 500;
const PER_PANEL: usize = 10;

/// A label drawn as `Text` or `Button`, the way `euc_ui`'s widgets draw theirs.
struct Label {
    text: TextSource,
    button: bool,
}

impl Widget for Label {
    fn type_name(&self) -> &'static str {
        if self.button {
            "Button"
        } else {
            "Text"
        }
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        cx.text_size(&self.text, max_width)
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        let align = cx.style.text_align;
        cx.label(&self.text, area, align, true);
    }
    fn focusable(&self) -> bool {
        self.button
    }
    fn set_prop(&mut self, _: &str, _: PropValue) -> bool {
        false
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.text)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

const STYLE: &str = r#"
Screen { flex-direction: row; flex-wrap: wrap; }
Panel { padding: 4; gap: 2; }
Text { font-size: 16; }
Button { font-size: 16; padding: 2 6; }
"#;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn id(i: usize) -> String {
    format!("bench.item{i:03}")
}

/// What message `i` is: every tenth a plural match, every tenth after that a number.
fn kind(i: usize) -> u8 {
    match i % 10 {
        0 => 1,
        5 => 2,
        _ => 0,
    }
}

/// A generated table: English, or French-like text 1.4 times as long.
fn table_ron(french: bool) -> String {
    let words = if french {
        "Élément du menu numéro"
    } else {
        "Menu entry no."
    };
    let mut out = String::from("{\n");
    for i in 0..IDS {
        let text = match kind(i) {
            1 if french => format!(
                ".input {{$n :integer}} .match $n one {{{{{{$n}} {words} {i} choisi}}}} many {{{{{{$n}} {words} {i} choisis}}}} * {{{{{{$n}} {words} {i} choisis}}}}"
            ),
            1 => format!(
                ".input {{$n :integer}} .match $n one {{{{{{$n}} {words} {i} chosen}}}} * {{{{{{$n}} {words} {i} chose}}}}"
            ),
            2 => format!("{words} {i}: {{$n :number maximumFractionDigits=1}} m"),
            _ => format!("{words} {i}"),
        };
        out.push_str(&format!("    \"{}\": \"{}\",\n", id(i), text));
    }
    out.push('}');
    out
}

/// The menu over the `en` table, painted once.
fn menu(font: &[u8], en: &str) -> (UiTree, ReactiveCx) {
    let mut ui = UiTree::new(UiRootDesc {
        width: 1920.0,
        height: 1080.0,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font.to_vec()).unwrap();
    ui.add_style_sheet(STYLE).unwrap();
    ui.strings_mut()
        .add(StringTable::from_ron("en", en).unwrap());
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let mut panel = screen;
    for i in 0..IDS {
        if i % PER_PANEL == 0 {
            panel = ui.insert(screen, Panel).unwrap();
        }
        let args = match kind(i) {
            0 => Vec::new(),
            1 => vec![("n".to_string(), LocArg::Int(i as i64 % 7))],
            _ => vec![("n".to_string(), LocArg::Float(i as f64 * 1.25))],
        };
        let label = Label {
            text: TextSource::Loc(LocKey::from_id(&id(i)), args),
            button: i % 2 == 1,
        };
        ui.insert(panel, label).unwrap();
    }
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    (ui, cx)
}

#[test]
fn the_generated_tables_switch_cleanly() {
    let (en, fr) = (table_ron(false), table_ron(true));
    let (mut ui, mut cx) = menu(&font(), &en);
    ui.strings_mut()
        .add(StringTable::from_ron("fr", &fr).unwrap());
    ui.strings_mut().set_locale("fr").unwrap();
    ui.update(&mut cx, &UiFrameInput::default());
    assert!(ui.strings().take_missing().is_empty());
    let key = LocKey::from_id(&id(10));
    let text = ui.strings().format(key, &[("n", LocArg::Int(1))]);
    assert_eq!(text, "1 Élément du menu numéro 10 choisi");
    let ratio = fr.chars().count() as f64 / en.chars().count() as f64;
    assert!(ratio > 1.2, "{ratio}");
}

#[test]
#[ignore = "a benchmark"]
fn bench_locale_switch() {
    let _alone = euc_verify_harness::bench::exclusive();
    let data = font();
    let (en, fr) = (table_ron(false), table_ron(true));
    // The same table cooked (UI-34), as a shipped game reads it.
    let cooked = StringTable::from_ron("fr", &fr)
        .and_then(|t| t.to_mloc(false))
        .unwrap();
    let cold_from = |load: &dyn Fn() -> StringTable| {
        let (mut ui, mut cx) = menu(&data, &en);
        let started = Instant::now();
        let table = load();
        let load_ms = started.elapsed().as_secs_f64() * 1e3;
        ui.strings_mut().add(table);
        ui.strings_mut().set_locale("fr").unwrap();
        ui.update(&mut cx, &UiFrameInput::default());
        let ms = started.elapsed().as_secs_f64() * 1e3;
        assert!(ui.strings().take_missing().is_empty());
        (ms, load_ms, ui, cx)
    };
    let from_ron = || StringTable::from_ron("fr", &fr).unwrap();
    let from_mloc = || StringTable::from_mloc(&cooked).unwrap();
    let mut ron_load = Vec::new();
    let mut cold = || {
        let (ms, load_ms, ui, cx) = cold_from(&from_ron);
        ron_load.push(load_ms);
        (ms, ui, cx)
    };
    std::hint::black_box(cold().0);
    let mut warm = Vec::new();
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let (ms, mut ui, mut cx) = cold();
            // Warm: both tables loaded, back to English and to French again.
            for locale in ["en", "fr"] {
                let started = Instant::now();
                ui.strings_mut().set_locale(locale).unwrap();
                ui.update(&mut cx, &UiFrameInput::default());
                warm.push(started.elapsed().as_secs_f64() * 1e3);
            }
            ms
        })
        .collect();
    warm.sort_by(f64::total_cmp);
    println!(
        "bench_locale_switch: warm switch median {:.2} ms over {} switches",
        warm[warm.len() / 2],
        warm.len()
    );
    let (mut cooked_ms, mut cooked_load) = (Vec::new(), Vec::new());
    for _ in 0..samples.len() {
        let (ms, load_ms, ..) = cold_from(&from_mloc);
        cooked_ms.push(ms);
        cooked_load.push(load_ms);
    }
    let median = |ms: &mut Vec<f64>| {
        ms.sort_by(f64::total_cmp);
        ms[ms.len() / 2]
    };
    println!(
        "bench_locale_switch: cold switch from .mloc median {:.2} ms ({} bytes); the table alone {:.3} ms, from RON {:.3} ms",
        median(&mut cooked_ms),
        cooked.len(),
        median(&mut cooked_load),
        median(&mut ron_load)
    );
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_locale_switch"),
        "ms",
        &samples,
    );
}
