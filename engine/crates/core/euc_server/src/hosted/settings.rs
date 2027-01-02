//! The settings file of a server that a player runs: `key = value` lines that anyone can edit.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

use euc_platform::joining::tag_line;
use euc_platform::report;

use super::{GameKey, HostedError, HostedGame};

/// The largest settings or ban file that is read.
pub(super) const MOST_BYTES: u64 = 1024 * 1024;

/// What the operator set. `Debug` shows neither secret.
#[derive(Clone, PartialEq, Eq)]
pub struct HostedSettings {
    /// The server's name in the list.
    pub name: String,
    /// What players type to come in. Empty asks for nothing.
    pub password: String,
    pub max_players: u32,
    pub map: String,
    /// Short words players look for.
    pub tags: Vec<String>,
    /// Where the game's traffic comes in, over UDP.
    pub port: u16,
    /// Where the store's list asks, over UDP.
    pub query_port: u16,
    /// This computer's address to listen on. `0.0.0.0` is every one.
    pub address: Ipv4Addr,
    /// Whether the store lists it. One that is not takes players who were invited.
    pub listed: bool,
    /// The server's own account at the store, a secret. Empty: a new id at each start.
    pub account_token: String,
    /// The game's own keys ([`HostedGame::keys`]), each with a value.
    pub game: BTreeMap<&'static str, String>,
}

impl fmt::Debug for HostedSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedSettings")
            .field("name", &self.name)
            .field("max_players", &self.max_players)
            .field("port", &self.port)
            .field("listed", &self.listed)
            .finish_non_exhaustive()
    }
}

/// The engine's keys: each with what the file says above it.
const KEYS: [(&str, &str); 10] = [
    ("name", "The server's name in the list."),
    (
        "password",
        "What players type to come in. Leave it empty to let everyone in.",
    ),
    ("max_players", "The most players at once."),
    ("map", "The map to play."),
    (
        "tags",
        "Short words players look for, with commas between: small letters, digits and - _ .",
    ),
    (
        "port",
        "The game's port (UDP). Forward it in your router to let players in from outside.",
    ),
    (
        "query_port",
        "The port the server list asks on (UDP). Forward it too.",
    ),
    (
        "address",
        "This computer's address to listen on. 0.0.0.0 is every one it has.",
    ),
    ("listed", "Show the server in the list: yes or no."),
    (
        "account_token",
        "The server's own account at the store, so that favourites find it again. Keep it secret.",
    ),
];

impl HostedSettings {
    /// What a new server starts with.
    pub fn defaults(game: &HostedGame) -> Self {
        Self {
            name: "My server".into(),
            password: String::new(),
            max_players: game.most_players,
            map: game.map.clone(),
            tags: Vec::new(),
            port: game.port,
            query_port: game.query_port,
            address: Ipv4Addr::UNSPECIFIED,
            listed: true,
            account_token: String::new(),
            game: game
                .keys
                .iter()
                .map(|k| (k.key, k.default.to_owned()))
                .collect(),
        }
    }

