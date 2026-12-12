//! A headless Chromium driven over the DevTools protocol, for `xtask web --smoke` (VER-31), with
//! std alone: no Node, no WebSocket crate. Chromium listens on a loopback port it picks
//! (`--remote-debugging-port=0`) and says which on stderr; a pipe (`--remote-debugging-pipe`)
//! would need file descriptors 3 and 4 in the child, which std cannot set without `unsafe`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

/// How long one protocol call or the browser's start may take before the smoke fails.
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

/// Where desktop Google Chrome installs itself on Windows and macOS. A person's smoke run on real
/// hardware (VER-40) wants this Chrome, not Playwright's bundled Chromium, which may give no WebGPU
/// adapter there.
fn installed_chrome() -> Vec<PathBuf> {
    let mut found = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(var) {
                found.push(Path::new(&root).join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        let app = "Google Chrome.app/Contents/MacOS/Google Chrome";
        found.push(Path::new("/Applications").join(app));
        if let Some(home) = std::env::var_os("HOME") {
            found.push(Path::new(&home).join("Applications").join(app));
        }
    }
    found
}

/// The Chromium to drive: `CHROME`, then a Chromium or Chrome on `PATH`, then desktop Chrome in
/// its usual install folders, then Playwright's browsers (`/opt/pw-browsers`,
/// `~/.cache/ms-playwright`, `%LOCALAPPDATA%\ms-playwright`). Nothing is downloaded.
pub fn find_chromium() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CHROME").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let names: &[&str] = if cfg!(windows) {
        &["chrome.exe", "chromium.exe"]
    } else {
        &[
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "chrome",
        ]
    };
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    for dir in &on_path {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(chrome) = installed_chrome().into_iter().find(|p| p.is_file()) {
        return Some(chrome);
    }
    let mut roots = vec![PathBuf::from("/opt/pw-browsers")];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(Path::new(&home).join(".cache/ms-playwright"));
        roots.push(Path::new(&home).join("Library/Caches/ms-playwright"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(Path::new(&local).join("ms-playwright"));
    }
    let inner = [
        "chrome-linux/chrome",
        "chrome-linux64/chrome",
        "chrome-win/chrome.exe",
        "chrome-win64/chrome.exe",
        "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
    ];
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("chromium-"))
            })
            .collect();
        // The newest Playwright build first.
        dirs.sort();
        for dir in dirs.iter().rev() {
            for inner in inner {
                let candidate = dir.join(inner);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// How [`Browser::launch_with`] starts Chromium. The default is the smokes': headless, on
/// SwiftShader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// A window a person can watch, rather than headless.
    pub headed: bool,
    /// Chrome's own adapter choice: no SwiftShader switches.
    pub real_gpu: bool,
}

/// A headless Chromium with its own throwaway profile. Dropping it ends the process and removes
/// the profile.
pub struct Browser {
    child: Child,
    profile: PathBuf,
    port: u16,
    /// The arguments this launch gave Chrome, for a report to show which flags a run had.
    args: Vec<String>,
}

impl Browser {
    /// The browser process's id: its renderers are among its descendants.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The arguments the launch gave Chrome.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Starts `exe` headless with SwiftShader for WebGL, so it needs no GPU, with a window of
    /// `size` CSS pixels and the `extra` switches (the ones that turn WebGPU on or off, and may
    /// pick another ANGLE backend with `--use-angle=`).
    pub fn launch(exe: &Path, size: (u32, u32), extra: &[&str]) -> Result<Self, String> {
        Self::launch_with(exe, size, extra, Launch::default())
    }

    /// [`Self::launch`] with a choice of window and adapter: a person's run on real hardware
    /// (VER-33's `web-budget`) opens a window and leaves the GPU to Chrome.
    pub fn launch_with(
        exe: &Path,
        size: (u32, u32),
        extra: &[&str],
        launch: Launch,
    ) -> Result<Self, String> {
        let profile =
            std::env::temp_dir().join(format!("euc-smoke-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
        let mut command = Command::new(exe);
        // Chromium refuses to run as root with its sandbox on, as it is in a cloud container.
        if running_as_root() {
            command.arg("--no-sandbox");
        }
        if !launch.headed {
            command.arg("--headless=new");
        }
        let software = !launch.real_gpu;
        command
            .arg("--remote-debugging-port=0")
            .arg("--remote-debugging-address=127.0.0.1")
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--window-size={},{}", size.0, size.1))
            .args(extra)
            // SwiftShader's GL unless `extra` picks another ANGLE backend (the WebGPU run's).
            .args(
                (software && !extra.iter().any(|s| s.starts_with("--use-angle=")))
                    .then_some("--use-angle=swiftshader"),
            )
            .args(software.then_some("--enable-unsafe-swiftshader"))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "--mute-audio",
                "about:blank",
            ]);
        let args = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", exe.display()))?;
        let stderr = child.stderr.take().ok_or("Chromium gave no stderr")?;
        let (found, port) = mpsc::channel();
        // Keep reading stderr for the browser's life, so it never blocks on a full pipe. Until
        // the DevTools line, the lines are kept to say why a browser that exits did.
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stderr).lines().map_while(Result::ok);
            let mut said = Vec::new();
            for line in lines.by_ref() {
                if let Some(port) = devtools_port(&line) {
                    let _ = found.send(Ok(port));
                    // Drain the rest for the browser's life.
                    lines.for_each(drop);
                    return;
                }
                if said.len() < 20 {
                    said.push(line);
                }
            }
            // Chromium exited without the line: end the wait at once, with what it said.
            let _ = found.send(Err(said));
        });
        let mut browser = Self {
            child,
            profile,
            port: 0,
            args,
        };
        browser.port = match port.recv_timeout(CALL_TIMEOUT) {
            Ok(Ok(port)) => port,
            Ok(Err(said)) => {
                return Err(format!(
                    "Chromium exited before its DevTools listened:\n  {}",
                    said.join("\n  ")
                ));
            }
            Err(_) => return Err("Chromium did not say where its DevTools listen".into()),
        };
        Ok(browser)
    }

    /// The first page target (the `about:blank` the browser opened).
    pub fn page(&self) -> Result<Page, String> {
        let list = http_get(self.port, "/json/list")?;
        let targets: Value =
            serde_json::from_str(&list).map_err(|e| format!("DevTools /json/list: {e}"))?;
        let url = targets
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["type"] == "page")
            .and_then(|t| t["webSocketDebuggerUrl"].as_str())
            .ok_or("Chromium has no page target")?;
        let path = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
            .ok_or_else(|| format!("odd DevTools address {url}"))?;
        Ok(Page {
            socket: WebSocket::connect(self.port, path)?,
            next_id: 0,
            events: Vec::new(),
        })
    }

    /// The browser's own target, for the domains a page has not (`SystemInfo`, `Browser`).
    pub fn browser_target(&self) -> Result<Page, String> {
        let version = http_get(self.port, "/json/version")?;
        let version: Value =
            serde_json::from_str(&version).map_err(|e| format!("DevTools /json/version: {e}"))?;
        let url = version["webSocketDebuggerUrl"]
            .as_str()
            .ok_or("Chromium named no browser target")?;
        let path = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
            .ok_or_else(|| format!("odd DevTools address {url}"))?;
        Ok(Page {
            socket: WebSocket::connect(self.port, path)?,
            next_id: 0,
            events: Vec::new(),
        })
    }
}

