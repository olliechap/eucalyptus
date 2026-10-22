//! The Eucalyptus studio: one window where people direct agents, review their work, and look
//! at the game and the engine.
//!
//! Agents (Claude Code, Codex CLI and others) work through the engine's MCP server. The studio
//! reads the same project files they write: the task board in `.eucalyptus/tasks/`, the tool
//! audit log in `.eucalyptus/audit.jsonl`, the module specs, the assets, and `git`. It never
//! runs a model. `docs/studio.md` is the guide.
//!
//! The window, the GPU and the event loop live in the binary (`src/app.rs`). This library holds
//! the state and the egui drawing, so tests run without a GPU.

#![forbid(unsafe_code)]

mod collab;
mod dock;
mod editing;
mod git;
mod goldens;
mod icons;
mod pages;
mod panels;
mod people;
mod play;
mod project;
mod resizable;
mod serve;
mod shell;
mod studio;
mod theme;
mod viewport;
mod widgets;

pub use people::People;
pub use project::{find_project_root, Project};
pub use studio::{Command, Page, ProjectPrefs, Settings, Studio, ThemeChoice};
pub use theme::Palette;

/// The studio window: title and logical size.
pub fn studio_window(project: &str) -> euc_platform::WindowDesc {
    euc_platform::WindowDesc {
        title: format!("{project} · Eucalyptus"),
        width: 1440,
        height: 900,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws every page for a few frames without a GPU, in both themes.
    #[test]
    fn every_page_draws() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let frame = |studio: &mut Studio| {
            // A test has no GPU to take the textures, so drop them on purpose.
            ctx.run_ui(input(), |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            for page in Page::MAIN.into_iter().chain([Page::Settings]) {
                studio.page = page;
                frame(&mut studio);
                frame(&mut studio);
            }
        }
        studio.finder.open = true;
        frame(&mut studio);
    }

    /// Keyboard flows: open the finder, run an action from it, close it with Escape.
    #[test]
    fn the_finder_runs_actions_from_the_keyboard() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let frame = |studio: &mut Studio, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        frame(
            &mut studio,
            vec![key(egui::Key::K, egui::Modifiers::COMMAND)],
        );
        assert!(studio.finder.open);
        frame(&mut studio, vec![egui::Event::Text("Engine".into())]);
        frame(
            &mut studio,
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert!(!studio.finder.open);
        assert_eq!(studio.page, Page::Engine);

        frame(
            &mut studio,
            vec![key(egui::Key::K, egui::Modifiers::COMMAND)],
        );
        frame(&mut studio, vec![egui::Event::Text("box".into())]);
        frame(
            &mut studio,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!studio.finder.open, "Escape closes the finder");
        assert_eq!(studio.page, Page::Engine);
    }

    fn test_frame(ctx: &egui::Context, studio: &mut Studio, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| studio.show(ui))
            .textures_delta
            .clear();
    }

    /// A studio setting edit is a command: it undoes and redoes, by call and by `Ctrl Z`, and
    /// the edit history lists it with its author. Tests touch studio settings only, so nothing
    /// is written to the project.
    #[test]
    fn studio_setting_edits_undo_and_redo() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let before = studio.settings.scale;
        studio
            .edit(
                None,
                "settings.set",
                serde_json::json!({"key": "editor.ui_scale", "value": 1.25}),
            )
            .unwrap();
        assert_eq!(studio.settings.scale, 1.25);
        let error = studio
            .edit(
                None,
                "settings.set",
                serde_json::json!({"key": "editor.ui_scale", "value": 9.0}),
            )
            .unwrap_err();
        assert!(!error.to_string().is_empty());
        assert_eq!(
            studio.settings.scale, 1.25,
            "a bad value is rejected, not clamped"
        );

        studio
            .edit(None, "edit.undo", serde_json::json!({}))
            .unwrap();
        assert_eq!(studio.settings.scale, before);
        studio
            .edit(None, "edit.redo", serde_json::json!({}))
            .unwrap();
        assert_eq!(studio.settings.scale, 1.25);

        let key = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        test_frame(&ctx, &mut studio, vec![key]);
        assert_eq!(studio.settings.scale, before, "Ctrl Z undoes");
        let history = studio
            .editing
            .core
            .transactions
            .history(&euc_editor_core::HistoryFilter::default());
        assert!(history.iter().any(|tx| tx.author.name == studio.person()));
    }

    /// The inspector edits several settings of one kind in one undo step and refuses a value
    /// outside their range for all of them.
    #[test]
    fn the_inspector_edits_several_settings_in_one_step() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let targets = serde_json::json!([
            {"kind": "setting", "key": "editor.tx_merge_window_ms"},
            {"kind": "setting", "key": "editor.undo_budget_mb"},
        ]);
        studio
            .edit(
                None,
                "inspector.set",
                serde_json::json!({"targets": targets, "path": "/", "value": 1000}),
            )
            .unwrap();
        assert_eq!(studio.settings.merge_window_ms, 1000);
        assert_eq!(studio.settings.undo_budget_mb, 1000);
        assert!(studio
            .edit(
                None,
                "inspector.set",
                serde_json::json!({"targets": targets, "path": "/", "value": 50}),
            )
            .is_err());
        assert_eq!(
            studio.settings.merge_window_ms, 1000,
            "nothing half applied"
        );
        studio
            .edit(None, "edit.undo", serde_json::json!({}))
            .unwrap();
        assert_eq!(
            studio.settings.merge_window_ms,
            euc_editor_core::DEFAULT_MERGE_WINDOW_MS
        );
        assert_eq!(
            studio.settings.undo_budget_mb,
            euc_editor_core::DEFAULT_UNDO_BUDGET_MB
        );
    }

    /// The docked World page draws with a settings selection, an asset selection, every panel
    /// focused in turn and a panel no plugin provides; Reset layout brings back the default.
    #[test]
    fn the_docked_world_page_draws_and_resets() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = Page::World;
        tracing::warn!(target: "euc.editor", "A test warning for the output log");
        studio
            .edit(
                None,
                "selection.set",
                serde_json::json!({"items": [
                    {"kind": "setting", "key": "editor.tx_merge_window_ms"},
                    {"kind": "setting", "key": "editor.undo_budget_mb"},
                ]}),
            )
            .unwrap();
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            for panel in ["core.log", "core.history", "core.cvars", "core.content"] {
                dock::focus(&mut studio, "world", panel);
                test_frame(&ctx, &mut studio, Vec::new());
                test_frame(&ctx, &mut studio, Vec::new());
            }
        }
        if let Some(asset) = studio.project.assets.first().map(|a| a.path.clone()) {
            studio
                .edit(
                    None,
                    "selection.set",
                    serde_json::json!({"items": [{"kind": "asset", "path": asset}]}),
                )
                .unwrap();
            test_frame(&ctx, &mut studio, Vec::new());
        }

        let layout = studio.settings.layouts.get("world").cloned();
        let mut odd = dock::default_layout("world").unwrap();
        odd = odd.with_panel(euc_editor_core::PanelId::new("plugin.gone"), None);
        studio.settings.layouts.insert("world".into(), odd);
        studio.docks = Default::default();
        test_frame(&ctx, &mut studio, Vec::new());
        studio
            .edit(None, "layout.reset", serde_json::json!({"page": "world"}))
            .unwrap();
        test_frame(&ctx, &mut studio, Vec::new());
        assert!(!studio
            .settings
            .layouts
            .get("world")
            .is_some_and(|l| l.contains("plugin.gone")));
        let _ = layout;
    }

    /// The Graphs page draws an open graph in both themes, edits it with `graph.*` commands
    /// and gives `Ctrl Z` to the graph while it shows. The graph lives in memory only.
    #[test]
    fn the_graphs_page_draws_and_undoes_graph_edits() {
        use euc_editor_graph::GraphDomain;
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = Page::Graphs;
        test_frame(&ctx, &mut studio, vec![]);

        let asset = "content/graphs/page_test.mtestgraph";
        let doc = euc_editor_graph::commands::starter(GraphDomain::TestMath).unwrap();
        studio.graphs.docs.insert(asset, &doc);
        studio.graphs.tabs.push(asset.into());
        studio.graphs.active = Some(asset.into());
        let added = studio
            .edit(
                None,
                "graph.edit",
                serde_json::json!({"asset": asset, "ops": [
                    {"op": "add_node", "kind": "math.constant", "pos": [0.0, 0.0], "name": "a"},
                    {"op": "add_node", "kind": "math.add", "pos": [220.0, 0.0], "name": "b"},
                    {"op": "link", "from": "$a", "from_pin": "value", "to": "$b", "to_pin": "a"},
                    {"op": "comment", "text": "Sum", "rect": [-20.0, -60.0, 460.0, 200.0]},
                ]}),
            )
            .unwrap();
        assert!(added.tx.is_some());
        let nodes = |studio: &Studio| studio.graphs.docs.graph(asset).unwrap().doc.nodes.len();
        assert_eq!(nodes(&studio), 3);
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            test_frame(&ctx, &mut studio, vec![]);
            test_frame(&ctx, &mut studio, vec![]);
        }
        assert_eq!(studio.editing.focus.as_str(), format!("graph:{asset}"));
        // Select everything and look at the details, then the changes overlay.
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        studio.graphs.view(asset).selection = studio
            .graphs
            .docs
            .graph(asset)
            .unwrap()
            .doc
            .nodes
            .iter()
            .map(|n| n.id)
            .take(1)
            .collect();
        studio.graphs.show_changes = true;
        test_frame(&ctx, &mut studio, vec![]);
        test_frame(&ctx, &mut studio, vec![]);

        test_frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        assert_eq!(
            nodes(&studio),
            1,
            "Ctrl Z undoes the whole batch as one step"
        );
        test_frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Y, egui::Modifiers::COMMAND)],
        );
        assert_eq!(nodes(&studio), 3, "Ctrl Y redoes it");

        // Lay out moves the nodes as one step, with the project's pass count.
        let positions = |studio: &Studio| -> Vec<[f32; 2]> {
            let graph = studio.graphs.docs.graph(asset).unwrap();
            graph.doc.nodes.iter().map(|n| n.pos).collect()
        };
        let before = positions(&studio);
        crate::pages::graphs::arrange(&ctx, &mut studio, asset);
        assert_ne!(positions(&studio), before);
        test_frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        assert_eq!(positions(&studio), before, "one Ctrl Z undoes the layout");

        // Leaving the page gives Ctrl Z back to the studio's settings.
        studio.page = Page::Home;
        test_frame(&ctx, &mut studio, vec![]);
        assert_eq!(studio.editing.focus.as_str(), "settings");
    }

    /// A material graph opens from its file, validates clean, and draws in the preview panel.
    /// Changing a parameter's default redraws without a compile. Without a GPU adapter the
    /// panel says so and the rest still works.
    #[test]
    fn a_material_graph_opens_and_previews() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let asset = "engine/content/graphs/banded_paint.mgraph";
        crate::pages::graphs::open(&mut studio, asset);
        assert_eq!(studio.page, Page::Graphs);
        let graph = studio.graphs.docs.graph(asset).unwrap().clone();
        assert_eq!(graph.doc.domain, euc_editor_graph::GraphDomain::Material);
        assert!(euc_editor_graph::GraphModel::validate(&graph).is_empty());
        let frame = |studio: &mut Studio, after: u64| {
            for _ in 0..600 {
                test_frame(&ctx, studio, vec![]);
                if let Some(frame) = studio.graphs.preview.frame().filter(|f| f.ticket > after) {
                    return frame.clone();
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            panic!("the preview never answered");
        };
        let first = frame(&mut studio, 0);
        if let Some(problem) = &first.problem {
            assert!(problem.contains("GPU"), "{problem}");
            return;
        }
        assert!(first.recompiled);
        assert!(!first.rgba.is_empty());
        studio
            .edit(
                None,
                "graph.edit",
                serde_json::json!({"asset": asset, "ops": [
                    {"op": "set_extra", "path": "/parameters/1/default/Float", "value": 3.0},
                ]}),
            )
            .unwrap();
        let second = frame(&mut studio, first.ticket);
        assert_eq!(second.problem, None);
        assert!(!second.recompiled, "a parameter value needs no compile");
        assert_ne!(second.rgba, first.rgba);
    }

    /// Generate files a task with the graph attached and calls no model. The graph an agent
    /// writes back opens as a proposal drawn as changes, changes nothing until Apply, and
    /// Apply is one undo step that keeps the person's edits made since.
    #[test]
    fn a_generate_request_files_a_task_and_its_proposal_waits_for_apply() {
        use crate::pages::graphs::requests::{self, Action};
        use euc_editor_graph::request::{RequestKind, RequestState};
        use euc_editor_graph::{GraphDocs, GraphDomainAdapter, TOP};

        let dir =
            std::env::temp_dir().join(format!("euc-editor-graph-requests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/graphs")).unwrap();
        let asset = "content/graphs/sum.mtestgraph";
        let math = euc_editor_graph::math::MathAdapter::new();
        std::fs::write(dir.join(asset), math.export(&math.starter()).unwrap()).unwrap();

        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &dir);
        crate::pages::graphs::open(&mut studio, asset);
        test_frame(&ctx, &mut studio, vec![]);
        studio.graphs.requests.ask = "Feed the output a constant".into();
        requests::act(&mut studio, asset, &[], Action::File(RequestKind::Generate));
        let task = studio
            .project
            .tasks
            .iter()
            .find(|t| t.title.starts_with("Change the graph sum.mtestgraph"))
            .expect("a task on the board")
            .clone();
        assert!(task.intent.contains("proposal.mtestgraph"));
        assert!(task
            .meta
            .attachments
            .iter()
            .any(|a| a.ends_with("graph.txt")));
        let found = euc_editor_graph::request::list(&dir, Some(asset));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].record.task, task.id);
        assert!(studio.graphs.requests.ask.is_empty());

        // The person edits the graph meanwhile.
        let mine = studio
            .edit(
                None,
                "graph.add_node",
                serde_json::json!({"asset": asset, "kind": "math.add", "pos": [0.0, 300.0]}),
            )
            .unwrap();
        let mine = euc_editor_graph::NodeId(mine.result["new_node_ids"][0].as_u64().unwrap());

        // The agent writes its proposal: the base with one more constant.
        let request = &found[0];
        let base_text = std::fs::read_to_string(dir.join(request.base())).unwrap();
        let base = GraphDocs::import(asset, &base_text).unwrap();
        let base_graph = euc_editor_graph::Graph::new(
            asset,
            base.clone(),
            std::sync::Arc::new(euc_editor_graph::math::MathAdapter::new()),
        );
        let (added, patch) = base_graph
            .add_node_in("math.constant", [-240.0, 0.0], TOP)
            .unwrap();
        let mut value = base.to_value();
        patch.apply(&mut value).unwrap();
        let proposal = euc_editor_graph::GraphDoc::from_value(&value).unwrap();
        std::fs::write(
            dir.join(request.proposal_path()),
            math.export(&proposal).unwrap(),
        )
        .unwrap();

        studio.graphs.requests.refresh(&dir, true);
        let mine_now = studio.graphs.requests.about(asset);
        assert!(mine_now[0].awaits_review(), "the page offers Review");
        requests::act(
            &mut studio,
            asset,
            &[],
            Action::Review(request.proposal_path()),
        );
        assert_eq!(
            studio.graphs.active.as_deref(),
            Some(request.proposal_path().as_str())
        );
        for _ in 0..3 {
            test_frame(&ctx, &mut studio, vec![]);
        }
        let (plus, _, _) = studio.graphs.overlay.as_ref().unwrap().2.counts();
        assert_eq!(plus, 1, "the proposal shows one added node");
        let graph_now = |studio: &Studio| studio.graphs.docs.graph(asset).unwrap();
        assert!(
            graph_now(&studio).doc.node(added).is_none(),
            "nothing changes before Apply"
        );

        requests::apply(&ctx, &mut studio, &request.proposal_path());
        assert_eq!(studio.graphs.active.as_deref(), Some(asset));
        assert!(!studio.graphs.tabs.contains(&request.proposal_path()));
        let now = graph_now(&studio);
        assert!(now.doc.node(added).is_some() && now.doc.node(mine).is_some());
        let closed = euc_editor_graph::request::list(&dir, Some(asset));
        assert_eq!(closed[0].record.state, RequestState::Applied);
        assert!(studio
            .project
            .task(task.id)
            .unwrap()
            .notes
            .iter()
            .any(|n| n.text.starts_with("Applied the proposal")));
        test_frame(&ctx, &mut studio, vec![]);
        let undo = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        test_frame(&ctx, &mut studio, vec![undo]);
        let now = graph_now(&studio);
        assert!(
            now.doc.node(added).is_none() && now.doc.node(mine).is_some(),
            "Ctrl Z takes the proposal back"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An animation graph opens from its file, plays on the test biped in the preview, opens
    /// its state machine, and makes a new machine from a new Machine node as one undo step.
    #[test]
    fn an_animation_graph_plays_and_opens_its_machines() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let asset = "engine/content/graphs/locomotion.magraph";
        crate::pages::graphs::open(&mut studio, asset);
        let graph = studio.graphs.docs.graph(asset).unwrap().clone();
        assert_eq!(graph.doc.domain, euc_editor_graph::GraphDomain::AnimBlend);
        assert!(euc_editor_graph::GraphModel::validate(&graph).is_empty());
        for _ in 0..3 {
            test_frame(&ctx, &mut studio, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let anim = &studio.graphs.preview.anim;
        let preview = anim.preview().expect("the graph binds to the test biped");
        assert!(preview.time > 0.0, "it plays");
        assert_eq!(preview.states()[0].1, "idle");

        studio.graphs.view(asset).enter("machine:locomotion");
        test_frame(&ctx, &mut studio, vec![]);
        test_frame(&ctx, &mut studio, vec![]);

        studio
            .edit(
                None,
                "graph.edit",
                serde_json::json!({"asset": asset, "ops": [
                    {"op": "add_node", "kind": "anim.machine", "pos": [0.0, 400.0], "name": "m"},
                    {"op": "add_subgraph", "id": "machine:machine", "title": "machine", "domain": "anim.state_machine"},
                ]}),
            )
            .unwrap();
        let doc = |studio: &Studio| studio.graphs.docs.graph(asset).unwrap().doc.clone();
        assert_eq!(doc(&studio).subgraphs.len(), 2);
        assert_eq!(
            doc(&studio).nodes_in("machine:machine").count(),
            1,
            "an entry"
        );
        studio.graphs.view(asset).enter("machine:machine");
        test_frame(&ctx, &mut studio, vec![]);
        test_frame(
            &ctx,
            &mut studio,
            vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        assert_eq!(doc(&studio).subgraphs.len(), 1, "one undo step");
        test_frame(&ctx, &mut studio, vec![]);
    }

    /// Dragging a wire on the canvas: a fitting pin links, a pin that needs a conversion links
    /// through a new conversion node and says so, and a pin that does not fit is refused with
    /// the reason. Each link is one undo step.
    #[test]
    fn dragging_wires_links_converts_and_refuses_with_a_reason() {
        use euc_editor_graph::{GraphDomain, NodeId, PinDir, PinRef};
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let asset = "content/graphs/wire_test.mtestgraph";
        let doc = euc_editor_graph::commands::starter(GraphDomain::TestMath).unwrap();
        let output = doc.nodes[0].id;
        studio.graphs.docs.insert(asset, &doc);
        studio.graphs.tabs.push(asset.into());
        studio.graphs.active = Some(asset.into());
        studio.page = Page::Graphs;
        let invoked = studio
            .edit(
                None,
                "graph.edit",
                serde_json::json!({"asset": asset, "ops": [
                    {"op": "add_node", "kind": "math.constant", "pos": [-420.0, -160.0], "name": "c"},
                    {"op": "add_node", "kind": "math.vector", "pos": [-420.0, 140.0], "name": "v"},
                    {"op": "add_node", "kind": "math.length", "pos": [-180.0, 260.0], "name": "l"},
                    {"op": "move", "node": output.0, "pos": [120.0, 0.0]},
                ]}),
            )
            .unwrap();
        let id = |name: &str| NodeId(invoked.result["names"][name].as_u64().unwrap());
        let (constant, vector, length) = (id("c"), id("v"), id("l"));
        test_frame(&ctx, &mut studio, vec![]);
        test_frame(&ctx, &mut studio, vec![]);

        let pin = |studio: &mut Studio, node, name: &str, dir| {
            studio
                .graphs
                .view(asset)
                .pin_on_screen(&PinRef {
                    node,
                    pin: name.into(),
                    dir,
                })
                .unwrap()
        };
        let drag = |studio: &mut Studio, from: egui::Pos2, to: egui::Pos2| {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            test_frame(&ctx, studio, vec![egui::Event::PointerMoved(from)]);
            test_frame(&ctx, studio, vec![button(from, true)]);
            let mid = from + (to - from) * 0.5;
            test_frame(&ctx, studio, vec![egui::Event::PointerMoved(mid)]);
            test_frame(&ctx, studio, vec![egui::Event::PointerMoved(to)]);
            test_frame(&ctx, studio, vec![button(to, false)]);
            test_frame(&ctx, studio, vec![]);
        };
        let links = |studio: &Studio| studio.graphs.docs.graph(asset).unwrap().doc.links.len();

        // A number into the output's number input: a plain link.
        let from = pin(&mut studio, constant, "value", PinDir::Out);
        let to = pin(&mut studio, output, "result", PinDir::In);
        drag(&mut studio, from, to);
        assert_eq!(links(&studio), 1, "the wire linked the pins");

        // A number into a vector input: linked through a Splat node.
        let toasts = studio.toasts.len();
        let from = pin(&mut studio, constant, "value", PinDir::Out);
        let to = pin(&mut studio, length, "v", PinDir::In);
        drag(&mut studio, from, to);
        let graph = studio.graphs.docs.graph(asset).unwrap();
        assert!(
            graph.doc.nodes.iter().any(|n| n.kind == "math.splat"),
            "a conversion node was added"
        );
        assert_eq!(links(&studio), 3);
        assert!(studio.toasts[toasts..]
            .iter()
            .any(|t| t.text.contains("Splat") && !t.failed));

        // A vector into a number input does not fit: refused with the reason.
        let toasts = studio.toasts.len();
        let from = pin(&mut studio, vector, "value", PinDir::Out);
        let to = pin(&mut studio, output, "result", PinDir::In);
        drag(&mut studio, from, to);
        assert_eq!(links(&studio), 3, "nothing changed");
        let refusal = studio.toasts[toasts..]
            .iter()
            .find(|t| t.failed)
            .expect("a refusal toast");
        assert!(refusal.text.contains("does not fit"), "{}", refusal.text);

        // Each link undoes as one step.
        studio
            .edit(None, "edit.undo", serde_json::json!({}))
            .unwrap();
        assert_eq!(links(&studio), 1);
        assert!(!studio
            .graphs
            .docs
            .graph(asset)
            .unwrap()
            .doc
            .nodes
            .iter()
            .any(|n| n.kind == "math.splat"));
    }
}
