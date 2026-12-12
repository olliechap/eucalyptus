//! A browser client's connection to a dedicated server through the WebTransport gateway
//! (KERN-45), with the `net` feature, on wasm32 only.
//!
//! The page names its gateway in two metas, which `xtask web --gateway` writes:
//!
//! ```html
//! <meta name="euc-gateway" content="https://play.example.com:4433/play">
//! <meta name="euc-gateway-cert-hashes" content="<sha-256 hex>,<sha-256 hex>">
//! ```
//!
//! [`WebGateway::from_page`] reads them. The hashes let the browser accept a development
//! gateway's self-signed certificate by hash; only a build with `debug_assertions` honours them.
//! A release build ignores them and warns once, since a release page relies on the web PKI.
//!
//! [`WebNetConnect`] opens the session and is polled once a frame until it hands back an
//! [`Endpoint`]; the game then builds its [`crate::NetClientDesc`] from that endpoint with
//! `NetClock::Wall` and its connect token, which comes from the game (online services, or a
//! development page), never from an engine API reading the page's URL.

use std::net::SocketAddr;

use euc_transport::{Endpoint, EndpointDesc, WebInboxDrops, WebSessionState, WebTransportIo};

/// The page's gateway meta.
pub const GATEWAY_META: &str = "euc-gateway";
/// The page's certificate hash meta: comma-separated SHA-256s, in hex.
pub const GATEWAY_CERT_HASHES_META: &str = "euc-gateway-cert-hashes";

/// Where a browser client reaches its server: the gateway's `https` URL, and, for a
/// development gateway only, the SHA-256s of the certificates the browser accepts from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebGateway {
    pub url: String,
    pub certificate_hashes: Vec<[u8; 32]>,
}

impl WebGateway {
    /// Reads the page's gateway metas. `Err` when the page names no gateway or names one this
    /// refuses. In a build without `debug_assertions` the hashes are dropped with one console
    /// warning.
    pub fn from_page() -> Result<Self, String> {
        let url = page_meta(GATEWAY_META)
            .ok_or_else(|| format!("the page has no <meta name=\"{GATEWAY_META}\">"))?;
        let hashes = page_meta(GATEWAY_CERT_HASHES_META);
        let (gateway, warning) = Self::parse(&url, hashes.as_deref(), cfg!(debug_assertions))?;
        if let Some(warning) = warning {
            crate::web::warn(&warning);
        }
        Ok(gateway)
    }

    /// The metas' values as [`Self::from_page`] reads them. `honour_hashes` is whether this
    /// build takes certificate hashes (`debug_assertions`); without it, hashes the page gives
    /// are dropped and the second value is the warning to log. Only an `https` URL is taken;
    /// each hash is 64 hex digits, either case.
    pub fn parse(
        url: &str,
        hashes: Option<&str>,
        honour_hashes: bool,
    ) -> Result<(Self, Option<String>), String> {
        let url = url.trim();
        let rest = url
            .get(..8)
            .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
            .map(|_| &url[8..])
            .ok_or_else(|| format!("the gateway URL {url:?} is not https"))?;
        if rest.is_empty() || rest.starts_with('/') || rest.chars().any(char::is_whitespace) {
            return Err(format!("the gateway URL {url:?} names no host"));
        }
        let mut certificate_hashes = Vec::new();
        for text in hashes.unwrap_or("").split(',') {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            certificate_hashes.push(parse_hash(text)?);
        }
        let mut warning = None;
        if !honour_hashes && !certificate_hashes.is_empty() {
            certificate_hashes.clear();
            warning = Some(format!(
                "the page gives certificate hashes for the gateway {url}, which only a debug build \
                 honours: this build checks the gateway's certificate against the web PKI"
            ));
        }
        Ok((
            Self {
                url: url.to_string(),
                certificate_hashes,
            },
            warning,
        ))
    }
}

/// One SHA-256 in hex.
fn parse_hash(text: &str) -> Result<[u8; 32], String> {
    if text.len() != 64 {
        return Err(format!(
            "a gateway certificate hash is 64 hex digits, not {} ({text:?})",
            text.len()
        ));
    }
    // Every byte is checked before any slice: a 64-byte value holding a multi-byte character
    // would split it, and `from_str_radix` alone takes a leading `+`.
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("a gateway certificate hash is not hex ({text:?})"));
    }
    let mut hash = [0u8; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16)
            .map_err(|_| format!("a gateway certificate hash is not hex ({text:?})"))?;
    }
    Ok(hash)
}

fn page_meta(name: &str) -> Option<String> {
    web_sys::window()?
        .document()?
        .query_selector(&format!("meta[name=\"{name}\"]"))
        .ok()??
        .get_attribute("content")
}

