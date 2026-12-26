//! Linux's voice: speech-dispatcher, in its text protocol (SSIP) over its Unix socket. It speaks
//! through the voice the player's desktop is set up with, and links no library.
//!
//! Every line the client sends ends CRLF. The text of a message is sent as data that a lone `.`
//! ends, so a line that starts with a dot has it doubled, and it is sent only once the server
//! has answered that it is reading data: no text can become a command.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::worker::Voice;
use super::{ssip_rate, ssip_volume, SpeechParams, Utterance};

/// How long the server may take to answer, or to read what it is sent.
const TIMEOUT: Duration = Duration::from_secs(2);
/// How long a server this voice started may take to open its socket.
const START: Duration = Duration::from_secs(2);
/// Between two tries to connect while it does.
const RETRY: Duration = Duration::from_millis(50);
/// The longest reply line read, in bytes.
const MAX_LINE: u64 = 4096;
/// The most lines in one reply.
const MAX_LINES: usize = 64;

/// The server answers this to `SPEAK` when it is reading the text.
const RECEIVING_DATA: u16 = 230;

struct Connection {
    stream: BufReader<UnixStream>,
    /// The language the connection was last told.
    language: String,
    params: Option<SpeechParams>,
}

/// speech-dispatcher, connected at the first thing there is to say.
pub(super) struct SsipVoice {
    /// The server's socket; `None` when the environment names none.
    socket: Option<PathBuf>,
    /// `user:program:component`, already reduced to what SSIP takes.
    client: String,
    /// Start the server when nothing listens. Off once tried, and in tests.
    spawn: bool,
    connection: Option<Connection>,
    params: SpeechParams,
    /// How long the server may take to answer.
    timeout: Duration,
    /// It has been connected once, so a lost server is worth looking for again.
    connected: bool,
    /// It never connected: nothing is tried again.
    dead: bool,
    /// A failure has been logged.
    warned: bool,
}

impl SsipVoice {
    /// The player's own speech-dispatcher.
    pub(super) fn system() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let address = var("SPEECHD_ADDRESS").and_then(|a| socket_of(&a.to_string_lossy()));
        let socket = address.or_else(|| {
            var("XDG_RUNTIME_DIR")
                .map(|dir| PathBuf::from(dir).join("speech-dispatcher/speechd.sock"))
        });
        let user = var("USER").or_else(|| var("LOGNAME")).unwrap_or_default();
        let program = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_os_string()))
            .unwrap_or_default();
        Self::at(
            socket,
            &user.to_string_lossy(),
            &program.to_string_lossy(),
            true,
        )
    }

    fn at(socket: Option<PathBuf>, user: &str, program: &str, spawn: bool) -> Self {
        Self {
            socket,
            client: format!("{}:{}:narration", name_part(user), name_part(program)),
            spawn,
            connection: None,
            params: SpeechParams::default(),
            timeout: TIMEOUT,
            connected: false,
            dead: false,
            warned: false,
        }
    }

    /// Logs the first failure, and only that one.
    fn warn(&mut self, what: &str) {
        if !std::mem::replace(&mut self.warned, true) {
            crate::report!("speech: speech-dispatcher: {what}");
        }
    }

    /// A stream to the server, which is started when nothing listens, once.
    fn open(&mut self) -> io::Result<UnixStream> {
        let Some(socket) = &self.socket else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no XDG_RUNTIME_DIR to find its socket in",
            ));
        };
        let first = match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(err) => err,
        };
        if !std::mem::replace(&mut self.spawn, false) {
            return Err(first);
        }
        // It puts itself in the background and this process ends.
        let mut child = Command::new("speech-dispatcher")
            .arg("--spawn")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| io::Error::new(err.kind(), format!("could not start it: {err}")))?;
        let since = Instant::now();
        loop {
            // Reaps the process once it has ended.
            let _ = child.try_wait();
            match UnixStream::connect(socket) {
                Ok(stream) => {
                    let _ = child.try_wait();
                    return Ok(stream);
                }
                Err(err) if since.elapsed() >= START => return Err(err),
                Err(_) => std::thread::sleep(RETRY),
            }
        }
    }

    fn connect(&mut self) -> io::Result<()> {
        let stream = self.open()?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        let mut connection = Connection {
            stream: BufReader::new(stream),
            language: String::new(),
            params: None,
        };
        let refused = connection.command(&format!("SET self CLIENT_NAME {}", self.client))?;
        let priority = connection.command("SET self PRIORITY message")?;
        self.connection = Some(connection);
        self.connected = true;
        for code in [refused, priority] {
            self.check(code);
        }
        Ok(())
    }

    fn check(&mut self, code: u16) {
        if code >= 300 {
            self.warn(&format!("it answered {code}"));
        }
    }

    fn say(&mut self, utterance: &Utterance) -> io::Result<()> {
        if self.connection.is_none() {
            self.connect()?;
        }
        let params = self.params;
        let Some(connection) = &mut self.connection else {
            return Ok(());
        };
        let codes = connection.say(utterance, params)?;
        for code in codes {
            self.check(code);
        }
        Ok(())
    }
}

