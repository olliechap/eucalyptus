//! The rain occlusion map (ENV-34): the scene seen from straight above, for whatever must know
//! what stands under a roof. `euc_renderer`'s `rain_occlusion.rs` is the contract; this draws
//! and publishes.
//!
//! While something falls at the main view's eye, or the ground there is still wet or white from
//! it, the feature adds one orthographic shadow view that looks straight down
//! ([`RAIN_MAP_VIEW`]). Every feature that casts shadows draws into it unasked, and
//! [`RAIN_MAP_PASS`] keeps its depth as world heights. A map lasts until the eye has moved 32 m
//! from where it was drawn or a second has passed on the world's clock, at the clock's own
//! scale: without a [`WorldClock`] only moving draws a new one. In dry weather there is no view, no pass and no texture.

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    BuildContext, GraphTexture, InsertionPoint, PassKind, PrepareContext, RainMap, RenderError,
    RenderGraph, TextureRead, View, ViewId, ViewKind, RAIN_MAP_M, RAIN_MAP_OPEN, RAIN_MAP_SIDE,
    RAIN_OCCLUSION, RAIN_PARAMS, SHADOW_DEPTH,
};
use euc_rhi::{
    AccessScope, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, ShaderStages, StoreOp, Texture,
    TextureDesc, TextureState, TextureUsage,
};

use euc_weather::WorldClock;

use crate::wetness::WetnessParams;

/// The view that looks down on the rain. Its id is far from any a game gives its own views.
pub const RAIN_MAP_VIEW: ViewId = ViewId(0x454E_5652);
/// Keeps the depth of [`RAIN_MAP_VIEW`] as world heights.
pub const RAIN_MAP_PASS: &str = "env.rain_map";

/// How far the eye goes from where the map was drawn before it is drawn again.
const REDRAW_M: f64 = 32.0;
/// Seconds a map lasts, however fast the game's day runs.
const REDRAW_S: f64 = 1.0;
/// The view stands this far over the eye and looks twice as deep.
const REACH_M: f32 = 512.0;

const MAP_WGSL: &str = r#"
@group(1) @binding(0) var depth_tex: texture_depth_2d;
// The view's height in the world, and how deep it looks.
@group(1) @binding(1) var<uniform> reach: vec4<f32>;

@fragment
fn fs_rain_map(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let depth = textureLoad(depth_tex, vec2<i32>(pos.xy), 0);
    // Reverse-Z over an orthographic view: 1 at the view, 0 where nothing was drawn.
    let height = reach.x - (1.0 - depth) * reach.y;
    return vec4<f32>(select(reach.z, height, depth > 0.0), 0.0, 0.0, 1.0);
}
"#;

#[derive(Clone, Copy)]
struct Pipeline {
    handle: PipelineHandle,
    layout: BindGroupLayout,
}

#[derive(Clone, Copy)]
struct Targets {
    map: Texture,
    /// [`RainMap::to_bytes`] for the readers, and the pass's own uniform.
    params: Buffer,
    reach: Buffer,
}

/// A map drawn, or about to be.
#[derive(Clone, Copy)]
struct Drawn {
    map: RainMap,
    eye: WorldPos,
    clock_s: f64,
}

#[derive(Default)]
pub(crate) struct RainOcclusion {
    pipeline: Option<Pipeline>,
    targets: Option<Targets>,
    /// Whether the world has weather, so the pipeline is there before the first drop.
    weather: bool,
    /// Whether this frame wants a map, and what falls.
    wanted: bool,
    rates: [f32; 2],
    /// Seconds the world's clock has run, with the game's time scale taken out, and what it
    /// said last.
    clock_s: f64,
    game_s: Option<f64>,
    /// The map the texture holds.
    held: Option<Drawn>,
    /// The map this frame's view draws.
    drawing: Option<Drawn>,
    /// The texture in this frame's graph: one resource for every view, so the graph knows the
    /// state each leaves it in.
    in_graph: Option<GraphTexture>,
    maps: u64,
}

