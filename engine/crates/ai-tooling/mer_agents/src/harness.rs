//! Agent harnesses that can drive the engine, and how to connect each one.
//!
//! The engine never runs a model. A harness (Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code,
//! or any other MCP client) runs the model and reaches the engine through `eucalyptus-mcp`,
//! the MCP server in `mer_engine_mcp`. This list only holds the setup text for common harnesses;
//! a harness that is not listed connects with the same command.

use std::path::{Path, PathBuf};

use serde_json::json;

/// The server's name in every harness config. Claude Code shows its tools as `mcp__eucalyptus__*`.
pub const SERVER_NAME: &str = "eucalyptus";

/// The program that starts the server. Run it from the project root.
pub const SERVER_PROGRAM: &str = "cargo";

/// Its arguments. `cargo run` rebuilds the server when the engine changes.
pub const SERVER_ARGS: [&str; 12] = [
    "run",
    "--quiet",
    "--manifest-path",
    "engine/Cargo.toml",
    "-p",
    "mer_engine_mcp",
    "--bin",
    "eucalyptus-mcp",
    "--",
    "serve",
    "--root",
    ".",
];

/// The `cargo` arguments that build that server without starting it. Building first lets a
/// harness start the server at once: harnesses wait only seconds, and the first build takes
/// minutes.
pub const BUILD_ARGS: [&str; 7] = [
    "build",
    "--manifest-path",
    "engine/Cargo.toml",
    "-p",
    "mer_engine_mcp",
    "--bin",
    "eucalyptus-mcp",
];

/// How a harness stores its MCP servers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormat {
    /// `{"mcpServers": {...}}`: Claude Code, Cursor and Gemini CLI.
    McpServersJson,
    /// `{"servers": {...}}` with `"type": "stdio"`: VS Code.
    ServersJson,
    /// `[mcp_servers.<name>]` in TOML: Codex CLI.
    CodexToml,
}

/// One harness and how to point it at the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Harness {
    pub id: &'static str,
    pub name: &'static str,
    /// The executable to look for on `PATH`, if the harness has a command line.
    pub program: Option<&'static str>,
    /// Where the server goes. Relative paths are from the project root.
    pub config_file: &'static str,
    /// True when this repository already ships that file, so there is nothing to set up.
    pub ships_config: bool,
    pub format: ConfigFormat,
    /// What goes between the program and a prompt to start it working on that prompt.
    pub prompt_args: &'static [&'static str],
}

/// The harnesses the studio and the docs know how to set up. Claude Code comes first because
/// this repository ships its config.
pub const HARNESSES: [Harness; 5] = [
    Harness {
        id: "claude-code",
        name: "Claude Code",
        program: Some("claude"),
        config_file: ".mcp.json",
        ships_config: true,
        format: ConfigFormat::McpServersJson,
        prompt_args: &[],
    },
    Harness {
        id: "codex",
        name: "Codex CLI",
        program: Some("codex"),
        config_file: "~/.codex/config.toml",
        ships_config: false,
        format: ConfigFormat::CodexToml,
        prompt_args: &[],
    },
    Harness {
        id: "gemini",
        name: "Gemini CLI",
        program: Some("gemini"),
        config_file: ".gemini/settings.json",
        ships_config: false,
        format: ConfigFormat::McpServersJson,
        prompt_args: &["-i"],
    },
    Harness {
        id: "cursor",
        name: "Cursor",
        program: None,
        config_file: ".cursor/mcp.json",
        ships_config: false,
        format: ConfigFormat::McpServersJson,
        prompt_args: &[],
    },
    Harness {
        id: "vscode",
        name: "VS Code",
        program: None,
        config_file: ".vscode/mcp.json",
        ships_config: false,
        format: ConfigFormat::ServersJson,
        prompt_args: &[],
    },
];

