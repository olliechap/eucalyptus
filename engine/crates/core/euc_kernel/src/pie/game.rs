//! The game's side of Play in one call: the hello, the studio's stop for a window, and Simulate's
//! fixed-tick loop with pause, step and stop.
//!
//! A game supplies only what is its own: a [`PieGame`] that says what it is called, its tick
//! rate and the notes a person reads, and a [`PieSimulation`] that starts where the flags ask,
//! steps one tick and reports its state. [`PieGame::run`] does the rest. A game with a window
//! passes it to [`PieGame::run_with_play_window`], which hands the window the link so it takes
//! pause, step and stop (`euc_client` does this for every client game), or to
//! [`PieGame::run_with_window`], where the studio's stop ends the process.
//!
//! ```no_run
//! use euc_kernel::pie::{PieArgs, PieGame};
//! use euc_kernel::{App, AppDesc};
//!
//! let (play, _rest) = PieArgs::take(std::env::args().skip(1)).unwrap();
//! if let Some(play) = play {
//!     let desc = AppDesc::default();
//!     let game = PieGame::new("Lift Shaft", desc.tick_rate);
//!     // An `App` is a simulation: Simulate steps its fixed tick.
//!     game.run(&play, |_| App::new(desc).map_err(|e| e.to_string()))
//!         .unwrap();
//! }
//! ```

use std::time::{Duration, Instant};

use super::{Hello, PieArgs, PieCommand, PieLink, PieMode, PieStart, TickGate};
use crate::App;

/// The most ticks one pass of the Simulate loop runs, so commands are read between them.
pub const MAX_TICKS_PER_PASS: u32 = 8;
/// How often a running simulation reports its status without being asked.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// How long a paused loop with nothing to do waits for a command before it looks again.
const IDLE_WAIT: Duration = Duration::from_millis(100);

/// What one fixed tick asks of the Simulate loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PieStep {
    /// Keep running.
    Continue,
    /// Keep running, and send a status now: something a person follows changed, such as a new
    /// round starting.
    Report,
    /// The run is over: send a last status, say bye with this reason and exit with 0.
    Finished(String),
}

/// A game's simulation, as Simulate runs it: no window and no player, at the game's fixed tick.
/// The game decides what plays, such as a bot or nothing at all.
pub trait PieSimulation {
    /// The tick status lines report: fixed ticks run so far.
    fn tick(&self) -> u64;

    /// Runs one fixed tick. An error ends the run: the game says bye with it and exits with 1.
    fn step(&mut self) -> Result<PieStep, String>;

    /// Runs the `n` ticks one pass of the loop owes, as one pass (NETC-43, I12): a networked
    /// simulation should run them as one frame, as the kernel's frame loop runs a slow frame's
    /// ticks, so its client sends one input message for them rather than one a tick. By
    /// default, [`Self::step`] `n` times, stopping at a finish; a report from any tick reports.
    fn step_pass(&mut self, n: u32) -> Result<PieStep, String> {
        let mut out = PieStep::Continue;
        for _ in 0..n {
            match self.step()? {
                PieStep::Continue => {}
                PieStep::Report => out = PieStep::Report,
                finished @ PieStep::Finished(_) => return Ok(finished),
            }
        }
        Ok(out)
    }

    /// The game's own facts for the status line, as one JSON object, such as the round and
    /// where the player is. `None` sends none.
    fn detail(&self) -> Option<String> {
        None
    }
}

impl<S: PieSimulation + ?Sized> PieSimulation for Box<S> {
    fn tick(&self) -> u64 {
        (**self).tick()
    }

    fn step(&mut self) -> Result<PieStep, String> {
        (**self).step()
    }

    fn step_pass(&mut self, n: u32) -> Result<PieStep, String> {
        (**self).step_pass(n)
    }

    fn detail(&self) -> Option<String> {
        (**self).detail()
    }
}

/// An app simulates by running its fixed ticks through the `Tick` phase, with its plugins.
impl PieSimulation for App {
    fn tick(&self) -> u64 {
        self.clock().tick().0
    }

    fn step(&mut self) -> Result<PieStep, String> {
        self.step_ticks(1);
        Ok(PieStep::Continue)
    }

    fn step_pass(&mut self, n: u32) -> Result<PieStep, String> {
        self.step_ticks(n);
        Ok(PieStep::Continue)
    }
}

