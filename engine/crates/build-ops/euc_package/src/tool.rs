//! Running external tools (cargo, signtool, codesign, xcrun, steamcmd) as child processes.
//! Packaging never links a vendor SDK; it runs the vendor's program and reads its exit code.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Output};

use crate::PackageError;

/// The cargo that runs this process, or `cargo` from `PATH`.
pub(crate) fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// Runs `program` with `args` and returns its output. A non-zero exit is an error that quotes
/// the end of the tool's error output.
pub(crate) fn run(
    program: &OsStr,
    args: &[impl AsRef<OsStr>],
    cwd: Option<&Path>,
) -> Result<Output, PackageError> {
    let name = Path::new(program)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string_lossy().into_owned());
    let mut command = Command::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command.output().map_err(|err| PackageError::Tool {
        tool: name.clone(),
        message: format!("could not start: {err}"),
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(12).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        return Err(PackageError::Tool {
            tool: name,
            message: format!("exited with {}: {}", output.status, tail.join("\n")),
        });
    }
    Ok(output)
}
