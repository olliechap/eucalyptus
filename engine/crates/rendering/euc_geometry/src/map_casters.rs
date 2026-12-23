//! Casters other features draw into shadow maps culled on the CPU (WPART-31).
//!
//! Lighting's own shadow maps (the sun's cascades and the spot and point maps) cull the GPU
//! scene's casters on the CPU and draw them, and the impostors they switch to (LGT-19), inside
//! one depth pass per map. A feature whose surfaces are not GPU scene instances (impostor
//! placement groups, world partition's HLOD proxy meshes) casts into the same maps through a
//! [`MapCasters`]: once a view and frame it culls its casters against every map and appends
//! what its draws read to one storage buffer the map owner uploads, then records each map's
//! draws inside that map's pass. The hook lives in geometry, which both lighting and the
//! features that cast depend on, so it adds no layer edge.

use std::sync::Arc;

use euc_math::{Vec3, WorldPos};
use euc_renderer::PassContext;
use euc_rhi::{BindGroup, BindGroupLayout, BindingResource, Buffer};

/// The shadow maps of one view, as a feature casting into them sees them.
#[derive(Clone, Copy, Debug)]
pub struct CasterMaps<'a> {
    pub frame: u64,
    /// The scene origin the maps' view uniforms and frustum planes are relative to.
    pub origin: WorldPos,
    /// The camera of the view the maps belong to, from `origin`.
    pub eye: Vec3,
    /// Whether that view has a perspective projection.
    pub perspective: bool,
    /// Each map's frustum planes (`ax + by + cz + d >= 0` inside), from `origin`, in the maps'
    /// order: the index a [`MapCasterPass::map`] names.
    pub planes: &'a [[[f32; 4]; 6]],
}

/// True when the sphere is not entirely outside any of `planes`: the test lighting culls its
/// own casters with.
pub fn sphere_in_planes(planes: &[[f32; 4]; 6], center: Vec3, radius: f32) -> bool {
    planes
        .iter()
        .all(|p| p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] >= -radius)
}

/// What a [`MapCasterDraws`] records one map's draws with, inside that map's depth-only render
/// pass (`Depth32Float`, reverse-Z, cleared to 0). The pipeline is the caller's to set; groups
/// bind through the pass's kept bind groups ([`PassContext::bind`], REND-53).
pub struct MapCasterPass<'a, 'p> {
    /// The map's pass: its encoder, and the bind groups kept across frames.
    pub ctx: &'a mut PassContext<'p>,
    /// The map, as an index into [`CasterMaps::planes`].
    pub map: usize,
    /// Group 0's layout: the renderer's view layout.
    pub view_layout: BindGroupLayout,
    /// Group 0's one entry: the map's view uniforms.
    pub view: BindingResource,
    /// Group 1: the GPU scene.
    pub scene: BindGroup,
    /// A storage buffer holding what [`MapCasters::cast`] appended, at the offsets it appended
    /// it at.
    pub data: Buffer,
}

impl MapCasterPass<'_, '_> {
    /// Binds the map's view uniforms at group `index`.
    pub fn bind_view(&mut self, index: u32) {
        self.ctx.bind_sequential(
            index,
            "shadow.caster_view",
            self.view_layout,
            [self.view.clone()],
        );
    }
}

/// One view's casters of a feature, culled against its maps.
pub trait MapCasterDraws: Send + Sync {
    /// Casters drawn, summed over every map.
    fn casters(&self) -> u32;
    /// Whether anything draws in map `map` (an index into [`CasterMaps::planes`]). A map whose
    /// still casters are kept (LGT-60) and that no moving caster touches is not drawn at all, so
    /// a hook that knows its maps should say. True by default.
    fn casts_in(&self, map: usize) -> bool {
        let _ = map;
        true
    }
    /// Records map `pass.map`'s draws.
    fn record(&self, pass: &mut MapCasterPass<'_, '_>);
    /// Render graph buffers the draws read as vertices, such as [`crate::SKINNED`], which a
    /// compute pass writes earlier in the frame (CHAR-21). The map's pass declares a vertex read
    /// of each one the graph has, so it runs after the writer and behind its barrier. None by
    /// default: a hook whose draws read only buffers outside the graph names nothing.
    fn reads(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

/// A feature's casters in shadow maps culled on the CPU.
pub trait MapCasters: Send + Sync {
    /// Culls this frame's casters against each of `maps` and appends what their draws read to
    /// `data` (padded first to the caller's own stride, so offsets in it are its own). `None`
    /// when nothing casts in any map.
    fn cast(&self, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> Option<Arc<dyn MapCasterDraws>>;
}

/// Pads `data` with zeros to a multiple of `stride` bytes and returns the index of the next
/// `stride`-byte record.
pub fn pad_to(data: &mut Vec<u8>, stride: usize) -> u32 {
    let rem = data.len() % stride;
    if rem != 0 {
        data.resize(data.len() + stride - rem, 0);
    }
    (data.len() / stride) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_lands_on_whole_records() {
        let mut data = vec![1u8; 20];
        assert_eq!(pad_to(&mut data, 48), 1);
        assert_eq!(data.len(), 48);
        assert_eq!(pad_to(&mut data, 48), 1);
        assert_eq!(pad_to(&mut data, 64), 1);
        assert_eq!(data.len(), 64);
        assert_eq!(pad_to(&mut Vec::new(), 16), 0);
    }
}
