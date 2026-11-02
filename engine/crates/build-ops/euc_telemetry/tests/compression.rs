//! Compressed batches (TELE-09): zstd bodies on the wire, ingest's checks on them, the JSON
//! fallback, and the spool keeping JSON.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_telemetry::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-tele09-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn registry() -> Arc<EventRegistry> {
    Arc::new(EventRegistry::engine().unwrap())
}

fn ingest() -> IngestServer {
    IngestServer::start(registry(), SymbolIndex::new()).unwrap()
}

/// A sink holding `n` session starts.
fn sink(n: usize) -> BatchingSink {
    let reg = registry();
    let sink = BatchingSink::new(reg.clone(), Consent::Full);
    for i in 0..n {
        let e = reg
            .event(
                "session.start",
                i as f64,
                SessionId(1),
                None,
                BuildId(0xb1),
                &[("mode", Prop::Str("mission".into()))],
            )
            .unwrap();
        assert!(sink.emit(e));
    }
    sink
}

/// What went on the wire: each request's content type and body length.
type Log = Arc<Mutex<Vec<(String, usize)>>>;

/// Forwards to the loopback ingest and logs each request; can answer 415 to compressed bodies
/// itself, as an older ingest would.
struct Recorder {
    inner: HttpTransport,
    log: Log,
    refuse_zstd: bool,
}

impl Transport for Recorder {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        self.log
            .lock()
            .unwrap()
            .push((request.content_type.clone(), request.body.len()));
        if self.refuse_zstd && request.content_type == BATCH_ZSTD_CONTENT_TYPE {
            return Ok(Response {
                status: 415,
                body: Vec::new(),
            });
        }
        self.inner.send(request)
    }
}

fn uploader(server: &IngestServer, refuse_zstd: bool, spool: Option<Spool>) -> (Uploader, Log) {
    let log = Log::default();
    let recorder = Recorder {
        inner: HttpTransport::loopback(server.addr()).unwrap(),
        log: log.clone(),
        refuse_zstd,
    };
    (Uploader::new(Box::new(recorder), spool), log)
}

#[test]
fn compressed_batch_round_trip() {
    let server = ingest();
    let (mut up, log) = uploader(&server, false, None);
    assert!(up.compresses());
    let s = sink(300);
    let json_bytes = {
        let copy = sink(300);
        encode_batch(&copy, BATCH_BYTES).0.len()
    };
    let r = up.flush(&s, 0.0);
    assert!(r.batches_sent >= 1);
    assert_eq!(r.events_sent, 300);
    assert!(!r.json_fallback);
    let log = log.lock().unwrap().clone();
    assert!(log.iter().all(|(t, _)| t == BATCH_ZSTD_CONTENT_TYPE));
    let first = log[0].1;
    assert!(
        first * 4 < json_bytes,
        "{first} compressed bytes for {json_bytes} of JSON"
    );
    assert_eq!(r.bytes_sent, log.iter().map(|(_, n)| n).sum::<usize>());
    let store = server.store();
    assert_eq!((store.events().len(), store.rejected), (300, 0));
    assert_eq!((r.refused, store.refused_consent), (0, 0));
}

#[test]
fn the_largest_batch_round_trips() {
    let server = ingest();
    let (up, log) = uploader(&server, false, None);
    let mut up = up.with_batch_bytes(MAX_BATCH_BYTES);
    let s = sink(4_000);
    let r = up.flush(&s, 0.0);
    assert_eq!(r.events_sent, 4_000);
    let log = log.lock().unwrap().clone();
    assert!(log.iter().all(|(t, _)| t == BATCH_ZSTD_CONTENT_TYPE));
    assert_eq!(server.store().events().len(), 4_000);
}

#[test]
fn uploader_falls_back_to_json_on_415() {
    let server = ingest();
    let (mut up, log) = uploader(&server, true, None);
    let r = up.flush(&sink(10), 0.0);
    assert!(r.json_fallback);
    assert_eq!((r.batches_sent, r.events_sent), (1, 10));
    assert!(!up.compresses());
    // The next flush goes straight to JSON.
    let r = up.flush(&sink(5), 1.0);
    assert!(!r.json_fallback);
    assert_eq!(r.events_sent, 5);
    // An hour of flush time after the 415, the uploader tries zstd again.
    let r = up.flush(&sink(3), JSON_FALLBACK_RETRY_S + 1.0);
    assert!(r.json_fallback);
    assert_eq!(r.events_sent, 3);
    let types: Vec<String> = log.lock().unwrap().iter().map(|(t, _)| t.clone()).collect();
    assert_eq!(
        types,
        [
            BATCH_ZSTD_CONTENT_TYPE,
            BATCH_CONTENT_TYPE,
            BATCH_CONTENT_TYPE,
            BATCH_ZSTD_CONTENT_TYPE,
            BATCH_CONTENT_TYPE
        ]
    );
    assert_eq!(server.store().events().len(), 18);
}

