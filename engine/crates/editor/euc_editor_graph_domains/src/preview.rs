//! The material preview: a sphere, plane or cube drawn by the engine's renderer with the graph
//! being edited, read back as pixels for the studio's preview panel.
//!
//! [`PreviewRenderer`] does the work on whatever GPU adapter is present (lavapipe without a
//! GPU). [`MaterialPreview`] runs one on a worker thread, keeps only the newest request, and
//! hands back frames. A change to parameter defaults alone sets values on the preview instance
//! and does not compile again; any other change compiles through `euc_materials`.

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use euc_materials::{
    Material, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime, MaterialSettings,
    SharedRuntime,
};
use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    InstanceDesc, InstanceId, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

use crate::material::parameters_only;

const MATERIAL: &str = "graph.preview";
const INSTANCE: &str = "graph.preview.instance";
/// The longest a compile may take before the preview reports it.
const COMPILE_WAIT: Duration = Duration::from_secs(60);

/// What the preview draws the material on (`graph.preview.material_shape`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewShape {
    #[default]
    Sphere,
    Plane,
    Cube,
}

impl PreviewShape {
    pub fn parse(text: &str) -> Self {
        match text {
            "plane" => PreviewShape::Plane,
            "cube" => PreviewShape::Cube,
            _ => PreviewShape::Sphere,
        }
    }

    pub fn mesh(self) -> MeshData {
        match self {
            PreviewShape::Sphere => uv_sphere(0.8, 24, 48),
            PreviewShape::Plane => plane(0.75),
            PreviewShape::Cube => MeshData::cube(0.55),
        }
    }
}

/// A UV sphere with smooth normals and UVs.
pub fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..=rings {
        let v = ring as f32 / rings as f32;
        let theta = v * std::f32::consts::PI;
        for segment in 0..=segments {
            let u = segment as f32 / segments as f32;
            let phi = u * std::f32::consts::TAU;
            let n = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            mesh.positions.push(n.map(|c| c * radius));
            mesh.normals.push(n);
            mesh.uvs.push([u, v]);
        }
    }
    let row = segments + 1;
    for ring in 0..rings {
        for segment in 0..segments {
            let a = ring * row + segment;
            let b = a + row;
            // Counter-clockwise seen from outside.
            mesh.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    mesh
}

/// A square facing the camera (+Z), tilted back a little so lighting reads.
pub fn plane(half: f32) -> MeshData {
    let (c, s) = (0.35f32.cos(), 0.35f32.sin());
    let tilt = |x: f32, y: f32| [x * half, y * half * c, -y * half * s];
    MeshData {
        positions: vec![
            tilt(-1.0, -1.0),
            tilt(1.0, -1.0),
            tilt(1.0, 1.0),
            tilt(-1.0, 1.0),
        ],
        normals: vec![[0.0, s, c]; 4],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..MeshData::default()
    }
}

/// What showing a graph did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// The material compiled again; false when only parameter values changed.
    pub recompiled: bool,
}

/// Draws material graphs on a preview mesh.
pub struct PreviewRenderer {
    renderer: Renderer,
    runtime: SharedRuntime,
    size: u32,
    shape: Option<PreviewShape>,
    mesh: Option<InstanceId>,
    material: Option<(MaterialGraph, MaterialId)>,
    /// Times the material compiled.
    pub compiles: u64,
    /// Parameter values set without a compile.
    pub parameter_updates: u64,
}

impl PreviewRenderer {
    /// A renderer on the GPU adapter that is present, or an error saying there is none.
    pub fn new(size: u32) -> Result<Self, String> {
        let device =
            Device::headless().map_err(|e| format!("no GPU adapter for the preview: {e}"))?;
        let mut renderer =
            Renderer::new(&device, RendererDesc::default()).map_err(|e| e.to_string())?;
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                // Draw nothing until the real pipelines are ready, so the preview never shows
                // the fallback material.
                uber_fallback: false,
                ..MaterialSettings::default()
            },
        )
        .map_err(|e| e.to_string())?
        .shared();
        renderer
            .add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            renderer,
            runtime,
            size: size.clamp(32, 1024),
            shape: None,
            mesh: None,
            material: None,
            compiles: 0,
            parameter_updates: 0,
        })
    }

    /// Puts `graph` on the preview mesh. A graph that does not compile is an error, and the
    /// last good one stays.
    pub fn show(&mut self, graph: &MaterialGraph, shape: PreviewShape) -> Result<Shown, String> {
        let mut recompiled = false;
        {
            let mut rt = self
                .runtime
                .lock()
                .map_err(|_| "the preview stopped".to_string())?;
            match &self.material {
                None => {
                    rt.add_material(Material::new(MATERIAL, graph.clone()))
                        .map_err(|e| e.to_string())?;
                    let id = rt
                        .add_instance(
                            self.renderer.scene_mut(),
                            MaterialInstance::new(INSTANCE, MATERIAL),
                        )
                        .map_err(|e| e.to_string())?;
                    self.material = Some((graph.clone(), id));
                    self.compiles += 1;
                    recompiled = true;
                }
                Some((old, id)) if parameters_only(old, graph) => {
                    let id = *id;
                    for param in &graph.parameters {
                        let before = old.parameters.iter().find(|p| p.name == param.name);
                        if before.is_none_or(|p| p.default != param.default) {
                            rt.set_parameter(INSTANCE, &param.name, param.default.clone())
                                .map_err(|e| e.to_string())?;
                            self.parameter_updates += 1;
                        }
                    }
                    self.material = Some((graph.clone(), id));
                }
                Some((_, id)) => {
                    let id = *id;
                    rt.update_material(Material::new(MATERIAL, graph.clone()))
                        .map_err(|e| e.to_string())?;
                    self.material = Some((graph.clone(), id));
                    self.compiles += 1;
                    recompiled = true;
                }
            }
            rt.wait_idle(COMPILE_WAIT);
        }
        if self.shape != Some(shape) {
            if let Some(old) = self.mesh.take() {
                self.renderer.scene_mut().despawn(old);
            }
            let Some((_, material)) = &self.material else {
                return Err("no material".into());
            };
            let device = self.renderer.device().clone();
            let scene = self.renderer.scene_mut();
            let mesh = scene
                .meshes_mut()
                .upload(&device, &shape.mesh())
                .map_err(|e| e.to_string())?;
            let geometry = scene.meshes_mut().single(mesh).map_err(|e| e.to_string())?;
            let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
            desc.material = *material;
            self.mesh = Some(scene.spawn(desc).map_err(|e| e.to_string())?);
            self.shape = Some(shape);
        }
        Ok(Shown { recompiled })
    }

    /// Renders the preview: RGBA8, `size` by `size`, sRGB.
    pub fn render(&mut self) -> Result<Vec<u8>, String> {
        let view = View::perspective(
            ViewId(0),
            WorldPos(DVec3::new(0.0, 0.35, 2.6)),
            0.75,
            self.size,
            self.size,
        )
        .looking_at(WorldPos::ORIGIN);
        let views = [view];
        // The first frame after a change turns the material's feature flag on; the second
        // draws with it.
        for _ in 0..2 {
            self.renderer
                .render_and_capture(&views, views[0].id)
                .map_err(|e| e.to_string())?;
        }
        self.renderer
            .render_and_capture(&views, views[0].id)
            .map_err(|e| e.to_string())?
            .to_rgba8()
            .ok_or_else(|| "the preview's pixels are not RGBA8".to_string())
    }

    pub fn size(&self) -> u32 {
        self.size
    }
}

