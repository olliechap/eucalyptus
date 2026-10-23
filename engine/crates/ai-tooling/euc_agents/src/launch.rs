//! Opens a terminal at the project with a harness running in it: the studio's Run and Launch.
//!
//! The terminal and the harness are the person's own programs. The harness runs the model under
//! their account, in a window they can watch and type into, so the engine still never calls a
//! model.
//!
//! A launch writes a short script to `.eucalyptus/launch/` and asks the system's terminal to run
//! it. The script builds the engine's MCP server, starts the harness, and leaves a shell open in
//! the project when the harness exits.
//!
//! | System | Terminal |
//! |---|---|
//! | macOS | Terminal, through `open -a Terminal` |
//! | Windows | a new console, through `cmd /c start` |
//! | Linux and other Unix systems | `$TERMINAL`, else the first of [`LINUX_TERMINALS`] on `PATH` |

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::harness::{find_program, task_prompt, Harness, BUILD_ARGS};
use crate::workspace::Workspace;

/// Where launch scripts go, from the project root. `.eucalyptus/` is git-ignored.
pub const LAUNCH_DIR: &str = ".eucalyptus/launch";

/// The terminals tried on Linux after `$TERMINAL`, in order: each program and the arguments
/// that go before the command it runs.
pub const LINUX_TERMINALS: [(&str, &[&str]); 14] = [
    ("xdg-terminal-exec", &["--"]),
    ("x-terminal-emulator", &["-e"]),
    ("ptyxis", &["--new-window", "--"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["-e"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("foot", &[]),
    ("xterm", &["-e"]),
];

/// The systems a launch knows how to open a terminal on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Windows,
    /// Linux and the other Unix systems, which share their terminals.
    Linux,
}

impl Os {
    pub const CURRENT: Os = if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };
}

/// Opens a terminal at the project at `root` with `harness` running in it, working on `task`
/// when there is one.
pub fn open_terminal(root: &Path, harness: &Harness, task: Option<u64>) -> Result<Launch, String> {
    let terminal = std::env::var("TERMINAL").ok();
    LaunchPlan::new(
        Os::CURRENT,
        root,
        harness,
        task,
        terminal.as_deref(),
        |program| find_program(program).is_some(),
    )?
    .run()
}

/// Like [`open_terminal`], with the harness working in a task's worktree and building into the
/// main checkout's `engine/target`.
pub fn open_terminal_in(
    root: &Path,
    workspace: &Workspace,
    harness: &Harness,
    task: Option<u64>,
) -> Result<Launch, String> {
    let terminal = std::env::var("TERMINAL").ok();
    LaunchPlan::in_workspace(
        Os::CURRENT,
        root,
        workspace,
        harness,
        task,
        terminal.as_deref(),
        |program| find_program(program).is_some(),
    )?
    .run()
}

/// What a launch does: the script it writes, and the terminal command that runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    pub script: PathBuf,
    pub text: String,
    /// The terminal program, then its arguments.
    pub terminal: Vec<String>,
    /// The folder the terminal program starts in.
    pub dir: PathBuf,
}

impl LaunchPlan {
    /// Plans a launch on `os`. `terminal_var` is `$TERMINAL`, and `found` says whether a program
    /// is on `PATH`.
    pub fn new(
        os: Os,
        root: &Path,
        harness: &Harness,
        task: Option<u64>,
        terminal_var: Option<&str>,
        found: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        Self::plan(os, root, None, harness, task, terminal_var, found)
    }

    /// Plans a launch whose harness works in `workspace`, the worktree of a task. The script
    /// still goes in the project's launch folder.
    pub fn in_workspace(
        os: Os,
        root: &Path,
        workspace: &Workspace,
        harness: &Harness,
        task: Option<u64>,
        terminal_var: Option<&str>,
        found: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        let work = (workspace.path.as_path(), workspace.target_dir());
        let work = (work.0, work.1.as_path());
        Self::plan(os, root, Some(work), harness, task, terminal_var, found)
    }

