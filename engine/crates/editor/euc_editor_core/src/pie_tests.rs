//! Play in the editor: the session's states with a scripted run, the `pie.*` commands through
//! the dispatcher and the agent surface, and (on Unix) a real child process that speaks the
//! protocol.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_kernel::pie::{bye_line, status_line, Hello, PieCommand};
use serde_json::{json, Value as Json};

// Only the Unix child-process test uses it.
#[cfg(unix)]
use crate::pie::process::ExeLauncher;
use crate::pie::{
    commands, LineLevel, Pie, PieDesc, PieLauncher, PieMode, PieRun, PieStartAt, PieState,
    PieTarget, RunEvent,
};
use crate::surface::command_tool;
use crate::{Author, DocumentId, EditorCore, EditorSession, EditorSurface, MemoryStore};

/// What a scripted run was told, and what it will report next.
#[derive(Default)]
struct Script {
    events: VecDeque<RunEvent>,
    sent: Vec<String>,
    killed: bool,
    launched: Vec<Vec<String>>,
}

type Handle = Arc<Mutex<Script>>;

struct FakeRun(Handle);

impl PieRun for FakeRun {
    fn poll(&mut self) -> Vec<RunEvent> {
        self.0.lock().unwrap().events.drain(..).collect()
    }
    fn send(&mut self, command: PieCommand) -> Result<(), String> {
        let mut script = self.0.lock().unwrap();
        if script.killed {
            return Err("the game is not running".into());
        }
        script.sent.push(command.line());
        Ok(())
    }
    fn kill(&mut self) {
        self.0.lock().unwrap().killed = true;
    }
}

struct FakeLauncher(Handle);

impl PieLauncher for FakeLauncher {
    fn launch(
        &mut self,
        _target: &PieTarget,
        args: Vec<String>,
    ) -> Result<Box<dyn PieRun>, String> {
        let mut script = self.0.lock().unwrap();
        script.launched.push(args);
        script.killed = false;
        Ok(Box::new(FakeRun(Arc::clone(&self.0))))
    }
}

fn target() -> PieTarget {
    PieTarget::from_slug(Path::new("/project"), "sky-pool-drop")
}

fn fake_pie() -> (Pie, Handle) {
    let handle = Handle::default();
    let mut pie = Pie::new();
    pie.set_target(Some(target()));
    pie.set_launcher(Box::new(FakeLauncher(Arc::clone(&handle))));
    (pie, handle)
}

fn push(handle: &Handle, event: RunEvent) {
    handle.lock().unwrap().events.push_back(event);
}

fn line(handle: &Handle, text: String) {
    push(
        handle,
        RunEvent::Line {
            line: text,
            stderr: false,
        },
    );
}

fn hello(window: bool, controls: bool) -> String {
    Hello {
        game: "Sky Pool Drop".into(),
        window,
        pause: controls,
        step: controls,
        start: "player_start".into(),
        level: None,
        tick_hz: Some(60),
        note: "One scene.".into(),
    }
    .line()
}

fn sent(handle: &Handle) -> Vec<String> {
    std::mem::take(&mut handle.lock().unwrap().sent)
}

fn state(pie: &Pie) -> PieState {
    pie.session().unwrap().state()
}

