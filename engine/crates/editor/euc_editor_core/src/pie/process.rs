//! Running a game as a child process: build it with cargo, start its binary, read its output
//! and write its commands, all on background threads so the editor never waits on them.
//!
//! [`CargoLauncher`] builds with `cargo build --offline`, so Play never fetches crates: the
//! studio uses the network only when a person presses Sync, Push or a lock. [`ExeLauncher`]
//! runs a program that is already built, as tests and packaged games do.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use euc_kernel::pie::PieCommand;
use serde_json::Value as Json;

use super::{LineLevel, PieLauncher, PieRun, PieTarget, RunEvent};

/// Which cargo profile Play builds (`editor.pie.build_profile`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuildProfile {
    /// The studio's own: `dev` when the studio is a debug build, else `release`. The game then
    /// shares the engine the studio already compiled.
    #[default]
    Studio,
    Dev,
    Release,
}

impl BuildProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildProfile::Studio => "studio",
            BuildProfile::Dev => "dev",
            BuildProfile::Release => "release",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "studio" => Some(BuildProfile::Studio),
            "dev" => Some(BuildProfile::Dev),
            "release" => Some(BuildProfile::Release),
            _ => None,
        }
    }

    /// True when it builds with `--release`.
    pub fn release(self) -> bool {
        match self {
            BuildProfile::Studio => !cfg!(debug_assertions),
            BuildProfile::Dev => false,
            BuildProfile::Release => true,
        }
    }
}

/// Builds the game with cargo in the project's engine workspace, then runs its binary.
#[derive(Clone, Debug)]
pub struct CargoLauncher {
    /// The cargo workspace: `<project>/engine`.
    pub workspace: PathBuf,
    pub profile: BuildProfile,
}

impl CargoLauncher {
    pub fn new(workspace: impl Into<PathBuf>, profile: BuildProfile) -> Self {
        Self {
            workspace: workspace.into(),
            profile,
        }
    }

    /// The build command's arguments.
    pub fn build_args(&self, target: &PieTarget) -> Vec<String> {
        let mut args: Vec<String> = [
            "build",
            "--offline",
            "-p",
            &target.crate_name,
            "--bins",
            "--message-format=json",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if self.profile.release() {
            args.push("--release".into());
        }
        args
    }
}

/// Cargo itself: `$CARGO` when the studio was started by cargo, else `cargo` on the path.
fn cargo() -> PathBuf {
    std::env::var_os("CARGO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cargo"))
}

impl PieLauncher for CargoLauncher {
    fn launch(&mut self, target: &PieTarget, args: Vec<String>) -> Result<Box<dyn PieRun>, String> {
        let (run, tx, shared) = ProcessRun::new();
        let build = self.build_args(target);
        let workspace = self.workspace.clone();
        let target = target.clone();
        std::thread::Builder::new()
            .name("pie-build".into())
            .spawn(move || {
                let exe = match build_game(&workspace, &build, &target, &tx, &shared) {
                    Ok(exe) => exe,
                    Err(error) => {
                        if !shared.lock().unwrap_or_else(|p| p.into_inner()).cancelled {
                            let _ = tx.send(RunEvent::BuildFailed { error });
                        }
                        return;
                    }
                };
                let _ = tx.send(RunEvent::Built { exe: exe.clone() });
                start_game(&exe, &args, &target.dir, &target.launch.env, &tx, &shared);
            })
            .map_err(|e| format!("the build could not start: {e}"))?;
        Ok(Box::new(run))
    }
}

/// Runs a program that is already built.
#[derive(Clone, Debug)]
pub struct ExeLauncher {
    pub exe: PathBuf,
}

