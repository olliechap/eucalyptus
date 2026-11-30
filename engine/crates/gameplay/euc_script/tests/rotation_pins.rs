// Most of these tests run graphs on the interpreter, a development feature (SCRIPT-25).
#![cfg_attr(not(feature = "interpreter"), allow(dead_code, unused_imports))]

//! SCRIPT-20: the `Vec2`, `Vec4`, `Quat` and `Transform` pins, their literals, the debugger's
//! values and the core nodes that make, break and combine them, over generic fixtures.

use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};
use euc_script::graph::NodeId;
use euc_script::nodes::{node_signature, CORE_NODE_KINDS};
use euc_script::{
    ApiVersion, DebugValue, GraphCompiler, HostBindings, Literal, PinType, ScriptGraph, ScriptHost,
    TickEnv, Value,
};

const API: ApiVersion = ApiVersion::new(1, 0);

const TYPES: [PinType; 7] = [
    PinType::Float,
    PinType::Vec2,
    PinType::Vec3,
    PinType::Vec4,
    PinType::Quat,
    PinType::Transform,
    PinType::Bool,
];

/// Host functions `out.<Type>` that record the value they are given.
fn bindings() -> HostBindings<Vec<Value>> {
    let mut b = HostBindings::new(API);
    for ty in TYPES {
        b.function(
            &format!("out.{}", ty.name()),
            &[("value", ty)],
            None,
            |seen: &mut Vec<Value>, args| {
                seen.push(args[0]);
                Ok(None)
            },
        )
        .unwrap();
    }
    b
}

/// Runs one tick of `g` that records each of `outputs` (a node's output pin) in order.
fn run(mut g: ScriptGraph, outputs: &[(NodeId, &str, PinType)]) -> Vec<Value> {
    let mut b = bindings();
    let mut prev = (g.add("event.tick"), "then");
    for (node, pin, ty) in outputs {
        let out = g.add_with(
            "host.call",
            &[("item", Literal::Text(format!("out.{}", ty.name())))],
        );
        g.connect(prev.0, prev.1, out, "in");
        g.connect(*node, pin, out, "value");
        prev = (out, "then");
    }
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut seen = Vec::new();
    let report = host.tick(&mut seen, &mut b, &TickEnv::fixed(0, 1.0 / 60.0));
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    seen
}

fn close3(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-5
}

fn close_quat(a: Quat, b: Quat) -> bool {
    // q and -q are the same rotation.
    a.dot(b).abs() > 1.0 - 1e-6
}

const H: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[test]
fn literals_fit_their_pins() {
    assert_eq!(
        Literal::Vec2([1.0, 2.0]).to_value(PinType::Vec2),
        Some(Value::Vec2(Vec2::new(1.0, 2.0)))
    );
    let four = Literal::Vec4([0.0, H, 0.0, H]);
    assert_eq!(
        four.to_value(PinType::Vec4),
        Some(Value::Vec4(Vec4::new(0.0, H, 0.0, H)))
    );
    // A four-number tuple is a quaternion `(x, y, z, w)` on a `Quat` pin.
    assert_eq!(
        four.to_value(PinType::Quat),
        Some(Value::Quat(Quat {
            x: 0.0,
            y: H,
            z: 0.0,
            w: H
        }))
    );
    // Only a unit one.
    assert_eq!(
        Literal::Vec4([1.0, 2.0, 3.0, 4.0]).to_value(PinType::Quat),
        None
    );
    assert_eq!(
        Literal::Vec4([0.0, 0.0, 0.0, f32::NAN]).to_value(PinType::Quat),
        None
    );
    let t = Literal::Transform([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 2.0]);
    assert_eq!(
        t.to_value(PinType::Transform),
        Some(Value::Transform(Transform {
            translation: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(2.0, 2.0, 2.0),
        }))
    );
    assert_eq!(
        Literal::Transform([0.0; 3], [0.0; 4], [1.0; 3]).to_value(PinType::Transform),
        None
    );
    // No conversions between them.
    assert_eq!(Literal::Vec3([1.0, 2.0, 3.0]).to_value(PinType::Vec4), None);
    assert_eq!(Literal::Vec2([1.0, 2.0]).to_value(PinType::Vec3), None);
    for (ty, value) in [
        (PinType::Vec2, Value::Vec2(Vec2::ZERO)),
        (PinType::Vec4, Value::Vec4(Vec4::ZERO)),
        (PinType::Quat, Value::Quat(Quat::IDENTITY)),
        (PinType::Transform, Value::Transform(Transform::IDENTITY)),
    ] {
        assert_eq!(Value::default_for(ty), value);
        assert_eq!(value.ty(), ty);
        assert!(!ty.converts_to(PinType::Vec3) && !PinType::Vec3.converts_to(ty));
    }
}

