//! The game client on a headless GPU device (lavapipe on a machine with none): the standard
//! features, the player's settings, the starter scene and its screenshot. These need the world
//! features; `client_2d.rs` holds the tests a 2D build (no `world` feature) runs.

#![cfg(feature = "world")]

use euc_client::{
    frame, start_game, Camera, Client, ClientDesc, EmptyCanvas, EmptyScene, Game, SettingsStep,
    FEATURES, FEATURES_2D, FEATURES_WORLD_2D, OFFSCREEN_VIEW, SHOT_WARM_FRAMES,
};
use euc_kernel::LatencyPoint;
use euc_math::WorldPos;
use euc_settings::{Page, PlayerSettingsDesc, ScreenCommand};

fn desc() -> ClientDesc {
    let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
    desc.width = 160;
    desc.height = 90;
    desc
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_client_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_client_draws_with_the_standard_features_and_the_players_settings() {
    let mut desc = desc();
    desc.settings = PlayerSettingsDesc::rows(&["snd.master_db", "ui.scale"]);
    let mut client = Client::headless_for_test(desc).unwrap();
    let features: Vec<&str> = client
        .renderer
        .features()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in FEATURES {
        assert!(features.contains(&name), "{name} in {features:?}");
    }
    assert!(client.offscreen() && client.window().is_none() && client.audio.is_some());
    assert_eq!(client.size(), (160, 90));
    assert_eq!(client.scale_factor(), 1.0);
    // The player's rows the game honours read through; the rest stay unset.
    client.apply_settings();
    assert!(client.settings.value("snd.master_db").is_some());
    assert_eq!(client.settings.value("snd.music_db"), None);
    // An offscreen client never takes the cursor.
    client.capture_cursor(true);
    assert!(!client.cursor_captured());
    assert_eq!(client.mouse_look(), euc_client::MouseLook::Off);
    // The Settings screen moves between pages and leaves.
    assert_eq!(
        client.run_settings(ScreenCommand::Page(Page::Audio), Page::Display),
        SettingsStep::Page(Page::Audio)
    );
    assert_eq!(
        client.run_settings(ScreenCommand::Back, Page::Audio),
        SettingsStep::Leave
    );
    let state = client.settings_screen(Page::Audio);
    assert!(!state.view.rows.is_empty());
    // A frame draws offscreen, and only offscreen frames are captured.
    let camera = Camera::looking_at(
        WorldPos(euc_math::DVec3::new(0.0, 2.0, 6.0)),
        WorldPos::ORIGIN,
        1.0,
    );
    client.render(&camera, None).unwrap();
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h, rgba.len()), (160, 90, 160 * 90 * 4));
    assert!(client.renderer.capture(OFFSCREEN_VIEW).is_ok());
}

/// The mean of a band of rows, as RGB.
fn band(rgba: &[u8], width: u32, rows: std::ops::Range<u32>) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    let mut n = 0.0;
    for y in rows {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            for c in 0..3 {
                sum[c] += f32::from(rgba[i + c]);
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n)
}

/// KERN-59: the renderer's pipelines compile together on other threads while the client is made,
/// so its thread waits for none of them, and the first frame does not make lighting again for
/// the shading models of the characters and materials.
#[test]
fn a_client_compiles_its_pipelines_on_other_threads() {
    let mut client = Client::headless_for_test(desc()).unwrap();
    let blocking = |client: &Client| {
        let stats = client.renderer.device().pipeline_cache().stats();
        (stats.blocking_compiles, stats.background_compiles)
    };
    let (here, there) = blocking(&client);
    assert_eq!(here, 0, "compiled on the client's own thread");
    assert!(there > 90, "{there} compiled on the batch's threads");
    let camera = Camera::new(WorldPos::ORIGIN, euc_math::Quat::IDENTITY, 1.0);
    client.render(&camera, None).unwrap();
    // The renderer's own lighting and debug view follow the models on the first frame; the
    // lighting feature's resolves, the slowest of all, do not.
    assert!(blocking(&client).0 <= 4, "{:?}", blocking(&client));
}

