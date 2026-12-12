//! The transport's socket in a browser (TRAN-34): a WebTransport session's unreliable
//! datagrams, which carry the same packets UDP does natively. Channels, reliability, encryption
//! and congestion stay the transport's own; the browser's QUIC session to the gateway (TRAN-35)
//! is only the pipe. It is reached through `js_sys` calls by name, not `web-sys` bindings, so no
//! unstable `web-sys` API is needed.
//!
//! The session answers on later turns of the page's event loop: promise callbacks open it and
//! copy each incoming datagram into an inbox that [`DatagramIo::recv`] drains, and sends go to
//! the datagram writer without waiting for its promise. No async executor is linked (no
//! `wasm-bindgen-futures`, whose lock entry names tokio, so `xtask check-server` keeps it out of
//! a shared crate): the game polls [`WebTransportIo::state`] from its frame. The JS objects live in a per-thread table,
//! so [`WebTransportIo`] itself is `Send`; it must be used on the thread that opened it (the
//! page's main thread while a browser build has no worker threads, KERN-33).
//!
//! A WebTransport datagram is at most the session's `maxDatagramSize`, so
//! [`web_transport_config`] caps the transport's MTU there and turns path MTU discovery
//! (TRAN-03) off: the browser's QUIC does its own.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::config::web_transport_config;
use crate::io::DatagramIo;
use crate::wire::MAX_DATAGRAM;
use crate::{Endpoint, EndpointDesc, NetInstant, TransportError};

/// The most datagrams the inbox holds before it drops the oldest, as a full socket buffer
/// would: a second of a 128 Hz server's snapshots with room to spare.
pub const WEB_INBOX_DATAGRAMS: usize = 1024;

/// The most datagrams queued while the session is still opening; later ones are dropped, as
/// UDP drops what it cannot send.
pub const WEB_OPENING_DATAGRAMS: usize = 64;

/// Where a [`WebTransportIo`]'s session is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebSessionState {
    /// `ready` has not settled.
    Opening,
    /// Open, with the session's `maxDatagramSize`.
    Open { max_datagram: usize },
    /// The session failed or closed, and why. Sends are dropped and nothing more arrives.
    Closed(String),
}

/// What the session's tasks hand back.
struct Shared {
    state: WebSessionState,
    inbox: VecDeque<Vec<u8>>,
    /// Datagrams the inbox dropped because it was full.
    dropped: u64,
}

/// A session's JS side, kept on the thread that opened it.
struct Entry {
    transport: JsValue,
    writer: Option<JsValue>,
    reader: Option<JsValue>,
    /// Swallows a rejected write, which the session's own state reports.
    on_reject: Closure<dyn FnMut(JsValue)>,
    /// `ready` resolved: takes the writer and reader and starts reading. Held only so the
    /// callback lives as long as the session.
    _on_ready: Closure<dyn FnMut(JsValue)>,
    /// A read finished: keeps the datagram and reads again.
    on_read: Closure<dyn FnMut(JsValue)>,
    /// `ready` or a read rejected: the session is closed.
    on_fail: Closure<dyn FnMut(JsValue)>,
}

thread_local! {
    static SESSIONS: RefCell<BTreeMap<u64, Entry>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// Whether this page has the `WebTransport` class.
pub fn web_transport_available() -> bool {
    Reflect::has(&js_sys::global(), &JsValue::from_str("WebTransport")).unwrap_or(false)
}

fn js_error(what: &str, err: &JsValue) -> TransportError {
    let why = err
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| err.as_string())
        .unwrap_or_else(|| format!("{err:?}"));
    TransportError::Config(format!("WebTransport {what}: {why}"))
}

fn get(target: &JsValue, key: &str) -> Result<JsValue, TransportError> {
    Reflect::get(target, &JsValue::from_str(key)).map_err(|e| js_error(key, &e))
}

