//! Play in the studio (EDSHELL-D12): the Play controls in World's header, and what the studio
//! tells [`euc_editor_core::Pie`] each frame.
//!
//! Play runs the project's game as its own program. Cargo builds the game's binary; the studio
//! starts it with the `--pie` flags and talks to it over the child's stdin and stdout, so
//! nothing opens a port. The controls run the `pie.*` commands, as the finder, the shortcuts
//! and agents do. Stop comes back to the level as it was: the game reads the saved level from
//! disk and never gets the editor's documents.

use std::time::Duration;

use egui::{pos2, vec2, Align, Align2, Layout, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};
use euc_editor_core::pie::process::{BuildProfile, CargoLauncher};
use euc_editor_core::pie::{
    CameraStart, PieContext, PieDefaults, PieLauncher, PieMode, PieStartAt, PieState, PieStatus,
    PieTarget,
};
use serde_json::{json, Value as Json};

use crate::icons::{self, Icon};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// `editor.pie.default_mode`: what Play starts.
pub const DEFAULT_MODE: &str = "editor.pie.default_mode";
/// `editor.pie.start_at`: the player start or the editor camera.
pub const START_AT: &str = "editor.pie.start_at";
/// `editor.pie.build_profile`: how Play builds the game.
pub const BUILD_PROFILE: &str = "editor.pie.build_profile";

/// What the studio keeps about Play between frames.
#[derive(Default)]
pub struct State {
    /// The profile of the cargo launcher the studio set, once it has set one.
    profile: Option<BuildProfile>,
    /// A launcher set from outside, as tests do: the studio leaves it alone.
    fixed: bool,
    /// Play was building or running last frame.
    was_live: bool,
}

/// Uses `launcher` for Play instead of cargo.
#[cfg(test)]
pub fn use_launcher(studio: &mut Studio, launcher: Box<dyn PieLauncher>) {
    studio.editing.core.pie.set_launcher(launcher);
    studio.play.fixed = true;
}

