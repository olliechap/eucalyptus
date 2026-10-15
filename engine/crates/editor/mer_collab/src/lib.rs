//! Git status parsing, in-memory file locks, and review notes.
//! Git LFS transfers are not performed here.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusLine {
    pub code: String,
    pub path: String,
}

#[derive(Debug)]
pub enum CollabError {
    Git(String),
}

impl std::fmt::Display for CollabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Git(msg) => write!(f, "git: {msg}"),
        }
    }
}

impl std::error::Error for CollabError {}

pub fn parse_porcelain(text: &str) -> Vec<StatusLine> {
    text.lines()
        .filter(|line| line.len() >= 4)
        .map(|line| StatusLine {
            code: line[..2].to_string(),
            path: line[3..].to_string(),
        })
        .collect()
}

pub fn git_status(repo: &Path) -> Result<Vec<StatusLine>, CollabError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["status", "--porcelain"])
        .output()
        .map_err(|err| CollabError::Git(err.to_string()))?;
    if !output.status.success() {
        return Err(CollabError::Git(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    Ok(parse_porcelain(&String::from_utf8_lossy(&output.stdout)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLock {
    pub path: String,
    pub owner: String,
}

#[derive(Clone, Debug, Default)]
pub struct LockTable {
    locks: Vec<FileLock>,
}

impl LockTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock(&mut self, path: impl Into<String>, owner: impl Into<String>) -> bool {
        let path = path.into();
        if self.locks.iter().any(|lock| lock.path == path) {
            return false;
        }
        self.locks.push(FileLock {
            path,
            owner: owner.into(),
        });
        true
    }

    pub fn unlock(&mut self, path: &str) -> bool {
        let before = self.locks.len();
        self.locks.retain(|lock| lock.path != path);
        self.locks.len() != before
    }

    pub fn owner(&self, path: &str) -> Option<&str> {
        self.locks
            .iter()
            .find(|lock| lock.path == path)
            .map(|lock| lock.owner.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewNote {
    pub path: String,
    pub body: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_locks_and_notes() {
        let lines = parse_porcelain(" M engine/Cargo.toml\n?? notes.md\n");
        assert_eq!(lines[0].code, " M");
        assert_eq!(lines[1].path, "notes.md");
        let mut locks = LockTable::new();
        assert!(locks.lock("mesh.bin", "ollie"));
        assert!(!locks.lock("mesh.bin", "other"));
        assert_eq!(locks.owner("mesh.bin"), Some("ollie"));
        assert!(locks.unlock("mesh.bin"));
        let note = ReviewNote {
            path: "mesh.bin".into(),
            body: "check the scale".into(),
        };
        assert!(note.body.contains("scale"));
    }

    #[test]
    fn git_status_reads_a_temp_repo() {
        let dir = std::env::temp_dir().join(format!("mer-collab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let init = Command::new("git")
            .arg("init")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(init.status.success());
        std::fs::write(dir.join("note.txt"), b"hello").unwrap();
        let status = git_status(&dir).unwrap();
        assert!(status.iter().any(|line| line.path == "note.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
