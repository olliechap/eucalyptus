//! The client's LOD pin on predicted pawns (ANIM-18, re-review of PR #695): the system that
//! pins them runs before `anim.evaluate`, so a pin it sets applies on the tick a pawn starts
//! being predicted.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::{
    AnimClip, AnimGraph, AnimGraphInstance, AnimationPlugin, BoundGraph, Skeleton, EVALUATE,
};
use euc_ecs::{Entity, SystemDesc, With, World};
use euc_gameplay_net::{NetPawn, ANIM_LOD_PIN};

const ROOTED: &str = r#"(
    version: 1,
    name: "rooted",
    nodes: [(name: "step", node: Clip((clip: "step", root_motion: true)))],
    root: "step",
)"#;

fn rooted() -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [biped_cycle("step", 1.0, 0.3, 1.0)]
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
            )
        })
        .collect();
    AnimGraph::from_ron(ROOTED)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

/// The wave of the client's schedule a system runs in.
fn wave_of(world: &World, name: &str) -> usize {
    let graph = world.system_graph_json();
    let waves = &graph[graph.find("\"waves\":").unwrap()..];
    let at = waves
        .find(&format!("\"{name}\""))
        .unwrap_or_else(|| panic!("{name} is not scheduled"));
    waves[..at].matches('[').count()
}

/// Every replicated pawn gets the local root-motion graph.
fn local_graphs(world: &mut World) {
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    pawns.sort_by_key(|e| e.to_bits());
    for p in pawns {
        if world.get::<AnimGraphInstance>(p).is_none() {
            let _ = world.insert(p, AnimGraphInstance::new(rooted()));
        }
    }
}

fn local_client(world: &mut World) {
    AnimationPlugin::default().install(world);
    world.add_system_before(
        EVALUATE,
        SystemDesc {
            name: "test.local_graphs",
            reads: &[],
            writes: &[euc_animation::ANIM_ACCESS],
        },
        local_graphs,
    );
}

#[test]
fn the_lod_pin_runs_before_anim_evaluate() {
    let scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            client: local_client,
            ..Setup::pawn()
        },
    );
    let w = scene.clients[0].world.lock().unwrap();
    let (pin, evaluate) = (wave_of(&w, ANIM_LOD_PIN), wave_of(&w, EVALUATE));
    assert!(
        pin < evaluate,
        "the LOD pin in wave {pin}, anim.evaluate in {evaluate}"
    );
}
