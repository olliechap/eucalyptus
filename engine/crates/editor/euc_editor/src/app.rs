//! The window, the GPU and the event loop. Everything drawn comes from `euc_editor::Studio`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use euc_editor::{studio_window, Studio};
use euc_platform::window_attributes;
use euc_rhi::{ClearColor, Gpu};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

pub fn run(root: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = StudioLoop {
        root,
        window: None,
        state: None,
        next_frame: None,
        wake: event_loop.create_proxy(),
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct StudioLoop {
    root: PathBuf,
    window: Option<Arc<Window>>,
    state: Option<FrameState>,
    /// When egui asked to be drawn again, for animations and polling the project.
    next_frame: Option<Instant>,
    /// Wakes the loop when another thread asks for a frame, such as the agents' link when a
    /// call arrives.
    wake: EventLoopProxy<()>,
}

struct FrameState {
    gpu: Gpu,
    egui: egui_winit::State,
    ctx: egui::Context,
    studio: Studio,
}

impl ApplicationHandler for StudioLoop {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let ctx = egui::Context::default();
        let wake = self.wake.clone();
        ctx.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() {
                let _ = wake.send_event(());
            }
        });
        let studio = Studio::new(&ctx, &self.root);
        let window = match event_loop
            .create_window(window_attributes(&studio_window(&studio.project.name)))
        {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("euc_editor: could not open a window: {err}");
                event_loop.exit();
                return;
            }
        };
        let size = window.inner_size();
        let gpu = match Gpu::new(Arc::clone(&window), (size.width, size.height)) {
            Ok(gpu) => gpu,
            Err(err) => {
                eprintln!("euc_editor: the GPU did not start: {err}");
                event_loop.exit();
                return;
            }
        };
        // The World page draws levels with the same device as the window.
        let mut studio = studio;
        studio.world.device = Some(gpu.device().clone());
        let egui = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        window.request_redraw();
        self.window = Some(window);
        self.state = Some(FrameState {
            gpu,
            egui,
            ctx,
            studio,
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let (Some(window), Some(state)) = (self.window.clone(), self.state.as_mut()) else {
            return;
        };
        let response = state.egui.on_window_event(&window, &event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                state.gpu.resize((size.width, size.height));
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let raw = state.egui.take_egui_input(&window);
                let full = state.ctx.run_ui(raw, |ui| state.studio.show(ui));
                state
                    .egui
                    .handle_platform_output(&window, full.platform_output.clone());
                let delay = full
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .map(|output| output.repaint_delay);
                let canvas = state.studio.palette.canvas;
                let clear = ClearColor {
                    r: f64::from(canvas.r()) / 255.0,
                    g: f64::from(canvas.g()) / 255.0,
                    b: f64::from(canvas.b()) / 255.0,
                    a: 1.0,
                };
                if let Err(err) = state.gpu.render(clear, &state.ctx, full) {
                    eprintln!("euc_editor: frame: {err}");
                }
                self.next_frame = match delay {
                    Some(delay) if delay.is_zero() => {
                        window.request_redraw();
                        None
                    }
                    Some(delay) => Instant::now().checked_add(delay),
                    None => None,
                };
            }
            _ => {
                if response.repaint {
                    window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match self.next_frame {
            Some(at) if at <= Instant::now() => {
                self.next_frame = None;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}
