//! The `io_*` tools over this server's sessions (IO-13): given `session`, they read the IO
//! service that session streams through, not the server's own idle one.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Registry, ToolError};
use euc_asset_db::AssetId;
use euc_engine_mcp::{headless_registry, Sessions};
use euc_io::{
    attach_session_io, Io, IoConfig, IoPriority, IoRequest, LoadingScope, MemoryMount,
    ResidencyManager, SessionIo, StreamCategory, Vfs,
};
use serde_json::{json, Value};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// A game's IO service over a memory mount holding one 4 KiB texture.
fn game_io() -> Arc<Io> {
    let vfs = Arc::new(Vfs::new());
    let mount = MemoryMount::new("game");
    mount.insert_asset(AssetId(7), 0, vec![0u8; 4096]);
    vfs.mount(Box::new(mount), 10);
    Arc::new(Io::new(
        vfs,
        Arc::new(ResidencyManager::new([1 << 20; 7])),
        IoConfig::default(),
    ))
}

/// A session set up with a real IO service streams its world through it, and the `io_*`
/// tools read that service: the requests the partition made, the cells it read.
#[test]
fn a_streaming_session_shows_its_reads_in_the_io_tools() {
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let setup = call(
        &mut registry,
        "world_setup",
        json!({ "session": "s1", "cells_per_side": 4, "disk": "io" }),
    )
    .unwrap();
    assert_eq!(setup["disk"], "io");
    let before = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(
        before["submitted"], 0,
        "nothing is read before a region is pinned"
    );
    call(
        &mut registry,
        "world_load_region",
        json!({ "session": "s1", "bounds": { "min": [-256, 0, -256], "max": [256, 8, 256] } }),
    )
    .unwrap();
    // The service reads on its own threads; step until the partition has read its cells.
    let deadline = Instant::now() + Duration::from_secs(20);
    let stats = loop {
        call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 5 }),
        )
        .unwrap();
        let stats = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
        let submitted = stats["submitted"].as_u64().unwrap();
        if submitted > 0 && stats["completed"] == stats["submitted"] {
            break stats;
        }
        assert!(
            Instant::now() < deadline,
            "the reads did not finish: {stats}"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(stats["bytes_read"].as_u64().unwrap() > 0, "{stats}");
    let mounts = call(&mut registry, "io_mounts", json!({ "session": "s1" })).unwrap();
    assert_eq!(mounts["mounts"][0]["name"], "world_setup");
    let misses = call(&mut registry, "io_misses", json!({ "session": "s1" })).unwrap();
    assert!(misses["misses"].is_array());

    // The server's own service saw none of it.
    let own = call(&mut registry, "io_stats", json!({})).unwrap();
    assert_eq!(own["submitted"], 0);
}

#[test]
fn a_host_attached_service_shows_its_asset_in_io_residency() {
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();

    // The host streams session s1 through its own service, as a game's content does.
    let io = game_io();
    let access: Arc<dyn SessionAccess> = sessions.clone();
    access
        .with_session("s1", |session| {
            attach_session_io(session, Arc::clone(&io));
            Ok(())
        })
        .unwrap();
    let before = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(before["submitted"], 0);
    io.request(
        IoRequest::asset(AssetId(7), 0, IoPriority::Visible)
            .with_category(StreamCategory::Textures),
    )
    .wait(&LoadingScope::begin("test"))
    .unwrap();

    // The same service as the call before: it now counts the read.
    let stats = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["submitted"], 1);
    assert_eq!(stats["completed"], 1);
    assert_eq!(stats["bytes_read"], 4096);
    let residency = call(&mut registry, "io_residency", json!({ "session": "s1" })).unwrap();
    assert_eq!(residency["used"], 4096);
    let residents = residency["residents"].as_array().unwrap();
    assert_eq!(residents.len(), 1);
    assert_eq!(residents[0]["id"], AssetId(7).to_string());
    assert_eq!(residents[0]["category"], "textures");
    let mounts = call(&mut registry, "io_mounts", json!({ "session": "s1" })).unwrap();
    assert_eq!(mounts["mounts"][0]["name"], "game");
    let page = call(&mut registry, "io_overlay", json!({ "session": "s1" })).unwrap();
    assert_eq!(page["categories"][0]["category"], "textures");
    assert_eq!(page["categories"][0]["items"], 1);

    let own = call(&mut registry, "io_residency", json!({})).unwrap();
    assert_eq!(own["used"], 0);
    assert_eq!(own["residents"], json!([]));
}

#[test]
fn a_session_that_streams_through_no_service_is_an_error_and_starts_none() {
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    for tool in [
        "io_stats",
        "io_residency",
        "io_misses",
        "io_mounts",
        "io_overlay",
    ] {
        let err = call(&mut registry, tool, json!({ "session": "s1" })).unwrap_err();
        assert!(
            err.to_string().contains("No IO service is attached"),
            "{tool}: {err}"
        );
    }
    let access: Arc<dyn SessionAccess> = sessions.clone();
    let attached = access
        .with_session("s1", |session| Ok(session.get::<SessionIo>().is_some()))
        .unwrap();
    assert!(!attached, "a read started a service");

    let err = call(&mut registry, "io_stats", json!({ "session": "s9" })).unwrap_err();
    assert!(err.to_string().contains("s9"), "{err}");
}

/// A host that installs its own partition through an IO service attaches that service to the
/// session, and a second install changes nothing.
#[test]
fn a_partition_installed_with_an_io_service_attaches_it() {
    use euc_world::{GridDesc, PartitionRole, PartitionSettings, WorldManifest, WorldPartition};
    use euc_world_cook::{install_partition_with_io, ManifestBuilder};

    let partition = || {
        let manifest =
            WorldManifest::open(ManifestBuilder::new(GridDesc::default()).finish().unwrap())
                .unwrap();
        WorldPartition::with_settings(
            manifest,
            &PartitionSettings::defaults(PartitionRole::Client),
        )
        .unwrap()
    };
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let access: Arc<dyn SessionAccess> = sessions.clone();
    let io = game_io();
    let installed = access
        .with_session("s1", |session| {
            Ok(install_partition_with_io(
                session,
                partition(),
                Arc::clone(&io),
            ))
        })
        .unwrap();
    assert!(installed);
    let mounts = call(&mut registry, "io_mounts", json!({ "session": "s1" })).unwrap();
    assert_eq!(mounts["mounts"][0]["name"], "game");
    let again = access
        .with_session("s1", |session| {
            Ok(install_partition_with_io(session, partition(), game_io()))
        })
        .unwrap();
    assert!(!again, "the session already has a partition");
    let same = access
        .with_session("s1", |session| {
            Ok(Arc::ptr_eq(&session.get::<SessionIo>().unwrap().0, &io))
        })
        .unwrap();
    assert!(same, "the first service stays attached");
}