fn call(target: &JsValue, method: &str, args: &[&JsValue]) -> Result<JsValue, TransportError> {
    let function: Function = get(target, method)?
        .dyn_into()
        .map_err(|_| TransportError::Config(format!("WebTransport: {method} is not a function")))?;
    let array = Array::new();
    for arg in args {
        array.push(arg);
    }
    Reflect::apply(&function, target, &array).map_err(|e| js_error(method, &e))
}

fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), TransportError> {
    Reflect::set(target, &JsValue::from_str(key), value)
        .map(|_| ())
        .map_err(|e| js_error(key, &e))
}

/// The transport's datagrams over a browser's WebTransport session to a gateway (TRAN-35).
/// The session has one peer, the dedicated server behind the gateway: every datagram is sent
/// to it whatever address the endpoint names, and every one received is from `server`, the
/// address the connect token names.
pub struct WebTransportIo {
    id: u64,
    server: SocketAddr,
    shared: Arc<Mutex<Shared>>,
    /// Datagrams sent while the session was opening, sent once it opens.
    opening: VecDeque<Vec<u8>>,
}

impl std::fmt::Debug for WebTransportIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebTransportIo")
            .field("id", &self.id)
            .field("server", &self.server)
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl WebTransportIo {
    /// Starts a session to the gateway at `url` (`https://host:port/path`). With
    /// `certificate_hashes` (each the SHA-256 of a DER certificate), the browser accepts the
    /// gateway's certificate by hash instead of the web PKI: development gateways only, and
    /// Chrome then takes only ECDSA P-256 certificates valid for 14 days or less. Returns at
    /// once; [`WebTransportIo::state`] says when the session is open (poll it from the
    /// frame).
    pub fn open(
        url: &str,
        certificate_hashes: &[[u8; 32]],
        server: SocketAddr,
    ) -> Result<Self, TransportError> {
        if !web_transport_available() {
            return Err(TransportError::Config(
                "this browser has no WebTransport".into(),
            ));
        }
        let options = Object::new();
        if !certificate_hashes.is_empty() {
            let hashes = Array::new();
            for hash in certificate_hashes {
                let entry = Object::new();
                set(&entry, "algorithm", &JsValue::from_str("sha-256"))?;
                set(&entry, "value", &Uint8Array::from(&hash[..]))?;
                hashes.push(&entry);
            }
            set(&options, "serverCertificateHashes", &hashes)?;
        }
        let class: Function = get(&js_sys::global(), "WebTransport")?
            .dyn_into()
            .map_err(|_| TransportError::Config("WebTransport is not a class".into()))?;
        let args = Array::of2(&JsValue::from_str(url), &options);
        let transport =
            Reflect::construct(&class, &args).map_err(|e| js_error("constructor", &e))?;
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        let shared = Arc::new(Mutex::new(Shared {
            state: WebSessionState::Opening,
            inbox: VecDeque::new(),
            dropped: 0,
        }));
        let on_ready = {
            let shared = Arc::clone(&shared);
            Closure::<dyn FnMut(JsValue)>::new(move |_: JsValue| {
                if let Err(err) = ready(id, &shared) {
                    close_with(&shared, err.to_string());
                }
            })
        };
        let on_read = {
            let shared = Arc::clone(&shared);
            Closure::<dyn FnMut(JsValue)>::new(move |result: JsValue| {
                if let Err(err) = read_done(id, &shared, &result) {
                    close_with(&shared, err.to_string());
                }
            })
        };
        let on_fail = {
            let shared = Arc::clone(&shared);
            Closure::<dyn FnMut(JsValue)>::new(move |err: JsValue| {
                close_with(&shared, js_error("session", &err).to_string());
            })
        };
        let ready: Promise = get(&transport, "ready")?
            .dyn_into()
            .map_err(|_| TransportError::Config("ready is not a promise".into()))?;
        let _ = ready.then2(&on_ready, &on_fail);
        SESSIONS.with(|s| {
            s.borrow_mut().insert(
                id,
                Entry {
                    transport,
                    writer: None,
                    reader: None,
                    on_reject: Closure::new(|_: JsValue| {}),
                    _on_ready: on_ready,
                    on_read,
                    on_fail,
                },
            )
        });
        Ok(Self {
            id,
            server,
            shared,
            opening: VecDeque::new(),
        })
    }

    /// Where the session is.
    pub fn state(&self) -> WebSessionState {
        self.lock().state.clone()
    }

    /// Datagrams dropped because the inbox was full.
    pub fn inbox_dropped(&self) -> u64 {
        self.lock().dropped
    }

    /// A handle that reads [`Self::inbox_dropped`] after the session has moved into an
    /// [`Endpoint`] (VER-34's browser soak judges it at 0).
    pub fn inbox_drops(&self) -> WebInboxDrops {
        WebInboxDrops(Arc::clone(&self.shared))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, data: &[u8]) {
        SESSIONS.with(|s| {
            let sessions = s.borrow();
            let Some(entry) = sessions.get(&self.id) else {
                return;
            };
            let Some(writer) = &entry.writer else {
                return;
            };
            // A rejected write means the session is closing; its state says so.
            if let Ok(promise) = call(writer, "write", &[&Uint8Array::from(data)])
                && let Ok(promise) = promise.dyn_into::<Promise>()
            {
                let _ = promise.catch(&entry.on_reject);
            }
        });
    }
}