/// A finished preview frame.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFrame {
    /// The request it answers.
    pub ticket: u64,
    pub size: u32,
    /// RGBA8, sRGB, empty when it failed.
    pub rgba: Vec<u8>,
    pub recompiled: bool,
    /// From the request to the frame.
    pub took: Duration,
    /// Why there is no new picture: no GPU, or a graph that does not compile.
    pub problem: Option<String>,
}

struct Job {
    ticket: u64,
    graph: MaterialGraph,
    shape: PreviewShape,
    size: u32,
    at: Instant,
}

/// A [`PreviewRenderer`] on a worker thread.
pub struct MaterialPreview {
    jobs: Option<Sender<Job>>,
    frames: Receiver<PreviewFrame>,
    worker: Option<JoinHandle<()>>,
    next: u64,
}

impl Default for MaterialPreview {
    fn default() -> Self {
        Self::start()
    }
}

impl MaterialPreview {
    /// Starts the worker. It opens the GPU at the first request.
    pub fn start() -> Self {
        let (jobs, inbox) = channel::<Job>();
        let (outbox, frames) = channel();
        let worker = std::thread::Builder::new()
            .name("graph-material-preview".into())
            .spawn(move || work(inbox, outbox))
            .ok();
        Self {
            jobs: Some(jobs),
            frames,
            worker,
            next: 0,
        }
    }

    /// Asks for a frame of `graph`. Returns the request's ticket. Older requests still waiting
    /// are dropped.
    pub fn show(&mut self, graph: MaterialGraph, shape: PreviewShape, size: u32) -> u64 {
        self.next += 1;
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job {
                ticket: self.next,
                graph,
                shape,
                size,
                at: Instant::now(),
            });
        }
        self.next
    }

    /// The newest finished frame, if one arrived.
    pub fn poll(&self) -> Option<PreviewFrame> {
        let mut last = None;
        while let Ok(frame) = self.frames.try_recv() {
            last = Some(frame);
        }
        last
    }

    /// Waits for the frame answering `ticket`, for tests.
    pub fn wait(&self, ticket: u64, timeout: Duration) -> Option<PreviewFrame> {
        let until = Instant::now() + timeout;
        while Instant::now() < until {
            match self.frames.recv_timeout(until - Instant::now()) {
                Ok(frame) if frame.ticket >= ticket => return Some(frame),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for MaterialPreview {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn work(inbox: Receiver<Job>, outbox: Sender<PreviewFrame>) {
    let mut renderer: Option<PreviewRenderer> = None;
    let mut no_gpu: Option<String> = None;
    while let Ok(mut job) = inbox.recv() {
        // Only the newest request matters.
        loop {
            match inbox.try_recv() {
                Ok(newer) => job = newer,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let failed = |problem: String| PreviewFrame {
            ticket: job.ticket,
            size: job.size,
            rgba: Vec::new(),
            recompiled: false,
            took: job.at.elapsed(),
            problem: Some(problem),
        };
        if renderer
            .as_ref()
            .is_some_and(|r| r.size() != job.size.clamp(32, 1024))
        {
            renderer = None;
        }
        if renderer.is_none() && no_gpu.is_none() {
            match PreviewRenderer::new(job.size) {
                Ok(made) => renderer = Some(made),
                Err(why) => no_gpu = Some(why),
            }
        }
        let frame = match (&mut renderer, &no_gpu) {
            (Some(r), _) => match r
                .show(&job.graph, job.shape)
                .and_then(|shown| r.render().map(|rgba| (shown, rgba)))
            {
                Ok((shown, rgba)) => PreviewFrame {
                    ticket: job.ticket,
                    size: r.size(),
                    rgba,
                    recompiled: shown.recompiled,
                    took: job.at.elapsed(),
                    problem: None,
                },
                Err(why) => failed(why),
            },
            (None, Some(why)) => failed(why.clone()),
            (None, None) => failed("the preview did not start".into()),
        };
        if outbox.send(frame).is_err() {
            return;
        }
    }
}
