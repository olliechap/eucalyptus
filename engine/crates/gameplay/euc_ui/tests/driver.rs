//! The UI driver: key presses reach the sample menu through the action map and the input
//! bridge, as a player's keyboard does.

use std::path::Path;

use euc_ui::{
    sample_menu, ReactiveCx, UiAction, UiDriver, UiKey, SAMPLE_HEIGHT, SAMPLE_MENU_BUTTONS,
    SAMPLE_WIDTH,
};

fn menu() -> UiDriver {
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .expect("engine font");
    UiDriver::new(
        sample_menu(font, SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap(),
        ReactiveCx::new(),
    )
}

fn focused_id(driver: &UiDriver) -> Option<String> {
    driver
        .dump()
        .into_iter()
        .find(|n| n.focused)
        .and_then(|n| n.id)
}

#[test]
fn presses_move_focus_and_activate_through_the_bridge() {
    let mut driver = menu();
    assert_eq!(focused_id(&driver), None);
    for (step, id) in SAMPLE_MENU_BUTTONS.iter().enumerate() {
        assert!(driver.press(UiKey::Down).is_empty());
        assert_eq!(focused_id(&driver).as_deref(), Some(*id), "step {step}");
    }
    // The bottom stops the cursor.
    driver.press(UiKey::Down);
    assert_eq!(focused_id(&driver).as_deref(), Some("quit"));
    driver.press(UiKey::Up);
    let toggle = driver.dump().into_iter().find(|n| n.focused).unwrap();
    assert_eq!(
        (toggle.id.as_deref(), toggle.checked),
        (Some("subtitles"), Some(true))
    );
    let sent = driver.press(UiKey::Accept);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].id.as_deref(), Some("subtitles"));
    assert!(matches!(sent[0].action, UiAction::Changed(_)));
    assert_eq!(
        driver
            .dump()
            .into_iter()
            .find(|n| n.focused)
            .unwrap()
            .checked,
        Some(false)
    );

    assert_eq!(
        driver.focus("#play").map(|n| driver.tree.node_id(n)),
        Some(Some("play"))
    );
    let sent = driver.press(UiKey::Accept);
    assert_eq!(
        (sent[0].id.as_deref(), &sent[0].action),
        (Some("play"), &UiAction::Activated)
    );
    // Holding nothing between presses: one press is one activation.
    assert!(driver.step(&[]).is_empty());
    assert!(driver.focus("#title").is_none(), "text takes no focus");
    assert!(driver.focus("#nope").is_none());
}

#[test]
fn dump_and_text_read_the_tree() {
    let mut driver = menu();
    let dump = driver.dump();
    assert_eq!(dump[0].widget, "Screen");
    assert_eq!(dump[0].depth, 1);
    let labels: Vec<_> = dump.iter().filter_map(|n| n.label.clone()).collect();
    assert_eq!(
        labels,
        ["Main menu", "Play", "Options", "Subtitles", "Quit"]
    );
    assert!(dump.iter().filter(|n| n.focusable).count() == 4);
    assert!(dump.iter().all(|n| n.rect.w > 0.0));
    assert_eq!(driver.text("#title")[0].1, "Main menu");
    assert_eq!(driver.text("Button").len(), 3);

    // Back closes the menu; the tree then stops taking input.
    let sent = driver.press(UiKey::Back);
    assert!(
        sent.iter().any(|c| c.action == UiAction::Closed),
        "{sent:?}"
    );
    assert!(!driver.tree.wants_input());
}
