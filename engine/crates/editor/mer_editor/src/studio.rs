use mer_agents::{IntentKind, Orchestrator, StubTurn};
use mer_diagnostics::init_tracing;
use mer_kernel::{App, AppDesc, AppMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarSection {
    Project,
    Log,
    Problems,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogLine {
    Person(String),
    Agent(String),
}

pub struct Studio {
    pub kind: IntentKind,
    pub draft: String,
    pub sidebar_tucked: bool,
    /// Right pane (results, or module detail while the map is open).
    pub right_open: bool,
    pub map_open: bool,
    pub selected_module: Option<String>,
    pub section: SidebarSection,
    pub log: Vec<LogLine>,
    pub latest: Option<StubTurn>,
    pub agents: Orchestrator,
    pub kernel_ticks: u64,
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
        Self {
            kind: IntentKind::Ask,
            draft: String::new(),
            sidebar_tucked: false,
            right_open: true,
            map_open: false,
            selected_module: None,
            section: SidebarSection::Project,
            log: Vec::new(),
            latest: None,
            agents: Orchestrator::new(),
            kernel_ticks: app.clock().tick().0,
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_tucked = !self.sidebar_tucked;
    }

    pub fn toggle_right(&mut self) {
        self.right_open = !self.right_open;
    }

    pub fn toggle_map(&mut self) {
        self.map_open = !self.map_open;
        if !self.map_open {
            self.selected_module = None;
        }
    }

    pub fn close_map(&mut self) {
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
        let turn = self.agents.submit(&prompt, self.kind);
        self.log.push(LogLine::Person(prompt));
        self.log.push(LogLine::Agent(turn.reply.clone()));
        self.latest = Some(turn);
        self.section = SidebarSection::Log;
    }
}

impl Default for Studio {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn map_toggle_and_selection() {
        let mut studio = Studio::new();
        studio.toggle_map();
        assert!(studio.map_open);
        studio.select_module("math");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.select_module("not-a-module");
        assert_eq!(studio.selected_module.as_deref(), Some("math"));
        studio.toggle_sidebar();
        assert!(studio.sidebar_tucked);
        assert!(studio.right_open);
        studio.toggle_right();
        assert!(!studio.right_open);
        studio.close_map();
        assert!(!studio.map_open);
        assert!(studio.selected_module.is_none());
    }
}
