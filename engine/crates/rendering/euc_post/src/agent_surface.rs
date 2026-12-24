//! `post_*`: the post stack a profile gives, and the post feature's exposure, GPU pass timings
//! and stage captures on this machine's adapter (POST-01). It lives here behind the `tools`
//! feature (POST-13); `euc_engine_mcp` registers it.
//!
//! `post_get_stack` reads the stack a profile installs. `post_pass_timings` and `post_capture`
//! render a small built-in scene through the post feature and return its GPU milliseconds per
//! pass, or one stage as a PNG, with the exposure the view settled on. On a software adapter
//! the timings say nothing about a frame budget.

use crate::color::srgb_encode;
use crate::{
    ExposureMode, ExposureReadout, PostFeature, PostHandle, PostProfile, PostStack, Stage,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::encode_png;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::{Device, DeviceType, Format, RhiError};
use serde_json::{json, Value};

/// Most frames `post_pass_timings` and `post_capture` render.
pub const MAX_POST_FRAMES: u64 = 30;
/// Width and height of the built-in scene's view.
pub const POST_VIEW_SIZE: u32 = 128;

/// Reads the post stack, and post's exposure, pass timings and stage captures.
pub struct PostSurface;

fn profile_arg() -> Value {
    json!({ "enum": ["single_player", "competitive", "cinematic", "editor"] })
}

fn profile(name: Option<&str>) -> (PostProfile, &'static str) {
    match name {
        Some("competitive") => (PostProfile::Competitive, "competitive"),
        Some("cinematic") => (PostProfile::Cinematic, "cinematic"),
        Some("editor") => (PostProfile::Editor, "editor"),
        _ => (PostProfile::SinglePlayer, "single_player"),
    }
}

fn stack_for(name: Option<&str>) -> (PostStack, &'static str) {
    let (profile, name) = profile(name);
    let mut stack = PostStack::default();
    stack.set_profile(profile);
    (stack, name)
}

fn lower(debug: impl std::fmt::Debug) -> String {
    format!("{debug:?}").to_lowercase()
}

fn stack_json(name: &str, s: &PostStack) -> Value {
    let exposure = match s.exposure.mode {
        ExposureMode::Auto {
            min_ev100,
            max_ev100,
            speed_up,
            speed_down,
        } => json!({
            "mode": "auto",
            "min_ev100": min_ev100,
            "max_ev100": max_ev100,
            "speed_up": speed_up,
            "speed_down": speed_down
        }),
        ExposureMode::Manual { ev100 } => json!({ "mode": "manual", "ev100": ev100 }),
        ExposureMode::PhysicalCamera(camera) => json!({
            "mode": "physical_camera",
            "iso": camera.iso,
            "shutter_s": camera.shutter_s,
            "aperture_f": camera.aperture_f
        }),
    };
    let g = &s.grade;
    json!({
        "profile": name,
        "exposure": {
            "mode": exposure,
            "compensation_ev": s.exposure.compensation_ev,
            "metering": lower(s.exposure.metering),
            "low_percent": s.exposure.low_percent,
            "high_percent": s.exposure.high_percent
        },
        "taa": {
            "enabled": s.taa.enabled,
            "gamma": s.taa.gamma,
            "max_history": s.taa.max_history
        },
        "bloom": {
            "enabled": s.bloom.enabled,
            "intensity": s.bloom.intensity,
            "threshold": s.bloom.threshold,
            "max_levels": s.bloom.max_levels
        },
        "grade": {
            "tonemapper": g.tonemapper.key(),
            "white_balance_k": g.white_balance_k,
            "tint": g.tint,
            "saturation": g.saturation,
            "contrast": g.contrast,
            "lut": g.lut.is_some(),
            "lut_size": s.lut_size,
            "color_levels": s.color_limit.levels,
            "color_dither": s.color_limit.dither
        },
        "access": {
            "sharpen": s.access.sharpen,
            "flash_limiter": s.access.flash_limiter,
            "colorblind_filter": lower(s.access.filter),
            "colorblind_strength": s.access.filter_strength,
            "colorblind_simulation": lower(s.access.simulation)
        },
        "dof": {
            "enabled": s.dof.enabled,
            "quality": s.dof.quality.key(),
            "focus_distance_m": s.dof.focus_distance_m,
            "aperture_f": s.dof.camera.aperture_f,
            "focal_length_mm": s.dof.camera.focal_length_mm,
            "max_coc": s.dof.max_coc
        },
        "motion_blur": {
            "enabled": s.motion_blur.enabled,
            "shutter_angle_deg": s.motion_blur.shutter_angle_deg,
            "max_blur": s.motion_blur.max_blur,
            "samples": s.motion_blur.samples
        },
        "lens": {
            "grain": s.lens.grain,
            "chromatic_aberration": s.lens.chromatic_aberration,
            "vignette": s.lens.vignette,
            "flare": s.lens.flare,
            "dirt": s.lens.dirt
        },
        "output": {
            "mode": s.output.mode.key(),
            "peak_nits": s.output.peak(),
            "paper_white_nits": s.output.paper_white_nits
        },
        "rules_hash": s.rules.as_ref().map(|r| format!("{:016x}", r.hash()))
    })
}

fn exposure_json(e: &ExposureReadout) -> Value {
    json!({
        "ev100": e.ev100,
        "exposure": e.exposure,
        "target_ev100": e.target_ev100,
        "metered_ev100": e.metered_ev100
    })
}

fn stage_arg() -> Value {
    json!({ "enum": ["pre_upscale", "post_upscale", "pre_grade", "final"] })
}

fn stage(name: &str) -> Option<Stage> {
    Some(match name {
        "pre_upscale" => Stage::PreUpscale,
        "post_upscale" => Stage::PostUpscale,
        "pre_grade" => Stage::PreGrade,
        "final" => Stage::Final,
        _ => return None,
    })
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn headless() -> Result<Device, ToolError> {
    match Device::headless() {
        Ok(device) => Ok(device),
        Err(RhiError::NoAdapter) => Err(ToolError::failed(
            "this machine has no GPU adapter, so there is nothing to render",
        )),
        Err(err) => Err(ToolError::failed(err.to_string())),
    }
}

/// A renderer with post, drawing a floor and a bright and a dark box.
struct PostScene {
    r: Renderer,
    post: PostHandle,
    view: View,
}

impl PostScene {
    fn new(device: &Device, stack: PostStack, captures: &[Stage]) -> Result<Self, ToolError> {
        let failed = |err: &dyn std::fmt::Display| ToolError::failed(err.to_string());
        let mut r = Renderer::new(device, RendererDesc::default()).map_err(|e| failed(&e))?;
        let feature = PostFeature::new();
        let post = feature.handle();
        post.set_stack(stack);
        post.request_capture(captures);
        r.add_feature(Box::new(feature)).map_err(|e| failed(&e))?;
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(device, &MeshData::cube(0.5))
            .map_err(|e| failed(&e))?;
        let cube = r
            .scene_mut()
            .meshes_mut()
            .single(mesh)
            .map_err(|e| failed(&e))?;
        for (center, size, color, emissive) in [
            (at(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0), 0.5, 0.0),
            (at(-1.0, 0.5, 0.0), Vec3::ONE, 0.9, 20.0),
            (at(1.0, 0.5, 0.0), Vec3::ONE, 0.05, 0.0),
        ] {
            let material = r.scene_mut().add_material(MaterialParams {
                base_color: [color, color, color, 1.0],
                emissive: [emissive; 3],
                ..MaterialParams::default()
            });
            let mut desc = InstanceDesc::new(cube, center);
            desc.scale = size;
            desc.material = material;
            r.scene_mut().spawn(desc).map_err(|e| failed(&e))?;
        }
        let view = View::perspective(
            ViewId(0),
            at(0.0, 3.0, 5.0),
            1.0,
            POST_VIEW_SIZE,
            POST_VIEW_SIZE,
        )
        .looking_at(WorldPos::ORIGIN);
        Ok(Self { r, post, view })
    }

    /// Renders one frame at 60 Hz; returns post's pass timings for it.
    fn frame(&mut self, index: u64) -> Result<Vec<(String, f64)>, ToolError> {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: index as f32 / 60.0,
            })
            .map_err(|e| ToolError::failed(e.to_string()))?;
        Ok(self.post.pass_timings(self.r.device()))
    }

    fn exposure(&self) -> Value {
        self.post
            .exposure(self.r.device(), self.view.id)
            .map_or(Value::Null, |e| exposure_json(&e))
    }
}

