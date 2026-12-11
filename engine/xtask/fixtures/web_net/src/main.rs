//! The browser net smoke's page (KERN-45, `xtask web-net`): a lean client (`net` only, no world
//! features and no GPU context) that connects to the fixture server (`web_net_server`) through
//! the WebTransport gateway.
//!
//! It reads its gateway from the page's metas (`euc_client::WebGateway::from_page`) and its
//! connect token from the URL fragment (`#token=<hex>`, which a static server never receives),
//! opens the session with `euc_client::WebNetConnect` and runs `NetClientLoop` on
//! `NetClock::Wall` from a page timer. It logs, each once:
//! - `euc: net open max_datagram=<n>` when the session opens;
//! - `euc: net connected` when the connection is up;
//! - `euc: net synced rtt_ms=<n>` once netcode's clock sync has the server's first report;
//! - `euc: net closed` after holding the connection for 10 s and quitting.
//!
//! A failure is a console error starting `euc: net failed`. Outside a browser it does nothing.

#[cfg(target_arch = "wasm32")]
mod page;

fn main() {
    #[cfg(target_arch = "wasm32")]
    page::start();
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("web-net runs in a browser: cargo run -p xtask -- web-net");
}