#[test]
fn a_session_builds_starts_runs_pauses_steps_and_stops() {
    let (mut pie, handle) = fake_pie();
    pie.context.level = Some("engine/games/sky-pool-drop/world/main/cells/row".into());
    let status = pie
        .start(PieDesc {
            mode: Some(PieMode::SimulateOnly),
            args: vec!["--round".into(), "2".into()],
            ..PieDesc::default()
        })
        .unwrap();
    assert_eq!(status.state, PieState::Building);
    assert_eq!(status.session_id, 1);
    let args = handle.lock().unwrap().launched[0].clone();
    assert_eq!(
        args,
        [
            "--pie",
            "--pie-mode",
            "simulate",
            "--pie-start",
            "player_start",
            "--pie-level",
            "engine/games/sky-pool-drop/world/main/cells/row",
            "--round",
            "2"
        ]
    );
    assert!(pie
        .start(PieDesc::default())
        .unwrap_err()
        .contains("already running"));

    push(
        &handle,
        RunEvent::BuildLine {
            line: "   Compiling sky_pool_drop".into(),
            level: LineLevel::Info,
        },
    );
    push(
        &handle,
        RunEvent::Started {
            command: "sky-pool-drop --pie".into(),
        },
    );
    pie.poll();
    assert_eq!(state(&pie), PieState::Starting);
    assert!(pie
        .pause(None, true)
        .unwrap_err()
        .contains("has not started"));

    line(&handle, hello(false, true));
    line(&handle, "Tier one: in the cage".into());
    pie.poll();
    assert_eq!(state(&pie), PieState::Running);
    let notices = pie.take_notices();
    assert!(
        notices.iter().any(|n| n.text == "Simulating Sky Pool Drop"),
        "{notices:?}"
    );
    let status = pie.status().unwrap();
    assert!(status.can_pause && status.can_step && !status.window);
    assert_eq!(status.note, "One scene.");
    assert_eq!(
        status.log.last().map(String::as_str),
        Some("Tier one: in the cage")
    );

    pie.pause(None, true).unwrap();
    assert_eq!(
        state(&pie),
        PieState::Running,
        "until the game says it paused"
    );
    line(
        &handle,
        status_line(Some(120), true, Some(r#"{"phase": "in_cage"}"#)),
    );
    pie.poll();
    assert_eq!(state(&pie), PieState::Paused);
    let status = pie.step(Some(1), 5).unwrap();
    assert_eq!(status.stepping, 5);
    line(&handle, status_line(Some(125), true, None));
    pie.poll();
    let status = pie.status().unwrap();
    assert_eq!((status.tick, status.stepping), (Some(125), 0));
    assert_eq!(
        status.detail["phase"], "in_cage",
        "detail stays until replaced"
    );
    assert!(pie
        .step(Some(9), 1)
        .unwrap_err()
        .contains("not the current one"));
    pie.pause(None, false).unwrap();
    line(&handle, status_line(Some(125), false, None));
    pie.poll();
    assert_eq!(state(&pie), PieState::Running);
    assert_eq!(sent(&handle), ["pause", "step 5", "resume"]);

    let (status, notice) = pie.stop(None).unwrap();
    assert_eq!(status.state, PieState::Stopping);
    assert_eq!(notice.text, "Stopping Sky Pool Drop");
    assert_eq!(sent(&handle), ["stop"]);
    line(&handle, bye_line(0, "stopped"));
    push(&handle, RunEvent::Exited { code: Some(0) });
    pie.poll();
    assert_eq!(state(&pie), PieState::Stopped);
    assert!(!pie.is_live());
    assert!(pie
        .take_notices()
        .iter()
        .any(|n| n.text == "Stopped Sky Pool Drop" && !n.failed));
    assert!(pie.stop(None).is_err(), "nothing left to stop");

    // The next session gets the next id.
    let next = pie.start(PieDesc::default()).unwrap();
    assert_eq!(next.session_id, 2);
}

#[test]
fn failures_say_why_in_words() {
    // A build error, with the offline hint when crates are missing.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    push(
        &handle,
        RunEvent::BuildLine {
            line: "error: failed to download `wgpu`, --offline was specified".into(),
            level: LineLevel::Error,
        },
    );
    push(
        &handle,
        RunEvent::BuildFailed {
            error: "error: failed to download `wgpu`".into(),
        },
    );
    pie.poll();
    let status = pie.status().unwrap();
    assert_eq!(status.state, PieState::Failed);
    let error = status.error.unwrap();
    assert!(error.starts_with("Sky Pool Drop did not build. error: failed to download"));
    assert!(error.contains("cargo fetch"), "{error}");
    assert!(pie.take_notices().iter().any(|n| n.failed));

    // A program that does not take the Play flags ends before it says hello.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    push(
        &handle,
        RunEvent::Started {
            command: "two-up".into(),
        },
    );
    push(
        &handle,
        RunEvent::Line {
            line: "unknown argument --pie".into(),
            stderr: true,
        },
    );
    push(&handle, RunEvent::Exited { code: Some(2) });
    pie.poll();
    let error = pie.status().unwrap().error.unwrap();
    assert!(
        error.contains("ended before it answered Play (exit code 2)"),
        "{error}"
    );
    assert!(error.contains("unknown argument --pie"), "{error}");

    // A game that crashes while running.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    line(&handle, hello(true, false));
    push(
        &handle,
        RunEvent::Line {
            line: "thread 'main' panicked at src/session.rs:1:1".into(),
            stderr: true,
        },
    );
    push(&handle, RunEvent::Exited { code: Some(101) });
    pie.poll();
    let status = pie.status().unwrap();
    assert_eq!(status.state, PieState::Failed);
    assert!(status.error.unwrap().contains("panicked"));

    // A person closing the game's window ends Play without an error.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    line(&handle, hello(true, false));
    push(&handle, RunEvent::Exited { code: Some(0) });
    pie.poll();
    assert_eq!(state(&pie), PieState::Stopped);
    assert!(pie
        .take_notices()
        .iter()
        .any(|n| n.text == "Sky Pool Drop closed"));

    // Another protocol version is refused.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    line(
        &handle,
        r#"@pie {"pie":"hello","protocol":9,"game":"X"}"#.into(),
    );
    pie.poll();
    assert!(pie.status().unwrap().error.unwrap().contains("protocol 9"));
    assert!(handle.lock().unwrap().killed);
}

