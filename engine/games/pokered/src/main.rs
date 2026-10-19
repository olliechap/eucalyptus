//! The game's program. It opens the game's window through the engine's game client
//! (`mer_client`) on the 2D pixel canvas and plays from the data pack. `--data PATH` names the
//! pack (remembered for later runs; `POKERED_DATA` works too), `--size WxH` keeps the window
//! at that size, `--silent` plays no sound, and `--shot PATH` starts a new game, saves one
//! screenshot and quits. Escape quits.
//!
//! The studio's Play builds it and runs it with `--pie` flags, through the engine's Play adapter
//! (`mer_kernel::pie::PieGame`): Standalone opens the same window, and Simulate runs the plugin's
//! app with no window at its fixed tick, which Play pauses, steps and stops.

use std::path::PathBuf;
use std::process::ExitCode;

use mer_client::{ClientArgs, CLIENT_USAGE};
use mer_kernel::pie::{PieArgs, PieGame};
use mer_kernel::{App, AppDesc};

use pokered::client::{NAME, PROGRAM};
use pokered::PokeredPlugin as Plugin;

/// The plugin's app, which Play's Simulate steps at its fixed tick.
fn app(desc: AppDesc) -> Result<App, String> {
    let mut app = App::new(desc).map_err(|e| e.to_string())?;
    app.add_plugin(&Plugin).map_err(|e| e.to_string())?;
    Ok(app)
}

/// Takes `--data PATH` and `--bot-shots DIR` out of the arguments.
#[allow(clippy::type_complexity)]
fn take_own(args: Vec<String>) -> Result<(Option<PathBuf>, Option<PathBuf>, Vec<String>), String> {
    let (mut data, mut shots) = (None, None);
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(it.next().ok_or("--data needs a folder")?)),
            "--bot-shots" => {
                shots = Some(PathBuf::from(
                    it.next().ok_or("--bot-shots needs a folder")?,
                ))
            }
            _ => rest.push(arg),
        }
    }
    Ok((data, shots, rest))
}

fn main() -> ExitCode {
    // The studio's Play passes `--pie` flags; take them out before the window's own.
    let (play, rest) = match PieArgs::take(std::env::args().skip(1)) {
        Ok(taken) => taken,
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            return ExitCode::from(2);
        }
    };
    let (data, shots, rest) = match take_own(rest) {
        Ok(taken) => taken,
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(dir) = shots {
        return match pokered::client::bot_shots(&dir, data.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{PROGRAM}: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let args = match ClientArgs::take(rest) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("{PROGRAM}: unknown argument {}", rest[0]);
            eprintln!("usage: {PROGRAM} [--data PATH] {CLIENT_USAGE}");
            return ExitCode::from(2);
        }
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match &play {
        Some(play) => {
            let desc = AppDesc::default();
            let game = PieGame::new(NAME, desc.tick_rate);
            game.run_with_window(
                play,
                || pokered::client::run(&args, data.as_deref()),
                |_| app(desc),
            )
        }
        None => pokered::client::run(&args, data.as_deref()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            ExitCode::FAILURE
        }
    }
}
