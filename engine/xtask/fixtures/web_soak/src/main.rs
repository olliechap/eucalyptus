//! The browser client of the mixed net soak (VER-34, `xtask soak net --web-clients`): the soak
//! scene's client half in a page, which `xtask web-soak-child` drives for the soak host.
//!
//! It reads its gateway from the page's metas (`euc_client::WebGateway::from_page`) and its
//! start line from the URL fragment (`#start=<hex>`, which a static server never receives): the
//! same `net_udp` line a native client's child reads, carrying this client's connect token in
//! place of the session key. It opens the session with `euc_client::WebNetConnect` on
//! `ClientPart::endpoint_desc` (the client's link conditioner included), builds the client with
//! `ClientPart::build_on` and steps it from a page timer at 60 Hz on the wall clock, with the
//! native children's catch-up and settle (`euc_verify_scenes::udp_client`).
//!
//! With `&signin=<port>.<hex>` in the fragment, the page first signs in to `online-accounts`
//! through `FetchTransport` with the dev token the host minted (ONLN-26), reads its profile and
//! sets `globalThis.eucSignIn`; a fragment with no start line does only that, which is how the
//! child checks the CORS refusal from an origin the services do not list.
//!
//! The child reads `globalThis.eucSoakFirst` for the first answer line, and calls
//! `globalThis.eucSoakCall(line)` for each call line; it returns the answer, after any record
//! lines, one per line. Outside a browser it does nothing.

#[cfg(target_arch = "wasm32")]
mod page;
#[cfg(target_arch = "wasm32")]
mod signin;

fn main() {
    #[cfg(target_arch = "wasm32")]
    page::start();
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("web-soak runs in a browser: cargo run -p xtask -- soak net --web-clients 1");
}
