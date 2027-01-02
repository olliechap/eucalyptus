//! The ban file: one player a line, as `steam:<number>`, and a note after it.

use std::path::{Path, PathBuf};

use euc_transport::PlayerIdentity;

use super::settings::read_text;
use super::HostedError;

const TOP: &str = "# Players who may not come in, one a line: steam:<number>, then a note if you \
                   like.\n# Type `reload` in the server's window after you change this file.\n";

/// The operator's ban file. Their notes and comments stay when the server adds or removes a
/// line.
#[derive(Debug)]
pub struct BanFile {
    path: PathBuf,
}

impl BanFile {
    /// The file at `path`, which need not be there yet.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Everyone in the file. A line that cannot be read is an error that names it, since a ban
    /// that is passed over lets the player in.
    pub fn read(&self) -> Result<Vec<PlayerIdentity>, HostedError> {
        let text = self.text()?;
        let mut out = Vec::new();
        for (n, line) in text.lines().enumerate() {
            match player(line) {
                None => {}
                Some(Ok(player)) => out.push(player),
                Some(Err(why)) => {
                    return Err(HostedError::Line {
                        file: self.path.display().to_string(),
                        line: n + 1,
                        why,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Adds a player, with a note of one line. One who is there already stays as they are.
    pub fn add(&self, who: PlayerIdentity, note: &str) -> Result<(), HostedError> {
        let mut text = self.text()?;
        if text.lines().any(|l| player(l) == Some(Ok(who))) {
            return Ok(());
        }
        if text.is_empty() {
            text.push_str(TOP);
        } else if !text.ends_with('\n') {
            text.push('\n');
        }
        let note = euc_platform::joining::clean_text(note, 200);
        text.push_str(format!("{who} {note}").trim_end());
        text.push('\n');
        self.write(&text)
    }

    /// Takes a player out. Whether they were there.
    pub fn remove(&self, who: PlayerIdentity) -> Result<bool, HostedError> {
        let text = self.text()?;
        let kept: String = text
            .split_inclusive('\n')
            .filter(|l| player(l) != Some(Ok(who)))
            .collect();
        if kept.len() == text.len() {
            return Ok(false);
        }
        self.write(&kept)?;
        Ok(true)
    }

    fn text(&self) -> Result<String, HostedError> {
        let text = read_text(&self.path)?.unwrap_or_default();
        Ok(text.trim_start_matches('\u{feff}').to_owned())
    }

    fn write(&self, text: &str) -> Result<(), HostedError> {
        Ok(euc_platform::write_atomic(&self.path, text.as_bytes())?)
    }
}

/// Who a line bans, if anyone.
fn player(line: &str) -> Option<Result<PlayerIdentity, String>> {
    let word = line.split_whitespace().next()?;
    if word.starts_with('#') {
        return None;
    }
    Some(
        word.parse()
            .map_err(|_| "a line starts with a player, such as steam:1234".to_owned()),
    )
}
