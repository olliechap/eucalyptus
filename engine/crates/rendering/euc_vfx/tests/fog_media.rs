//! Smoke in the fog (ENV-18) on whatever adapter is present (lavapipe in CI): a stand-in
//! publisher of the renderer's media contract (as the environment publishes it) clears a target
//! at `PreDepth` and keeps what writers add; VFX's `vfx.fog_media` adds a ball a particle of
//! each `FogMedium` emitter. The target is read back and held to the CPU twin
//! (`euc_vfx::fog_media::twin`). Each test returns early without an adapter.

mod common;

use std::sync::{Arc, Mutex};

use common::rig::{at, Rig};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, InsertionPoint, MediaGrid, PassKind, Projection,
    RenderFeature, RenderGraph, View, ViewKind, MEDIA_FROXEL_BYTES, MEDIA_GRID, MEDIA_TARGET,
};
use euc_rhi::{AccessScope, Buffer, BufferDesc, BufferUsage};
use euc_vfx::fog_media::twin;
use euc_vfx::{SpawnVfx, VfxInstanceId, VfxSeed, VfxSystem};

const SLICES: u32 = 16;
const FAR_M: f32 = 20.0;

/// The publisher's target and grid for the last view it built.
type Published = Arc<Mutex<Option<(Buffer, MediaGrid)>>>;

/// Publishes a media target per view: cleared at `PreDepth`, read at `Lighting` (as the fog's
/// light pass reads it) so the graph keeps every writer.
struct Publisher {
    out: Published,
    buffers: Option<(Buffer, Buffer, MediaGrid)>,
}

impl RenderFeature for Publisher {
    fn name(&self) -> &'static str {
        "test.media_publisher"
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let near_m = match view.projection {
            Projection::Perspective { near, .. } => near,
            _ => 0.0,
        };
        let grid = MediaGrid {
            dims: [view.width.div_ceil(16), view.height.div_ceil(16), SLICES],
            tile_px: 16,
            far_m: FAR_M,
            near_m,
            jitter: [0.0; 3],
        };
        if self.buffers.is_none_or(|(_, _, g)| g != grid) {
            let target = ctx
                .device
                .create_buffer(&BufferDesc::new(
                    "test.media_target",
                    grid.froxels() * MEDIA_FROXEL_BYTES,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
                ))
                .expect("target");
            let uniform = ctx
                .device
                .create_buffer(&BufferDesc::new(
                    "test.media_grid",
                    MediaGrid::BYTES,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ))
                .expect("grid");
            ctx.device
                .write_buffer(uniform, 0, &grid.to_bytes())
                .expect("write");
            self.buffers = Some((target, uniform, grid));
        }
        let (target, uniform, grid) = self.buffers.expect("buffers");
        *self.out.lock().unwrap() = Some((target, grid));
        graph.import_buffer(MEDIA_TARGET, target, AccessScope::SHADER_READ);
        graph.import_buffer(MEDIA_GRID, uniform, AccessScope::UNIFORM);
        graph.add_pass(
            "test.media_clear",
            InsertionPoint::PreDepth,
            PassKind::Copy,
            |pass| {
                let t = pass
                    .buffer(MEDIA_TARGET)
                    .map(|b| pass.write_buffer(b, BufferWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(b) = t.and_then(|t| ctx.buffer(t)) {
                        ctx.encoder.clear_buffer(b, 0, None);
                    }
                })
            },
        );
        graph.add_pass(
            "test.media_read",
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            |pass| {
                if let Some(b) = pass.buffer(MEDIA_TARGET) {
                    pass.read_buffer(b, BufferRead::Storage);
                }
                pass.side_effect();
                Box::new(|_| {})
            },
        );
    }
}

fn smoke_effect(medium: bool) -> VfxSystem {
    let fog = if medium {
        ", FogMedium(density_per_m: 0.4, albedo: (0.3, 0.35, 0.4))"
    } else {
        ""
    };
    VfxSystem::from_ron(&format!(
        "(version: 1, name: \"plume\", category: Ambient, bounds_m: 3.0, emitters: [(name: \
         \"smoke\", max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: 24), \
         Lifetime(min_s: 100.0, max_s: 100.0), ShapeSphere(radius_m: 0.8), \
         InitSize(min_m: 0.5, max_m: 1.2), \
         ColorOverLife(keys: [(0.0, (0.6, 0.6, 0.6, 0.5)), (1.0, (0.6, 0.6, 0.6, 0.1))]), \
         SizeOverLife(keys: [(0.0, 1.0), (1.0, 3.0)]){fog}])])"
    ))
    .expect("effect")
}

