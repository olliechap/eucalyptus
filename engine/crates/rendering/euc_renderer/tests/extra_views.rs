//! Views a feature adds (LGT-24): `RenderFeature::extra_views` runs once a frame before
//! prepare, and what it adds is prepared, built and rendered before the caller's views, with an
//! output of its own. GPU tests return early when there is no adapter.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer,
    RendererDesc, View, ViewId, ViewKind,
};
use euc_rhi::Device;

/// Adds one capture view on even frames and records what it is prepared and built for.
struct Adder {
    prepared: Arc<Mutex<Vec<Vec<ViewId>>>>,
    built: Arc<Mutex<Vec<ViewId>>>,
}

impl RenderFeature for Adder {
    fn name(&self) -> &'static str {
        "test.adder"
    }

    fn extra_views(&mut self, views: &[View], frame: u64, out: &mut Vec<View>) {
        assert!(
            views.iter().all(|v| v.id != ViewId(7)),
            "the caller's views only"
        );
        if frame.is_multiple_of(2) {
            let view = View::perspective(ViewId(7), WorldPos::ORIGIN, 1.0, 16, 16)
                .with_kind(ViewKind::Capture);
            out.push(view);
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.prepared
            .lock()
            .unwrap()
            .push(ctx.views.iter().map(|v| v.id).collect());
        Ok(())
    }

    fn build(&mut self, view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        self.built.lock().unwrap().push(view.id);
    }
}

#[test]
fn extra_views_render_before_the_callers() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let prepared = Arc::new(Mutex::new(Vec::new()));
    let built = Arc::new(Mutex::new(Vec::new()));
    r.add_feature(Box::new(Adder {
        prepared: prepared.clone(),
        built: built.clone(),
    }))
    .unwrap();
    let camera = View::perspective(ViewId(1), WorldPos(DVec3::new(0.0, 1.0, 3.0)), 1.0, 32, 24)
        .looking_at(WorldPos::ORIGIN);
    for _ in 0..2 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&camera),
            time: 0.0,
        })
        .expect("frame");
    }
    assert_eq!(
        *prepared.lock().unwrap(),
        vec![vec![ViewId(7), ViewId(1)], vec![ViewId(1)]]
    );
    assert_eq!(
        *built.lock().unwrap(),
        vec![ViewId(7), ViewId(1), ViewId(1)]
    );
    // The added view rendered an output of its own in frame 0; frame 1 kept the caller's only.
    assert!(r.output(ViewId(1)).is_some());
    assert!(r.output(ViewId(7)).is_none());
}
