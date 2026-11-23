//! REPL-11's agent surface: the `repl_*` tools keep their contracts and read a running server's
//! registry, clients, relevancy and bandwidth.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use euc_agent_surface::{check_contract, AgentSurface, CallContext, Grants, Registry, ToolError};
use euc_ecs::Entity;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_replication::{
    NetOrigin, NetReplicate, RelevancyCandidate, RelevancyMode, RelevancyPolicy, RelevancyVerdict,
    RelevancyVerdicts, ReplSurface, ReplicationServer, ViewPoint,
};
use serde_json::{json, Value};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn thing(s: &mut Session, class: &str, pos: WorldPos) -> Entity {
    let class = s.class(class);
    let w = &mut s.server.world;
    let e = w.spawn();
    w.insert(
        e,
        NetReplicate {
            class,
            template: None,
        },
    )
    .unwrap();
    w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
    w.insert(e, Pose { lean: 0.5 }).unwrap();
    w.insert(e, NetOrigin(pos)).unwrap();
    s.spawned.push(e);
    e
}

/// A spatial session with two clients viewing from the origin and from 1 km away: a near and a
/// far pawn (radius 150 m), and a prop at 30 m (radius 50 m), moving for a second.
struct Fixture {
    registry: Registry,
    server: Arc<Mutex<ReplicationServer>>,
    conns: [u32; 2],
    near: u32,
    far: u32,
    prop: u32,
}

/// Scales every pawn by a half and keeps every other candidate (REPL-37's verdict tool).
struct Thin(euc_replication::NetClass);

impl RelevancyPolicy for Thin {
    type ClientState = ();
    fn name(&self) -> &'static str {
        "thin"
    }
    fn filter(
        &self,
        _: &euc_replication::ClientView<'_>,
        _: &euc_ecs::World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        _: &mut (),
    ) {
        for (i, c) in candidates.iter().enumerate() {
            if c.class == self.0 {
                out.set(i, RelevancyVerdict::Scale(0.5));
            }
        }
    }
}

fn fixture() -> Fixture {
    fixture_with(false)
}

fn fixture_with(policy: bool) -> Fixture {
    let mut s = Session::new(2);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    if policy {
        let pawn = s.server.registry.class("pawn").unwrap();
        s.server.core.add_policy(Thin(pawn));
    }
    s.connect_all();
    let conns = [s.server_conn(0).unwrap(), s.server_conn(1).unwrap()];
    for (c, x) in conns.iter().zip([0.0, 1_000.0]) {
        s.server.core.set_view(
            *c,
            Some(ViewPoint {
                position: at(x, 0.0),
                direction: Vec3::new(1.0, 0.0, 0.0),
            }),
        );
    }
    let near = thing(&mut s, "pawn", at(10.0, 0.0));
    let far = thing(&mut s, "pawn", at(600.0, 0.0));
    let prop = thing(&mut s, "prop", at(30.0, 0.0));
    for t in 0..60 {
        for e in [near, far, prop] {
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: t as f32,
                        y: 2.0,
                    },
                )
                .unwrap();
        }
        s.step();
    }
    let ids = [near, far, prop].map(|e| s.server.core.net_entity(e).unwrap().to_bits());
    let registry_arc = Arc::clone(&s.server.registry);
    let core = std::mem::replace(
        &mut s.server.core,
        ReplicationServer::new(registry_arc, s.channels),
    );
    let server = Arc::new(Mutex::new(core));
    let mut registry = Registry::new(Grants::all());
    registry
        .register(ReplSurface::new().with_server("server", Arc::clone(&server)))
        .unwrap();
    Fixture {
        registry,
        server,
        conns: conns.map(|c| c.0),
        near: ids[0],
        far: ids[1],
        prop: ids[2],
    }
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn every_tool_keeps_its_contract() {
    let tools = ReplSurface::new().tools();
    assert_eq!(
        tools.iter().map(|t| t.name).collect::<Vec<_>>(),
        [
            "repl_registry",
            "repl_clients",
            "repl_client_view",
            "repl_bandwidth",
            "repl_explain_relevancy",
            "repl_last_verdict"
        ]
    );
    for tool in tools {
        assert!(check_contract(&tool).is_empty(), "{}", tool.name);
    }
}

