//! Commands: every action a person, the palette, a shortcut or an agent can take.
//!
//! An [`EditorCommand`] says what it is, when it can run, and what it does through a
//! [`CommandCtx`]. The ctx writes through the [`TxStore`] and records each change as a patch with
//! its inverse; the [`CommandDispatcher`] then commits them as one transaction (EDSHELL-D1).
//! When a command fails, whatever it changed is put back.
//!
//! [`CommandSpec`] adds what the dispatcher needs to build a command from JSON arguments, so
//! the palette, the keymap and agents can run it by id.

use std::collections::BTreeMap;

use euc_agent_surface::{Grants, Permission};
use euc_reflect::{Patch, Value};
use serde_json::{json, Value as Json};

use crate::error::{CommandError, Disabled, EditorError};
use crate::ids::{Author, DocumentId, TxGroupId, TxId};
use crate::pie::Pie;
use crate::selection::{Selection, SelectionItem};
use crate::transaction::{apply_ops, TransactionManager, TxOp, TxStore, TxTarget, UndoOutcome};

/// Whether a command's changes can be undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undo {
    /// Its changes form one undo step.
    Tracked,
    /// It changes things that cannot be undone, or only undo history and selection.
    NotUndoable,
    /// It changes nothing.
    ReadOnly,
}

impl Undo {
    pub fn as_str(self) -> &'static str {
        match self {
            Undo::Tracked => "tracked",
            Undo::NotUndoable => "not_undoable",
            Undo::ReadOnly => "read_only",
        }
    }
}

/// One action. Object safe, so the dispatcher can hold any command.
pub trait EditorCommand: Send + 'static {
    /// `settings.set`, `edit.undo`.
    fn id(&self) -> &'static str;
    /// What the history and the palette call this run of it: "Set Frame rate cap".
    fn label(&self) -> String;
    /// Why it cannot run now. The text is the disabled control's tooltip.
    fn can_execute(&self, _ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        Ok(())
    }
    /// Does the work through `ctx`.
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError>;
    fn required_permission(&self) -> Permission {
        Permission::EditorDrive
    }
    /// Runs with the same key close together merge into one undo step (a drag).
    fn merge_key(&self) -> Option<u64> {
        None
    }
}

/// A command the dispatcher can build from its id and JSON arguments.
pub trait CommandSpec: EditorCommand + Sized {
    const ID: &'static str;
    fn info() -> CommandInfo;
    fn from_args(args: &Json) -> Result<Self, CommandError>;
}

/// What the palette, menus, keymaps and agents know about a command.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: String,
    /// One sentence on what it does, for people and agents.
    pub help: String,
    /// JSON Schema of the arguments; an object schema.
    pub args_schema: Json,
    pub permission: Permission,
    pub undo: Undo,
    /// Where its shortcuts apply, such as `viewport`; `None` is everywhere.
    pub context: Option<String>,
}

impl CommandInfo {
    /// A command without arguments that needs `editor.drive` and is undoable.
    pub fn new(id: &'static str, label: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            help: help.into(),
            args_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
            permission: Permission::EditorDrive,
            undo: Undo::Tracked,
            context: None,
        }
    }

    pub fn args(mut self, schema: Json) -> Self {
        self.args_schema = schema;
        self
    }

    pub fn undo(mut self, undo: Undo) -> Self {
        self.undo = undo;
        self
    }

    pub fn permission(mut self, permission: Permission) -> Self {
        self.permission = permission;
        self
    }

    /// True when it needs no arguments, so the palette and shortcuts can run it as it is.
    pub fn runs_bare(&self) -> bool {
        self.args_schema
            .get("required")
            .and_then(Json::as_array)
            .is_none_or(Vec::is_empty)
    }

    /// The command registry export entry: `{id, label, args_schema, permission, undo,
    /// keybindings, contexts}`.
    pub fn to_json(&self, keybindings: &[String]) -> Json {
        json!({
            "id": self.id,
            "label": self.label,
            "help": self.help,
            "args_schema": self.args_schema,
            "permission": self.permission.as_str(),
            "undo": self.undo.as_str(),
            "keybindings": keybindings,
            "contexts": self.context.iter().collect::<Vec<_>>(),
        })
    }
}

