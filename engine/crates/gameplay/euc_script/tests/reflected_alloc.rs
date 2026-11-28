//! SCRIPT-18: a graph's reflected call with number arguments allocates nothing once the module
//! runs. Its own test binary, because it installs a counting global allocator.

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
