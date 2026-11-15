//! The services' log (ONLN-18, #439 review F2): one fmt subscriber to stderr, ANSI off, with a
//! fixed filter. `euc_online_svc`'s own events (the TLS loads and reload warnings, the fleet
//! warnings, the connection-limit warnings and the audit target) are kept at info; every other
//! target (tonic, hyper, h2, rustls) only at warn. No environment variable changes the filter,
//! so a deployment logs the same lines everywhere.
//!
//! What may be logged: the services' events format fixed texts and fixed-text errors only. No
//! event in this crate formats a key, a token, a PEM line, a bearer value, a request head or a
//! reply body; `tests/logging.rs` captures this subscriber and checks it.

use tracing::Level;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

/// The fixed filter: info for this crate (and its audit target), warn for everything else.
pub fn filter() -> Targets {
    Targets::new()
        .with_target("euc_online_svc", Level::INFO)
        .with_default(Level::WARN)
}

/// The services' subscriber over `writer`: what `online-accounts` installs, over stderr.
pub fn subscriber<W>(writer: W) -> impl tracing::Subscriber + Send + Sync + 'static
where
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::registry().with(filter()).with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer),
    )
}

/// Installs [`subscriber`] over stderr as the process's default. Call it first in `main`,
/// before the TLS pair is loaded and before the fleet API self-check. A second call is
/// refused.
pub fn install() -> Result<(), String> {
    tracing::subscriber::set_global_default(subscriber(std::io::stderr))
        .map_err(|_| "a log subscriber is already installed".to_string())
}
