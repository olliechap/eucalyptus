//! Content agents: placement, dressing, lighting, terrain, foliage and procgen suggestions, as
//! task templates.
//!
//! A content agent is not a program: it is a brief that any harness's model follows, through
//! the `editor_*` tools a person's open studio serves (see `euc_engine_mcp::studio`). The person
//! files a task from the studio's Agents page, or asks their harness with the MCP prompt of the
//! same name; the agent reads the open level, makes its suggestion as edits staged under one
//! run, and leaves the task in review. The person accepts or rejects the whole suggestion in
//! History. Eucalyptus calls no model for this.

use std::io;

use crate::tasks::{Risk, Task, TaskKind, TaskMeta, TaskStore};

/// The label every content agent's task carries, beside `content-agent:<id>`.
pub const CONTENT_LABEL: &str = "content-agent";

/// The part every brief shares: how to work in the studio and leave a staged proposal.
const COMMON: &str = include_str!("../prompts/common.md");

/// One content agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentAgent {
    /// `placement`: the MCP prompt's name and the task label's suffix.
    pub id: &'static str,
    pub name: &'static str,
    /// What its button says, such as `Suggest placements`.
    pub action: &'static str,
    /// One line on what it does, for the studio and the prompt list.
    pub summary: &'static str,
    /// An example ask, shown in the empty ask box.
    pub ask_hint: &'static str,
    /// What it does and how, for the model; [`ContentAgent::brief`] adds the shared part.
    pub guide: &'static str,
}

/// Every content agent, in the order the studio shows them. Terrain, foliage and procgen
/// (AGENT-11) work through the world editor's own terrain, foliage and procgen commands, which
/// their briefs find with `surface_search` and stop without.
pub const CONTENT_AGENTS: [ContentAgent; 6] = [
    ContentAgent {
        id: "placement",
        name: "Placement",
        action: "Suggest placements",
        summary: "Suggests where things go: props, furniture, cover and set pieces, placed as a staged proposal.",
        ask_hint: "Four benches facing the fountain, clear of the paths",
        guide: include_str!("../prompts/placement.md"),
    },
    ContentAgent {
        id: "dressing",
        name: "Dressing",
        action: "Suggest dressing",
        summary: "Dresses a space with small props so it looks used, as a staged proposal.",
        ask_hint: "Dress the kitchen counters for a busy morning",
        guide: include_str!("../prompts/dressing.md"),
    },
    ContentAgent {
        id: "lighting",
        name: "Lighting",
        action: "Suggest lighting",
        summary: "Adds and tunes lights for a mood, as a staged proposal.",
        ask_hint: "Warm evening light in the square, with the lamp as the key",
        guide: include_str!("../prompts/lighting.md"),
    },
    ContentAgent {
        id: "terrain",
        name: "Terrain",
        action: "Suggest terrain",
        summary: "Sculpts and paints the ground with the world editor's terrain brushes, as a staged proposal.",
        ask_hint: "A gentle hill behind the village with a rocky top",
        guide: include_str!("../prompts/terrain.md"),
    },
    ContentAgent {
        id: "foliage",
        name: "Foliage",
        action: "Suggest foliage",
        summary: "Plants and clears trees, bushes and grass with the world editor's foliage tools, as a staged proposal.",
        ask_hint: "A birch copse on the east slope, clear of the road",
        guide: include_str!("../prompts/foliage.md"),
    },
    ContentAgent {
        id: "procgen",
        name: "Procgen",
        action: "Suggest generated content",
        summary: "Tunes the project's procedural graphs for an area, previews them and stages the result, as a staged proposal.",
        ask_hint: "Rocks and scrub over the quarry, sparser near the gate",
        guide: include_str!("../prompts/procgen.md"),
    },
];

/// Where the person is when they ask: what the task names so the agent starts in the right place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentScene {
    /// The level open in World, such as `sample/main`.
    pub level: Option<String>,
    /// The selected actors, as `Name (GUID)`.
    pub selected: Vec<String>,
}

