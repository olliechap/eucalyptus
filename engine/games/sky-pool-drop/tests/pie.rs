//! Play in the studio, end to end: the studio's own Play session (`euc_editor_core::pie`)
//! runs this game's program in Simulate, with no window, the way the studio's Play button and
//! agents do. It starts paused, steps exactly, resumes, pauses and stops, and the game exits
//! cleanly.

use std::path::Path;
use std::time::{Duration, Instant};

use euc_editor_core::pie::process::ExeLauncher;
use euc_editor_core::{Pie, PieDesc, PieMode, PieState, PieStatus, PieTarget};

fn wait(pie: &mut Pie, what: &str, until: impl Fn(&PieStatus) -> bool) -> PieStatus {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        pie.poll();
        let status = pie.status().expect("a session");
        if until(&status) {
            return status;
        }
        assert!(
            Instant::now() < deadline && status.state.is_live(),
            "waiting for {what}: {status:#?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_studio_plays_the_game_headless_and_stops_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let project = dir.join("../../..");
    let mut pie = Pie::new();
    pie.set_target(Some(PieTarget::from_slug(&project, "sky-pool-drop")));
    pie.set_launcher(Box::new(ExeLauncher {
        exe: env!("CARGO_BIN_EXE_sky-pool-drop").into(),
    }));
    pie.context.level = Some("engine/content/world/sample/cells/main".into());
    pie.start(PieDesc {
        mode: Some(PieMode::SimulateOnly),
        paused: true,
        args: vec!["--round".into(), "1".into(), "--workers".into(), "0".into()],
        ..PieDesc::default()
    })
    .unwrap();

    let status = wait(&mut pie, "the hello", |s| s.state == PieState::Paused);
    assert_eq!(status.game_name, "Sky Pool Drop");
    assert!(status.can_pause && status.can_step && !status.window);
    assert_eq!(status.level, None, "one scene, whatever level is open");
    assert!(status.note.contains("Skeleton Row"), "{}", status.note);
    let status = wait(&mut pie, "the first status", |s| s.tick.is_some());
    assert_eq!(status.tick, Some(0), "paused from the first tick");
    assert_eq!(status.detail["round"], "Tier one");
    assert_eq!(status.detail["phase"], "in_cage");

    pie.step(None, 30).unwrap();
    let status = wait(&mut pie, "30 steps", |s| s.tick == Some(30));
    assert!(status.paused);
    assert_eq!(status.state, PieState::Paused);
    assert_eq!(status.stepping, 0);

    // Running, the bot rides the hoist.
    pie.pause(None, false).unwrap();
    let status = wait(&mut pie, "the hoist", |s| {
        s.tick.is_some_and(|t| t > 30) && s.detail["phase"] == "riding"
    });
    assert_eq!(status.state, PieState::Running);
    pie.pause(None, true).unwrap();
    let paused = wait(&mut pie, "a pause", |s| {
        s.paused && s.state == PieState::Paused
    });
    let held = paused.tick;
    std::thread::sleep(Duration::from_millis(200));
    pie.poll();
    assert_eq!(pie.status().unwrap().tick, held, "no ticks while paused");

    pie.stop(None).unwrap();
    let status = wait(&mut pie, "the exit", |s| !s.state.is_live());
    assert_eq!(status.state, PieState::Stopped, "{status:#?}");
    assert_eq!(status.exit_code, Some(0));
    assert!(
        status
            .log
            .iter()
            .any(|l| l == "Tier one: started" || l == "Tier one: riding the hoist"),
        "{:?}",
        status.log
    );
}