fn adapter(device: &Device) -> Value {
    let info = device.info();
    json!({
        "name": info.name,
        "software": info.device_type == DeviceType::Cpu,
        "timestamps": device.caps().timestamps_in_encoders
    })
}

/// RGBA8 of a captured stage: the output as it is, HDR stages clamped and sRGB-encoded.
fn rgba8(data: &euc_rhi::TextureData) -> Result<Vec<u8>, ToolError> {
    if matches!(data.format, Format::Rgba8Unorm | Format::Rgba8UnormSrgb) {
        return data
            .to_rgba8()
            .ok_or_else(|| ToolError::failed("the capture has no 8-bit texels"));
    }
    let texels = data
        .to_f32()
        .ok_or_else(|| ToolError::failed("the capture's format cannot be read"))?;
    Ok(texels
        .iter()
        .flat_map(|t| {
            let c = |v: f32| (srgb_encode(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8;
            [c(t[0]), c(t[1]), c(t[2]), 255]
        })
        .collect())
}

impl AgentSurface for PostSurface {
    fn namespace(&self) -> &'static str {
        "post"
    }

    fn summary(&self) -> &'static str {
        "The post stack a profile gives, and post's exposure, GPU pass timings and stage captures for a built-in scene on this machine."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "post_get_stack",
                "Read the post stack",
                "The post stack a profile installs (default single_player): exposure mode and metering, TAA, bloom, the grade with its tonemapper and LUT size, sharpening and the accessibility filters, and the hash of the profile's rules when it has any.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"access": {"type": "object", "properties": {"colorblind_filter": {"type": "string"}, "colorblind_simulation": {"type": "string"}, "colorblind_strength": {"type": "number"}, "flash_limiter": {"type": "boolean"}, "sharpen": {"type": "number"}}}, "bloom": {"type": "object", "properties": {"enabled": {"type": "boolean"}, "intensity": {"type": "number"}, "max_levels": {"type": "integer"}, "threshold": {"type": "number"}}}, "dof": {"type": "object", "properties": {"aperture_f": {"type": "number"}, "enabled": {"type": "boolean"}, "focal_length_mm": {"type": "number"}, "focus_distance_m": {"type": "number"}, "max_coc": {"type": "number"}, "quality": {"type": "string"}}}, "exposure": {"type": "object", "properties": {"compensation_ev": {"type": "number"}, "high_percent": {"type": "number"}, "low_percent": {"type": "number"}, "metering": {"type": "string"}, "mode": {"type": "object", "properties": {"max_ev100": {"type": "number"}, "min_ev100": {"type": "number"}, "mode": {"type": "string"}, "speed_down": {"type": "number"}, "speed_up": {"type": "number"}}}}}, "grade": {"type": "object", "properties": {"contrast": {"type": "number"}, "lut": {"type": "boolean"}, "lut_size": {"type": "integer"}, "saturation": {"type": "number"}, "tint": {"type": "number"}, "tonemapper": {"type": "string"}, "white_balance_k": {"type": "number"}}}, "lens": {"type": "object", "properties": {"chromatic_aberration": {"type": "boolean"}, "dirt": {"type": "boolean"}, "flare": {"type": "boolean"}, "grain": {"type": "boolean"}, "vignette": {"type": "boolean"}}}, "motion_blur": {"type": "object", "properties": {"enabled": {"type": "boolean"}, "max_blur": {"type": "number"}, "samples": {"type": "integer"}, "shutter_angle_deg": {"type": "number"}}}, "output": {"type": "object", "properties": {"mode": {"type": "string"}, "paper_white_nits": {"type": "number"}, "peak_nits": {"type": "number"}}}, "profile": {"type": "string"}, "rules_hash": {}, "taa": {"type": "object", "properties": {"enabled": {"type": "boolean"}, "gamma": {"type": "number"}, "max_history": {"type": "number"}}}}, "required": ["access", "bloom", "dof", "exposure", "grade", "lens", "motion_blur", "output", "profile", "rules_hash", "taa"]}))
            .input(json!({
                "type": "object",
                "properties": { "profile": profile_arg() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "post_pass_timings",
                "Post pass timings and exposure",
                "Renders a built-in scene (a floor, a bright and a dark box) through the post feature for a number of frames (default 4) with a profile's stack, on this machine's GPU, and returns each post pass's mean GPU milliseconds and the exposure the view reached. Software adapters time a CPU rasteriser, not a frame budget. Fails without an adapter; passes are empty without timestamp support.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"adapter": {"type": "object", "properties": {"name": {"type": "string"}, "software": {"type": "boolean"}, "timestamps": {"type": "boolean"}}}, "exposure": {"type": "object", "properties": {"ev100": {"type": "number"}, "exposure": {"type": "number"}, "metered_ev100": {"type": "number"}, "target_ev100": {"type": "number"}}}, "frames": {"type": "integer"}, "passes": {"type": "array", "items": {"type": "object", "properties": {"frames": {"type": "integer"}, "mean_ms": {"type": "number"}, "pass": {"type": "string"}}}}, "profile": {"type": "string"}}, "required": ["adapter", "exposure", "frames", "passes", "profile"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_POST_FRAMES },
                    "profile": profile_arg()
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "post_capture",
                "Capture a post stage",
                "Renders the built-in scene for a number of frames (default 4) and returns one stage of the last as a PNG: pre_upscale (the lit HDR post starts from), post_upscale (after TAA), pre_grade (after bloom) or final (the output). HDR stages are clamped to 0..1 and sRGB-encoded. Also returns the exposure the view reached.",
                Permission::Capture,
            )
            .output(serde_json::json!({"type": "object", "properties": {"adapter": {"type": "object", "properties": {"name": {"type": "string"}, "software": {"type": "boolean"}, "timestamps": {"type": "boolean"}}}, "exposure": {"type": "object", "properties": {"ev100": {"type": "number"}, "exposure": {"type": "number"}, "metered_ev100": {"type": "number"}, "target_ev100": {"type": "number"}}}, "format": {"type": "string"}, "frames": {"type": "integer"}, "height": {"type": "integer"}, "profile": {"type": "string"}, "stage": {"type": "string"}, "width": {"type": "integer"}}, "required": ["adapter", "exposure", "format", "frames", "height", "profile", "stage", "width"]}))
            .example("The final image", serde_json::json!({"stage": "final"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "stage": stage_arg(),
                    "frames": { "type": "integer", "minimum": 1, "maximum": MAX_POST_FRAMES },
                    "profile": profile_arg()
                },
                "required": ["stage"],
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
        let frames = args.u64("frames").unwrap_or(4).clamp(1, MAX_POST_FRAMES);
        let (stack, name) = stack_for(args.str("profile"));
        let value = match tool {
            "post_get_stack" => stack_json(name, &stack),
            "post_pass_timings" => {
                let device = headless()?;
                let mut scene = PostScene::new(&device, stack, &[])?;
                let mut sums: Vec<(String, f64, u32)> = Vec::new();
                for i in 0..frames {
                    for (pass, ms) in scene.frame(i)? {
                        match sums.iter_mut().find(|(p, _, _)| *p == pass) {
                            Some(entry) => {
                                entry.1 += ms;
                                entry.2 += 1;
                            }
                            None => sums.push((pass, ms, 1)),
                        }
                    }
                }
                json!({
                    "adapter": adapter(&device),
                    "profile": name,
                    "frames": frames,
                    "exposure": scene.exposure(),
                    "passes": sums
                        .iter()
                        .map(|(pass, total, n)| json!({
                            "pass": pass,
                            "mean_ms": total / f64::from(*n),
                            "frames": n
                        }))
                        .collect::<Vec<_>>()
                })
            }
            "post_capture" => {
                let stage_name = args.required_str("stage")?;
                let wanted = stage(stage_name).ok_or_else(|| {
                    ToolError::invalid(
                        "/stage",
                        "one of pre_upscale, post_upscale, pre_grade, final",
                    )
                })?;
                let device = headless()?;
                let mut scene = PostScene::new(&device, stack, &[wanted])?;
                for i in 0..frames {
                    scene.frame(i)?;
                }
                let data = scene
                    .post
                    .read_capture(&device, scene.view.id, wanted)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                let png = encode_png(data.width, data.height, &rgba8(&data)?)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                return Ok(ToolOutput::new(json!({
                    "stage": stage_name,
                    "profile": name,
                    "frames": frames,
                    "width": data.width,
                    "height": data.height,
                    "format": lower(data.format),
                    "exposure": scene.exposure(),
                    "adapter": adapter(&device)
                }))
                .with_image(Image::png(png)));
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    fn post_registry(grants: Grants) -> Registry {
        let mut registry = Registry::new(grants);
        registry.register(PostSurface).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
        registry.call(tool, &args, &CallContext::new("test"))
    }

    #[test]
    fn the_stack_follows_the_profile() {
        let mut registry = post_registry(Grants::read_only());
        let single = call(&mut registry, "post_get_stack", json!({}))
            .unwrap()
            .value;
        assert_eq!(single["profile"], "single_player");
        assert_eq!(
            single["access"]["sharpen"],
            f64::from(PostStack::default().access.sharpen)
        );
        assert!(single["rules_hash"].is_null());
        assert_eq!(single["exposure"]["mode"]["mode"], "auto");
        let competitive = call(
            &mut registry,
            "post_get_stack",
            json!({ "profile": "competitive" }),
        )
        .unwrap()
        .value;
        assert_eq!(competitive["profile"], "competitive");
        assert_eq!(competitive["rules_hash"].as_str().map(str::len), Some(16));
        assert!(call(&mut registry, "post_get_stack", json!({ "profile": 3 })).is_err());
    }

    #[test]
    fn timings_and_exposure_come_from_a_rendered_scene() {
        if Device::headless_for_test().is_none() {
            return;
        }
        let mut registry = post_registry(Grants::read_only());
        let out = call(&mut registry, "post_pass_timings", json!({ "frames": 3 }))
            .unwrap()
            .value;
        assert_eq!(out["frames"], 3);
        assert!(out["exposure"]["exposure"].as_f64().unwrap() > 0.0, "{out}");
        let passes = out["passes"].as_array().unwrap();
        if out["adapter"]["timestamps"] == true {
            assert!(
                passes
                    .iter()
                    .any(|p| p["pass"].as_str().unwrap().ends_with("post.tonemap")),
                "{out}"
            );
        }
        for p in passes {
            assert!(p["mean_ms"].as_f64().unwrap() >= 0.0);
        }
    }

    #[test]
    fn a_stage_capture_is_a_png_and_needs_the_capture_grant() {
        if Device::headless_for_test().is_none() {
            return;
        }
        let mut registry = post_registry(Grants::all());
        for stage in ["final", "pre_grade"] {
            let out = call(
                &mut registry,
                "post_capture",
                json!({ "stage": stage, "frames": 2 }),
            )
            .unwrap();
            assert_eq!(out.value["width"], POST_VIEW_SIZE);
            let image = out.images.first().expect("an image");
            assert_eq!(&image.bytes[..4], b"\x89PNG");
        }
        let bad = call(&mut registry, "post_capture", json!({ "stage": "lens" }));
        assert!(bad.is_err());
        let mut readers = post_registry(Grants::only([Permission::WorldRead]));
        assert!(call(&mut readers, "post_capture", json!({ "stage": "final" })).is_err());
    }
}
