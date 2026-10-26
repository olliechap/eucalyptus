//! `eucalyptus-session`: the child process of one process session. `eucalyptus-mcp serve`
//! starts these; see `euc_engine_mcp::serve_session_child`.
//!
//! Unlike `eucalyptus-mcp` it keeps the system allocator: a game plugin library allocates with
//! its own, so the two must agree on how every block is laid out.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
eucalyptus-session: one process session of the Eucalyptus engine's MCP server

Usage:
  eucalyptus-session [--root DIR] [--plugin LIB] [--memory-mb N] [--workers N]

Reads one JSON call a line on stdin ({\"tool\": ..., \"args\": {...}}) and writes one result a
line on stdout, until stdin closes. eucalyptus-mcp serve starts it for `session_open` with
`\"mode\": \"process\"`; there is no need to run it by hand.
";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let mut take = |flag: &str| {
        let at = args.iter().position(|arg| arg == flag)?;
        args.remove(at);
        (at < args.len()).then(|| args.remove(at))
    };
    let root = PathBuf::from(take("--root").unwrap_or_else(|| ".".into()));
    let plugin = take("--plugin").map(PathBuf::from);
    let number = |value: Option<String>, flag: &str| -> Result<Option<u64>, String> {
        value
            .map(|text| text.parse().map_err(|_| format!("{flag} needs a number")))
            .transpose()
    };
    let limits = number(take("--memory-mb"), "--memory-mb")
        .and_then(|memory| Ok((memory, number(take("--workers"), "--workers")?)));
    let result = limits.and_then(|(memory_mb, workers)| {
        euc_engine_mcp::serve_session_child(&root, plugin, memory_mb, workers.unwrap_or(0) as usize)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("eucalyptus-session: {message}");
            ExitCode::FAILURE
        }
    }
}
