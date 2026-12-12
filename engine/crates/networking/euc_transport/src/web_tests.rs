//! Browser tests (TRAN-34), run on wasm32 by `xtask wasm-test` in node. Node has no
//! WebTransport, so each test that needs one puts a stand-in on the page (over node's own web
//! streams) and removes it after: the session's datagrams in and out, its `maxDatagramSize`,
//! the certificate hashes it was given, and a session that fails to open.

use std::net::SocketAddr;

use js_sys::{Array, Function, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::wasm_bindgen_test;

use crate::{
    web_transport_available, Channel, ChannelLayout, DatagramIo, Endpoint, EndpointDesc,
    NetInstant, WebSessionState, WebTransportIo,
};

const SERVER: ([u8; 4], u16) = ([10, 0, 0, 7], 44_334);

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("state", Channel::Unreliable, 1)
        .build()
        .unwrap()
}

fn server() -> SocketAddr {
    SocketAddr::from(SERVER)
}

/// A stand-in `WebTransport`: the last one made is `globalThis.eucWt`, with `sent` (the
/// datagrams written, as arrays), `push(bytes)` (a datagram from the server) and `end()`.
/// `ready` rejects while `globalThis.eucWtFail` is set.
const STAND_IN: &str = "return class { \
    constructor(url, options) { \
        globalThis.eucWt = this; \
        this.url = url; \
        this.options = options; \
        this.sent = []; \
        this.closed = false; \
        let ctrl; \
        this.datagrams = { \
            maxDatagramSize: 1180, \
            readable: new ReadableStream({ start(c) { ctrl = c; } }), \
            writable: new WritableStream({ write: (chunk) => { this.sent.push(Array.from(chunk)); } }), \
        }; \
        this.push = (bytes) => ctrl.enqueue(new Uint8Array(bytes)); \
        this.end = () => ctrl.close(); \
        const fail = globalThis.eucWtFail; \
        this.ready = new Promise((resolve, reject) => setTimeout( \
            () => fail ? reject(new Error('refused by the gateway')) : resolve(), 0)); \
    } \
    close() { this.closed = true; } \
};";

struct StandIn {
    own: JsValue,
}

impl StandIn {
    fn install(fail: bool) -> Self {
        let global = js_sys::global();
        let key = JsValue::from_str("WebTransport");
        let own = Reflect::get(&global, &key).expect("reads the global");
        let class = Function::new_no_args(STAND_IN)
            .call0(&JsValue::NULL)
            .expect("makes the class");
        Reflect::set(&global, &key, &class).expect("sets the global");
        Reflect::set(&global, &"eucWtFail".into(), &JsValue::from(fail)).expect("sets the flag");
        Self { own }
    }

    fn last(&self) -> JsValue {
        Reflect::get(&js_sys::global(), &"eucWt".into()).expect("a session was made")
    }

    fn sent(&self) -> Vec<Vec<u8>> {
        let sent: Array = Reflect::get(&self.last(), &"sent".into())
            .unwrap()
            .dyn_into()
            .unwrap();
        sent.iter().map(|d| Uint8Array::new(&d).to_vec()).collect()
    }

    fn call(&self, method: &str, arg: Option<&JsValue>) {
        let f: Function = Reflect::get(&self.last(), &method.into())
            .unwrap()
            .dyn_into()
            .unwrap();
        match arg {
            Some(a) => f.call1(&self.last(), a).unwrap(),
            None => f.call0(&self.last()).unwrap(),
        };
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let global = js_sys::global();
        let key = JsValue::from_str("WebTransport");
        if self.own.is_undefined() {
            Reflect::delete_property(&global.clone(), &key).expect("removes the global");
        } else {
            Reflect::set(&global, &key, &self.own).expect("restores the global");
        }
        let _ = Reflect::delete_property(&global.clone(), &"eucWt".into());
        let _ = Reflect::delete_property(&global, &"eucWtFail".into());
    }
}

/// Waits until `io`'s session is no longer opening: `Ok` with its `maxDatagramSize`, or why
/// it closed.
async fn opened(io: &WebTransportIo) -> Result<usize, String> {
    for _ in 0..1000 {
        match io.state() {
            WebSessionState::Open { max_datagram } => return Ok(max_datagram),
            WebSessionState::Closed(why) => return Err(why),
            WebSessionState::Opening => next_turn().await,
        }
    }
    panic!("the session never settled");
}

/// One turn of the page's event loop, in which the session's promises settle.
async fn next_turn() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let set_timeout: Function = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .expect("setTimeout")
            .into();
        set_timeout
            .call2(&JsValue::NULL, &resolve, &JsValue::from(0))
            .expect("setTimeout runs");
    });
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("resolves");
}

