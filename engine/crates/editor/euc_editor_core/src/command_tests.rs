//! Dispatcher tests: permissions, disabled commands, rollback, multi-edit, staging, the
//! palette search and plugins.

use euc_agent_surface::{Grants, Permission};
use euc_reflect::Value;
use serde_json::{json, Value as Json};

use crate::command::{CommandCtx, CommandInfo, CommandSpec, EditorCommand, Undo};
use crate::panel::{DockArea, EditorPlugin, EditorRegistry, Panel, PanelCtx, PanelDesc};
use crate::{
    Author, CommandError, DocumentId, EditorCore, EditorError, MemoryStore, SelectionItem, TxState,
    TxStore, TxTarget,
};

fn fps() -> TxTarget {
    TxTarget::setting("editor.max_fps", None)
}

fn vsync() -> TxTarget {
    TxTarget::setting("render.vsync_hz", None)
}

fn store() -> MemoryStore {
    MemoryStore::new()
        .with(fps(), Value::I64(144))
        .with(vsync(), Value::I64(60))
}

fn doc() -> DocumentId {
    DocumentId::new("settings")
}

fn set(
    core: &mut EditorCore,
    store: &mut MemoryStore,
    who: &Author,
    targets: Json,
    value: Json,
) -> Result<crate::Invoked, EditorError> {
    core.invoke_by_id(
        "inspector.set",
        &json!({"targets": targets, "path": "/", "value": value}),
        who,
        &Grants::all(),
        store,
        doc(),
        false,
    )
}

#[test]
fn a_multi_edit_is_one_transaction_and_one_undo() {
    let mut core = EditorCore::new();
    let mut store = store();
    let me = Author::local("Sam");
    let both = json!([{"kind": "setting", "key": "editor.max_fps"}, {"kind": "setting", "key": "render.vsync_hz"}]);
    let invoked = set(&mut core, &mut store, &me, both, json!(90)).unwrap();
    let tx = core.transactions.get(invoked.tx.unwrap()).unwrap();
    assert_eq!(tx.ops.len(), 2);
    assert_eq!(tx.label, "Set 2 values");
    assert_eq!(store.read(&vsync()).unwrap(), Value::I64(90));
    core.invoke_by_id(
        "edit.undo",
        &json!({}),
        &me,
        &Grants::all(),
        &mut store,
        doc(),
        false,
    )
    .unwrap();
    assert_eq!(store, self::store());
}

#[test]
fn a_failing_command_puts_back_what_it_changed() {
    struct HalfDone;
    impl EditorCommand for HalfDone {
        fn id(&self) -> &'static str {
            "test.half_done"
        }
        fn label(&self) -> String {
            "Half done".into()
        }
        fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
            ctx.set(&fps(), Value::I64(30))?;
            Err(CommandError::new("the disk is full"))
        }
    }
    let mut core = EditorCore::new();
    let mut store = store();
    let result = core.invoke(
        &HalfDone,
        &Author::local(""),
        &Grants::all(),
        &mut store,
        doc(),
        false,
    );
    assert_eq!(
        result,
        Err(EditorError::Command {
            id: "test.half_done".into(),
            reason: "the disk is full".into()
        })
    );
    assert_eq!(store, self::store());
    assert!(core.transactions.history(&Default::default()).is_empty());
}

#[test]
fn permissions_and_disabled_reasons_are_checked_first() {
    let mut core = EditorCore::new();
    let mut store = store();
    let me = Author::local("Sam");
    let denied = core.invoke_by_id(
        "edit.undo",
        &json!({}),
        &me,
        &Grants::read_only(),
        &mut store,
        doc(),
        false,
    );
    assert_eq!(
        denied,
        Err(EditorError::Permission {
            id: "edit.undo".into(),
            permission: Permission::EditorDrive
        })
    );
    let disabled = core.invoke_by_id(
        "edit.undo",
        &json!({}),
        &me,
        &Grants::all(),
        &mut store,
        doc(),
        false,
    );
    assert_eq!(
        disabled,
        Err(EditorError::Disabled {
            id: "edit.undo".into(),
            reason: "Nothing to undo in settings.".into()
        })
    );
    let bad_args = core.invoke_by_id(
        "inspector.set",
        &json!({"path": 3}),
        &me,
        &Grants::all(),
        &mut store,
        doc(),
        false,
    );
    assert!(
        matches!(bad_args, Err(EditorError::Args { .. })),
        "{bad_args:?}"
    );
    assert!(matches!(
        core.invoke_by_id(
            "edit.fly",
            &json!({}),
            &me,
            &Grants::all(),
            &mut store,
            doc(),
            false
        ),
        Err(EditorError::UnknownCommand(_))
    ));
}

