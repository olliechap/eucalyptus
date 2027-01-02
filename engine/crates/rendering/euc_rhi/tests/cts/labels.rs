//! REND-56: a pass label, borrowed or owned, reaches every place that names the pass as it was
//! given: the breadcrumbs, the device-lost report and the RHI's validation messages. The labels
//! here are built at run time; each test runs once with them borrowed, as the render graph's
//! pass names are, and once owned (`String` labels and `into_owned`).

use std::borrow::Cow;

use crate::target::*;

use crate::util::*;

/// How a test's run-time label reaches the pass description.
#[derive(Clone, Copy, Debug)]
enum Label {
    Borrowed,
    Owned,
}

impl Label {
    fn of(self, name: &str) -> Cow<'_, str> {
        match self {
            Label::Borrowed => Cow::Borrowed(name),
            Label::Owned => Cow::Owned(name.to_owned()),
        }
    }
}

needs! {
    commands, timestamps;
    fn lost_report_names_each_pass(label: Label) {
        let Some(device) = device() else { return };
        let texture = target(&device, 4, 4, Format::Rgba8Unorm);
        let names: Vec<String> = (0..2)
            .map(|i| format!("cts.labels.{label:?}.view{i}/pass"))
            .collect();
        let mut encoder = device.encoder(QueueKind::Graphics);
        let compute = ComputePassDesc::new(label.of(&names[0]));
        let render = RenderPassDesc {
            label: label.of(&names[1]),
            color: vec![ColorAttachment::clear(texture, [0.0; 4])],
            ..RenderPassDesc::default()
        };
        let (compute, render) = match label {
            Label::Borrowed => (compute, render),
            Label::Owned => (compute.into_owned(), render.into_owned()),
        };
        assert_eq!(
            matches!(compute.label, Cow::Owned(_)),
            matches!(label, Label::Owned)
        );
        encoder.begin_compute_pass(&compute);
        encoder.end_compute_pass();
        encoder.begin_render_pass(&render);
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
        // The first pass the GPU is not known to have finished: where it marks its passes, it may
        // have been past either by then.
        let unfinished = info
            .in_flight_passes
            .iter()
            .find(|pass| pass.progress != PassProgress::Finished);
        assert_eq!(
            info.last_started_pass,
            unfinished.map(|pass| pass.name.clone())
        );
        let report = device.lost_report().expect("a report");
        assert_eq!(
            report.frames,
            [format!("pass {}", names[0]), format!("pass {}", names[1])]
        );
    }
}

fn validation_error_names_the_pass(label: Label) {
    let Some(device) = device() else { return };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let name = format!("cts.labels.{label:?}.{}", "too_many_targets");
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_render_pass(&RenderPassDesc {
        label: label.of(&name),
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

needs! {
    commands, timestamps;
    #[test]
    fn a_borrowed_label_reaches_the_breadcrumbs_and_the_crash_report() {
        lost_report_names_each_pass(Label::Borrowed);
    }
}

needs! {
    commands, timestamps;
    #[test]
    fn an_owned_label_reaches_the_breadcrumbs_and_the_crash_report() {
        lost_report_names_each_pass(Label::Owned);
    }
}

#[test]
fn a_borrowed_label_names_its_validation_error() {
    validation_error_names_the_pass(Label::Borrowed);
}

#[test]
fn an_owned_label_names_its_validation_error() {
    validation_error_names_the_pass(Label::Owned);
}

#[test]
fn into_owned_keeps_everything_but_the_borrow() {
    let owned: ComputePassDesc<'static> = {
        let name = String::from("cts.labels.into_owned");
        ComputePassDesc::new(name.as_str()).into_owned()
    };
    assert_eq!(&*owned.label, "cts.labels.into_owned");
    assert_eq!(owned.timestamps, None);
    let render = RenderPassDesc {
        label: Cow::Borrowed("cts.labels.render"),
        ..RenderPassDesc::default()
    };
    assert_eq!(render.clone().into_owned(), render);
}