    /// `work` is the folder the harness runs in and the build folder, when not the project.
    fn plan(
        os: Os,
        root: &Path,
        work: Option<(&Path, &Path)>,
        harness: &Harness,
        task: Option<u64>,
        terminal_var: Option<&str>,
        found: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        let prompt = task.map(task_prompt);
        let Some(start) = harness.start_args(prompt.as_deref()) else {
            return Err(format!(
                "{} has no command line. Open it from its own window.",
                harness.name
            ));
        };
        let (name, what) = match task {
            Some(id) => (
                format!("{}-task-{id}", harness.id),
                format!("{} on task {id}", harness.name),
            ),
            None => (harness.id.to_string(), harness.name.to_string()),
        };
        let dir = plain_path(
            &LAUNCH_DIR
                .split('/')
                .fold(root.to_path_buf(), |dir, part| dir.join(part)),
        );
        let root = plain_path(root);
        let (cwd, target) = match work {
            Some((cwd, target)) => (plain_path(cwd), Some(plain_path(target))),
            None => (root.clone(), None),
        };
        let target = target.as_deref();
        Ok(match os {
            Os::Windows => {
                let file = format!("{name}.cmd");
                Self {
                    script: dir.join(&file),
                    text: cmd_script(&cwd, target, &what, &start),
                    // `start` opens a new console. It runs the script by its bare name from the
                    // launch folder, so no path goes through `cmd`'s quoting rules.
                    terminal: ["cmd", "/c", "start", "cmd", "/k", &file]
                        .map(String::from)
                        .to_vec(),
                    dir,
                }
            }
            Os::MacOs => {
                let script = dir.join(format!("{name}.command"));
                Self {
                    terminal: ["open", "-a", "Terminal", &script.display().to_string()]
                        .map(String::from)
                        .to_vec(),
                    text: sh_script(&cwd, target, &what, &start),
                    script,
                    dir: cwd.clone(),
                }
            }
            Os::Linux => {
                let script = dir.join(format!("{name}.sh"));
                let mut terminal = linux_terminal(terminal_var, &found).ok_or(
                    "No terminal found. Set TERMINAL to your terminal's program, or copy the command and run it yourself.",
                )?;
                terminal.push(script.display().to_string());
                Self {
                    terminal,
                    text: sh_script(&cwd, target, &what, &start),
                    script,
                    dir: cwd.clone(),
                }
            }
        })
    }

    /// Writes the script and starts the terminal.
    pub fn run(&self) -> Result<Launch, String> {
        let fail = |what: &str, error: std::io::Error| format!("Could not {what}: {error}");
        if let Some(dir) = self.script.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fail("make the launch folder", e))?;
        }
        std::fs::write(&self.script, &self.text).map_err(|e| fail("write the launch script", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.script, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| fail("make the launch script runnable", e))?;
        }
        let (program, args) = self.terminal.split_first().ok_or("No terminal to start.")?;
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Its own process group, so closing the terminal the studio runs in leaves it open.
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: `cmd /c start` needs no window of its own.
            command.creation_flags(0x0800_0000);
        }
        let child = command
            .spawn()
            .map_err(|e| fail(&format!("start {program}"), e))?;
        Ok(Launch {
            terminal: program.clone(),
            child,
            started: Instant::now(),
        })
    }
}

/// A terminal program the studio started.
#[derive(Debug)]
pub struct Launch {
    /// Its program, such as `open` or `gnome-terminal`.
    pub terminal: String,
    child: Child,
    started: Instant,
}

impl Launch {
    /// A terminal program that fails to open a window fails within this time. One that runs
    /// longer had its window open, and may exit with any status when the window closes.
    const FAILS_WITHIN: Duration = Duration::from_secs(5);

    /// `None` while the program runs: some terminals run as long as their window is open, others
    /// hand the window on and exit at once. Then `Ok`, or why the window did not open.
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) if status.success() || self.started.elapsed() > Self::FAILS_WITHIN => {
                Some(Ok(()))
            }
            Ok(Some(status)) => Some(Err(format!("{} stopped with {status}.", self.terminal))),
            Err(error) => Some(Err(format!("{}: {error}", self.terminal))),
        }
    }
}

/// `$TERMINAL` with `-e`, when its program is on `PATH`, else the first of [`LINUX_TERMINALS`]
/// that is.
fn linux_terminal(
    terminal_var: Option<&str>,
    found: &impl Fn(&str) -> bool,
) -> Option<Vec<String>> {
    let custom: Vec<String> = terminal_var
        .unwrap_or_default()
        .split_whitespace()
        .map(String::from)
        .collect();
    if custom.first().is_some_and(|program| found(program)) {
        return Some(custom.into_iter().chain(["-e".to_string()]).collect());
    }
    let (program, args) = LINUX_TERMINALS.iter().find(|(program, _)| found(program))?;
    Some(
        std::iter::once(program)
            .chain(args.iter())
            .map(|word| word.to_string())
            .collect(),
    )
}