/// What [`WebNetConnect::poll`] says.
#[derive(Debug)]
pub enum WebConnect {
    /// The session is still opening.
    Opening,
    /// The session is open: a client endpoint over it, ready for the game's connect token.
    Ready(Box<Endpoint>),
    /// The session did not open, or this connector already handed its endpoint over. The text
    /// names the gateway's URL and why, never a token.
    Failed(String),
}

enum Stage {
    Opening(Box<(WebTransportIo, EndpointDesc)>),
    Done,
}

/// Opens a WebTransport session to a gateway and hands back a client [`Endpoint`] over it once
/// the session is open. Poll it once a frame; it never blocks.
///
/// Page thread only: the session's JS objects live on the thread that opened it, which in a
/// browser build is the page's own (KERN-33, `reviews/kern33-threads-ruling.md`).
pub struct WebNetConnect {
    url: String,
    stage: Stage,
    deadline: f64,
    deadline_ms: u32,
    max_datagram: Option<usize>,
    inbox_drops: WebInboxDrops,
}

impl std::fmt::Debug for WebNetConnect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebNetConnect")
            .field("url", &self.url)
            .field("opening", &matches!(self.stage, Stage::Opening(_)))
            .field("max_datagram", &self.max_datagram)
            .finish_non_exhaustive()
    }
}

impl WebNetConnect {
    /// Starts a session to `gateway` for the dedicated server at `server`, the address the
    /// game's connect token names first (`ConnectTokenPublic::server_addrs[0]`), with the
    /// client endpoint `desc` (the game's channel layout). The session must open within
    /// `deadline_ms`. `Err` when the page has no WebTransport or refuses the URL.
    pub fn open(
        gateway: &WebGateway,
        server: SocketAddr,
        desc: EndpointDesc,
        deadline_ms: u32,
    ) -> Result<Self, String> {
        let io = WebTransportIo::open(&gateway.url, &gateway.certificate_hashes, server)
            .map_err(|err| format!("the gateway {}: {err}", gateway.url))?;
        Ok(Self {
            url: gateway.url.clone(),
            inbox_drops: io.inbox_drops(),
            stage: Stage::Opening(Box::new((io, desc))),
            deadline: js_sys::Date::now() + f64::from(deadline_ms),
            deadline_ms,
            max_datagram: None,
        })
    }

    /// Where the session is. Once it is open this builds the endpoint with
    /// [`Endpoint::web_transport`] and returns it, once; later calls return `Failed`.
    pub fn poll(&mut self) -> WebConnect {
        let state = match &self.stage {
            Stage::Opening(open) => open.0.state(),
            Stage::Done => {
                return WebConnect::Failed(format!(
                    "the connection to the gateway {} has already been handed over or failed",
                    self.url
                ))
            }
        };
        match state {
            WebSessionState::Opening if js_sys::Date::now() < self.deadline => WebConnect::Opening,
            WebSessionState::Opening => {
                self.stage = Stage::Done;
                WebConnect::Failed(format!(
                    "the gateway {} did not open a session within {} ms",
                    self.url, self.deadline_ms
                ))
            }
            WebSessionState::Closed(why) => {
                self.stage = Stage::Done;
                WebConnect::Failed(format!(
                    "the gateway {} closed the session: {why}",
                    self.url
                ))
            }
            WebSessionState::Open { max_datagram } => {
                self.max_datagram = Some(max_datagram);
                let Stage::Opening(open) = std::mem::replace(&mut self.stage, Stage::Done) else {
                    unreachable!("the stage was Opening above");
                };
                let (io, desc) = *open;
                match Endpoint::web_transport(desc, io) {
                    Ok(endpoint) => WebConnect::Ready(Box::new(endpoint)),
                    Err(err) => WebConnect::Failed(format!("the gateway {}: {err}", self.url)),
                }
            }
        }
    }

    /// The gateway's URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The session's `maxDatagramSize`, once it has opened: the largest packet the browser
    /// sends or takes on it. A server whose `net.mtu_floor` is larger may send packets the
    /// session cannot carry (`reviews/ver34-scope-ruling.md` F5).
    pub fn max_datagram(&self) -> Option<usize> {
        self.max_datagram
    }

