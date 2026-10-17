//! The Sky Pool Drop binary. With no flags it opens the game's window. `--headless --bot` plays
//! every round with the traversal bot and prints each result. `--shots DIR` opens the window, lets
//! the bot play and saves screenshots of each round's key moments. The studio's Play runs it with
//! `--pie` flags (`sky_pool_drop::pie`).

use std::path::PathBuf;
use std::process::ExitCode;

use mer_gameplay::MemorySaveStorage;
use mer_kernel::pie::PieArgs;
use sky_pool_drop::bot::{play_round, Bot};
use sky_pool_drop::client::{self, ClientOptions};
use sky_pool_drop::pie::SimulateOptions;
use sky_pool_drop::round::Round;
use sky_pool_drop::session::{Session, SessionDesc, Start};

const USAGE: &str = "usage: sky-pool-drop [--headless --bot] [--round N] [--checkpoint] \
     [--seed N] [--workers N] [--shots DIR] [--silent] [--size WxH]";

#[derive(Debug, Default)]
struct Args {
    headless: bool,
    bot: bool,
    round: Option<Round>,
    checkpoint: bool,
    seed: u64,
    workers: usize,
    shots: Option<PathBuf>,
    silent: bool,
    size: Option<(u32, u32)>,
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        seed: 7,
        ..Args::default()
    };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--headless" => args.headless = true,
            "--bot" => args.bot = true,
            "--checkpoint" => args.checkpoint = true,
            "--silent" => args.silent = true,
            "--shots" => args.shots = Some(PathBuf::from(value("--shots")?)),
            "--size" => {
                let text = value("--size")?;
                let (w, h) = text.split_once('x').ok_or("--size is WIDTHxHEIGHT")?;
                let w = w.parse().map_err(|e| format!("--size: {e}"))?;
                let h = h.parse().map_err(|e| format!("--size: {e}"))?;
                args.size = Some((w, h));
            }
            "--round" => {
                let n: usize = value("--round")?
                    .parse()
                    .map_err(|e| format!("--round: {e}"))?;
                args.round = Some(
                    n.checked_sub(1)
                        .and_then(Round::from_index)
                        .ok_or("--round is 1 to 4")?,
                );
            }
            "--seed" => {
                args.seed = value("--seed")?
                    .parse()
                    .map_err(|e| format!("--seed: {e}"))?
            }
            "--workers" => {
                args.workers = value("--workers")?
                    .parse()
                    .map_err(|e| format!("--workers: {e}"))?
            }
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(args)
}

/// Plays the rounds with the bot and prints each result. Fails if any round does not land.
fn headless_bot(args: &Args) -> Result<(), String> {
    let desc = SessionDesc::shipped(args.workers, args.seed).map_err(|e| e.to_string())?;
    let mut session = Session::new(desc, MemorySaveStorage::new()).map_err(|e| e.to_string())?;
    let start = if args.checkpoint {
        Start::Checkpoint
    } else {
        Start::Hoist
    };
    let rounds: Vec<Round> = match args.round {
        Some(round) => {
            // A single round is played as if the ones before it were landed.
            let mut progress = session.progress();
            progress.unlocked = [true; 4];
            session.world.insert_resource(progress);
            vec![round]
        }
        None => Round::ALL.to_vec(),
    };
    let mut failed = false;
    for round in rounds {
        let run = play_round(&mut session, round, start, Bot::new(round, start), 60 * 180)
            .map_err(|e| e.to_string())?;
        match &run.result {
            Some(r) => println!(
                "{}: {:.1} (line {:.2} m, speed {:.1} m/s, tilt {:.0} deg) cards {:?} \
                 slabs {} time {:.1} s{}",
                round.title(),
                r.card.shown(),
                r.card.offset_m,
                r.card.speed_m_s,
                r.card.tilt_deg,
                r.cards.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
                r.slabs,
                r.time_s,
                if r.new_best { ", new best" } else { "" },
            ),
            None => {
                failed = true;
                println!(
                    "{}: did not land in {} ticks (slabs {})",
                    round.title(),
                    run.ticks,
                    run.slabs
                );
            }
        }
    }
    if !session.faults.is_empty() {
        println!("script faults: {:?}", session.faults);
        failed = true;
    }
    if failed {
        Err("a round did not land".into())
    } else {
        Ok(())
    }
}

/// Opens the game's window and plays until the player quits.
fn window(args: &Args) -> Result<(), String> {
    let defaults = ClientOptions::default();
    let (width, height) = args.size.unwrap_or((defaults.width, defaults.height));
    client::run(ClientOptions {
        width,
        height,
        round: args.round,
        shots: args.shots.clone(),
        silent: args.silent,
        seed: args.seed,
        workers: if args.workers == 0 {
            defaults.workers
        } else {
            args.workers
        },
        display: args.size.is_none() && args.shots.is_none(),
    })
}

fn main() -> ExitCode {
    // The studio's Play passes `--pie` flags; take them out before the game's own.
    let (play, rest) = match PieArgs::take(std::env::args().skip(1)) {
        Ok(taken) => taken,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let args = match parse(rest.into_iter()) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let result = if let Some(play) = &play {
        let simulate = SimulateOptions {
            rounds: args
                .round
                .map_or_else(|| Round::ALL.to_vec(), |round| vec![round]),
            start: if args.checkpoint {
                Start::Checkpoint
            } else {
                Start::Hoist
            },
            seed: args.seed,
            workers: args.workers,
        };
        sky_pool_drop::pie::run(play, simulate, || window(&args))
    } else if args.headless {
        if args.bot {
            headless_bot(&args)
        } else {
            Err(format!("--headless needs --bot\n{USAGE}"))
        }
    } else {
        window(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sky-pool-drop: {e}");
            ExitCode::FAILURE
        }
    }
}