impl RainOcclusion {
    /// Takes the frame's weather at the eye. `lies` is whether open ground there is wet or white
    /// and drawn so.
    pub fn extract(
        &mut self,
        weather: bool,
        params: &WetnessParams,
        lies: bool,
        clock: Option<&WorldClock>,
    ) {
        self.weather = weather;
        self.rates = [params.rain_rate_mmph, params.snow_rate_mmph];
        self.wanted = weather && (lies || self.rates.iter().any(|r| *r > 0.0));
        let now = clock.map(WorldClock::seconds);
        if let (Some(clock), Some(now), Some(then)) = (clock, now, self.game_s) {
            let scale = clock.effective_time_scale();
            if scale > 0.0 {
                self.clock_s += ((now - then).abs() / scale).min(REDRAW_S);
            }
        }
        self.game_s = now;
    }

    /// Adds the view when the frame needs a new map about the first main or editor view's eye.
    pub fn extra_views(&mut self, views: &[View], out: &mut Vec<View>) {
        self.drawing = None;
        if !self.wanted || self.pipeline.is_none() {
            return;
        }
        let of = |kind| views.iter().find(|v| v.kind == kind);
        let Some(eye) = of(ViewKind::Main)
            .or_else(|| of(ViewKind::Editor))
            .map(|v| v.position)
            .filter(|eye| eye.0.x.is_finite() && eye.0.y.is_finite() && eye.0.z.is_finite())
        else {
            return;
        };
        let fresh = self.held.is_some_and(|held| {
            self.clock_s - held.clock_s < REDRAW_S && held.eye.distance(eye) < REDRAW_M
        });
        if fresh {
            return;
        }
        let map = RainMap::about(eye);
        let half = f64::from(RAIN_MAP_M) * 0.5;
        let mut from = eye;
        from.0.x = map.corner[0] + half;
        from.0.y += f64::from(REACH_M);
        from.0.z = map.corner[1] + half;
        let mut view = View::shadow(
            RAIN_MAP_VIEW,
            from,
            RAIN_MAP_M,
            2.0 * REACH_M,
            RAIN_MAP_SIDE,
        );
        // Down, with +X to the right and +Z down the map.
        view.rotation = Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2);
        // First of all views: whatever this frame draws reads the map this frame draws.
        out.insert(0, view);
        self.drawing = Some(Drawn {
            map,
            eye,
            clock_s: self.clock_s,
        });
    }

    /// Makes what the frame needs, frees it once the weather has dried, and writes the uniforms.
    pub fn prepare(&mut self, ctx: &PrepareContext<'_>) -> Result<(), RenderError> {
        self.in_graph = None;
        if self.weather && self.pipeline.is_none() {
            self.pipeline = Some(Pipeline::new(ctx)?);
        }
        if !self.wanted {
            self.free(ctx.device);
            return Ok(());
        }
        let Some(drawn) = self.drawing.or(self.held) else {
            return Ok(());
        };
        let targets = match self.targets {
            Some(targets) => targets,
            None => *self.targets.insert(Targets::new(ctx.device)?),
        };
        let map = RainMap {
            rain_mmph: self.rates[0],
            snow_mmph: self.rates[1],
            ..drawn.map
        };
        ctx.device
            .write_buffer(targets.params, 0, &map.to_bytes(ctx.scene.origin()))?;
        if let Some(drawn) = &self.drawing {
            let top = drawn.eye.0.y as f32 + REACH_M;
            let reach: Vec<u8> = [top, 2.0 * REACH_M, RAIN_MAP_OPEN, 0.0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            ctx.device.write_buffer(targets.reach, 0, &reach)?;
        }
        Ok(())
    }

    /// The pass in the map's own view; in any other view but shadows, the map under its names.
    pub fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(targets) = self.targets else {
            return;
        };
        if view.kind != ViewKind::Shadow {
            if self.wanted && self.held.is_some() {
                match self.in_graph {
                    Some(map) => graph.alias_texture(RAIN_OCCLUSION, map),
                    None => {
                        let state = TextureState::ShaderRead;
                        let map = graph.import_texture(RAIN_OCCLUSION, targets.map, state);
                        graph.export_texture(map, state);
                        self.in_graph = Some(map);
                    }
                }
                graph.import_buffer(RAIN_PARAMS, targets.params, AccessScope::UNIFORM);
            }
            return;
        }
        let (Some(pipeline), Some(drawing)) = (self.pipeline, self.drawing) else {
            return;
        };
        if view.id != RAIN_MAP_VIEW || graph.texture(SHADOW_DEPTH).is_none() {
            return;
        }
        let map = graph.import_texture(RAIN_OCCLUSION, targets.map, TextureState::Undefined);
        graph.export_texture(map, TextureState::ShaderRead);
        self.in_graph = Some(map);
        let view_layout = ctx.view_layout;
        graph.add_pass(
            RAIN_MAP_PASS,
            // The first point after the shadow views' depth: passes run by point and then by view,
            // and the readers' uniform already says where the new map lies.
            InsertionPoint::MaterialClassify,
            PassKind::Raster,
            move |pass| {
                let depth = pass
                    .texture(SHADOW_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(map) = pass.texture(RAIN_OCCLUSION) {
                    let open = [f64::from(RAIN_MAP_OPEN), 0.0, 0.0, 0.0];
                    pass.color_target(0, map, LoadOp::Clear(open), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(depth), Some(view)) =
                        (depth.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline.handle);
                    ctx.bind_sequential(
                        0,
                        "env.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.bind_sequential(
                        1,
                        RAIN_MAP_PASS,
                        pipeline.layout,
                        [
                            BindingResource::Texture(depth),
                            BindingResource::buffer(targets.reach),
                        ],
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
        self.held = Some(drawing);
        self.maps += 1;
    }

    /// Maps drawn so far, and the bytes the map takes now.
    pub fn counters(&self) -> [(&'static str, u64); 2] {
        let side = u64::from(RAIN_MAP_SIDE);
        let bytes = self.targets.map_or(0, |_| side * side * 4);
        [("env.rain_maps", self.maps), ("env.rain_map_bytes", bytes)]
    }

    pub fn free(&mut self, device: &Device) {
        self.held = None;
        self.drawing = None;
        if let Some(targets) = self.targets.take() {
            device.destroy_texture(targets.map);
            device.destroy_buffer(targets.params);
            device.destroy_buffer(targets.reach);
        }
    }
}

impl Pipeline {
    fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let entries = [BindingType::DEPTH_2D, BindingType::UniformBuffer]
            .into_iter()
            .zip(0..)
            .map(|(ty, slot)| BindGroupLayoutEntry::new(slot, ShaderStages::FRAGMENT, ty))
            .collect();
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(RAIN_MAP_PASS, entries))?;
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{MAP_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new(RAIN_MAP_PASS, ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_rain_map"));
        desc.color_targets = vec![ColorTarget::new(Format::R32Float)];
        desc.layouts = vec![ctx.view_layout, layout];
        let handle = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        Ok(Self { handle, layout })
    }
}

impl Targets {
    fn new(device: &Device) -> Result<Self, RenderError> {
        let uniform = |label: &str, bytes: u64| {
            device.create_buffer(&BufferDesc::new(
                label,
                bytes,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
        };
        Ok(Self {
            map: device.create_texture(&TextureDesc::d2(
                RAIN_OCCLUSION,
                RAIN_MAP_SIDE,
                RAIN_MAP_SIDE,
                Format::R32Float,
                TextureUsage::SAMPLED | TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
            ))?,
            params: uniform(RAIN_PARAMS, RainMap::BYTES)?,
            reach: uniform("env.rain_reach", 16)?,
        })
    }
}
