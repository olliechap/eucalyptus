//! The material preview on a real GPU adapter (lavapipe without a GPU). Each test returns
//! early when the machine has no adapter, as on CI.

use std::time::Duration;

use mer_editor_graph_domains::{MaterialPreview, PreviewRenderer, PreviewShape};
use mer_materials::{MaterialDomain, MaterialGraph, NodeOp, ParameterDecl, ParameterValue};

const SIZE: u32 = 64;

fn tinted(colour: [f32; 4]) -> MaterialGraph {
    let mut graph = MaterialGraph::new(MaterialDomain::Surface);
    graph.parameters = vec![ParameterDecl::color("tint", colour)];
    let tint = graph.add(NodeOp::Parameter {
        name: "tint".into(),
    });
    let swizzle = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    let rough = graph.add(NodeOp::Constant { value: vec![0.6] });
    graph.connect(tint, "out", swizzle, "x");
    graph.connect_output(swizzle, "out", "base_color");
    graph.connect_output(rough, "out", "roughness");
    graph
}

fn renderer() -> Option<PreviewRenderer> {
    match PreviewRenderer::new(SIZE) {
        Ok(r) => Some(r),
        Err(why) => {
            eprintln!("skipping: {why}");
            None
        }
    }
}

fn centre(rgba: &[u8], size: u32) -> [u8; 4] {
    let i = ((size / 2 * size + size / 2) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn corner(rgba: &[u8]) -> [u8; 4] {
    [rgba[0], rgba[1], rgba[2], rgba[3]]
}

#[test]
fn a_parameter_change_redraws_without_a_compile_and_a_structural_change_compiles() {
    let Some(mut preview) = renderer() else {
        return;
    };
    let red = tinted([0.9, 0.05, 0.05, 1.0]);
    let shown = preview.show(&red, PreviewShape::Sphere).unwrap();
    assert!(shown.recompiled, "the first graph compiles");
    let first = preview.render().unwrap();
    assert_eq!(first.len(), (SIZE * SIZE * 4) as usize);
    let c = centre(&first, SIZE);
    assert!(
        c[0] > c[1] + 20 && c[0] > c[2] + 20,
        "the sphere is red: {c:?}"
    );
    assert_ne!(c, corner(&first), "the sphere covers the centre");

    // Only the parameter's default changes: no compile, new pixels.
    let mut blue = red.clone();
    if let ParameterValue::Vec4(v) = &mut blue.parameters[0].default {
        *v = [0.05, 0.05, 0.9, 1.0];
    } else {
        panic!("tint is a colour");
    }
    let shown = preview.show(&blue, PreviewShape::Sphere).unwrap();
    assert!(!shown.recompiled, "a parameter value needs no compile");
    assert_eq!(preview.compiles, 1);
    assert_eq!(preview.parameter_updates, 1);
    let second = preview.render().unwrap();
    let c = centre(&second, SIZE);
    assert!(c[2] > c[0] + 20, "the sphere turned blue: {c:?}");

    // Another node changes the shader: it compiles again.
    let mut rougher = blue.clone();
    let constant = rougher
        .nodes
        .iter_mut()
        .find(|n| matches!(n.op, NodeOp::Constant { .. }))
        .unwrap();
    constant.op = NodeOp::Constant { value: vec![0.1] };
    let shown = preview.show(&rougher, PreviewShape::Plane).unwrap();
    assert!(shown.recompiled);
    assert_eq!(preview.compiles, 2);
    let third = preview.render().unwrap();
    assert_ne!(third, second);
}

#[test]
fn the_worker_answers_the_newest_request() {
    if renderer().is_none() {
        return;
    }
    let mut preview = MaterialPreview::start();
    preview.show(tinted([0.9, 0.9, 0.9, 1.0]), PreviewShape::Sphere, SIZE);
    let ticket = preview.show(tinted([0.1, 0.8, 0.1, 1.0]), PreviewShape::Sphere, SIZE);
    let frame = preview
        .wait(ticket, Duration::from_secs(120))
        .expect("a frame arrives");
    assert_eq!(frame.ticket, ticket);
    assert_eq!(frame.problem, None);
    let c = centre(&frame.rgba, frame.size);
    assert!(c[1] > c[0] + 20, "the newest graph is drawn: {c:?}");

    // A graph that does not compile reports why and keeps no picture.
    let mut broken = tinted([0.1, 0.8, 0.1, 1.0]);
    broken.parameters.clear();
    let ticket = preview.show(broken, PreviewShape::Sphere, SIZE);
    let frame = preview.wait(ticket, Duration::from_secs(120)).unwrap();
    assert!(frame.problem.is_some());
    assert!(frame.rgba.is_empty());
}
