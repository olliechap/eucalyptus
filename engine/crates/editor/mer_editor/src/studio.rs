use std::path::PathBuf;

use mer_agents::{IntentKind, Orchestrator, StubTurn};
use mer_asset_pipeline::{engine_content_dir, ImportedMesh, SourceLoader};
use mer_diagnostics::init_tracing;
use mer_ecs::{SystemDesc, World, WorldDesc};
use mer_io::{DirMount, Vfs};
use mer_kernel::{App, AppDesc, AppMode};
use mer_renderer::{draw_mesh, MeshCamera, MeshFrame, MeshLight};

use mer_editor_world::{move_unit_box_light, unit_box_light, PreviewLight, Viewport};

use crate::session::{
    ContentBrowser, CvarPanel, Inspector, Launcher, PieSession, Project, UndoStack,
};

use crate::shell::{
    chat_title, focus_for, list_files, load_wiki, parse_change_rows, repo_changes_path,
    repo_wiki_root, safe_join, ChangeRow, ChatMessage, ChatThread, GameSettings, SearchHit,
    SidebarGroup, SidebarItem, ViewTab, WikiPage, SIDEBAR_GROUPS,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogLine {
    Person(String),
    Agent(String),
}

pub struct Studio {
    pub kind: IntentKind,
    pub draft: String,
    pub sidebar_tucked: bool,
    pub map_open: bool,
    pub selected_module: Option<String>,
    pub log: Vec<LogLine>,
    pub latest: Option<StubTurn>,
    pub agents: Orchestrator,
    pub kernel_ticks: u64,
    pub launcher: Launcher,
    pub inspector: Inspector,
    pub cvars: CvarPanel,
    pub pie: PieSession,
    pub system_graph: String,
    pub system_names: Vec<String>,
    pub system_conflicts: Vec<String>,
    pub content: ContentBrowser,
    pub undo: UndoStack,
    pub viewport: Viewport,
    pub content_mesh: Option<ImportedMesh>,
    pub mesh_view: Option<MeshFrame>,
    pub mesh_texture: Option<egui::TextureHandle>,
    /// Radians added to the home view. Zero looks at the +Z face of the box.
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    /// The one light in the perspective view. It starts in front of +Z.
    pub view_light: PreviewLight,
    pub threads: Vec<ChatThread>,
    pub active_thread: Option<usize>,
    pub views: Vec<ViewTab>,
    pub active_view: usize,
    pub sidebar_focus: Option<SidebarItem>,
    pub settings: GameSettings,
    pub wiki_root: PathBuf,
    pub wiki_pages: Vec<WikiPage>,
    pub wiki_open: Option<String>,
    pub wiki_text: String,
    pub last_quote: Option<(String, usize, usize)>,
    pub content_root: PathBuf,
    pub world_entries: Vec<String>,
    pub changes: Vec<ChangeRow>,
    pub search_query: String,
    pub selected_content: Option<String>,
    ecs: World,
}

impl Studio {
    pub fn new() -> Self {
        init_tracing();
        let mut app = App::new(AppDesc {
            mode: AppMode::Editor,
            workers: Some(0),
            tick_rate: 120,
        })
        .expect("kernel app");
        app.step_frames(1, 1.0 / 120.0);
        let mut ecs = World::new(WorldDesc::default());
        ecs.add_system_with(
            SystemDesc {
                name: "simulate",
                reads: &[],
                writes: &["Visible"],
            },
            |_| {},
        );
        ecs.add_system_with(
            SystemDesc {
                name: "draw",
                reads: &["Visible"],
                writes: &[],
            },
            |_| {},
        );
        ecs.set_executor(mer_ecs::ExecutorMode::Parallel);
        let system_names: Vec<String> = ecs.system_names().map(str::to_string).collect();
        let system_graph = ecs.system_graph_json();
        let system_conflicts = ecs
            .conflicts()
            .into_iter()
            .map(|(left, right)| format!("{left} × {right}"))
            .collect();
        let launcher = Launcher {
            projects: vec![Project {
                name: "Eucalyptus".into(),
                wiki_root: repo_wiki_root(),
                changes_path: repo_changes_path(),
            }],
            selected: None,
        };
        let inspector = Inspector::default();
        let content_mesh = load_content_mesh();
        let view_light = unit_box_light();
        let mesh_view = content_mesh.as_ref().map(|mesh| {
            view_of(
                mesh,
                0.0,
                0.0,
                MeshLight {
                    position: view_light.position,
                },
            )
        });
        let mut cvars = CvarPanel::default();
        cvars.set("tick.rate", "120");
        let content_root = engine_content_dir();
        let mut studio = Self {
            kind: IntentKind::Ask,
            draft: String::new(),
            sidebar_tucked: false,
            map_open: false,
            selected_module: None,
            log: Vec::new(),
            latest: None,
            agents: Orchestrator::new(),
            kernel_ticks: app.clock().tick().0,
            launcher,
            inspector,
            cvars,
            pie: PieSession::default(),
            system_graph,
            system_names,
            system_conflicts,
            content: ContentBrowser {
                paths: list_files(&content_root),
                template: "Empty".into(),
            },
            undo: UndoStack::default(),
            viewport: Viewport::box_preview(),
            content_mesh,
            mesh_view,
            mesh_texture: None,
            orbit_yaw: 0.0,
            orbit_pitch: 0.0,
            view_light,
            threads: Vec::new(),
            active_thread: None,
            views: vec![ViewTab::Box, ViewTab::Engine],
            active_view: 0,
            sidebar_focus: None,
            settings: GameSettings::studio(),
            wiki_root: PathBuf::new(),
            wiki_pages: Vec::new(),
            wiki_open: None,
            wiki_text: String::new(),
            last_quote: None,
            content_root,
            world_entries: Vec::new(),
            changes: Vec::new(),
            search_query: String::new(),
            selected_content: None,
            ecs,
        };
        studio.select(0);
        studio
    }

    /// Choose a project and load its wiki and changes. Other projects are untouched.
    pub fn select(&mut self, index: usize) -> bool {
        if !self.launcher.select(index) {
            return false;
        }
        let project = self.launcher.projects[index].clone();
        self.set_wiki_root(project.wiki_root);
        let text = std::fs::read_to_string(&project.changes_path).unwrap_or_default();
        self.changes = parse_change_rows(&text);
        true
    }

    pub fn sidebar_groups() -> &'static [SidebarGroup] {
        SIDEBAR_GROUPS
    }

    pub fn project_name(&self) -> &str {
        self.launcher
            .selected
            .and_then(|index| self.launcher.projects.get(index))
            .map(|project| project.name.as_str())
            .unwrap_or("Eucalyptus")
    }

    pub fn issue_count(&self) -> usize {
        0
    }

    pub fn view_titles(&self) -> Vec<String> {
        self.views
            .iter()
            .map(|view| view.title(&self.wiki_pages))
            .collect()
    }

    pub fn active_view(&self) -> Option<&ViewTab> {
        self.views.get(self.active_view)
    }

    pub fn select_view(&mut self, index: usize) {
        if index < self.views.len() {
            self.active_view = index;
            self.sync_view_flags();
        }
    }

    pub fn open_view(&mut self, tab: ViewTab) {
        if let Some(index) = self.views.iter().position(|view| view == &tab) {
            self.active_view = index;
        } else {
            self.views.push(tab);
            self.active_view = self.views.len() - 1;
        }
        self.sync_view_flags();
    }

    pub fn activate_sidebar(&mut self, item: SidebarItem) {
        let tab = match item {
            SidebarItem::Search => ViewTab::Search,
            SidebarItem::GameSettings => ViewTab::GameSettings,
            SidebarItem::Wiki => ViewTab::Wiki,
            SidebarItem::World => ViewTab::World,
            SidebarItem::Content => ViewTab::Content,
            SidebarItem::Changes => ViewTab::Changes,
        };
        self.open_view(tab);
    }

    fn sync_view_flags(&mut self) {
        let current = self.views.get(self.active_view).cloned();
        self.map_open = matches!(current, Some(ViewTab::Engine));
        self.sidebar_focus = current.as_ref().and_then(focus_for);
    }

    pub fn new_chat(&mut self) -> usize {
        self.threads.push(ChatThread {
            title: "New chat".into(),
            messages: Vec::new(),
            rename_on_first: true,
        });
        let index = self.threads.len() - 1;
        self.active_thread = Some(index);
        index
    }

    pub fn select_thread(&mut self, index: usize) {
        if index < self.threads.len() {
            self.active_thread = Some(index);
        }
    }

    pub fn active_messages(&self) -> &[ChatMessage] {
        self.active_thread
            .and_then(|index| self.threads.get(index))
            .map(|thread| thread.messages.as_slice())
            .unwrap_or(&[])
    }

    pub fn set_wiki_root(&mut self, root: PathBuf) {
        self.wiki_root = root;
        self.wiki_pages = load_wiki(&self.wiki_root);
        self.wiki_open = None;
        self.wiki_text.clear();
        self.last_quote = None;
    }

    pub fn load_wiki_file(&mut self, relative: &str) -> bool {
        let Some(path) = safe_join(&self.wiki_root, relative) else {
            return false;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return false;
        };
        self.wiki_open = Some(relative.to_string());
        self.wiki_text = text;
        true
    }

    pub fn open_wiki_file(&mut self, relative: &str) {
        if self.load_wiki_file(relative) {
            self.open_view(ViewTab::WikiPage(relative.to_string()));
        }
    }

    pub fn set_wiki_text(&mut self, text: String) {
        self.wiki_text = text;
        let Some(relative) = self.wiki_open.clone() else {
            return;
        };
        let Some(path) = safe_join(&self.wiki_root, &relative) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&path, &self.wiki_text).is_ok() {
            self.wiki_pages = load_wiki(&self.wiki_root);
        }
    }

    pub fn quote_wiki_passage(&mut self, passage: &str) {
        let passage = passage.trim();
        if passage.is_empty() {
            return;
        }
        let title = self
            .wiki_open
            .as_ref()
            .and_then(|relative| {
                self.wiki_pages
                    .iter()
                    .find(|page| &page.relative == relative)
                    .map(|page| page.title.clone())
            })
            .unwrap_or_else(|| "Wiki".into());
        let quoted = passage
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        self.threads.push(ChatThread {
            title,
            messages: vec![ChatMessage {
                person: true,
                text: quoted,
            }],
            rename_on_first: false,
        });
        self.active_thread = Some(self.threads.len() - 1);
    }

    pub fn quote_wiki_passage_once(
        &mut self,
        relative: &str,
        start: usize,
        end: usize,
        passage: &str,
    ) {
        if start >= end || passage.trim().is_empty() {
            return;
        }
        let key = (relative.to_string(), start, end);
        if self.last_quote.as_ref() == Some(&key) {
            return;
        }
        self.last_quote = Some(key);
        self.quote_wiki_passage(passage);
    }

    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (index, thread) in self.threads.iter().enumerate() {
            let mut blob = thread.title.clone();
            for message in &thread.messages {
                blob.push('\n');
                blob.push_str(&message.text);
            }
            if blob.to_lowercase().contains(&query) {
                hits.push(SearchHit::Thread {
                    index,
                    label: thread.title.clone(),
                });
            }
        }
        for page in &self.wiki_pages {
            for heading in &page.headings {
                if heading.to_lowercase().contains(&query) {
                    hits.push(SearchHit::Wiki {
                        relative: page.relative.clone(),
                        label: heading.clone(),
                    });
                }
            }
        }
        for path in &self.content.paths {
            if path.to_lowercase().contains(&query) {
                hits.push(SearchHit::Content { path: path.clone() });
            }
        }
        for entry in &self.world_entries {
            if entry.to_lowercase().contains(&query) {
                hits.push(SearchHit::World {
                    label: entry.clone(),
                });
            }
        }
        hits
    }

    pub fn open_hit(&mut self, hit: &SearchHit) {
        match hit {
            SearchHit::Thread { index, .. } => self.select_thread(*index),
            SearchHit::Wiki { relative, .. } => self.open_wiki_file(relative),
            SearchHit::Content { path } => {
                self.selected_content = Some(path.clone());
                if let Some(index) = self.content.paths.iter().position(|item| item == path) {
                    self.open_content(index);
                }
                self.open_view(ViewTab::Content);
            }
            SearchHit::World { .. } => self.open_view(ViewTab::World),
        }
    }

    pub fn open_content(&mut self, index: usize) {
        if let Some(path) = self.content.paths.get(index) {
            self.selected_content = Some(path.clone());
            self.undo.push(format!("open {path}"));
        }
    }

    pub fn step_pie(&mut self) {
        if !self.pie.running {
            return;
        }
        self.ecs.run_schedule();
        self.pie.step(1);
        self.system_names = self.ecs.system_names().map(str::to_string).collect();
        self.system_graph = self.ecs.system_graph_json();
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_tucked = !self.sidebar_tucked;
    }

    pub fn toggle_map(&mut self) {
        if self.map_open {
            self.close_map();
        } else {
            self.open_view(ViewTab::Engine);
        }
    }

    pub fn close_map(&mut self) {
        self.views.retain(|view| *view != ViewTab::Engine);
        if self.views.is_empty() {
            self.views.push(ViewTab::Box);
        }
        if let Some(index) = self.views.iter().position(|view| *view == ViewTab::Box) {
            self.active_view = index;
        } else if self.active_view >= self.views.len() {
            self.active_view = self.views.len() - 1;
        }
        self.map_open = false;
        self.selected_module = None;
        self.sidebar_focus = self.views.get(self.active_view).and_then(focus_for);
    }

    pub fn select_module(&mut self, id: &str) {
        if crate::modules().iter().any(|module| module.id == id) {
            self.selected_module = Some(id.to_string());
        }
    }

    pub fn submit(&mut self) {
        let prompt = self.draft.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        self.draft.clear();
        if self.active_thread.is_none() {
            self.new_chat();
        }
        let index = self.active_thread.expect("thread");
        {
            let thread = &mut self.threads[index];
            if thread.rename_on_first {
                thread.title = chat_title(&prompt);
                thread.rename_on_first = false;
            }
            thread.messages.push(ChatMessage {
                person: true,
                text: prompt.clone(),
            });
        }
        let turn = self.agents.submit(&prompt, self.kind);
        let reply = turn.reply.clone();
        self.threads[index].messages.push(ChatMessage {
            person: false,
            text: reply.clone(),
        });
        self.log.push(LogLine::Person(prompt));
        self.log.push(LogLine::Agent(reply));
        self.latest = Some(turn);
    }

    /// Drag in the mesh view, in pixels. A sideways drag turns the camera
    /// onto another face and redraws the view.
    pub fn orbit_view(&mut self, dx: f32, dy: f32) {
        self.orbit_yaw += dx * 0.01;
        self.orbit_pitch = (self.orbit_pitch + dy * 0.01).clamp(-1.2, 1.2);
        self.paint_view();
    }

    /// Drag the editor light sideways, in pixels. The light swings around
    /// the box and the view redraws, so a different face becomes bright.
    pub fn move_view_light(&mut self, dx: f32) {
        self.view_light = move_unit_box_light(self.view_light, dx * 0.01);
        self.paint_view();
    }

    fn paint_view(&mut self) {
        let Some(mesh) = &self.content_mesh else {
            return;
        };
        let frame = view_of(
            mesh,
            self.orbit_yaw,
            self.orbit_pitch,
            MeshLight {
                position: self.view_light.position,
            },
        );
        if let Some(texture) = &mut self.mesh_texture {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            );
            texture.set(image, egui::TextureOptions::NEAREST);
        }
        self.mesh_view = Some(frame);
    }
}

