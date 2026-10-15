use std::path::{Path, PathBuf};

pub const WORLD_EMPTY: &str = "The play space is not built yet.";
pub const CHANGES_EMPTY: &str = "Nothing waiting to accept.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarItem {
    Chat,
    Search,
    World,
    Content,
    Interface,
    Story,
    Changes,
    Wiki,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarEntry {
    pub label: &'static str,
    pub item: SidebarItem,
    /// Chevron and `SidebarMenuSub`. A row you are not in stays collapsed.
    pub disclosure: bool,
    /// `SidebarMenuAction` on the right of the row. Content has one and does not expand.
    pub action: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarGroup {
    pub heading: Option<&'static str>,
    pub entries: &'static [SidebarEntry],
}

pub(crate) const SIDEBAR_GROUPS: &[SidebarGroup] = &[
    SidebarGroup {
        heading: None,
        entries: &[
            SidebarEntry {
                label: "New Chat",
                item: SidebarItem::Chat,
                disclosure: false,
                action: false,
            },
            SidebarEntry {
                label: "Search",
                item: SidebarItem::Search,
                disclosure: false,
                action: false,
            },
        ],
    },
    SidebarGroup {
        heading: Some("Game"),
        entries: &[
            SidebarEntry {
                label: "World",
                item: SidebarItem::World,
                disclosure: true,
                action: true,
            },
            SidebarEntry {
                label: "Content",
                item: SidebarItem::Content,
                disclosure: false,
                action: true,
            },
            SidebarEntry {
                label: "Interface",
                item: SidebarItem::Interface,
                disclosure: true,
                action: true,
            },
            SidebarEntry {
                label: "Story",
                item: SidebarItem::Story,
                disclosure: true,
                action: true,
            },
            SidebarEntry {
                label: "Changes",
                item: SidebarItem::Changes,
                disclosure: false,
                action: false,
            },
        ],
    },
    SidebarGroup {
        heading: None,
        entries: &[SidebarEntry {
            label: "Wiki",
            item: SidebarItem::Wiki,
            disclosure: true,
            action: true,
        }],
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewTab {
    Chat(usize),
    World,
    Content,
    Interface,
    Story,
    Changes,
    WikiPage(String),
    Settings,
}

impl ViewTab {
    pub fn title(&self, threads: &[ChatThread], pages: &[WikiPage]) -> String {
        match self {
            ViewTab::Chat(index) => threads
                .get(*index)
                .map(|thread| thread.title.clone())
                .unwrap_or_else(|| "New chat".into()),
            ViewTab::Settings => "Settings".into(),
            ViewTab::WikiPage(relative) => pages
                .iter()
                .find(|page| &page.relative == relative)
                .map(|page| page.title.clone())
                .unwrap_or_else(|| "Wiki".into()),
            ViewTab::World => "World".into(),
            ViewTab::Content => "Content".into(),
            ViewTab::Interface => "Interface".into(),
            ViewTab::Story => "Story".into(),
            ViewTab::Changes => "Changes".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub person: bool,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatThread {
    pub title: String,
    pub messages: Vec<ChatMessage>,
    pub(crate) rename_on_first: bool,
    /// File, asset, or change this thread is about. The right panel stays closed until opened.
    pub related: Option<String>,
    pub show_detail: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiPage {
    pub relative: String,
    pub title: String,
    pub headings: Vec<String>,
}

/// One file or directory in the open project's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiNode {
    pub name: String,
    pub relative: String,
    pub dir: bool,
    pub children: Vec<WikiNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Display,
    Audio,
    Controls,
    Gameplay,
    World,
    Physics,
    Graphics,
    Network,
    Accessibility,
    Publishing,
    Editor,
    Account,
    Engine,
    Agents,
}

impl SettingsSection {
    pub const GAME: [SettingsSection; 11] = [
        SettingsSection::General,
        SettingsSection::Display,
        SettingsSection::Audio,
        SettingsSection::Controls,
        SettingsSection::Gameplay,
        SettingsSection::World,
        SettingsSection::Physics,
        SettingsSection::Graphics,
        SettingsSection::Network,
        SettingsSection::Accessibility,
        SettingsSection::Publishing,
    ];

    pub const APP: [SettingsSection; 4] = [
        SettingsSection::Editor,
        SettingsSection::Account,
        SettingsSection::Engine,
        SettingsSection::Agents,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsSection::General => "General",
            SettingsSection::Display => "Display",
            SettingsSection::Audio => "Audio",
            SettingsSection::Controls => "Controls",
            SettingsSection::Gameplay => "Gameplay",
            SettingsSection::World => "World",
            SettingsSection::Physics => "Physics",
            SettingsSection::Graphics => "Graphics",
            SettingsSection::Network => "Network",
            SettingsSection::Accessibility => "Accessibility",
            SettingsSection::Publishing => "Publishing",
            SettingsSection::Editor => "Editor",
            SettingsSection::Account => "Account",
            SettingsSection::Engine => "Engine",
            SettingsSection::Agents => "Agents",
        }
    }

    pub fn matches(self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty() || self.label().to_lowercase().contains(&query)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTool {
    Select,
    Move,
    Terrain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Markdown,
    Graph,
    Timeline,
    Text,
}

pub fn file_kind(relative: &str) -> FileKind {
    let ext = relative
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" => FileKind::Markdown,
        "timeline" | "cine" | "seq" => FileKind::Timeline,
        "graph" | "mat" | "material" | "vscript" | "anim" => FileKind::Graph,
        _ => FileKind::Text,
    }
}

pub fn markdown_links(text: &str) -> Vec<(String, String)> {
    let mut links = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '[' {
            index += 1;
            continue;
        }
        let Some(end_label) = chars[index + 1..].iter().position(|ch| *ch == ']') else {
            break;
        };
        let end_label = index + 1 + end_label;
        if end_label + 1 >= chars.len() || chars[end_label + 1] != '(' {
            index += 1;
            continue;
        }
        let Some(end_target) = chars[end_label + 2..].iter().position(|ch| *ch == ')') else {
            break;
        };
        let end_target = end_label + 2 + end_target;
        let label: String = chars[index + 1..end_label].iter().collect();
        let target: String = chars[end_label + 2..end_target].iter().collect();
        if !label.is_empty() && !target.is_empty() {
            links.push((label, target));
        }
        index = end_target + 1;
    }
    links
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRow {
    pub area: String,
    pub recommendation: String,
    pub why: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchHit {
    Thread { index: usize, label: String },
    Wiki { relative: String, label: String },
    Content { path: String },
    World { label: String },
}

impl SearchHit {
    pub fn label(&self) -> &str {
        match self {
            SearchHit::Thread { label, .. }
            | SearchHit::Wiki { label, .. }
            | SearchHit::World { label } => label,
            SearchHit::Content { path } => path,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameSettings {
    pub pin: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub volume: u32,
    pub confirm: String,
    pub back: String,
}

impl GameSettings {
    pub(crate) fn studio() -> Self {
        let window = mer_platform::studio_window();
        Self {
            pin: "Not pinned".into(),
            width: window.width,
            height: window.height,
            fullscreen: false,
            volume: 100,
            confirm: "Enter".into(),
            back: "Escape".into(),
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "Pin {}\nDisplay {}×{} fullscreen {}\nAudio volume {}\nConfirm {}\nBack {}",
            self.pin,
            self.width,
            self.height,
            if self.fullscreen { "on" } else { "off" },
            self.volume,
            self.confirm,
            self.back
        )
    }
}

pub(crate) fn section_for(tab: &ViewTab) -> Option<SidebarItem> {
    match tab {
        ViewTab::Chat(_) => Some(SidebarItem::Chat),
        ViewTab::World => Some(SidebarItem::World),
        ViewTab::Content => Some(SidebarItem::Content),
        ViewTab::Interface => Some(SidebarItem::Interface),
        ViewTab::Story => Some(SidebarItem::Story),
        ViewTab::Changes => Some(SidebarItem::Changes),
        ViewTab::WikiPage(_) => Some(SidebarItem::Wiki),
        ViewTab::Settings => None,
    }
}

pub fn chat_title(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let title: String = line.chars().take(24).collect();
    let title = title.trim();
    if title.is_empty() {
        "New chat".into()
    } else {
        title.to_string()
    }
}

pub fn parse_change_rows(markdown: &str) -> Vec<ChangeRow> {
    let mut rows = Vec::new();
    for line in markdown.lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect();
        if cells.is_empty() || cells.iter().all(|cell| cell.is_empty()) {
            continue;
        }
        if cells
            .iter()
            .all(|cell| cell.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        {
            continue;
        }
        if cells
            .first()
            .is_some_and(|cell| cell.eq_ignore_ascii_case("area"))
        {
            continue;
        }
        let cell = |index: usize| cells.get(index).cloned().unwrap_or_default();
        rows.push(ChangeRow {
            area: cell(0),
            recommendation: cell(1),
            why: cell(2),
            status: cell(3),
        });
    }
    rows
}

pub(crate) fn load_wiki(root: &Path) -> Vec<WikiPage> {
    let mut pages = Vec::new();
    if root.as_os_str().is_empty() || !root.is_dir() {
        return pages;
    }
    collect_pages(root, root, &mut pages);
    pages.sort_by(|left, right| left.relative.cmp(&right.relative));
    pages
}

fn collect_pages(root: &Path, dir: &Path, pages: &mut Vec<WikiPage>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if skip_tree_entry(&path) {
            continue;
        }
        if path.is_dir() {
            collect_pages(root, &path, pages);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let headings = markdown_headings(&text);
        let title = headings.first().cloned().unwrap_or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Wiki")
                .to_string()
        });
        pages.push(WikiPage {
            relative,
            title,
            headings,
        });
    }
}

pub(crate) fn load_wiki_tree(root: &Path) -> Vec<WikiNode> {
    if root.as_os_str().is_empty() || !root.is_dir() {
        return Vec::new();
    }
    read_tree(root, root)
}

fn read_tree(root: &Path, dir: &Path) -> Vec<WikiNode> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    let mut nodes = Vec::new();
    for entry in entries {
        let path = entry.path();
        if skip_tree_entry(&path) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.is_dir() {
            nodes.push(WikiNode {
                name: name.to_string(),
                relative,
                dir: true,
                children: read_tree(root, &path),
            });
        } else {
            nodes.push(WikiNode {
                name: name.to_string(),
                relative,
                dir: false,
                children: Vec::new(),
            });
        }
    }
    nodes.sort_by(|left, right| match (left.dir, right.dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => left.name.cmp(&right.name),
    });
    nodes
}

fn skip_tree_entry(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    name.starts_with('.') || name == "target"
}

fn markdown_headings(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                let heading = line.trim_start_matches('#').trim();
                if heading.is_empty() {
                    None
                } else {
                    Some(heading.to_string())
                }
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn list_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

pub(crate) fn safe_join(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() || relative.contains('\0') {
        return None;
    }
    let relative_path = Path::new(relative);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(root.join(relative_path))
}