#[test]
fn literals_read_and_write_as_ron_tuples() {
    let parse = |text: &str| -> Literal { euc_reflect::from_ron(text).unwrap() };
    assert_eq!(parse("(1.0, 2.0)"), Literal::Vec2([1.0, 2.0]));
    assert_eq!(parse("(1.0, 2.0, 3.0)"), Literal::Vec3([1.0, 2.0, 3.0]));
    assert_eq!(
        parse("(0.0, 0.0, 0.0, 1.0)"),
        Literal::Vec4([0.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(
        parse("((1.0, 2.0, 3.0), (0.0, 0.0, 0.0, 1.0), (1.0, 1.0, 1.0))"),
        Literal::Transform([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0])
    );
    // Whole numbers read as floats inside a tuple, as they do for `Vec3`.
    assert_eq!(parse("(0, 1)"), Literal::Vec2([0.0, 1.0]));
    // Scalars and text are what they were.
    assert_eq!(parse("3"), Literal::Int(3));
    assert_eq!(parse("0.5"), Literal::Float(0.5));
    assert_eq!(parse("\"name\""), Literal::Text("name".into()));
    let written = euc_reflect::to_ron(&Literal::Vec4([0.0, 0.0, 0.0, 1.0])).unwrap();
    assert_eq!(written, "(0.0, 0.0, 0.0, 1.0)");
}

/// A graph with a default of every new type, on pins of the core nodes.
fn defaults_graph(
    v2: [f32; 2],
    v4: [f32; 4],
    q: [f32; 4],
    t: (Vec3, [f32; 4], Vec3),
) -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    let a = g.add("vec2.length");
    g.set_default(a, "vector", Literal::Vec2(v2));
    let b = g.add("vec4.length");
    g.set_default(b, "vector", Literal::Vec4(v4));
    let c = g.add("quat.inverse");
    g.set_default(c, "rotation", Literal::Vec4(q));
    let d = g.add("transform.inverse");
    g.set_default(
        d,
        "transform",
        Literal::Transform([t.0.x, t.0.y, t.0.z], t.1, [t.2.x, t.2.y, t.2.z]),
    );
    g.add_variable("facing", PinType::Quat, Some(Literal::Vec4(q)));
    g
}

#[test]
fn saved_graphs_round_trip_without_drift() {
    // Values with no short decimal form, a negative zero, a subnormal and a large exponent.
    let third = 1.0f32 / 3.0;
    let n = (1.0f32 - 2.0 * third * third).sqrt();
    let q = [third, -third, -0.0, n];
    let graph = defaults_graph(
        [0.1, -2.718_281_7],
        [1.0e-7, f32::MIN_POSITIVE / 4.0, 3.4e38, -0.0],
        q,
        (
            Vec3::new(0.3, -0.0, 1.0e-30),
            q,
            Vec3::new(1.0 / 7.0, 2.0, 1.0e20),
        ),
    );
    let saved = graph.to_ron().unwrap();
    let loaded = ScriptGraph::from_ron(&saved).unwrap();
    assert_eq!(
        loaded.to_ron().unwrap(),
        saved,
        "saved again, the same bytes"
    );
    let bits = |g: &ScriptGraph| -> Vec<u32> {
        let mut out = Vec::new();
        let lits = g
            .nodes
            .iter()
            .flat_map(|n| n.pin_defaults.values())
            .chain(g.variables.iter().filter_map(|v| v.default.as_ref()));
        for lit in lits {
            match lit {
                Literal::Vec2(v) => out.extend(v.map(f32::to_bits)),
                Literal::Vec4(v) => out.extend(v.map(f32::to_bits)),
                Literal::Transform(t, r, s) => {
                    out.extend(t.map(f32::to_bits));
                    out.extend(r.map(f32::to_bits));
                    out.extend(s.map(f32::to_bits));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        out
    };
    assert_eq!(bits(&graph), bits(&loaded));
    assert_eq!(bits(&loaded).len(), 2 + 4 + 4 + 10 + 4);
    // Every default type-checks against its pin.
    GraphCompiler::compile(&loaded, bindings().api()).unwrap();
}

#[test]
fn a_graph_written_before_the_new_pins_loads_unchanged() {
    // The literal forms a graph could hold before SCRIPT-20, as they were saved.
    let text = r#"(
        graph_version: 1,
        api_version: (major: 1, minor: 0),
        nodes: [
            (id: 1, kind: "vec3.length", pin_defaults: {"vector": (1.0, 2.0, 2.0)}),
            (id: 2, kind: "float.abs", pin_defaults: {"value": -3}),
            (id: 3, kind: "event.custom", params: {"name": "go"}),
        ],
        variables: [(name: "on", ty: Bool, default: Some(true))],
    )"#;
    let graph = ScriptGraph::from_ron(text).unwrap();
    assert_eq!(
        graph.nodes[0].pin_defaults[&"vector".into()],
        Literal::Vec3([1.0, 2.0, 2.0])
    );
    assert_eq!(
        graph.nodes[1].pin_defaults[&"value".into()],
        Literal::Int(-3)
    );
    GraphCompiler::compile(&graph, bindings().api()).unwrap();
}

#[test]
fn a_non_unit_quaternion_default_is_a_type_error() {
    let mut g = ScriptGraph::new(API);
    let n = g.add("quat.inverse");
    g.set_default(n, "rotation", Literal::Vec4([0.0, 0.0, 0.0, 2.0]));
    g.add_variable(
        "spin",
        PinType::Quat,
        Some(Literal::Vec4([1.0, 1.0, 0.0, 0.0])),
    );
    let errors = GraphCompiler::compile(&g, bindings().api()).unwrap_err();
    let text: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
    assert!(
        text.iter().any(|t| t.contains("default is not a Quat")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("variable spin default is not a Quat")),
        "{text:?}"
    );
}

#[cfg(feature = "interpreter")]
#[test]
fn vec2_and_vec4_nodes() {
    let mut g = ScriptGraph::new(API);
    let make2 = g.add("vec2.make");
    g.set_default(make2, "x", Literal::Float(3.0));
    g.set_default(make2, "y", Literal::Int(4));
    let len2 = g.add("vec2.length");
    g.connect(make2, "vector", len2, "vector");
    let add2 = g.add("vec2.add");
    g.connect(make2, "vector", add2, "a");
    g.set_default(add2, "b", Literal::Vec2([1.0, -1.0]));
    let scale2 = g.add("vec2.scale");
    g.connect(add2, "result", scale2, "vector");
    g.set_default(scale2, "scale", Literal::Float(0.5));
    let sub2 = g.add("vec2.sub");
    g.connect(scale2, "result", sub2, "a");
    g.set_default(sub2, "b", Literal::Vec2([2.0, 0.0]));
    let dot2 = g.add("vec2.dot");
    g.connect(make2, "vector", dot2, "a");
    g.set_default(dot2, "b", Literal::Vec2([1.0, 1.0]));
    let break2 = g.add("vec2.break");
    g.connect(sub2, "result", break2, "vector");

    let make4 = g.add("vec4.make");
    for (pin, v) in [("x", 1.0), ("y", 2.0), ("z", 2.0), ("w", 4.0)] {
        g.set_default(make4, pin, Literal::Float(v));
    }
    let len4 = g.add("vec4.length");
    g.connect(make4, "vector", len4, "vector");
    let add4 = g.add("vec4.add");
    g.connect(make4, "vector", add4, "a");
    g.connect(make4, "vector", add4, "b");
    let sub4 = g.add("vec4.sub");
    g.connect(add4, "result", sub4, "a");
    g.set_default(sub4, "b", Literal::Vec4([1.0, 1.0, 1.0, 1.0]));
    let scale4 = g.add("vec4.scale");
    g.connect(sub4, "result", scale4, "vector");
    g.set_default(scale4, "scale", Literal::Float(-1.0));
    let dot4 = g.add("vec4.dot");
    g.connect(make4, "vector", dot4, "a");
    g.connect(make4, "vector", dot4, "b");
    let break4 = g.add("vec4.break");
    g.connect(scale4, "result", break4, "vector");

    let out = run(
        g,
        &[
            (len2, "result", PinType::Float),
            (sub2, "result", PinType::Vec2),
            (dot2, "result", PinType::Float),
            (break2, "x", PinType::Float),
            (break2, "y", PinType::Float),
            (len4, "result", PinType::Float),
            (scale4, "result", PinType::Vec4),
            (dot4, "result", PinType::Float),
            (break4, "w", PinType::Float),
        ],
    );
    assert_eq!(
        out,
        vec![
            Value::Float(5.0),
            Value::Vec2(Vec2::new(0.0, 1.5)),
            Value::Float(7.0),
            Value::Float(0.0),
            Value::Float(1.5),
            Value::Float(5.0),
            Value::Vec4(Vec4::new(-1.0, -3.0, -3.0, -7.0)),
            Value::Float(25.0),
            Value::Float(-7.0),
        ]
    );
}

#[cfg(feature = "interpreter")]
#[test]
fn rotation_nodes() {
    let mut g = ScriptGraph::new(API);
    // 90 degrees about +Y takes +X to -Z, by axis and angle and by Euler yaw.
    let axis = g.add("quat.from_axis_angle");
    g.set_default(axis, "axis", Literal::Vec3([0.0, 2.0, 0.0]));
    g.set_default(axis, "degrees", Literal::Int(90));
    let yaw = g.add("quat.from_euler");
    g.set_default(yaw, "degrees", Literal::Vec3([0.0, 90.0, 0.0]));
    let turn = g.add("quat.rotate");
    g.connect(axis, "rotation", turn, "rotation");
    g.set_default(turn, "vector", Literal::Vec3([1.0, 0.0, 0.0]));
    // Composition: yaw * pitch turns +Z by pitch first, then yaw.
    let pitch = g.add("quat.from_euler");
    g.set_default(pitch, "degrees", Literal::Vec3([90.0, 0.0, 0.0]));
    let both = g.add("quat.mul");
    g.connect(yaw, "rotation", both, "a");
    g.connect(pitch, "rotation", both, "b");
    let euler = g.add("quat.from_euler");
    g.set_default(euler, "degrees", Literal::Vec3([90.0, 90.0, 0.0]));
    let turn_z = g.add("quat.rotate");
    g.connect(both, "result", turn_z, "rotation");
    g.set_default(turn_z, "vector", Literal::Vec3([0.0, 0.0, 1.0]));
    // Inverse undoes; slerp half way is 45 degrees.
    let inv = g.add("quat.inverse");
    g.connect(axis, "rotation", inv, "rotation");
    let undo = g.add("quat.mul");
    g.connect(axis, "rotation", undo, "a");
    g.connect(inv, "result", undo, "b");
    let half = g.add("quat.slerp");
    g.connect(axis, "rotation", half, "b");
    g.set_default(half, "t", Literal::Float(0.5));
    let quarter = g.add("quat.from_axis_angle");
    g.set_default(quarter, "axis", Literal::Vec3([0.0, 1.0, 0.0]));
    g.set_default(quarter, "degrees", Literal::Float(45.0));
    // Make normalises, and a zero axis or all-zero parts give the identity; break gives parts.
    let made = g.add("quat.make");
    g.set_default(made, "y", Literal::Float(3.0));
    g.set_default(made, "w", Literal::Float(3.0));
    let zero = g.add("quat.make");
    let no_axis = g.add("quat.from_axis_angle");
    g.set_default(no_axis, "degrees", Literal::Float(90.0));
    let parts = g.add("quat.break");
    g.connect(made, "rotation", parts, "rotation");

    let out = run(
        g,
        &[
            (axis, "rotation", PinType::Quat),
            (yaw, "rotation", PinType::Quat),
            (turn, "result", PinType::Vec3),
            (both, "result", PinType::Quat),
            (euler, "rotation", PinType::Quat),
            (turn_z, "result", PinType::Vec3),
            (undo, "result", PinType::Quat),
            (half, "result", PinType::Quat),
            (quarter, "rotation", PinType::Quat),
            (made, "rotation", PinType::Quat),
            (zero, "rotation", PinType::Quat),
            (no_axis, "rotation", PinType::Quat),
            (parts, "y", PinType::Float),
            (parts, "w", PinType::Float),
        ],
    );
    let q = |i: usize| out[i].as_quat().unwrap();
    let v = |i: usize| out[i].as_vec3().unwrap();
    let f = |i: usize| out[i].as_float().unwrap();
    assert!(close_quat(q(0), q(1)), "{:?} {:?}", q(0), q(1));
    assert!(close3(v(2), Vec3::new(0.0, 0.0, -1.0)), "{:?}", v(2));
    assert!(
        close_quat(q(3), q(4)),
        "Euler is yaw * pitch: {:?} {:?}",
        q(3),
        q(4)
    );
    // +Z pitched 90 about +X is -Y; yaw keeps -Y.
    assert!(close3(v(5), Vec3::new(0.0, -1.0, 0.0)), "{:?}", v(5));
    assert!(close_quat(q(6), Quat::IDENTITY), "{:?}", q(6));
    assert!(close_quat(q(7), q(8)), "{:?} {:?}", q(7), q(8));
    assert!(close_quat(q(9), q(0)), "{:?}", q(9));
    assert_eq!(q(10), Quat::IDENTITY);
    assert_eq!(q(11), Quat::IDENTITY);
    assert!((f(12) - f64::from(H)).abs() < 1e-6 && (f(13) - f64::from(H)).abs() < 1e-6);
}

#[cfg(feature = "interpreter")]
#[test]
fn transform_nodes() {
    let mut g = ScriptGraph::new(API);
    let yaw = g.add("quat.from_euler");
    g.set_default(yaw, "degrees", Literal::Vec3([0.0, 90.0, 0.0]));
    let parent = g.add("transform.make");
    g.set_default(parent, "translation", Literal::Vec3([10.0, 0.0, 0.0]));
    g.connect(yaw, "rotation", parent, "rotation");
    g.set_default(parent, "scale", Literal::Vec3([2.0, 2.0, 2.0]));
    let child = g.add("transform.make");
    g.set_default(child, "translation", Literal::Vec3([1.0, 0.0, 0.0]));
    g.set_default(child, "scale", Literal::Vec3([1.0, 1.0, 1.0]));
    let world = g.add("transform.mul");
    g.connect(parent, "transform", world, "parent");
    g.connect(child, "transform", world, "child");
    let parts = g.add("transform.break");
    g.connect(world, "result", parts, "transform");
    // The composed transform moves a point as the child, then the parent, would.
    let p_child = g.add("transform.point");
    g.connect(child, "transform", p_child, "transform");
    g.set_default(p_child, "point", Literal::Vec3([0.0, 1.0, 0.5]));
    let p_then = g.add("transform.point");
    g.connect(parent, "transform", p_then, "transform");
    g.connect(p_child, "result", p_then, "point");
    let p_world = g.add("transform.point");
    g.connect(world, "result", p_world, "transform");
    g.set_default(p_world, "point", Literal::Vec3([0.0, 1.0, 0.5]));
    // The inverse takes the point back.
    let inv = g.add("transform.inverse");
    g.connect(world, "result", inv, "transform");
    let back = g.add("transform.point");
    g.connect(inv, "result", back, "transform");
    g.connect(p_world, "result", back, "point");
    // An unlinked transform pin is the identity.
    let ident = g.add("transform.point");
    g.set_default(ident, "point", Literal::Vec3([1.0, 2.0, 3.0]));

    let out = run(
        g,
        &[
            (parts, "translation", PinType::Vec3),
            (parts, "rotation", PinType::Quat),
            (parts, "scale", PinType::Vec3),
            (p_then, "result", PinType::Vec3),
            (p_world, "result", PinType::Vec3),
            (back, "result", PinType::Vec3),
            (ident, "result", PinType::Vec3),
        ],
    );
    let v = |i: usize| out[i].as_vec3().unwrap();
    // The child's +1 X, scaled by 2 and turned 90 about Y, is -2 Z from the parent.
    assert!(close3(v(0), Vec3::new(10.0, 0.0, -2.0)), "{:?}", v(0));
    let yaw90 = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2);
    assert!(close_quat(out[1].as_quat().unwrap(), yaw90));
    assert_eq!(v(2), Vec3::new(2.0, 2.0, 2.0));
    assert!(close3(v(3), v(4)), "{:?} {:?}", v(3), v(4));
    assert!(close3(v(5), Vec3::new(0.0, 1.0, 0.5)), "{:?}", v(5));
    assert_eq!(v(6), Vec3::new(1.0, 2.0, 3.0));
}

#[test]
fn every_new_node_is_listed_and_type_checks() {
    let api = bindings();
    for (kind, _) in CORE_NODE_KINDS {
        if !["vec2.", "vec4.", "quat.", "transform."]
            .iter()
            .any(|p| kind.starts_with(p))
        {
            continue;
        }
        let mut g = ScriptGraph::new(API);
        let id = g.add(kind);
        let sig = node_signature(g.node(id).unwrap(), api.api(), &[])
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(sig.pure, "{kind} is pure");
        assert!(!sig.outputs.is_empty(), "{kind}");
    }
}

#[test]
fn the_debugger_shows_and_carries_the_new_values() {
    let t = Transform {
        translation: Vec3::new(1.0, 2.0, 3.0),
        rotation: Quat {
            x: 0.0,
            y: H,
            z: 0.0,
            w: H,
        },
        scale: Vec3::new(0.5, 0.5, 0.5),
    };
    let cases = [
        (
            Value::Vec2(Vec2::new(1.0, -2.0)),
            DebugValue::Vec2([1.0, -2.0]),
        ),
        (
            Value::Vec4(Vec4::new(1.0, 2.0, 3.0, 4.0)),
            DebugValue::Vec4([1.0, 2.0, 3.0, 4.0]),
        ),
        (Value::Quat(t.rotation), DebugValue::Quat([0.0, H, 0.0, H])),
        (
            Value::Transform(t),
            DebugValue::Transform {
                translation: [1.0, 2.0, 3.0],
                rotation: [0.0, H, 0.0, H],
                scale: [0.5; 3],
            },
        ),
    ];
    for (value, want) in cases {
        let got = DebugValue::from(value);
        assert_eq!(got, want);
        let json = serde_json::to_string(&got).unwrap();
        assert_eq!(
            serde_json::from_str::<DebugValue>(&json).unwrap(),
            got,
            "{json}"
        );
    }
    assert_eq!(
        serde_json::to_string(&DebugValue::Quat([0.0, 0.0, 0.0, 1.0])).unwrap(),
        r#"{"quat":[0.0,0.0,0.0,1.0]}"#
    );
}

/// MATH-15: `quat.to_euler` is `Quat::to_euler` in yaw-pitch-roll order, in degrees, laid out
/// as `quat.from_euler` reads them, so the two round-trip away from gimbal lock.
#[cfg(feature = "interpreter")]
#[test]
fn to_euler_node_round_trips_from_euler() {
    let cases = [
        [12.5, -170.0, 33.3],
        [-45.0, 30.0, 0.0],
        [89.0, 179.0, -179.0],
        [0.0, 0.0, 0.0],
        // Straight up: the roll folds into the yaw.
        [90.0, 40.0, 25.0],
    ];
    let mut g = ScriptGraph::new(API);
    let mut outs = Vec::new();
    for degrees in cases {
        let from = g.add("quat.from_euler");
        g.set_default(from, "degrees", Literal::Vec3(degrees));
        let to = g.add("quat.to_euler");
        g.connect(from, "rotation", to, "rotation");
        let back = g.add("quat.from_euler");
        g.connect(to, "degrees", back, "degrees");
        outs.push((from, "rotation", PinType::Quat));
        outs.push((to, "degrees", PinType::Vec3));
        outs.push((back, "rotation", PinType::Quat));
    }
    let out = run(g, &outs);
    for (n, degrees) in cases.iter().enumerate() {
        let (Value::Quat(q), Value::Vec3(d), Value::Quat(back)) =
            (out[3 * n], out[3 * n + 1], out[3 * n + 2])
        else {
            panic!("{:?}", &out[3 * n..3 * n + 3]);
        };
        let (yaw, pitch, roll) = q.to_euler(euc_math::EulerOrder::YAW_PITCH_ROLL);
        assert_eq!(
            d,
            Vec3::new(pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()),
            "the node is the math function"
        );
        assert!(close_quat(q, back), "{degrees:?} -> {d:?}");
        if degrees[0] < 90.0 {
            let want = Vec3::new(degrees[0], degrees[1], degrees[2]);
            assert!((d - want).length() < 1e-3, "{degrees:?} -> {d:?}");
        } else {
            assert_eq!(d.z, 0.0, "no roll at the lock");
            assert!((d.x - 90.0).abs() < 0.1, "{d:?}");
        }
    }
}