impl Voice for SsipVoice {
    fn speak(&mut self, utterance: &Utterance) {
        if self.dead {
            return;
        }
        let had = self.connection.is_some();
        let mut result = self.say(utterance);
        if result.is_err() && had {
            // The server went away since the last utterance: one new connection for this one.
            self.connection = None;
            result = self.say(utterance);
        }
        if let Err(err) = result {
            self.dead = !self.connected;
            self.connection = None;
            self.warn(&format!("{err}; menus are not narrated"));
        }
    }

    fn stop(&mut self) {
        if let Some(connection) = &mut self.connection {
            match connection.command("CANCEL self") {
                Ok(code) => self.check(code),
                Err(_) => self.connection = None,
            }
        }
    }

    fn set_params(&mut self, params: SpeechParams) {
        self.params = params;
    }
}

impl Connection {
    /// Speaks `utterance`: the replies' codes, for the caller to log.
    fn say(&mut self, utterance: &Utterance, params: SpeechParams) -> io::Result<Vec<u16>> {
        let mut codes = Vec::new();
        if utterance.interrupt {
            codes.push(self.command("CANCEL self")?);
        }
        let language = tag(&utterance.language);
        if !language.is_empty() && language != self.language {
            codes.push(self.command(&format!("SET self LANGUAGE {language}"))?);
            self.language = language;
        }
        if self.params != Some(params) {
            let rate = ssip_rate(params.rate_percent);
            codes.push(self.command(&format!("SET self RATE {rate}"))?);
            let volume = ssip_volume(params.volume_percent);
            codes.push(self.command(&format!("SET self VOLUME {volume}"))?);
            self.params = Some(params);
        }
        let code = self.command("SPEAK")?;
        codes.push(code);
        // Without this answer the server would read the text as commands.
        if code == RECEIVING_DATA {
            self.stream
                .get_mut()
                .write_all(message(&utterance.text).as_bytes())?;
            codes.push(self.reply()?);
        }
        Ok(codes)
    }

    /// Sends one command and reads its reply's code. A line break in `line` is never sent.
    fn command(&mut self, line: &str) -> io::Result<u16> {
        let mut line: String = line.chars().filter(|c| !c.is_control()).collect();
        line.push_str("\r\n");
        self.stream.get_mut().write_all(line.as_bytes())?;
        self.reply()
    }

    /// Reads a reply to its last line (`225 OK`, where `225-` says more follow) and gives its
    /// code.
    fn reply(&mut self) -> io::Result<u16> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
        for _ in 0..MAX_LINES {
            let mut line = Vec::new();
            let read = (&mut self.stream)
                .take(MAX_LINE)
                .read_until(b'\n', &mut line)?;
            if read == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if line.last() != Some(&b'\n') {
                return Err(bad("a reply line that does not end"));
            }
            let code = line
                .get(..3)
                .and_then(|c| std::str::from_utf8(c).ok())
                .and_then(|c| c.parse().ok())
                .ok_or_else(|| bad("a reply with no code"))?;
            if line.get(3) != Some(&b'-') {
                return Ok(code);
            }
        }
        Err(bad("a reply that does not end"))
    }
}