impl PieLauncher for ExeLauncher {
    fn launch(&mut self, target: &PieTarget, args: Vec<String>) -> Result<Box<dyn PieRun>, String> {
        let (run, tx, shared) = ProcessRun::new();
        let exe = self.exe.clone();
        let dir = if target.dir.is_dir() {
            target.dir.clone()
        } else {
            std::env::current_dir().unwrap_or_default()
        };
        let env = target.launch.env.clone();
        std::thread::Builder::new()
            .name("pie-start".into())
            .spawn(move || {
                let _ = tx.send(RunEvent::Built { exe: exe.clone() });
                start_game(&exe, &args, &dir, &env, &tx, &shared);
            })
            .map_err(|e| format!("the game could not start: {e}"))?;
        Ok(Box::new(run))
    }
}

/// What the background threads and the editor share.
#[derive(Default)]
struct Shared {
    /// Stop was pressed: do not start what comes next.
    cancelled: bool,
    cargo: Option<Child>,
    game: Option<Child>,
    stdin: Option<ChildStdin>,
}

type SharedRef = Arc<Mutex<Shared>>;

fn lock(shared: &SharedRef) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

/// A build and a game running in child processes.
pub struct ProcessRun {
    events: Receiver<RunEvent>,
    shared: SharedRef,
}

impl ProcessRun {
    fn new() -> (Self, Sender<RunEvent>, SharedRef) {
        let (tx, events) = channel();
        let shared: SharedRef = Arc::new(Mutex::new(Shared::default()));
        (
            Self {
                events,
                shared: Arc::clone(&shared),
            },
            tx,
            shared,
        )
    }
}

impl PieRun for ProcessRun {
    fn poll(&mut self) -> Vec<RunEvent> {
        self.events.try_iter().collect()
    }

    fn send(&mut self, command: PieCommand) -> Result<(), String> {
        let mut shared = lock(&self.shared);
        let stdin = shared
            .stdin
            .as_mut()
            .ok_or_else(|| "the game is not running".to_string())?;
        writeln!(stdin, "{}", command.line())
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("the game did not take the command: {e}"))
    }

    fn kill(&mut self) {
        let mut guard = lock(&self.shared);
        let shared = &mut *guard;
        shared.cancelled = true;
        shared.stdin = None;
        for child in [shared.cargo.as_mut(), shared.game.as_mut()]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
        }
    }
}

impl Drop for ProcessRun {
    fn drop(&mut self) {
        self.kill();
    }
}

/// A command with no console window of its own on Windows.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Builds the game and returns its program, sending the build's lines as it goes.
fn build_game(
    workspace: &Path,
    args: &[String],
    target: &PieTarget,
    tx: &Sender<RunEvent>,
    shared: &SharedRef,
) -> Result<PathBuf, String> {
    let cargo = cargo();
    let mut command = Command::new(&cargo);
    command
        .args(args)
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let line = format!("{} {}", cargo.display(), args.join(" "));
    let _ = tx.send(RunEvent::BuildLine {
        line: format!("Building: {line}"),
        level: LineLevel::Info,
    });
    let (stdout, stderr) = {
        let mut shared = lock(shared);
        if shared.cancelled {
            return Err("stopped".into());
        }
        let mut child = quiet(&mut command).spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Play builds the game with cargo, which was not found. Install Rust with rustup (https://rustup.rs/).".to_string()
            } else {
                format!("cargo did not start: {e}")
            }
        })?;
        let pipes = (child.stdout.take(), child.stderr.take());
        // The child stays shared, so Stop can end the build.
        shared.cargo = Some(child);
        pipes
    };
    let stderr_lines = stderr.map(|stderr| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut errors = Vec::new();
            for_each_line(stderr, |line| {
                let level = cargo_level(&line);
                if level == LineLevel::Error && errors.len() < 3 {
                    errors.push(line.trim().to_string());
                }
                let _ = tx.send(RunEvent::BuildLine { line, level });
            });
            errors
        })
    });
    let mut exes: Vec<(String, PathBuf)> = Vec::new();
    let mut first_error: Option<String> = None;
    if let Some(stdout) = stdout {
        for_each_line(stdout, |line| {
            let Ok(message) = serde_json::from_str::<Json>(&line) else {
                return;
            };
            match message["reason"].as_str() {
                Some("compiler-artifact") => {
                    let is_bin = message["target"]["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|k| k == "bin"));
                    if let (true, Some(exe)) = (is_bin, message["executable"].as_str()) {
                        let name = message["target"]["name"].as_str().unwrap_or("").to_string();
                        exes.push((name, PathBuf::from(exe)));
                    }
                }
                Some("compiler-message") => {
                    let level = match message["message"]["level"].as_str() {
                        Some("error") => LineLevel::Error,
                        Some("warning") => LineLevel::Warn,
                        _ => LineLevel::Info,
                    };
                    if level == LineLevel::Error && first_error.is_none() {
                        first_error = message["message"]["message"]
                            .as_str()
                            .map(|m| format!("error: {m}"));
                    }
                    let rendered = message["message"]["rendered"].as_str().unwrap_or("");
                    for line in rendered.lines() {
                        let _ = tx.send(RunEvent::BuildLine {
                            line: line.to_string(),
                            level,
                        });
                    }
                }
                _ => {}
            }
        });
    }
    let status = wait_for(shared, |s| &mut s.cargo);
    let stderr_errors = stderr_lines
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if lock(shared).cancelled {
        return Err("stopped".into());
    }
    match status {
        Some(0) => {}
        code => {
            let why = first_error
                .or_else(|| stderr_errors.into_iter().next())
                .unwrap_or_else(|| match code {
                    Some(code) => format!("cargo build ended with exit code {code}."),
                    None => "cargo build was stopped.".into(),
                });
            return Err(why);
        }
    }
    pick_exe(exes, target)
}