/// What a game tells the studio's Play about itself. Its hello comes from this and the flags.
#[derive(Clone, Debug, PartialEq)]
pub struct PieGame {
    /// What people call it.
    pub name: String,
    /// Fixed ticks per second of its simulation; Simulate runs at this rate.
    pub tick_hz: u32,
    /// Said in every hello, such as which scene it plays.
    pub note: String,
    /// Said in Simulate: what runs with no player.
    pub simulate_note: String,
    /// Said in Standalone when it has a window: what the window takes from the studio. Empty
    /// says it takes stop only.
    pub window_note: String,
    /// What it starts from, named when the studio asks for the editor camera and the game
    /// cannot start there, such as `the hoist`.
    pub own_start: String,
    /// It starts where the editor camera is when the studio asks (`--pie-start camera`).
    pub camera_start: bool,
    /// It plays the level the studio has open (`--pie-level`), so the hello names it.
    pub opens_level: bool,
    /// Its window takes pause and step from the studio ([`PieGame::run_with_play_window`]).
    pub window_pauses: bool,
    /// Its window leaves the player's camera for a free one on the studio's eject, and comes
    /// back on possess ([`crate::pie::PieCommand::Eject`]).
    pub window_ejects: bool,
}

impl PieGame {
    pub fn new(name: impl Into<String>, tick_hz: u32) -> Self {
        Self {
            name: name.into(),
            tick_hz,
            note: String::new(),
            simulate_note: String::new(),
            window_note: String::new(),
            own_start: "its own start".into(),
            camera_start: false,
            opens_level: false,
            window_pauses: false,
            window_ejects: false,
        }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn simulate_note(mut self, note: impl Into<String>) -> Self {
        self.simulate_note = note.into();
        self
    }

    pub fn window_note(mut self, note: impl Into<String>) -> Self {
        self.window_note = note.into();
        self
    }

    pub fn own_start(mut self, start: impl Into<String>) -> Self {
        self.own_start = start.into();
        self
    }

    pub fn camera_start(mut self, yes: bool) -> Self {
        self.camera_start = yes;
        self
    }

    pub fn opens_level(mut self, yes: bool) -> Self {
        self.opens_level = yes;
        self
    }

    pub fn window_pauses(mut self, yes: bool) -> Self {
        self.window_pauses = yes;
        self
    }

    pub fn window_ejects(mut self, yes: bool) -> Self {
        self.window_ejects = yes;
        self
    }

    /// The hello for a run with these flags. `has_window` says whether the game has a window
    /// for Standalone; a game without one simulates in Standalone too, and the hello says so.
    pub fn hello(&self, args: &PieArgs, has_window: bool) -> Hello {
        let window = has_window && args.mode == PieMode::Standalone;
        let camera = matches!(args.start, PieStart::Camera(_));
        let mut note = vec![self.note.clone()];
        if camera && !self.camera_start {
            note.push(format!(
                "It starts from {}, not from the editor camera.",
                self.own_start
            ));
        }
        if window {
            note.push(if !self.window_note.is_empty() {
                self.window_note.clone()
            } else if self.window_pauses {
                String::new()
            } else {
                "Its window does not take pause or step from the studio yet.".into()
            });
        } else {
            if args.mode == PieMode::Standalone {
                note.push(format!(
                    "{} has no window yet, so Play runs it as Simulate does.",
                    self.name
                ));
            }
            note.push(self.simulate_note.clone());
        }
        note.retain(|sentence| !sentence.trim().is_empty());
        let pauses = !window || self.window_pauses;
        Hello {
            game: self.name.clone(),
            window,
            pause: pauses,
            step: pauses,
            eject: window && self.window_ejects,
            start: if camera && self.camera_start {
                args.start.as_str().into()
            } else {
                PieStart::PlayerStart.as_str().into()
            },
            level: if self.opens_level {
                args.level.clone()
            } else {
                None
            },
            tick_hz: pauses.then_some(self.tick_hz),
            note: note.join(" "),
        }
    }

    /// Runs a Play session for a game with no window: it says hello on stdout, makes the
    /// simulation from the flags, runs it until the studio stops it or it finishes, and says
    /// bye. Both modes simulate. Returns the simulation's error, after the bye.
    pub fn run<S: PieSimulation>(
        &self,
        args: &PieArgs,
        simulate: impl FnOnce(&PieArgs) -> Result<S, String>,
    ) -> Result<(), String> {
        let link = PieLink::connect(&self.hello(args, false));
        self.simulate_on(link, args, simulate)
    }

    /// [`PieGame::run`] for a game with a window: Standalone opens it with `window`, which
    /// returns when the player quits, and the studio's stop ends the process; Simulate runs
    /// `simulate` as `run` does.
    pub fn run_with_window<S: PieSimulation>(
        &self,
        args: &PieArgs,
        window: impl FnOnce() -> Result<(), String>,
        simulate: impl FnOnce(&PieArgs) -> Result<S, String>,
    ) -> Result<(), String> {
        let link = PieLink::connect(&self.hello(args, true));
        if args.mode == PieMode::Standalone {
            watch_for_stop(link, &self.name);
            return window();
        }
        self.simulate_on(link, args, simulate)
    }

    /// [`PieGame::run_with_window`] for a window that takes pause, step and stop: Standalone
    /// hands `window` the link after the hello, and the window answers the studio and says
    /// bye (an `euc_client` window does both when its description carries the link). The hello
    /// says the window pauses, and `--pie-paused` is the window's to honour. Simulate runs
    /// `simulate` as `run` does.
    pub fn run_with_play_window<S: PieSimulation>(
        &self,
        args: &PieArgs,
        window: impl FnOnce(PieLink) -> Result<(), String>,
        simulate: impl FnOnce(&PieArgs) -> Result<S, String>,
    ) -> Result<(), String> {
        let game = Self {
            window_pauses: true,
            window_ejects: false,
            ..self.clone()
        };
        let link = PieLink::connect(&game.hello(args, true));
        if args.mode == PieMode::Standalone {
            return window(link);
        }
        game.simulate_on(link, args, simulate)
    }

    /// Makes the simulation, runs Simulate's loop on `link` and says bye.
    fn simulate_on<S: PieSimulation>(
        &self,
        link: PieLink,
        args: &PieArgs,
        simulate: impl FnOnce(&PieArgs) -> Result<S, String>,
    ) -> Result<(), String> {
        let result = simulate(args)
            .and_then(|mut simulation| self.simulate(&link, args.paused, &mut simulation));
        match &result {
            Ok(reason) => link.bye(0, reason),
            Err(error) => link.bye(1, error),
        }
        result.map(|_| ())
    }

    /// Simulate's loop on `link`, after the hello: runs `simulation` at the game's tick rate
    /// while the studio's pause, resume and step let it, and sends a status after each step,
    /// on request, on a change, and four times a second while it runs. Returns why it ended:
    /// `stopped`, or the reason the simulation finished with. The caller says bye.
    pub fn simulate<S: PieSimulation + ?Sized>(
        &self,
        link: &PieLink,
        paused: bool,
        simulation: &mut S,
    ) -> Result<String, String> {
        let tick = Duration::from_secs_f64(1.0 / f64::from(self.tick_hz.max(1)));
        let status = |simulation: &S, gate: &TickGate| {
            link.status(
                Some(simulation.tick()),
                gate.paused(),
                simulation.detail().as_deref(),
            );
        };
        let mut gate = TickGate::new(paused);
        let mut next = Instant::now();
        let mut last_status = Instant::now();
        status(&*simulation, &gate);
        loop {
            let idle = gate.paused() && gate.pending_steps() == 0;
            let mut commands = link.poll();
            if commands.is_empty() && idle {
                commands.extend(link.wait(IDLE_WAIT));
            }
            let mut report = false;
            for command in commands {
                match command {
                    PieCommand::Stop => return Ok("stopped".into()),
                    PieCommand::Status => report = true,
                    other => report |= gate.apply(other),
                }
            }
            let now = Instant::now();
            let due = if gate.paused() {
                next = now;
                0
            } else {
                let mut due = 0;
                while next <= now && due < MAX_TICKS_PER_PASS {
                    next += tick;
                    due += 1;
                }
                if next < now {
                    // Too slow to keep up (a debug build): drop the backlog rather than spiral.
                    next = now;
                }
                due
            };
            let stepping = gate.pending_steps() > 0;
            let ran = gate.allow(due, MAX_TICKS_PER_PASS);
            match run_pass(simulation, ran)? {
                PieStep::Continue => {}
                PieStep::Report => report = true,
                PieStep::Finished(reason) => {
                    status(&*simulation, &gate);
                    return Ok(reason);
                }
            }
            // Report after a step finishes, on request, on a change, and four times a second.
            let stepped = stepping && gate.pending_steps() == 0;
            if report || stepped || (ran > 0 && last_status.elapsed() >= STATUS_EVERY) {
                status(&*simulation, &gate);
                last_status = Instant::now();
            }
            if !gate.paused() {
                let wait = next.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    std::thread::sleep(wait.min(tick));
                }
            }
        }
    }
}

