//! The phone measurement page (VER-75); the scene and its phases are in the library.

use std::process::ExitCode;

use euc_client::{ClientArgs, CLIENT_USAGE};
use web_phone::{desc, Town};

fn main() -> ExitCode {
    let args = match ClientArgs::take(std::env::args().skip(1)) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("web-phone: unknown arguments {rest:?}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("web-phone: {e}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let mut desc = desc();
    args.apply(&mut desc);
    let shot = args.shot.clone();
    match euc_client::run(desc, |client| Ok(Town::new(client)?.with_shot(shot))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-phone: {e}");
            ExitCode::FAILURE
        }
    }
}
