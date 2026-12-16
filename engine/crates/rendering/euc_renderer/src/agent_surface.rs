//! `render_*`: the renderer's debug views, frame captures, render graph dumps and GPU pass
//! timings, for agents (REND-08).
//!
//! It lives here behind the `tools` feature and reaches sessions through the host's
//! [`SessionAccess`]; `euc_engine_mcp` registers it. Every tool renders the built-in shared test
//! scene ([`SharedScene`]: a floor, a crate, a sphere, a sign seen from behind, a skinned bar,
//! a mirrored glowing cube and a fence) on this machine's adapter: sessions do not extract
//! their worlds to a renderer yet. The debug view is a session's choice
//! ([`render_set_debug_view`](RenderSurface), `r.debug_view`), the only thing the tools change.

use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_rhi::{Device, DeviceCaps, DeviceType, RhiError};
use serde_json::{json, Value};

use crate::test_scene::{SharedScene, SHARED_SCENE_SIZE};
use crate::{DebugView, FrameInput, Renderer, RendererDesc, View};

/// Most frames `render_pass_timings` renders.
pub const MAX_TIMING_FRAMES: u64 = 60;
/// The largest side `render_capture_frame` draws.
pub const MAX_CAPTURE_SIZE: u64 = 2048;
/// `r.debug_view` choices the renderer does not draw yet.
pub const UNBUILT_DEBUG_VIEWS: [&str; 1] = ["cluster_ids"];

/// A session's `r.debug_view`, set by `render_set_debug_view`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderDebugView(pub DebugView);

/// Debug views, captures, graph dumps and pass timings over the shared test scene. A clone
/// shares the sessions and the device.
#[derive(Clone)]
pub struct RenderSurface {
    sessions: Arc<dyn SessionAccess>,
    /// One headless device for every call (REND-55): each call's renderer and scene free what
    /// they made when the call ends, so the device holds no more after N calls than after one.
    /// Opened on the first call that needs it, and opened again if it is lost.
    device: Arc<Mutex<Option<Device>>>,
}

impl RenderSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self {
            sessions,
            device: Arc::new(Mutex::new(None)),
        }
    }

    /// The device the rendering tools draw on, opened on first use; a lost one is replaced.
    pub fn device(&self) -> Result<Device, ToolError> {
        let mut cached = self
            .device
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(device) = cached.as_ref().filter(|d| !d.is_lost()) {
            return Ok(device.clone());
        }
        let device = match Device::headless() {
            Ok(device) => device,
            Err(RhiError::NoAdapter) => {
                return Err(ToolError::failed(
                    "this machine has no GPU adapter, so there is nothing to render",
                ))
            }
            Err(err) => return Err(ToolError::failed(err.to_string())),
        };
        *cached = Some(device.clone());
        Ok(device)
    }

    /// The adapter's caps and description, or `None` without an adapter.
    fn adapter(&self) -> Option<(DeviceCaps, Value)> {
        let device = self.device().ok()?;
        Some((device.caps().clone(), adapter(&device)))
    }

    fn debug_view(&self, session: &str) -> Result<DebugView, ToolError> {
        self.sessions.with_session(session, |s| {
            Ok(s.get::<RenderDebugView>().copied().unwrap_or_default().0)
        })
    }
}

fn failed(err: impl std::fmt::Display) -> ToolError {
    ToolError::failed(err.to_string())
}

/// Whether an adapter with `caps` draws `view`: line mode for the wireframe, timestamps inside
/// encoders for the GPU timings.
fn supported(caps: &DeviceCaps, view: DebugView) -> bool {
    match view {
        DebugView::Wireframe => caps.wireframe,
        DebugView::GpuTimings => caps.timestamps_in_encoders,
        _ => true,
    }
}

/// A renderer with the shared test scene, showing `view`.
fn scene(device: &Device, view: DebugView) -> Result<(Renderer, SharedScene), ToolError> {
    let mut renderer = Renderer::new(device, RendererDesc::default()).map_err(failed)?;
    let shared = SharedScene::build(device, renderer.scene_mut()).map_err(failed)?;
    renderer.set_debug_view(view);
    Ok((renderer, shared))
}

fn adapter(device: &Device) -> Value {
    let info = device.info();
    json!({
        "name": info.name,
        "backend": format!("{:?}", info.backend).to_lowercase(),
        "software": info.device_type == DeviceType::Cpu,
    })
}

