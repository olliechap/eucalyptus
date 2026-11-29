//! The remote shared caches behind the derived-data cache (APIPE-22): an S3-compatible bucket
//! (`s3://bucket/prefix`) or a plain HTTP cache (`https://host/path`, and `http://` on a
//! trusted network), each one more [`euc_ddc::SharedCache`].
//!
//! - Cache keys and entry bytes are those of a folder share, at the same paths
//!   (`<base>/v1/entries/ab/<key>`); every entry is checked against its hash by the cache that
//!   reads it, so the remote is trusted with nothing.
//! - Requests go over a small blocking HTTP/1.1 client on std `TcpStream` and `euc_tls`
//!   (rustls with ring); no async runtime is linked. Every read is bounded by the declared
//!   length and [`MAX_REMOTE_ENTRY_BYTES`], and every socket times out.
//! - [`SharedCache::contains_many`](euc_ddc::SharedCache::contains_many) pipelines HEADs over a
//!   few connections, so a cook's batched lookup costs a few round trips.
//! - Writes leave the cook worker: the backend asks for write-behind and
//!   [`euc_ddc::DerivedDataCache`] queues them.
//! - Credentials come from the machine's environment only ([`ENV_NAMES`]): S3 keys, a bearer
//!   token for an HTTP cache, a CA file. An address with a user or password, or an unknown
//!   setting, is refused; no error or `Debug` output prints a secret.
//!
//! Any remote failure is a shared-cache error the cache counts and survives: the cook goes on
//! with the local cache. Only a writer that cannot reach the remote when it opens fails.

mod address;
mod http;
#[cfg(feature = "loopback")]
pub mod loopback;
mod remote;
mod sigv4;

use std::path::Path;
use std::sync::Arc;

use euc_ddc::{DdcError, SharedCache};

pub use address::{RemoteEnv, S3Style, ENV_NAMES};
pub use http::{MAX_HEADERS, MAX_HEAD_BYTES, PIPELINE_WINDOW};
pub use remote::{RemoteKind, RemoteOptions, RemoteShare, MAX_REMOTE_ENTRY_BYTES};

/// Whether `url` names a remote cache this crate opens rather than a folder.
pub fn is_remote(url: &str) -> bool {
    let url = url.trim();
    ["http://", "https://", "s3://"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

/// Opens the shared cache `ddc.shared_url` names, or `None` when it is empty: a remote cache
/// here, a folder through [`euc_ddc::open_shared`]. `write` is `ddc.shared_write`: a writer's
/// folder is made if missing, and a writer's remote is probed once.
pub fn open_shared(
    url: &str,
    project_root: &Path,
    write: bool,
    options: &RemoteOptions,
    env: &RemoteEnv,
) -> Result<Option<Arc<dyn SharedCache>>, DdcError> {
    if is_remote(url) {
        Ok(Some(Arc::new(RemoteShare::open(url, write, options, env)?)))
    } else {
        euc_ddc::open_shared(url, project_root, write)
    }
}
