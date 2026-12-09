//! `char_*`: the characters in a headless session, and a capture of the built-in twisted arm
//! skinned with linear blending and with dual quaternions (CHAR-06).
//!
//! It lives here behind the `tools` feature and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it.
//!
//! `char_list` reads the [`SkinnedCharacter`] components of a session's world. A session has
//! no renderer and no character meshes, so `char_capture` draws its own small scene on this
//! machine's adapter instead of drawing the session with stand-in meshes.

use std::sync::Arc;

use crate::{
    middle_ring_ratio, twist_arm_mesh, twist_pose, CharacterDesc, CharacterFeature, CharacterPose,
    SkinProfile, SkinnedCharacter, SkinningMethod,
};
use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::encode_png;
use euc_ecs::{Entity, QueryState, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_renderer::{math::instance_matrix, FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{Device, RhiError};
use serde_json::{json, Value};

/// Width and height of a capture.
pub const CHAR_VIEW_SIZE: u32 = 128;

/// Lists a session's characters and captures the twist comparison.
pub struct CharSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl CharSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

/// The session's characters, by entity.
fn list(world: &mut World, limit: usize) -> Vec<Value> {
    let mut query = QueryState::<(
        Entity,
        &SkinnedCharacter,
        Option<&WorldTransform>,
        Option<&CharacterPose>,
    )>::new(world);
    let mut out: Vec<(u64, Value)> = query
        .iter(world)
        .map(|(entity, c, transform, pose)| {
            let position = transform.map(|t| [t.position.0.x, t.position.0.y, t.position.0.z]);
            (
                entity.to_bits(),
                json!({
                    "entity": entity.to_bits(),
                    "mesh": c.mesh.0,
                    "position": position,
                    "scale": [c.scale.x, c.scale.y, c.scale.z],
                    "fade": c.fade,
                    "cast_shadow": c.cast_shadow,
                    "joints": pose.map_or(0, |p| p.rows.len()),
                    // One LOD until the LOD chain (CHAR-05).
                    "lod": "full"
                }),
            )
        })
        .collect();
    out.sort_by_key(|(bits, _)| *bits);
    out.into_iter().take(limit).map(|(_, v)| v).collect()
}

fn capture(twist_deg: f32) -> Result<ToolOutput, ToolError> {
    let device = match Device::headless() {
        Ok(device) => device,
        Err(RhiError::NoAdapter) => {
            return Err(ToolError::failed(
                "this machine has no GPU adapter, so there is nothing to render",
            ))
        }
        Err(err) => return Err(ToolError::failed(err.to_string())),
    };
    let failed = |err: &dyn std::fmt::Display| ToolError::failed(err.to_string());
    let mut r = Renderer::new(&device, RendererDesc::default()).map_err(|e| failed(&e))?;
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    r.add_feature(Box::new(feature)).map_err(|e| failed(&e))?;
    let mesh = twist_arm_mesh();
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.45, 0.4]).standard_material());
    let joints: Vec<_> = twist_pose(twist_deg.to_radians())
        .iter()
        .map(|t| instance_matrix(t, Vec3::ZERO))
        .collect();
    let methods = [SkinningMethod::Linear, SkinningMethod::DualQuat];
    let mut spawned = Vec::new();
    for (i, method) in methods.iter().enumerate() {
        let id = characters
            .add_mesh(&device, r.scene_mut(), &mesh)
            .map_err(|e| failed(&e))?;
        if *method != SkinningMethod::Linear {
            characters
                .set_mesh_skinning(id, Some(*method))
                .map_err(|e| failed(&e))?;
        }
        let x = if i == 0 { -0.4 } else { 0.4 };
        let character = characters
            .spawn(
                r.scene_mut(),
                CharacterDesc::new(id, material, WorldPos(DVec3::new(x, -1.0, 0.0))),
            )
            .map_err(|e| failed(&e))?;
        characters
            .set_pose(r.scene_mut(), character, &joints)
            .map_err(|e| failed(&e))?;
        spawned.push((*method, character));
    }
    let camera = View::perspective(
        ViewId(0),
        WorldPos(DVec3::new(0.0, 0.0, 3.0)),
        1.0,
        CHAR_VIEW_SIZE,
        CHAR_VIEW_SIZE,
    )
    .looking_at(WorldPos::ORIGIN);
    r.render(&FrameInput {
        views: std::slice::from_ref(&camera),
        time: 0.0,
    })
    .map_err(|e| failed(&e))?;
    let mut arms = Vec::new();
    for (method, id) in &spawned {
        let skinned = characters
            .read_skinned(&device, *id)
            .map_err(|e| failed(&e))?;
        let positions: Vec<Vec3> = skinned
            .iter()
            .map(|v| Vec3::new(v.position[0], v.position[1], v.position[2]))
            .collect();
        arms.push(json!({
            "method": method.as_str(),
            "middle_ring_ratio": middle_ring_ratio(&positions)
        }));
    }
    let data = r.capture(ViewId(0)).map_err(|e| failed(&e))?;
    let rgba = data
        .to_rgba8()
        .ok_or_else(|| ToolError::failed("the capture has no 8-bit texels"))?;
    let png = encode_png(data.width, data.height, &rgba).map_err(|e| failed(&e))?;
    let stats = characters.stats();
    Ok(ToolOutput::new(json!({
        "twist_deg": twist_deg,
        "width": data.width,
        "height": data.height,
        "methods": methods.iter().map(|m| m.as_str()).collect::<Vec<_>>(),
        "arms": arms,
        "drawn": [{ "view": 0, "characters": characters.drawn(ViewId(0)) }],
        "characters": stats.characters,
        "skinned_vertices": stats.skinned_vertices
    }))
    .with_image(Image::png(png)))
}

