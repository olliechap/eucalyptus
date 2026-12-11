//! The browser smoke's 3D fixture (VER-32); the scene is in the library.

use std::process::ExitCode;

use euc_client::{ClientArgs, ClientDesc, CLIENT_USAGE};
use web_smoke_3d::{Fixture, SIZE};

fn main() -> ExitCode {
    let args = match ClientArgs::take(std::env::args().skip(1)) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("web-smoke-3d: unknown arguments {rest:?}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("web-smoke-3d: {e}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let mut desc = ClientDesc::new("Web smoke 3D", "web-smoke-3d");
    (desc.width, desc.height) = SIZE;
    desc.input = Fixture::input();
    desc.frame_checks = true;
    desc.silent = true;
    args.apply(&mut desc);
    let shot = args.shot.clone();
    match euc_client::run(desc, |client| Ok(Fixture::new(client)?.with_shot(shot))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-smoke-3d: {e}");
            ExitCode::FAILURE
        }
    }
}