/// Something a command asks the host to do after it runs, such as resetting a layout. The
/// host decides; the core does not know about windows.
#[derive(Clone, Debug, PartialEq)]
pub struct HostRequest {
    pub kind: String,
    pub args: Json,
}

/// What a command reads and writes while it runs.
pub struct CommandCtx<'a> {
    store: &'a mut dyn TxStore,
    transactions: &'a mut TransactionManager,
    selection: &'a mut Selection,
    pie: &'a mut Pie,
    author: Author,
    document: DocumentId,
    label: Option<String>,
    ops: Vec<TxOp>,
    requests: Vec<HostRequest>,
    result: Json,
    undone: Option<UndoOutcome>,
}

impl<'a> CommandCtx<'a> {
    fn new(env: CommandEnv<'a>, author: &Author) -> Self {
        Self {
            store: env.store,
            transactions: env.transactions,
            selection: env.selection,
            pie: env.pie,
            author: author.clone(),
            document: env.document,
            label: None,
            ops: Vec::new(),
            requests: Vec::new(),
            result: Json::Null,
            undone: None,
        }
    }

    pub fn author(&self) -> &Author {
        &self.author
    }

    /// The document this command's changes belong to: the focused one unless it says.
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    pub fn set_document(&mut self, document: DocumentId) {
        self.document = document;
    }

    /// Names the undo step after what this run did: "Set Frame rate cap".
    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = Some(label.into());
    }

    pub fn selection(&self) -> &Selection {
        self.selection
    }

    pub fn transactions(&self) -> &TransactionManager {
        self.transactions
    }

    pub fn store(&self) -> &dyn TxStore {
        self.store
    }

    /// Play in the editor: the game it runs and its session.
    pub fn pie(&self) -> &Pie {
        self.pie
    }

    pub fn pie_mut(&mut self) -> &mut Pie {
        self.pie
    }

    pub fn read(&self, target: &TxTarget) -> Result<Value, CommandError> {
        Ok(self.store.read(target)?)
    }

    /// Writes `value` and records the change. Returns false when nothing changed. The store may
    /// keep a canonical form, so the change recorded is what it holds afterwards.
    pub fn set(&mut self, target: &TxTarget, value: Value) -> Result<bool, CommandError> {
        let before = self.store.read(target)?;
        self.store.write(target, value)?;
        let after = self.store.read(target)?;
        let forward = Patch::diff(&before, &after);
        if forward.is_empty() {
            return Ok(false);
        }
        self.ops.push(TxOp::Patch {
            target: target.clone(),
            inverse: Patch::diff(&after, &before),
            forward,
        });
        Ok(true)
    }

    /// Changes a target's value in place and records the change.
    pub fn patch(
        &mut self,
        target: &TxTarget,
        change: impl FnOnce(&mut Value) -> Result<(), CommandError>,
    ) -> Result<bool, CommandError> {
        let mut value = self.store.read(target)?;
        change(&mut value)?;
        self.set(target, value)
    }

    /// Applies a patch to a target and records the change.
    pub fn apply_patch(&mut self, target: &TxTarget, patch: &Patch) -> Result<bool, CommandError> {
        self.patch(target, |value| Ok(patch.apply(value)?))
    }

    pub fn spawn(&mut self, entities: Vec<u64>, snapshot: Value) -> Result<(), CommandError> {
        self.store.spawn(&entities, &snapshot)?;
        self.ops.push(TxOp::Spawn { entities, snapshot });
        Ok(())
    }

    pub fn despawn(&mut self, entities: Vec<u64>) -> Result<(), CommandError> {
        let snapshot = self.store.snapshot(&entities)?;
        self.store.despawn(&entities)?;
        self.ops.push(TxOp::Despawn { entities, snapshot });
        Ok(())
    }

    pub fn create_asset(&mut self, id: &str, content: Value) -> Result<(), CommandError> {
        self.store.create_asset(id, &content)?;
        self.ops.push(TxOp::AssetCreate {
            id: id.into(),
            content,
        });
        Ok(())
    }

    pub fn delete_asset(&mut self, id: &str) -> Result<(), CommandError> {
        let backup = self.store.read(&TxTarget::asset(id))?;
        self.store.delete_asset(id)?;
        self.ops.push(TxOp::AssetDelete {
            id: id.into(),
            backup,
        });
        Ok(())
    }

    pub fn rename_asset(&mut self, id: &str, from: &str, to: &str) -> Result<(), CommandError> {
        self.store.rename_asset(id, to)?;
        self.ops.push(TxOp::AssetRename {
            id: id.into(),
            from: from.into(),
            to: to.into(),
        });
        Ok(())
    }

    fn no_edits(&self, what: &str) -> Result<(), CommandError> {
        if self.ops.is_empty() {
            Ok(())
        } else {
            Err(CommandError::new(format!(
                "a command that changes values cannot also {what}"
            )))
        }
    }

    /// Takes back the author's last step in the document.
    pub fn undo(&mut self) -> Result<UndoOutcome, CommandError> {
        self.no_edits("undo")?;
        let outcome = self
            .transactions
            .undo(&self.document, self.author.id, self.store)?;
        self.undone = Some(outcome);
        Ok(outcome)
    }

    /// Applies the author's last undone step in the document again.
    pub fn redo(&mut self) -> Result<UndoOutcome, CommandError> {
        self.no_edits("redo")?;
        let outcome = self
            .transactions
            .redo(&self.document, self.author.id, self.store)?;
        self.undone = Some(outcome);
        Ok(outcome)
    }

    pub fn undo_group(&mut self, group: TxGroupId) -> Result<usize, CommandError> {
        self.no_edits("undo a group")?;
        Ok(self.transactions.undo_group(group, self.store)?)
    }

    pub fn accept(&mut self, group: TxGroupId) -> Result<usize, CommandError> {
        Ok(self.transactions.accept(group)?)
    }

    pub fn reject(&mut self, group: TxGroupId) -> Result<usize, CommandError> {
        self.no_edits("reject staged changes")?;
        Ok(self.transactions.reject(group, self.store)?)
    }

    /// Changes the selection. Selection changes are not undo steps.
    pub fn select(&mut self, items: Vec<SelectionItem>, primary: Option<SelectionItem>) -> bool {
        self.selection.set(items, primary)
    }

    pub fn select_add(&mut self, items: Vec<SelectionItem>) -> bool {
        self.selection.add(items)
    }

    pub fn select_toggle(&mut self, item: SelectionItem) -> bool {
        self.selection.toggle(item)
    }

    pub fn select_clear(&mut self) -> bool {
        self.selection.clear()
    }

    /// Asks the host to do something after the command, such as resetting a layout.
    pub fn request(&mut self, kind: impl Into<String>, args: Json) {
        self.requests.push(HostRequest {
            kind: kind.into(),
            args,
        });
    }

    /// What the command returns to an agent or a script.
    pub fn set_result(&mut self, result: Json) {
        self.result = result;
    }

    fn roll_back(&mut self) {
        if let Err(error) = apply_ops(self.store, &self.ops, false) {
            tracing::error!(target: "euc.editor.command", %error, "A failed command's changes could not all be put back");
        }
        self.ops.clear();
    }
}