/// The script for macOS and Linux.
fn sh_script(root: &Path, target: Option<&Path>, what: &str, start: &[String]) -> String {
    let start: Vec<String> = start.iter().map(|word| sh_quote(word)).collect();
    let target = target
        .map(|dir| {
            format!(
                "export CARGO_TARGET_DIR={}\n",
                sh_quote(&dir.display().to_string())
            )
        })
        .unwrap_or_default();
    format!(
        "#!/bin/sh\n\
         # The Eucalyptus studio wrote this to start {what}. It is safe to delete.\n\
         cd {} || exit 1\n\
         {target}\
         echo \"Getting the engine's tools ready. The first time takes a few minutes.\"\n\
         cargo {} && {}\n\
         exec \"${{SHELL:-/bin/sh}}\"\n",
        sh_quote(&root.display().to_string()),
        BUILD_ARGS.join(" "),
        start.join(" "),
    )
}

/// The script for Windows. `cmd /k` runs it and keeps the window open afterwards.
fn cmd_script(root: &Path, target: Option<&Path>, what: &str, start: &[String]) -> String {
    let start: Vec<String> = start.iter().map(|word| cmd_quote(word)).collect();
    // `set "NAME=value"` keeps the value as it is, quotes and all.
    let target = target.map(|dir| {
        format!(
            "set \"CARGO_TARGET_DIR={}\"",
            dir.display().to_string().replace('%', "%%")
        )
    });
    let mut lines = vec![
        "@echo off".to_string(),
        // Read the rest of this file as UTF-8, for folder names outside ASCII.
        "chcp 65001 >nul".to_string(),
        format!("rem The Eucalyptus studio wrote this to start {what}. It is safe to delete."),
        format!("title Eucalyptus: {what}"),
        format!("cd /d {}", cmd_quote(&root.display().to_string())),
        "echo Getting the engine's tools ready. The first time takes a few minutes.".to_string(),
        format!("cargo {} && call {}", BUILD_ARGS.join(" "), start.join(" ")),
        // Show the prompt again for the shell that stays open.
        "@echo on".to_string(),
    ];
    if let Some(target) = target {
        lines.insert(5, target);
    }
    lines.join("\r\n") + "\r\n"
}

fn sh_quote(word: &str) -> String {
    if is_plain(word, b"-_./:") {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Windows names cannot hold `"`. `%` is doubled so it stays a percent sign.
fn cmd_quote(word: &str) -> String {
    let word = word.replace('"', "'").replace('%', "%%");
    if is_plain(&word, b"-_./:\\") {
        word
    } else {
        format!("\"{word}\"")
    }
}

fn is_plain(word: &str, also: &[u8]) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || also.contains(&byte))
}

