//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_ui_core::{
    Color, LocArg, LocKey, PseudoLoc, States, StringTable, Strings, StyleSheet, StyleTarget,
    DEFAULT_THEME,
};
use euc_verify_harness::fuzz::{AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const SHEET: &str = r#"
:root { --gold: #ffcc00; }
Button { padding: 4 8; color: #ffffff; width: 50%; }
.primary { color: var(--gold); }
Button:focus { border-width: 3; text-shadow: 1 2 4 #00000080; }
#play { height: 44; font-size: 1.5em; }
Panel > Text, List Button { gap: 2; transition: background 0.2s ease-out; }
Text { color: inherit; } /* a comment */
"#;

/// What a widget tree asks a loaded sheet: a few targets, alone, under ancestors and inline.
fn resolve_some(sheet: &StyleSheet) {
    let classes = vec!["primary".to_string()];
    let none: Vec<String> = Vec::new();
    let button = StyleTarget {
        type_name: "Button",
        id: Some("play"),
        classes: &classes,
        states: States {
            focus: true,
            ..States::default()
        },
    };
    let panel = StyleTarget {
        type_name: "Panel",
        id: None,
        classes: &none,
        states: States::default(),
    };
    let text = StyleTarget {
        type_name: "Text",
        id: None,
        classes: &none,
        states: States::default(),
    };
    let parent = sheet.resolve(&panel, &[]);
    let _ = sheet.resolve_under(&text, &[panel], &parent, &[]);
    let _ = sheet.resolve(&button, &[("height".into(), "50".into())]);
    let _ = sheet.var("gold");
}

fn text_of(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

const STRINGS: &str = r#"{
    "menu.play": "Play",
    "hud.ammo": "{count} / {max} rounds",
    "hud.braces": "{{literal}} and }} and {unclosed",
    "hud.empty": "",
    "greeting": "Grüße, {name}!",
}"#;

#[test]
fn fuzz_decoders() {
    let sheets: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"Button { gap: 1 }".to_vec(),
        SHEET.as_bytes().to_vec(),
        DEFAULT_THEME.as_bytes().to_vec(),
    ];
    for seed in &sheets {
        assert!(StyleSheet::parse(&text_of(seed)).is_ok());
    }
    let colors: Vec<Vec<u8>> = ["#fff", "#0a0b", "#ffcc00", "#1d2129f0"]
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    for seed in &colors {
        assert!(Color::parse_hex(&text_of(seed)).is_some());
    }
    let tables: Vec<Vec<u8>> = vec![b"{}".to_vec(), STRINGS.as_bytes().to_vec()];
    for seed in &tables {
        assert!(StringTable::from_ron("en", &text_of(seed)).is_ok());
    }
    Fuzzer::new(Some(PROBE))
        // No writer: a sheet is authored text.
        .target(Target::new("ui_style_sheet", sheets, |bytes| {
            if let Ok(sheet) = StyleSheet::parse(&text_of(bytes)) {
                let _ = sheet.uses_inherit();
                let _ = sheet.has_combinators();
                resolve_some(&sheet);
            }
        }))
        .target(Target::new("ui_color_hex", colors, |bytes| {
            if let Some(color) = Color::parse_hex(&text_of(bytes)) {
                // Eight-bit channels written back as `#rrggbbaa` read as the same channels.
                let [r, g, b, a] = color.to_rgba8();
                let again = Color::parse_hex(&format!("#{r:02x}{g:02x}{b:02x}{a:02x}")).unwrap();
                assert_eq!(again.to_rgba8(), [r, g, b, a]);
            }
        }))
        // Loaded string tables are formatted next, with and without pseudo-localisation.
        .target(Target::new("ui_string_table", tables, |bytes| {
            let Ok(table) = StringTable::from_ron("en", &text_of(bytes)) else {
                return;
            };
            let keys: Vec<LocKey> = ["menu.play", "hud.ammo", "hud.braces", "greeting", "x"]
                .iter()
                .map(|id| LocKey::from_id(id))
                .collect();
            let mut strings = Strings::new();
            strings.add(table);
            let args = [
                ("count", LocArg::Int(-3)),
                ("max", LocArg::Float(1.5)),
                ("name", LocArg::Str("Ana".into())),
            ];
            for pseudo in [PseudoLoc::Off, PseudoLoc::Expanded] {
                strings.set_pseudo(pseudo);
                for &key in &keys {
                    let _ = strings.format(key, &args);
                }
            }
            let _ = strings.audit("en");
        }))
        .run_or_panic();
}