    /// Datagrams the session dropped because its inbox was full, read on from here after the
    /// endpoint is handed over (VER-34's browser soak judges it at 0).
    pub fn inbox_drops(&self) -> WebInboxDrops {
        self.inbox_drops.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use js_sys::{Function, Reflect};
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test;

    use euc_transport::{Channel, ChannelLayout, EndpointDesc};

    use super::{WebConnect, WebGateway, WebNetConnect};

    const HASH: &str = "00112233445566778899aabbccddeeff00112233445566778899AABBCCDDEEFF";

    #[wasm_bindgen_test]
    fn the_gateway_parser_takes_https_and_hex_and_refuses_the_rest() {
        let (gateway, warning) =
            WebGateway::parse("https://127.0.0.1:4433/play", Some(HASH), true).unwrap();
        assert_eq!(gateway.url, "https://127.0.0.1:4433/play");
        assert!(warning.is_none());
        assert_eq!(gateway.certificate_hashes.len(), 1);
        assert_eq!(gateway.certificate_hashes[0][1], 0x11);
        assert_eq!(gateway.certificate_hashes[0][27], 0xbb, "uppercase hex");
        let lower = HASH.to_ascii_lowercase();
        let two = format!("{HASH}, {lower}");
        let (gateway, _) = WebGateway::parse("HTTPS://gw.test", Some(&two), true).unwrap();
        assert_eq!(gateway.certificate_hashes.len(), 2);
        assert_eq!(gateway.certificate_hashes[0], gateway.certificate_hashes[1]);

        let err = WebGateway::parse("http://gw.test:4433", None, true).unwrap_err();
        assert!(err.contains("not https"), "{err}");
        assert!(WebGateway::parse("https://", None, true).is_err());
        let bad = HASH.replace('a', "g");
        let err = WebGateway::parse("https://gw.test", Some(&bad), true).unwrap_err();
        assert!(err.contains("not hex"), "{err}");
        let err = WebGateway::parse("https://gw.test", Some(&HASH[2..]), true).unwrap_err();
        assert!(err.contains("64 hex digits"), "{err}");
        // A leading `+` in a pair, and a multi-byte character, are refused, never parsed or
        // sliced through (#1041 review C3).
        let plus = format!("+f{}", &HASH[2..]);
        let err = WebGateway::parse("https://gw.test", Some(&plus), true).unwrap_err();
        assert!(err.contains("not hex"), "{err}");
        let wide = format!("0\u{e9}{}", &HASH[4..]);
        assert_eq!(wide.len(), 63);
        let wide = format!("{wide}0");
        assert_eq!(wide.len(), 64);
        let err = WebGateway::parse("https://gw.test", Some(&wide), true).unwrap_err();
        assert!(err.contains("not hex"), "{err}");
    }

    #[wasm_bindgen_test]
    fn a_release_build_drops_the_hashes_and_warns() {
        let (gateway, warning) = WebGateway::parse("https://gw.test", Some(HASH), false).unwrap();
        assert!(gateway.certificate_hashes.is_empty());
        let warning = warning.expect("one warning");
        assert!(warning.contains("web PKI"), "{warning}");
        let (_, warning) = WebGateway::parse("https://gw.test", None, false).unwrap();
        assert!(warning.is_none(), "no hashes, no warning");
    }

    /// A stand-in `WebTransport` like TRAN-34's: `ready` resolves after `globalThis.eucWtOpenMs`,
    /// or rejects at once while `globalThis.eucWtFail` is set; `eucWtOpenMs` of -1 never settles.
    const STAND_IN: &str = "return class { \
        constructor(url, options) { \
            this.url = url; \
            this.datagrams = { \
                maxDatagramSize: 1180, \
                readable: new ReadableStream({}), \
                writable: new WritableStream({}), \
            }; \
            const fail = globalThis.eucWtFail; \
            const ms = globalThis.eucWtOpenMs; \
            this.ready = new Promise((resolve, reject) => { \
                if (fail) { setTimeout(() => reject(new Error('refused by the gateway')), 0); } \
                else if (ms >= 0) { setTimeout(resolve, ms); } \
            }); \
        } \
        close() {} \
    };";

    struct StandIn {
        own: JsValue,
    }

    impl StandIn {
        fn install(fail: bool, open_ms: i32) -> Self {
            let global = js_sys::global();
            let own = Reflect::get(&global, &"WebTransport".into()).unwrap();
            let class = Function::new_no_args(STAND_IN)
                .call0(&JsValue::NULL)
                .unwrap();
            Reflect::set(&global, &"WebTransport".into(), &class).unwrap();
            Reflect::set(&global, &"eucWtFail".into(), &fail.into()).unwrap();
            Reflect::set(&global, &"eucWtOpenMs".into(), &open_ms.into()).unwrap();
            Self { own }
        }
    }

    impl Drop for StandIn {
        fn drop(&mut self) {
            let _ = Reflect::set(&js_sys::global(), &"WebTransport".into(), &self.own);
        }
    }

    fn gateway() -> WebGateway {
        WebGateway {
            url: "https://gateway.test:4433/play".into(),
            certificate_hashes: Vec::new(),
        }
    }

    fn desc() -> EndpointDesc {
        let layout = ChannelLayout::builder()
            .channel("state", Channel::Unreliable, 1)
            .build()
            .unwrap();
        EndpointDesc::client(1, layout)
    }

    fn server() -> SocketAddr {
        SocketAddr::from(([10, 0, 0, 7], 44_334))
    }

    /// Waits on the global `setTimeout`, which node has without a window.
    async fn wait_ms(ms: i32) {
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            let set_timeout: Function = Reflect::get(&js_sys::global(), &"setTimeout".into())
                .expect("setTimeout")
                .into();
            set_timeout
                .call2(&JsValue::NULL, &resolve, &JsValue::from(ms))
                .expect("setTimeout runs");
        });
        wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .expect("resolves");
    }

    /// Polls until the connector leaves `Opening`, up to 2 s.
    async fn settle(connect: &mut WebNetConnect) -> WebConnect {
        for _ in 0..200 {
            match connect.poll() {
                WebConnect::Opening => wait_ms(10).await,
                other => return other,
            }
        }
        panic!("the connector never settled");
    }

    #[wasm_bindgen_test]
    async fn the_connector_is_ready_once_the_session_opens() {
        let _stand_in = StandIn::install(false, 20);
        let mut connect = WebNetConnect::open(&gateway(), server(), desc(), 5_000).unwrap();
        assert!(matches!(connect.poll(), WebConnect::Opening));
        let WebConnect::Ready(endpoint) = settle(&mut connect).await else {
            panic!("not ready");
        };
        assert_eq!(connect.max_datagram(), Some(1180));
        assert!(endpoint.config().mtu <= 1180, "{}", endpoint.config().mtu);
        let WebConnect::Failed(again) = connect.poll() else {
            panic!("a second endpoint");
        };
        assert!(again.contains("already"), "{again}");
    }

    #[wasm_bindgen_test]
    async fn a_session_that_closes_first_fails_naming_the_gateway() {
        let _stand_in = StandIn::install(true, 0);
        let mut connect = WebNetConnect::open(&gateway(), server(), desc(), 5_000).unwrap();
        let WebConnect::Failed(why) = settle(&mut connect).await else {
            panic!("not failed");
        };
        assert!(why.contains("https://gateway.test:4433/play"), "{why}");
        assert!(why.contains("refused by the gateway"), "{why}");
    }

    #[wasm_bindgen_test]
    async fn a_session_that_never_opens_fails_at_the_deadline() {
        let _stand_in = StandIn::install(false, -1);
        let mut connect = WebNetConnect::open(&gateway(), server(), desc(), 50).unwrap();
        let WebConnect::Failed(why) = settle(&mut connect).await else {
            panic!("not failed");
        };
        assert!(why.contains("within 50 ms"), "{why}");
        assert!(why.contains("gateway.test"), "{why}");
    }

    /// The connector never sees a token, so no failure text can hold one: a token minted for
    /// the same server, in hex and as bytes, appears in none of them.
    #[wasm_bindgen_test]
    async fn no_failure_text_holds_a_token() {
        let minter = euc_transport::TokenMinter::new(7, euc_transport::Key([0x5a; 32]));
        let now = euc_transport::NetInstant::now().as_secs();
        let token = minter
            .mint_random(
                euc_transport::ClientId(7),
                &[server()],
                now,
                60,
                10,
                [0; euc_transport::USER_DATA_BYTES],
            )
            .unwrap();
        let hex = |bytes: &[u8]| {
            bytes.iter().fold(String::new(), |mut s, b| {
                s.push_str(&format!("{b:02x}"));
                s
            })
        };
        let sealed = hex(&token.private_sealed[..]);
        let key = hex(&token.public.client_to_server_key.0);
        let mut texts = Vec::new();
        for (fail, open_ms, deadline) in [(true, 0, 5_000), (false, -1, 30)] {
            let _stand_in = StandIn::install(fail, open_ms);
            let mut connect = WebNetConnect::open(&gateway(), server(), desc(), deadline).unwrap();
            if let WebConnect::Failed(why) = settle(&mut connect).await {
                texts.push(why);
            }
            if let WebConnect::Failed(why) = connect.poll() {
                texts.push(why);
            }
        }
        assert_eq!(texts.len(), 4, "{texts:?}");
        for text in &texts {
            assert!(!text.contains(&sealed[..32]), "{text}");
            assert!(!text.contains(&key[..32]), "{text}");
        }
    }
}