impl Harness {
    pub fn find(id: &str) -> Option<&'static Harness> {
        HARNESSES.iter().find(|harness| harness.id == id)
    }

    /// The config text that connects this harness to the engine in the project at `root`.
    /// Only the Codex snippet uses `root`, because Codex keeps one config for every project.
    pub fn config_snippet(&self, root: &Path) -> String {
        match self.format {
            ConfigFormat::McpServersJson => pretty(json!({
                "mcpServers": { SERVER_NAME: { "command": SERVER_PROGRAM, "args": SERVER_ARGS } }
            })),
            ConfigFormat::ServersJson => pretty(json!({
                "servers": {
                    SERVER_NAME: { "type": "stdio", "command": SERVER_PROGRAM, "args": SERVER_ARGS }
                }
            })),
            ConfigFormat::CodexToml => {
                let args: Vec<String> = SERVER_ARGS.iter().map(|arg| format!("{arg:?}")).collect();
                format!(
                    "[mcp_servers.{SERVER_NAME}]\ncommand = {SERVER_PROGRAM:?}\nargs = [{}]\ncwd = {:?}\nstartup_timeout_sec = 120\n",
                    args.join(", "),
                    root.display().to_string(),
                )
            }
        }
    }

    /// The program and arguments that start this harness, working on `prompt` when there is
    /// one. `None` when the harness has no command line.
    pub fn start_args(&self, prompt: Option<&str>) -> Option<Vec<String>> {
        let mut args = vec![self.program?.to_string()];
        if let Some(prompt) = prompt {
            args.extend(self.prompt_args.iter().map(|arg| arg.to_string()));
            args.push(prompt.to_string());
        }
        Some(args)
    }

    /// The command a person types to start this harness on `prompt`, if it has a command line.
    pub fn start_command(&self, prompt: &str) -> Option<String> {
        let mut words = self.start_args(Some(prompt))?;
        if let Some(prompt) = words.last_mut() {
            *prompt = format!("\"{}\"", prompt.replace('"', "'"));
        }
        Some(words.join(" "))
    }

    /// Where the harness's program is installed, if it is on `PATH`.
    pub fn installed(&self) -> Option<PathBuf> {
        find_program(self.program?)
    }
}

/// What to ask any harness so it picks up a task from the board.
pub fn task_prompt(id: u64) -> String {
    format!("Work on Eucalyptus task {id}.")
}

/// Looks for `program` in the folders on `PATH`. On Windows it also tries `PATHEXT` endings.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let endings: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).find_map(|dir| {
        endings
            .iter()
            .map(|ending| dir.join(format!("{program}{ending}")))
            .find(|candidate| candidate.is_file())
    })
}

fn pretty(value: serde_json::Value) -> String {
    serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_claude_code_config_matches_the_catalogue() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let shipped = std::fs::read_to_string(root.join(".mcp.json")).unwrap();
        let claude = Harness::find("claude-code").unwrap();
        assert!(claude.ships_config);
        let shipped: serde_json::Value = serde_json::from_str(&shipped).unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(&claude.config_snippet(&root)).unwrap();
        assert_eq!(shipped, expected, "update .mcp.json or HARNESSES together");
    }

    #[test]
    fn snippets_and_start_commands() {
        let codex = Harness::find("codex").unwrap();
        let toml = codex.config_snippet(Path::new("/work/game"));
        assert!(toml.starts_with("[mcp_servers.eucalyptus]\ncommand = \"cargo\"\n"));
        assert!(toml.contains("cwd = \"/work/game\""));
        let vscode = Harness::find("vscode")
            .unwrap()
            .config_snippet(Path::new("."));
        assert!(vscode.contains("\"type\": \"stdio\""));
        assert_eq!(
            Harness::find("claude-code")
                .unwrap()
                .start_command(&task_prompt(3)),
            Some("claude \"Work on Eucalyptus task 3.\"".into())
        );
        assert_eq!(Harness::find("cursor").unwrap().start_command("x"), None);
        let gemini = Harness::find("gemini").unwrap();
        assert_eq!(
            gemini.start_command("Say \"hi\""),
            Some("gemini -i \"Say 'hi'\"".into())
        );
        assert_eq!(gemini.start_args(None), Some(vec!["gemini".to_string()]));
        assert!(find_program("definitely-not-a-real-program-name").is_none());
    }

    #[test]
    fn the_server_command_gets_the_pinned_toolchain() {
        // Harnesses run the server command from the project root, and rustup reads
        // `rust-toolchain.toml` from the folder Cargo starts in.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        assert_eq!(
            read("rust-toolchain.toml"),
            read("engine/rust-toolchain.toml"),
            "keep both toolchain files the same"
        );
    }

    #[test]
    fn building_first_builds_what_the_server_command_runs() {
        assert_eq!(SERVER_ARGS[0], "run");
        assert_eq!(BUILD_ARGS[0], "build");
        assert_eq!(SERVER_ARGS[2..8], BUILD_ARGS[1..]);
    }
}