/// Once a frame: points Play at the game the studio shows, with the person's settings and the
/// open level, reads what the run did, and shows it as toasts. While a game runs the studio
/// draws often enough to follow its tick; when it ends the studio window takes focus back.
pub fn sync(studio: &mut Studio, ctx: Option<&egui::Context>) {
    let root = studio.root().clone();
    let game = studio.game().map(str::to_string);
    let profile = BuildProfile::parse(&choice(studio, BUILD_PROFILE)).unwrap_or_default();
    let defaults = PieDefaults {
        mode: PieMode::parse(&choice(studio, DEFAULT_MODE)).unwrap_or_default(),
        start_at: PieStartAt::parse(&choice(studio, START_AT)).unwrap_or_default(),
    };
    let context = context(studio);
    let pie = &mut studio.editing.core.pie;
    if pie.target().map(|t| t.slug.as_str()) != game.as_deref() {
        pie.set_target(game.map(|slug| PieTarget::from_slug(&root, &slug)));
    }
    if !studio.play.fixed && studio.play.profile != Some(profile) {
        let launcher: Box<dyn PieLauncher> =
            Box::new(CargoLauncher::new(root.join("engine"), profile));
        pie.set_launcher(launcher);
        studio.play.profile = Some(profile);
    }
    pie.defaults = defaults;
    pie.context = context;
    pie.poll();
    let notices = pie.take_notices();
    let live = pie.is_live();
    for notice in notices {
        if notice.failed {
            studio.toast_failure(notice.text);
        } else {
            studio.toast(notice.text);
        }
    }
    if let Some(ctx) = ctx {
        if live {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if studio.play.was_live {
            // Back to the editor after the game's window closed.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }
    studio.play.was_live = live;
}

/// A Studio-scope choice: the person's value, else the declared default.
fn choice(studio: &Studio, key: &str) -> String {
    crate::editing::studio_value(&studio.settings, key)
        .and_then(|value| value.as_str().map(str::to_string))
        .or_else(|| {
            studio
                .project
                .settings
                .setting(key)
                .and_then(|setting| setting.default.as_str().map(str::to_string))
        })
        .unwrap_or_default()
}

/// The level open in World, relative to the project root, and its camera in degrees.
fn context(studio: &Studio) -> PieContext {
    let Some(level) = studio.world.level.as_ref() else {
        return PieContext::default();
    };
    let path = level.doc.path.as_ref().and_then(|path| {
        path.dir()
            .strip_prefix(studio.root())
            .ok()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
    });
    let camera = &level.camera;
    PieContext {
        level: path,
        camera: Some(CameraStart {
            position: [camera.position.x, camera.position.y, camera.position.z],
            yaw_deg: camera.yaw.to_degrees(),
            pitch_deg: camera.pitch.to_degrees(),
        }),
    }
}

fn edit(studio: &mut Studio, id: &str, args: Json) {
    studio.run(Command::Edit(id.into(), args));
}

/// Play's controls in World's header, which lays out right to left: Play and its menu when
/// nothing runs; the run's state, pause, step and Stop while a game builds or runs.
pub fn controls(ui: &mut Ui, studio: &mut Studio) {
    let pie = &studio.editing.core.pie;
    match pie.status().filter(|_| pie.is_live()) {
        Some(status) => running(ui, studio, &status),
        None => idle(ui, studio),
    }
}

fn idle(ui: &mut Ui, studio: &mut Studio) {
    let pie = &studio.editing.core.pie;
    let blocked = pie.start_blocked();
    let game = pie
        .target()
        .map_or_else(|| "the game".to_string(), |t| t.name.clone());
    let mode = pie.defaults.mode;
    let failed = pie.status().filter(|s| s.state == PieState::Failed);
    let p = theme::palette(ui.ctx());
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let arrow = menu_arrow(ui, blocked.is_none()).on_hover_text("Ways to play");
        menu(&arrow, studio, &game, blocked.as_deref());
        let tip = match &blocked {
            Some(why) => why.clone(),
            None if mode == PieMode::SimulateOnly => {
                format!("Simulate {game}: no window, pause and step here (Alt P)")
            }
            None => format!("Play {game} in its own window (Alt P)"),
        };
        let play = ui
            .add_enabled_ui(blocked.is_none(), |ui| {
                widgets::button(ui, Tone::Primary, Some(Icon::Play), "Play")
            })
            .inner
            .on_hover_text(&tip)
            .on_disabled_hover_text(&tip);
        if play.clicked() {
            edit(studio, "pie.start", json!({}));
        }
    });
    if let Some(status) = failed {
        let why = status.error.unwrap_or_default();
        widgets::pill(ui, "Play failed", p.danger).on_hover_text(format!(
            "{why}\n\nThe game's log is in Output log. Press Play to try again."
        ));
    }
}

/// The narrow half of the Play button that opens its menu.
fn menu_arrow(ui: &mut Ui, enabled: bool) -> Response {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 32.0), Sense::click());
    let fill = if !enabled {
        p.accent.gamma_multiply(0.6)
    } else if response.hovered() {
        p.accent.gamma_multiply(0.88)
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, radius::CONTROL, fill);
    let c = rect.center();
    ui.painter().add(Shape::convex_polygon(
        vec![
            pos2(c.x - 4.0, c.y - 2.0),
            pos2(c.x + 4.0, c.y - 2.0),
            pos2(c.x, c.y + 3.0),
        ],
        p.on_accent,
        Stroke::NONE,
    ));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Every way to play: the ones that run now, where Play starts, and what waits on later phases.
