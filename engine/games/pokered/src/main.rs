//! The game's program. It opens the game's window through the engine's game client
//! (`euc_client`) on the 2D pixel canvas and plays from the data pack. `--data PATH` names the
//! pack (remembered for later runs; `POKERED_DATA` works too), `--voxel` starts in the voxel
//! view (F2 or Select switches views), `--size WxH` keeps the window
//! at that size, `--silent` plays no sound, and `--shot PATH` starts a new game, saves one
//! screenshot and quits. Escape quits.
//!
//! The studio's Play builds it and runs it with `--pie` flags, through the engine's Play adapter
//! (`euc_kernel::pie::PieGame`): Standalone opens the same window, and Simulate runs the plugin's
//! app with no window at its fixed tick, which Play pauses, steps and stops.

use std::path::PathBuf;
use std::process::ExitCode;

use euc_client::{ClientArgs, CLIENT_USAGE};
use euc_kernel::pie::{PieArgs, PieGame};
use euc_kernel::{App, AppDesc};

use pokered::client::{NAME, PROGRAM};
use pokered::PokeredPlugin as Plugin;

/// The plugin's app, which Play's Simulate steps at its fixed tick.
fn app(desc: AppDesc) -> Result<App, String> {
    let mut app = App::new(desc).map_err(|e| e.to_string())?;
    app.add_plugin(&Plugin).map_err(|e| e.to_string())?;
    Ok(app)
}

/// The game's own arguments.
struct Own {
    data: Option<PathBuf>,
    shots: Option<PathBuf>,
    voxel: bool,
}

/// Takes `--data PATH`, `--bot-shots DIR` and `--voxel` out of the arguments.
fn take_own(args: Vec<String>) -> Result<(Own, Vec<String>), String> {
    let (mut data, mut shots, mut voxel) = (None, None, false);
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(it.next().ok_or("--data needs a folder")?)),
            "--voxel" => voxel = true,
            "--bot-shots" => {
                shots = Some(PathBuf::from(
                    it.next().ok_or("--bot-shots needs a folder")?,
                ))
            }
            _ => rest.push(arg),
        }
    }
    Ok((Own { data, shots, voxel }, rest))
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
    let (Own { data, shots, voxel }, rest) = match take_own(rest) {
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
            eprintln!("usage: {PROGRAM} [--data PATH] [--voxel] {CLIENT_USAGE}");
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
                || pokered::client::run(&args, data.as_deref(), voxel),
                |_| app(desc),
            )
        }
        None => pokered::client::run(&args, data.as_deref(), voxel),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            ExitCode::FAILURE
        }
    }
}