fn load_content_mesh() -> Option<ImportedMesh> {
    let vfs = Vfs::new();
    vfs.mount(Box::new(DirMount::new(engine_content_dir())), 1);
    let mut loader = SourceLoader::new();
    loader
        .load_mesh(&vfs, "meshes/box.gltf")
        .ok()
        .map(|(_, mesh)| mesh)
}

fn view_of(mesh: &ImportedMesh, yaw: f32, pitch: f32, light: MeshLight) -> MeshFrame {
    draw_mesh(
        &mesh.positions,
        &mesh.indices,
        MeshCamera::orbit(yaw, pitch),
        light,
        480,
        320,
    )
}

impl Default for Studio {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{LOCAL_USER, WORLD_EMPTY};

    #[test]
    fn submit_appends_prompt_and_stub_reply() {
        let mut studio = Studio::new();
        studio.kind = IntentKind::Task;
        studio.draft = "draw a coin that follows the pointer".to_string();
        studio.submit();
        assert!(studio.draft.is_empty());
        assert_eq!(studio.log.len(), 2);
        assert!(matches!(&studio.log[0], LogLine::Person(text) if text.contains("coin")));
        assert!(
            matches!(&studio.log[1], LogLine::Agent(text) if text.contains("Intake") && text.contains("Sandbox"))
        );
        let turn = studio.latest.as_ref().unwrap();
        assert_eq!(turn.plan.tasks.len(), 1);
        assert!(!turn.sandbox.network);
        assert!(!turn.approval.approved);
        assert_eq!(studio.agents.network_calls(), 0);
        assert_eq!(studio.kernel_ticks, 1);
        assert_eq!(studio.threads.len(), 1);
        assert_eq!(studio.threads[0].title, "draw a coin that follows");
        assert_ne!(studio.threads[0].title, "Ask");
        assert_ne!(studio.threads[0].title, "Task");
        assert_ne!(studio.threads[0].title, "Output");
    }

