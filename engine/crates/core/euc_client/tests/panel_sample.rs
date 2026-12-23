//! KERN-46: the sample game whose UI goes through `Client::update_ui`, on a headless GPU device
//! as a 2D game builds it: a monospace panel over the empty canvas, and the touch controls' "turn
//! your phone" prompt on an upright window while touch is in use.

use euc_client::{frame, start_game, Client, ClientDesc, PanelSample};
use euc_ui::{TextAlign, MONO_FAMILY};

fn desc(width: u32, height: u32) -> ClientDesc {
    let mut desc = ClientDesc::new("Panel Sample", "panel-sample");
    desc.width = width;
    desc.height = height;
    desc.two_d()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_client_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_sample_draws_a_monospace_panel_through_update_ui() {
    let dir = temp("panel_sample");
    let path = dir.join("panel.png");
    let client = Client::headless_for_test(desc(640, 360)).unwrap();
    let (mut client, mut sample) = start_game(client, |client| {
        PanelSample::new(client).map(|s| s.with_shot(Some(path.clone())))
    })
    .unwrap();
    assert!(!frame(&mut client, &mut sample).unwrap(), "a shot quits");
    assert!(path.is_file());

    // The panel's text is in the monospace font, 13 px, and its rows line up.
    let ui = sample.ui();
    let rows = ui.children(sample.panel());
    assert_eq!(rows.len(), 3);
    let style = ui.shown_style(rows[0]).unwrap().clone();
    assert_eq!(style.font_size, 13.0);
    let mono = ui.text().find_font(&style.font_family, None).unwrap();
    assert_eq!(ui.text().font_family(mono), Some(MONO_FAMILY));
    let labels: Vec<String> = rows.iter().map(|r| ui.label(*r).unwrap()).collect();
    assert!(labels[0].starts_with("frame "), "{labels:?}");
    assert!(labels[2].ends_with("640x360"), "{labels:?}");
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| {
            let mut text = euc_ui::TextSystem::new();
            text.add_font("mono", euc_ui::MONO_FONT.to_vec()).unwrap();
            text.layout(l, 13.0, None, TextAlign::Start).width / l.chars().count() as f32
        })
        .collect();
    assert!(
        widths.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-3),
        "{widths:?}"
    );
    assert!(!sample.touch().prompt_shown(), "a landscape window");

    // Drawn: the panel's dark box over the light floor tile at the top left, with text in it.
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), (640, 360));
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    assert_eq!(px(2, 2), [96, 104, 92], "the floor outside the panel");
    let panel = ui.layout_rect(sample.panel()).unwrap();
    let inside = px(panel.x as u32 + 2, panel.y as u32 + 2);
    assert!(
        inside.iter().all(|c| *c < 60),
        "the panel's background: {inside:?}"
    );
    let bright = (panel.y as u32..(panel.y + panel.h) as u32)
        .flat_map(|y| (panel.x as u32..(panel.x + panel.w) as u32).map(move |x| (x, y)))
        .filter(|(x, y)| px(*x, *y).iter().all(|c| *c > 150))
        .count();
    assert!(bright > 40, "the text is drawn: {bright} bright pixels");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_upright_window_shows_the_turn_prompt() {
    let client = Client::headless_for_test(desc(360, 640)).unwrap();
    let (mut client, mut sample) = start_game(client, PanelSample::new).unwrap();
    // A narrow window with no touch in use (a desktop's) is not asked to turn (UI-25).
    assert!(frame(&mut client, &mut sample).unwrap(), "a frame of play");
    assert!(!sample.touch().prompt_shown());
    // Touch in use: asked.
    client
        .input
        .runtime
        .map
        .set_touch_controls(euc_input::TouchControls::On);
    assert!(frame(&mut client, &mut sample).unwrap());
    assert!(sample.touch().prompt_shown());
    let prompt = sample.ui().layout_rect(sample.touch().prompt()).unwrap();
    assert_eq!((prompt.w, prompt.h), (360.0, 640.0));
}

/// UI-42: the client moves animations by the frame's time, but not when the game already did.
#[test]
fn update_ui_advances_animations_once() {
    use euc_ui::{Panel, ReactiveCx, ScreenLayer, UiAction, UiRootDesc, UiTree};
    let mut client = Client::headless_for_test(desc(320, 180)).unwrap();
    let mut ui = UiTree::new(UiRootDesc {
        width: 320.0,
        height: 180.0,
        scale: 1.0,
    });
    ui.add_style_sheet(
        "@keyframes in { from { opacity: 0; } to { opacity: 1; } } .in { animation: in 1s; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    let panel = ui.insert(hud, Panel).unwrap();
    ui.add_class(panel, "in");
    let opacity = |ui: &UiTree| ui.shown_style(panel).unwrap().opacity;
    client.update_ui(&mut ui, &mut cx, 0.25);
    let first = opacity(&ui);
    client.update_ui(&mut ui, &mut cx, 0.25);
    assert!((opacity(&ui) - first - 0.25).abs() < 1e-3, "{first}");

    // The game's own `advance`, even of nothing, stands for that frame.
    let held = opacity(&ui);
    ui.advance(0.0);
    client.update_ui(&mut ui, &mut cx, 0.25);
    assert_eq!(opacity(&ui), held);

    let mut ends = 0;
    for _ in 0..8 {
        let out = client.update_ui(&mut ui, &mut cx, 0.25);
        ends += out
            .commands
            .iter()
            .filter(|c| c.action == UiAction::AnimationEnded("in".into()))
            .count();
    }
    assert_eq!(ends, 1);
    assert_eq!(opacity(&ui), 1.0);
}
