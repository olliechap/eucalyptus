//! VER-60: the touch page draws, on each path, a frame with the controls shown and the prompt
//! hidden in a landscape window, and the prompt shown in an upright one once touch is in use.

use euc_client::{start_game, Client, ClientDesc};
use euc_input::TouchControls;
use euc_reflect::settings::SettingValue;
use web_touch::{input, Path, TouchPage};

fn client(width: u32, height: u32) -> Client {
    let mut desc = ClientDesc::new("Touch page", "web-touch").two_d();
    desc.width = width;
    desc.height = height;
    desc.input = input();
    Client::headless(desc).unwrap()
}

fn paths() -> Vec<Path> {
    let mut paths = vec![Path::Canvas];
    if Path::FIRST != Path::Canvas {
        paths.insert(0, Path::FIRST);
    }
    paths
}

fn page(width: u32, height: u32, path: Path) -> (Client, TouchPage) {
    let (mut client, mut page) =
        start_game(client(width, height), |c| TouchPage::new(c, path)).unwrap();
    // Touch in use, as on a phone after its first touch.
    client
        .input
        .runtime
        .map
        .set_touch_controls(TouchControls::On);
    page.set_path(path);
    page.draw_once(&mut client).unwrap();
    (client, page)
}

#[test]
fn a_landscape_window_shows_the_controls_and_no_prompt() {
    for path in paths() {
        let (client, page) = page(640, 360, path);
        assert_eq!(page.path(), path);
        let view = client.input.touch_view();
        assert!(view.shown, "{path:?}: touch in use shows the controls");
        assert_eq!(view.buttons.len(), 3);
        assert!(!page.prompt_shown(&client), "{path:?}");
        assert!(page.rows()[0].starts_with("pointer"), "{:?}", page.rows());
        let (w, h, rgba) = client.capture().unwrap();
        assert_eq!((w, h), (640, 360));
        // `EUC_TOUCH_DUMP=dir` saves each frame, to look at what the test checks.
        if let Some(dir) = std::env::var_os("EUC_TOUCH_DUMP") {
            let path = std::path::Path::new(&dir).join(format!("touch-{path:?}-{w}x{h}.png"));
            euc_verify::image::Image::new(w, h, rgba.clone())
                .unwrap()
                .save_png(&path)
                .unwrap();
        }
        let px = |x: f32, y: f32| {
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        // The corner button's disc is drawn over the floor.
        let button = view.buttons[0].center;
        let floor = [px(w as f32 - 2.0, 2.0), px(w as f32 - 18.0, 2.0)];
        assert!(
            !floor.contains(&px(button.x, button.y)),
            "{path:?}: the button is drawn at {button:?}"
        );
        // The rows' dark box at the top left.
        let inside = px(14.0, 14.0);
        assert!(inside.iter().all(|c| *c < 60), "{path:?}: panel {inside:?}");
    }
}

#[test]
fn an_upright_window_shows_the_prompt_once_touch_is_in_use() {
    for path in paths() {
        let (client, page) = page(360, 640, path);
        assert!(page.prompt_shown(&client), "{path:?}");
        let (w, h, rgba) = client.capture().unwrap();
        assert_eq!((w, h), (360, 640));
        if let Some(dir) = std::env::var_os("EUC_TOUCH_DUMP") {
            let path = std::path::Path::new(&dir).join(format!("touch-{path:?}-{w}x{h}.png"));
            euc_verify::image::Image::new(w, h, rgba.clone())
                .unwrap()
                .save_png(&path)
                .unwrap();
        }
        // The prompt covers the window: the floor's tiles are gone at the corners.
        let px = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        assert_eq!(
            px(w - 2, h - 2),
            px(w - 18, h - 2),
            "{path:?}: one flat prompt"
        );
    }
}

/// The rows a tap cycles stay clear of the stick's region and the buttons, at both `ui.scale`
/// values the scale row gives, so a finger on a row is never a finger on a control; the layout is
/// `thumb_layout`'s own.
#[test]
fn the_rows_that_take_taps_are_clear_of_the_controls() {
    for path in paths() {
        for scale in [1.0, 1.5] {
            let (mut client, mut page) = page(640, 360, path);
            client
                .settings
                .apply("ui.scale", SettingValue::Float(scale))
                .unwrap();
            client.apply_settings();
            page.draw_once(&mut client).unwrap();
            let layout = client.input.runtime.map.touch_layout().clone();
            let stick = layout.sticks[0].region;
            assert_eq!(
                stick.min.y, 120.0,
                "{path:?}: thumb_layout's region, unchanged"
            );
            let rects = page.row_rects(&client);
            let cycles = &rects[rects.len() - 5..];
            for (i, [x, y, w, h]) in cycles.iter().enumerate() {
                assert!(*w > 0.0 && *h > 0.0, "{path:?} {scale}: row {i} has no box");
                let overlaps_stick = *x < stick.max.x && x + w > stick.min.x && y + h > stick.min.y;
                assert!(
                    !overlaps_stick,
                    "{path:?} {scale}: row {i} {:?} meets the stick's region",
                    [x, y, w, h]
                );
                for (b, button) in layout.buttons.iter().enumerate() {
                    let cx = button.center.x.clamp(*x, x + w);
                    let cy = button.center.y.clamp(*y, y + h);
                    let d =
                        ((cx - button.center.x).powi(2) + (cy - button.center.y).powi(2)).sqrt();
                    assert!(
                        d > button.radius_px,
                        "{path:?} {scale}: row {i} meets button {b}"
                    );
                }
                assert!(
                    x + w <= 640.0 && *x >= 0.0,
                    "{path:?} {scale}: row {i} off the window"
                );
            }
        }
    }
}
