//! The online services from a browser build (ONLN-26): an [`OnlineTransport`] that posts each
//! unary gRPC-Web call with the page's `fetch`, so sign-in, parties, matchmaking and profile
//! roaming work from the page. The headers, the framing and the reply rules are
//! [`grpc_web`](crate::grpc_web)'s, the same the socket transport (ONLN-11) uses; the browser
//! owns the connections, TLS and its trust store.
//!
//! `fetch` and the reply's body stream are reached through `js_sys` calls by name, not `web-sys`
//! bindings, and answer on later turns of the page's event loop: promise callbacks read the
//! reply's head, then its body a chunk at a time, refusing a reply past
//! [`MAX_REPLY_BYTES`](crate::grpc_web::MAX_REPLY_BYTES) as it arrives, and leave the outcome
//! for [`OnlineTransport::poll`]. No async executor is linked. The callbacks are three closures
//! made once per thread and never dropped, each bound to a call's key, so a call that settles
//! after its transport was dropped finds nothing and does nothing.
//!
//! The JS objects live in a per-thread table, so [`FetchTransport`] itself is `Send`; it must be
//! used on the thread that made it (the page's main thread while a browser build has no worker
//! threads, KERN-33).
//!
//! **Cross-origin.** The page and the services are different origins, so the browser sends a
//! CORS preflight first: the services answer it only for origins on their `online.web_origins`
//! list. A refused preflight, a network fault and a CORS refusal all look the same to the page,
//! and fail the call with `Transport("fetch failed")`. No cookie or other credential is sent
//! (`credentials: "omit"`): the auth token travels in `authorization`, and a redirect is refused.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_time::Instant;

use crate::grpc_web::{
    self, FetchEndpoint, FetchHead, MAX_AUTH_BYTES, MAX_MESSAGE_BYTES, MAX_REPLY_BYTES,
};
use crate::{
    CallId, CallPoll, Method, OnlineError, OnlineTransport, MAX_QUEUED_CALLS, REPLY_LINGER,
};

fn transport(what: &str) -> OnlineError {
    OnlineError::Transport(what.to_string())
}

fn get(target: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(target, &JsValue::from_str(key))
}

fn call(target: &JsValue, method: &str, args: &[&JsValue]) -> Result<JsValue, JsValue> {
    let function: Function = get(target, method)?.dyn_into()?;
    let array = Array::new();
    for arg in args {
        array.push(arg);
    }
    Reflect::apply(&function, target, &array)
}

fn set(target: &Object, key: &str, value: &JsValue) {
    // Setting a property on a plain object this module made cannot fail.
    let _ = Reflect::set(target, &JsValue::from_str(key), value);
}

/// Whether this page has `fetch` and `AbortController`.
pub fn fetch_available() -> bool {
    let global = js_sys::global();
    ["fetch", "AbortController"]
        .iter()
        .all(|name| Reflect::has(&global, &JsValue::from_str(name)).unwrap_or(false))
}

/// A header of a `fetch` reply, if the page may read it: a CORS reply shows only the
/// safelisted headers and those the services expose (`grpc-status`, `grpc-message`).
fn header(headers: &JsValue, name: &str) -> Option<String> {
    call(headers, "get", &[&JsValue::from_str(name)])
        .ok()
        .and_then(|v| v.as_string())
}

/// Where a call is.
enum Phase {
    /// The fetch, or a read of its body, is pending.
    Waiting,
    /// The outcome, kept until polled or [`REPLY_LINGER`] past the deadline.
    Done(Result<Vec<u8>, OnlineError>),
    /// Given up while a promise was pending: the entry goes when that promise settles.
    Cancelled,
}

/// A call's JS side and what has arrived, kept on the thread that started it.
struct JsCall {
    /// The transport that started it.
    owner: u64,
    deadline: Instant,
    controller: JsValue,
    /// The reply body's reader, once the head is in.
    reader: Option<JsValue>,
    head: Option<OwnedHead>,
    body: Vec<u8>,
    phase: Phase,
}

struct OwnedHead {
    status: u16,
    content_type: Option<String>,
    grpc_status: Option<String>,
    grpc_message: Option<String>,
}

impl OwnedHead {
    fn borrow(&self) -> FetchHead<'_> {
        FetchHead {
            status: self.status,
            content_type: self.content_type.as_deref(),
            grpc_status: self.grpc_status.as_deref(),
            grpc_message: self.grpc_message.as_deref(),
        }
    }
}

