//! Play in the studio: Sky Pool Drop's side of the studio's Play (`mer_kernel::pie`).
//!
//! The studio starts `sky-pool-drop --pie ...` and talks to it over stdin and stdout.
//!
//! - **Standalone** opens the game's window as the game opens without flags, at the title screen
//!   (or straight into a round with `--round N`). The studio's Stop ends it. The window does not
//!   take pause or step from the studio yet, so the hello says so; Esc pauses in the game.
//! - **Simulate** runs the session with no window: the traversal bot plays the round asked for
//!   with `--round N`, or every round in order, at the game's 60 Hz. The studio pauses, resumes,
//!   steps and stops it, and each status carries the round, phase, Troy's feet and the scores.
//!   Progress is kept in memory, so Play never touches the player's saves.
//!
//! The game has one scene, Skeleton Row, so it plays that whatever level is open in World, and
//! it starts from the hoist (or a checkpoint), not from the editor camera.

use std::time::{Duration, Instant};

use mer_gameplay::MemorySaveStorage;
use mer_kernel::pie::{Hello, PieArgs, PieCommand, PieLink, PieMode, PieStart, TickGate};
use serde_json::json;

use crate::bot::Bot;
use crate::round::{Phase, Round};
use crate::session::{GameEvent, Session, SessionDesc, Start};

/// What people call the game.
pub const NAME: &str = "Sky Pool Drop";
/// Ticks of game time the bot gets per round before Simulate moves on, as `--headless --bot`.
const ROUND_TICKS: u64 = 60 * 180;
/// The most ticks one pass of the loop runs, so commands are read between them.
const MAX_BATCH: u32 = 8;

/// What a Simulate run plays.
#[derive(Clone, Debug, PartialEq)]
pub struct SimulateOptions {
    /// The rounds, in order. A single round is played as if the ones before it were landed.
    pub rounds: Vec<Round>,
    pub start: Start,
    pub seed: u64,
    pub workers: usize,
}

/// The hello for this run: what the game honours in its mode.
pub fn hello(args: &PieArgs) -> Hello {
    let window = args.mode == PieMode::Standalone;
    let mut note = vec![format!(
        "{NAME} has one scene, Skeleton Row, and plays it whatever level is open."
    )];
    if matches!(args.start, PieStart::Camera(_)) {
        note.push("It starts from the hoist, not from the editor camera.".into());
    }
    if window {
        note.push(
            "Its window does not take pause or step from the studio yet; press Esc in the game to pause."
                .into(),
        );
    } else {
        note.push("The traversal bot plays; progress stays in memory.".into());
    }
    Hello {
        game: NAME.into(),
        window,
        pause: !window,
        step: !window,
        start: "player_start".into(),
        level: None,
        tick_hz: (!window).then_some(60),
        note: note.join(" "),
    }
}

/// Runs a Play session: the window for Standalone, the bot for Simulate. `client` opens the
/// window; it returns when the player quits.
pub fn run(
    args: &PieArgs,
    simulate: SimulateOptions,
    client: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let link = PieLink::connect(&hello(args));
    match args.mode {
        PieMode::Standalone => {
            watch_for_stop(link);
            client()
        }
        PieMode::Simulate => {
            let result = self::simulate(&link, args.paused, &simulate);
            match &result {
                Ok(reason) => link.bye(0, reason),
                Err(error) => link.bye(1, error),
            }
            result.map(|_| ())
        }
    }
}

/// Ends the windowed game when the studio says stop or goes away.
fn watch_for_stop(link: PieLink) {
    let spawned = std::thread::Builder::new()
        .name("pie-watch".into())
        .spawn(move || loop {
            match link.wait(Duration::from_secs(1)) {
                Some(PieCommand::Stop) => {
                    link.bye(0, "stopped");
                    std::process::exit(0);
                }
                Some(PieCommand::Status) => link.status(None, false, None),
                // The hello said the window takes neither.
                Some(PieCommand::Pause | PieCommand::Resume | PieCommand::Step(_)) | None => {}
            }
        });
    if let Err(e) = spawned {
        eprintln!("sky-pool-drop: Play's stop will not reach the game: {e}");
    }
}

/// One line for the log, for the events a person follows.
pub fn describe(round: Round, event: &GameEvent) -> Option<String> {
    let title = round.title();
    Some(match event {
        GameEvent::RoundStarted(_) => format!("{title}: started"),
        GameEvent::HoistStarted => format!("{title}: riding the hoist"),
        GameEvent::CheckpointReached(id) => format!("{title}: checkpoint {id}"),
        GameEvent::Jumped => format!("{title}: jumped"),
        GameEvent::FellOffBeam => format!("{title}: fell off the beam"),
        GameEvent::Slab(miss) => format!(
            "{title}: slab, {:.1} m from the water at {:.1} m/s",
            miss.distance_m, miss.speed_m_s
        ),
        GameEvent::Splash(card) => format!("{title}: splash, {:.1}", card.shown()),
        GameEvent::Respawned {
            checkpoint,
            after_s,
        } => match checkpoint {
            Some(id) => format!("{title}: back at checkpoint {id} after {after_s:.1} s"),
            None => format!("{title}: back at the start after {after_s:.1} s"),
        },
        _ => return None,
    })
}