#[test]
fn a_silent_game_and_a_stuck_stop_are_ended_on_time() {
    let (mut pie, handle) = fake_pie();
    let t0 = Instant::now();
    pie.start_at(PieDesc::default(), t0).unwrap();
    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    pie.poll_at(t0);
    pie.poll_at(t0 + Duration::from_secs(29));
    assert_eq!(state(&pie), PieState::Starting);
    pie.poll_at(t0 + Duration::from_secs(31));
    assert_eq!(state(&pie), PieState::Failed);
    assert!(pie
        .status()
        .unwrap()
        .error
        .unwrap()
        .contains("did not answer Play within 30 s"));
    assert!(handle.lock().unwrap().killed);

    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    line(&handle, hello(true, false));
    pie.poll();
    pie.stop(None).unwrap();
    let later = Instant::now() + Duration::from_secs(6);
    pie.poll_at(later);
    assert_eq!(state(&pie), PieState::Stopped);
    assert!(handle.lock().unwrap().killed);
    assert!(pie
        .take_notices()
        .iter()
        .any(|n| n.text.contains("did not stop in time")));

    // Stop while building ends the build at once.
    let (mut pie, handle) = fake_pie();
    pie.start(PieDesc::default()).unwrap();
    let (status, _) = pie.stop(None).unwrap();
    assert_eq!(status.state, PieState::Stopped);
    assert!(handle.lock().unwrap().killed);
}

