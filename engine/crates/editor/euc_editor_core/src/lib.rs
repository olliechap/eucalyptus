//! The editor shell's toolkit-free core: commands, transactions with undo and redo, the
//! selection, panels and plugins, docking layouts, inspector generation, and Play in the
//! editor ([`pie`]).
//!
//! The studio (`euc_editor`) draws all of this with `egui`; nothing here names a UI toolkit, so
//! panels and commands written against this crate survive the move to `euc_ui_core` (EDSHELL-D3).
//! It is its own crate so modules can add panels and commands without depending on the studio
//! (EDSHELL-D10 in `docs/game-engine/modules/editor/editor-shell.md`).

#![forbid(unsafe_code)]

pub mod command;
#[cfg(test)]
mod command_tests;
mod core;
mod error;
mod ids;
pub mod inspect;
pub mod journal;
pub mod keymap;
pub mod layout;
pub mod panel;
pub mod pie;
#[cfg(test)]
mod pie_tests;
mod selection;
mod store;
pub mod surface;
mod transaction;
#[cfg(test)]
mod transaction_tests;

pub use command::{
    CommandCtx, CommandDispatcher, CommandEnv, CommandInfo, CommandSpec, EditorCommand,
    HostRequest, Invoked, PaletteHit, Undo,
};
pub use core::{EditorCore, KEYMAP_SETTING, MERGE_WINDOW_SETTING, UNDO_BUDGET_SETTING};
pub use error::{CommandError, Disabled, EditorError};
pub use ids::{Author, DocumentId, ParticipantId, ParticipantKind, TxGroupId, TxId};
pub use journal::{Journal, JournalRecord};
pub use keymap::{KeyBinding, Keymap};
pub use layout::{Axis, DockNode, Layout, PanelId};
pub use panel::{
    DockArea, EditorPlugin, EditorRegistry, EmptyState, InspectorWidget, Panel, PanelCtx,
    PanelDesc, Panels, Requested, Theme, WorkspacePreset,
};
pub use pie::{Pie, PieDesc, PieMode, PieStartAt, PieState, PieStatus, PieTarget};
pub use selection::{Selection, SelectionItem};
pub use store::MemoryStore;
pub use surface::{EditorSession, EditorSurface, EditorTools};
pub use transaction::{
    Clock, HistoryFilter, StagedGroup, Transaction, TransactionManager, TransactionSummary,
    TxBuilder, TxEvent, TxOp, TxState, TxStore, TxTarget, UndoOutcome, DEFAULT_MERGE_WINDOW_MS,
    DEFAULT_UNDO_BUDGET_MB,
};
