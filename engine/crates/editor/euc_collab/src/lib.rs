//! Collaboration for the editor: version control behind [`VcsProvider`], hard locks on binary
//! files, changelists with pre-submit validation, provenance trailers for agents' work, and the
//! source-control state the studio draws as badges.
//!
//! The trait and its data live here; backends live in their own crates, so the editor calls one
//! trait (COLLAB-D3). `euc_collab_vcs` holds the Git and LFS backend. Live sessions (operations,
//! presence, soft locks, claims) are v2 and not built.

#![forbid(unsafe_code)]

pub mod changelist;
pub mod locks;
pub mod paths;
pub mod policy;
pub mod state;
pub mod trailers;
pub mod validate;
pub mod vcs;

use std::path::PathBuf;

pub use changelist::{
    arrange, Changelist, ChangelistId, ChangelistStore, Finding, Home, Participant, ParticipantId,
    ParticipantKind, ReviewState, Severity, Validation, ValidationState,
};
pub use locks::{
    FileLock, LocalLocks, LocalWhy, LockEntry, LockInfo, LockKind, LockMode, LockOutcome, LockTable,
};
pub use policy::{Backend, CollabPolicy};
pub use state::{check_write, write_guarded, LockState, SourceState, SourceStates};
pub use trailers::Provenance;
pub use validate::{standard_checks, validate, Check, CheckContext};
pub use vcs::{
    Change, ChangeRef, DiffLine, EventCursor, FileDiff, FileStatus, ForgeEvent, HeadInfo, LineKind,
    MergeStatus, RevisionInfo, ShelfId, SyncReport, SyncScope, VcsCaps, VcsError, VcsProvider,
    VcsRevision,
};

/// Why a collaboration step did not happen.
#[derive(thiserror::Error, Debug)]
pub enum CollabError {
    #[error("not connected to a live session")]
    Offline,
    #[error("{} is locked by {owner} ({})", .path.display(), .kind.label())]
    LockedBy {
        path: PathBuf,
        owner: String,
        kind: LockKind,
    },
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Vcs(#[from] VcsError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// One line of `git status --porcelain`: the two-letter code and the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusLine {
    pub code: String,
    pub path: String,
}

/// Parses `git status --porcelain` text, one file per line.
pub fn parse_porcelain(text: &str) -> Vec<StatusLine> {
    text.lines()
        .filter(|line| line.len() >= 4 && line.is_char_boundary(3))
        .map(|line| StatusLine {
            code: line[..2].to_string(),
            path: line[3..].to_string(),
        })
        .collect()
}

/// A person's note on a file under review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewNote {
    pub path: String,
    pub body: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_and_notes() {
        let lines = parse_porcelain(" M engine/Cargo.toml\n?? notes.md\n");
        assert_eq!(lines[0].code, " M");
        assert_eq!(lines[1].path, "notes.md");
        let note = ReviewNote {
            path: "mesh.bin".into(),
            body: "check the scale".into(),
        };
        assert!(note.body.contains("scale"));
    }

    #[test]
    fn a_lock_error_names_the_holder() {
        let err = CollabError::LockedBy {
            path: "art/rock.mtex".into(),
            owner: "Sam".into(),
            kind: LockKind::Lfs,
        };
        assert_eq!(err.to_string(), "art/rock.mtex is locked by Sam (LFS lock)");
    }
}
