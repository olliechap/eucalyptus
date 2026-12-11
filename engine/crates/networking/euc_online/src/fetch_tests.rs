//! Browser tests (ONLN-26), run on wasm32 by `xtask wasm-test` in node. Each test puts a
//! stand-in `fetch` on the page (node's own `Response`, `ReadableStream` and `AbortController`
//! under it) and restores the page's own after: what a call posts, how its reply reads, the
//! reply cap, aborts on cancel, drop and deadline, and a sign-in through [`OnlineClient`]
//! answered by [`FakeOnline`] behind the stand-in.

use std::net::SocketAddr;
use std::time::Duration;

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::wasm_bindgen_test;
use web_time::Instant;

use super::{fetch_available, FetchTransport, CALLS};
use crate::grpc_web::{self, FetchEndpoint, MAX_REPLY_BYTES};
use crate::{
    CallId, CallPoll, FakeConfig, FakeOnline, Method, OnlineClient, OnlineError, OnlineTransport,
    PlatformToken, MAX_QUEUED_CALLS,
};

/// The stand-in: `globalThis.eucFetch` holds the script (`mode`, `status`, `headers`,
/// `chunks`) and records `calls` (each `{url, init}`), `aborted` and `pulls`. Modes: `reply`
/// (the chunks as the body), `nobody`, `big` (1 MiB chunks without end), `hang` (no head until
/// aborted), `hangBody` (a head, then a body that waits until aborted), `reject` (a network
/// fault) and `serve` (the body from `globalThis.eucServe(url, bytes)`).
const STAND_IN: &str = "return function (url, init) { \
    const s = globalThis.eucFetch; \
    s.calls.push({ url, init }); \
    return new Promise((resolve, reject) => { \
        const abort = () => { s.aborted += 1; reject(new DOMException('aborted', 'AbortError')); }; \
        if (init.signal.aborted) { abort(); return; } \
        init.signal.addEventListener('abort', abort); \
        if (s.mode === 'reject') { setTimeout(() => reject(new TypeError('Failed to fetch')), 0); return; } \
        if (s.mode === 'hang') { return; } \
        let body; \
        if (s.mode === 'big') { \
            body = new ReadableStream({ pull(c) { s.pulls += 1; c.enqueue(new Uint8Array(1 << 20)); } }); \
        } else if (s.mode === 'hangBody') { \
            body = new ReadableStream({ start(c) { init.signal.addEventListener('abort', () => c.error(new DOMException('aborted', 'AbortError'))); } }); \
        } else if (s.mode === 'nobody') { \
            body = null; \
        } else if (s.mode === 'serve') { \
            const bytes = globalThis.eucServe(url, new Uint8Array(init.body)); \
            body = new ReadableStream({ start(c) { c.enqueue(bytes); c.close(); } }); \
        } else { \
            body = new ReadableStream({ start(c) { for (const ch of s.chunks) c.enqueue(new Uint8Array(ch)); c.close(); } }); \
        } \
        setTimeout(() => resolve(new Response(body, { status: s.status, headers: s.headers })), 0); \
    }); \
};";

struct StandIn {
    own: JsValue,
}

impl StandIn {
    /// Installs the stand-in with `script`, a JS object literal merged into the defaults.
    fn install(script: &str) -> Self {
        let global = js_sys::global();
        let own = Reflect::get(&global, &"fetch".into()).expect("reads fetch");
        let fetch = Function::new_no_args(STAND_IN)
            .call0(&JsValue::NULL)
            .expect("makes the stand-in");
        Reflect::set(&global, &"fetch".into(), &fetch).expect("sets fetch");
        Function::new_no_args(&format!(
            "globalThis.eucFetch = Object.assign({{ calls: [], aborted: 0, pulls: 0, mode: 'reply', \
             status: 200, headers: {{ 'content-type': 'application/grpc-web+proto' }}, chunks: [] }}, {script});"
        ))
        .call0(&JsValue::NULL)
        .expect("sets the script");
        Self { own }
    }

    fn state(&self, key: &str) -> JsValue {
        let s = Reflect::get(&js_sys::global(), &"eucFetch".into()).unwrap();
        Reflect::get(&s, &key.into()).unwrap()
    }

    fn aborted(&self) -> u32 {
        self.state("aborted").as_f64().unwrap() as u32
    }