fn menu(arrow: &Response, studio: &mut Studio, game: &str, blocked: Option<&str>) {
    let pie = &studio.editing.core.pie;
    let default = pie.defaults.mode;
    let start_at = pie.defaults.start_at;
    egui::Popup::menu(arrow).width(340.0).show(|ui| {
        ui.set_min_width(340.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        let p = theme::palette(ui.ctx());
        widgets::section(ui, "PLAY IN THE STUDIO");
        ui.add_space(2.0);
        let ready = blocked.is_none();
        let rows = [
            (
                PieMode::Standalone,
                Icon::Play,
                "Standalone",
                format!("{game} in its own window. Stop closes it."),
            ),
            (
                PieMode::SimulateOnly,
                Icon::Engine,
                "Simulate",
                "No window or player. Pause and step it here.".to_string(),
            ),
        ];
        for (mode, icon, label, hint) in rows {
            let row = mode_row(ui, ready, icon, label, &hint, mode == default);
            if row.clicked() {
                edit(studio, "pie.start", json!({"mode": mode.as_str()}));
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            widgets::text(ui, "Start from", size::SMALL, p.text2);
            ui.add_space(6.0);
            for (value, label) in [
                (PieStartAt::PlayerStart, "Player start"),
                (PieStartAt::Camera, "Editor camera"),
            ] {
                let chip = widgets::chip(ui, label, start_at == value).on_hover_text(
                    "Where the player starts. A game that cannot start from the camera starts at its own start and says so.",
                );
                if chip.clicked() && start_at != value {
                    edit(
                        studio,
                        "settings.set",
                        json!({"key": START_AT, "value": value.as_str()}),
                    );
                }
            }
        });
        ui.add_space(4.0);
        widgets::divider(ui);
        ui.add_space(4.0);
        let network = "multi-client Play with network conditions, and a network debug view";
        later_row(ui, Icon::People, "Listen server + 2 clients", "P3", network);
        later_row(ui, Icon::Signal, "Dedicated server + 2 clients", "P3", network);
        later_row(ui, Icon::Signal, "Network conditions...", "P3", network);
        ui.add_space(4.0);
        widgets::divider(ui);
        ui.add_space(4.0);
        later_row(ui, Icon::Refresh, "Open a replay...", "P6", "replays in World");
        ui.add_space(6.0);
        let words = match blocked {
            Some(why) => why.to_string(),
            None => format!(
                "Play saves the open level, builds {game} with cargo and runs it as its own program, so the first Play takes a while. Stop comes back to the level as it was. The game's log is in Output log."
            ),
        };
        // A left-aligned layout, so the menu's justified layout does not stretch the words.
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            widgets::paragraph(ui, &words, p.text3);
        });
    });
}

/// A way to play: its name, what it does, and a tag on the default.
fn mode_row(
    ui: &mut Ui,
    enabled: bool,
    icon: Icon,
    label: &str,
    hint: &str,
    default: bool,
) -> Response {
    let p = theme::palette(ui.ctx());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), sense);
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    let (strong, soft) = if enabled {
        (p.text, p.text2)
    } else {
        (p.text3, p.text3)
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), Vec2::splat(15.0)),
        icon,
        strong,
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y - 8.0),
        Align2::LEFT_CENTER,
        label,
        theme::strong(size::SMALL + 0.5),
        strong,
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        hint,
        theme::body(size::TINY),
        soft,
    );
    if default {
        tag(ui, pos2(rect.right() - 4.0, rect.center().y), "Default");
    }
    if enabled {
        response
            .on_hover_text("Plays this way now. Settings, Play in editor, sets what the Play button and Alt P start.")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// A way to play that arrives later, with its phase.
fn later_row(ui: &mut Ui, icon: Icon, label: &str, phase: &str, needs: &str) {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), Vec2::splat(15.0)),
        icon,
        p.text3,
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::body(size::SMALL + 0.5),
        p.text3,
    );
    tag(ui, pos2(rect.right() - 4.0, rect.center().y), phase);
    response.on_hover_text(format!("Arrives in {phase} with {needs}."));
}

/// A small tag ending at `right_center`: a phase such as "P3", or "Default".
fn tag(ui: &Ui, right_center: egui::Pos2, text: &str) {
    let p = theme::palette(ui.ctx());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::strong(size::TINY), p.text2);
    let rect = Rect::from_min_max(
        right_center - vec2(galley.size().x + 14.0, 10.0),
        right_center + vec2(0.0, 10.0),
    );
    ui.painter().rect_filled(rect, radius::PILL, p.raised);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text2);
}