    /// Where the game's endpoint listens.
    pub fn bind_address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(self.address, self.port)
    }

    /// Reads `path`. When there is none it writes one with the defaults, each key under a line
    /// that says what it is for. A package holds no such file, so a newer one never replaces what
    /// the operator wrote.
    pub fn load_or_create(path: &Path, game: &HostedGame) -> Result<Self, HostedError> {
        let taken = |own: &&GameKey| KEYS.iter().any(|(key, _)| *key == own.key);
        if let Some(own) = game.keys.iter().find(taken) {
            let why = format!("the game's setting `{}` is one of the engine's", own.key);
            return Err(HostedError::File(why));
        }
        match read_text(path)? {
            Some(text) => {
                report!("Settings are in {}", full(path));
                Self::parse(&text, game).map_err(|(line, why)| HostedError::Line {
                    file: path.display().to_string(),
                    line,
                    why,
                })
            }
            None => {
                let settings = Self::defaults(game);
                euc_platform::write_atomic(path, settings.to_text(game).as_bytes())?;
                // It may come to hold secrets.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let owner_only = std::fs::Permissions::from_mode(0o600);
                    if let Err(err) = std::fs::set_permissions(path, owner_only) {
                        report!("{}: {err}", path.display());
                    }
                }
                report!("New settings were written to {}", full(path));
                Ok(settings)
            }
        }
    }

    /// Reads a file's text, or says which line is wrong and why. A key that is left out has its
    /// default; one that is not known or comes twice is an error, so a slip is not passed over.
    pub fn parse(text: &str, game: &HostedGame) -> Result<Self, (usize, String)> {
        let mut out = Self::defaults(game);
        let mut seen = Vec::new();
        // Some editors put a mark at the start of a file.
        for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let wrong = |why: String| (n + 1, why);
            let (key, value) = line
                .split_once('=')
                .map(|(k, v)| (k.trim(), v.trim()))
                .ok_or_else(|| wrong("write it as `key = value`".into()))?;
            if seen.contains(&key) {
                return Err(wrong(format!("`{key}` is there twice")));
            }
            seen.push(key);
            out.set(key, value, game).map_err(wrong)?;
        }
        if out.port == out.query_port {
            let line = text
                .lines()
                .position(|l| l.trim_start().starts_with("query_port"));
            let why = "`port` and `query_port` must differ".into();
            return Err((line.map_or(1, |n| n + 1), why));
        }
        Ok(out)
    }

    fn set(&mut self, key: &str, value: &str, game: &HostedGame) -> Result<(), String> {
        let port = || {
            value
                .parse()
                .ok()
                .filter(|&port: &u16| port != 0)
                .ok_or_else(|| format!("`{key}` is a number from 1 to 65535"))
        };
        match key {
            "name" => self.name = value.into(),
            // The value may be a secret, so no message repeats it.
            "password" if value.len() > euc_direct_join::MAX_PASSWORD_BYTES => {
                return Err(format!(
                    "`password` is at most {} bytes",
                    euc_direct_join::MAX_PASSWORD_BYTES
                ));
            }
            "password" => self.password = value.into(),
            "max_players" => {
                let most = game.most_players;
                self.max_players = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=most).contains(n))
                    .ok_or_else(|| format!("`max_players` is a number from 1 to {most}"))?;
            }
            "map" => self.map = value.into(),
            "tags" => {
                let tags: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
                    .collect();
                tag_line(&tags).map_err(|_| {
                    "`tags` are small letters, digits and - _ . with commas between, 127 bytes \
                     in all"
                        .to_owned()
                })?;
                self.tags = tags;
            }
            "port" => self.port = port()?,
            "query_port" => self.query_port = port()?,
            "address" => {
                self.address = value
                    .parse()
                    .map_err(|_| "`address` is four numbers, such as 0.0.0.0".to_owned())?;
            }
            "listed" => {
                self.listed = match value {
                    "yes" | "true" => true,
                    "no" | "false" => false,
                    _ => return Err("`listed` is yes or no".into()),
                };
            }
            "account_token" => self.account_token = value.into(),
            _ => match self.game.get_mut(key) {
                Some(own) => *own = value.into(),
                // What is no key may be a piece of a secret.
                None if key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') => {
                    return Err(format!("there is no setting `{key}`"));
                }
                None => return Err("there is no such setting".into()),
            },
        }
        Ok(())
    }

    /// The file's text, with what each key is for.
    pub fn to_text(&self, game: &HostedGame) -> String {
        let mut out = String::from(
            "# Settings of this server. Change a value, save the file and start the server again.\n",
        );
        let mut line = |key: &str, help: &str, value: &str| {
            // Writing to a string does not fail.
            let _ = write!(out, "\n# {help}\n{key} = {value}\n");
        };
        for (key, help) in KEYS {
            let value = match key {
                "name" => self.name.clone(),
                "password" => self.password.clone(),
                "max_players" => self.max_players.to_string(),
                "map" => self.map.clone(),
                "tags" => self.tags.join(", "),
                "port" => self.port.to_string(),
                "query_port" => self.query_port.to_string(),
                "address" => self.address.to_string(),
                "listed" => if self.listed { "yes" } else { "no" }.into(),
                _ => self.account_token.clone(),
            };
            line(key, help, &value);
        }
        for key in &game.keys {
            line(
                key.key,
                key.help,
                self.game.get(key.key).map_or(key.default, String::as_str),
            );
        }
        out
    }
}

/// A path that says where it is, whatever folder the program runs in.
pub(super) fn full(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    path.display().to_string()
}

/// A file's text, or `None` when there is no file.
pub(super) fn read_text(path: &Path) -> Result<Option<String>, HostedError> {
    use std::io::Read as _;
    let io = |err| HostedError::File(format!("{}: {err}", path.display()));
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(io(err)),
    };
    let mut bytes = Vec::new();
    file.take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MOST_BYTES {
        let why = "is too large";
        return Err(HostedError::File(format!("{} {why}", path.display())));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| HostedError::File(format!("{} is not saved as UTF-8 text", path.display())))
}
