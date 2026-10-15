use std::sync::Arc;

use mer_editor::{show, studio_window, Studio};
use mer_platform::window_attributes;
use mer_rhi::{ClearColor, Gpu};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = EditorLoop {
        window: None,
        state: None,
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct EditorLoop {
    window: Option<Arc<Window>>,
    state: Option<FrameState>,
}

struct FrameState {
    gpu: Gpu,
    egui: egui_winit::State,
    ctx: egui::Context,
    studio: Studio,
}

impl ApplicationHandler for EditorLoop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = match event_loop.create_window(window_attributes(&studio_window())) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("mer_editor: could not open a window: {err}");
                event_loop.exit();
                return;
            }
        };
        let size = window.inner_size();
        let gpu = match Gpu::new(Arc::clone(&window), (size.width, size.height)) {
            Ok(gpu) => gpu,
            Err(err) => {
                eprintln!("mer_editor: wgpu clear could not start: {err}");
                event_loop.exit();
                return;
            }
        };
        let ctx = egui::Context::default();
        let egui = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        self.window = Some(window);
        self.state = Some(FrameState {
            gpu,
            egui,
            ctx,
            studio: Studio::new(),
        });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let response = state.egui.on_window_event(&window, &event);
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            if key.state == ElementState::Pressed && key.logical_key == Key::Named(NamedKey::Escape)
            {
                state.studio.close_map();
                window.request_redraw();
            }
        }
        if response.consumed {
            window.request_redraw();
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                state.gpu.resize((size.width, size.height));
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let raw = state.egui.take_egui_input(&window);
                let full = state.ctx.run_ui(raw, |ui| show(ui, &mut state.studio));
                state
                    .egui
                    .handle_platform_output(&window, full.platform_output.clone());
                let repaint_now = full
                    .viewport_output
                    .values()
                    .any(|output| output.repaint_delay.is_zero());
                if let Err(err) = state.gpu.render(ClearColor::STUDIO_NIGHT, &state.ctx, full) {
                    eprintln!("mer_editor: frame: {err}");
                } else if repaint_now {
                    // A menu's first frame only measures itself. egui asks for
                    // another frame; draw it without waiting for the next input.
                    window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseWheel { .. } => {
                window.request_redraw();
            }
            _ => {
                if response.repaint {
                    window.request_redraw();
                }
            }
        }
    }
}
