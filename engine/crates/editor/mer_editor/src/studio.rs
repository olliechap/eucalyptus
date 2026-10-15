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
    chat_title, list_files, load_wiki, load_wiki_tree, parse_change_rows, safe_join, section_for,
    ChangeRow, ChatMessage, ChatThread, GameSettings, Named, SearchHit, SettingsSection,
    SidebarGroup, SidebarItem, ViewTab, WikiNode, WikiPage, WorldTool, SIDEBAR_GROUPS,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogLine {
    Person(String),
    Agent(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuoteOffer {
    pub relative: String,
    pub start: usize,
    pub end: usize,
    pub passage: String,
    pub x: f32,
    pub y: f32,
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
    /// The tab that was open before the current one. Closing the current tab returns here.
    previous_view: Option<ViewTab>,
    pub nav: SidebarItem,
    pub search_open: bool,
    pub search_cursor: usize,
    pub places: Vec<Named>,
    pub open_place: Option<usize>,
    pub screens: Vec<Named>,
    pub open_screen: Option<usize>,
    pub chapters: Vec<Named>,
    pub open_chapter: Option<usize>,
    pub world_tool: WorldTool,
    pub time_of_day: f32,
    pub play_bots: bool,
    pub show_log: bool,
    pub detail_width: f32,
    pub light_t: f32,
    pub content_filter: String,
    pub outliner_filter: String,
    pub quote_offer: Option<QuoteOffer>,
    pub selected_change: Option<usize>,
    pub wiki_target: Option<String>,
    pub wiki_folder: String,
    pub settings: GameSettings,
    pub settings_section: SettingsSection,
    pub settings_query: String,
    pub wiki_root: PathBuf,
    pub wiki_pages: Vec<WikiPage>,
    pub wiki_tree: Vec<WikiNode>,
    pub wiki_open_dirs: Vec<String>,
    pub wiki_open: Option<String>,
    pub wiki_text: String,
    pub last_quote: Option<(String, usize, usize)>,
    pub content_root: PathBuf,
    pub world_entries: Vec<String>,
    pub changes: Vec<ChangeRow>,
    pub search_query: String,
    pub selected_content: Option<String>,
    /// Asset shown in the second panel. `None` leaves that panel closed.
    pub side_asset: Option<String>,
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
                wiki_root: PathBuf::new(),
                changes_path: PathBuf::new(),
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
            threads: vec![ChatThread {
                title: "New chat".into(),
                messages: Vec::new(),
                rename_on_first: true,
                related: None,
                show_detail: false,
            }],
            active_thread: Some(0),
            views: vec![ViewTab::Chat(0)],
            active_view: 0,
            previous_view: None,
            nav: SidebarItem::Chat,
            search_open: false,
            search_cursor: 0,
            places: Vec::new(),
            open_place: None,
            screens: Vec::new(),
            open_screen: None,
            chapters: Vec::new(),
            open_chapter: None,
            world_tool: WorldTool::Select,
            time_of_day: 0.5,
            play_bots: false,
            show_log: false,
            detail_width: 360.0,
            light_t: 0.5,
            content_filter: String::new(),
            outliner_filter: String::new(),
            quote_offer: None,
            selected_change: None,
            wiki_target: None,
            wiki_folder: String::new(),
            settings: GameSettings::studio(),
            settings_section: SettingsSection::General,
            settings_query: String::new(),
            wiki_root: PathBuf::new(),
            wiki_pages: Vec::new(),
            wiki_tree: Vec::new(),
            wiki_open_dirs: Vec::new(),
            wiki_open: None,
            wiki_text: String::new(),
            last_quote: None,
            content_root,
            world_entries: Vec::new(),
            changes: Vec::new(),
            search_query: String::new(),
            selected_content: None,
            side_asset: None,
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
        self.places.clear();
        self.open_place = None;
        self.screens.clear();
        self.open_screen = None;
        self.chapters.clear();
        self.open_chapter = None;
        self.selected_change = None;
        self.wiki_target = None;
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
            .map(|view| view.title(&self.threads, &self.wiki_pages))
            .collect()
    }

    pub fn active_view(&self) -> Option<&ViewTab> {
        self.views.get(self.active_view)
    }

    pub fn cycle_tabs(&mut self, delta: isize) {
        if self.views.is_empty() {
            return;
        }
        let len = self.views.len() as isize;
        let next = (self.active_view as isize + delta).rem_euclid(len) as usize;
        self.select_view(next);
    }

    pub fn select_view(&mut self, index: usize) {
        if index < self.views.len() && index != self.active_view {
            self.note_previous();
            self.active_view = index;
            self.sync_view_flags();
        }
    }

    pub fn open_view(&mut self, tab: ViewTab) {
        if let Some(index) = self.views.iter().position(|view| view == &tab) {
            if index != self.active_view {
                self.note_previous();
                self.active_view = index;
            }
        } else {
            self.note_previous();
            self.views.push(tab);
            self.active_view = self.views.len() - 1;
        }
        self.sync_view_flags();
    }

    pub fn close_view(&mut self, index: usize) {
        if index >= self.views.len() {
            return;
        }
        let closing = self.views[index].clone();
        let was_active = index == self.active_view;
        self.views.remove(index);
        if self.previous_view.as_ref() == Some(&closing) {
            self.previous_view = None;
        }
        if self.views.is_empty() {
            self.active_view = 0;
            self.previous_view = None;
            self.sync_view_flags();
            return;
        }
        if was_active {
            if let Some(previous) = self.previous_view.clone() {
                if let Some(found) = self.views.iter().position(|view| view == &previous) {
                    self.previous_view = None;
                    self.active_view = found;
                    self.sync_view_flags();
                    return;
                }
            }
            self.active_view = index.min(self.views.len() - 1);
        } else if index < self.active_view {
            self.active_view -= 1;
        }
        self.sync_view_flags();
    }

    fn note_previous(&mut self) {
        self.previous_view = self.views.get(self.active_view).cloned();
    }

    pub fn activate_sidebar(&mut self, item: SidebarItem) {
        self.enter(item);
    }

    /// Open a sidebar row. Search overlays the window and does not create a tab.
    pub fn enter(&mut self, item: SidebarItem) {
        self.nav = item;
        match item {
            SidebarItem::Chat => self.open_latest_chat(),
            SidebarItem::Search => {
                self.search_open = true;
                self.search_cursor = 0;
            }
            SidebarItem::World => self.open_view(ViewTab::World),
            SidebarItem::Content => self.open_view(ViewTab::Content),
            SidebarItem::Interface => self.open_view(ViewTab::Interface),
            SidebarItem::Story => self.open_view(ViewTab::Story),
            SidebarItem::Changes => self.open_view(ViewTab::Changes),
            SidebarItem::Wiki => {}
        }
    }

    pub fn open_search(&mut self) {
        self.search_open = !self.search_open;
        self.search_cursor = 0;
    }

    pub fn close_search(&mut self) {
        self.search_open = false;
    }

    fn open_latest_chat(&mut self) {
        let index = self
            .active_thread
            .unwrap_or(0)
            .min(self.threads.len().saturating_sub(1));
        if self.threads.is_empty() {
            self.new_chat();
            return;
        }
        self.active_thread = Some(index);
        self.open_view(ViewTab::Chat(index));
    }

    pub fn add_place(&mut self) {
        self.places.push(Named {
            name: "Place".into(),
        });
        self.open_place = Some(self.places.len() - 1);
        self.nav = SidebarItem::World;
        self.open_view(ViewTab::World);
    }

    pub fn add_screen(&mut self) {
        self.screens.push(Named {
            name: "Screen".into(),
        });
        self.open_screen = Some(self.screens.len() - 1);
        self.nav = SidebarItem::Interface;
        self.open_view(ViewTab::Interface);
    }

    pub fn add_chapter(&mut self) {
        self.chapters.push(Named {
            name: "Chapter".into(),
        });
        self.open_chapter = Some(self.chapters.len() - 1);
        self.nav = SidebarItem::Story;
        self.open_view(ViewTab::Story);
    }

    /// Opens Content. Does not write a file into `engine/content`.
    pub fn add_asset(&mut self) {
        self.nav = SidebarItem::Content;
        self.open_view(ViewTab::Content);
    }

    pub fn add_wiki_file(&mut self) -> bool {
        if self.wiki_root.as_os_str().is_empty() || !self.wiki_root.is_dir() {
            return false;
        }
        let dir = if self.wiki_folder.is_empty() {
            self.wiki_root.clone()
        } else {
            let Some(dir) = safe_join(&self.wiki_root, &self.wiki_folder) else {
                return false;
            };
            if !dir.is_dir() {
                return false;
            }
            dir
        };
        let mut name = "note.md".to_string();
        let mut n = 2;
        while dir.join(&name).exists() {
            name = format!("note-{n}.md");
            n += 1;
        }
        let relative = if self.wiki_folder.is_empty() {
            name
        } else {
            format!("{}/{name}", self.wiki_folder)
        };
        let Some(path) = safe_join(&self.wiki_root, &relative) else {
            return false;
        };
        if std::fs::write(&path, "# Note\n\n").is_err() {
            return false;
        }
        self.wiki_pages = load_wiki(&self.wiki_root);
        self.wiki_tree = load_wiki_tree(&self.wiki_root);
        self.open_wiki_file(&relative);
        true
    }

    pub fn select_place(&mut self, index: usize) {
        if index < self.places.len() {
            self.open_place = Some(index);
            self.nav = SidebarItem::World;
            self.open_view(ViewTab::World);
        }
    }

    pub fn select_screen(&mut self, index: usize) {
        if index < self.screens.len() {
            self.open_screen = Some(index);
            self.nav = SidebarItem::Interface;
            self.open_view(ViewTab::Interface);
        }
    }

    pub fn select_chapter(&mut self, index: usize) {
        if index < self.chapters.len() {
            self.open_chapter = Some(index);
            self.nav = SidebarItem::Story;
            self.open_view(ViewTab::Story);
        }
    }

    pub fn select_change(&mut self, index: usize) {
        if index < self.changes.len() {
            self.selected_change = Some(index);
            self.nav = SidebarItem::Changes;
            self.open_view(ViewTab::Changes);
        }
    }

    pub fn open_wiki_target(&mut self, target: &str) {
        let target = target.trim();
        if target.is_empty() {
            return;
        }
        self.wiki_target = Some(target.to_string());
    }

    pub fn close_detail(&mut self) {
        match self.views.get(self.active_view).cloned() {
            Some(ViewTab::Chat(index)) => {
                if let Some(thread) = self.threads.get_mut(index) {
                    thread.show_detail = false;
                }
            }
            Some(ViewTab::World) => self.show_log = false,
            Some(ViewTab::Content) => self.side_asset = None,
            Some(ViewTab::Changes) => self.selected_change = None,
            Some(ViewTab::WikiPage(_)) => self.wiki_target = None,
            _ => {}
        }
    }

    pub fn detail_open(&self) -> bool {
        match self.active_view() {
            Some(ViewTab::Chat(index)) => self
                .threads
                .get(*index)
                .is_some_and(|thread| thread.show_detail && thread.related.is_some()),
            Some(ViewTab::World) => self.pie.running && self.show_log,
            Some(ViewTab::Content) => self.side_asset.is_some(),
            Some(ViewTab::Changes) => self.selected_change.is_some(),
            Some(ViewTab::WikiPage(_)) => self.wiki_target.is_some(),
            _ => false,
        }
    }

    pub fn play(&mut self, bots: bool) {
        if self.pie.running {
            self.play_bots = false;
            self.show_log = false;
            self.pie.stop();
            return;
        }
        self.play_bots = bots;
        self.show_log = true;
        self.pie.start();
    }

    pub fn open_settings(&mut self) {
        self.open_view(ViewTab::Settings);
    }

    fn sync_view_flags(&mut self) {
        let current = self.views.get(self.active_view).cloned();
        self.map_open = matches!(current, Some(ViewTab::Settings))
            && self.settings_section == SettingsSection::Engine;
        if let Some(item) = current.as_ref().and_then(section_for) {
            self.nav = item;
        }
    }

    pub fn new_chat(&mut self) -> usize {
        self.threads.push(ChatThread {
            title: "New chat".into(),
            messages: Vec::new(),
            rename_on_first: true,
            related: None,
            show_detail: false,
        });
        let index = self.threads.len() - 1;
        self.active_thread = Some(index);
        self.nav = SidebarItem::Chat;
        self.open_view(ViewTab::Chat(index));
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
        self.wiki_tree = load_wiki_tree(&self.wiki_root);
        self.wiki_open_dirs = self
            .wiki_tree
            .iter()
            .filter(|node| node.dir)
            .map(|node| node.relative.clone())
            .collect();
        self.wiki_open = None;
        self.wiki_text.clear();
        self.last_quote = None;
    }

    pub fn toggle_wiki_dir(&mut self, relative: &str) {
        if let Some(index) = self.wiki_open_dirs.iter().position(|dir| dir == relative) {
            self.wiki_open_dirs.remove(index);
        } else {
            self.wiki_open_dirs.push(relative.to_string());
        }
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
        self.wiki_target = None;
        if let Some(parent) = PathBuf::from(relative).parent() {
            self.wiki_folder = parent.to_string_lossy().replace('\\', "/");
            if self.wiki_folder == "." {
                self.wiki_folder.clear();
            }
        }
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
            self.wiki_tree = load_wiki_tree(&self.wiki_root);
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
            related: self.wiki_open.clone(),
            show_detail: false,
        });
        let index = self.threads.len() - 1;
        self.active_thread = Some(index);
        self.open_view(ViewTab::Chat(index));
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
            if page.relative.to_lowercase().contains(&query)
                || page.title.to_lowercase().contains(&query)
            {
                hits.push(SearchHit::Wiki {
                    relative: page.relative.clone(),
                    label: page.title.clone(),
                });
            }
            for heading in &page.headings {
                if heading.to_lowercase().contains(&query) && heading != &page.title {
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
        for place in &self.places {
            if place.name.to_lowercase().contains(&query) {
                hits.push(SearchHit::World {
                    label: place.name.clone(),
                });
            }
        }
        hits
    }

    pub fn open_hit(&mut self, hit: &SearchHit) {
        self.search_open = false;
        match hit {
            SearchHit::Thread { index, .. } => {
                self.select_thread(*index);
                self.open_view(ViewTab::Chat(*index));
            }
            SearchHit::Wiki { relative, .. } => self.open_wiki_file(relative),
            SearchHit::Content { path } => {
                self.selected_content = Some(path.clone());
                if let Some(index) = self.content.paths.iter().position(|item| item == path) {
                    self.open_content(index);
                }
                self.open_view(ViewTab::Content);
            }
            SearchHit::World { label } => {
                if let Some(index) = self.places.iter().position(|place| &place.name == label) {
                    self.open_place = Some(index);
                }
                self.open_view(ViewTab::World);
            }
        }
    }

    pub fn open_content(&mut self, index: usize) {
        if let Some(path) = self.content.paths.get(index) {
            let path = path.clone();
            self.selected_content = Some(path.clone());
            self.side_asset = Some(path.clone());
            self.undo.push(format!("open {path}"));
        }
    }

    pub fn close_side(&mut self) {
        self.side_asset = None;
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
            self.settings_section = SettingsSection::Engine;
            self.open_view(ViewTab::Settings);
        }
    }

    pub fn close_map(&mut self) {
        self.selected_module = None;
        if self.map_open {
            if let Some(index) = self
                .views
                .iter()
                .position(|view| matches!(view, ViewTab::Settings))
            {
                self.close_view(index);
            }
        }
        self.map_open = false;
        self.selected_module = None;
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
    use crate::shell::{SettingsSection, WORLD_EMPTY};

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
        assert_eq!(studio.active_view(), Some(&ViewTab::Settings));
        assert_eq!(studio.settings_section, SettingsSection::Engine);
        studio.select_module("math");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.select_module("not-a-module");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.toggle_sidebar();
        assert!(studio.sidebar_tucked);
        studio.close_map();
        assert!(!studio.map_open);
        assert!(studio.selected_module.is_none());
        assert_eq!(studio.active_view(), Some(&ViewTab::Chat(0)));
        assert!(!studio
            .view_titles()
            .iter()
            .any(|title| title == "Output" || title == "Ask" || title == "Task"));
    }

    #[test]
    fn box_session_keeps_settings_play_and_content() {
        let mut studio = Studio::new();
        assert_eq!(studio.launcher.projects[0].name, "Eucalyptus");
        assert!(studio.launcher.projects[0].wiki_root.as_os_str().is_empty());
        assert!(studio.launcher.projects[0]
            .changes_path
            .as_os_str()
            .is_empty());
        assert!(studio.wiki_tree.is_empty());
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
                "World",
                "Content",
                "Interface",
                "Story",
                "Changes",
                "Wiki",
            ]
        );
        assert!(labels
            .iter()
            .all(|label| !matches!(*label, "Vehicles" | "Terrain" | "Cameras" | "Networking")));
        assert!(!groups[0].entries[0].disclosure && !groups[0].entries[0].action);
        assert!(groups[0].heading.is_none());
        let headings: Vec<_> = groups.iter().filter_map(|group| group.heading).collect();
        assert_eq!(headings, vec!["Game"]);
        let game = &groups[1].entries;
        assert!(game[0].disclosure && game[0].action);
        assert!(!game[1].disclosure && game[1].action && game[1].label == "Content");
        assert!(game[2].disclosure && game[3].disclosure);
        assert!(!game[4].disclosure && !game[4].action && game[4].label == "Changes");
        assert!(groups[2].entries[0].disclosure && groups[2].entries[0].action);
        let mut studio = Studio::new();
        assert!(studio.places.is_empty());
        assert!(studio.screens.is_empty());
        assert!(studio.chapters.is_empty());
        assert_eq!(studio.view_titles(), vec!["New chat".to_string()]);
        let views = studio.views.clone();
        studio.open_search();
        assert!(studio.search_open);
        assert_eq!(studio.views, views);
        studio.close_search();
        let paths = studio.content.paths.clone();
        studio.add_asset();
        assert_eq!(studio.content.paths, paths);
        assert_eq!(studio.active_view(), Some(&ViewTab::Content));
        studio.add_place();
        assert_eq!(studio.places[0].name, "Place");
        assert_eq!(studio.active_view(), Some(&ViewTab::World));
        assert!(studio.side_asset.is_none());
        assert!(studio.world_entries.is_empty());
        assert_eq!(WORLD_EMPTY, "The play space is not built yet.");
        assert!(studio.changes.is_empty());
        studio.new_chat();
        assert_eq!(studio.threads[0].title, "New chat");
        studio.activate_sidebar(SidebarItem::World);
        assert_eq!(studio.active_view(), Some(&ViewTab::World));
        studio.open_settings();
        assert_eq!(studio.active_view(), Some(&ViewTab::Settings));
        assert_eq!(studio.settings_section, SettingsSection::General);
        let settings = studio
            .views
            .iter()
            .position(|view| matches!(view, ViewTab::Settings))
            .unwrap();
        studio.close_view(settings);
        assert_eq!(studio.active_view(), Some(&ViewTab::World));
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
        assert_eq!(studio.active_thread, Some(1));
        assert_eq!(studio.active_view(), Some(&ViewTab::Chat(1)));
        assert!(!studio.search_open);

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
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("notes/note.md"), "# Kelp Heading\n").unwrap();
        let changes = dir.join("docs/engine-improvements.md");
        std::fs::write(
            &changes,
            "| Area | Recommendation | Why | Status |\n| --- | --- | --- | --- |\n| IO | Read ahead | Seek | Open |\n",
        )
        .unwrap();
        let mut studio = Studio::new();
        assert!(studio.wiki_root.as_os_str().is_empty());
        assert!(studio.changes.is_empty());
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
            .any(|page| page.title == "Kelp Heading" && page.relative == "notes/note.md"));
        assert!(studio
            .wiki_tree
            .iter()
            .any(|node| node.name == "notes" && node.dir));
        assert!(studio
            .wiki_tree
            .iter()
            .any(|node| node.name == "docs" && node.dir));
        assert_eq!(studio.changes.len(), 1);
        assert_eq!(studio.changes[0].area, "IO");
        assert!(studio.select(0));
        assert_eq!(studio.project_name(), "Eucalyptus");
        assert!(studio.wiki_root.as_os_str().is_empty());
        assert!(studio.wiki_tree.is_empty());
        assert!(studio.changes.is_empty());
        assert!(studio
            .wiki_pages
            .iter()
            .all(|page| page.title != "Kelp Heading"));
        assert!(!studio.select(9));
        assert_eq!(studio.launcher.selected, Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_content_uses_the_second_panel() {
        let mut studio = Studio::new();
        let index = studio
            .content
            .paths
            .iter()
            .position(|path| path == "meshes/box.gltf")
            .unwrap();
        studio.open_content(index);
        assert_eq!(studio.side_asset.as_deref(), Some("meshes/box.gltf"));
        assert_eq!(studio.undo.undo().as_deref(), Some("open meshes/box.gltf"));
        studio.close_side();
        assert!(studio.side_asset.is_none());
        assert!(studio
            .content
            .paths
            .iter()
            .any(|path| path == "meshes/box.gltf"));
    }
}