fn close_with(shared: &Mutex<Shared>, why: String) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    if !matches!(shared.state, WebSessionState::Closed(_)) {
        shared.state = WebSessionState::Closed(why);
    }
}

/// `ready` resolved: reads `maxDatagramSize`, takes the datagram writer and reader, marks the
/// session open and starts the first read.
fn ready(id: u64, shared: &Mutex<Shared>) -> Result<(), TransportError> {
    let Some(transport) = SESSIONS.with(|s| s.borrow().get(&id).map(|e| e.transport.clone()))
    else {
        return Ok(());
    };
    let datagrams = get(&transport, "datagrams")?;
    let max_datagram = get(&datagrams, "maxDatagramSize")?
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| TransportError::Config("WebTransport: no maxDatagramSize".into()))?
        as usize;
    let writer = call(&get(&datagrams, "writable")?, "getWriter", &[])?;
    let reader = call(&get(&datagrams, "readable")?, "getReader", &[])?;
    SESSIONS.with(|s| {
        if let Some(entry) = s.borrow_mut().get_mut(&id) {
            entry.writer = Some(writer);
            entry.reader = Some(reader);
        }
    });
    {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.state == WebSessionState::Opening {
            shared.state = WebSessionState::Open { max_datagram };
        }
    }
    read_next(id)
}

/// Asks the reader for the next datagram; `on_read` or `on_fail` answers.
fn read_next(id: u64) -> Result<(), TransportError> {
    SESSIONS.with(|s| {
        let sessions = s.borrow();
        let Some(entry) = sessions.get(&id) else {
            return Ok(());
        };
        let Some(reader) = &entry.reader else {
            return Ok(());
        };
        let promise: Promise = call(reader, "read", &[])?
            .dyn_into()
            .map_err(|_| TransportError::Config("read is not a promise".into()))?;
        let _ = promise.then2(&entry.on_read, &entry.on_fail);
        Ok(())
    })
}

/// A read finished: the stream's end closes the session; a datagram goes to the inbox (the
/// oldest is dropped when it is full) and the next read starts.
fn read_done(id: u64, shared: &Mutex<Shared>, result: &JsValue) -> Result<(), TransportError> {
    if get(result, "done")?.is_truthy() {
        close_with(shared, "the WebTransport session closed".into());
        return Ok(());
    }
    if let Ok(bytes) = get(result, "value")?.dyn_into::<Uint8Array>()
        && (bytes.length() as usize) <= MAX_DATAGRAM
    {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.inbox.len() >= WEB_INBOX_DATAGRAMS {
            shared.inbox.pop_front();
            shared.dropped += 1;
        }
        shared.inbox.push_back(bytes.to_vec());
    }
    read_next(id)
}