/// Which browser [`find_chrome`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Desktop Google Chrome, from its install folder or `PATH`.
    Chrome,
    /// Whatever `CHROME` names (Chrome, or Edge, labelled as such by its version).
    Given,
    /// Playwright's or another Chromium, only when it was allowed.
    Chromium,
}

/// Desktop Google Chrome for a budget run (VER-52): `CHROME`, then Chrome's install folders,
/// then `google-chrome`, `google-chrome-stable` or `chrome` on `PATH`; any Chromium
/// ([`find_chromium`]) only when `allow_chromium`.
pub fn find_chrome(allow_chromium: bool) -> Option<(PathBuf, Found)> {
    if let Some(path) = std::env::var_os("CHROME").map(PathBuf::from) {
        return path.is_file().then_some((path, Found::Given));
    }
    if let Some(chrome) = installed_chrome().into_iter().find(|p| p.is_file()) {
        return Some((chrome, Found::Chrome));
    }
    let names: &[&str] = if cfg!(windows) {
        &["chrome.exe"]
    } else {
        &["google-chrome-stable", "google-chrome", "chrome"]
    };
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    for dir in &on_path {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some((candidate, Found::Chrome));
            }
        }
    }
    if allow_chromium {
        return find_chromium().map(|path| (path, Found::Chromium));
    }
    None
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