impl ContentAgent {
    pub fn find(id: &str) -> Option<&'static ContentAgent> {
        CONTENT_AGENTS.iter().find(|agent| agent.id == id)
    }

    /// The whole brief: what this agent does, then how to work in the studio.
    pub fn brief(&self) -> String {
        format!("{}\n{}", self.guide.trim_end(), COMMON)
    }

    /// The task's label that names this agent: `content-agent:placement`.
    pub fn label(&self) -> String {
        format!("{CONTENT_LABEL}:{}", self.id)
    }

    /// The agent a task was filed for, from its labels.
    pub fn of_task(task: &Task) -> Option<&'static ContentAgent> {
        task.meta.labels.iter().find_map(|label| {
            label
                .strip_prefix(CONTENT_LABEL)
                .and_then(|rest| rest.strip_prefix(':'))
                .and_then(ContentAgent::find)
        })
    }

    /// A task title from the person's ask: `Placement: four benches by the fountain`.
    pub fn title(&self, ask: &str) -> String {
        let ask = ask.trim();
        let line = ask.lines().next().unwrap_or_default().trim();
        if line.is_empty() {
            return format!("{} for the open level", self.action);
        }
        let mut short: String = line.chars().take(72).collect();
        if short.len() < line.len() {
            short.push('…');
        }
        format!("{}: {short}", self.name)
    }

    /// What the agent reads first: the ask, where the person is, and the brief.
    pub fn intent(&self, ask: &str, scene: &ContentScene) -> String {
        let mut out = String::new();
        let ask = ask.trim();
        out.push_str("The ask:\n");
        out.push_str(if ask.is_empty() {
            "Make your best suggestion for the open level."
        } else {
            ask
        });
        out.push_str("\n\n");
        match &scene.level {
            Some(level) => out.push_str(&format!("Level: {level}.\n")),
            None => out.push_str("Level: whichever level is open in World when you start.\n"),
        }
        if !scene.selected.is_empty() {
            out.push_str(&format!(
                "Selected when the task was filed: {}.\n",
                scene.selected.join(", ")
            ));
        }
        out.push_str("\nDone: the suggestion is staged in the studio as one group, and this task is in review with a note that names the group.\n\n");
        out.push_str(&self.brief());
        out
    }

    /// The task's plan fields: content work, in this level, for a person to review.
    pub fn meta(&self, scene: &ContentScene) -> TaskMeta {
        TaskMeta {
            area: scene.level.clone().unwrap_or_default(),
            labels: vec![CONTENT_LABEL.to_string(), self.label()],
            risk: Risk::ReviewRequired,
            origin: "studio".into(),
            ..TaskMeta::default()
        }
    }

    /// Files this agent's task on the board.
    pub fn file(
        &self,
        store: &TaskStore,
        author: &str,
        ask: &str,
        scene: &ContentScene,
    ) -> io::Result<Task> {
        store.create_with(
            &self.title(ask),
            &self.intent(ask, scene),
            TaskKind::Content,
            author,
            self.meta(scene),
        )
    }

    /// The text of the MCP prompt: the brief, the ask, and the task when there is one.
    pub fn prompt(&self, ask: &str, task: Option<u64>) -> String {
        let ask = ask.trim();
        let mut out = format!("{}.", self.action);
        if !ask.is_empty() {
            out.push_str(&format!(" The ask: {ask}"));
        }
        out.push_str("\n\n");
        if let Some(id) = task {
            out.push_str(&format!("This is Eucalyptus task {id}: read it with tasks_get, set it to in_progress with tasks_update, and use the run `task-{id}`.\n\n"));
        }
        out.push_str(&self.brief());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_has_a_brief_that_names_the_served_tools() {
        let mut ids = Vec::new();
        for agent in CONTENT_AGENTS {
            ids.push(agent.id);
            assert_eq!(ContentAgent::find(agent.id), Some(&agent));
            let brief = agent.brief();
            for tool in [
                "editor_status",
                "editor_cmd_world_editor_find",
                "editor_invoke",
                "editor_stage_review",
                "editor_cmd_world_editor_validate",
                "tasks_update",
            ] {
                assert!(brief.contains(tool), "{} names {tool}", agent.id);
            }
            assert!(brief.contains("\"run\": \"task-12\""), "{}", agent.id);
        }
        assert_eq!(
            ids,
            [
                "placement",
                "dressing",
                "lighting",
                "terrain",
                "foliage",
                "procgen"
            ]
        );
        for agent in &CONTENT_AGENTS[..3] {
            assert!(agent.brief().contains("world_editor.place"), "{}", agent.id);
        }
        assert!(CONTENT_AGENTS[2].brief().contains("world.edit"));
        assert!(ContentAgent::find("painting").is_none());
    }

    /// AGENT-11: the terrain, foliage and procgen briefs find the world editor's own commands
    /// and stop with a note when the studio serves none, try things only in a throwaway
    /// session or with read-only tools, and name only tools this server serves.
    #[test]
    fn world_briefs_find_the_studio_s_tools_and_stop_without_them() {
        for (id, query, own) in [
            (
                "terrain",
                "terrain",
                ["terrain_stroke", "terrain_sample", "session_open"],
            ),
            (
                "foliage",
                "foliage",
                ["terrain_foliage_preview", "terrain_setup", "session_open"],
            ),
            (
                "procgen",
                "procgen",
                [
                    "procgen_preview",
                    "procgen_graph_get",
                    "procgen_graph_validate",
                ],
            ),
        ] {
            let agent = ContentAgent::find(id).unwrap();
            let brief = agent.brief();
            assert!(
                brief.contains(&format!(
                    "`surface_search` with `{{\"query\": \"{query}\"}}`"
                )),
                "{id}"
            );
            assert!(brief.contains("surface_describe"), "{id}");
            assert!(brief.contains("stop: add a task note"), "{id}");
            for tool in own {
                assert!(brief.contains(tool), "{id} names {tool}");
            }
            assert_eq!(
                agent.meta(&ContentScene::default()).risk,
                Risk::ReviewRequired
            );
            assert_eq!(agent.label(), format!("content-agent:{id}"));
        }
        assert!(ContentAgent::find("procgen")
            .unwrap()
            .brief()
            .contains("Do not edit graph files"));
    }

    #[test]
    fn a_filed_task_carries_the_ask_the_scene_and_the_label() {
        let dir = std::env::temp_dir().join(format!("euc_content_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = TaskStore::at(&dir);
        let scene = ContentScene {
            level: Some("sample/main".into()),
            selected: vec!["Fountain (00000000000000a1)".into()],
        };
        let agent = ContentAgent::find("placement").unwrap();
        let task = agent
            .file(
                &store,
                "Ollie",
                "Four benches by the fountain\nfacing it",
                &scene,
            )
            .unwrap();
        assert_eq!(task.title, "Placement: Four benches by the fountain");
        assert_eq!(task.kind, TaskKind::Content);
        assert_eq!(task.meta.area, "sample/main");
        assert_eq!(task.meta.risk, Risk::ReviewRequired);
        assert!(task.intent.starts_with("The ask:\nFour benches"));
        assert!(task.intent.contains("Fountain (00000000000000a1)"));
        assert_eq!(ContentAgent::of_task(&task), Some(agent));
        assert_eq!(agent.title("   "), "Suggest placements for the open level");
        let prompt = agent.prompt("benches", Some(7));
        assert!(prompt.starts_with("Suggest placements. The ask: benches"));
        assert!(prompt.contains("task-7"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