impl Drop for WebTransportIo {
    fn drop(&mut self) {
        close_with(&self.shared, "the endpoint closed the session".into());
        if let Some(entry) = SESSIONS.with(|s| s.borrow_mut().remove(&self.id)) {
            if let Some(writer) = &entry.writer {
                let _ = call(writer, "releaseLock", &[]);
            }
            if let Some(reader) = &entry.reader {
                let _ = call(reader, "releaseLock", &[]);
            }
            let _ = call(&entry.transport, "close", &[]);
            // A read or a write may still be pending, and the page calls its callback after
            // this: a dropped closure would throw there. They are left to the page's
            // collector instead (a few hundred bytes a closed session; sessions are rare).
            entry.on_reject.forget();
            entry._on_ready.forget();
            entry.on_read.forget();
            entry.on_fail.forget();
        }
    }
}

impl DatagramIo for WebTransportIo {
    /// Sends to the session's one peer, whatever `to` says. Before the session opens a few are
    /// queued; once it has closed they are dropped, as UDP drops what it cannot send.
    fn send(
        &mut self,
        _now: NetInstant,
        _to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        match self.state() {
            WebSessionState::Opening => {
                if self.opening.len() < WEB_OPENING_DATAGRAMS {
                    self.opening.push_back(data.to_vec());
                }
            }
            WebSessionState::Open { .. } => {
                for queued in std::mem::take(&mut self.opening) {
                    self.write(&queued);
                }
                self.write(data);
            }
            WebSessionState::Closed(_) => self.opening.clear(),
        }
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        let Some(datagram) = self.lock().inbox.pop_front() else {
            return Ok(None);
        };
        let n = datagram.len().min(buf.len());
        buf[..n].copy_from_slice(&datagram[..n]);
        Ok(Some((n, self.server)))
    }

    /// No socket of its own: the unspecified address.
    fn local_addr(&self) -> SocketAddr {
        SocketAddr::from(([0, 0, 0, 0], 0))
    }

    fn pump(&mut self, _now: NetInstant) -> Result<(), TransportError> {
        if !self.opening.is_empty() && matches!(self.state(), WebSessionState::Open { .. }) {
            for queued in std::mem::take(&mut self.opening) {
                self.write(&queued);
            }
        }
        Ok(())
    }
}

/// Reads a WebTransport session's inbox drops ([`WebTransportIo::inbox_drops`]).
#[derive(Clone)]
pub struct WebInboxDrops(Arc<Mutex<Shared>>);

impl WebInboxDrops {
    /// Datagrams the session dropped because its inbox was full, so far.
    pub fn get(&self) -> u64 {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .dropped
    }
}

impl std::fmt::Debug for WebInboxDrops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("WebInboxDrops").field(&self.get()).finish()
    }
}

impl Endpoint {
    /// A client endpoint over an open WebTransport session (TRAN-34): the MTU capped at the
    /// session's `maxDatagramSize` and path MTU discovery off ([`web_transport_config`]).
    /// Wait until [`WebTransportIo::state`] is `Open` first; a session still opening or closed
    /// is refused.
    pub fn web_transport(
        mut desc: EndpointDesc,
        io: WebTransportIo,
    ) -> Result<Self, TransportError> {
        let max_datagram = match io.state() {
            WebSessionState::Open { max_datagram } => max_datagram,
            WebSessionState::Opening => {
                return Err(TransportError::Config(
                    "the WebTransport session is still opening".into(),
                ))
            }
            WebSessionState::Closed(why) => return Err(TransportError::Config(why)),
        };
        desc.config = web_transport_config(desc.config, max_datagram).ok_or_else(|| {
            TransportError::Config(format!(
                "WebTransport datagrams of {max_datagram} bytes are too small for the transport"
            ))
        })?;
        Self::new(desc, Box::new(io))
    }
}