/// A page without WebTransport refuses the session, saying why.
#[wasm_bindgen_test]
fn a_page_without_web_transport_refuses_the_session() {
    if web_transport_available() {
        return;
    }
    let err = WebTransportIo::open("https://gateway.test:4433/play", &[], server()).unwrap_err();
    assert!(err.to_string().contains("no WebTransport"), "{err}");
}

/// The transport's datagrams go out and come in through the session's datagram streams: sends
/// made while it opens are queued and leave once it is open, a datagram from the gateway is
/// received from the server's address, the certificate hashes reach the constructor, and the
/// endpoint over the session caps its MTU at `maxDatagramSize` with discovery off.
#[wasm_bindgen_test]
async fn datagrams_travel_through_the_session() {
    let stand_in = StandIn::install(false);
    let hash = [7u8; 32];
    let mut io = WebTransportIo::open("https://gateway.test:4433/play", &[hash], server())
        .expect("opens on the stand-in");
    let options = Reflect::get(&stand_in.last(), &"options".into()).unwrap();
    let hashes: Array = Reflect::get(&options, &"serverCertificateHashes".into())
        .unwrap()
        .dyn_into()
        .unwrap();
    let first = hashes.get(0);
    assert_eq!(
        Reflect::get(&first, &"algorithm".into()).unwrap(),
        "sha-256"
    );
    let value = Uint8Array::new(&Reflect::get(&first, &"value".into()).unwrap());
    assert_eq!(value.to_vec(), hash);

    let now = NetInstant::from_secs(1);
    assert_eq!(io.state(), WebSessionState::Opening);
    io.send(now, server(), &[1, 2, 3]).unwrap();
    assert_eq!(opened(&io).await.unwrap(), 1180);
    io.pump(now).unwrap();
    io.send(now, SocketAddr::from(([1, 1, 1, 1], 1)), &[4, 5])
        .unwrap();
    next_turn().await;
    assert_eq!(stand_in.sent(), vec![vec![1, 2, 3], vec![4, 5]]);

    let mut buf = [0u8; 64];
    assert_eq!(io.recv(now, &mut buf).unwrap(), None);
    stand_in.call("push", Some(&Array::of3(&9.into(), &8.into(), &7.into())));
    next_turn().await;
    assert_eq!(io.recv(now, &mut buf).unwrap(), Some((3, server())));
    assert_eq!(&buf[..3], &[9, 8, 7]);

    let endpoint = Endpoint::web_transport(EndpointDesc::client(0x5452_414e_3334, layout()), io)
        .expect("an endpoint over the open session");
    assert_eq!(
        (endpoint.config().mtu, endpoint.config().mtu_max),
        (1180, 1180)
    );
    drop(endpoint);
    let closed = Reflect::get(&stand_in.last(), &"closed".into()).unwrap();
    assert_eq!(closed, true, "dropping the endpoint closes the session");
}

/// A session the gateway refuses, or one that ends, is closed: `opened` says why, sends are
/// dropped, and an endpoint over it is refused.
#[wasm_bindgen_test]
async fn a_refused_or_ended_session_is_closed() {
    let stand_in = StandIn::install(true);
    let mut io = WebTransportIo::open("https://gateway.test:4433/play", &[], server()).unwrap();
    let err = opened(&io).await.unwrap_err();
    assert!(err.contains("refused by the gateway"), "{err}");
    io.send(NetInstant::from_secs(1), server(), &[1]).unwrap();
    assert!(stand_in.sent().is_empty());
    let desc = EndpointDesc::client(1, layout());
    assert!(Endpoint::web_transport(desc, io).is_err());
    drop(stand_in);

    let stand_in = StandIn::install(false);
    let io = WebTransportIo::open("https://gateway.test:4433/play", &[], server()).unwrap();
    opened(&io).await.unwrap();
    stand_in.call("end", None);
    next_turn().await;
    assert!(
        matches!(io.state(), WebSessionState::Closed(_)),
        "{:?}",
        io.state()
    );
}

/// The wall clock in a browser (KERN-45): std's `SystemTime::now` panics on wasm32, so
/// `NetInstant::now` reads the page's clock; it is after 2020-01-01 and never goes back.
#[wasm_bindgen_test]
fn the_wall_clock_reads_the_pages_time() {
    const JAN_2020: u64 = 1_577_836_800;
    let first = NetInstant::now();
    assert!(first.as_secs() > JAN_2020, "{first:?}");
    let second = NetInstant::now();
    assert!(second >= first, "{second:?} < {first:?}");
}