fn frame(renderer: &mut Renderer, view: &View) -> Result<(), ToolError> {
    renderer
        .render(&FrameInput {
            views: std::slice::from_ref(view),
            time: 0.0,
        })
        .map(|_| ())
        .map_err(failed)
}

/// The graph dump of the last frame, with each pass's measured `gpu_us` where `timings` has it.
fn dump(renderer: &Renderer, timings: &[(String, f64)]) -> Result<Value, ToolError> {
    let text = renderer
        .graph_json()
        .ok_or_else(|| ToolError::failed("no frame was rendered"))?;
    let mut graph: Value = serde_json::from_str(text).map_err(failed)?;
    if let Some(passes) = graph["passes"].as_array_mut() {
        for pass in passes {
            let name = pass["name"].as_str().unwrap_or_default();
            if let Some((_, ms)) = timings.iter().find(|(p, _)| p == name) {
                pass["gpu_us"] = json!((ms * 1000.0).round());
                pass["measured"] = json!(true);
            } else {
                pass["measured"] = json!(false);
            }
        }
    }
    Ok(graph)
}

/// A view's legend: each colour's meaning and its sRGB colour as `#rrggbb`.
fn legend_json(legend: &[(&str, [u8; 3])]) -> Value {
    legend
        .iter()
        .map(|(meaning, [r, g, b])| json!({ "meaning": meaning, "color": format!("#{r:02x}{g:02x}{b:02x}") }))
        .collect()
}

/// The frame report's counter rows (REND-45): `{name, value}` for each feature that reports
/// its counters, such as the virtual texture feature's `vt.*`. The shared test scene adds no
/// such feature, so it has none; a renderer with one lists them.
fn counter_rows(report: &crate::FrameReport) -> Value {
    report
        .counters
        .iter()
        .map(|row| json!({ "name": row.name(), "value": row.value }))
        .collect()
}

fn view_names() -> Value {
    json!(DebugView::ALL.iter().map(|v| v.key()).collect::<Vec<_>>())
}