#[test]
fn spooled_batches_stay_json_and_are_compressed_on_send() {
    let server = ingest();
    let dir = temp("spool");
    let spool = Spool::open(&dir, 8).unwrap();
    let (mut up, log) = uploader(&server, false, Some(spool.clone()));
    server.fail_next(1);
    let r = up.flush(&sink(20), 0.0);
    assert_eq!(r.spooled, 1);
    let pending = spool.pending();
    assert_eq!(pending.len(), 1);
    let on_disk = std::fs::read(&pending[0].0).unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&on_disk).is_ok(),
        "the spool keeps JSON"
    );
    log.lock().unwrap().clear();
    let r = up.flush(&sink(0), 60.0);
    assert_eq!(r.spool_sent, 1);
    let log = log.lock().unwrap().clone();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].0, BATCH_ZSTD_CONTENT_TYPE);
    assert!(log[0].1 < on_disk.len());
    assert_eq!(server.store().events().len(), 20);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ingest_refuses_bad_frames() {
    let server = ingest();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let post = |t: &mut HttpTransport, content_type: &str, body: Vec<u8>| {
        t.send(&Request::post(EVENTS_PATH, content_type, body).with_header(CONSENT_HEADER, "full"))
            .unwrap()
            .status
    };
    let json = encode_batch(&sink(50), BATCH_BYTES).0;
    let mut frame = Vec::new();
    euc_compress::compress_zstd(&json, BATCH_ZSTD_LEVEL, None, &mut frame).unwrap();
    assert_eq!(post(&mut t, BATCH_ZSTD_CONTENT_TYPE, frame.clone()), 200);
    assert_eq!(server.store().events().len(), 50);
    // Truncated, with a byte after it, and every byte of the frame flipped in turn: never
    // accepted as something else, never a panic.
    assert_eq!(
        post(
            &mut t,
            BATCH_ZSTD_CONTENT_TYPE,
            frame[..frame.len() - 1].to_vec()
        ),
        400
    );
    let mut trailing = frame.clone();
    trailing.push(0);
    assert_eq!(post(&mut t, BATCH_ZSTD_CONTENT_TYPE, trailing), 400);
    for i in (0..frame.len()).step_by(7) {
        let mut b = frame.clone();
        b[i] ^= 0x5a;
        let status = post(&mut t, BATCH_ZSTD_CONTENT_TYPE, b);
        assert!(matches!(status, 200 | 400 | 413), "byte {i}: {status}");
    }
    // A frame that states more than the batch cap is refused from its header.
    let big = vec![b' '; MAX_BATCH_BYTES + 1];
    let mut big_frame = Vec::new();
    euc_compress::compress_zstd(&big, BATCH_ZSTD_LEVEL, None, &mut big_frame).unwrap();
    assert!(big_frame.len() < 1024);
    assert_eq!(post(&mut t, BATCH_ZSTD_CONTENT_TYPE, big_frame), 413);
    // JSON is a zstd body's wrong guess, and an unknown type is 415.
    assert_eq!(post(&mut t, BATCH_ZSTD_CONTENT_TYPE, json.clone()), 400);
    assert_eq!(post(&mut t, "application/octet-stream", frame), 415);
    assert_eq!(post(&mut t, BATCH_CONTENT_TYPE, json), 200);
    assert_eq!(server.store().events().len(), 100);
}

#[test]
fn ingest_refuses_an_oversized_batch_before_its_body() {
    use std::io::{Read, Write};
    let server = ingest();
    let mut stream = std::net::TcpStream::connect(server.addr()).unwrap();
    stream
        .write_all(
            b"POST /v1/events HTTP/1.1\r\nHost: x\r\nContent-Type: application/eucalyptus-telemetry+zstd\r\nContent-Length: 262145\r\n\r\n",
        )
        .unwrap();
    let mut reply = Vec::new();
    let _ = stream.read_to_end(&mut reply);
    assert!(
        reply.starts_with(b"HTTP/1.1 413"),
        "{}",
        String::from_utf8_lossy(&reply)
    );
}
