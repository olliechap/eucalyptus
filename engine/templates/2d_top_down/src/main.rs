//! The game's program. With no flags it opens the game's window through the engine's game
//! client (`euc_client`) on the pixel canvas; Esc closes it. `--size WxH` keeps the window at
//! that size, `--silent` plays no sound, and `--shot PATH` saves one screenshot and quits.
//!
//! Its content comes through the client: the cook's `content.mpak` beside a packaged program,
//! `content/` under cargo, or the package or folder named by `TEMPLATE_2D_TOP_DOWN_CONTENT`.
//!
//! The studio's Play builds it and runs it with `--pie` flags, through the engine's Play adapter
//! (`euc_kernel::pie::PieGame`): Standalone opens the same window, and Simulate runs the plugin's
//! app with no window at its fixed tick, which Play pauses, steps and stops.

use std::process::ExitCode;

use euc_client::{ClientArgs, ClientDesc, CLIENT_USAGE};
use euc_kernel::pie::{PieArgs, PieGame};
use euc_kernel::{App, AppDesc};

use template_2d_top_down::view::View;
use template_2d_top_down::Template2dTopDownPlugin as Plugin;

/// What people call the game.
const NAME: &str = "Template Game Name";
/// The program's name, which is the game's folder name.
const PROGRAM: &str = "template-2d-top-down";
/// The environment variable that names another package or content folder to load.
const CONTENT_VAR: &str = "TEMPLATE_2D_TOP_DOWN_CONTENT";
/// The game's content folder, which cargo runs load.
const DEV_CONTENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/content");

/// Opens the game's window and runs it until the player closes it.
fn window(args: &ClientArgs) -> Result<(), String> {
    let mut desc = ClientDesc::new(NAME, PROGRAM).two_d();
    desc.input = View::input();
    desc.content = Some(euc_client::content_source(CONTENT_VAR, DEV_CONTENT));
    args.apply(&mut desc);
    let shot = args.shot.clone();
    euc_client::run(desc, |client| Ok(View::new(client)?.with_shot(shot)))
}

/// The plugin's app, which Play's Simulate steps at its fixed tick.
fn app(desc: AppDesc) -> Result<App, String> {
    let mut app = App::new(desc).map_err(|e| e.to_string())?;
    app.add_plugin(&Plugin::new()).map_err(|e| e.to_string())?;
    Ok(app)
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
    let args = match ClientArgs::take(rest) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("{PROGRAM}: unknown argument {}", rest[0]);
            eprintln!("usage: {PROGRAM} {CLIENT_USAGE}");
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
            game.run_with_window(play, || window(&args), |_| app(desc))
        }
        None => window(&args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{PROGRAM}: {e}");
            ExitCode::FAILURE
        }
    }
}