#[test]
fn the_empty_scene_shows_a_lit_ground_under_a_sky_and_saves_a_shot() {
    let dir = temp("starter");
    let path = dir.join("starter.png");
    let client = Client::headless_for_test(desc()).unwrap();
    let (mut client, mut scene) = start_game(client, |client| {
        EmptyScene::new(client).map(|scene| scene.with_shot(Some(path.clone())))
    })
    .unwrap();
    // The shot draws its warm frames and the capture, then quits.
    assert!(!frame(&mut client, &mut scene).unwrap());
    let png = std::fs::read(&path).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert!(client.time >= SHOT_WARM_FRAMES as f32 / 60.0 - 1e-4);
    let (w, h, rgba) = client.capture().unwrap();
    let sky = band(&rgba, w, 0..h / 6);
    let ground = band(&rgba, w, h * 5 / 6..h);
    // A blue sky over a lit ground: neither black, nor one flat colour.
    assert!(sky[2] > sky[0], "sky {sky:?}");
    assert!(sky.iter().sum::<f32>() > 150.0, "sky {sky:?}");
    assert!(ground.iter().sum::<f32>() > 30.0, "ground {ground:?}");
    assert!(
        (sky[2] - ground[2]).abs() > 10.0,
        "sky {sky:?} ground {ground:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_2d_client_draws_the_pixel_canvas_and_has_no_3d_features() {
    let dir = temp("canvas");
    let path = dir.join("canvas.png");
    let mut desc = desc().two_d();
    desc.width = 640;
    desc.height = 360;
    let client = Client::headless_for_test(desc).unwrap();
    let names: Vec<&str> = client
        .renderer
        .features()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    for name in FEATURES_2D {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(client.features.world().is_err() && client.features.canvas().is_ok());
    assert!(
        EmptyScene::new(&mut Client::headless_for_test(self::desc().two_d()).unwrap()).is_err()
    );
    let (mut client, mut scene) = start_game(client, |client| {
        EmptyCanvas::new(client).map(|s| s.with_shot(Some(path.clone())))
    })
    .unwrap();
    assert!(!frame(&mut client, &mut scene).unwrap());
    assert!(path.is_file());
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), (640, 360));
    // 320x180 at exactly 2x: the top-left 2x2 pixels are one canvas pixel of the light tile.
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    assert_eq!(px(0, 0), px(1, 1));
    assert_eq!(px(0, 0), [96, 104, 92]);
    assert_eq!(px(32, 0), [80, 88, 78]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The last frame ran every canvas pass after the last post pass and before the UI's pass. The
/// canvas is at its own insertion point (REND-23), so this holds whatever order the features
/// were added in.
fn canvas_draws_between_post_and_ui(client: &Client) {
    let passes = &client.renderer.last_report().passes;
    let last = |f: &dyn Fn(&str) -> bool| passes.iter().rposition(|p| f(p));
    let first = |f: &dyn Fn(&str) -> bool| passes.iter().position(|p| f(p));
    let is_canvas = |p: &str| p.contains("renderer.canvas2d");
    let post = last(&|p| p.contains("/post.")).expect("a post pass");
    let ui =
        first(&|p| p.ends_with(&format!("/{}", euc_ui::UiFeature::NAME))).expect("the UI pass");
    let (start, end) = (first(&is_canvas).unwrap(), last(&is_canvas).unwrap());
    assert!(post < start && end < ui, "{passes:?}");
}

#[test]
fn a_client_with_both_draws_the_canvas_over_the_world_or_instead_of_it() {
    use euc_renderer::{CanvasFrame, CanvasQuad};
    let mut client = Client::headless_for_test(desc().two_d_with_world()).unwrap();
    let names: Vec<&str> = client
        .renderer
        .features()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    for name in FEATURES_WORLD_2D {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(client.features.world().is_ok() && client.features.canvas().is_ok());
    let canvas = client.features.canvas().unwrap().clone();
    let red = canvas.add_texture(1, 1, vec![255, 0, 0, 255]).unwrap();
    let _scene = EmptyScene::new(&mut client).unwrap();
    let px = |rgba: &[u8], w: u32, x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    // An overlay: a red square in the corner, and the lit scene everywhere else.
    let mut frame = CanvasFrame::new(160, 90).over_world();
    frame.push(CanvasQuad::new(red, [0, 0, 1, 1], [0, 0]).sized([16, 16]));
    canvas.submit(frame);
    client.render(&EmptyScene::camera(0.0), None).unwrap();
    // The canvas draws after post and before the UI, by its insertion point (REND-23).
    canvas_draws_between_post_and_ui(&client);
    let (w, _, rgba) = client.capture().unwrap();
    assert_eq!(px(&rgba, w, 4, 4), [255, 0, 0]);
    let sky = px(&rgba, w, 120, 4);
    assert!(sky[2] > sky[0] && sky.iter().map(|&c| u32::from(c)).sum::<u32>() > 150);
    // A frame that is not an overlay covers the world with its background.
    let mut frame = CanvasFrame::new(160, 90);
    frame.clear = [0.0, 0.0, 0.0, 1.0];
    canvas.submit(frame);
    client.render_2d(None).unwrap();
    let (w, _, rgba) = client.capture().unwrap();
    assert_eq!(px(&rgba, w, 120, 4), [0, 0, 0]);
}

/// A canvas overlay over the world survives a device loss: the new canvas feature still draws
/// over the world (KERN-17's `over_world_with`), so a pixel outside the quad shows the world, not
/// the canvas's background.
#[test]
fn canvas_overlay_survives_recovery_over_the_world() {
    use euc_renderer::{CanvasFrame, CanvasQuad};
    let mut client = Client::headless_for_test(desc().two_d_with_world()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let red = canvas.add_texture(1, 1, vec![255, 0, 0, 255]).unwrap();
    let _scene = EmptyScene::new(&mut client).unwrap();
    let mut frame = CanvasFrame::new(160, 90).over_world();
    frame.clear = [0.0, 0.0, 0.0, 1.0];
    frame.push(CanvasQuad::new(red, [0, 0, 1, 1], [0, 0]).sized([16, 16]));
    canvas.submit(frame);
    let px = |client: &Client, x: u32, y: u32| {
        let (w, _, rgba) = client.capture().unwrap();
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let camera = EmptyScene::camera(0.0);
    client.render(&camera, None).unwrap();
    assert_eq!(px(&client, 4, 4), [255, 0, 0]);
    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    client.render(&camera, None).unwrap();
    assert!(client.take_device_lost().is_some());
    // The world reloads its own content after a loss; the canvas restores itself.
    let _scene = EmptyScene::new(&mut client).unwrap();
    client.render(&camera, None).unwrap();
    // The new canvas still draws after post and before the UI, as an overlay must.
    canvas_draws_between_post_and_ui(&client);
    assert_eq!(px(&client, 4, 4), [255, 0, 0]);
    let sky = px(&client, 120, 4);
    assert!(
        sky[2] > sky[0] && sky.iter().map(|&c| u32::from(c)).sum::<u32>() > 150,
        "the world shows outside the quad: {sky:?}"
    );
}

/// A game that counts its frames and quits after three.
struct Count {
    frames: u32,
    started: bool,
}

impl Game for Count {
    fn start(&mut self, client: &mut Client) -> Result<(), String> {
        self.started = client.settings.value("ui.scale").is_some();
        Ok(())
    }

    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let dt = client.begin_frame();
        assert!((0.0..=euc_client::MAX_FRAME_S).contains(&dt));
        client.input.sample(false);
        self.frames += 1;
        client.render(&EmptyScene::camera(client.time), None)?;
        Ok(self.frames < 3)
    }
}

#[test]
fn a_game_starts_after_the_settings_and_runs_frame_by_frame() {
    let client = Client::headless_for_test(desc()).unwrap();
    let (mut client, mut game) = start_game(client, |_| {
        Ok(Count {
            frames: 0,
            started: false,
        })
    })
    .unwrap();
    assert!(game.started, "start comes after the settings are applied");
    while frame(&mut client, &mut game).unwrap() {}
    assert_eq!(game.frames, 3);
    // Each frame marks its input sample and render submit; offscreen frames never present.
    let latency = *client.latency();
    assert_eq!(
        latency.frame, 2,
        "the third frame finishes on the next input sample"
    );
    let submit = latency.between(LatencyPoint::InputSample, LatencyPoint::RenderSubmit);
    assert!(submit.is_some());
    assert_eq!(latency.get(LatencyPoint::Present), None);
    // A capture needs an offscreen client; a shot refuses a window but runs offscreen.
    let dir = temp("count");
    let path = dir.join("count.png");
    client
        .shot(&path, 2, 0.5, |client, capture| {
            client.render(&EmptyScene::camera(client.time), capture)
        })
        .unwrap();
    assert!(path.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two fixed ticks fall due each frame, and run as far as Play lets them.
struct Ticker {
    ticks: u64,
}

impl Game for Ticker {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        self.ticks += u64::from(client.play_ticks(2));
        client.render(&EmptyScene::camera(client.time), None)?;
        Ok(true)
    }
}

/// A writer the test reads back: the Play link's stdout.
#[derive(Clone, Default)]
struct Lines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Lines {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[test]
fn client_pauses_and_steps_under_play() {
    use euc_kernel::pie::{PieArgs, PieGame, PieLink};
    use std::io::Write;
    use std::time::{Duration, Instant};

    let (reader, mut studio) = std::io::pipe().unwrap();
    let out = Lines::default();
    let hello = PieGame::new("Ticker", 60)
        .window_pauses(true)
        .hello(&PieArgs::default(), true);
    assert!(hello.window && hello.pause && hello.step);
    let link = PieLink::with_io(&hello, std::io::BufReader::new(reader), out.clone());
    let client = Client::headless_for_test(desc().play(link, false)).unwrap();
    let (mut client, mut game) = start_game(client, |_| Ok(Ticker { ticks: 0 })).unwrap();
    // Runs frames until `done`, then `more` frames after it.
    let run_until =
        |client: &mut Client, game: &mut Ticker, done: &dyn Fn(&Client, u64) -> bool, more: u32| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done(client, game.ticks) {
                assert!(
                    Instant::now() < deadline,
                    "timed out at {} ticks",
                    game.ticks
                );
                assert!(frame(client, game).unwrap());
                std::thread::sleep(Duration::from_millis(2));
            }
            for _ in 0..more {
                assert!(frame(client, game).unwrap());
            }
        };

    run_until(&mut client, &mut game, &|_, ticks| ticks >= 4, 0);
    writeln!(studio, "pause").unwrap();
    run_until(&mut client, &mut game, &|client, _| client.play_paused(), 0);
    let held = game.ticks;
    run_until(&mut client, &mut game, &|_, _| true, 5);
    assert_eq!(
        game.ticks, held,
        "pause holds the tick count while frames go on"
    );

    writeln!(studio, "step 3").unwrap();
    run_until(&mut client, &mut game, &|_, ticks| ticks > held, 5);
    assert_eq!(
        game.ticks,
        held + 3,
        "a step runs exactly the ticks asked for"
    );
    assert_eq!(client.play_tick(), Some(held + 3));
    assert!(client.play_paused());
    assert!(
        out.text()
            .contains(&format!("\"tick\":{},\"paused\":true", held + 3)),
        "the end of the step is reported: {}",
        out.text()
    );

    writeln!(studio, "resume").unwrap();
    run_until(&mut client, &mut game, &|_, ticks| ticks > held + 3, 0);
    assert!(!client.play_paused());

    writeln!(studio, "eject").unwrap();
    run_until(
        &mut client,
        &mut game,
        &|client, _| client.play_ejected(),
        0,
    );
    assert!(!client.play_paused(), "eject leaves the game running");
    writeln!(studio, "possess").unwrap();
    run_until(
        &mut client,
        &mut game,
        &|client, _| !client.play_ejected(),
        0,
    );
    let text = out.text();
    assert!(
        text.contains("{\"pie\":\"camera\",\"ejected\":true}"),
        "{text}"
    );
    assert!(
        text.contains("{\"pie\":\"camera\",\"ejected\":false}"),
        "{text}"
    );

    writeln!(studio, "stop").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while frame(&mut client, &mut game).unwrap() {
        assert!(Instant::now() < deadline, "stop closes the window");
    }
    assert!(client.play_stopped());
    client.finish_play(&Ok(()));
    let text = out.text();
    assert!(text
        .lines()
        .next()
        .unwrap()
        .starts_with("@pie {\"pie\":\"hello\""));
    assert!(
        text.trim_end().ends_with("\"reason\":\"stopped\"}"),
        "{text}"
    );
}

#[test]
fn recreate_after_loss() {
    let dir = temp("device_lost");
    let mut client = Client::headless_for_test(desc()).unwrap();
    client.set_crash_base(Some(dir.clone()));
    let camera = Camera::looking_at(
        WorldPos(euc_math::DVec3::new(0.0, 2.0, 6.0)),
        WorldPos::ORIGIN,
        1.0,
    );
    client.render(&camera, None).unwrap();
    assert!(client.take_device_lost().is_none());

    let old = client.renderer.device().clone();
    old.simulate_loss("driver reset (test)");
    // The frame finds the device lost: the client reports it and draws on a new one.
    client.render(&camera, None).unwrap();
    let lost = client.take_device_lost().expect("recovered");
    assert_eq!(lost.info.reason, "driver reset (test)");
    let report = lost.report.expect("report written");
    assert!(report.starts_with(&dir), "{}", report.display());
    let read = euc_diagnostics::CrashReport::read(&report).unwrap();
    assert_eq!(read.kind, euc_diagnostics::CrashKind::DeviceLost);
    assert!(read.attachment(euc_rhi::GPU_CRASH_ATTACHMENT).is_some());

    let device = client.renderer.device().clone();
    assert!(!device.is_lost());
    assert!(old.is_lost());
    let features: Vec<&str> = client
        .renderer
        .features()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in FEATURES {
        assert!(features.contains(&name), "{name} in {features:?}");
    }
    // The new device draws.
    client.render(&camera, None).unwrap();
    assert!(client.take_device_lost().is_none());
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), (160, 90));
    assert!(rgba.iter().any(|&b| b != 0));
    assert!(device.take_validation_errors().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// GAME-52: a settings listener hears the player's values when it is added and after every
/// apply, which is how a world's camera shake follows the Settings screen.
#[test]
fn a_settings_listener_hears_every_apply() {
    let mut desc = desc();
    desc.settings = PlayerSettingsDesc::rows(&["snd.master_db"]);
    let mut client = Client::headless_for_test(desc).unwrap();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&heard);
    client.on_settings_applied(move |get| {
        log.lock()
            .unwrap()
            .push((get("snd.master_db").is_some(), get("snd.music_db")));
    });
    assert_eq!(heard.lock().unwrap().len(), 1);
    client.apply_settings();
    client.apply_settings();
    let heard = heard.lock().unwrap();
    assert_eq!(heard.len(), 3);
    assert!(heard
        .iter()
        .all(|(master, music)| *master && music.is_none()));
}

/// SET-21: slow frames take the game's steps in order, each one's settings reach the renderer and
/// the game's listeners, and a new preset starts again.
#[test]
fn slow_frames_take_the_games_quality_steps() {
    use euc_settings::{FrameTime, QualityLadder, QualityStep, Tier};
    const DISTANCE: &str = "r.shadow.distance_m";
    let mut desc = desc();
    desc.settings = PlayerSettingsDesc::rows(&["settings.quality_preset", "r.shadow.contact"]);
    let mut client = Client::headless_for_test(desc).unwrap();
    client.settings.store.apply_preset(Tier::Phone).unwrap();
    client
        .set_quality_ladder(QualityLadder::new([
            QualityStep::new("smaller crowd"),
            QualityStep::new("near shadows").times(DISTANCE, 0.5),
        ]))
        .unwrap();
    let shadows = |client: &Client| {
        let world = client.features.world.as_ref().unwrap();
        world.lighting.settings().shadow_distance_m
    };
    let heard = std::sync::Arc::new(std::sync::Mutex::new(None));
    let log = std::sync::Arc::clone(&heard);
    client.on_settings_applied(move |get| *log.lock().unwrap() = get(DISTANCE));
    assert_eq!(shadows(&client), 40.0);
    let slow = |client: &mut Client, seconds: u32| {
        for _ in 0..seconds * 30 {
            client.record_frame_time(FrameTime {
                interval_s: 1.0 / 30.0,
                target_s: 1.0 / 60.0,
                resolution_at_floor: false,
            });
        }
    };
    slow(&mut client, 4);
    assert!(client.auto_quality().is_on("smaller crowd"));
    assert_eq!((client.auto_quality().level(), shadows(&client)), (1, 40.0));
    slow(&mut client, 3);
    assert_eq!((client.auto_quality().level(), shadows(&client)), (2, 20.0));
    assert_eq!(
        *heard.lock().unwrap(),
        Some(euc_reflect::settings::SettingValue::Int(20))
    );
    // A step no setting can take is refused, and the steps stay.
    let bad = QualityLadder::new([QualityStep::new("x").off("r.nothing")]);
    assert!(client.set_quality_ladder(bad).is_err());
    assert_eq!(client.auto_quality().level(), 2);
    // Another setting changed keeps them (SET-26), and only a new preset starts over.
    let contact = euc_reflect::settings::SettingValue::Bool(true);
    let edits = client.settings.store.quality_edits();
    let set = client.settings.store.set("r.shadow.contact", contact);
    set.unwrap();
    assert_ne!(client.settings.store.quality_edits(), edits);
    client.apply_settings();
    assert_eq!((client.auto_quality().level(), shadows(&client)), (2, 20.0));
    client.settings.store.apply_preset(Tier::High).unwrap();
    client.apply_settings();
    assert_eq!(
        (client.auto_quality().level(), shadows(&client)),
        (0, 150.0)
    );
}

/// SET-20, SET-21: what Phone or a step lowered in rows the game does not show comes back when
/// they are left.
#[test]
fn hidden_rows_come_back_after_phone_and_after_a_step() {
    use euc_settings::{FrameTime, QualityLadder, QualityStep, Tier};
    let mut desc = desc();
    desc.settings = PlayerSettingsDesc::rows(&["settings.quality_preset"]);
    let mut client = Client::headless_for_test(desc).unwrap();
    let values = |client: &Client| {
        let world = client.features.world.as_ref().unwrap();
        let light = world.lighting.settings();
        (light.shadow_distance_m, light.keep_still)
    };
    let preset = |client: &mut Client, tier| {
        client.settings.store.apply_preset(tier).unwrap();
        client.apply_settings();
    };
    preset(&mut client, Tier::Phone);
    assert_eq!(values(&client), (40.0, true));
    preset(&mut client, Tier::High);
    assert_eq!(values(&client), (150.0, false));

    preset(&mut client, Tier::Phone);
    let step = QualityStep::new("lamps").at_most("r.shadow.cascades", 1.0);
    client
        .set_quality_ladder(QualityLadder::new([step]))
        .unwrap();
    let cascades = |client: &Client| {
        let world = client.features.world.as_ref().unwrap();
        world.lighting.settings().cascades
    };
    let run = |client: &mut Client, fps: u32, seconds: u32| {
        for _ in 0..seconds * fps {
            client.record_frame_time(FrameTime {
                interval_s: 1.0 / fps as f32,
                target_s: 1.0 / 60.0,
                resolution_at_floor: false,
            });
        }
    };
    let whole = client.settings.values().in_force("r.shadow.cascades");
    run(&mut client, 30, 4);
    assert_eq!((client.auto_quality().level(), cascades(&client)), (1, 1));
    run(&mut client, 60, 15);
    assert_eq!(client.auto_quality().level(), 0);
    let whole = whole.and_then(|v| v.as_f64()).unwrap();
    assert!(whole > 1.0);
    assert_eq!(f64::from(cascades(&client)), whole);
}

/// A capture started on the client takes a row of its metrics each frame and writes its folder
/// when stopped (DIAG-07).
#[test]
fn a_capture_samples_each_frame() {
    let root = temp("capture");
    let mut client = Client::headless_for_test(desc()).unwrap();
    assert!(!client.is_capturing());
    assert!(client.stop_capture().is_none());
    client
        .start_capture(&root, "client", euc_diagnostics::CaptureSettings::default())
        .unwrap();
    assert!(client.is_capturing());
    for _ in 0..3 {
        client.begin_frame();
    }
    let info = client.stop_capture().unwrap().unwrap();
    assert!(!client.is_capturing());
    assert_eq!(info.frames, 3);
    assert_eq!(info.metric_rows, 3);
    let csv = std::fs::read_to_string(info.path(euc_diagnostics::CAPTURE_METRICS)).unwrap();
    let header = csv.lines().next().unwrap();
    assert!(header.contains("euc.frame.time_us"), "{header}");
    assert_eq!(euc_diagnostics::list_captures(&root).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

/// SET-14: a page's GPU is ranked over its first frames, without a blocking call, and its first
/// launch records and applies the preset when the canned pass's timestamps land. lavapipe is a
/// software adapter, which the probe never times, so the test gives it a page GPU's facts: no
/// memory and no device type, as a browser reports them.
#[test]
fn a_page_ranks_its_gpu_over_its_first_frames() {
    let mut client = Client::headless_for_test(desc()).unwrap();
    let device = client.renderer.device().clone();
    if !device.caps().timestamps {
        // Under EUC_REQUIRE_GPU=1 an adapter that cannot time the pass fails (SET-15 L1).
        assert!(
            !euc_rhi::gpu_required(),
            "{}: no GPU timestamps, and EUC_REQUIRE_GPU=1",
            device.info().name
        );
        return;
    }
    device.simulate_page(true);
    let page_gpu = euc_settings::AdapterFacts {
        kind: euc_settings::AdapterKind::Unknown,
        vram_mb: 0,
        pass_us: None,
        ..euc_settings::facts_from_info(device.info())
    };
    let quick = euc_settings::TimedPassDesc {
        width: 160,
        height: 90,
        warmup_passes: 1,
        passes: 3,
        budget: std::time::Duration::ZERO,
    };
    client.rank_gpu_later(euc_settings::PendingFacts::start(&device, page_gpu, &quick));
    assert!(client.ranking_gpu());
    for _ in 0..1_000 {
        client.begin_frame();
        if !client.ranking_gpu() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!client.ranking_gpu(), "the ranking landed");
    // The timed pass decides for a GPU of unknown kind and memory, at most Medium; lavapipe's
    // pass is slow enough for Low.
    assert!(client.settings.quality() <= euc_reflect::settings::Tier::Medium);
    assert_eq!(device.validation_error_count(), 0);
}

/// SET-15 M2: a preset the player sets while the page's GPU is being ranked (a startup option,
/// the first-launch card, a URL parameter) survives the ranking, which still records its
/// recommendation.
#[test]
fn a_preset_chosen_while_the_page_ranks_its_gpu_stays() {
    let mut client = Client::headless_for_test(desc()).unwrap();
    let device = client.renderer.device().clone();
    if !device.caps().timestamps {
        assert!(
            !euc_rhi::gpu_required(),
            "no GPU timestamps, and EUC_REQUIRE_GPU=1"
        );
        return;
    }
    device.simulate_page(true);
    let page_gpu = euc_settings::AdapterFacts {
        kind: euc_settings::AdapterKind::Unknown,
        vram_mb: 0,
        pass_us: None,
        ..euc_settings::facts_from_info(device.info())
    };
    let quick = euc_settings::TimedPassDesc {
        width: 160,
        height: 90,
        warmup_passes: 1,
        passes: 3,
        budget: std::time::Duration::ZERO,
    };
    client.rank_gpu_later(euc_settings::PendingFacts::start(&device, page_gpu, &quick));
    let chosen = euc_reflect::settings::Tier::Ultra;
    client
        .settings
        .apply(
            "settings.preset",
            euc_reflect::settings::SettingValue::Text(chosen.as_str().into()),
        )
        .unwrap();
    for _ in 0..1_000 {
        client.begin_frame();
        if !client.ranking_gpu() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!client.ranking_gpu(), "the ranking landed");
    assert_eq!(
        client.settings.quality(),
        chosen,
        "the player's preset stays"
    );
    assert!(
        client
            .settings
            .recommended()
            .is_some_and(|tier| tier <= euc_reflect::settings::Tier::Medium),
        "the recommendation is recorded"
    );
}

/// KERN-15: a windowed game's `App` runs on the client's pool, so the process has
/// `kernel.workers` worker threads, not one set for the client and another for the game.
#[test]
fn the_games_app_shares_the_clients_job_pool() {
    let mut desc = desc();
    desc.kernel.workers = Some(3);
    let kernel = desc.kernel;
    let client = Client::headless_for_test(desc).unwrap();
    assert_eq!(client.jobs().worker_count(), 3);
    let app = client.app(kernel).unwrap();
    assert!(std::sync::Arc::ptr_eq(app.shared_jobs(), client.jobs()));
    assert_eq!(app.jobs().worker_count(), 3);
    // The pool drains with its last owner: the app going first leaves the client's jobs running.
    drop(app);
    let handle = client.jobs().spawn(
        euc_kernel::JobDesc {
            name: "test.after_app",
            priority: euc_kernel::TaskPriority::Normal,
            tag: euc_memory::MemTag::Kernel,
        },
        || {},
    );
    handle.wait();
    assert!(handle.is_done());
    // A shuffled app keeps a pool of its own, which runs only the jobs someone waits for.
    let shuffled = client
        .app(euc_kernel::AppDesc {
            job_mode: euc_kernel::JobMode::Shuffle { seed: 3 },
            ..kernel
        })
        .unwrap();
    assert!(!std::sync::Arc::ptr_eq(
        shuffled.shared_jobs(),
        client.jobs()
    ));
    // KERN-41: a mode or worker count the pool does not run is refused, not quietly dropped.
    for asked in [
        euc_kernel::AppDesc {
            job_mode: euc_kernel::JobMode::Deterministic {
                single_thread: false,
            },
            ..kernel
        },
        euc_kernel::AppDesc {
            workers: Some(2),
            ..kernel
        },
    ] {
        assert!(matches!(
            client.app(asked),
            Err(euc_kernel::KernelError::JobPoolMismatch {
                pool_workers: 3,
                ..
            })
        ));
    }
}

#[test]
fn a_headless_test_client_records_its_test() {
    let _client = Client::headless_for_test(desc()).unwrap();
    let name = std::thread::current().name().unwrap().to_owned();
    assert!(
        euc_platform::running_test::running_tests().contains(&name),
        "{name} is not recorded as running"
    );
}

/// Every test of this crate that makes a headless client records its test as running, so a
/// fatal signal in the GPU driver names it (VER-59): no test calls `Client::headless` itself,
/// and a test that runs a game offscreen through `run` records itself first.
#[test]
fn every_headless_test_client_is_recorded() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let direct = ["Client", "::headless("].concat();
        assert!(
            !text.contains(&direct),
            "{} makes a client with Client::headless: use Client::headless_for_test",
            path.display()
        );
        if text.contains(&["offscreen", " = true"].concat()) {
            assert!(
                text.contains("running_test::enter_this_thread()"),
                "{} runs a game offscreen without recording its test",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(checked > 5, "only {checked} test files read");
}

/// A see-through panel mixes in linear light by default, and as a design tool mixes it with
/// `UiBlend::Srgb`.
#[test]
fn see_through_ui_mixes_the_way_the_game_asks() {
    use euc_client::UiBlend;
    use euc_ui::{ReactiveCx, ScreenLayer, UiRootDesc, UiTree};
    let middle = |ui_blend| {
        let mut desc = desc();
        desc.ui_blend = ui_blend;
        let mut client = Client::headless_for_test(desc).unwrap();
        let _scene = EmptyScene::new(&mut client).unwrap();
        let (w, h) = client.size();
        let mut ui = UiTree::new(UiRootDesc {
            width: w as f32,
            height: h as f32,
            scale: 1.0,
        });
        // Black at 80% over white, each filling the screen.
        for color in ["#ffffff", "#000000cc"] {
            let (_, root) = ui.push_screen(ScreenLayer::Hud);
            ui.set_style(root, "background", color);
        }
        client.update_ui(&mut ui, &mut ReactiveCx::new(), 0.016);
        client.render(&EmptyScene::camera(0.0), None).unwrap();
        let (w, h, rgba) = client.capture().unwrap();
        i32::from(rgba[((h / 2 * w + w / 2) * 4) as usize])
    };
    // 0.2 of the light is 124 on screen; 0.2 of the sRGB value is 51.
    let linear = middle(UiBlend::Linear);
    assert!((linear - 124).abs() <= 2, "{linear}");
    let srgb = middle(UiBlend::Srgb);
    assert!((srgb - 51).abs() <= 2, "{srgb}");
}

/// The window hears of the box the player types in: a focused text widget's, or the game's own.
#[test]
fn the_text_box_follows_focus_and_the_games_own() {
    use euc_ui::{ReactiveCx, Rect, ScreenLayer, TextField, UiRootDesc, UiTree};
    let mut client = Client::headless_for_test(desc()).unwrap();
    let mut ui = UiTree::new(UiRootDesc::default());
    let mut cx = ReactiveCx::new();
    let (screen, root) = ui.push_screen(ScreenLayer::Modal);
    let field = ui.insert(root, TextField::new("Ada")).unwrap();
    client.update_ui(&mut ui, &mut cx, 0.016);
    ui.focus(field);
    client.update_ui(&mut ui, &mut cx, 0.016);
    assert_eq!(client.text_box(), ui.text_input_area());
    assert!(client.text_box().is_some());
    ui.pop_screen(screen);
    client.update_ui(&mut ui, &mut cx, 0.016);
    assert_eq!(client.text_box(), None);
    let own = Rect {
        x: 10.0,
        y: 20.0,
        w: 200.0,
        h: 30.0,
    };
    client.set_text_box(Some(own));
    client.update_ui(&mut ui, &mut cx, 0.016);
    assert_eq!(
        client.text_box(),
        Some(own),
        "a tree without a field leaves it"
    );
    client.set_text_box(None);
    assert_eq!(client.text_box(), None);
}

/// Entry 32 of a game's feedback list: the saved setting chose nothing.
#[test]
fn the_saved_pipeline_setting_chooses_the_pipeline() {
    use euc_renderer::PipelineKind;
    let open = |saved: Option<&str>, asked: PipelineKind| {
        let mut desc = desc();
        desc.pipeline = asked;
        if let Some(saved) = saved {
            let text = format!("{{\"r.pipeline\": \"{saved}\"}}");
            let values =
                euc_settings::GameValues::from_files(&[("config/renderer.ron", &text)]).unwrap();
            desc.settings = PlayerSettingsDesc::rows(&[]).with_game_values(values);
        }
        let client = Client::headless_for_test(desc).unwrap();
        let features = client.renderer.features();
        features
            .iter()
            .any(|(name, _)| *name == euc_renderer::VisBufferFeature::NAME)
    };
    assert!(open(Some("visbuffer"), PipelineKind::Deferred));
    // What the game's code asks for stands.
    assert!(open(Some("deferred"), PipelineKind::VisBuffer));
    assert!(!open(Some("forward2d"), PipelineKind::Deferred));
    assert!(!open(None, PipelineKind::Deferred));
}
