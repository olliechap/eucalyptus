//! REND-54: a frame whose recording the backend refused fails. A feature that binds a storage
//! buffer past the device's binding limit has its transient bind group refused; `render()`
//! returns `Err` naming the pass and the group's label, and a correct frame reports no
//! validation records. GPU tests return early when there is no adapter.

use std::sync::{Arc, Mutex};

use euc_renderer::test_scene::SharedScene;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, PassKind, RenderError, RenderFeature, RenderGraph,
    Renderer, RendererDesc, View, ViewKind,
};
use euc_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, Device, ShaderStages,
};

const PASS: &str = "test.oversized";
const GROUP: &str = "test.oversized.group";

/// A compute pass that binds `buffer` whole as one storage binding, when it is set.
struct Oversized(Arc<Mutex<Option<Buffer>>>);

impl RenderFeature for Oversized {
    fn name(&self) -> &'static str {
        "test.oversized"
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some(buffer) = *self.0.lock().unwrap() else {
            return;
        };
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.oversized.layout",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::COMPUTE,
                    BindingType::StorageBuffer { read_only: true },
                )],
            ))
            .expect("layout");
        graph.add_pass(
            PASS,
            InsertionPoint::Post,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    ctx.encoder.begin_compute_pass(&ComputePassDesc::new(PASS));
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc {
                            label: GROUP.into(),
                            layout,
                            entries: vec![BindGroupEntry {
                                binding: 0,
                                resource: BindingResource::Buffer {
                                    buffer,
                                    offset: 0,
                                    size: None,
                                },
                            }],
                        },
                    );
                    ctx.encoder.end_compute_pass();
                })
            },
        );
    }
}

#[test]
fn a_frame_the_backend_refused_fails_naming_its_pass_and_group() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let caps = device.caps();
    let size = caps.max_storage_buffer_binding_size + 256;
    if size > caps.max_buffer_size {
        // Nothing to refuse on such a device; where a GPU is required (lavapipe in the gate)
        // the skip would pass the test vacuously, so it fails instead.
        assert!(
            std::env::var_os("EUC_REQUIRE_GPU").is_none(),
            "this device's binding limit ({} B) is its largest buffer: nothing to refuse",
            caps.max_storage_buffer_binding_size
        );
        eprintln!(
            "skipped: this device's binding limit ({} B) is its largest buffer",
            caps.max_storage_buffer_binding_size
        );
        return;
    }
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let slot = Arc::new(Mutex::new(None));
    r.add_feature(Box::new(Oversized(Arc::clone(&slot))))
        .expect("feature");
    SharedScene::build(&device, r.scene_mut()).expect("scene");
    let views = [SharedScene::view(0)];
    let input = FrameInput {
        views: &views,
        time: 0.0,
    };
    // A correct frame: no records.
    let report = r.render(&input).expect("a correct frame");
    assert_eq!(report.validation_records, 0);
    assert!(device.take_validation_errors().is_empty());

    let buffer = device
        .create_buffer(&BufferDesc::new(
            "test.oversized",
            size,
            BufferUsage::STORAGE,
        ))
        .expect("a buffer past the binding limit, within the buffer limit");
    *slot.lock().unwrap() = Some(buffer);
    let err = r.render(&input).expect_err("the refused frame fails");
    let RenderError::Refused {
        pass,
        label,
        message,
        refused,
    } = &err
    else {
        panic!("not a refusal: {err}");
    };
    assert!(pass.ends_with(PASS), "{err}");
    assert_eq!(label, GROUP);
    assert!(!message.is_empty());
    assert_eq!(*refused, 1);
    assert_eq!(r.last_report().validation_records, 1);
    // The device's log still holds the record, as `Backend`, for agents and tools to read.
    let log = device.take_validation_errors();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].kind, euc_rhi::ValidationKind::Backend, "{log:?}");
    assert!(log[0].message.contains(GROUP), "{log:?}");

    // Without the buffer the next frame is correct again.
    *slot.lock().unwrap() = None;
    device.destroy_buffer(buffer);
    let report = r.render(&input).expect("a correct frame again");
    assert_eq!(report.validation_records, 0);
}
