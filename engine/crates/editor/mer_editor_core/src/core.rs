//! [`EditorCore`]: the dispatcher, the history, the selection, the keymap and the plugin
//! panels together, as one editor holds them.

use mer_agent_surface::Grants;
use mer_reflect::settings::SettingValue;
use serde_json::Value as Json;

use crate::command::{builtin, CommandDispatcher, CommandEnv, EditorCommand, Invoked};
use crate::error::EditorError;
use crate::ids::{Author, DocumentId};
use crate::keymap::Keymap;
use crate::panel::{EditorPlugin, EditorRegistry, Panels};
use crate::pie::Pie;
use crate::selection::Selection;
use crate::transaction::{TransactionManager, TxStore};

/// `editor.tx_merge_window_ms`: edits closer together than this merge into one undo step.
pub const MERGE_WINDOW_SETTING: &str = "editor.tx_merge_window_ms";
/// `editor.undo_budget_mb`: memory kept for undo history.
pub const UNDO_BUDGET_SETTING: &str = "editor.undo_budget_mb";
/// `editor.keymap`: the shortcut preset.
pub const KEYMAP_SETTING: &str = "editor.keymap";

/// One editor's commands, history, selection, shortcuts and plugin panels.
pub struct EditorCore {
    pub dispatcher: CommandDispatcher,
    pub transactions: TransactionManager,
    selection: Selection,
    pub keymap: Keymap,
    pub panels: Panels,
    /// `editor.agent.require_review`: agent changes wait for a person. On unless a project
    /// admin turns it off.
    pub review_agents: bool,
    /// Play in the editor: the game, how it is built and run, and the session.
    pub pie: Pie,
}

impl Default for EditorCore {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorCore {
    /// An editor with the built-in commands and the default keymap.
    pub fn new() -> Self {
        let mut dispatcher = CommandDispatcher::new();
        // The built-ins have distinct ids, so registering them cannot fail.
        if let Err(error) = builtin::register(&mut dispatcher) {
            tracing::error!(target: "mer.editor", %error, "A built-in command did not register");
        }
        if let Err(error) = crate::pie::register(&mut dispatcher) {
            tracing::error!(target: "mer.editor", %error, "A Play command did not register");
        }
        Self {
            dispatcher,
            transactions: TransactionManager::new(),
            selection: Selection::new(),
            keymap: Keymap::preset("default").unwrap_or(Keymap {
                name: "default".into(),
                bindings: Vec::new(),
            }),
            panels: Panels::default(),
            review_agents: true,
            pie: Pie::new(),
        }
    }

    /// The selection. It changes only through the `selection.*` commands.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Adds a plugin's panels, commands, inspector widgets and workspaces.
    pub fn add_plugin(&mut self, plugin: &dyn EditorPlugin) -> Result<(), EditorError> {
        if self.panels.plugins().contains(&plugin.name()) {
            return Err(EditorError::DuplicatePlugin(plugin.name().into()));
        }
        let mut registry = EditorRegistry::new();
        plugin.build(&mut registry);
        if let Some((info, _)) = registry
            .commands
            .iter()
            .find(|(info, _)| self.dispatcher.info(info.id).is_some())
        {
            return Err(EditorError::DuplicateCommand(info.id.into()));
        }
        for (info, factory) in self.panels.add(plugin.name(), registry)? {
            self.dispatcher.register_info(info, factory)?;
        }
        tracing::info!(target: "mer.editor", plugin = plugin.name(), "Loaded an editor plugin");
        Ok(())
    }

    fn env<'a>(
        &'a mut self,
        store: &'a mut dyn TxStore,
        document: DocumentId,
        stage: bool,
    ) -> (&'a CommandDispatcher, CommandEnv<'a>) {
        (
            &self.dispatcher,
            CommandEnv {
                store,
                transactions: &mut self.transactions,
                selection: &mut self.selection,
                pie: &mut self.pie,
                document,
                stage,
                review_agents: self.review_agents,
            },
        )
    }

    /// Runs a command on `store`, in `document` unless the command names another.
    pub fn invoke(
        &mut self,
        command: &dyn EditorCommand,
        author: &Author,
        grants: &Grants,
        store: &mut dyn TxStore,
        document: DocumentId,
        stage: bool,
    ) -> Result<Invoked, EditorError> {
        let (dispatcher, env) = self.env(store, document, stage);
        dispatcher.invoke(command, author, grants, env)
    }

    /// Builds a command from its id and JSON arguments and runs it.
    #[allow(clippy::too_many_arguments)]
    pub fn invoke_by_id(
        &mut self,
        id: &str,
        args: &Json,
        author: &Author,
        grants: &Grants,
        store: &mut dyn TxStore,
        document: DocumentId,
        stage: bool,
    ) -> Result<Invoked, EditorError> {
        let (dispatcher, env) = self.env(store, document, stage);
        dispatcher.invoke_by_id(id, args, author, grants, env)
    }

    /// The command registry export: `[{id, label, args_schema, permission, undo,
    /// keybindings, contexts}]`.
    pub fn export_commands(&self) -> Json {
        self.dispatcher.export(|id| self.keymap.chords_for(id))
    }

    /// Applies one of the settings the core reads. Other keys are not the core's.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> Result<(), String> {
        match key {
            MERGE_WINDOW_SETTING => {
                let ms = value
                    .as_f64()
                    .ok_or("expected a whole number of milliseconds")?;
                self.transactions.set_merge_window_ms(ms.max(0.0) as u64);
            }
            UNDO_BUDGET_SETTING => {
                let mb = value
                    .as_f64()
                    .ok_or("expected a whole number of megabytes")?;
                self.transactions
                    .set_undo_budget_bytes((mb.max(0.0) as usize).saturating_mul(1 << 20));
            }
            KEYMAP_SETTING => {
                let name = value.as_str().ok_or("expected a preset name")?;
                self.keymap = Keymap::preset(name)
                    .ok_or_else(|| format!("the {name} shortcuts are not built yet"))?;
            }
            _ => return Err(format!("{key} is not an editor core setting")),
        }
        Ok(())
    }
}