/// `text` as `SPEAK`'s data: CRLF lines, a leading dot doubled, then the lone dot that ends it.
/// Any other control character is a space.
fn message(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for line in text.split(['\r', '\n']) {
        if line.starts_with('.') {
            out.push('.');
        }
        out.extend(line.chars().map(|c| if c.is_control() { ' ' } else { c }));
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

/// The path of a Unix socket in `$SPEECHD_ADDRESS`; other kinds of address are not supported.
fn socket_of(address: &str) -> Option<PathBuf> {
    let path = address
        .strip_prefix("unix_socket:")
        .or_else(|| address.strip_prefix("unix:"))?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// A part of the client's name: letters, digits, `_` and `-` only.
fn name_part(name: &str) -> String {
    let part: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    if part.is_empty() {
        "unknown".into()
    } else {
        part
    }
}

/// A language tag as SSIP takes it: letters, digits and `-` only.
fn tag(language: &str) -> String {
    language
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::thread::JoinHandle;

    use super::*;

    /// How the fake server answers.
    #[derive(Clone, Copy, PartialEq)]
    enum Answer {
        /// As speech-dispatcher does.
        Normal,
        /// Several lines a reply.
        Long,
        /// Refuses `SPEAK`.
        Refuse,
        /// Closes the connection at `SPEAK`.
        Drop,
        /// A line with no end.
        Endless,
        /// Reads and never answers.
        Silent,
    }

    /// A server that takes `answers.len()` connections one after another and returns every line
    /// it read, `|` before each connection's.
    fn server(dir: &Path, answers: &[Answer]) -> (PathBuf, JoinHandle<Vec<String>>) {
        let path = dir.join("speechd.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let answers = answers.to_vec();
        let thread = std::thread::spawn(move || {
            let mut lines = Vec::new();
            for answer in answers {
                let (stream, _) = listener.accept().unwrap();
                lines.push("|".to_string());
                serve(BufReader::new(stream), answer, &mut lines);
            }
            lines
        });
        (path, thread)
    }

    fn serve(mut stream: BufReader<UnixStream>, answer: Answer, lines: &mut Vec<String>) {
        let mut data = false;
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.strip_suffix("\r\n").expect("CRLF").to_string();
            lines.push(line.clone());
            let reply: &[u8] = match (data, line.as_str()) {
                (true, ".") => {
                    data = false;
                    b"225-7\r\n225 OK MESSAGE QUEUED\r\n"
                }
                (true, _) => continue,
                (false, "SPEAK") => match answer {
                    Answer::Drop => return,
                    Answer::Refuse => b"400 ERR\r\n",
                    _ => {
                        data = true;
                        b"230 OK RECEIVING DATA\r\n"
                    }
                },
                _ if answer == Answer::Long => b"299-one\r\n299-230 two\r\n299 OK\r\n",
                _ if answer == Answer::Endless => &[b'2'; 5000],
                _ if answer == Answer::Silent => continue,
                _ => b"208 OK\r\n",
            };
            if stream.get_mut().write_all(reply).is_err() {
                return;
            }
        }
    }

    fn voice(path: PathBuf) -> SsipVoice {
        SsipVoice::at(Some(path), "player", "game", false)
    }

    fn say(text: &str, interrupt: bool) -> Utterance {
        Utterance {
            text: text.into(),
            language: "en".into(),
            interrupt,
        }
    }

    /// The lines a connection opens with, up to the first utterance's own.
    const HELLO: [&str; 6] = [
        "|",
        "SET self CLIENT_NAME player:game:narration",
        "SET self PRIORITY message",
        "SET self LANGUAGE en",
        "SET self RATE 0",
        "SET self VOLUME 100",
    ];

    fn after_hello(lines: &[String]) -> &[String] {
        assert_eq!(lines[..HELLO.len()], HELLO);
        &lines[HELLO.len()..]
    }

    #[test]
    fn ssip_speaks_a_message() {
        let dir = euc_verify_harness::scratch_dir("ssip_speaks_a_message");
        let (path, server) = server(&dir, &[Answer::Normal]);
        let mut voice = voice(path);
        voice.speak(&say("Play, button", false));
        voice.set_params(SpeechParams {
            rate_percent: 200,
            volume_percent: 50,
        });
        voice.speak(&say("two\nlines", false));
        assert!(!voice.warned && !voice.dead);
        drop(voice);
        assert_eq!(
            after_hello(&server.join().unwrap()),
            [
                "SPEAK",
                "Play, button",
                ".",
                "SET self RATE 50",
                "SET self VOLUME 0",
                "SPEAK",
                "two",
                "lines",
                "."
            ]
        );
    }

    #[test]
    fn ssip_doubles_a_leading_dot() {
        assert_eq!(message("."), "..\r\n.\r\n");
        assert_eq!(
            message("a\r\n.\r\nQUIT"),
            "a\r\n\r\n..\r\n\r\nQUIT\r\n.\r\n"
        );
        assert_eq!(message("a\0b\u{85}c.d"), "a b c.d\r\n.\r\n");
        let dir = euc_verify_harness::scratch_dir("ssip_doubles_a_leading_dot");
        let (path, server) = server(&dir, &[Answer::Normal]);
        let mut voice = voice(path);
        voice.speak(&say(".\r\nCANCEL all", false));
        drop(voice);
        // Everything the text held was read as data.
        assert_eq!(
            after_hello(&server.join().unwrap()),
            ["SPEAK", "..", "", "CANCEL all", "."]
        );
    }

    #[test]
    fn ssip_interrupt_cancels_first() {
        let dir = euc_verify_harness::scratch_dir("ssip_interrupt_cancels_first");
        let (path, server) = server(&dir, &[Answer::Normal]);
        let mut voice = voice(path);
        voice.speak(&say("one", false));
        voice.speak(&say("two", true));
        voice.stop();
        drop(voice);
        assert_eq!(
            after_hello(&server.join().unwrap()),
            [
                "SPEAK",
                "one",
                ".",
                "CANCEL self",
                "SPEAK",
                "two",
                ".",
                "CANCEL self"
            ]
        );
    }

    #[test]
    fn ssip_reads_multi_line_replies() {
        let dir = euc_verify_harness::scratch_dir("ssip_reads_multi_line_replies");
        let (path, server) = server(&dir, &[Answer::Long]);
        let mut voice = voice(path);
        voice.speak(&say("one", false));
        voice.speak(&say("two", false));
        assert!(!voice.warned);
        drop(voice);
        assert_eq!(
            after_hello(&server.join().unwrap()),
            ["SPEAK", "one", ".", "SPEAK", "two", "."]
        );
    }

    #[test]
    fn ssip_survives_a_dropped_or_silent_server() {
        // Nothing listens: one warning, and nothing is tried again.
        let dir = euc_verify_harness::scratch_dir("ssip_survives_a_dropped_or_silent_server");
        let mut none = voice(dir.join("nothing.sock"));
        none.speak(&say("one", false));
        assert!(none.dead && none.warned);
        none.speak(&say("two", false));
        none.stop();
        // No socket named at all.
        let mut unnamed = SsipVoice::at(None, "", "", false);
        unnamed.speak(&say("one", false));
        assert!(unnamed.dead);

        // A server that goes away while speaking: the next utterance connects again.
        let answers = [Answer::Drop, Answer::Normal];
        let (path, server) = server(&dir, &answers);
        let mut voice = voice(path);
        voice.speak(&say("lost", false));
        assert!(voice.connection.is_none() && !voice.dead);
        voice.speak(&say("heard", false));
        drop(voice);
        let lines = server.join().unwrap();
        assert_eq!(lines[lines.len() - 3..], ["SPEAK", "heard", "."]);

        // One that never answers is given up on, and the text is not sent.
        std::fs::remove_file(dir.join("speechd.sock")).unwrap();
        let (path, server) = self::server(&dir, &[Answer::Silent]);
        let mut voice = self::voice(path);
        voice.timeout = Duration::from_millis(20);
        voice.speak(&say("one", false));
        assert!(voice.dead && voice.warned);
        drop(voice);
        assert_eq!(server.join().unwrap().len(), 2);
    }

    #[test]
    fn ssip_reconnects_once_and_gives_up_on_a_line_that_never_ends() {
        let dir = euc_verify_harness::scratch_dir("ssip_reconnects_once");
        let (path, first) = server(&dir, &[Answer::Normal]);
        let mut voice = voice(path.clone());
        voice.speak(&say("one", false));
        // The server restarts between two utterances.
        voice
            .connection
            .as_ref()
            .unwrap()
            .stream
            .get_ref()
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
        first.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        let (path, second) = server(&dir, &[Answer::Normal]);
        voice.speak(&say("two", false));
        assert!(!voice.warned);
        drop(voice);
        assert_eq!(after_hello(&second.join().unwrap()), ["SPEAK", "two", "."]);

        std::fs::remove_file(&path).unwrap();
        let (path, third) = server(&dir, &[Answer::Endless]);
        let mut voice = self::voice(path);
        voice.speak(&say("one", false));
        assert!(voice.warned && voice.connection.is_none());
        third.join().unwrap();
    }

    #[test]
    fn ssip_strips_newlines_from_commands() {
        let dir = euc_verify_harness::scratch_dir("ssip_strips_newlines_from_commands");
        let (path, server) = server(&dir, &[Answer::Normal]);
        let mut voice = SsipVoice::at(Some(path), "pl:ay er\r\nQUIT", "", false);
        let mut utterance = say("one", false);
        utterance.language = "en\r\nSTOP all".into();
        voice.speak(&utterance);
        drop(voice);
        let lines = server.join().unwrap();
        assert_eq!(
            lines[1],
            "SET self CLIENT_NAME playerQUIT:unknown:narration"
        );
        assert_eq!(lines[3], "SET self LANGUAGE enSTOPall");
        assert_eq!(lines.len(), 9);
    }

    #[test]
    fn a_refused_message_never_sends_its_text() {
        let dir = euc_verify_harness::scratch_dir("ssip_refused");
        let (path, server) = server(&dir, &[Answer::Refuse]);
        let mut voice = voice(path);
        voice.speak(&say("STOP all", false));
        assert!(voice.warned && !voice.dead);
        drop(voice);
        assert_eq!(after_hello(&server.join().unwrap()), ["SPEAK"]);
    }

    #[test]
    fn only_unix_addresses_are_read() {
        assert_eq!(socket_of("unix_socket:/run/a"), Some("/run/a".into()));
        assert_eq!(socket_of("unix:/run/a"), Some("/run/a".into()));
        assert_eq!(socket_of("inet_socket:127.0.0.1:6560"), None);
        assert_eq!(socket_of("unix_socket:"), None);
    }
}