#[test]
fn a_host_with_no_server_says_so() {
    let mut registry = Registry::new(Grants::all());
    registry.register(ReplSurface::new()).unwrap();
    let err = call(&mut registry, "repl_clients", json!({})).unwrap_err();
    assert!(err.to_string().contains("replication server"), "{err}");
}

#[test]
fn the_registry_tool_returns_the_exported_schema() {
    let mut f = fixture();
    let mut got = call(&mut f.registry, "repl_registry", json!({})).unwrap();
    assert_eq!(got["server"], "server");
    got.as_object_mut().unwrap().remove("server");
    let want = f.server.lock().unwrap().registry().export_schema();
    assert_eq!(got, want);
}

#[test]
fn clients_and_their_views_show_relevancy_and_priority() {
    let mut f = fixture();
    let clients = call(&mut f.registry, "repl_clients", json!({})).unwrap();
    assert_eq!(clients["mode"], "spatial");
    let rows = clients["clients"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let first = rows.iter().find(|r| r["connection"] == f.conns[0]).unwrap();
    // The near pawn and the prop; the far pawn is 600 m away.
    assert_eq!(first["relevant"], 2);
    assert!(first["bytes_per_s"].as_u64().unwrap() > 0);

    let view = call(
        &mut f.registry,
        "repl_client_view",
        json!({ "connection": f.conns[0] }),
    )
    .unwrap();
    assert_eq!(view["view"], json!([0.0, 0.0, 0.0]));
    let listed: Vec<u64> = view["relevant"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["net_entity"]["bits"].as_u64().unwrap())
        .collect();
    // Nearest first.
    assert_eq!(listed, [u64::from(f.near), u64::from(f.prop)]);
    let near = &view["relevant"][0];
    assert_eq!(near["class"], "pawn");
    assert_eq!(near["distance_m"], 10.0);
    assert!(near["weight"].as_u64().unwrap() > 0, "{near}");
    assert!(near["baseline_tick"].as_u64().is_some(), "{near}");

    let limited = call(
        &mut f.registry,
        "repl_client_view",
        json!({ "connection": f.conns[0], "limit": 1 }),
    )
    .unwrap();
    assert_eq!(limited["relevant_total"], 2);
    assert_eq!(limited["relevant"].as_array().unwrap().len(), 1);

    let err = call(
        &mut f.registry,
        "repl_client_view",
        json!({ "connection": 7 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("connection 7"), "{err}");
}

#[test]
fn bandwidth_is_by_component_and_class() {
    let mut f = fixture();
    let one = call(
        &mut f.registry,
        "repl_bandwidth",
        json!({ "connection": f.conns[0] }),
    )
    .unwrap();
    let names = |v: &Value, key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect()
    };
    let classes = names(&one, "by_class");
    assert!(classes.contains(&"pawn".to_string()), "{classes:?}");
    assert!(classes.contains(&"prop".to_string()), "{classes:?}");
    let components = names(&one, "by_component");
    assert!(
        components.iter().any(|n| n.ends_with("::Position")),
        "{components:?}"
    );
    // Largest first.
    let bytes: Vec<u64> = one["by_component"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["bytes_per_s"].as_u64().unwrap())
        .collect();
    assert!(bytes.windows(2).all(|w| w[0] >= w[1]), "{bytes:?}");
    // REPL-37: the top entities by bytes: the two in range, largest first, not the far pawn.
    let top: Vec<(u64, u64)> = one["by_entity_top20"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["net_entity"]["bits"].as_u64().unwrap(),
                e["bytes_per_s"].as_u64().unwrap(),
            )
        })
        .collect();
    let ids: Vec<u64> = top.iter().map(|t| t.0).collect();
    assert!(
        ids.contains(&u64::from(f.near)) && ids.contains(&u64::from(f.prop)),
        "{top:?}"
    );
    assert!(!ids.contains(&u64::from(f.far)), "{top:?}");
    assert!(top.len() <= euc_replication::TOP_ENTITIES);
    assert!(top.windows(2).all(|w| w[0].1 >= w[1].1), "{top:?}");
    let stats = f
        .server
        .lock()
        .unwrap()
        .client_stats(euc_transport::ConnectionId(f.conns[0]))
        .unwrap();
    assert_eq!(stats.bytes_by_entity_top20.len(), top.len());

    // Summed over both clients: the second client holds nothing but adds no bytes either.
    let all = call(&mut f.registry, "repl_bandwidth", json!({})).unwrap();
    assert!(all["bytes_per_s"].as_u64() >= one["bytes_per_s"].as_u64());
    let sum: u64 = all["by_class"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["bytes_per_s"].as_u64().unwrap())
        .sum();
    assert!(sum > 0);
}

