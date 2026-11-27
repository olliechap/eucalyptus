//! `xtask web` (BUILD-30): a game crate built into a folder a browser plays. The game is built for
//! `wasm32-unknown-unknown` in release, bound by `wasm-bindgen --target web` at the version the
//! game's `Cargo.lock` pins, and written beside an `index.html` holding the page's canvas. The
//! folder works on any static host; `--serve` serves it on loopback for a person to open in
//! Chrome. The plan is `docs/game-engine/web-play.md`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub const USAGE: &str = "cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <dir> [--bin <name>] [--content <content.mpak>] [--serve [port]]";

/// The port `--serve` listens on when none is given.
pub const DEFAULT_PORT: u16 = 8000;

/// The browser target every web build uses.
const TARGET: &str = "wasm32-unknown-unknown";

/// What `xtask web` was asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub manifest_path: PathBuf,
    pub out: PathBuf,
    pub bin: Option<String>,
    pub content: Option<PathBuf>,
    /// The loopback port to serve the folder on once it is built.
    pub serve: Option<u16>,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Args::default();
        let mut manifest = None;
        let mut dir = None;
        let mut args = args.into_iter().peekable();
        let value = |args: &mut std::iter::Peekable<std::vec::IntoIter<String>>, flag: &str| {
            args.next()
                .ok_or_else(|| format!("{flag} needs a value; usage: {USAGE}"))
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--manifest-path" => manifest = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--out" => dir = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--bin" => out.bin = Some(value(&mut args, &arg)?),
                "--content" => out.content = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--serve" => {
                    let port = match args.peek() {
                        Some(next) if !next.starts_with('-') => {
                            let next = args.next().unwrap_or_default();
                            next.parse()
                                .map_err(|_| format!("--serve takes a port, not {next}"))?
                        }
                        _ => DEFAULT_PORT,
                    };
                    out.serve = Some(port);
                }
                other => return Err(format!("unknown argument {other}; usage: {USAGE}")),
            }
        }
        out.manifest_path =
            manifest.ok_or_else(|| format!("name the game's manifest; usage: {USAGE}"))?;
        out.out = dir.ok_or_else(|| format!("name the output folder; usage: {USAGE}"))?;
        Ok(out)
    }
}

/// What a build wrote, with each file's size in bytes.
#[derive(Debug)]
pub struct Built {
    pub dir: PathBuf,
    pub files: Vec<(String, u64)>,
}

/// Builds the game the arguments name into their folder. `engine` is the engine workspace (the
/// folder holding its `Cargo.toml`), whose lock is read when the game's names no wasm-bindgen.
pub fn run(engine: &Path, args: &Args) -> Result<Built, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let game = Game::read(&cargo, &args.manifest_path, args.bin.as_deref())?;
    let version = [game.workspace.join("Cargo.lock"), engine.join("Cargo.lock")]
        .iter()
        .find_map(|lock| fs::read_to_string(lock).ok().and_then(|t| wasm_bindgen_version(&t)))
        .ok_or("neither the game's Cargo.lock nor the engine's pins wasm-bindgen: does the game depend on euc_client?")?;
    let installed = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    check_wasm_bindgen(&version, installed.as_deref())?;

    println!(
        "== web: {} ({}) for {TARGET} in release",
        game.name, game.bin
    );
    let status = Command::new(&cargo)
        .args(["build", "--release", "--target", TARGET, "--bin", &game.bin])
        .arg("--manifest-path")
        .arg(&args.manifest_path)
        .stdin(Stdio::null())
        .status()
        .map_err(|err| format!("could not start cargo: {err}"))?;
    if !status.success() {
        return Err(format!(
            "web: cargo build for {TARGET} failed (libzstd is compiled for {TARGET} by clang, which must be on PATH: see CONTRIBUTING.md)"
        ));
    }
    let wasm = game
        .target_dir
        .join(TARGET)
        .join("release")
        .join(format!("{}.wasm", game.bin));

    fs::create_dir_all(&args.out).map_err(|err| format!("{}: {err}", args.out.display()))?;
    println!("== web: wasm-bindgen {version} --target web");
    let status = Command::new("wasm-bindgen")
        .args([
            "--target",
            "web",
            "--no-typescript",
            "--out-name",
            "game",
            "--out-dir",
        ])
        .arg(&args.out)
        .arg(&wasm)
        .stdin(Stdio::null())
        .status()
        .map_err(|err| format!("could not start wasm-bindgen: {err}"))?;
    if !status.success() {
        return Err(format!("web: wasm-bindgen failed on {}", wasm.display()));
    }
    let index = args.out.join("index.html");
    fs::write(&index, page(&game.name)).map_err(|err| format!("{}: {err}", index.display()))?;
    let mut names = vec!["index.html", "game.js", "game_bg.wasm"];
    if let Some(content) = &args.content {
        let to = args.out.join("content.mpak");
        fs::copy(content, &to).map_err(|err| format!("{}: {err}", content.display()))?;
        names.push("content.mpak");
    }
    let files = names
        .into_iter()
        .map(|name| {
            let len = fs::metadata(args.out.join(name)).map_or(0, |m| m.len());
            (name.to_string(), len)
        })
        .collect();
    Ok(Built {
        dir: args.out.clone(),
        files,
    })
}

