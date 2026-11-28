//! SCRIPT-18: a graph's reflected call with number arguments allocates nothing once the module
//! runs; REFL-19: nor does one that takes and returns `Vec3`s; SCRIPT-20: nor do calls that
//! take and return `Quat`s and `Transform`s beside the rotation and transform core nodes. Its own test binary, because it
//! installs a counting global allocator.

use euc_memory::CountingAllocator;
use euc_reflect::fn_info;
use euc_script::{
    ApiVersion, GraphCompiler, HostBindings, Literal, ScriptGraph, ScriptHost, TickEnv,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const API: ApiVersion = ApiVersion::new(1, 0);

/// The host context, lent to the call.
#[derive(Debug, Default)]
pub struct Total(pub i64);

pub mod ops {
    use super::Total;

    #[euc_reflect::script_api(call, path = "fixture::accumulate")]
    pub fn accumulate(by: i64, scale: f32, #[script_api(context)] total: &mut Total) -> i64 {
        total.0 += by * scale as i64;
        total.0
    }
}

#[test]
fn a_reflected_call_with_numbers_allocates_nothing() {
    let mut b = HostBindings::<Total>::new(API);
    b.add_reflected(fn_info!(ops::accumulate)).unwrap();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let call = g.add_with(
        "host.call",
        &[("item", Literal::Text("fixture::accumulate".into()))],
    );
    g.connect(tick, "then", call, "in");
    g.set_default(call, "by", Literal::Int(2));
    g.set_default(call, "scale", Literal::Float(3.0));
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut total = Total(0);
    // Warm up outside the count: the first ticks resolve the bindings and size the buffers.
    for n in 0..3 {
        let report = host.tick(&mut total, &mut b, &TickEnv::fixed(n, 0.5));
        assert!(report.faults.is_empty(), "{:?}", report.faults);
    }
    let ((), allocations) = GLOBAL.measure(|| {
        for n in 3..103 {
            let report = host.tick(&mut total, &mut b, &TickEnv::fixed(n, 0.5));
            assert!(report.faults.is_empty());
        }
    });
    assert_eq!(total.0, 6 * 103);
    assert_eq!(allocations, 0, "a tick with a reflected call allocated");
}

/// The host context of the vector call: the last point it was given.
#[derive(Debug, Default)]
pub struct Last(pub euc_math::Vec3);

pub mod vectors {
    use euc_math::Vec3;

    use super::Last;

    #[euc_reflect::script_api(call, path = "fixture::advance")]
    pub fn advance(by: Vec3, scale: f32, #[script_api(context)] last: &mut Last) -> Vec3 {
        last.0 += by * scale;
        last.0
    }
}

#[test]
fn a_reflected_vec3_call_allocates_nothing() {
    let mut b = HostBindings::<Last>::new(API);
    b.add_reflected(fn_info!(vectors::advance)).unwrap();
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let make = g.add("vec3.make");
    let first = g.add_with(
        "host.call",
        &[("item", Literal::Text("fixture::advance".into()))],
    );
    let second = g.add_with(
        "host.call",
        &[("item", Literal::Text("fixture::advance".into()))],
    );
    g.connect(tick, "then", first, "in");
    g.connect(first, "then", second, "in");
    g.set_default(make, "x", Literal::Float(1.0));
    g.set_default(make, "z", Literal::Float(-0.5));
    g.connect(make, "vector", first, "by");
    g.set_default(first, "scale", Literal::Float(2.0));
    // The second call takes the first one's result.
    g.connect(first, "result", second, "by");
    g.set_default(second, "scale", Literal::Float(0.0));
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut last = Last::default();
    // Warm up outside the count: the first ticks resolve the bindings and shape the values.
    for n in 0..3 {
        let report = host.tick(&mut last, &mut b, &TickEnv::fixed(n, 0.5));
        assert!(report.faults.is_empty(), "{:?}", report.faults);
    }
    let ((), allocations) = GLOBAL.measure(|| {
        for n in 3..103 {
            let report = host.tick(&mut last, &mut b, &TickEnv::fixed(n, 0.5));
            assert!(report.faults.is_empty());
        }
    });
    assert_eq!(last.0, euc_math::Vec3::new(2.0 * 103.0, 0.0, -103.0));
    assert_eq!(
        allocations, 0,
        "a tick with a reflected Vec3 call allocated"
    );
}

/// The host context of the rotation calls: the last transform it was given.
#[derive(Debug, Default)]
pub struct Placed(pub euc_math::Transform);

pub mod rotations {
    use euc_math::{Quat, Transform};

    use super::Placed;

    /// `t` turned to face `facing`.
    #[euc_reflect::script_api(call, path = "fixture::face", attr(pure))]
    pub fn face(t: Transform, facing: Quat) -> Transform {
        Transform {
            rotation: facing,
            ..t
        }
    }

    /// Records `t` and returns its rotation.
    #[euc_reflect::script_api(call, path = "fixture::place")]
    pub fn place(t: Transform, #[script_api(context)] placed: &mut Placed) -> Quat {
        placed.0 = t;
        t.rotation
    }
}

#[test]
fn reflected_quat_and_transform_calls_allocate_nothing() {
    let mut b = HostBindings::<Placed>::new(API);
    b.add_reflected(fn_info!(rotations::face)).unwrap();
    b.add_reflected(fn_info!(rotations::place)).unwrap();
    let text = |t: &str| Literal::Text(t.into());
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    // Core nodes: a rotation from Euler degrees, slerped, a transform made and composed.
    let euler = g.add("quat.from_euler");
    g.set_default(euler, "degrees", Literal::Vec3([10.0, 90.0, -5.0]));
    let slerp = g.add("quat.slerp");
    g.connect(euler, "rotation", slerp, "b");
    g.set_default(slerp, "t", Literal::Float(0.5));
    let make = g.add("transform.make");
    g.set_default(make, "translation", Literal::Vec3([1.0, 2.0, 3.0]));
    g.set_default(make, "scale", Literal::Vec3([1.0, 1.0, 1.0]));
    g.connect(slerp, "result", make, "rotation");
    let compose = g.add("transform.mul");
    g.connect(make, "transform", compose, "parent");
    g.connect(make, "transform", compose, "child");
    // Reflected calls: a Transform and a Quat in, a Transform out, then a Quat out.
    let face = g.add_with("host.call", &[("item", text("fixture::face"))]);
    g.connect(compose, "result", face, "t");
    g.connect(euler, "rotation", face, "facing");
    let place = g.add_with("host.call", &[("item", text("fixture::place"))]);
    g.connect(tick, "then", place, "in");
    g.connect(face, "result", place, "t");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut placed = Placed::default();
    for n in 0..3 {
        let report = host.tick(&mut placed, &mut b, &TickEnv::fixed(n, 0.5));
        assert!(report.faults.is_empty(), "{:?}", report.faults);
    }
    let ((), allocations) = GLOBAL.measure(|| {
        for n in 3..103 {
            let report = host.tick(&mut placed, &mut b, &TickEnv::fixed(n, 0.5));
            assert!(report.faults.is_empty());
        }
    });
    // The composed translation is the child's turned by the parent's rotation, plus the
    // parent's: as long as the parent's, here, since the rotation keeps lengths.
    let t = placed.0.translation - euc_math::Vec3::new(1.0, 2.0, 3.0);
    assert!((t.length() - 14f32.sqrt()).abs() < 1e-5, "{:?}", placed.0);
    assert!(placed.0.rotation.is_normalized(), "{:?}", placed.0);
    assert_eq!(
        allocations, 0,
        "a tick with reflected Quat and Transform calls allocated"
    );
}