/// Where a command runs: the store, the history, the selection and the focused document.
pub struct CommandEnv<'a> {
    pub store: &'a mut dyn TxStore,
    pub transactions: &'a mut TransactionManager,
    pub selection: &'a mut Selection,
    /// Play in the editor, which the `pie.*` commands drive.
    pub pie: &'a mut Pie,
    pub document: DocumentId,
    /// Holds the result for review, even when a person ran it.
    pub stage: bool,
    /// `editor.agent.require_review`: an agent's changes wait for review.
    pub review_agents: bool,
}

/// What running a command did.
#[derive(Clone, Debug, PartialEq)]
pub struct Invoked {
    pub id: &'static str,
    pub label: String,
    /// The transaction its changes went into, when it changed something.
    pub tx: Option<TxId>,
    pub staged: bool,
    /// What an undo or redo command did.
    pub undone: Option<UndoOutcome>,
    pub result: Json,
    pub requests: Vec<HostRequest>,
}

type Factory = Box<dyn Fn(&Json) -> Result<Box<dyn EditorCommand>, CommandError> + Send + Sync>;

struct Entry {
    info: CommandInfo,
    factory: Factory,
}

/// A palette match.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteHit {
    pub id: &'static str,
    pub label: String,
    pub help: String,
    /// Higher is better.
    pub score: i64,
    /// It needs arguments, so the palette cannot run it as it is.
    pub needs_args: bool,
}