/// The game crate's name, the binary to build and where Cargo puts it, from `cargo metadata`.
struct Game {
    name: String,
    bin: String,
    workspace: PathBuf,
    target_dir: PathBuf,
}

impl Game {
    fn read(cargo: &str, manifest: &Path, bin: Option<&str>) -> Result<Self, String> {
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(manifest)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| format!("could not start cargo metadata: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "cargo metadata on {} failed: {}",
                manifest.display(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let meta: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|err| format!("cargo metadata gave no JSON: {err}"))?;
        let manifest =
            fs::canonicalize(manifest).map_err(|err| format!("{}: {err}", manifest.display()))?;
        let package = meta["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| {
                p["manifest_path"]
                    .as_str()
                    .and_then(|path| fs::canonicalize(path).ok())
                    .is_some_and(|path| path == manifest)
            })
            .ok_or_else(|| format!("{} is not a package manifest", manifest.display()))?;
        let name = package["name"].as_str().unwrap_or_default().to_string();
        let bins: Vec<&str> = package["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                t["kind"]
                    .as_array()
                    .is_some_and(|k| k.iter().any(|k| k == "bin"))
            })
            .filter_map(|t| t["name"].as_str())
            .collect();
        let bin = pick_bin(&name, &bins, bin)?;
        let path = |key: &str| PathBuf::from(meta[key].as_str().unwrap_or_default());
        Ok(Self {
            name,
            bin,
            workspace: path("workspace_root"),
            target_dir: path("target_directory"),
        })
    }
}

/// The binary to build: the one asked for, else the only one, else the one named like the
/// package.
fn pick_bin(package: &str, bins: &[&str], asked: Option<&str>) -> Result<String, String> {
    match (asked, bins) {
        (Some(asked), _) if bins.contains(&asked) => Ok(asked.to_string()),
        (Some(asked), _) => Err(format!(
            "{package} has no binary {asked}; it has: {}",
            bins.join(", ")
        )),
        (None, [only]) => Ok((*only).to_string()),
        (None, _) if bins.contains(&package) => Ok(package.to_string()),
        (None, []) => Err(format!("{package} has no binary to build for the browser")),
        (None, _) => Err(format!(
            "{package} has several binaries; pick one with --bin ({})",
            bins.join(", ")
        )),
    }
}

/// The `wasm-bindgen` version a `Cargo.lock` pins.
pub fn wasm_bindgen_version(lock: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "name = \"wasm-bindgen\"" {
            let version = lines.next()?.trim();
            return version
                .strip_prefix("version = \"")
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_string);
        }
    }
    None
}

