//! The editor shell's toolkit-free core: commands, transactions with undo and redo, the
//! selection, panels and plugins, docking layouts and inspector generation.
//!
//! The studio (`mer_editor`) draws all of this with `egui`; nothing here names a UI toolkit, so
//! panels and commands written against this crate survive the move to `mer_ui_core` (EDSHELL-D3).
//! It is its own crate so modules can add panels and commands without depending on the studio
//! (EDSHELL-D10 in `docs/game-engine/modules/editor/editor-shell.md`).

#![forbid(unsafe_code)]

mod error;
mod ids;
pub mod inspect;
pub mod journal;
pub mod keymap;
mod selection;
mod store;
mod transaction;
#[cfg(test)]
mod transaction_tests;

pub use error::{CommandError, Disabled, EditorError};
pub use ids::{Author, DocumentId, ParticipantId, ParticipantKind, TxGroupId, TxId};
pub use journal::{Journal, JournalRecord};
pub use keymap::{KeyBinding, Keymap};
pub use selection::{Selection, SelectionItem};
pub use store::MemoryStore;
pub use transaction::{
    Clock, HistoryFilter, StagedGroup, Transaction, TransactionManager, TransactionSummary,
    TxBuilder, TxEvent, TxOp, TxState, TxStore, TxTarget, UndoOutcome, DEFAULT_MERGE_WINDOW_MS,
    DEFAULT_UNDO_BUDGET_MB,
};
