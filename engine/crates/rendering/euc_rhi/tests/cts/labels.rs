//! REND-56: a pass label is borrowed, not copied, and reaches every place that names the pass
//! as it was given: the breadcrumbs, the device-lost report and the RHI's validation messages.
//! The labels here are built at run time and borrowed, as the render graph's pass names are.

use euc_rhi::*;

use crate::util::*;

#[test]
fn a_borrowed_label_reaches_the_breadcrumbs_and_the_crash_report() {
    let Some(device) = device() else { return };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let names: Vec<String> = (0..2).map(|i| format!("cts.labels.view{i}/pass")).collect();
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_compute_pass(&ComputePassDesc::new(names[0].as_str()));
    encoder.end_compute_pass();
    encoder.begin_render_pass(&RenderPassDesc {
        label: names[1].as_str().into(),
        color: vec![ColorAttachment::clear(texture, [0.0; 4])],
        ..RenderPassDesc::default()
    });
    encoder.end_render_pass();
    // Lost straight after the submit, before anything polled it finished, so both passes are
    // in flight.
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit");
    device.simulate_loss("cts.labels");
    let info = device.lost_info().expect("lost");
    let in_flight: Vec<&str> = info
        .in_flight_passes
        .iter()
        .map(|pass| pass.name.as_str())
        .collect();
    assert_eq!(in_flight, [names[0].as_str(), names[1].as_str()]);
    assert_eq!(info.last_started_pass.as_deref(), Some(names[0].as_str()));
    let report = device.lost_report().expect("a report");
    assert_eq!(
        report.frames,
        [format!("pass {}", names[0]), format!("pass {}", names[1])]
    );
}

#[test]
fn a_borrowed_label_names_its_validation_error() {
    let Some(device) = device() else { return };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let name = format!("cts.labels.{}", "too_many_targets");
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_render_pass(&RenderPassDesc {
        label: name.as_str().into(),
        // One more than the RHI allows (`MAX_COLOR_ATTACHMENTS`, 8).
        color: vec![ColorAttachment::load(texture); 9],
        ..RenderPassDesc::default()
    });
    encoder.end_render_pass();
    drop(encoder.finish());
    let errors = device.take_validation_errors();
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains(&format!("render pass {name} has"))),
        "the error names the pass as labelled: {errors:?}"
    );
}

#[test]
fn an_owned_label_still_works() {
    let Some(device) = device() else { return };
    let mut encoder = device.encoder(QueueKind::Graphics);
    let desc = ComputePassDesc::new(format!("cts.labels.owned.{}", 3));
    assert_eq!(&*desc.label, "cts.labels.owned.3");
    encoder.begin_compute_pass(&desc);
    encoder.end_compute_pass();
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit");
    device.wait_idle().unwrap();
    assert!(device.take_validation_errors().is_empty());
}
