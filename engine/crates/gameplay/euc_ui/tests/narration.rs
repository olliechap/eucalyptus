//! Menu narration of the engine's sample menu (UI-31): what a player hears, with no voice.

use std::path::Path;

use euc_ui::{
    sample_menu, ReactiveCx, ScreenLayer, Subtitle, TextSource, Toast, UiDriver, UiKey, Utterance,
    SAMPLE_HEIGHT, SAMPLE_WIDTH,
};

fn say(text: &str, interrupt: bool) -> Utterance {
    Utterance {
        text: text.into(),
        language: "en".into(),
        interrupt,
    }
}

#[test]
fn the_sample_menu_narrates() {
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .expect("engine font");
    let mut tree = sample_menu(font, SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap();
    // The sample names no screen: a game that wants the title read names its own.
    let screen = tree.find("Screen")[0];
    tree.set_a11y_label(screen, Some(TextSource::key("sample.menu.title")));
    let mut driver = UiDriver::new(tree, ReactiveCx::new());
    // Nothing has focus until the player moves.
    assert_eq!(driver.narrate(), []);
    driver.press(UiKey::Down);
    assert_eq!(
        driver.narrate(),
        [say("Main menu", true), say("Play, button", false)]
    );
    assert_eq!(driver.narrate(), []);
    driver.press(UiKey::Down);
    driver.press(UiKey::Down);
    assert_eq!(driver.narrate(), [say("Subtitles, on", true)]);
    driver.press(UiKey::Accept);
    assert_eq!(driver.narrate(), [say("off", true)]);

    // A toast is read over the menu when the reading is done; a subtitle never is.
    let (_, hud) = driver.tree.push_screen(ScreenLayer::Hud);
    let raw = |t: &str| TextSource::Raw(t.into());
    let toast = Toast::new(raw("Game saved"));
    driver.tree.insert(hud, toast).unwrap();
    let subtitle = Subtitle::new(raw("Guard"), raw("Hold the door!"));
    driver.tree.insert(hud, subtitle).unwrap();
    driver.step(&[]);
    assert_eq!(driver.narrate(), [say("Game saved", false)]);
}
