use mer_agents::{IntentKind, Orchestrator, StubTurn};
use mer_asset_pipeline::{engine_content_dir, ImportedMesh, SourceLoader};
use mer_diagnostics::init_tracing;
use mer_ecs::{SystemDesc, World, WorldDesc};
use mer_io::{DirMount, Vfs};
use mer_kernel::{App, AppDesc, AppMode};
use mer_renderer::{draw_mesh, MeshCamera, MeshFrame, MeshLight};

use mer_editor_world::{move_unit_box_light, unit_box_light, PreviewLight, Viewport};

use crate::session::{ContentBrowser, CvarPanel, Inspector, Launcher, PieSession, UndoStack};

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
        let mut launcher = Launcher {
            projects: vec!["Eucalyptus".into()],
            selected: None,
        };
        launcher.select(0);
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
            launcher,
            inspector,
            cvars,
            pie: PieSession::default(),
            system_graph,
            system_names,
            system_conflicts,
            content: ContentBrowser {
                paths: vec!["meshes/box.gltf".into()],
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
            ecs,
        }
    }

    pub fn open_content(&mut self, index: usize) {
        if let Some(path) = self.content.paths.get(index) {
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

    #[test]
    fn project_shell_lists_launcher_inspector_cvars_and_the_system_graph() {
        let mut studio = Studio::new();
        assert_eq!(studio.launcher.projects, vec!["Eucalyptus".to_string()]);
        assert_eq!(studio.launcher.selected, Some(0));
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
        assert_eq!(studio.content.paths, vec!["meshes/box.gltf".to_string()]);
        assert_eq!(studio.content.template, "Empty");
        studio.open_content(0);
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
}
