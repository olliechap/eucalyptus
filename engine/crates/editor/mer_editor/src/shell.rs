use std::path::{Path, PathBuf};

pub const WORLD_EMPTY: &str = "The play space is not built yet.";
pub const CHANGES_EMPTY: &str = "Nothing waiting to accept.";
/// No sign-in yet. The sidebar footer uses this instead of a person's name.
pub const LOCAL_USER: &str = "Local";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarItem {
    Search,
    GameSettings,
    Wiki,
    World,
    Content,
    Changes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarEntry {
    pub label: &'static str,
    pub item: Option<SidebarItem>,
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
                item: None,
            },
            SidebarEntry {
                label: "Search",
                item: Some(SidebarItem::Search),
            },
        ],
    },
    SidebarGroup {
        heading: Some("Studio"),
        entries: &[
            SidebarEntry {
                label: "Game Settings",
                item: Some(SidebarItem::GameSettings),
            },
            SidebarEntry {
                label: "Wiki",
                item: Some(SidebarItem::Wiki),
            },
        ],
    },
    SidebarGroup {
        heading: Some("Game"),
        entries: &[
            SidebarEntry {
                label: "World",
                item: Some(SidebarItem::World),
            },
            SidebarEntry {
                label: "Content",
                item: Some(SidebarItem::Content),
            },
            SidebarEntry {
                label: "Changes",
                item: Some(SidebarItem::Changes),
            },
        ],
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewTab {
    Box,
    Engine,
    Search,
    GameSettings,
    Wiki,
    WikiPage(String),
    World,
    Content,
    Changes,
    Issues,
    Log,
}

impl ViewTab {
    pub fn title(&self, pages: &[WikiPage]) -> String {
        match self {
            ViewTab::Box => "Box".into(),
            ViewTab::Engine => "Engine".into(),
            ViewTab::Search => "Search".into(),
            ViewTab::GameSettings => "Game Settings".into(),
            ViewTab::Wiki => "Wiki".into(),
            ViewTab::WikiPage(relative) => pages
                .iter()
                .find(|page| &page.relative == relative)
                .map(|page| page.title.clone())
                .unwrap_or_else(|| "Wiki".into()),
            ViewTab::World => "World".into(),
            ViewTab::Content => "Content".into(),
            ViewTab::Changes => "Changes".into(),
            ViewTab::Issues => "Issues".into(),
            ViewTab::Log => "Log".into(),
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiPage {
    pub relative: String,
    pub title: String,
    pub headings: Vec<String>,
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

pub(crate) fn focus_for(tab: &ViewTab) -> Option<SidebarItem> {
    match tab {
        ViewTab::Search => Some(SidebarItem::Search),
        ViewTab::GameSettings => Some(SidebarItem::GameSettings),
        ViewTab::Wiki | ViewTab::WikiPage(_) => Some(SidebarItem::Wiki),
        ViewTab::World => Some(SidebarItem::World),
        ViewTab::Content => Some(SidebarItem::Content),
        ViewTab::Changes => Some(SidebarItem::Changes),
        ViewTab::Box | ViewTab::Engine | ViewTab::Issues | ViewTab::Log => None,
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

pub(crate) fn repo_wiki_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/game")
}

pub(crate) fn repo_changes_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../games/two-up/docs/engine-improvements.md")
}

pub(crate) fn load_wiki(root: &Path) -> Vec<WikiPage> {
    let Ok(read) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    let mut pages = Vec::new();
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let headings = markdown_headings(&text);
        let title = headings.first().cloned().unwrap_or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(name)
                .to_string()
        });
        pages.push(WikiPage {
            relative: name.to_string(),
            title,
            headings,
        });
    }
    pages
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
