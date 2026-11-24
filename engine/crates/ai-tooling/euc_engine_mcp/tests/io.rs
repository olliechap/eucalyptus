//! The `io_*` tools over this server's sessions (IO-13): given `session`, they read the IO
//! service that session streams through, not the server's own idle one.

use std::path::PathBuf;
use std::sync::Arc;

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Registry, ToolError};
use euc_asset_db::AssetId;
use euc_engine_mcp::{headless_registry, Sessions};
use euc_io::{
    attach_session_io, Io, IoConfig, IoPriority, IoRequest, LoadingScope, MemoryMount,
    ResidencyManager, StreamCategory, Vfs,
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

#[test]
fn a_session_that_streams_an_asset_shows_it_in_io_residency() {
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();

    // The host streams session s1 through its own service, as a game's content or a world
    // partition's IoBridge does, and the session reads one texture through it.
    let io = game_io();
    let access: Arc<dyn SessionAccess> = sessions.clone();
    access
        .with_session("s1", |session| {
            attach_session_io(session, Arc::clone(&io));
            Ok(())
        })
        .unwrap();
    io.request(
        IoRequest::asset(AssetId(7), 0, IoPriority::Visible)
            .with_category(StreamCategory::Textures),
    )
    .wait(&LoadingScope::begin("test"))
    .unwrap();

    let residency = call(&mut registry, "io_residency", json!({ "session": "s1" })).unwrap();
    assert_eq!(residency["used"], 4096);
    let residents = residency["residents"].as_array().unwrap();
    assert_eq!(residents.len(), 1);
    assert_eq!(residents[0]["id"], AssetId(7).to_string());
    assert_eq!(residents[0]["category"], "textures");
    let stats = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["completed"], 1);
    assert_eq!(stats["bytes_read"], 4096);
    let mounts = call(&mut registry, "io_mounts", json!({ "session": "s1" })).unwrap();
    assert_eq!(mounts["mounts"][0]["name"], "game");
    let page = call(&mut registry, "io_overlay", json!({ "session": "s1" })).unwrap();
    assert_eq!(page["categories"][0]["category"], "textures");
    assert_eq!(page["categories"][0]["items"], 1);

    // The server's own service saw none of it.
    let own = call(&mut registry, "io_residency", json!({})).unwrap();
    assert_eq!(own["used"], 0);
    assert_eq!(own["residents"], json!([]));
}

#[test]
fn a_session_without_a_service_gets_one_over_the_projects_content() {
    let sessions = Sessions::sandbox();
    let mut registry = headless_registry(&root(), sessions.clone()).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let mounts = call(&mut registry, "io_mounts", json!({ "session": "s1" })).unwrap();
    let mounts = mounts["mounts"].as_array().unwrap();
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0]["kind"], "loose");
    assert!(
        mounts[0]["name"].as_str().unwrap().ends_with("content"),
        "{mounts:?}"
    );
    // The same service on the next call: the session keeps it.
    let stats = call(&mut registry, "io_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["submitted"], 0);

    let err = call(&mut registry, "io_stats", json!({ "session": "s9" })).unwrap_err();
    assert!(err.to_string().contains("s9"), "{err}");
}
