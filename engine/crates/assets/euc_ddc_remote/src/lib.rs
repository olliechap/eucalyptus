//! The remote shared caches behind the derived-data cache (APIPE-22): an S3-compatible bucket
//! (`s3://bucket/prefix`) or a plain HTTP cache (`https://host/path`, and `http://` on a
//! trusted network), each one more [`euc_ddc::SharedCache`].
//!
//! - Cache keys and entry bytes are those of a folder share, at the same paths
//!   (`<base>/v1/entries/ab/<key>`); every entry is checked against its hash by the cache that
//!   reads it. That catches corruption, not tampering: whoever can write the store, or the
//!   network on `http://`, can serve an entry that is wrong and consistent with its hash. A
//!   build that ships cooked output reads over `https://` from a store only trusted writers
//!   fill (APIPE-44).
//! - Requests go over a small blocking HTTP/1.1 client on std `TcpStream` and `euc_tls`
//!   (rustls with ring); no async runtime is linked. Every read is bounded by the declared
//!   length and [`MAX_REMOTE_ENTRY_BYTES`], and every request, from its name lookup to the
//!   last byte of its answer, ends at `ddc.shared_timeout_ms`.
//! - [`SharedCache::contains_many`] pipelines HEADs over a
//!   few connections, so a cook's batched lookup costs a few round trips.
//! - Writes leave the cook worker: the backend asks for write-behind and
//!   [`euc_ddc::DerivedDataCache`] queues them.
//! - Credentials come from the machine's environment only ([`ENV_NAMES`]): S3 keys, a bearer
//!   token for an HTTP cache, a CA file. An address with a user or password, or an unknown
//!   setting, is refused; no error or `Debug` output prints a secret, the password of a refused
//!   address included. The address comes from a project file, so it never chooses where the
//!   credentials go: the token goes only to the host `EUC_DDC_HTTP_HOST` names, and S3 keys only
//!   to AWS or to the endpoint the environment names (APIPE-44).
//! - A writer's probe at open is a HEAD: it shows the remote answers, not that the credentials
//!   may write.
//!
//! Any remote failure is a shared-cache error the cache counts and survives: the cook goes on
//! with the local cache. Only a writer that cannot reach the remote when it opens fails.

mod address;
mod deadline;
mod http;
mod list;
#[cfg(feature = "loopback")]
pub mod loopback;
mod remote;
mod sigv4;

use std::path::Path;
use std::sync::Arc;

use euc_ddc::{DdcError, PrunableCache, SharedCache};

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

/// Opens the shared cache `url` names for a prune (APIPE-42): a folder share or an S3 bucket.
/// An HTTP cache is refused: its retention is its server's. An empty address is an error, since
/// there is nothing to prune. `apply` is whether the prune will delete: for S3 it needs
/// credentials and probes the bucket at open, as a writer does; a dry run lists anonymously
/// when there are no keys.
pub fn open_prunable(
    url: &str,
    project_root: &Path,
    apply: bool,
    options: &RemoteOptions,
    env: &RemoteEnv,
) -> Result<Box<dyn PrunableCache>, DdcError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(DdcError::shared_url(
            "",
            "ddc.shared_url is empty: there is no shared cache to prune",
        ));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return Err(remote::http_retention_error(url));
    }
    if is_remote(url) {
        return Ok(Box::new(RemoteShare::open(url, apply, options, env)?));
    }
    match euc_ddc::open_shared_folder(url, project_root, false)? {
        Some(share) => Ok(Box::new(share)),
        None => unreachable!("a non-empty address opens or fails"),
    }
}

/// The S3 bucket lifecycle configuration (JSON, as `aws s3api
/// put-bucket-lifecycle-configuration --lifecycle-configuration` takes it) that expires this
/// address's entries `max_age_days` after they were written, and aborts multipart uploads left
/// incomplete for a day. It covers only `<prefix>/v1/entries/`, so the rest of the bucket is
/// untouched. Putting it replaces the bucket's whole lifecycle configuration: merge it into any
/// rules the bucket already has.
pub fn s3_lifecycle_rule(
    url: &str,
    max_age_days: u32,
    env: &RemoteEnv,
) -> Result<String, DdcError> {
    let url = url.trim();
    if !url.starts_with("s3://") {
        return Err(DdcError::shared_url(
            url,
            "a bucket lifecycle rule is for an s3:// shared cache",
        ));
    }
    let s3 = address::parse_s3(url, env).map_err(|reason| DdcError::shared_url(url, reason))?;
    let layout = euc_ddc::DDC_LAYOUT_VERSION;
    let (id, prefix) = if s3.prefix.is_empty() {
        ("eucalyptus-ddc".to_string(), format!("v{layout}/entries/"))
    } else {
        (
            format!("eucalyptus-ddc-{}", s3.prefix.replace('/', "-")),
            format!("{}/v{layout}/entries/", s3.prefix),
        )
    };
    // The prefix holds only letters, digits, -._~ and slashes (the address parser's rule), so
    // it needs no JSON escaping.
    Ok(format!(
        r#"{{
  "Rules": [
    {{
      "ID": "{id}",
      "Filter": {{ "Prefix": "{prefix}" }},
      "Status": "Enabled",
      "Expiration": {{ "Days": {days} }},
      "AbortIncompleteMultipartUpload": {{ "DaysAfterInitiation": 1 }}
    }}
  ]
}}
"#,
        days = max_age_days.max(1)
    ))
}