/// The promise callbacks, each called with a call's key bound first.
struct Callbacks {
    on_head: KeyedCallback,
    on_chunk: KeyedCallback,
    on_fail: KeyedCallback,
}

impl Callbacks {
    fn new() -> Self {
        Self {
            on_head: Closure::new(|key: JsValue, response: JsValue| {
                if let Some(key) = key_of(&key) {
                    on_head(key, &response);
                }
            }),
            on_chunk: Closure::new(|key: JsValue, chunk: JsValue| {
                if let Some(key) = key_of(&key) {
                    on_chunk(key, &chunk);
                }
            }),
            on_fail: Closure::new(|key: JsValue, _err: JsValue| {
                if let Some(key) = key_of(&key) {
                    on_fail(key);
                }
            }),
        }
    }
}

thread_local! {
    static CALLBACKS: Callbacks = Callbacks::new();
    static CALLS: RefCell<BTreeMap<u64, JsCall>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT_KEY: Cell<u64> = const { Cell::new(1) };
    static NEXT_OWNER: Cell<u64> = const { Cell::new(1) };
}

fn key_of(value: &JsValue) -> Option<u64> {
    value.as_f64().map(|k| k as u64)
}

/// A callback taking a call's key, then the promise's value.
type KeyedCallback = Closure<dyn FnMut(JsValue, JsValue)>;

/// `promise.then(callback(key), on_fail(key))`.
fn then(
    promise: &JsValue,
    key: u64,
    pick: fn(&Callbacks) -> &KeyedCallback,
) -> Result<(), JsValue> {
    let key = JsValue::from_f64(key as f64);
    CALLBACKS.with(|cb| {
        let ok: &Function = pick(cb).as_ref().unchecked_ref();
        let fail: &Function = cb.on_fail.as_ref().unchecked_ref();
        let ok = ok.bind1(&JsValue::NULL, &key);
        let fail = fail.bind1(&JsValue::NULL, &key);
        call(promise, "then", &[&ok, &fail]).map(|_| ())
    })
}

/// Settles a waiting call; a cancelled one is dropped.
fn settle(key: u64, outcome: Result<Vec<u8>, OnlineError>) {
    CALLS.with(|calls| {
        let mut calls = calls.borrow_mut();
        let cancelled = match calls.get_mut(&key) {
            Some(entry) if matches!(entry.phase, Phase::Waiting) => {
                entry.phase = Phase::Done(outcome);
                entry.reader = None;
                entry.head = None;
                entry.body = Vec::new();
                false
            }
            Some(entry) => matches!(entry.phase, Phase::Cancelled),
            None => false,
        };
        if cancelled {
            calls.remove(&key);
        }
    });
}

/// Fails a waiting call and aborts its fetch.
fn fail_and_abort(key: u64, err: OnlineError) {
    let controller = CALLS.with(|calls| calls.borrow().get(&key).map(|e| e.controller.clone()));
    settle(key, Err(err));
    if let Some(controller) = controller {
        let _ = call(&controller, "abort", &[]);
    }
}

/// Whether the call still wants its promise's value; a cancelled one is dropped here.
fn still_waiting(key: u64) -> bool {
    CALLS.with(|calls| {
        let mut calls = calls.borrow_mut();
        match calls.get(&key).map(|e| &e.phase) {
            Some(Phase::Waiting) => true,
            Some(Phase::Cancelled) => {
                calls.remove(&key);
                false
            }
            _ => false,
        }
    })
}

fn on_head(key: u64, response: &JsValue) {
    if !still_waiting(key) {
        return;
    }
    let status = get(response, "status")
        .ok()
        .and_then(|s| s.as_f64())
        .unwrap_or(0.0);
    let headers = get(response, "headers").unwrap_or(JsValue::UNDEFINED);
    let head = OwnedHead {
        status: status as u16,
        content_type: header(&headers, "content-type"),
        grpc_status: header(&headers, "grpc-status"),
        grpc_message: header(&headers, "grpc-message"),
    };
    let declared = header(&headers, "content-length").and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|len| len > MAX_REPLY_BYTES as u64) {
        fail_and_abort(key, transport("reply too large"));
        return;
    }
    let body = get(response, "body").unwrap_or(JsValue::NULL);
    if body.is_null() || body.is_undefined() {
        settle(key, grpc_web::read_fetch_reply(&head.borrow(), &[]));
        return;
    }
    let reader = match call(&body, "getReader", &[]) {
        Ok(reader) => reader,
        Err(_) => {
            fail_and_abort(key, transport("fetch failed"));
            return;
        }
    };
    CALLS.with(|calls| {
        if let Some(entry) = calls.borrow_mut().get_mut(&key) {
            entry.head = Some(head);
            entry.reader = Some(reader.clone());
        }
    });
    read_next(key, &reader);
}