/// The game's program among the built ones: the one named after the game, else the only one.
fn pick_exe(exes: Vec<(String, PathBuf)>, target: &PieTarget) -> Result<PathBuf, String> {
    let named = exes
        .iter()
        .find(|(name, _)| *name == target.slug || *name == target.crate_name)
        .map(|(_, exe)| exe.clone());
    match (named, exes.len()) {
        (Some(exe), _) => Ok(exe),
        (None, 1) => Ok(exes[0].1.clone()),
        (None, 0) => Err(format!(
            "{} has no program to run yet: its crate has no binary (a src/main.rs or a [[bin]] in its Cargo.toml).",
            target.name
        )),
        (None, _) => Err(format!(
            "{} has several programs and none is named {}: {}.",
            target.name,
            target.slug,
            exes.iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// How bad a line cargo wrote to stderr is.
fn cargo_level(line: &str) -> LineLevel {
    let trimmed = line.trim_start();
    if trimmed.starts_with("error") {
        LineLevel::Error
    } else if trimmed.starts_with("warning") {
        LineLevel::Warn
    } else {
        LineLevel::Info
    }
}

/// Starts the game's program with piped stdin, stdout and stderr and `env` added to the
/// studio's environment, and reports its lines and its exit.
fn start_game(
    exe: &Path,
    args: &[String],
    dir: &Path,
    env: &[(String, String)],
    tx: &Sender<RunEvent>,
    shared: &SharedRef,
) {
    let mut command = Command::new(exe);
    command
        .args(args)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if std::env::var_os("RUST_BACKTRACE").is_none() {
        command.env("RUST_BACKTRACE", "1");
    }
    let pipes = {
        let mut shared = lock(shared);
        if shared.cancelled {
            return;
        }
        match quiet(&mut command).spawn() {
            Ok(mut child) => {
                shared.stdin = child.stdin.take();
                let pipes = (child.stdout.take(), child.stderr.take());
                shared.game = Some(child);
                pipes
            }
            Err(e) => {
                let _ = tx.send(RunEvent::Failed {
                    error: format!("{} could not run: {e}", exe.display()),
                });
                return;
            }
        }
    };
    let name = exe
        .file_name()
        .map_or_else(|| exe.display().to_string(), |n| n.to_string_lossy().into());
    let _ = tx.send(RunEvent::Started {
        command: format!("{name} {}", args.join(" ")),
    });
    let open = Arc::new(AtomicUsize::new(0));
    for (pipe, stderr) in [
        (pipes.0.map(|p| Box::new(p) as Box<dyn Read + Send>), false),
        (pipes.1.map(|p| Box::new(p) as Box<dyn Read + Send>), true),
    ] {
        let Some(pipe) = pipe else { continue };
        let tx = tx.clone();
        let open = Arc::clone(&open);
        open.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            for_each_line(pipe, |line| {
                let _ = tx.send(RunEvent::Line { line, stderr });
            });
            open.fetch_sub(1, Ordering::SeqCst);
        });
    }
    let code = wait_for(shared, |s| &mut s.game);
    // Its last lines arrive before its exit, unless something else holds its pipes open.
    let deadline = Instant::now() + Duration::from_secs(1);
    while open.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    lock(shared).stdin = None;
    let _ = tx.send(RunEvent::Exited { code });
}

/// Waits for a shared child to exit without holding the lock, so Stop can end it meanwhile.
fn wait_for(shared: &SharedRef, child: impl Fn(&mut Shared) -> &mut Option<Child>) -> Option<i32> {
    loop {
        {
            let mut guard = lock(shared);
            match child(&mut guard).as_mut().map(Child::try_wait) {
                Some(Ok(Some(status))) => return status.code(),
                Some(Ok(None)) => {}
                Some(Err(_)) | None => return None,
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Calls `each` with every line of `pipe`, without its line ending; bytes that are not UTF-8
/// are replaced.
fn for_each_line(pipe: impl Read, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                each(String::from_utf8_lossy(&buf).into_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> PieTarget {
        PieTarget::from_slug(Path::new("/project"), "sky-pool-drop")
    }

    #[test]
    fn the_build_is_offline_and_follows_the_profile() {
        let dev = CargoLauncher::new("/project/engine", BuildProfile::Dev).build_args(&target());
        assert_eq!(
            dev,
            [
                "build",
                "--offline",
                "-p",
                "sky_pool_drop",
                "--bins",
                "--message-format=json"
            ]
        );
        let release =
            CargoLauncher::new("/project/engine", BuildProfile::Release).build_args(&target());
        assert_eq!(release.last().map(String::as_str), Some("--release"));
        assert_eq!(BuildProfile::Studio.release(), !cfg!(debug_assertions));
        for profile in [
            BuildProfile::Studio,
            BuildProfile::Dev,
            BuildProfile::Release,
        ] {
            assert_eq!(BuildProfile::parse(profile.as_str()), Some(profile));
        }
    }

    #[test]
    fn the_program_is_the_one_named_after_the_game() {
        let t = target();
        let exe = |name: &str| (name.to_string(), PathBuf::from(format!("/bin/{name}")));
        assert_eq!(
            pick_exe(vec![exe("tool"), exe("sky-pool-drop")], &t).unwrap(),
            PathBuf::from("/bin/sky-pool-drop")
        );
        assert_eq!(
            pick_exe(vec![exe("spd")], &t).unwrap(),
            PathBuf::from("/bin/spd")
        );
        assert!(pick_exe(Vec::new(), &t)
            .unwrap_err()
            .contains("no program to run"));
        assert!(pick_exe(vec![exe("a"), exe("b")], &t)
            .unwrap_err()
            .contains("a, b"));
        assert_eq!(
            cargo_level("error[E0308]: mismatched types"),
            LineLevel::Error
        );
        assert_eq!(cargo_level("warning: unused"), LineLevel::Warn);
        assert_eq!(cargo_level("   Compiling sky_pool_drop"), LineLevel::Info);
    }

    #[test]
    fn lines_split_on_any_ending_and_survive_bad_bytes() {
        let mut lines = Vec::new();
        for_each_line(&b"one\r\ntwo\n\xffthree"[..], |line| lines.push(line));
        assert_eq!(lines, ["one", "two", "\u{fffd}three"]);
    }
}