    fn call(&self, i: u32) -> (String, JsValue) {
        let calls: Array = self.state("calls").dyn_into().unwrap();
        let call = calls.get(i);
        (
            Reflect::get(&call, &"url".into())
                .unwrap()
                .as_string()
                .unwrap(),
            Reflect::get(&call, &"init".into()).unwrap(),
        )
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let global = js_sys::global();
        Reflect::set(&global, &"fetch".into(), &self.own).expect("restores fetch");
        let _ = Reflect::delete_property(&global.clone(), &"eucFetch".into());
        let _ = Reflect::delete_property(&global, &"eucServe".into());
    }
}

/// A JS array literal of `bytes`.
fn js_bytes(bytes: &[u8]) -> String {
    let list: Vec<String> = bytes.iter().map(u8::to_string).collect();
    format!("[{}]", list.join(","))
}

fn frame(flag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![flag];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn transport() -> FetchTransport {
    FetchTransport::new(FetchEndpoint::https("online.test", 443).unwrap()).expect("a transport")
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

/// The calls the table still holds for `t`.
fn held(t: &FetchTransport) -> usize {
    CALLS.with(|calls| {
        calls
            .borrow()
            .values()
            .filter(|e| e.owner == t.owner)
            .count()
    })
}

/// One turn of the page's event loop, in which the fetch's promises settle.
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

/// Polls until the call is ready.
async fn reply(t: &mut FetchTransport, call: CallId) -> Result<Vec<u8>, OnlineError> {
    for _ in 0..1000 {
        match t.poll(call) {
            CallPoll::Ready(result) => return result,
            CallPoll::Pending => next_turn().await,
        }
    }
    panic!("the call never settled");
}

/// Node has fetch and AbortController; a page without fetch refuses the transport.
#[wasm_bindgen_test]
fn a_page_without_fetch_refuses_the_transport() {
    assert!(fetch_available());
    let global = js_sys::global();
    let own = Reflect::get(&global, &"fetch".into()).unwrap();
    Reflect::delete_property(&global.clone(), &"fetch".into()).unwrap();
    let refused = FetchTransport::new(FetchEndpoint::https("online.test", 443).unwrap());
    Reflect::set(&global, &"fetch".into(), &own).unwrap();
    assert_eq!(
        refused.unwrap_err(),
        OnlineError::Transport("this page has no fetch".into())
    );
}

/// A call is one CORS POST of one data frame with the gRPC-Web headers and no credentials, and
/// its reply's frames, split across chunks anywhere, read as the socket transport reads them.
#[wasm_bindgen_test]
async fn a_call_posts_grpc_web_and_reads_its_reply() {
    let mut body = frame(0, b"profile");
    body.extend(frame(0x80, b"grpc-status:0\r\n"));
    let (a, b) = body.split_at(3);
    let stand_in = StandIn::install(&format!("{{ chunks: [{}, {}] }}", js_bytes(a), js_bytes(b)));
    let mut t = transport();
    let call = t
        .start(
            Method::GetProfile,
            Some(&[0xab, 0x01]),
            b"req".to_vec(),
            soon(),
        )
        .unwrap();
    assert!(!t.is_ready(call));
    assert_eq!(reply(&mut t, call).await, Ok(b"profile".to_vec()));
    assert_eq!(held(&t), 0, "a polled reply is not kept");

    let (url, init) = stand_in.call(0);
    assert_eq!(
        url,
        format!("https://online.test{}", Method::GetProfile.path())
    );
    let field = |key: &str| Reflect::get(&init, &key.into()).unwrap();
    assert_eq!(field("method"), "POST");
    assert_eq!(field("mode"), "cors");
    assert_eq!(field("credentials"), "omit");
    assert_eq!(field("redirect"), "error");
    assert_eq!(field("cache"), "no-store");
    let headers = field("headers");
    let header = |key: &str| Reflect::get(&headers, &key.into()).unwrap().as_string();
    assert_eq!(
        header("content-type").as_deref(),
        Some("application/grpc-web+proto")
    );
    assert_eq!(header("x-grpc-web").as_deref(), Some("1"));
    assert_eq!(header("authorization").as_deref(), Some("Bearer ab01"));
    let timeout = header("grpc-timeout").unwrap();
    assert!(
        timeout.ends_with('m') || timeout.ends_with('S'),
        "{timeout}"
    );
    assert_eq!(Object::keys(headers.unchecked_ref::<Object>()).length(), 5);
    let sent = Uint8Array::new(&field("body")).to_vec();
    assert_eq!(sent, grpc_web::request_body(b"req"));
}

/// A trailers-only reply takes its status from the head, a non-200 reply with no status from
/// its HTTP status, and a failed call's status from the trailer frame.
#[wasm_bindgen_test]
async fn statuses_come_from_the_head_the_http_status_or_the_trailers() {
    let mut t = transport();
    {
        let _s = StandIn::install(
            "{ mode: 'nobody', headers: { 'grpc-status': '7', 'grpc-message': 'blocked%20you' } }",
        );
        let call = t
            .start(Method::GetProfile, None, Vec::new(), soon())
            .unwrap();
        assert_eq!(
            reply(&mut t, call).await,
            Err(OnlineError::Status {
                code: crate::StatusCode::PermissionDenied,
                message: "blocked you".into()
            })
        );
    }
    {
        let _s = StandIn::install(&format!(
            "{{ status: 503, headers: {{ 'content-type': 'text/html' }}, chunks: [{}] }}",
            js_bytes(b"<html>busy</html>")
        ));
        let call = t
            .start(Method::GetProfile, None, Vec::new(), soon())
            .unwrap();
        assert_eq!(
            reply(&mut t, call).await,
            Err(OnlineError::Status {
                code: crate::StatusCode::Unavailable,
                message: "HTTP 503".into()
            })
        );
    }
    {
        let _s = StandIn::install(&format!(
            "{{ chunks: [{}] }}",
            js_bytes(&frame(0x80, b"grpc-status:16\r\n"))
        ));
        let call = t
            .start(Method::GetProfile, None, Vec::new(), soon())
            .unwrap();
        assert!(matches!(
            reply(&mut t, call).await,
            Err(OnlineError::Status {
                code: crate::StatusCode::Unauthenticated,
                ..
            })
        ));
    }
}

/// A body is read only up to the reply cap: past it the call fails and its fetch is aborted,
/// and a declared length past it fails before any of the body is read.
#[wasm_bindgen_test]
async fn a_reply_past_the_cap_is_refused_and_its_fetch_aborted() {
    let mut t = transport();
    {
        let s = StandIn::install("{ mode: 'big' }");
        let call = t
            .start(Method::GetProfileBytes, None, Vec::new(), soon())
            .unwrap();
        assert_eq!(
            reply(&mut t, call).await,
            Err(OnlineError::Transport("reply too large".into()))
        );
        assert_eq!(s.aborted(), 1);
        let pulls = s.state("pulls").as_f64().unwrap() as usize;
        assert!(
            pulls <= MAX_REPLY_BYTES / (1 << 20) + 3,
            "{pulls} chunks pulled"
        );
    }
    {
        let s = StandIn::install(
            "{ headers: { 'content-type': 'application/grpc-web+proto', 'content-length': '99999999' }, chunks: [] }",
        );
        let call = t
            .start(Method::GetProfileBytes, None, Vec::new(), soon())
            .unwrap();
        assert_eq!(
            reply(&mut t, call).await,
            Err(OnlineError::Transport("reply too large".into()))
        );
        assert_eq!(s.aborted(), 1);
    }
    assert_eq!(held(&t), 0);
}

/// A network fault, a refused preflight and a CORS refusal all fail the call the same way.
#[wasm_bindgen_test]
async fn a_failed_fetch_is_a_transport_error() {
    let _s = StandIn::install("{ mode: 'reject' }");
    let mut t = transport();
    let call = t
        .start(Method::GetProfile, None, Vec::new(), soon())
        .unwrap();
    assert_eq!(
        reply(&mut t, call).await,
        Err(OnlineError::Transport("fetch failed".into()))
    );
    assert_eq!(held(&t), 0);
}

/// Cancelling a call aborts its fetch, before or after its head, and the call is forgotten
/// once the abort settles; dropping the transport aborts every call it has.
#[wasm_bindgen_test]
async fn cancel_and_drop_abort_the_fetches() {
    for mode in ["hang", "hangBody"] {
        let s = StandIn::install(&format!("{{ mode: '{mode}' }}"));
        let mut t = transport();
        let call = t
            .start(Method::GetProfile, None, Vec::new(), soon())
            .unwrap();
        next_turn().await;
        next_turn().await;
        assert_eq!(t.poll(call), CallPoll::Pending);
        t.cancel(call);
        assert_eq!(t.poll(call), CallPoll::Ready(Err(OnlineError::Cancelled)));
        next_turn().await;
        assert_eq!(s.aborted(), 1, "{mode}");
        assert_eq!(held(&t), 0, "{mode}: the settled abort drops the call");
    }
    let s = StandIn::install("{ mode: 'hang' }");
    let mut t = transport();
    let owner = t.owner;
    t.start(Method::GetProfile, None, Vec::new(), soon())
        .unwrap();
    t.start(Method::GetProfile, None, Vec::new(), soon())
        .unwrap();
    drop(t);
    next_turn().await;
    assert_eq!(s.aborted(), 2);
    let left = CALLS.with(|calls| calls.borrow().values().filter(|e| e.owner == owner).count());
    assert_eq!(left, 0);
}

/// A call past its deadline is aborted and forgotten at the next start, and the transport
/// refuses calls past [`MAX_QUEUED_CALLS`].
#[wasm_bindgen_test]
async fn late_calls_are_reaped_and_the_queue_is_capped() {
    let s = StandIn::install("{ mode: 'hang' }");
    let mut t = transport();
    let late = t
        .start(Method::GetProfile, None, Vec::new(), Instant::now())
        .unwrap();
    for _ in 1..MAX_QUEUED_CALLS {
        t.start(Method::GetProfile, None, Vec::new(), soon())
            .unwrap();
    }
    assert_eq!(s.aborted(), 1, "the late call was aborted");
    assert_eq!(t.poll(late), CallPoll::Ready(Err(OnlineError::Cancelled)));
    next_turn().await;
    t.start(Method::GetProfile, None, Vec::new(), soon())
        .unwrap();
    assert_eq!(
        t.start(Method::GetProfile, None, Vec::new(), soon()),
        Err(OnlineError::Transport("too many calls".into()))
    );
    drop(t);
    next_turn().await;
}

/// A sign-in, then a call that carries its auth token, through [`OnlineClient`] over the
/// stand-in, with [`FakeOnline`] answering each POST as the services would.
#[wasm_bindgen_test]
async fn a_client_signs_in_and_reads_its_profile_over_fetch() {
    let _s = StandIn::install("{ mode: 'serve' }");
    let config = FakeConfig::new(
        0x4f4e_4c4e_3236,
        euc_transport::Key::derive("euc online fetch test", b"server"),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
    );
    let fake = std::rc::Rc::new(std::cell::RefCell::new(FakeOnline::new(config)));
    let served = fake.clone();
    let serve = Closure::<dyn FnMut(String, Uint8Array) -> Uint8Array>::new(
        move |url: String, body: Uint8Array| {
            let path = url.strip_prefix("https://online.test").unwrap();
            let method = Method::from_path(path).expect("a known method");
            let body = body.to_vec();
            assert_eq!(&body[..5], &[0, 0, 0, 0, (body.len() - 5) as u8][..]);
            let auth = js_sys::eval("globalThis.eucFetch.calls.at(-1).init.headers.authorization")
                .ok()
                .and_then(|v| v.as_string())
                .map(|v| {
                    let hex = v.strip_prefix("Bearer ").unwrap();
                    (0..hex.len())
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                        .collect::<Vec<u8>>()
                });
            let mut fake = served.borrow_mut();
            let id = fake
                .start(method, auth.as_deref(), body[5..].to_vec(), soon())
                .unwrap();
            let result = match fake.poll(id) {
                CallPoll::Ready(result) => result,
                CallPoll::Pending => panic!("the fake answers at once"),
            };
            let mut reply = Vec::new();
            match result {
                Ok(message) => {
                    reply.extend(frame(0, &message));
                    reply.extend(frame(0x80, b"grpc-status:0\r\n"));
                }
                Err(OnlineError::Status { code, .. }) => {
                    reply.extend(frame(
                        0x80,
                        format!("grpc-status:{}\r\n", code as u32).as_bytes(),
                    ));
                }
                Err(other) => panic!("{other:?}"),
            }
            Uint8Array::from(&reply[..])
        },
    );
    Reflect::set(&js_sys::global(), &"eucServe".into(), serve.as_ref()).unwrap();

    let mut client = OnlineClient::new(transport());
    let mut login = client
        .login(PlatformToken {
            platform: "dev".into(),
            token: b"ada".to_vec(),
        })
        .unwrap();
    let profile = loop {
        match client.poll(&mut login) {
            std::task::Poll::Ready(result) => break result.expect("signed in"),
            std::task::Poll::Pending => next_turn().await,
        }
    };
    // "ada" is not a dev sign-in token, so the fake names the account by its id.
    assert!(profile.name.starts_with("dev-"), "{}", profile.name);
    let mut again = client.get_profile().expect("logged in");
    let fetched = loop {
        match client.poll(&mut again) {
            std::task::Poll::Ready(result) => break result.expect("the profile"),
            std::task::Poll::Pending => next_turn().await,
        }
    };
    assert_eq!(fetched.account, profile.account);
    drop(serve);
}