/// Whether this process runs as root on Linux, read from `/proc/self/status`.
fn running_as_root() -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_to_string("/proc/self/status").is_ok_and(|status| uid_is_root(&status))
}

/// Whether a `/proc/<pid>/status` text's real user id is 0.
fn uid_is_root(status: &str) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().next())
        == Some("0")
}

/// The port in Chromium's "DevTools listening on ws://127.0.0.1:PORT/..." line.
fn devtools_port(line: &str) -> Option<u16> {
    let rest = line.split("DevTools listening on ws://").nth(1)?;
    let host_port = rest.split('/').next()?;
    host_port.rsplit(':').next()?.parse().ok()
}

fn http_get(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(CALL_TIMEOUT))
        .map_err(|e| e.to_string())?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    // DevTools keeps the connection open whatever the request says, so read the headers, then
    // exactly the body they announce.
    let mut reader = BufReader::new(stream);
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length.ok_or_else(|| format!("DevTools gave no body length for {path}"))?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    String::from_utf8(body)
        .map_err(|_| format!("DevTools sent a body that is not UTF-8 for {path}"))
}

/// One page, driven by protocol calls. Events that arrive between replies are kept in order.
pub struct Page {
    socket: WebSocket,
    next_id: u64,
    pub events: Vec<Value>,
}

impl Page {
    /// Sends `method` with `params` and returns its result, or the protocol's error.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(&message.to_string())
            .map_err(|e| format!("{method}: {e}"))?;
        loop {
            let text = self
                .socket
                .receive()
                .map_err(|e| format!("{method}: {e}"))?;
            let reply: Value =
                serde_json::from_str(&text).map_err(|e| format!("DevTools sent bad JSON: {e}"))?;
            if reply["id"] == id {
                if let Some(error) = reply.get("error") {
                    return Err(format!("{method}: {error}"));
                }
                return Ok(reply["result"].clone());
            }
            if reply.get("method").is_some() {
                self.events.push(reply);
            }
        }
    }
}

/// A WebSocket client for one loopback connection: text frames out (masked, as a client must),
/// text frames in, pings answered.
struct WebSocket {
    reader: BufReader<TcpStream>,
    mask: u32,
}