    #[test]
    fn map_toggle_and_selection() {
        let mut studio = Studio::new();
        studio.toggle_map();
        assert!(studio.map_open);
        assert_eq!(studio.active_view(), Some(&ViewTab::Engine));
        studio.select_module("math");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.select_module("not-a-module");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.toggle_sidebar();
        assert!(studio.sidebar_tucked);
        studio.close_map();
        assert!(!studio.map_open);
        assert!(studio.selected_module.is_none());
        assert!(!studio
            .view_titles()
            .iter()
            .any(|title| title == "Output" || title == "Ask" || title == "Task"));
    }

    #[test]
    fn box_session_keeps_settings_play_and_content() {
        let mut studio = Studio::new();
        assert_eq!(studio.launcher.projects[0].name, "Eucalyptus");
        assert_eq!(studio.launcher.projects[0].wiki_root, repo_wiki_root());
        assert_eq!(
            studio.launcher.projects[0].changes_path,
            repo_changes_path()
        );
        assert_eq!(studio.launcher.selected, Some(0));
        assert_eq!(studio.project_name(), "Eucalyptus");
        assert!(studio.inspector.entity_bits.is_none());
        assert!(studio.inspector.components.is_empty());
        assert_eq!(studio.inspector.selection_label(), "Nothing selected");
        let mesh = studio.content_mesh.as_ref().unwrap();
        assert_eq!(mesh.name, "box");
        assert_eq!(mesh.positions.len(), 8);
        assert_eq!(mesh.triangle_count(), 12);
        let view = studio.mesh_view.as_ref().unwrap();
        assert_eq!((view.width, view.height), (480, 320));
        let center = (160 * 480 + 240) * 4;
        assert_ne!(&view.rgba[center..center + 4], mer_renderer::MESH_CLEAR);
        assert_eq!(studio.cvars.rows, vec![("tick.rate".into(), "120".into())]);
        let settings = studio.settings.summary();
        assert!(settings.contains("Not pinned"));
        assert!(settings.contains("1280"));
        assert!(settings.contains("800"));
        assert!(settings.contains("volume"));
        assert!(settings.contains("Enter"));
        assert!(settings.contains("Escape"));
        assert!(!settings.contains("tick.rate"));
        assert!(!studio.pie.running);
        assert_eq!(
            studio.system_names,
            vec!["simulate".to_string(), "draw".to_string()]
        );
        assert!(studio.system_graph.contains("simulate"));
        assert!(studio.system_graph.contains("draw"));
        assert_eq!(studio.system_conflicts, vec!["simulate × draw".to_string()]);
        studio.pie.start();
        studio.step_pie();
        assert_eq!(studio.pie.ticks, 1);
        assert!(studio.inspector.entity_bits.is_none());
        studio.pie.stop();
        studio.step_pie();
        assert_eq!(studio.pie.ticks, 1);
        assert!(studio
            .content
            .paths
            .iter()
            .any(|path| path == "meshes/box.gltf"));
        assert_eq!(studio.content.template, "Empty");
        let index = studio
            .content
            .paths
            .iter()
            .position(|path| path == "meshes/box.gltf")
            .unwrap();
        studio.open_content(index);
        assert_eq!(studio.undo.undo().as_deref(), Some("open meshes/box.gltf"));
        assert_eq!(studio.viewport.placed.len(), 1);
        assert_eq!(
            mer_editor_world::lights_at(
                &studio.viewport.lights,
                studio.viewport.placed[0].position
            ),
            vec![0]
        );
    }