#[test]
fn what_cannot_start_says_so() {
    let mut pie = Pie::new();
    assert!(pie.start_blocked().unwrap().contains("no game to play"));
    pie.set_target(Some(target()));
    assert!(pie.start_blocked().unwrap().contains("no way to build"));
    let (mut pie, _) = fake_pie();
    for mode in [PieMode::ListenServer, PieMode::DedicatedServer] {
        let error = pie
            .start(PieDesc {
                mode: Some(mode),
                ..PieDesc::default()
            })
            .unwrap_err();
        assert!(error.contains("arrives in phase 3"), "{error}");
    }
    // A camera start with no level open falls back to the player start, and says so.
    let (mut pie, handle) = fake_pie();
    let status = pie
        .start(PieDesc {
            start_at: Some(PieStartAt::Camera),
            ..PieDesc::default()
        })
        .unwrap();
    assert!(status.note.contains("starts at the player start"));
    assert!(handle.lock().unwrap().launched[0].contains(&"player_start".to_string()));
    // With a camera, the game gets it.
    let (mut pie, handle) = fake_pie();
    pie.context.camera = Some(euc_kernel::pie::CameraStart {
        position: [1.0, 2.0, 3.0],
        yaw_deg: 45.0,
        pitch_deg: -5.0,
    });
    pie.context.level = Some("engine/games/sky-pool-drop/world/main/cells/row".into());
    pie.defaults.start_at = PieStartAt::Camera;
    pie.start(PieDesc::default()).unwrap();
    let args = handle.lock().unwrap().launched[0].join(" ");
    assert!(
        args.contains("--pie-start camera --pie-camera 1,2,3,45,-5"),
        "{args}"
    );
    // A level that is not the game's stays in the editor: the game starts at its own, from
    // its player start, and the session says why.
    let (mut pie, handle) = fake_pie();
    pie.context.level = Some("engine/content/world/sample/cells/main".into());
    pie.context.camera = Some(euc_kernel::pie::CameraStart {
        position: [1.0, 2.0, 3.0],
        yaw_deg: 0.0,
        pitch_deg: 0.0,
    });
    let status = pie
        .start(PieDesc {
            start_at: Some(PieStartAt::Camera),
            ..PieDesc::default()
        })
        .unwrap();
    let args = handle.lock().unwrap().launched[0].join(" ");
    assert!(
        !args.contains("--pie-level") && args.contains("player_start"),
        "{args}"
    );
    assert!(
        status.note.contains("is not Sky Pool Drop's"),
        "{}",
        status.note
    );
    assert!(target().owns_level("engine/games/sky-pool-drop/world/a/cells/b"));
    assert!(!target().owns_level("engine/games/sky-pool-drop-two/world/a/cells/b"));
}

fn session() -> (Arc<Mutex<EditorSession<MemoryStore>>>, Handle) {
    let mut core = EditorCore::new();
    let handle = Handle::default();
    core.pie.set_target(Some(target()));
    core.pie
        .set_launcher(Box::new(FakeLauncher(Arc::clone(&handle))));
    let session = Arc::new(Mutex::new(EditorSession::new(
        core,
        MemoryStore::new(),
        DocumentId::new("settings"),
    )));
    (session, handle)
}

fn call(registry: &mut Registry, tool: &str, args: Json) -> Result<Json, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("claude-code"))
        .map(|out| out.value)
}

#[test]
fn the_play_commands_are_registered_with_shortcuts_and_are_agent_tools() {
    let core = EditorCore::new();
    for id in commands::COMMANDS {
        let info = core.dispatcher.info(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(info.permission, Permission::EditorDrive);
        assert!(info.runs_bare(), "{id} runs from the palette as it is");
    }
    assert_eq!(core.keymap.command_for("Alt+P", None), Some("pie.start"));
    assert_eq!(core.keymap.chords_for("pie.stop"), ["Shift+F5"]);
    assert_eq!(core.keymap.chords_for("pie.step"), ["F10"]);
    assert!(core.keymap.conflicts().is_empty());
    let hits = core.dispatcher.search("play", 20);
    assert!(hits.iter().any(|hit| hit.id == "pie.start"));

    let (session, _) = session();
    let mut registry = Registry::new(Grants::all());
    registry
        .register(EditorSurface::new(Arc::clone(&session), Grants::all()))
        .unwrap();
    for id in commands::COMMANDS {
        let tool = registry.tool(&command_tool(id)).unwrap();
        assert_eq!(tool.permission, Permission::EditorDrive);
    }
    let listed = call(
        &mut registry,
        "editor_list_commands",
        json!({"filter": "play"}),
    )
    .unwrap();
    let start = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "pie.start")
        .unwrap();
    assert_eq!(start["keybindings"], json!(["Alt+P"]));
    assert_eq!(start["undo"], "not_undoable");
}

