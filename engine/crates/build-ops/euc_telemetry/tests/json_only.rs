//! Without the `zstd` feature (TELE-09): batches go as JSON and ingest answers 415 to a
//! compressed body, so a lean client links no libzstd and still uploads.
#![cfg(not(feature = "zstd"))]

use std::sync::Arc;

use euc_telemetry::*;

#[test]
fn without_zstd_batches_are_json_and_compressed_bodies_are_415() {
    let registry = Arc::new(EventRegistry::engine().unwrap());
    let server = IngestServer::start(registry.clone(), SymbolIndex::new()).unwrap();
    let sink = BatchingSink::new(registry.clone(), Consent::Full);
    let e = registry
        .event(
            "session.start",
            0.0,
            SessionId(1),
            None,
            BuildId(1),
            &[("mode", Prop::Str("mission".into()))],
        )
        .unwrap();
    assert!(sink.emit(e));
    let mut up = Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        None,
    );
    assert!(!up.compresses());
    let r = up.flush(&sink, 0.0);
    assert_eq!((r.events_sent, r.json_fallback), (1, false));
    assert_eq!(server.store().events.len(), 1);
    // A zstd frame's magic, as a compressed client would send.
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let status = t
        .send(&Request::post(
            EVENTS_PATH,
            BATCH_ZSTD_CONTENT_TYPE,
            vec![0x28, 0xb5, 0x2f, 0xfd, 0, 0],
        ))
        .unwrap()
        .status;
    assert_eq!(status, 415);
}