    #[test]
    fn sideways_drag_redraws_a_different_face() {
        let mut studio = Studio::new();
        let before = studio.mesh_view.as_ref().unwrap().rgba.clone();
        studio.orbit_view(200.0, 0.0);
        let after = studio.mesh_view.as_ref().unwrap();
        assert!(studio.orbit_yaw > 1.5);
        assert_eq!((after.width, after.height), (480, 320));
        assert_ne!(after.rgba, before);
    }

    #[test]
    fn moving_the_light_changes_the_bright_face() {
        let mut studio = Studio::new();
        let before = studio.mesh_view.as_ref().unwrap().rgba.clone();
        let home_x = studio.view_light.position.x - 0.5;
        let home_z = studio.view_light.position.z - 0.5;
        assert!(home_z.abs() > home_x.abs());
        studio.move_view_light(200.0);
        let after = studio.mesh_view.as_ref().unwrap();
        let moved_x = studio.view_light.position.x - 0.5;
        let moved_z = studio.view_light.position.z - 0.5;
        assert!(moved_x > moved_z.abs());
        assert_ne!(after.rgba, before);
    }

    #[test]
    fn sidebar_order_and_view_tabs() {
        let groups = Studio::sidebar_groups();
        let labels: Vec<_> = groups
            .iter()
            .flat_map(|group| group.entries.iter().map(|entry| entry.label))
            .collect();
        assert_eq!(
            labels,
            vec![
                "New Chat",
                "Search",
                "Game Settings",
                "Wiki",
                "World",
                "Content",
                "Changes",
            ]
        );
        assert!(groups[0].heading.is_none());
        let headings: Vec<_> = groups.iter().filter_map(|group| group.heading).collect();
        assert_eq!(headings, vec!["Studio", "Game"]);
        assert_eq!(LOCAL_USER, "Local");
        let mut studio = Studio::new();
        assert_eq!(
            studio.view_titles(),
            vec!["Box".to_string(), "Engine".to_string()]
        );
        assert!(studio.world_entries.is_empty());
        assert_eq!(WORLD_EMPTY, "The play space is not built yet.");
        assert!(studio.changes.is_empty());
        studio.new_chat();
        assert_eq!(studio.threads[0].title, "New chat");
        studio.activate_sidebar(SidebarItem::World);
        assert_eq!(studio.active_view(), Some(&ViewTab::World));
        studio.activate_sidebar(SidebarItem::GameSettings);
        assert_eq!(studio.active_view(), Some(&ViewTab::GameSettings));
    }