fn read_next(key: u64, reader: &JsValue) {
    let pending = call(reader, "read", &[]).and_then(|p| then(&p, key, |cb| &cb.on_chunk));
    if pending.is_err() {
        fail_and_abort(key, transport("fetch failed"));
    }
}

fn on_chunk(key: u64, chunk: &JsValue) {
    if !still_waiting(key) {
        return;
    }
    let done = get(chunk, "done")
        .ok()
        .and_then(|d| d.as_bool())
        .unwrap_or(true);
    if done {
        let outcome = CALLS.with(|calls| {
            let calls = calls.borrow();
            let entry = calls.get(&key)?;
            Some(match &entry.head {
                Some(head) => grpc_web::read_fetch_reply(&head.borrow(), &entry.body),
                None => Err(transport("no reply head")),
            })
        });
        if let Some(outcome) = outcome {
            settle(key, outcome);
        }
        return;
    }
    let Ok(bytes) = get(chunk, "value").and_then(|v| v.dyn_into::<Uint8Array>()) else {
        fail_and_abort(key, transport("fetch failed"));
        return;
    };
    let len = bytes.length() as usize;
    let reader = CALLS.with(|calls| {
        let mut calls = calls.borrow_mut();
        let entry = calls.get_mut(&key)?;
        if entry.body.len() + len > MAX_REPLY_BYTES {
            return None;
        }
        let at = entry.body.len();
        entry.body.resize(at + len, 0);
        bytes.copy_to(&mut entry.body[at..]);
        entry.reader.clone()
    });
    match reader {
        Some(reader) => read_next(key, &reader),
        None => fail_and_abort(key, transport("reply too large")),
    }
}

fn on_fail(key: u64) {
    // A network fault, a refused preflight or CORS check, and an abort look the same here.
    settle(key, Err(transport("fetch failed")));
}

/// The [`OnlineTransport`] of a browser build: each call is one `fetch` to the services.
/// Make it with [`FetchTransport::new`] and give it to an [`crate::OnlineClient`]; it needs no
/// driver or connector job, since the page's event loop runs the fetches.
#[derive(Debug)]
pub struct FetchTransport {
    owner: u64,
    endpoint: FetchEndpoint,
}

impl FetchTransport {
    /// A transport posting to `endpoint`. Fails on a page without `fetch` or
    /// `AbortController`.
    pub fn new(endpoint: FetchEndpoint) -> Result<Self, OnlineError> {
        if !fetch_available() {
            return Err(transport("this page has no fetch"));
        }
        let owner = NEXT_OWNER.with(|n| {
            let owner = n.get();
            n.set(owner + 1);
            owner
        });
        Ok(Self { owner, endpoint })
    }

    /// Whether the call's reply is in, so a [`OnlineTransport::poll`] would be ready. Does not
    /// take it.
    pub fn is_ready(&self, call: CallId) -> bool {
        CALLS.with(|calls| {
            calls
                .borrow()
                .get(&call.0)
                .is_some_and(|e| e.owner == self.owner && matches!(e.phase, Phase::Done(_)))
        })
    }

    /// Forgets this transport's calls past their deadline, and replies kept [`REPLY_LINGER`]
    /// past it, aborting their fetches.
    fn reap(&self, now: Instant) {
        let mut aborts = Vec::new();
        CALLS.with(|calls| {
            calls.borrow_mut().retain(|_, e| {
                if e.owner != self.owner {
                    return true;
                }
                match e.phase {
                    Phase::Waiting if now >= e.deadline => {
                        aborts.push(e.controller.clone());
                        e.phase = Phase::Cancelled;
                        true
                    }
                    Phase::Done(_) => now < e.deadline + REPLY_LINGER,
                    _ => true,
                }
            });
        });
        for controller in aborts {
            let _ = call(&controller, "abort", &[]);
        }
    }

