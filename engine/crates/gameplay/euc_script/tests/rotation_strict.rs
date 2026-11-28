//! SCRIPT-20: in strict math mode the rotation nodes give the same bits on every platform,
//! since their angles go through `euc_math::det`. The results of a fixed set of inputs are
//! pinned by a hash. Its own test binary, because strict mode is process-wide.

use euc_script::{
    ApiVersion, GraphCompiler, HostBindings, Literal, PinType, ScriptGraph, ScriptHost, TickEnv,
    Value,
};

const API: ApiVersion = ApiVersion::new(1, 0);

/// FNV-1a over the bits of every result.
fn hash(values: &[Value]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |x: f32| {
        for byte in x.to_bits().to_le_bytes() {
            h = (h ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    };
    for v in values {
        match v {
            Value::Quat(q) => [q.x, q.y, q.z, q.w].into_iter().for_each(&mut eat),
            Value::Vec3(p) => [p.x, p.y, p.z].into_iter().for_each(&mut eat),
            other => panic!("unexpected {other:?}"),
        }
    }
    h
}

fn results() -> Vec<Value> {
    let mut b = HostBindings::<Vec<Value>>::new(API);
    for ty in [PinType::Quat, PinType::Vec3] {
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
    let mut g = ScriptGraph::new(API);
    let mut prev = (g.add("event.tick"), "then");
    let mut out = |g: &mut ScriptGraph, node, pin: &'static str, ty: PinType| {
        let call = g.add_with(
            "host.call",
            &[("item", Literal::Text(format!("out.{}", ty.name())))],
        );
        g.connect(prev.0, prev.1, call, "in");
        g.connect(node, pin, call, "value");
        prev = (call, "then");
    };
    for (i, degrees) in [
        [12.5, -170.0, 33.3],
        [89.9, 0.1, -45.0],
        [-720.25, 1e-3, 359.0],
    ]
    .into_iter()
    .enumerate()
    {
        let euler = g.add("quat.from_euler");
        g.set_default(euler, "degrees", Literal::Vec3(degrees));
        let axis = g.add("quat.from_axis_angle");
        g.set_default(axis, "axis", Literal::Vec3([0.3, -1.0, 0.7]));
        g.set_default(axis, "degrees", Literal::Float(f64::from(degrees[i]) * 1.7));
        let slerp = g.add("quat.slerp");
        g.connect(euler, "rotation", slerp, "a");
        g.connect(axis, "rotation", slerp, "b");
        g.set_default(slerp, "t", Literal::Float(0.37));
        let turn = g.add("quat.rotate");
        g.connect(slerp, "result", turn, "rotation");
        g.set_default(turn, "vector", Literal::Vec3([1.0, 2.0, 3.0]));
        out(&mut g, euler, "rotation", PinType::Quat);
        out(&mut g, axis, "rotation", PinType::Quat);
        out(&mut g, slerp, "result", PinType::Quat);
        out(&mut g, turn, "result", PinType::Vec3);
    }
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut seen = Vec::new();
    let report = host.tick(&mut seen, &mut b, &TickEnv::fixed(0, 1.0 / 60.0));
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    seen
}

#[test]
fn strict_rotation_nodes_are_pinned() {
    euc_math::det::set_strict(true);
    let first = results();
    assert_eq!(first.len(), 12);
    // The same inputs, the same bits, run after run.
    assert_eq!(hash(&results()), hash(&first));
    assert_eq!(hash(&first), 15_578_453_476_350_865_670, "pinned hash");
    euc_math::det::set_strict(false);
}