/// Stop, step, pause or resume, and the run's state, right to left.
fn running(ui: &mut Ui, studio: &mut Studio, status: &PieStatus) {
    let p = theme::palette(ui.ctx());
    let game = status.game_name.clone();
    let stopping = status.state == PieState::Stopping;
    let (label, tip) = if stopping {
        (
            "Stopping",
            format!("{game} is closing. Press again to end it now (Shift F5)"),
        )
    } else if status.state == PieState::Building {
        ("Stop", format!("Stop building {game} (Shift F5)"))
    } else {
        (
            "Stop",
            format!("Stop {game} and come back to the editor (Shift F5)"),
        )
    };
    if widgets::button(ui, Tone::Secondary, Some(Icon::Stop), label)
        .on_hover_text(tip)
        .clicked()
    {
        edit(studio, "pie.stop", json!({}));
    }
    let pie = &studio.editing.core.pie;
    let step_blocked = pie.control_blocked("step");
    let what = if status.paused { "resume" } else { "pause" };
    let pause_blocked = pie.control_blocked(what);
    let step_tip = step_blocked
        .clone()
        .unwrap_or_else(|| "Step one tick (F10). It pauses first.".into());
    let step = ui
        .add_enabled_ui(step_blocked.is_none(), |ui| {
            widgets::icon_button(ui, Icon::ChevronRight, &step_tip)
        })
        .inner;
    if step.clicked() {
        edit(studio, "pie.step", json!({"ticks": 1}));
    }
    let (icon, pause_tip) = if status.paused {
        (Icon::Play, "Resume")
    } else {
        (Icon::Pause, "Pause the game's ticks")
    };
    let pause_tip = pause_blocked.clone().unwrap_or_else(|| pause_tip.into());
    let pause = ui
        .add_enabled_ui(pause_blocked.is_none(), |ui| {
            widgets::icon_button(ui, icon, &pause_tip)
        })
        .inner;
    if pause.clicked() {
        let id = if status.paused {
            "pie.resume"
        } else {
            "pie.pause"
        };
        edit(studio, id, json!({}));
    }
    let tick = status
        .tick
        .map(|tick| format!(" · tick {tick}"))
        .unwrap_or_default();
    let (text, color) = match status.state {
        PieState::Building => (
            format!("Building · {} s", status.elapsed_ms / 1000),
            p.text2,
        ),
        PieState::Starting => ("Starting".to_string(), p.text2),
        PieState::Paused => (format!("Paused{tick}"), p.review),
        PieState::Stopping => ("Stopping".to_string(), p.text2),
        _ if status.window => (format!("Playing in its window{tick}"), p.running),
        _ => (format!("Simulating{tick}"), p.running),
    };
    widgets::pill(ui, &text, color).on_hover_ui(|ui| status_tip(ui, status));
}