    fn post(
        &self,
        key: u64,
        method: Method,
        auth: Option<&[u8]>,
        request: &[u8],
        timeout: std::time::Duration,
    ) -> Result<JsValue, JsValue> {
        let global = js_sys::global();
        let controller_class: Function = get(&global, "AbortController")?.dyn_into()?;
        let controller = Reflect::construct(&controller_class, &Array::new())?;
        let headers = Object::new();
        for (name, mut value) in grpc_web::request_headers(auth, timeout) {
            set(&headers, name, &JsValue::from_str(&value));
            // The page's copy is the browser's; ours is wiped once handed over (ONLN-28).
            zeroize::Zeroize::zeroize(&mut value);
        }
        let body = grpc_web::request_body(request);
        let init = Object::new();
        set(&init, "method", &"POST".into());
        set(&init, "headers", &headers);
        set(&init, "body", &Uint8Array::from(&body[..]));
        set(&init, "signal", &get(&controller, "signal")?);
        set(&init, "mode", &"cors".into());
        set(&init, "credentials", &"omit".into());
        set(&init, "cache", &"no-store".into());
        set(&init, "redirect", &"error".into());
        set(&init, "referrerPolicy", &"no-referrer".into());
        let url = JsValue::from_str(&self.endpoint.url(method.path()));
        let promise = call(&global, "fetch", &[&url, &init])?;
        then(&promise, key, |cb| &cb.on_head)?;
        Ok(controller)
    }
}

impl Drop for FetchTransport {
    fn drop(&mut self) {
        let mine: Vec<u64> = CALLS.with(|calls| {
            calls
                .borrow()
                .iter()
                .filter(|(_, e)| e.owner == self.owner)
                .map(|(k, _)| *k)
                .collect()
        });
        for key in mine {
            self.cancel(CallId(key));
        }
    }
}

impl OnlineTransport for FetchTransport {
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: Instant,
    ) -> Result<CallId, OnlineError> {
        if request.len() > MAX_MESSAGE_BYTES {
            return Err(transport("request too large"));
        }
        if auth.is_some_and(|token| token.len() > MAX_AUTH_BYTES) {
            return Err(transport("auth token too large"));
        }
        // The client SDK keeps real time for call deadlines, off the fixed tick.
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        self.reap(now);
        let active = CALLS.with(|calls| {
            calls
                .borrow()
                .values()
                .filter(|e| e.owner == self.owner && !matches!(e.phase, Phase::Done(_)))
                .count()
        });
        if active >= MAX_QUEUED_CALLS {
            return Err(transport("too many calls"));
        }
        let key = NEXT_KEY.with(|n| {
            let key = n.get();
            n.set(key + 1);
            key
        });
        let timeout = deadline.saturating_duration_since(now);
        let controller = self
            .post(key, method, auth, &request, timeout)
            .map_err(|_| transport("fetch failed"))?;
        CALLS.with(|calls| {
            calls.borrow_mut().insert(
                key,
                JsCall {
                    owner: self.owner,
                    deadline,
                    controller,
                    reader: None,
                    head: None,
                    body: Vec::new(),
                    phase: Phase::Waiting,
                },
            )
        });
        Ok(CallId(key))
    }

    fn poll(&mut self, call: CallId) -> CallPoll {
        CALLS.with(|calls| {
            let mut calls = calls.borrow_mut();
            match calls.get(&call.0) {
                Some(e) if e.owner == self.owner => match e.phase {
                    Phase::Waiting => CallPoll::Pending,
                    Phase::Done(_) => match calls.remove(&call.0).map(|e| e.phase) {
                        Some(Phase::Done(result)) => CallPoll::Ready(result),
                        _ => CallPoll::Ready(Err(OnlineError::Cancelled)),
                    },
                    Phase::Cancelled => CallPoll::Ready(Err(OnlineError::Cancelled)),
                },
                _ => CallPoll::Ready(Err(OnlineError::Cancelled)),
            }
        })
    }

    fn cancel(&mut self, call: CallId) {
        let controller = CALLS.with(|calls| {
            let mut calls = calls.borrow_mut();
            match calls.get_mut(&call.0) {
                Some(e) if e.owner == self.owner => match e.phase {
                    Phase::Waiting => {
                        e.phase = Phase::Cancelled;
                        Some(e.controller.clone())
                    }
                    Phase::Done(_) => {
                        calls.remove(&call.0);
                        None
                    }
                    Phase::Cancelled => None,
                },
                _ => None,
            }
        });
        // Its pending promise rejects with the abort, and that drops the entry.
        if let Some(controller) = controller {
            let _ = self::call(&controller, "abort", &[]);
        }
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