/// One pass of Simulate's loop: the `ran` ticks the gate allowed, as one
/// [`PieSimulation::step_pass`] (NETC-43, I12).
fn run_pass<S: PieSimulation + ?Sized>(simulation: &mut S, ran: u32) -> Result<PieStep, String> {
    if ran == 0 {
        return Ok(PieStep::Continue);
    }
    simulation.step_pass(ran)
}

/// For a window that does not take pause and step: answers `status` and ends the process when
/// the studio says stop or goes away. `name` is the game's, for the one line it prints when it
/// cannot watch.
pub fn watch_for_stop(link: PieLink, name: &str) {
    // Guarded, so a stack overflow here writes a crash report (KERN-42).
    let spawned = euc_platform::spawn_guarded(
        std::thread::Builder::new().name("pie-watch".into()),
        move || loop {
            match link.wait(Duration::from_secs(1)) {
                Some(PieCommand::Stop) => {
                    link.bye(0, "stopped");
                    std::process::exit(0);
                }
                Some(PieCommand::Status) => link.status(None, false, None),
                // The hello said the window takes neither.
                Some(
                    PieCommand::Pause
                    | PieCommand::Resume
                    | PieCommand::Step(_)
                    | PieCommand::Eject
                    | PieCommand::Possess,
                )
                | None => {}
            }
        },
    );
    if let Err(e) = spawned {
        eprintln!("{name}: Play's stop will not reach the game: {e}");
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Write};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::pie::CameraStart;
    use crate::AppDesc;

    fn camera() -> PieStart {
        PieStart::Camera(CameraStart {
            position: [0.0; 3],
            yaw_deg: 0.0,
            pitch_deg: 0.0,
        })
    }

    #[test]
    fn the_hello_says_what_each_mode_takes() {
        let game = PieGame::new("Drop", 60)
            .note("One scene.")
            .own_start("the hoist")
            .simulate_note("A bot plays.");
        let window = game.hello(&PieArgs::default(), true);
        assert!(window.window && !window.pause && !window.step);
        assert_eq!(window.tick_hz, None);
        assert_eq!(
            window.note,
            "One scene. Its window does not take pause or step from the studio yet."
        );
        let args = PieArgs {
            mode: PieMode::Simulate,
            start: camera(),
            level: Some("engine/content/world/sample/cells/main".into()),
            ..PieArgs::default()
        };
        let simulate = game.hello(&args, true);
        assert!(!simulate.window && simulate.pause && simulate.step);
        assert_eq!(simulate.start, "player_start");
        assert_eq!(simulate.level, None);
        assert_eq!(simulate.tick_hz, Some(60));
        assert_eq!(
            simulate.note,
            "One scene. It starts from the hoist, not from the editor camera. A bot plays."
        );

        // A window that takes pause and step says so, with the tick rate its status counts.
        let pausing = game
            .clone()
            .window_pauses(true)
            .hello(&PieArgs::default(), true);
        assert!(pausing.window && pausing.pause && pausing.step);
        assert_eq!(pausing.tick_hz, Some(60));
        assert_eq!(pausing.note, "One scene.");
        assert!(!pausing.eject);

        // A window that ejects says so; Simulate has no camera to leave.
        let ejecting = game.clone().window_pauses(true).window_ejects(true);
        assert!(ejecting.hello(&PieArgs::default(), true).eject);
        assert!(!ejecting.hello(&PieArgs::default(), false).eject);

        // A game with no window simulates in Standalone, and one that can start at the camera
        // and open the level says it did.
        let bare = PieGame::new("Lift Shaft", 120)
            .camera_start(true)
            .opens_level(true);
        let hello = bare.hello(
            &PieArgs {
                start: camera(),
                level: Some("games/lift-shaft/levels/a".into()),
                ..PieArgs::default()
            },
            false,
        );
        assert!(!hello.window && hello.pause && hello.step);
        assert_eq!(hello.start, "camera");
        assert_eq!(hello.level.as_deref(), Some("games/lift-shaft/levels/a"));
        assert_eq!(hello.tick_hz, Some(120));
        assert_eq!(
            hello.note,
            "Lift Shaft has no window yet, so Play runs it as Simulate does."
        );
    }

    /// A writer the test can read back.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Shared {
        fn lines(&self) -> Vec<String> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect()
        }

        /// Waits until a line contains `text`.
        fn wait_for(&self, text: &str) -> Vec<String> {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let lines = self.lines();
                if lines.iter().any(|line| line.contains(text)) {
                    return lines;
                }
                assert!(Instant::now() < deadline, "no {text} in {lines:#?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// Counts its ticks and finishes after `last`.
    struct Counter {
        ticks: u64,
        last: u64,
    }

    impl PieSimulation for Counter {
        fn tick(&self) -> u64 {
            self.ticks
        }

        fn step(&mut self) -> Result<PieStep, String> {
            self.ticks += 1;
            Ok(if self.ticks == self.last {
                PieStep::Finished("counted".into())
            } else {
                PieStep::Continue
            })
        }

        fn detail(&self) -> Option<String> {
            Some(format!("{{\"ticks\":{}}}", self.ticks))
        }
    }

    /// Records each pass it is given.
    #[derive(Default)]
    struct Passes(Vec<u32>);

    impl PieSimulation for Passes {
        fn tick(&self) -> u64 {
            self.0.iter().map(|&n| u64::from(n)).sum()
        }

        fn step(&mut self) -> Result<PieStep, String> {
            self.0.push(1);
            Ok(PieStep::Continue)
        }

        fn step_pass(&mut self, n: u32) -> Result<PieStep, String> {
            self.0.push(n);
            Ok(PieStep::Continue)
        }
    }

    /// NETC-43 (I12, I13): a pass that owes k ticks hands them over as one pass; the default
    /// still steps tick by tick and stops at a finish.
    #[test]
    fn a_pass_owing_k_ticks_runs_them_as_one() {
        let mut sim = Passes::default();
        for k in [0, 1, 5, MAX_TICKS_PER_PASS] {
            run_pass(&mut sim, k).unwrap();
        }
        assert_eq!(sim.0, vec![1, 5, MAX_TICKS_PER_PASS]);
        let mut counter = Counter { ticks: 0, last: 3 };
        assert_eq!(
            counter.step_pass(5).unwrap(),
            PieStep::Finished("counted".into())
        );
        assert_eq!(counter.ticks, 3);
    }

    #[test]
    fn simulate_starts_paused_steps_exactly_and_stops() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let out = Shared::default();
        let game = PieGame::new("Test", 240);
        let args = PieArgs {
            mode: PieMode::Simulate,
            paused: true,
            ..PieArgs::default()
        };
        let link = PieLink::with_io(
            &game.hello(&args, false),
            BufReader::new(reader),
            out.clone(),
        );
        let run = std::thread::spawn(move || {
            let mut app = App::new(AppDesc::default()).unwrap();
            let reason = game.simulate(&link, true, &mut app);
            (reason, app.clock().tick().0)
        });
        out.wait_for("\"tick\":0,\"paused\":true");
        writeln!(writer, "step 5").unwrap();
        out.wait_for("\"tick\":5,");
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !out.lines().iter().any(|line| line.contains("\"tick\":6")),
            "paused after the steps"
        );
        writeln!(writer, "resume").unwrap();
        out.wait_for("\"paused\":false");
        writeln!(writer, "pause").unwrap();
        writeln!(writer, "stop").unwrap();
        let (reason, ticks) = run.join().unwrap();
        assert_eq!(reason.unwrap(), "stopped");
        assert!(ticks >= 5, "{ticks}");
        let lines = out.lines();
        assert!(
            lines[0].starts_with("@pie {\"pie\":\"hello\""),
            "{lines:#?}"
        );
    }

    #[test]
    fn a_finished_simulation_sends_its_last_status() {
        let (reader, _writer) = std::io::pipe().unwrap();
        let out = Shared::default();
        let game = PieGame::new("Test", 240);
        let args = PieArgs {
            mode: PieMode::Simulate,
            ..PieArgs::default()
        };
        let link = PieLink::with_io(
            &game.hello(&args, false),
            BufReader::new(reader),
            out.clone(),
        );
        let mut counter = Counter { ticks: 0, last: 12 };
        let reason = game.simulate(&link, false, &mut counter).unwrap();
        assert_eq!(reason, "counted");
        let lines = out.lines();
        assert!(
            lines
                .last()
                .unwrap()
                .contains("\"tick\":12,\"paused\":false,\"detail\":{\"ticks\":12}"),
            "{lines:#?}"
        );
    }
}