#[test]
fn an_agent_starts_steps_reads_and_stops_play_through_the_surface() {
    let (session, handle) = session();
    let mut registry = Registry::new(Grants::all());
    registry
        .register(EditorSurface::new(Arc::clone(&session), Grants::all()))
        .unwrap();
    let idle = call(&mut registry, "editor_cmd_pie_status", json!({})).unwrap();
    assert_eq!(idle["result"]["state"], "idle");
    assert_eq!(idle["result"]["game"], "sky-pool-drop");
    let stop = call(&mut registry, "editor_cmd_pie_stop", json!({}));
    assert!(
        matches!(stop, Err(ToolError::Failed(ref m)) if m.contains("Play is not running")),
        "{stop:?}"
    );

    let started = call(
        &mut registry,
        "editor_cmd_pie_start",
        json!({"mode": "simulate_only", "paused": true}),
    )
    .unwrap();
    assert_eq!(started["tx_id"], Json::Null, "Play is not an undo step");
    assert_eq!(started["staged"], false, "nothing to review");
    let id = started["result"]["session_id"].as_u64().unwrap();
    assert_eq!(started["result"]["state"], "building");
    assert!(handle.lock().unwrap().launched[0].contains(&"--pie-paused".to_string()));
    let bad = call(
        &mut registry,
        "editor_cmd_pie_start",
        json!({"mode": "split_screen"}),
    );
    assert!(
        matches!(bad, Err(ToolError::InvalidInput { .. })),
        "{bad:?}"
    );

    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    line(&handle, hello(false, true));
    let status = call(&mut registry, "editor_cmd_pie_status", json!({})).unwrap();
    assert_eq!(
        status["result"]["state"], "paused",
        "it started paused, as asked"
    );
    assert_eq!(status["result"]["can_step"], true);

    let stepped = call(
        &mut registry,
        "editor_cmd_pie_step",
        json!({"session_id": id, "ticks": 30}),
    )
    .unwrap();
    assert_eq!(stepped["result"]["stepping"], 30);
    line(
        &handle,
        status_line(Some(30), true, Some(r#"{"round": "Tier one"}"#)),
    );
    let status = call(
        &mut registry,
        "editor_cmd_pie_status",
        json!({"session_id": id}),
    )
    .unwrap();
    assert_eq!(status["result"]["tick"], 30);
    assert_eq!(status["result"]["detail"]["round"], "Tier one");
    call(&mut registry, "editor_cmd_pie_resume", json!({})).unwrap();
    call(&mut registry, "editor_cmd_pie_pause", json!({})).unwrap();
    let stopped = call(
        &mut registry,
        "editor_cmd_pie_stop",
        json!({"session_id": id}),
    )
    .unwrap();
    assert_eq!(stopped["result"]["state"], "stopping");
    assert_eq!(sent(&handle), ["step 30", "resume", "pause", "stop"]);
    push(&handle, RunEvent::Exited { code: Some(0) });
    let status = call(&mut registry, "editor_cmd_pie_status", json!({})).unwrap();
    assert_eq!(status["result"]["state"], "stopped");
    // None of it is in the edit history.
    let history = call(&mut registry, "editor_history", json!({})).unwrap();
    assert_eq!(history, json!([]));
}

#[test]
fn controls_a_game_does_not_take_are_disabled_with_the_reason() {
    let (session, handle) = session();
    let me = Author::local("Sam");
    let run = |id: &str, args: Json| {
        let mut guard = session.lock().unwrap();
        let s = &mut *guard;
        s.core.invoke_by_id(
            id,
            &args,
            &me,
            &Grants::all(),
            &mut s.store,
            DocumentId::new("settings"),
            false,
        )
    };
    let paused = run("pie.pause", json!({})).unwrap_err().to_string();
    assert!(paused.contains("Play is not running"), "{paused}");
    let invoked = run("pie.start", json!({})).unwrap();
    assert_eq!(
        invoked.requests[0].kind,
        commands::AUTOSAVE,
        "the level saves first"
    );
    push(
        &handle,
        RunEvent::Started {
            command: "spd".into(),
        },
    );
    line(&handle, hello(true, false));
    run("pie.status", json!({})).unwrap();
    let step = run("pie.step", json!({})).unwrap_err().to_string();
    assert!(
        step.contains("does not take step from the studio"),
        "{step}"
    );
    let pause = run("pie.pause", json!({})).unwrap_err().to_string();
    assert!(pause.contains("does not take pause"), "{pause}");
    let again = run("pie.start", json!({})).unwrap_err().to_string();
    assert!(again.contains("already running"), "{again}");
    run("pie.stop", json!({})).unwrap();
    let notices = session.lock().unwrap().core.pie.take_notices();
    assert!(notices.iter().any(|n| n.text == "Stopping Sky Pool Drop"));
}

/// A real child process through [`ExeLauncher`]: a shell script that speaks the protocol.
#[cfg(unix)]
#[test]
fn a_child_process_says_hello_takes_commands_and_exits_on_stop() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("euc-pie-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-game");
    std::fs::write(
        &script,
        r#"#!/bin/sh
echo "starting with $*"
echo '@pie {"pie":"hello","protocol":1,"game":"Fake","window":false,"pause":true,"step":true,"start":"player_start","level":null,"note":""}'
tick=0
while read -r command count; do
  case "$command" in
    step) tick=$((tick + count)); echo "@pie {\"pie\":\"status\",\"tick\":$tick,\"paused\":true}" ;;
    stop) echo '@pie {"pie":"bye","code":0,"reason":"stopped"}'; exit 0 ;;
    *) echo "took $command" 1>&2 ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut pie = Pie::new();
    pie.set_target(Some(PieTarget::from_slug(&dir, "fake-game")));
    pie.set_launcher(Box::new(ExeLauncher {
        exe: script.clone(),
    }));
    pie.start(PieDesc {
        mode: Some(PieMode::SimulateOnly),
        ..PieDesc::default()
    })
    .unwrap();
    let wait = |pie: &mut Pie, until: &dyn Fn(&Pie) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !until(pie) {
            assert!(Instant::now() < deadline, "{:#?}", pie.status());
            pie.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut pie, &|pie| {
        pie.session().unwrap().state() == PieState::Running
    });
    pie.step(None, 3).unwrap();
    wait(&mut pie, &|pie| pie.status().unwrap().tick == Some(3));
    pie.pause(None, false).unwrap();
    pie.stop(None).unwrap();
    wait(&mut pie, &|pie| !pie.is_live());
    let status = pie.status().unwrap();
    assert_eq!(status.state, PieState::Stopped, "{status:#?}");
    assert_eq!(status.exit_code, Some(0));
    assert_eq!(status.game_name, "Fake");
    assert!(status.log[0].starts_with("starting with --pie --pie-mode simulate"));
    assert!(
        status.log.iter().any(|l| l == "took resume"),
        "{:?}",
        status.log
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A game's launch needs: its arguments follow the run's, a way to play it does not take is
/// refused by name and replaced when it is only the default, and a launch problem blocks Play.
#[test]
fn a_games_launch_adds_its_arguments_and_limits_its_ways_to_play() {
    let (mut pie, handle) = fake_pie();
    let mut game = target();
    game.launch = crate::pie::PieLaunch {
        args: vec!["--data".into(), "/packs/red".into()],
        env: vec![("GAME_DATA".into(), "/packs/red".into())],
        modes: vec![PieMode::Standalone],
        modes_note: "the game lives in its window.".into(),
        problem: None,
    };
    pie.set_target(Some(game.clone()));
    assert!(pie
        .mode_blocked(PieMode::SimulateOnly)
        .unwrap()
        .contains("lives in its window"));
    assert_eq!(pie.mode_blocked(PieMode::Standalone), None);
    let refused = pie
        .start(PieDesc {
            mode: Some(PieMode::SimulateOnly),
            ..PieDesc::default()
        })
        .unwrap_err();
    assert!(refused.contains("does not play as Simulate"), "{refused}");
    pie.defaults.mode = PieMode::SimulateOnly;
    let status = pie
        .start(PieDesc {
            args: vec!["--size".into(), "640x576".into()],
            ..PieDesc::default()
        })
        .unwrap();
    assert_eq!(status.mode, PieMode::Standalone);
    assert!(
        status.note.contains("as Standalone instead"),
        "{}",
        status.note
    );
    let args = handle.lock().unwrap().launched[0].join(" ");
    assert!(args.ends_with("--size 640x576 --data /packs/red"), "{args}");
    pie.stop(None).unwrap();

    game.launch.problem = Some("Data pack is not set.".into());
    pie.set_target(Some(game));
    assert!(pie
        .start_blocked()
        .unwrap()
        .starts_with("Data pack is not set. Set it in Play's launch options"));
}
