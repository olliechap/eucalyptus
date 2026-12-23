//! The engine's own strings and the locale settings (UI-11, reviews/ui11-ruling.md point 11):
//! every engine table is valid MessageFormat 2, a locale switch relabels screens without a
//! restart, and `ui.pseudo_loc` is read and applied. The French lines are test strings.

use std::path::Path;

use euc_reflect::settings::SettingValue;
use euc_ui::{
    add_browser_strings, add_narration_strings, sample_menu, sample_session_browser, BrowserStyle,
    Message, PseudoLoc, ReactiveCx, SessionBrowserScreen, StringTable, UiDriver, UiRootDesc,
    UiSettings, UiTree, BROWSER_BUTTON_STRINGS, BROWSER_STRINGS, BROWSER_STYLE, NARRATION_STRINGS,
    SAMPLE_BROWSER_HEIGHT, SAMPLE_BROWSER_WIDTH, SAMPLE_MENU_STRINGS, TOUCH_STRINGS,
};

fn font() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .expect("engine font")
}

#[test]
fn engine_strings_are_valid_messages() {
    let tables: [(&str, &[(&str, &str)]); 4] = [
        ("browser", &BROWSER_STRINGS),
        ("browser buttons", &BROWSER_BUTTON_STRINGS),
        ("touch", &TOUCH_STRINGS),
        ("sample menu", &SAMPLE_MENU_STRINGS),
    ];
    for (name, lines) in tables {
        for (id, text) in lines {
            if let Err(err) = Message::parse(text) {
                panic!("{name} string {id} is not a valid message: {err}");
            }
        }
    }
    // The browser rows read their arguments as `$name`, never as the old `{name}` literal.
    let row = BROWSER_STRINGS
        .iter()
        .find(|(id, _)| *id == "sessions.row")
        .unwrap();
    assert_eq!(
        Message::parse(row.1).unwrap().variables(),
        ["cap", "mode", "name", "ping", "players", "region"]
    );
}

#[test]
fn narration_strings_are_valid_messages() {
    let mut table = StringTable::new("en");
    add_narration_strings(&mut table).expect("each phrase parses");
    assert_eq!(table.len(), NARRATION_STRINGS.len());
    for (id, text) in NARRATION_STRINGS {
        let message = Message::parse(text).unwrap();
        for v in message.variables() {
            assert!(
                ["label", "value", "percent"].contains(&v.as_str()),
                "{id} reads ${v}, which narration does not give"
            );
        }
    }
}

/// `lines` in `locale`, with `swap` replacing some texts: a translation written for the test.
fn table(locale: &str, lines: &[(&str, &str)], swap: &[(&str, &str)]) -> StringTable {
    let mut t = StringTable::new(locale);
    for (id, text) in lines {
        let text = swap.iter().find(|(s, _)| s == id).map_or(*text, |(_, t)| t);
        t.insert(id, text).unwrap();
    }
    t
}