#[test]
fn agent_changes_are_staged_and_grouped_by_run() {
    let mut core = EditorCore::new();
    let mut store = store();
    let agent = Author::agent("claude-code", Some("perf-2".into()));
    let one = set(
        &mut core,
        &mut store,
        &agent,
        json!([{"kind": "setting", "key": "editor.max_fps"}]),
        json!(60),
    )
    .unwrap();
    let two = set(
        &mut core,
        &mut store,
        &agent,
        json!([{"kind": "setting", "key": "render.vsync_hz"}]),
        json!(120),
    )
    .unwrap();
    assert!(one.staged && two.staged);
    let group = core.transactions.get(one.tx.unwrap()).unwrap().group;
    assert_eq!(group, core.transactions.get(two.tx.unwrap()).unwrap().group);
    // With review off, an agent's change is an ordinary step.
    core.review_agents = false;
    let three = set(
        &mut core,
        &mut store,
        &agent,
        json!([{"kind": "setting", "key": "editor.max_fps"}]),
        json!(75),
    )
    .unwrap();
    assert!(!three.staged);
    assert_eq!(
        core.transactions.get(three.tx.unwrap()).unwrap().state,
        TxState::Done
    );
    // A person accepts the staged run.
    let me = Author::local("Sam");
    let accepted = core
        .invoke_by_id(
            "stage.accept",
            &json!({"group": group.unwrap().0}),
            &me,
            &Grants::all(),
            &mut store,
            doc(),
            false,
        )
        .unwrap();
    assert_eq!(accepted.result["transactions"], 2);
}

#[test]
fn inspector_drags_merge_and_selection_commands_are_not_undo_steps() {
    let mut core = EditorCore::new();
    let mut store = store();
    let me = Author::local("Sam");
    for value in [100, 110, 120] {
        core.invoke_by_id(
            "inspector.set",
            &json!({"targets": [{"kind": "setting", "key": "editor.max_fps"}], "path": "/", "value": value, "merge": true, "label": "Set Frame rate cap"}),
            &me,
            &Grants::all(),
            &mut store,
            doc(),
            false,
        )
        .unwrap();
    }
    let history = core.transactions.history(&Default::default());
    assert_eq!(history.len(), 1, "one step for the drag");
    assert_eq!(history[0].label, "Set Frame rate cap");
    assert_eq!(history[0].merged, 2);
    let selected = core
        .invoke_by_id(
            "selection.set",
            &json!({"items": [{"kind": "setting", "key": "editor.max_fps"}]}),
            &me,
            &Grants::all(),
            &mut store,
            doc(),
            false,
        )
        .unwrap();
    assert!(selected.tx.is_none());
    assert_eq!(
        core.selection().primary(),
        Some(&SelectionItem::setting("editor.max_fps", None))
    );
    assert_eq!(core.selection().generation(), 1);
}

#[test]
fn the_palette_finds_commands_by_label_and_id() {
    let core = EditorCore::new();
    let hits = core.dispatcher.search("undo", 10);
    assert_eq!(hits[0].id, "edit.undo");
    assert!(!hits[0].needs_args);
    assert!(hits
        .iter()
        .any(|hit| hit.id == "edit.undo_group" && hit.needs_args));
    let hits = core.dispatcher.search("selclr", 10);
    assert_eq!(hits.first().map(|hit| hit.id), Some("selection.clear"));
    assert!(core.dispatcher.search("zzzz", 10).is_empty());
}