impl AgentSurface for RenderSurface {
    fn namespace(&self) -> &'static str {
        "render"
    }

    fn summary(&self) -> &'static str {
        "The renderer's debug views, frame captures, render graph dumps and GPU pass timings, drawn from the built-in shared test scene on this machine's adapter. The debug view is set per session."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session_only = json!({
            "type": "object",
            "properties": { "session": session_arg() },
            "required": ["session"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "render_debug_views",
                "List debug views",
                "Every `r.debug_view` value with whether the renderer draws it and whether this machine's adapter can (the wireframe needs line mode, the GPU timings overlay needs timestamps), and the view a session shows when `session` is given.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"adapter": {"type": ["object", "null"], "properties": {"backend": {"type": "string"}, "name": {"type": "string"}, "software": {"type": "boolean"}}}, "session_view": {}, "views": {"type": "array", "items": {"type": "object", "properties": {"built": {"type": "boolean"}, "supported": {"type": ["boolean", "null"]}, "view": {"type": "string"}, "legend": {"type": "array", "items": {"type": "object"}}}}}}, "required": ["adapter", "session_view", "views"]}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "render_set_debug_view",
                "Set the debug view",
                "Sets the debug view a session's captures, graph dumps and timings draw with (`r.debug_view`): `none` for the lit frame, a G-buffer channel, IDs, overdraw, mip level, wireframe or the GPU timings overlay. Nothing else changes.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "session": {"type": "string"}, "supported": {"type": ["boolean", "null"]}, "view": {"type": "string"}}, "required": ["ok", "session", "supported", "view"]}))
            .example("Show normals", serde_json::json!({"session": "s1", "view": "normals"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "view": { "enum": DebugView::ALL.iter().map(|v| v.key()).collect::<Vec<_>>() }
                },
                "required": ["session", "view"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "render_capture_frame",
                "Capture a frame",
                "Renders the shared test scene with the session's debug view at a size (default 124 by 92) and returns it as a PNG, with a sidecar: the view, frame, jitter, exposure, build and adapter. Writes nothing to disk.",
                Permission::Capture,
            )
            .output(serde_json::json!({"type": "object", "properties": {"session": {"type": "string"}, "sidecar": {"type": "object", "properties": {"adapter": {"type": ["object", "null"], "properties": {"backend": {"type": "string"}, "name": {"type": "string"}, "software": {"type": "boolean"}}}, "build": {"type": "string"}, "debug_view": {"type": "string"}, "exposure": {"type": "number"}, "format": {"type": "string"}, "frame": {"type": "integer"}, "jitter": {"type": "array", "items": {"type": "number"}}, "view": {"type": "object", "properties": {"height": {"type": "integer"}, "id": {"type": "integer"}, "width": {"type": "integer"}}}}}}, "required": ["session", "sidecar"]}))
            .example("Capture a frame", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "width": { "type": "integer", "minimum": 8, "maximum": MAX_CAPTURE_SIZE },
                    "height": { "type": "integer", "minimum": 8, "maximum": MAX_CAPTURE_SIZE }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "render_graph_dump",
                "Dump the render graph",
                "Renders the shared test scene with the session's debug view and returns that frame's render graph: passes with their insertion point, inputs, outputs, barriers and GPU microseconds (measured where the adapter has timestamps), resources with lifetimes and aliasing, and culled passes.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"counters": {"type": "array"}, "debug_view": {"type": "string"}, "graph": {"type": "object", "properties": {"allocated_bytes": {"type": "integer"}, "frame": {"type": "integer"}, "passes": {"type": "array", "items": {"type": "object", "properties": {"barriers": {"type": "array"}, "culled": {"type": "boolean"}, "gpu_us": {"type": "number"}, "inputs": {"type": "array"}, "measured": {"type": "boolean"}, "name": {"type": "string"}, "outputs": {"type": "array"}, "point": {"type": "string"}, "queue": {"type": "string"}, "view": {"type": "integer"}}}}, "resources": {"type": "array", "items": {"type": "object", "properties": {"aliased_with": {"type": "array"}, "desc": {"type": "string"}, "first": {"type": "integer"}, "last": {"type": "integer"}, "name": {"type": "string"}, "slot": {"type": ["null", "integer"]}}}}, "transient_bytes": {"type": "integer"}}}, "session": {"type": "string"}}, "required": ["counters", "debug_view", "graph", "session"]}))
            .example("The render graph", serde_json::json!({"session": "s1"}))
            .input(session_only.clone()),
            ToolDesc::new(
                "render_pass_timings",
                "Render pass timings",
                "Renders the shared test scene with the session's debug view for a number of frames (default 8) on this machine's GPU and returns each pass's mean and 99th percentile GPU milliseconds, in recording order. Software adapters time a CPU rasteriser, not a frame budget. Passes are empty without timestamp support.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"adapter": {"type": ["object", "null"], "properties": {"backend": {"type": "string"}, "name": {"type": "string"}, "software": {"type": "boolean"}}}, "debug_view": {"type": "string"}, "frames": {"type": "integer"}, "passes": {"type": "array", "items": {"type": "object", "properties": {"frames": {"type": "integer"}, "gpu_ms_mean": {"type": "number"}, "gpu_ms_p99": {"type": "number"}, "pass": {"type": "string"}}}}, "session": {"type": "string"}, "timestamps": {"type": "boolean"}}, "required": ["adapter", "debug_view", "frames", "passes", "session", "timestamps"]}))
            .example("Pass timings", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_TIMING_FRAMES }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "render_debug_views" => {
                let shown = match args.str("session") {
                    Some(id) => Some(self.debug_view(id)?),
                    None => None,
                };
                let adapter = self.adapter();
                let mut views: Vec<Value> = DebugView::ALL
                    .iter()
                    .map(|v| {
                        let mut row = json!({
                            "view": v.key(),
                            "built": true,
                            "supported": adapter.as_ref().map(|(caps, _)| supported(caps, *v)),
                        });
                        if let Some(legend) = v.legend() {
                            row["legend"] = legend_json(legend);
                        }
                        row
                    })
                    .collect();
                views.extend(
                    UNBUILT_DEBUG_VIEWS
                        .iter()
                        .map(|key| json!({ "view": key, "built": false, "supported": false })),
                );
                json!({
                    "views": views,
                    "session_view": shown.map(DebugView::key),
                    "adapter": adapter.map(|(_, info)| info),
                })
            }
            "render_set_debug_view" => {
                let id = args.required_str("session")?;
                let key = args.required_str("view")?;
                let view = DebugView::from_key(key).ok_or_else(|| {
                    ToolError::invalid(
                        "/view",
                        format!(
                            "`{key}` is not a debug view the renderer draws; pick one of {}",
                            view_names()
                        ),
                    )
                })?;
                self.sessions.with_session(id, |s| {
                    *s.get_or_insert_with(RenderDebugView::default) = RenderDebugView(view);
                    Ok(())
                })?;
                let supported = self.adapter().map(|(caps, _)| supported(&caps, view));
                json!({ "ok": true, "session": id, "view": key, "supported": supported })
            }
            "render_capture_frame" => {
                let id = args.required_str("session")?;
                let debug = self.debug_view(id)?;
                let width = args.u64("width").unwrap_or(u64::from(SHARED_SCENE_SIZE.0));
                let height = args.u64("height").unwrap_or(u64::from(SHARED_SCENE_SIZE.1));
                let (width, height) = (
                    width.clamp(8, MAX_CAPTURE_SIZE) as u32,
                    height.clamp(8, MAX_CAPTURE_SIZE) as u32,
                );
                let device = self.device()?;
                let (mut renderer, _) = scene(&device, debug)?;
                let mut view = SharedScene::view(0);
                (view.width, view.height) = (width, height);
                (view.output_width, view.output_height) = (width, height);
                let image = renderer
                    .render_and_capture(std::slice::from_ref(&view), view.id)
                    .map_err(failed)?;
                let rgba = image
                    .to_rgba8()
                    .ok_or_else(|| ToolError::failed("the capture is not in an 8-bit format"))?;
                let png = euc_asset_pipeline::encode_png(width, height, &rgba).map_err(failed)?;
                let sidecar = json!({
                    "view": { "id": view.id.0, "width": width, "height": height },
                    "debug_view": debug.key(),
                    "frame": renderer.frame() - 1,
                    "jitter": [view.jitter[0], view.jitter[1]],
                    "exposure": 1.0,
                    "build": euc_diagnostics::release_id(),
                    "adapter": adapter(&device),
                    "format": "png",
                });
                return Ok(
                    ToolOutput::new(json!({ "session": id, "sidecar": sidecar }))
                        .with_image(Image::png(png)),
                );
            }
            "render_graph_dump" => {
                let id = args.required_str("session")?;
                let debug = self.debug_view(id)?;
                let device = self.device()?;
                let (mut renderer, _) = scene(&device, debug)?;
                renderer.set_pass_timing(true);
                let view = SharedScene::view(0);
                frame(&mut renderer, &view)?;
                let timings = renderer
                    .wait_pass_timings()
                    .map(|(_, t)| t.to_vec())
                    .unwrap_or_default();
                json!({
                    "session": id,
                    "debug_view": debug.key(),
                    "graph": dump(&renderer, &timings)?,
                    "counters": counter_rows(renderer.last_report()),
                })
            }
            "render_pass_timings" => {
                let id = args.required_str("session")?;
                let debug = self.debug_view(id)?;
                let frames = args.u64("frames").unwrap_or(8).clamp(1, MAX_TIMING_FRAMES);
                let device = self.device()?;
                let (mut renderer, _) = scene(&device, debug)?;
                renderer.set_pass_timing(true);
                let view = SharedScene::view(0);
                // Each frame waits for its own timings, so every frame counts once.
                let mut samples: Vec<(String, Vec<f64>)> = Vec::new();
                for _ in 0..frames {
                    frame(&mut renderer, &view)?;
                    let Some((_, passes)) = renderer.wait_pass_timings() else {
                        continue;
                    };
                    for (pass, ms) in passes {
                        match samples.iter_mut().find(|(name, _)| name == pass) {
                            Some((_, list)) => list.push(*ms),
                            None => samples.push((pass.clone(), vec![*ms])),
                        }
                    }
                }
                let passes: Vec<Value> = samples
                    .into_iter()
                    .map(|(pass, mut list)| {
                        list.sort_by(f64::total_cmp);
                        let mean = list.iter().sum::<f64>() / list.len() as f64;
                        let p99 = list
                            [((list.len() as f64 * 0.99).ceil() as usize).clamp(1, list.len()) - 1];
                        json!({
                            "pass": pass,
                            "gpu_ms_mean": mean,
                            "gpu_ms_p99": p99,
                            "frames": list.len(),
                        })
                    })
                    .collect();
                json!({
                    "session": id,
                    "debug_view": debug.key(),
                    "adapter": adapter(&device),
                    "timestamps": device.caps().timestamps_in_encoders,
                    "frames": frames,
                    "passes": passes,
                })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}