/// The run in a few lines: what the game said about itself, its own facts, and its newest log.
fn status_tip(ui: &mut Ui, status: &PieStatus) {
    ui.set_max_width(360.0);
    let p = theme::palette(ui.ctx());
    widgets::text(
        ui,
        &format!("{} · {}", status.game_name, status.mode.label()),
        size::SMALL + 0.5,
        p.text,
    );
    if !status.note.is_empty() {
        widgets::paragraph(ui, &status.note, p.text2);
    }
    if let Json::Object(facts) = &status.detail {
        let line = facts
            .iter()
            .filter_map(|(key, value)| match value {
                Json::String(text) => Some(format!("{key}: {text}")),
                Json::Number(n) => Some(format!(
                    "{key}: {}",
                    n.as_f64()
                        .map_or_else(|| n.to_string(), |f| format!("{:.1}", f).replace(".0", ""))
                )),
                Json::Bool(b) => Some(format!("{key}: {b}")),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" · ");
        if !line.is_empty() {
            widgets::paragraph(ui, &line, p.text2);
        }
    }
    let log: Vec<&str> = status
        .log
        .iter()
        .rev()
        .take(4)
        .rev()
        .map(String::as_str)
        .collect();
    if !log.is_empty() {
        ui.add_space(4.0);
        widgets::text(ui, &log.join("\n"), size::TINY, p.text3);
    }
    widgets::text(ui, "The whole log is in Output log.", size::TINY, p.text3);
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use euc_editor_core::pie::protocol::{bye_line, status_line, Hello};
    use euc_editor_core::pie::{PieCommand, PieRun, RunEvent};

    use super::*;

    #[derive(Default)]
    struct Script {
        launched: Vec<Vec<String>>,
        events: VecDeque<RunEvent>,
        sent: Vec<String>,
    }

    type Handle = Arc<Mutex<Script>>;

    struct Launcher(Handle);
    struct Run(Handle);

    impl PieLauncher for Launcher {
        fn launch(&mut self, _: &PieTarget, args: Vec<String>) -> Result<Box<dyn PieRun>, String> {
            self.0.lock().unwrap().launched.push(args);
            Ok(Box::new(Run(Arc::clone(&self.0))))
        }
    }

    impl PieRun for Run {
        fn poll(&mut self) -> Vec<RunEvent> {
            self.0.lock().unwrap().events.drain(..).collect()
        }
        fn send(&mut self, command: PieCommand) -> Result<(), String> {
            self.0.lock().unwrap().sent.push(command.line());
            Ok(())
        }
        fn kill(&mut self) {}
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

    fn frame(ctx: &egui::Context, studio: &mut Studio, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| studio.show(ui))
            .textures_delta
            .clear();
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// A project with one game whose folder holds a copy of the sample level.
    fn project(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-editor-play-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("engine/games/demo-game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(
            game.join("Cargo.toml"),
            "[package]\nname = \"demo_game\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let sample =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/world/sample");
        copy_dir(&sample, &game.join("world/sample"));
        dir
    }

    /// Alt P plays the game the studio shows from the open level and its camera, after
    /// saving the level's changes; the header follows the game's state; F10 steps, Shift F5
    /// stops, and the studio is back where it was.
    #[test]
    fn play_saves_runs_steps_and_stops_from_the_keyboard() {
        let dir = project("keys");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &dir);
        let handle = Handle::default();
        use_launcher(&mut studio, Box::new(Launcher(Arc::clone(&handle))));
        studio.page = crate::studio::Page::World;
        let level = crate::pages::world::levels(&mut studio)
            .into_iter()
            .find(|p| p.world == "sample")
            .expect("the copied sample level");
        crate::pages::world::open_level(&mut studio, level);
        frame(&ctx, &mut studio, Vec::new());
        // An unsaved change: one box moved along.
        let doc = &studio.world.level.as_ref().expect("open").doc;
        let dup = euc_editor_world::edit::duplicate(
            doc,
            &[0x5a4d_0000_0000_0002],
            euc_editor_world::Vec3d::new(1.0, 0.0, 0.0),
        );
        assert!(crate::pages::world::apply(&mut studio, None, dup));
        assert!(studio.world.level.as_ref().unwrap().doc.is_dirty());
        let before = studio.world.level.as_ref().unwrap().doc.snapshot().hash;

        // Play, as Simulate from the editor camera. (This project has no setting files, so
        // the values go straight into the person's settings.)
        for (key, value) in [(DEFAULT_MODE, "simulate_only"), (START_AT, "camera")] {
            let value = euc_reflect::settings::SettingValue::Text(value.into());
            assert!(crate::editing::set_studio_value(
                &mut studio.settings,
                key,
                &value
            ));
        }
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::P, egui::Modifiers::ALT)],
        );
        assert!(
            !studio.world.level.as_ref().unwrap().doc.is_dirty(),
            "the level saved before Play"
        );
        let args = handle.lock().unwrap().launched[0].join(" ");
        assert!(
            args.starts_with("--pie --pie-mode simulate --pie-start camera --pie-camera "),
            "{args}"
        );
        assert!(
            args.contains("--pie-level engine/games/demo-game/world/sample/cells/main"),
            "{args}"
        );
        frame(&ctx, &mut studio, Vec::new());
        assert!(studio.toasts.iter().any(|t| t.text == "Building Demo Game"));
        assert_eq!(
            studio.editing.core.pie.status().unwrap().state,
            PieState::Building
        );

        // The game builds, says hello and runs; the header draws each state.
        push(&handle, RunEvent::Built { exe: "demo".into() });
        push(
            &handle,
            RunEvent::Started {
                command: "demo --pie".into(),
            },
        );
        line(
            &handle,
            Hello {
                game: "Demo Game".into(),
                window: false,
                pause: true,
                step: true,
                start: "camera".into(),
                level: Some("engine/games/demo-game/world/sample/cells/main".into()),
                tick_hz: Some(60),
                note: String::new(),
            }
            .line(),
        );
        line(
            &handle,
            status_line(Some(40), false, Some("{\"phase\":\"riding\"}")),
        );
        line(&handle, "Tier one: started".into());
        frame(&ctx, &mut studio, Vec::new());
        let status = studio.editing.core.pie.status().unwrap();
        assert_eq!(status.state, PieState::Running);
        assert_eq!(status.tick, Some(40));
        assert!(studio
            .toasts
            .iter()
            .any(|t| t.text.starts_with("Playing Demo Game")
                || t.text.starts_with("Simulating Demo Game")));

        // F10 steps one tick; the game pauses and reports it.
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::F10, egui::Modifiers::NONE)],
        );
        assert_eq!(handle.lock().unwrap().sent, ["step 1"]);
        line(&handle, status_line(Some(41), true, None));
        frame(&ctx, &mut studio, Vec::new());
        assert_eq!(
            studio.editing.core.pie.status().unwrap().state,
            PieState::Paused
        );

        // Shift F5 stops, and does not refresh.
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::F5, egui::Modifiers::SHIFT)],
        );
        assert_eq!(
            handle.lock().unwrap().sent.last().map(String::as_str),
            Some("stop")
        );
        line(&handle, bye_line(0, "stopped"));
        push(&handle, RunEvent::Exited { code: Some(0) });
        frame(&ctx, &mut studio, Vec::new());
        let status = studio.editing.core.pie.status().unwrap();
        assert_eq!(status.state, PieState::Stopped);
        assert!(!studio.editing.core.pie.is_live());
        // The level is as it was when Play started, and nothing was an undo step.
        let level = studio.world.level.as_ref().unwrap();
        assert_eq!(level.doc.snapshot().hash, before);
        assert!(!level.doc.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A build that fails says why in a toast and on the header, and Play can start again.
    #[test]
    fn a_failed_build_says_why_and_play_starts_again() {
        let dir = project("fail");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &dir);
        let handle = Handle::default();
        use_launcher(&mut studio, Box::new(Launcher(Arc::clone(&handle))));
        studio.page = crate::studio::Page::World;
        studio.run(Command::Edit("pie.start".into(), json!({})));
        frame(&ctx, &mut studio, Vec::new());
        push(
            &handle,
            RunEvent::BuildFailed {
                error: "error[E0425]: cannot find value `x` in this scope".into(),
            },
        );
        frame(&ctx, &mut studio, Vec::new());
        let status = studio.editing.core.pie.status().unwrap();
        assert_eq!(status.state, PieState::Failed);
        assert!(studio
            .toasts
            .iter()
            .any(|t| t.failed && t.text.contains("cannot find value")));
        frame(&ctx, &mut studio, Vec::new());
        studio.run(Command::Edit("pie.start".into(), json!({})));
        frame(&ctx, &mut studio, Vec::new());
        assert_eq!(handle.lock().unwrap().launched.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Play's settings live in `studio.json` with the person's other preferences.
    #[test]
    fn play_settings_are_kept_in_the_studio_settings() {
        let mut prefs = crate::studio::Settings::default();
        let value = euc_reflect::settings::SettingValue::Text("simulate_only".into());
        assert!(crate::editing::set_studio_value(
            &mut prefs,
            DEFAULT_MODE,
            &value
        ));
        assert_eq!(
            crate::editing::studio_value(&prefs, DEFAULT_MODE),
            Some(value)
        );
        assert!(!crate::editing::set_studio_value(
            &mut prefs,
            "editor.unknown",
            &euc_reflect::settings::SettingValue::Bool(true)
        ));
    }
}