impl WebSocket {
    fn connect(port: u16, path: &str) -> Result<Self, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(CALL_TIMEOUT))
            .map_err(|e| e.to_string())?;
        stream.set_nodelay(true).map_err(|e| e.to_string())?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: ZXVjYWx5cHR1cy1zbW9rZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        )
        .map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status).map_err(|e| e.to_string())?;
        if !status.contains(" 101 ") {
            return Err(format!("DevTools refused the WebSocket: {}", status.trim()));
        }
        let mut line = String::new();
        while reader.read_line(&mut line).map_err(|e| e.to_string())? > 2 {
            line.clear();
        }
        Ok(Self {
            reader,
            mask: std::process::id() | 1,
        })
    }

    fn send(&mut self, text: &str) -> Result<(), String> {
        self.frame(0x1, text.as_bytes())
    }

    fn frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = vec![0x80 | opcode];
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if let Ok(len) = u16::try_from(len) {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&len.to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        // A fresh mask per frame (xorshift); it only stops proxies caching, so any value works.
        self.mask ^= self.mask << 13;
        self.mask ^= self.mask >> 17;
        self.mask ^= self.mask << 5;
        let mask = self.mask.to_be_bytes();
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.reader
            .get_mut()
            .write_all(&frame)
            .map_err(|e| format!("DevTools socket: {e}"))
    }

    /// The next whole text message.
    fn receive(&mut self) -> Result<String, String> {
        let mut message = Vec::new();
        loop {
            let mut head = [0u8; 2];
            self.read(&mut head)?;
            let (fin, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0f);
            let masked = head[1] & 0x80 != 0;
            let len = match head[1] & 0x7f {
                126 => {
                    let mut ext = [0u8; 2];
                    self.read(&mut ext)?;
                    u64::from(u16::from_be_bytes(ext))
                }
                127 => {
                    let mut ext = [0u8; 8];
                    self.read(&mut ext)?;
                    u64::from_be_bytes(ext)
                }
                len => u64::from(len),
            };
            let mut mask = [0u8; 4];
            if masked {
                self.read(&mut mask)?;
            }
            let len = usize::try_from(len).map_err(|_| "a DevTools frame too large")?;
            let mut payload = vec![0u8; len];
            self.read(&mut payload)?;
            if masked {
                payload
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| *b ^= mask[i % 4]);
            }
            match opcode {
                0x0..=0x2 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "DevTools sent text that is not UTF-8".to_string());
                    }
                }
                0x8 => return Err("Chromium closed the DevTools connection".into()),
                0x9 => self.frame(0xA, &payload)?,
                _ => {}
            }
        }
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<(), String> {
        self.reader
            .read_exact(buf)
            .map_err(|e| format!("DevTools socket: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_read_from_the_status_uid_line() {
        assert!(uid_is_root("Name:\tcargo\nUid:\t0\t0\t0\t0\nGid:\t0\n"));
        assert!(!uid_is_root("Name:\tcargo\nUid:\t1000\t1000\t1000\t1000\n"));
        assert!(!uid_is_root("Name:\tcargo\n"));
    }

    #[test]
    fn the_devtools_line_names_the_port() {
        let line = "DevTools listening on ws://127.0.0.1:41235/devtools/browser/0b5e-4c";
        assert_eq!(devtools_port(line), Some(41235));
        assert_eq!(
            devtools_port("[1127/101010.1:ERROR:gpu] nothing here"),
            None
        );
    }

    #[test]
    fn a_reply_on_a_connection_left_open_is_read_by_its_length() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done, wait) = mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let body = r#"[{"type":"page"}]"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            // Hold the connection open, as DevTools does, until the client has its body.
            wait.recv().unwrap();
        });
        assert_eq!(
            http_get(port, "/json/list").unwrap(),
            r#"[{"type":"page"}]"#
        );
        done.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn frames_round_trip_through_a_loopback_socket() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
                .unwrap();
            let mut server = WebSocket { reader, mask: 0 };
            // A client frame arrives masked; echo it back unmasked, in two fragments.
            let got = server.receive().unwrap();
            let (a, b) = got.as_bytes().split_at(got.len() / 2);
            let stream = server.reader.get_mut();
            let head = |first: u8, len: usize| [first, 126, (len >> 8) as u8, len as u8];
            stream.write_all(&head(0x01, a.len())).unwrap();
            stream.write_all(a).unwrap();
            stream.write_all(&[0x89, 0]).unwrap();
            stream.write_all(&head(0x80, b.len())).unwrap();
            stream.write_all(b).unwrap();
        });
        let mut client = WebSocket::connect(port, "/devtools/page/1").unwrap();
        let long = "x".repeat(300);
        client.send(&long).unwrap();
        assert_eq!(client.receive().unwrap(), long);
        server.join().unwrap();
    }
}