/// Drops the `\\?\` prefix Windows gives canonical paths, because `cmd` cannot start in one.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn harness(id: &str) -> &'static Harness {
        Harness::find(id).unwrap()
    }

    /// The script path as the terminal gets it. Paths compare by component, so these tests pass on
    /// Windows too.
    fn shown(path: &Path) -> String {
        path.display().to_string()
    }

    const BUILD: &str =
        "cargo build --manifest-path engine/Cargo.toml -p euc_engine_mcp --bin eucalyptus-mcp";

    #[test]
    fn linux_runs_the_script_in_the_first_terminal_on_path() {
        let root = Path::new("/home/ollie/my game");
        let found = |program: &str| program == "konsole" || program == "xterm";
        let plan = LaunchPlan::new(
            Os::Linux,
            root,
            harness("claude-code"),
            Some(3),
            None,
            found,
        )
        .unwrap();
        let script = "/home/ollie/my game/.eucalyptus/launch/claude-code-task-3.sh";
        assert_eq!(plan.script, Path::new(script));
        assert_eq!(plan.terminal, ["konsole", "-e", &shown(&plan.script)]);
        assert_eq!(plan.dir, root);
        assert!(plan.text.starts_with("#!/bin/sh\n"));
        assert!(plan.text.contains("\ncd '/home/ollie/my game' || exit 1\n"));
        assert!(plan.text.contains(&format!(
            "\n{BUILD} && claude 'Work on Eucalyptus task 3.'\n"
        )));
        assert!(plan.text.ends_with("\nexec \"${SHELL:-/bin/sh}\"\n"));
    }

    #[test]
    fn the_terminal_variable_wins_when_its_program_exists() {
        let root = Path::new("/game");
        let codex = harness("codex");
        let plan =
            LaunchPlan::new(Os::Linux, root, codex, None, Some("foot --hold"), |_| true).unwrap();
        assert_eq!(plan.script, Path::new("/game/.eucalyptus/launch/codex.sh"));
        assert_eq!(
            plan.terminal,
            ["foot", "--hold", "-e", &shown(&plan.script)]
        );
        assert!(plan.text.contains(&format!("\n{BUILD} && codex\n")));
        let found = |program: &str| program == "gnome-terminal";
        let plan = LaunchPlan::new(Os::Linux, root, codex, None, Some("missing"), found).unwrap();
        assert_eq!(plan.terminal[..2], ["gnome-terminal", "--"]);
        assert!(LaunchPlan::new(Os::Linux, root, codex, None, None, |_| false).is_err());
    }

    #[test]
    fn macos_opens_the_script_in_terminal() {
        let root = Path::new("/Users/ollie/game");
        let plan = LaunchPlan::new(Os::MacOs, root, harness("gemini"), Some(12), None, |_| {
            false
        })
        .unwrap();
        let script = "/Users/ollie/game/.eucalyptus/launch/gemini-task-12.command";
        assert_eq!(plan.script, Path::new(script));
        assert_eq!(
            plan.terminal,
            ["open", "-a", "Terminal", &shown(&plan.script)]
        );
        assert!(plan.text.contains(&format!(
            "\n{BUILD} && gemini -i 'Work on Eucalyptus task 12.'\n"
        )));
    }

    #[test]
    fn windows_starts_a_console_on_the_script_by_name() {
        let root = Path::new(r"\\?\C:\Users\Ollie Chapman\R&D 100%");
        let plan = LaunchPlan::new(
            Os::Windows,
            root,
            harness("claude-code"),
            Some(7),
            None,
            |_| false,
        )
        .unwrap();
        let plain = Path::new(r"C:\Users\Ollie Chapman\R&D 100%");
        assert_eq!(plan.dir, plain.join(".eucalyptus").join("launch"));
        assert_eq!(plan.script, plan.dir.join("claude-code-task-7.cmd"));
        assert_eq!(
            plan.terminal,
            ["cmd", "/c", "start", "cmd", "/k", "claude-code-task-7.cmd"]
        );
        let lines: Vec<&str> = plan.text.split("\r\n").collect();
        assert_eq!(lines[0], "@echo off");
        assert!(lines.contains(&r#"cd /d "C:\Users\Ollie Chapman\R&D 100%%""#));
        assert!(lines
            .contains(&format!("{BUILD} && call claude \"Work on Eucalyptus task 7.\"").as_str()));
        assert_eq!(lines[lines.len() - 2..], ["@echo on", ""]);
    }

    #[test]
    fn a_task_workspace_runs_the_harness_in_its_worktree() {
        let repo = Path::new("/home/ollie/game");
        let workspace = Workspace {
            task: "5".into(),
            path: repo.join(".eucalyptus/worktrees/5"),
            branch: "agents/5".into(),
            repo: repo.to_path_buf(),
            base_commit: "abc".into(),
        };
        let claude = harness("claude-code");
        let plan =
            LaunchPlan::in_workspace(Os::Linux, repo, &workspace, claude, Some(5), None, |_| true)
                .unwrap();
        assert_eq!(
            plan.script,
            Path::new("/home/ollie/game/.eucalyptus/launch/claude-code-task-5.sh")
        );
        assert_eq!(plan.dir, workspace.path);
        assert!(plan.text.contains(
            "\ncd /home/ollie/game/.eucalyptus/worktrees/5 || exit 1\n\
             export CARGO_TARGET_DIR=/home/ollie/game/engine/target\n"
        ));
        let plan =
            LaunchPlan::in_workspace(Os::Windows, repo, &workspace, claude, Some(5), None, |_| {
                true
            })
            .unwrap();
        let lines: Vec<&str> = plan.text.split("\r\n").collect();
        let at = lines.iter().position(|l| l.starts_with("cd /d")).unwrap();
        assert!(lines[at + 1].starts_with("set \"CARGO_TARGET_DIR="));
        // Without a workspace, nothing sets the build folder.
        let plan = LaunchPlan::new(Os::Linux, repo, claude, None, None, |_| true).unwrap();
        assert!(!plan.text.contains("CARGO_TARGET_DIR"));
    }

    #[test]
    fn harnesses_without_a_command_line_cannot_launch() {
        let error = LaunchPlan::new(
            Os::Linux,
            Path::new("/g"),
            harness("cursor"),
            None,
            None,
            |_| true,
        );
        assert!(error.unwrap_err().starts_with("Cursor has no command line"));
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("eucalyptus-mcp"), "eucalyptus-mcp");
        assert_eq!(cmd_quote(r"C:\game"), r"C:\game");
        assert_eq!(cmd_quote("a \"b\" 5%"), "\"a 'b' 5%%\"");
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\server\share")),
            Path::new(r"\\server\share")
        );
    }
}