    #[test]
    fn search_wiki_quote_and_empty_changes() {
        let dir = std::env::temp_dir().join(format!("mer-wiki-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.md"), "# Kelp Heading\n\nHello kelp.\n").unwrap();
        let mut studio = Studio::new();
        studio.set_wiki_root(dir.clone());
        assert!(studio
            .wiki_pages
            .iter()
            .any(|page| page.title == "Kelp Heading"));
        studio.new_chat();
        studio.draft = "thread token alpha".into();
        studio.submit();
        let threads = studio.search("alpha");
        assert!(matches!(threads[0], SearchHit::Thread { .. }));
        let wiki = studio.search("kelp");
        assert!(wiki.iter().any(|hit| matches!(hit, SearchHit::Wiki { .. })));
        assert!(wiki
            .iter()
            .all(|hit| !matches!(hit, SearchHit::World { .. })));
        let content = studio.search("box.gltf");
        assert!(content
            .iter()
            .any(|hit| matches!(hit, SearchHit::Content { path } if path == "meshes/box.gltf")));
        let hit = threads[0].clone();
        studio.active_thread = None;
        studio.open_hit(&hit);
        assert_eq!(studio.active_thread, Some(0));

        studio.open_wiki_file("note.md");
        assert_eq!(
            studio.active_view().and_then(|view| match view {
                ViewTab::WikiPage(path) => Some(path.as_str()),
                _ => None,
            }),
            Some("note.md")
        );
        assert_eq!(
            studio.view_titles().last().map(String::as_str),
            Some("Kelp Heading")
        );
        studio.set_wiki_text("# Kelp Heading\n\nHello kelp.\n\nEdited line.\n".into());
        let saved = std::fs::read_to_string(dir.join("note.md")).unwrap();
        assert!(saved.contains("Edited line."));
        let before = studio.agents.network_calls();
        studio.quote_wiki_passage("Hello kelp.");
        assert_eq!(studio.agents.network_calls(), before);
        let quoted = studio.threads.last().unwrap();
        assert_eq!(quoted.title, "Kelp Heading");
        assert!(quoted.messages[0].text.starts_with("> Hello kelp."));
        assert_eq!(quoted.messages.len(), 1);

        let sample = "| Area | Recommendation | Why | Status |\n| --- | --- | --- | --- |\n| IO | Read ahead | Seek | Open |\n";
        let parsed = parse_change_rows(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].area, "IO");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_loads_that_projects_wiki_and_changes() {
        let dir = std::env::temp_dir().join(format!("mer-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.md"), "# Kelp Heading\n").unwrap();
        let changes = dir.join("improvements.md");
        std::fs::write(
            &changes,
            "| Area | Recommendation | Why | Status |\n| --- | --- | --- | --- |\n| IO | Read ahead | Seek | Open |\n",
        )
        .unwrap();
        let mut studio = Studio::new();
        let checkout_wiki = studio.wiki_root.clone();
        studio.launcher.projects.push(Project {
            name: "Second".into(),
            wiki_root: dir.clone(),
            changes_path: changes,
        });
        assert!(studio.select(1));
        assert_eq!(studio.project_name(), "Second");
        assert_eq!(studio.wiki_root, dir);
        assert!(studio
            .wiki_pages
            .iter()
            .any(|page| page.title == "Kelp Heading"));
        assert_eq!(studio.changes.len(), 1);
        assert_eq!(studio.changes[0].area, "IO");
        assert!(studio.select(0));
        assert_eq!(studio.project_name(), "Eucalyptus");
        assert_eq!(studio.wiki_root, checkout_wiki);
        assert!(studio
            .wiki_pages
            .iter()
            .all(|page| page.title != "Kelp Heading"));
        assert!(!studio.select(9));
        assert_eq!(studio.launcher.selected, Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
