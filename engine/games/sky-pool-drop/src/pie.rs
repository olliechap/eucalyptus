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
//!
//! The engine's adapter (`mer_kernel::pie::PieGame`) does the rest of Play: the hello, the
//! fixed-tick loop with the studio's pause, step and stop, and stop for the window. This file
//! holds only what is the game's: [`game`] says what it is, and the bot's run steps a round and
//! reports it.

use mer_gameplay::MemorySaveStorage;
use mer_kernel::pie::{Hello, PieArgs, PieGame, PieSimulation, PieStep};
use serde_json::json;

use crate::bot::Bot;
use crate::round::{Phase, Round};
use crate::session::{GameEvent, Session, SessionDesc, Start};

/// What people call the game.
pub const NAME: &str = "Sky Pool Drop";
/// The session's fixed ticks per second.
const TICK_HZ: u32 = 60;
/// Ticks of game time the bot gets per round before Simulate moves on, as `--headless --bot`.
const ROUND_TICKS: u64 = 60 * 180;

/// What a Simulate run plays.
#[derive(Clone, Debug, PartialEq)]
pub struct SimulateOptions {
    /// The rounds, in order. A single round is played as if the ones before it were landed.
    pub rounds: Vec<Round>,
    pub start: Start,
    pub seed: u64,
    pub workers: usize,
}

/// What the game tells the studio's Play: its one scene, the hoist it starts from, what its
/// window takes and who plays in Simulate. The engine's adapter (`mer_kernel::pie::PieGame`)
/// makes the hello from it.
pub fn game() -> PieGame {
    PieGame::new(NAME, TICK_HZ)
        .note(format!(
            "{NAME} has one scene, Skeleton Row, and plays it whatever level is open."
        ))
        .own_start("the hoist")
        .window_note(
            "Its window does not take pause or step from the studio yet; press Esc in the game to pause.",
        )
        .simulate_note("The traversal bot plays; progress stays in memory.")
}

/// The hello for this run: what the game honours in its mode.
pub fn hello(args: &PieArgs) -> Hello {
    game().hello(args, true)
}

/// Runs a Play session: the window for Standalone, the bot for Simulate. `client` opens the
/// window; it returns when the player quits.
pub fn run(
    args: &PieArgs,
    simulate: SimulateOptions,
    client: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    game().run_with_window(args, client, |_| BotRun::new(&simulate))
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

/// Simulate's run: the bot plays the rounds in order, each until it lands or its ticks run
/// out, and prints the moments a person follows.
struct BotRun {
    session: Session,
    bot: Bot,
    start: Start,
    /// The rounds still to play after `round`.
    rounds: std::vec::IntoIter<Round>,
    round: Option<Round>,
    /// The session tick the round started at.
    from: u64,
}

impl BotRun {
    fn new(options: &SimulateOptions) -> Result<Self, String> {
        let desc =
            SessionDesc::shipped(options.workers, options.seed).map_err(|e| e.to_string())?;
        let mut session =
            Session::new(desc, MemorySaveStorage::new()).map_err(|e| e.to_string())?;
        if options.rounds.len() == 1 {
            let mut progress = session.progress();
            progress.unlocked = [true; 4];
            session.world.insert_resource(progress);
        }
        let mut rounds = options.rounds.clone().into_iter();
        let round = rounds.next();
        let start = options.start;
        let bot = Bot::new(round.unwrap_or(Round::TierOne), start);
        let mut run = Self {
            from: session.tick,
            session,
            bot,
            start,
            rounds,
            round,
        };
        if let Some(round) = round {
            run.start_round(round)?;
        }
        Ok(run)
    }

    fn start_round(&mut self, round: Round) -> Result<(), String> {
        self.session
            .start_round(round, self.start)
            .map_err(|e| e.to_string())?;
        self.bot = Bot::new(round, self.start);
        self.from = self.session.tick;
        self.round = Some(round);
        Ok(())
    }
}

impl PieSimulation for BotRun {
    fn tick(&self) -> u64 {
        self.session.tick
    }

    fn step(&mut self) -> Result<PieStep, String> {
        let Some(round) = self.round else {
            return Ok(PieStep::Finished("no rounds to play".into()));
        };
        let input = self.bot.act(&self.session);
        self.session.step(input);
        for event in &self.session.events {
            if let Some(line) = describe(round, event) {
                println!("{line}");
            }
        }
        let over = self.session.phase == Phase::Over;
        if !over && self.session.tick - self.from < ROUND_TICKS {
            return Ok(PieStep::Continue);
        }
        match self.session.results.last().filter(|_| over) {
            Some(r) => println!(
                "{}: {:.1} (slabs {}, {:.1} s)",
                round.title(),
                r.card.shown(),
                r.slabs,
                r.time_s
            ),
            None => println!("{}: did not land in {ROUND_TICKS} ticks", round.title()),
        }
        match self.rounds.next() {
            Some(following) => {
                self.start_round(following)?;
                Ok(PieStep::Report)
            }
            None => Ok(PieStep::Finished("every round played".into())),
        }
    }

    fn detail(&self) -> Option<String> {
        self.round.map(|round| detail(&self.session, round))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_kernel::pie::{CameraStart, PieMode, PieStart};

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