/// Checks the installed `wasm-bindgen --version` output against the pinned version: the
/// command line and the crate must match exactly, or the bound module fails to load. xtask never
/// installs it; the error says how.
pub fn check_wasm_bindgen(pinned: &str, installed: Option<&str>) -> Result<(), String> {
    let install = format!("cargo install wasm-bindgen-cli --version {pinned} --locked");
    let found = installed.and_then(|out| out.split_whitespace().nth(1));
    match found {
        Some(found) if found == pinned => Ok(()),
        Some(found) => Err(format!(
            "wasm-bindgen {found} is installed but the game pins {pinned}; they must match. Run:\n  {install}"
        )),
        None => Err(format!(
            "wasm-bindgen is not installed (the game pins {pinned}). Run:\n  {install}"
        )),
    }
}

/// The page that plays the game: a full-page canvas the client takes (`euc-canvas`), a loading
/// line, and the bound module. Nothing outside the folder.
pub fn page(title: &str) -> String {
    PAGE.replace("{title}", &escape(title))
}

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
html, body { margin: 0; height: 100%; overflow: hidden; background: #000; }
#euc-canvas { display: block; width: 100%; height: 100%; outline: none; }
#euc-status { position: fixed; left: 1em; bottom: 1em; color: #ccc; font: 14px system-ui, sans-serif; }
</style>
</head>
<body>
<canvas id="euc-canvas" tabindex="0"></canvas>
<p id="euc-status">Loading {title}...</p>
<script type="module">
import init from "./game.js";
const status = document.getElementById("euc-status");
document.getElementById("euc-canvas").focus();
init().then(() => status.remove(), (err) => {
  status.textContent = "The game could not start: " + err;
  console.error(err);
});
</script>
</body>
</html>
"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Serves `dir` on `127.0.0.1:port` until the process stops. It never binds a public address.
pub fn serve(dir: &Path, port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
        .map_err(|err| format!("could not listen on 127.0.0.1:{port}: {err}"))?;
    println!(
        "web: serving {} on http://127.0.0.1:{port}/ (Ctrl+C stops)",
        dir.display()
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(err) = answer(stream, dir) {
                    eprintln!("web: {err}");
                }
            }
            Err(err) => eprintln!("web: {err}"),
        }
    }
    Ok(())
}

