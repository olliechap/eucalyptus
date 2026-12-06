//! REND-46: a view no longer drawn frees its per-view state. A view absent from the frame's
//! views for `VIEW_KEEP_FRAMES` frames has its view uniform, previous camera and graph histories
//! freed, and every feature is told (`RenderFeature::forget_view`) so it frees its own. A view
//! drawn round-robin within the grace keeps all of it. GPU tests return early when there is no
//! adapter.

use std::sync::{Arc, Mutex};

use euc_renderer::test_scene::SharedScene;
use euc_renderer::{
    BuildContext, FrameInput, GraphTextureDesc, InsertionPoint, PassKind, PipelineKind,
    RenderFeature, RenderGraph, Renderer, RendererDesc, RendererSettings, TextureRead, View,
    ViewId, ViewKind, VIEW_KEEP_FRAMES,
};
use euc_rhi::{Device, Format, LoadOp, StoreOp, Texture};

const SECOND: ViewId = ViewId(7);

#[derive(Default)]
struct Seen {
    /// Each view's history textures, every handle a frame saw, without repeats.
    history: Vec<(ViewId, Texture)>,
    /// Views the renderer said were gone, in order.
    forgotten: Vec<ViewId>,
}

/// A feature with a history texture per view, as TAA or an HZB has, that records what it sees.
struct Historian(Arc<Mutex<Seen>>);

impl RenderFeature for Historian {
    fn name(&self) -> &'static str {
        "test.historian"
    }

    fn forget_view(&mut self, _device: &Device, view: ViewId) {
        self.0.lock().unwrap().forgotten.push(view);
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let history = graph.history_texture(
            view.id,
            "test.history",
            GraphTextureDesc::new(8, 8, Format::Rgba8Unorm),
        );
        let seen = Arc::clone(&self.0);
        let id = view.id;
        graph.add_pass(
            "test.history",
            InsertionPoint::Post,
            PassKind::Raster,
            move |pass| {
                pass.read_texture(history.previous, TextureRead::Sampled);
                pass.color_target(0, history.current, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                Box::new(move |ctx| {
                    let mut seen = seen.lock().unwrap();
                    for t in [history.previous, history.current] {
                        if let Some(texture) = ctx.texture(t)
                            && !seen.history.contains(&(id, texture))
                        {
                            seen.history.push((id, texture));
                        }
                    }
                    if ctx.begin_render_pass() {
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    seen: Arc<Mutex<Seen>>,
    first: View,
    second: View,
}

impl Rig {
    fn new(device: &Device, pipeline: PipelineKind) -> Self {
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut r = Renderer::new(device, desc).expect("renderer");
        let seen = Arc::new(Mutex::new(Seen::default()));
        r.add_feature(Box::new(Historian(Arc::clone(&seen))))
            .expect("historian");
        SharedScene::build(device, r.scene_mut()).expect("scene");
        let first = SharedScene::view(0);
        let mut second = SharedScene::view(1);
        second.id = SECOND;
        Self {
            r,
            seen,
            first,
            second,
        }
    }

    fn frame(&mut self, both: bool) {
        let views = if both {
            vec![self.first.clone(), self.second.clone()]
        } else {
            vec![self.first.clone()]
        };
        self.r
            .render(&FrameInput {
                views: &views,
                time: 0.0,
            })
            .expect("frame");
    }

    /// The device's live textures and buffers, once the GPU is done and destroys have run.
    fn live(&self) -> (u32, u32) {
        let device = self.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    }

    /// Textures and buffers the device has made since it was opened.
    fn made(&self) -> (u64, u64) {
        let m = self.r.device().memory_report();
        (m.textures_created, m.buffers_created)
    }

    fn second_history(&self) -> Vec<Texture> {
        let seen = self.seen.lock().unwrap();
        seen.history
            .iter()
            .filter(|(id, _)| *id == SECOND)
            .map(|(_, t)| *t)
            .collect()
    }

    fn forgotten(&self) -> Vec<ViewId> {
        self.seen.lock().unwrap().forgotten.clone()
    }
}

#[test]
fn a_view_no_longer_drawn_frees_its_state_after_the_grace() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let mut rig = Rig::new(&device, pipeline);
        // One view until the pool has settled: these are the one-view counts.
        for _ in 0..=VIEW_KEEP_FRAMES + 1 {
            rig.frame(false);
        }
        let one = rig.live();
        for round in 0..3 {
            rig.frame(true);
            let both = rig.live();
            assert!(
                both.0 > one.0 && both.1 > one.1,
                "{pipeline:?} round {round}: two views {both:?} against one {one:?}"
            );
            assert_eq!(rig.second_history().len(), 2 * (round + 1));
            // Within the grace the second view keeps its state.
            for _ in 0..VIEW_KEEP_FRAMES {
                rig.frame(false);
                assert!(rig.r.previous_view_proj(&rig.second).is_some());
            }
            assert_eq!(rig.forgotten().len(), round, "{pipeline:?}: not yet gone");
            // The next frame past the grace frees it all.
            rig.frame(false);
            assert_eq!(rig.forgotten(), vec![SECOND; round + 1], "{pipeline:?}");
            assert!(rig.r.previous_view_proj(&rig.second).is_none());
            assert!(rig.r.previous_view_proj(&rig.first).is_some());
            assert_eq!(
                rig.live().1,
                one.1,
                "{pipeline:?} round {round}: its buffers are freed"
            );
            // The graph pool keeps a frame's exported outputs a frame longer than its other
            // transients; the next frame they go too, and nothing of the view is left.
            rig.frame(false);
            assert_eq!(
                rig.live(),
                one,
                "{pipeline:?} round {round}: back to the one-view counts"
            );
        }
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}

#[test]
fn a_view_drawn_round_robin_keeps_its_state_and_history() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // Every other frame, and as seldom as the grace allows.
    for every in [2, VIEW_KEEP_FRAMES] {
        let mut rig = Rig::new(&device, PipelineKind::VisBuffer);
        let schedule = |frame: u64| frame.is_multiple_of(every);
        // Two rounds to settle, then six watched.
        let settle = 2 * every;
        for frame in 0..settle {
            rig.frame(schedule(frame));
        }
        let made = rig.made();
        let live = rig.live();
        let history = rig.second_history();
        assert_eq!(history.len(), 2, "a pair");
        for frame in settle..settle + 6 * every {
            rig.frame(schedule(frame));
            assert!(
                rig.r.previous_view_proj(&rig.second).is_some(),
                "every {every}: its previous camera stays"
            );
        }
        assert_eq!(rig.forgotten(), Vec::new(), "every {every}: never gone");
        assert_eq!(
            rig.second_history(),
            history,
            "every {every}: the same history pair"
        );
        assert_eq!(rig.made(), made, "every {every}: nothing made again");
        assert_eq!(rig.live(), live, "every {every}");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