#[test]
fn locale_switch_relabels_the_sample_menu_and_browser() {
    let mut menu = UiDriver::new(sample_menu(font(), 320, 240).unwrap(), ReactiveCx::new());
    menu.step(&[]);
    assert_eq!(menu.text("#play")[0].1, "Play");
    menu.tree.strings_mut().add(table(
        "fr",
        &SAMPLE_MENU_STRINGS,
        &[
            ("sample.menu.title", "Menu principal"),
            ("sample.menu.play", "Jouer"),
            ("sample.menu.options", "Options"),
            ("sample.menu.subtitles", "Sous-titres"),
            ("sample.menu.quit", "Quitter"),
        ],
    ));
    menu.tree.strings_mut().set_locale("fr").unwrap();
    menu.step(&[]);
    assert_eq!(menu.text("#title")[0].1, "Menu principal");
    assert_eq!(menu.text("#play")[0].1, "Jouer");
    assert_eq!(menu.text("#quit")[0].1, "Quitter");
    assert!(menu.tree.strings().take_missing().is_empty());

    let mut ui = UiTree::new(UiRootDesc {
        width: SAMPLE_BROWSER_WIDTH as f32,
        height: SAMPLE_BROWSER_HEIGHT as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(BROWSER_STYLE).unwrap();
    add_browser_strings(&mut ui, "en").unwrap();
    let all: Vec<(&str, &str)> = BROWSER_STRINGS
        .iter()
        .chain(&BROWSER_BUTTON_STRINGS)
        .copied()
        .collect();
    ui.strings_mut().add(table(
        "fr",
        &all,
        &[
            ("sessions.title", "Parties"),
            ("sessions.join", "Rejoindre"),
            (
                "sessions.row",
                "{$name}  {$mode}  {$region}  {$players}/{$cap}  {$ping :integer} ms",
            ),
        ],
    ));
    let mut driver = UiDriver::new(ui, ReactiveCx::new());
    let model = sample_session_browser();
    let mut screen = SessionBrowserScreen::new(BrowserStyle::default());
    screen.show(&mut driver.tree, &model).unwrap();
    driver.step(&[]);
    assert_eq!(driver.text(".sessions-title")[0].1, "Sessions");
    driver.tree.strings_mut().set_locale("fr").unwrap();
    screen.show(&mut driver.tree, &model).unwrap();
    driver.step(&[]);
    assert_eq!(driver.text(".sessions-title")[0].1, "Parties");
    let rows: Vec<String> = driver
        .text(".sessions-row")
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert!(
        rows.iter()
            .any(|r| r.starts_with("Session C  Versus  eu-west  5/8  31 ms")),
        "{rows:?}"
    );
    assert!(driver.tree.strings().take_missing().is_empty());
}

#[test]
fn pseudo_loc_setting_is_read_and_applied() {
    let read = |value: &str| {
        UiSettings::from_settings(|key| {
            (key == euc_ui::PSEUDO_LOC_KEY).then(|| SettingValue::Text(value.into()))
        })
        .pseudo_loc
    };
    assert_eq!(read("expanded"), PseudoLoc::Expanded);
    assert_eq!(read("off"), PseudoLoc::Off);
    // `rtl` waits for UI-32's `PseudoLoc::Rtl`.
    assert_eq!(read("rtl"), PseudoLoc::Off);
    assert_eq!(UiSettings::default().pseudo_loc, PseudoLoc::Off);

    let mut menu = UiDriver::new(sample_menu(font(), 320, 240).unwrap(), ReactiveCx::new());
    let settings = UiSettings {
        pseudo_loc: PseudoLoc::Expanded,
        ..UiSettings::default()
    };
    settings.apply(&mut menu.tree, 1.0).unwrap();
    menu.step(&[]);
    assert_eq!(menu.text("#play")[0].1, "[Pláy~~]");
    let settings = UiSettings::default();
    settings.apply(&mut menu.tree, 1.0).unwrap();
    menu.step(&[]);
    assert_eq!(menu.text("#play")[0].1, "Play");
}

#[test]
fn an_empty_locale_setting_follows_the_system() {
    let mut menu = UiDriver::new(sample_menu(font(), 320, 240).unwrap(), ReactiveCx::new());
    menu.tree.strings_mut().add(table(
        "fr",
        &SAMPLE_MENU_STRINGS,
        &[("sample.menu.play", "Jouer")],
    ));
    let mut play = |settings: &UiSettings, system: &[&str]| {
        let system: Vec<String> = system.iter().map(|s| s.to_string()).collect();
        settings
            .apply_with_locales(&mut menu.tree, 1.0, &system)
            .unwrap();
        menu.step(&[]);
        let locale = menu.tree.strings().locale().to_string();
        (locale, menu.text("#play")[0].1.clone())
    };
    let is = |locale: &str, text: &str| (locale.to_string(), text.to_string());
    let auto = UiSettings::default();
    assert_eq!(
        play(&auto, &["ja-JP", "fr-CA", "en-US"]),
        is("fr-CA", "Jouer")
    );
    assert_eq!(play(&auto, &["en-GB", "fr"]), is("en-GB", "Play"));
    // No table for any of them, or a system that names none: the source table.
    assert_eq!(play(&auto, &["fr"]), is("fr", "Jouer"));
    assert_eq!(play(&auto, &["ja-JP"]), is("en", "Play"));
    assert_eq!(play(&auto, &["fr"]), is("fr", "Jouer"));
    assert_eq!(play(&auto, &[]), is("en", "Play"));
    // The player's own choice wins.
    let chosen = UiSettings {
        locale: "fr".into(),
        ..UiSettings::default()
    };
    assert_eq!(play(&chosen, &["en-GB"]), is("fr", "Jouer"));
}