#[test]
fn explain_relevancy_gives_the_reasons() {
    let mut f = fixture();
    let near = call(
        &mut f.registry,
        "repl_explain_relevancy",
        json!({ "connection": f.conns[0], "net_entity": f.near }),
    )
    .unwrap();
    assert_eq!(near["relevant"], true);
    assert_eq!(near["class"], "pawn");
    assert_eq!(near["enter_radius_m"], 150.0);
    assert!(
        near["reasons"][0]
            .as_str()
            .unwrap()
            .contains("inside the class radius"),
        "{near}"
    );

    let far = call(
        &mut f.registry,
        "repl_explain_relevancy",
        json!({ "connection": f.conns[0], "net_entity": f.far }),
    )
    .unwrap();
    assert_eq!(far["relevant"], false);
    assert_eq!(far["distance_m"], 600.0);
    assert!(far["weight"].is_null());
    assert!(
        far["reasons"][0]
            .as_str()
            .unwrap()
            .contains("outside the stay radius"),
        "{far}"
    );

    // The far pawn is 400 m from the second client's view: still out of range.
    let other = call(
        &mut f.registry,
        "repl_explain_relevancy",
        json!({ "connection": f.conns[1], "net_entity": f.prop }),
    )
    .unwrap();
    assert_eq!(other["relevant"], false);

    let err = call(
        &mut f.registry,
        "repl_explain_relevancy",
        json!({ "connection": f.conns[0], "net_entity": 4_000_000 }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("net entity"), "{err}");
}

/// REPL-37: the last verdict a policy gave a known (client, entity) pair, and an error for a
/// pair no policy judged and for an unknown connection.
#[test]
fn the_last_verdict_is_kept_per_client_and_entity() {
    let mut f = fixture_with(true);
    let near = call(
        &mut f.registry,
        "repl_last_verdict",
        json!({ "connection": f.conns[0], "net_entity": f.near }),
    )
    .unwrap();
    assert_eq!(near["policy"], "thin");
    assert_eq!(near["verdict"], "scale");
    assert_eq!(near["scale"], 0.5);
    assert!(near["tick"].as_u64().unwrap() > 0);
    let prop = call(
        &mut f.registry,
        "repl_last_verdict",
        json!({ "connection": f.conns[0], "net_entity": f.prop }),
    )
    .unwrap();
    assert_eq!(prop["verdict"], "keep");
    assert!(prop["scale"].is_null());
    // The far pawn is never a candidate for the first client: no policy judged it.
    let err = call(
        &mut f.registry,
        "repl_last_verdict",
        json!({ "connection": f.conns[0], "net_entity": f.far }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("verdict"), "{err}");
    let err = call(
        &mut f.registry,
        "repl_last_verdict",
        json!({ "connection": 9, "net_entity": f.near }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("connection"), "{err}");
}