/// Answers one request on `stream` with the file it names under `dir`.
fn answer(mut stream: TcpStream, dir: &Path) -> Result<(), String> {
    let mut reader = BufReader::new(&stream);
    let mut request = String::new();
    reader
        .read_line(&mut request)
        .map_err(|err| err.to_string())?;
    // Read the headers to the blank line, so the client sees its request taken.
    let mut header = String::new();
    while reader
        .read_line(&mut header)
        .map_err(|err| err.to_string())?
        > 2
    {
        header.clear();
    }
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (status, kind, body) = match (method, file_for(dir, target)) {
        ("GET" | "HEAD", Some(path)) => match fs::read(&path) {
            Ok(body) => ("200 OK", mime(&path), body),
            Err(_) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
        },
        ("GET" | "HEAD", None) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
        _ => (
            "405 Method Not Allowed",
            "text/plain",
            b"GET only\n".to_vec(),
        ),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|err| err.to_string())?;
    if method != "HEAD" {
        stream.write_all(&body).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// The file a request target names under `dir`, or `None` when it would leave the folder.
fn file_for(dir: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next()?.trim_start_matches('/');
    let path = if path.is_empty() || path.ends_with('/') {
        format!("{path}index.html")
    } else {
        path.to_string()
    };
    let relative = Path::new(&path);
    relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| dir.join(relative))
}

/// The `Content-Type` for a file the folder holds. A browser compiles a module streamed from
/// `fetch` only when it is served as `application/wasm`.
fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn the_page_holds_the_canvas_and_imports_the_module() {
        let page = page("Walker <2D>");
        assert!(page.contains(r#"<canvas id="euc-canvas""#), "{page}");
        assert!(page.contains(r#"import init from "./game.js";"#), "{page}");
        assert!(page.contains("<title>Walker &lt;2D&gt;</title>"), "{page}");
        assert!(page.contains("Loading Walker &lt;2D&gt;..."), "{page}");
        // Nothing from outside the folder.
        assert!(!page.contains("http"), "{page}");
        assert!(!page.contains("src="), "{page}");
    }

    #[test]
    fn a_wasm_bindgen_version_mismatch_names_the_install_line() {
        let line = "cargo install wasm-bindgen-cli --version 0.2.130 --locked";
        let err = check_wasm_bindgen("0.2.130", Some("wasm-bindgen 0.2.99\n")).unwrap_err();
        assert!(err.contains("0.2.99") && err.contains(line), "{err}");
        let err = check_wasm_bindgen("0.2.130", None).unwrap_err();
        assert!(err.contains("not installed") && err.contains(line), "{err}");
        assert!(check_wasm_bindgen("0.2.130", Some("wasm-bindgen 0.2.130\n")).is_ok());
    }

    #[test]
    fn the_lock_names_the_wasm_bindgen_version() {
        let lock = "[[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"0.2.1\"\n\n\
                    [[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n";
        assert_eq!(wasm_bindgen_version(lock).as_deref(), Some("0.2.130"));
        assert_eq!(
            wasm_bindgen_version("[[package]]\nname = \"serde\"\n"),
            None
        );
        let engine =
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.lock"))
                .unwrap();
        assert!(
            wasm_bindgen_version(&engine).is_some(),
            "the engine's lock pins wasm-bindgen"
        );
    }

    #[test]
    fn the_arguments_parse() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let parsed = args("--manifest-path g/Cargo.toml --out web --serve").unwrap();
        assert_eq!(parsed.manifest_path, PathBuf::from("g/Cargo.toml"));
        assert_eq!(parsed.out, PathBuf::from("web"));
        assert_eq!(parsed.serve, Some(DEFAULT_PORT));
        let parsed =
            args("--manifest-path g/Cargo.toml --out web --serve 9000 --bin walk").unwrap();
        assert_eq!(parsed.serve, Some(9000));
        assert_eq!(parsed.bin.as_deref(), Some("walk"));
        assert!(args("--out web").is_err());
        assert!(args("--manifest-path g/Cargo.toml --out web --serve nine").is_err());
        assert!(args("--manifest-path g/Cargo.toml --out web --upload").is_err());
    }

    #[test]
    fn the_binary_is_picked_by_name_or_alone() {
        assert_eq!(
            pick_bin("walker", &["walker", "tool"], None).unwrap(),
            "walker"
        );
        assert_eq!(pick_bin("walker", &["game"], None).unwrap(), "game");
        assert_eq!(pick_bin("walker", &["a", "b"], Some("b")).unwrap(), "b");
        assert!(pick_bin("walker", &["a", "b"], None)
            .unwrap_err()
            .contains("--bin"));
        assert!(pick_bin("walker", &[], None).is_err());
        assert!(pick_bin("walker", &["a"], Some("c")).is_err());
    }

    #[test]
    fn requests_stay_inside_the_folder() {
        let dir = Path::new("site");
        assert_eq!(file_for(dir, "/"), Some(dir.join("index.html")));
        assert_eq!(file_for(dir, "/game.js?v=1"), Some(dir.join("game.js")));
        assert_eq!(file_for(dir, "/../secret"), None);
        assert_eq!(file_for(dir, "/a/../../b"), None);
    }

    fn get(port: u16, path: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        String::from_utf8_lossy(&reply).into_owned()
    }

    #[test]
    fn the_server_sends_wasm_as_application_wasm() {
        let dir = std::env::temp_dir().join(format!("euc-xtask-web-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("game_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
        fs::write(dir.join("index.html"), page("Test")).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(listener.local_addr().unwrap().ip().is_loopback());
        let port = listener.local_addr().unwrap().port();
        let root = dir.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (stream, _) = listener.accept().unwrap();
                answer(stream, &root).unwrap();
            }
        });
        let wasm = get(port, "/game_bg.wasm");
        assert!(wasm.starts_with("HTTP/1.1 200 OK"), "{wasm}");
        assert!(
            wasm.contains("Content-Type: application/wasm\r\n"),
            "{wasm}"
        );
        assert!(wasm.contains("Content-Length: 8\r\n"), "{wasm}");
        let index = get(port, "/");
        assert!(index.contains("Content-Type: text/html"), "{index}");
        assert!(index.contains("euc-canvas"), "{index}");
        assert!(get(port, "/../Cargo.toml").starts_with("HTTP/1.1 404"));
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