impl AgentSurface for CharSurface {
    fn namespace(&self) -> &'static str {
        "char"
    }

    fn summary(&self) -> &'static str {
        "The skinned characters in a session, and a capture of a twisted arm skinned with linear blending beside dual quaternions."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "char_list",
                "List characters",
                "The session's entities with a SkinnedCharacter: mesh id, position, scale, fade, whether it casts shadows, its pose's joint count and its LOD (always full until the LOD chain lands).",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"characters": {"type": "array"}, "session": {"type": "string"}}, "required": ["characters", "session"]}))
            .example("Characters in a session", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "char_capture",
                "Capture the twist comparison",
                "Renders the built-in arm twisted about its length on this machine's adapter: linear blending on the left, dual quaternions on the right. Returns each arm's middle cross-section against its rest size (1 keeps it, 0 collapses), the characters each view drew, the skinned vertices and the image.",
                Permission::Capture,
            )
            .output(serde_json::json!({"type": "object", "properties": {"arms": {"type": "array", "items": {"type": "object", "properties": {"method": {"type": "string"}, "middle_ring_ratio": {"type": "number"}}}}, "characters": {"type": "integer"}, "drawn": {"type": "array", "items": {"type": "object", "properties": {"characters": {"type": "integer"}, "view": {"type": "integer"}}}}, "height": {"type": "integer"}, "methods": {"type": "array", "items": {"type": "string"}}, "skinned_vertices": {"type": "integer"}, "twist_deg": {"type": "number"}, "width": {"type": "integer"}}, "required": ["arms", "characters", "drawn", "height", "methods", "skinned_vertices", "twist_deg", "width"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "twist_deg": { "type": "number", "minimum": 0, "maximum": 180 }
                },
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
        match tool {
            "char_list" => {
                let id = args.required_str("session")?;
                let limit = args.u64("limit").unwrap_or(100) as usize;
                let characters = self.sessions.with_session(id, |session| {
                    let world = session.require_mut::<World>("the world", "Open a session.")?;
                    Ok(list(world, limit))
                })?;
                Ok(json!({ "session": id, "characters": characters }).into())
            }
            "char_capture" => {
                let twist = args.f64("twist_deg").unwrap_or(160.0).clamp(0.0, 180.0);
                capture(twist as f32)
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}