/// The status `detail`: where the round is and the scores so far.
fn detail(session: &Session, round: Round) -> String {
    let feet = session.feet().0;
    let results: Vec<_> = session
        .results
        .iter()
        .map(|r| json!({"round": r.round.title(), "score": (r.card.shown() * 10.0).round() / 10.0, "slabs": r.slabs}))
        .collect();
    json!({
        "round": round.title(),
        "phase": session.phase.name(),
        "feet": [feet.x, feet.y, feet.z],
        "checkpoint": session.checkpoint_reached,
        "slabs": session.stats.slabs,
        "time_s": session.time_s(),
        "results": results,
    })
    .to_string()
}

/// The bot plays the rounds while the studio's gate lets ticks through. Returns why it ended.
fn simulate(
    link: &PieLink,
    paused: bool,
    options: &SimulateOptions,
) -> Result<&'static str, String> {
    let desc = SessionDesc::shipped(options.workers, options.seed).map_err(|e| e.to_string())?;
    let mut session = Session::new(desc, MemorySaveStorage::new()).map_err(|e| e.to_string())?;
    if options.rounds.len() == 1 {
        let mut progress = session.progress();
        progress.unlocked = [true; 4];
        session.world.insert_resource(progress);
    }
    let mut rounds = options.rounds.iter().copied();
    let Some(mut round) = rounds.next() else {
        return Ok("no rounds to play");
    };
    session
        .start_round(round, options.start)
        .map_err(|e| e.to_string())?;
    let mut bot = Bot::new(round, options.start);
    let mut from = session.tick;
    let mut gate = TickGate::new(paused);
    let tick = Duration::from_secs_f32(session.dt);
    let mut next = Instant::now();
    let mut last_status = Instant::now();
    link.status(
        Some(session.tick),
        gate.paused(),
        Some(&detail(&session, round)),
    );
    loop {
        let idle = gate.paused() && gate.pending_steps() == 0;
        let mut commands = link.poll();
        if commands.is_empty() && idle {
            commands.extend(link.wait(Duration::from_millis(100)));
        }
        let mut report = false;
        for command in commands {
            match command {
                PieCommand::Stop => return Ok("stopped"),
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
            while next <= now && due < MAX_BATCH {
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
        let ran = gate.allow(due, MAX_BATCH);
        for _ in 0..ran {
            let input = bot.act(&session);
            session.step(input);
            for event in &session.events {
                if let Some(line) = describe(round, event) {
                    println!("{line}");
                }
            }
            let over = session.phase == Phase::Over;
            if over || session.tick - from >= ROUND_TICKS {
                match session.results.last().filter(|_| over) {
                    Some(r) => println!(
                        "{}: {:.1} (slabs {}, {:.1} s)",
                        round.title(),
                        r.card.shown(),
                        r.slabs,
                        r.time_s
                    ),
                    None => println!("{}: did not land in {ROUND_TICKS} ticks", round.title()),
                }
                let Some(following) = rounds.next() else {
                    link.status(
                        Some(session.tick),
                        gate.paused(),
                        Some(&detail(&session, round)),
                    );
                    return Ok("every round played");
                };
                round = following;
                session
                    .start_round(round, options.start)
                    .map_err(|e| e.to_string())?;
                bot = Bot::new(round, options.start);
                from = session.tick;
                report = true;
            }
        }
        // Report after a step finishes, on request, on a change, and four times a second.
        let stepped = stepping && gate.pending_steps() == 0;
        if report || stepped || (ran > 0 && last_status.elapsed() >= Duration::from_millis(250)) {
            link.status(
                Some(session.tick),
                gate.paused(),
                Some(&detail(&session, round)),
            );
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

#[cfg(test)]
mod tests {
    use super::*;
    use mer_kernel::pie::CameraStart;

    #[test]
    fn the_hello_says_what_each_mode_takes_from_the_studio() {
        let window = hello(&PieArgs::default());
        assert!(window.window && !window.pause && !window.step);
        assert!(window.note.contains("Esc"));
        let simulate = hello(&PieArgs {
            mode: PieMode::Simulate,
            start: PieStart::Camera(CameraStart {
                position: [0.0; 3],
                yaw_deg: 0.0,
                pitch_deg: 0.0,
            }),
            ..PieArgs::default()
        });
        assert!(!simulate.window && simulate.pause && simulate.step);
        assert_eq!(simulate.start, "player_start");
        assert_eq!(simulate.tick_hz, Some(60));
        assert!(simulate.note.contains("not from the editor camera"));
    }

    #[test]
    fn the_log_follows_the_moments_that_matter() {
        assert_eq!(
            describe(Round::TierTwo, &GameEvent::CheckpointReached(2)).as_deref(),
            Some("Tier two: checkpoint 2")
        );
        assert_eq!(describe(Round::TierOne, &GameEvent::LadderRung), None);
    }
}
