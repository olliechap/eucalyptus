//! The `mem_*` tools over a process with `EucAllocator` installed (MEM-05): an agent turns
//! sampling on, marks, leaks, and finds the leak in the diff. One test, so nothing else
//! allocates between the marks.

use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_engine_mcp::MemorySurface;
use euc_memory::{with_tag, EucAllocator, MemTag};
use serde_json::{json, Value};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn an_agent_finds_a_leak_between_marks() {
    let mut registry = Registry::new(Grants::all());
    registry.register(MemorySurface).unwrap();
    call(&mut registry, "mem_leak_sampling", json!({ "rate": 4 })).unwrap();
    call(&mut registry, "mem_leak_mark", json!({ "name": "before" })).unwrap();
    let leaked: Vec<Vec<u8>> =
        with_tag(MemTag::Tools, || (0..2_000).map(|_| vec![0; 256]).collect());
    call(&mut registry, "mem_leak_mark", json!({ "name": "after" })).unwrap();

    let diff = call(
        &mut registry,
        "mem_leak_diff",
        json!({ "from": "before", "to": "after", "limit": 5 }),
    )
    .unwrap();
    let top = &diff["sites"][0];
    assert_eq!(top["tag"], "Tools", "{diff}");
    let bytes = top["live_bytes_estimate"].as_u64().unwrap();
    assert!((300_000..=700_000).contains(&bytes), "{diff}");
    assert!(top["site"][0].as_str().unwrap().starts_with("0x"), "{diff}");
    assert_eq!(diff["sample_rate"], 4);

    // Rate 0 stops sampling and clears the samples.
    call(&mut registry, "mem_leak_sampling", json!({ "rate": 0 })).unwrap();
    let status = call(&mut registry, "mem_leak_status", json!({})).unwrap();
    assert_eq!(status["marks"].as_array().unwrap().len(), 2, "{status}");
    assert_eq!(status["live_samples"], 0, "{status}");
    let report = call(&mut registry, "mem_report", json!({ "tags": ["Tools"] })).unwrap();
    assert!(
        report["tags"][0]["allocated"].as_i64().unwrap() >= 2_000 * 256,
        "{report}"
    );
    let top_tags = call(&mut registry, "mem_top_tags", json!({ "limit": 3 })).unwrap();
    assert!(top_tags.as_array().unwrap().len() <= 3);
    assert_eq!(
        call(&mut registry, "mem_pressure", json!({})).unwrap()["level"],
        "Ok"
    );
    assert!(call(&mut registry, "mem_leak_diff", json!({ "from": "nope" })).is_err());
    drop(leaked);
}