#[derive(Default)]
struct LightingPanel {
    drawn: u32,
}

impl Panel for LightingPanel {
    fn ui(&mut self, ctx: &mut PanelCtx<'_>) {
        self.drawn += 1;
        if let Some(text) = ctx.toolkit::<String>() {
            text.push_str("lighting");
        }
        ctx.invoke(SetTimeOfDay { hours: 18.0 });
    }
}

struct SetTimeOfDay {
    hours: f64,
}

impl EditorCommand for SetTimeOfDay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Set the time of day to {}", self.hours)
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        ctx.set(
            &TxTarget::setting("lighting.hours", None),
            Value::F64(self.hours),
        )?;
        Ok(Undo::Tracked)
    }
}

impl CommandSpec for SetTimeOfDay {
    const ID: &'static str = "lighting.set_time_of_day";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Set the time of day", "Moves the sun.").args(json!({
            "type": "object",
            "properties": {"hours": {"type": "number", "minimum": 0, "maximum": 24}},
            "required": ["hours"],
            "additionalProperties": false
        }))
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            hours: args["hours"].as_f64().unwrap_or_default(),
        })
    }
}

struct Lighting;

impl EditorPlugin for Lighting {
    fn name(&self) -> &'static str {
        "lighting"
    }
    fn build(&self, registry: &mut EditorRegistry) {
        registry
            .command::<SetTimeOfDay>()
            .panel::<LightingPanel>(PanelDesc::new(
                "lighting.panel",
                "Lighting",
                DockArea::Right,
            ));
    }
}

#[test]
fn a_plugin_adds_a_panel_and_a_command_without_a_toolkit() {
    let mut core = EditorCore::new();
    core.add_plugin(&Lighting).unwrap();
    assert_eq!(
        core.add_plugin(&Lighting),
        Err(EditorError::DuplicatePlugin("lighting".into()))
    );
    assert_eq!(
        core.panels.desc("lighting.panel").unwrap().title,
        "Lighting"
    );

    let mut panel = core.panels.open("lighting.panel").unwrap();
    let mut surface = String::new();
    let theme = crate::Theme::default();
    let selection = core.selection().clone();
    let mut ctx = PanelCtx::new(&mut surface, &selection, &theme);
    panel.ui(&mut ctx);
    let requested = ctx.take_requested();
    assert_eq!(surface, "lighting");
    assert_eq!(requested.len(), 1);

    let mut store = MemoryStore::new();
    let me = Author::local("Sam");
    for request in requested {
        if let crate::Requested::Command(command) = request {
            core.invoke(
                command.as_ref(),
                &me,
                &Grants::all(),
                &mut store,
                doc(),
                false,
            )
            .unwrap();
        }
    }
    assert_eq!(
        store
            .read(&TxTarget::setting("lighting.hours", None))
            .unwrap(),
        Value::F64(18.0)
    );
    let out_of_range = core.invoke_by_id(
        "lighting.set_time_of_day",
        &json!({"hours": 30}),
        &me,
        &Grants::all(),
        &mut store,
        doc(),
        false,
    );
    assert!(matches!(out_of_range, Err(EditorError::Args { .. })));
    let export = core.export_commands();
    assert!(export
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "lighting.set_time_of_day"));
}

#[test]
fn core_settings_apply_and_unbuilt_keymaps_are_refused() {
    use euc_reflect::settings::SettingValue;
    let mut core = EditorCore::new();
    core.apply_setting(crate::MERGE_WINDOW_SETTING, &SettingValue::Int(250))
        .unwrap();
    assert_eq!(core.transactions.merge_window_ms(), 250);
    core.apply_setting(crate::UNDO_BUDGET_SETTING, &SettingValue::Int(64))
        .unwrap();
    core.apply_setting(crate::KEYMAP_SETTING, &SettingValue::Text("default".into()))
        .unwrap();
    assert!(core
        .apply_setting(crate::KEYMAP_SETTING, &SettingValue::Text("blender".into()))
        .is_err());
    assert!(core
        .apply_setting("editor.theme", &SettingValue::Text("dark".into()))
        .is_err());
}