/// Every registered command, and the one way to run them.
#[derive(Default)]
pub struct CommandDispatcher {
    entries: BTreeMap<&'static str, Entry>,
}

impl CommandDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<C: CommandSpec>(&mut self) -> Result<(), EditorError> {
        self.register_info(
            C::info(),
            Box::new(|args| Ok(Box::new(C::from_args(args)?) as Box<dyn EditorCommand>)),
        )
    }

    /// Registers a command by its info and a function that builds it from JSON arguments.
    pub fn register_info(
        &mut self,
        info: CommandInfo,
        factory: Factory,
    ) -> Result<(), EditorError> {
        if self.entries.contains_key(info.id) {
            return Err(EditorError::DuplicateCommand(info.id.into()));
        }
        self.entries.insert(info.id, Entry { info, factory });
        Ok(())
    }

    /// Every command, by id.
    pub fn list(&self) -> impl Iterator<Item = &CommandInfo> {
        self.entries.values().map(|entry| &entry.info)
    }

    pub fn info(&self, id: &str) -> Option<&CommandInfo> {
        self.entries.get(id).map(|entry| &entry.info)
    }

    /// Builds a command from its id and arguments, after checking them against its schema.
    pub fn build(&self, id: &str, args: &Json) -> Result<Box<dyn EditorCommand>, EditorError> {
        let entry = self
            .entries
            .get(id)
            .ok_or_else(|| EditorError::UnknownCommand(id.into()))?;
        let empty = json!({});
        let args = if args.is_null() { &empty } else { args };
        let bad = |reason: String| EditorError::Args {
            id: id.into(),
            reason,
        };
        euc_agent_surface::validate(&entry.info.args_schema, args)
            .map_err(|error| bad(error.to_string()))?;
        (entry.factory)(args).map_err(|error| bad(error.0))
    }

    /// Commands whose label or id match `query`, best first. Every letter of the query must
    /// appear in order; a match at the start of a word scores higher.
    pub fn search(&self, query: &str, limit: usize) -> Vec<PaletteHit> {
        let query = query.trim().to_lowercase();
        let mut hits: Vec<PaletteHit> = self
            .list()
            .filter_map(|info| {
                let score = fuzzy(&query, &info.label.to_lowercase())
                    .or_else(|| fuzzy(&query, info.id).map(|score| score - 20))?;
                Some(PaletteHit {
                    id: info.id,
                    label: info.label.clone(),
                    help: info.help.clone(),
                    score,
                    needs_args: !info.runs_bare(),
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
        hits.truncate(limit);
        hits
    }

    /// Runs a command: checks the permission and whether it can run, runs it, and commits its
    /// changes as one transaction. An agent's changes are staged for review when `env` says so.
    pub fn invoke(
        &self,
        command: &dyn EditorCommand,
        author: &Author,
        grants: &Grants,
        env: CommandEnv<'_>,
    ) -> Result<Invoked, EditorError> {
        let id = command.id();
        let permission = command.required_permission();
        if !grants.allows(permission) {
            return Err(EditorError::Permission {
                id: id.into(),
                permission,
            });
        }
        let stage = env.stage || (author.is_agent() && env.review_agents);
        let mut ctx = CommandCtx::new(env, author);
        command
            .can_execute(&ctx)
            .map_err(|disabled| EditorError::Disabled {
                id: id.into(),
                reason: disabled.0,
            })?;
        let undo = match command.execute(&mut ctx) {
            Ok(undo) => undo,
            Err(error) => {
                ctx.roll_back();
                tracing::warn!(target: "euc.editor.command", command = id, author = %author.name, %error, "A command failed and changed nothing");
                return Err(EditorError::Command {
                    id: id.into(),
                    reason: error.0,
                });
            }
        };
        if undo == Undo::ReadOnly && !ctx.ops.is_empty() {
            ctx.roll_back();
            return Err(EditorError::Command {
                id: id.into(),
                reason: "a read-only command changed something; its changes were put back".into(),
            });
        }
        let label = ctx.label.take().unwrap_or_else(|| command.label());
        let ops = std::mem::take(&mut ctx.ops);
        let CommandCtx {
            transactions,
            document,
            requests,
            result,
            undone,
            ..
        } = ctx;
        let staged = stage && undo == Undo::Tracked && !ops.is_empty();
        let tx = if ops.is_empty() {
            None
        } else {
            let mut builder = transactions.begin(label.clone(), author.clone(), document);
            builder.extend(ops);
            builder = match undo {
                Undo::Tracked if staged => builder.staged(),
                Undo::Tracked => match command.merge_key() {
                    Some(key) => builder.merge_key(key),
                    None => builder,
                },
                _ => builder.permanent(),
            };
            Some(builder.commit()?)
        };
        tracing::info!(
            target: "euc.editor.command",
            command = id,
            author = %author.name,
            tx = tx.map(|tx| tx.0),
            staged,
            "{label}"
        );
        Ok(Invoked {
            id,
            label,
            tx,
            staged,
            undone,
            result,
            requests,
        })
    }

    /// Builds a command from its id and arguments and runs it.
    pub fn invoke_by_id(
        &self,
        id: &str,
        args: &Json,
        author: &Author,
        grants: &Grants,
        env: CommandEnv<'_>,
    ) -> Result<Invoked, EditorError> {
        let command = self.build(id, args)?;
        self.invoke(command.as_ref(), author, grants, env)
    }

    /// The registry export served to the palette and to agents.
    pub fn export(&self, chords: impl Fn(&str) -> Vec<String>) -> Json {
        Json::Array(
            self.list()
                .map(|info| info.to_json(&chords(info.id)))
                .collect(),
        )
    }
}

/// A subsequence match of `query` in `text`, scored: earlier, tighter and word-start matches
/// score higher. `None` when some letter is missing.
fn fuzzy(query: &str, text: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    if let Some(at) = text.find(query) {
        let word_start = at == 0 || !text.as_bytes()[at - 1].is_ascii_alphanumeric();
        return Some(1000 - at as i64 + if word_start { 200 } else { 0 });
    }
    let mut score = 500;
    let mut last: Option<usize> = None;
    let mut chars = text.char_indices();
    for wanted in query.chars() {
        let (at, _) = chars.by_ref().find(|(_, c)| *c == wanted)?;
        if let Some(last) = last {
            score -= (at - last - 1) as i64;
        }
        last = Some(at);
    }
    Some(score)
}

/// Built-in commands every editor has.
pub mod builtin {
    use super::*;

    fn document_arg(args: &Json) -> Option<DocumentId> {
        args.get("document")
            .and_then(Json::as_str)
            .map(DocumentId::new)
    }

    fn document_schema() -> Json {
        json!({
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "The document; the focused one when left out."}
            },
            "additionalProperties": false
        })
    }

    /// `edit.undo`: takes back the author's last step in the document.
    pub struct UndoCommand {
        pub document: Option<DocumentId>,
    }

    impl EditorCommand for UndoCommand {
        fn id(&self) -> &'static str {
            Self::ID
        }
        fn label(&self) -> String {
            "Undo".into()
        }
        fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
            let document = self.document.as_ref().unwrap_or(ctx.document());
            match ctx.transactions().next_undo(document, ctx.author().id) {
                Some(_) => Ok(()),
                None => Err(Disabled::new(format!("Nothing to undo in {document}."))),
            }
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            if let Some(document) = &self.document {
                ctx.set_document(document.clone());
            }
            let outcome = ctx.undo()?;
            ctx.set_result(outcome_json(outcome));
            Ok(Undo::NotUndoable)
        }
    }

    impl CommandSpec for UndoCommand {
        const ID: &'static str = "edit.undo";
        fn info() -> CommandInfo {
            CommandInfo::new(
                Self::ID,
                "Undo",
                "Takes back your last change in the focused document. Never someone else's.",
            )
            .args(document_schema())
            .undo(Undo::NotUndoable)
        }
        fn from_args(args: &Json) -> Result<Self, CommandError> {
            Ok(Self {
                document: document_arg(args),
            })
        }
    }

    /// `edit.redo`: applies the author's last undone step again.
    pub struct RedoCommand {
        pub document: Option<DocumentId>,
    }

    impl EditorCommand for RedoCommand {
        fn id(&self) -> &'static str {
            Self::ID
        }
        fn label(&self) -> String {
            "Redo".into()
        }
        fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
            let document = self.document.as_ref().unwrap_or(ctx.document());
            match ctx.transactions().next_redo(document, ctx.author().id) {
                Some(_) => Ok(()),
                None => Err(Disabled::new(format!("Nothing to redo in {document}."))),
            }
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            if let Some(document) = &self.document {
                ctx.set_document(document.clone());
            }
            let outcome = ctx.redo()?;
            ctx.set_result(outcome_json(outcome));
            Ok(Undo::NotUndoable)
        }
    }

    impl CommandSpec for RedoCommand {
        const ID: &'static str = "edit.redo";
        fn info() -> CommandInfo {
            CommandInfo::new(
                Self::ID,
                "Redo",
                "Applies your last undone change in the focused document again.",
            )
            .args(document_schema())
            .undo(Undo::NotUndoable)
        }
        fn from_args(args: &Json) -> Result<Self, CommandError> {
            Ok(Self {
                document: document_arg(args),
            })
        }
    }

    fn outcome_json(outcome: UndoOutcome) -> Json {
        match outcome {
            UndoOutcome::Applied(tx) => json!({"tx_ids": [tx.0]}),
            UndoOutcome::Replaced { original, new } => {
                json!({"tx_ids": [new.0], "replaced": original.0})
            }
        }
    }

    /// `edit.undo_group`: takes back everything an agent run (or another group) did.
    pub struct UndoGroup {
        pub group: TxGroupId,
    }

    impl EditorCommand for UndoGroup {
        fn id(&self) -> &'static str {
            Self::ID
        }
        fn label(&self) -> String {
            format!("Undo {}", self.group)
        }
        fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
            group_owner_check(ctx, self.group)
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            let count = ctx.undo_group(self.group)?;
            ctx.set_result(json!({"undone": count}));
            Ok(Undo::NotUndoable)
        }
    }

    /// An agent may only take back its own groups; a person may take back any.
    fn group_owner_check(ctx: &CommandCtx<'_>, group: TxGroupId) -> Result<(), Disabled> {
        let author = ctx
            .transactions()
            .history(&Default::default())
            .into_iter()
            .find(|tx| tx.group == Some(group))
            .map(|tx| tx.author);
        match author {
            None => Err(Disabled::new(format!("There is no {group}."))),
            Some(owner) if ctx.author().is_agent() && owner.id != ctx.author().id => {
                Err(Disabled::new(format!(
                    "{group} belongs to {}. An agent can only undo its own work.",
                    owner.name
                )))
            }
            Some(_) => Ok(()),
        }
    }

    fn group_schema() -> Json {
        json!({
            "type": "object",
            "properties": {"group": {"type": "integer", "minimum": 1}},
            "required": ["group"],
            "additionalProperties": false
        })
    }

    fn group_arg(args: &Json) -> Result<TxGroupId, CommandError> {
        euc_agent_surface::Args(args)
            .u64("group")
            .map(TxGroupId)
            .ok_or_else(|| CommandError::new("group must be a whole number"))
    }

    impl CommandSpec for UndoGroup {
        const ID: &'static str = "edit.undo_group";
        fn info() -> CommandInfo {
            CommandInfo::new(
                Self::ID,
                "Undo a whole group",
                "Takes back every change in a group, such as everything one agent run did.",
            )
            .args(group_schema())
            .undo(Undo::NotUndoable)
        }
        fn from_args(args: &Json) -> Result<Self, CommandError> {
            Ok(Self {
                group: group_arg(args)?,
            })
        }
    }

    /// `stage.accept` and `stage.reject`: a person's review of staged changes.
    pub struct Review {
        pub group: TxGroupId,
        pub accept: bool,
    }

    impl EditorCommand for Review {
        fn id(&self) -> &'static str {
            if self.accept {
                ACCEPT
            } else {
                REJECT
            }
        }
        fn label(&self) -> String {
            format!(
                "{} {}",
                if self.accept { "Accept" } else { "Reject" },
                self.group
            )
        }
        fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
            if ctx.author().is_agent() {
                return Err(Disabled::new("Only a person reviews staged changes."));
            }
            if ctx
                .transactions()
                .staged_groups()
                .iter()
                .any(|g| g.group == self.group)
            {
                Ok(())
            } else {
                Err(Disabled::new(format!(
                    "Nothing in {} waits for review.",
                    self.group
                )))
            }
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            let count = if self.accept {
                ctx.accept(self.group)?
            } else {
                ctx.reject(self.group)?
            };
            ctx.set_result(json!({"transactions": count}));
            Ok(Undo::NotUndoable)
        }
    }

    pub const ACCEPT: &str = "stage.accept";
    pub const REJECT: &str = "stage.reject";

    fn review_info(accept: bool) -> CommandInfo {
        let (id, label, help) = if accept {
            (
                ACCEPT,
                "Accept staged changes",
                "Keeps a staged group of changes: they join their author's undo history.",
            )
        } else {
            (
                REJECT,
                "Reject staged changes",
                "Takes back a staged group of changes.",
            )
        };
        CommandInfo::new(id, label, help)
            .args(group_schema())
            .undo(Undo::NotUndoable)
    }

    /// `selection.set`, `selection.add`, `selection.toggle` and `selection.clear`.
    pub struct Select {
        pub mode: SelectMode,
        pub items: Vec<SelectionItem>,
        pub primary: Option<SelectionItem>,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SelectMode {
        Set,
        Add,
        Toggle,
        Clear,
    }

    impl SelectMode {
        fn id(self) -> &'static str {
            match self {
                SelectMode::Set => "selection.set",
                SelectMode::Add => "selection.add",
                SelectMode::Toggle => "selection.toggle",
                SelectMode::Clear => "selection.clear",
            }
        }
    }

    impl EditorCommand for Select {
        fn id(&self) -> &'static str {
            self.mode.id()
        }
        fn label(&self) -> String {
            match self.mode {
                SelectMode::Clear => "Clear the selection".into(),
                _ => "Select".into(),
            }
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            let changed = match self.mode {
                SelectMode::Set => ctx.select(self.items.clone(), self.primary.clone()),
                SelectMode::Add => ctx.select_add(self.items.clone()),
                SelectMode::Toggle => match self.items.first() {
                    Some(item) => ctx.select_toggle(item.clone()),
                    None => false,
                },
                SelectMode::Clear => ctx.select_clear(),
            };
            ctx.set_result(json!({"ok": true, "changed": changed}));
            Ok(Undo::NotUndoable)
        }
    }

    fn select_info(mode: SelectMode) -> CommandInfo {
        let items = json!({"type": "array", "items": {"type": "object"}});
        let (label, help, schema) = match mode {
            SelectMode::Set => (
                "Select",
                "Replaces the selection. Items are tagged objects such as {\"kind\": \"asset\", \"path\": \"props/rock.glb\"}.",
                json!({"type": "object", "properties": {"items": items, "primary": {"type": "object"}}, "required": ["items"], "additionalProperties": false}),
            ),
            SelectMode::Add => (
                "Add to the selection",
                "Adds items to the selection.",
                json!({"type": "object", "properties": {"items": items}, "required": ["items"], "additionalProperties": false}),
            ),
            SelectMode::Toggle => (
                "Toggle in the selection",
                "Adds an item, or removes it when it is already selected.",
                json!({"type": "object", "properties": {"item": {"type": "object"}}, "required": ["item"], "additionalProperties": false}),
            ),
            SelectMode::Clear => (
                "Clear the selection",
                "Selects nothing.",
                json!({"type": "object", "properties": {}, "additionalProperties": false}),
            ),
        };
        CommandInfo::new(mode.id(), label, help)
            .args(schema)
            .undo(Undo::NotUndoable)
    }

    fn select_from_args(mode: SelectMode, args: &Json) -> Result<Select, CommandError> {
        let parse = |json: &Json| {
            serde_json::from_value::<SelectionItem>(json.clone())
                .map_err(|error| CommandError::new(format!("not a selection item: {error}")))
        };
        let items = match mode {
            SelectMode::Toggle => vec![parse(args.get("item").unwrap_or(&Json::Null))?],
            SelectMode::Clear => Vec::new(),
            _ => args
                .get("items")
                .and_then(Json::as_array)
                .map(|items| items.iter().map(parse).collect::<Result<Vec<_>, _>>())
                .transpose()?
                .unwrap_or_default(),
        };
        let primary = args
            .get("primary")
            .filter(|p| !p.is_null())
            .map(parse)
            .transpose()?;
        Ok(Select {
            mode,
            items,
            primary,
        })
    }

    /// `inspector.set`: writes one value at a path to every target, in one transaction. The
    /// store rejects a value outside the field's rules with a reason.
    pub struct InspectorSet {
        pub targets: Vec<TxTarget>,
        pub path: euc_reflect::Path,
        pub value: Json,
        pub label: Option<String>,
        /// Part of a drag: runs close together become one undo step.
        pub merge: bool,
    }

    impl EditorCommand for InspectorSet {
        fn id(&self) -> &'static str {
            Self::ID
        }
        fn label(&self) -> String {
            self.label
                .clone()
                .unwrap_or_else(|| match self.targets.as_slice() {
                    [one] => format!("Set {one}"),
                    many => format!("Set {} values", many.len()),
                })
        }
        fn can_execute(&self, _ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
            if self.targets.is_empty() {
                return Err(Disabled::new("Nothing is selected."));
            }
            Ok(())
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            for target in &self.targets {
                let current = ctx.read(target)?;
                let like = self.path.get(&current);
                if like.is_none() && !self.path.is_root() {
                    return Err(CommandError::new(format!(
                        "{target} has no field {}",
                        self.path
                    )));
                }
                let value = crate::inspect::value_from_json(&self.value, like)
                    .map_err(CommandError::new)?;
                let path = self.path.clone();
                ctx.patch(target, move |whole| {
                    match path.get_mut(whole) {
                        Some(slot) => *slot = value,
                        None => *whole = value,
                    }
                    Ok(())
                })
                .map_err(|error| CommandError::new(format!("{target}: {error}")))?;
            }
            Ok(Undo::Tracked)
        }
        fn merge_key(&self) -> Option<u64> {
            self.merge.then(|| {
                let text = format!("{:?}{}", self.targets, self.path);
                text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                })
            })
        }
    }

    impl CommandSpec for InspectorSet {
        const ID: &'static str = "inspector.set";
        fn info() -> CommandInfo {
            CommandInfo::new(
                Self::ID,
                "Set a value",
                "Writes one value at a path (\"/\" for the whole value) to every target, in one undo step.",
            )
            .args(json!({
                "type": "object",
                "properties": {
                    "targets": {"type": "array", "minItems": 1, "items": {"type": "object"}},
                    "path": {"type": "string"},
                    "value": {},
                    "label": {"type": "string"},
                    "merge": {"type": "boolean"}
                },
                "required": ["targets", "path", "value"],
                "additionalProperties": false
            }))
        }
        fn from_args(args: &Json) -> Result<Self, CommandError> {
            let targets = serde_json::from_value::<Vec<TxTarget>>(
                args.get("targets").cloned().unwrap_or(Json::Null),
            )
            .map_err(|error| CommandError::new(format!("targets: {error}")))?;
            let path =
                euc_reflect::Path::parse(args.get("path").and_then(Json::as_str).unwrap_or("/"))?;
            Ok(Self {
                targets,
                path,
                value: args.get("value").cloned().unwrap_or(Json::Null),
                label: args.get("label").and_then(Json::as_str).map(str::to_string),
                merge: args.get("merge").and_then(Json::as_bool).unwrap_or(false),
            })
        }
    }

    /// Registers every built-in command.
    pub fn register(dispatcher: &mut CommandDispatcher) -> Result<(), EditorError> {
        dispatcher.register::<UndoCommand>()?;
        dispatcher.register::<RedoCommand>()?;
        dispatcher.register::<UndoGroup>()?;
        dispatcher.register::<InspectorSet>()?;
        for accept in [true, false] {
            dispatcher.register_info(
                review_info(accept),
                Box::new(move |args| {
                    Ok(Box::new(Review {
                        group: group_arg(args)?,
                        accept,
                    }) as Box<dyn EditorCommand>)
                }),
            )?;
        }
        for mode in [
            SelectMode::Set,
            SelectMode::Add,
            SelectMode::Toggle,
            SelectMode::Clear,
        ] {
            dispatcher.register_info(
                select_info(mode),
                Box::new(move |args| {
                    Ok(Box::new(select_from_args(mode, args)?) as Box<dyn EditorCommand>)
                }),
            )?;
        }
        Ok(())
    }
}