fn rig_with(published: Option<Published>) -> Option<Rig> {
    let extra: Vec<Box<dyn RenderFeature>> = published
        .map(|out| Box::new(Publisher { out, buffers: None }) as Box<dyn RenderFeature>)
        .into_iter()
        .collect();
    let rig = Rig::new(extra)?;
    rig.wait();
    Some(rig)
}

fn spawn(rig: &Rig, system: &VfxSystem) -> VfxInstanceId {
    let id = rig.vfx.load(system).expect("load");
    rig.vfx
        .spawn(SpawnVfx::new(id, at(0.0, 0.9, -0.6), VfxSeed(11)))
        .expect("spawn")
}

fn read_target(rig: &Rig, published: &Published) -> (Vec<[u32; 4]>, MediaGrid) {
    let (target, grid) = published.lock().unwrap().expect("published");
    let bytes = rig
        .r
        .device()
        .read_buffer(target, 0, grid.froxels() * MEDIA_FROXEL_BYTES)
        .expect("read");
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    (words.as_chunks::<4>().0.to_vec(), grid)
}

/// Still smoke particles fill the target as the twin says: every froxel's four words within
/// 1% (or a few fixed-point units, each particle's contribution being rounded on its own) of
/// the CPU splat over the particles read back, frame after frame (the publisher's clear holds).
#[test]
fn smoke_particles_fill_the_media_target() {
    let published = Published::default();
    let Some(mut rig) = rig_with(Some(published.clone())) else {
        return;
    };
    let system = smoke_effect(true);
    let id = spawn(&rig, &system);
    let compiled = system.compile().expect("compile");
    let emitter = &compiled.emitters[0];
    let mut filled = 0;
    for k in 0..4 {
        rig.frame(k);
        if k < 2 {
            // Frame 0 (time 0) steps nothing and frame 1 spawns; the splat reads the particles
            // the last frame's steps left, so frame 2 is the first with smoke.
            let (got, _) = read_target(&rig, &published);
            assert!(got.iter().all(|w| *w == [0; 4]), "frame {k}");
            continue;
        }
        let (got, grid) = read_target(&rig, &published);
        // The particles as the splat saw them: last frame's, which a still effect keeps,
        // aged by this frame's step.
        let samples = rig.particles(id);
        assert_eq!(samples.len(), 24);
        let step = 1.0 / 60.0;
        let balls: Vec<_> = samples
            .iter()
            .filter_map(|p| {
                let mut p = *p;
                p.age -= step;
                twin::ball(emitter, &p)
            })
            .collect();
        let eye = rig.view.position.relative_to(rig.r.scene().origin());
        let want = twin::splat(&grid, &rig.view, eye, &balls);
        filled = 0;
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            filled += usize::from(w[0] > 0);
            for c in 0..4 {
                let (a, b) = (g[c] as f64, w[c] as f64);
                assert!(
                    (a - b).abs() <= 8.0 + 0.01 * b,
                    "frame {k}, froxel {i}, word {c}: {g:?} vs {w:?}"
                );
            }
        }
    }
    assert!(filled >= 4, "only {filled} froxels hold smoke");
}

/// An emitter without `FogMedium` adds nothing, and without a publisher a smoke emitter draws
/// as before (the pass has nothing to write and is culled).
#[test]
fn only_fog_medium_emitters_write_and_only_where_published() {
    let published = Published::default();
    let Some(mut rig) = rig_with(Some(published.clone())) else {
        return;
    };
    spawn(&rig, &smoke_effect(false));
    for k in 0..3 {
        rig.frame(k);
    }
    let (got, _) = read_target(&rig, &published);
    assert!(got.iter().all(|w| *w == [0; 4]));

    let Some(mut bare) = rig_with(None) else {
        return;
    };
    let id = spawn(&bare, &smoke_effect(true));
    for k in 0..3 {
        bare.frame(k);
    }
    assert_eq!(bare.particles(id).len(), 24);
}
