//! `RemoteShare`: the shared cache in an S3-compatible bucket or behind a plain HTTP cache.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use euc_ddc::{
    CacheKey, DdcError, PrunableCache, Removed, SharedCache, SharedEntry, DDC_LAYOUT_VERSION,
};
use euc_tls::{TlsClient, TlsRoots};

use crate::address::{
    parse_http, parse_s3, Credentials, Endpoint, RemoteEnv, S3Style, Scheme, Secret,
};
use crate::http::{write_request, Client, HttpError, Response, Wire};
use crate::list::{list_query, parse_list};
use crate::sigv4::{now_amz_date, sha256_hex, sign, ToSign, EMPTY_SHA256};

/// The largest entry a remote cache may send: 2 GiB. A response that declares more, or sends
/// more, is refused before it is read (TERR-30's lesson). A constant, not a setting: it is a
/// safety bound on what a server can make the cook allocate, not a deployment choice
/// (settings.md, "What stays a constant"). No cooked entry comes near it.
pub const MAX_REMOTE_ENTRY_BYTES: u64 = 2 << 30;

/// How a remote cache is reached, from the cook's settings.
#[derive(Clone, Debug)]
pub struct RemoteOptions {
    /// Connect, read and write timeout for each request (`ddc.shared_timeout_ms`).
    pub timeout: Duration,
    /// Connections a batched lookup spreads over, and idle connections kept
    /// (`ddc.shared_connections`).
    pub connections: usize,
    /// The largest entry accepted; [`MAX_REMOTE_ENTRY_BYTES`] unless a test lowers it.
    pub max_entry_bytes: u64,
    /// Roots for `https://`; `None` uses `EUC_DDC_CA_FILE` when it is set, else the operating
    /// system's trust store.
    pub roots: Option<TlsRoots>,
}

impl Default for RemoteOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(5000),
            connections: 8,
            max_entry_bytes: MAX_REMOTE_ENTRY_BYTES,
            roots: None,
        }
    }
}

/// Which protocol a [`RemoteShare`] speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteKind {
    /// GET, HEAD and PUT on plain paths (an nginx or bazel-remote style cache).
    Http,
    /// The S3 API, signed with SigV4 when there are credentials.
    S3,
}

enum Auth {
    None,
    Bearer(Secret),
    S3 {
        region: String,
        creds: Option<Credentials>,
        /// The signing key of the day.
        key: Mutex<Option<(String, [u8; 32])>>,
    },
}

/// The shared cache on a remote store. Entries live at `<base>/v1/entries/ab/<key>`, the layout
/// of a folder share, so a bucket synced from a share (or back) works as it is.
pub struct RemoteShare {
    address: String,
    kind: RemoteKind,
    client: Client,
    base: String,
    auth: Auth,
    connections: usize,
    /// For an S3 bucket, where a listing goes: the bucket's path (`/bucket`, or `/` for a
    /// virtual-host bucket) and the object-key prefix of the entries (`prefix/v1/entries/`).
    listing: Option<(String, String)>,
}

impl std::fmt::Debug for RemoteShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteShare")
            .field("address", &self.address)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Whether `bound` (`EUC_DDC_HTTP_HOST`: a host on any port, or `host:port`, an IPv6 host in
/// brackets) names `endpoint`.
fn host_matches(endpoint: &Endpoint, bound: &str) -> bool {
    let host = if endpoint.host.contains(':') {
        format!("[{}]", endpoint.host)
    } else {
        endpoint.host.clone()
    };
    let bound = bound.trim();
    bound.eq_ignore_ascii_case(&endpoint.host)
        || bound.eq_ignore_ascii_case(&host)
        || bound.eq_ignore_ascii_case(&format!("{host}:{}", endpoint.port))
}

fn url_error(url: &str, reason: impl Into<String>) -> DdcError {
    DdcError::shared_url(url, reason)
}

impl RemoteShare {
    /// Opens the remote cache `url` names (`http://`, `https://` or `s3://`). No request is
    /// made for a reader. A writer (`write`) needs credentials for S3 and makes one HEAD,
    /// which must answer 200 or 404, so a CI cook with wrong keys or no network fails here
    /// rather than filling nothing.
    pub fn open(
        url: &str,
        write: bool,
        options: &RemoteOptions,
        env: &RemoteEnv,
    ) -> Result<Self, DdcError> {
        let url = url.trim();
        let mut listing = None;
        let mut keys_refused = false;
        let (endpoint, base, kind, auth) = if url.starts_with("s3://") {
            let s3 = parse_s3(url, env).map_err(|e| url_error(url, e))?;
            let creds = Credentials::from_env(env);
            keys_refused = creds.is_some() && !s3.keys_allowed;
            if write && creds.is_none() {
                return Err(url_error(
                    url,
                    "ddc.shared_write needs AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY in this \
                     machine's environment",
                ));
            }
            let entries = if s3.prefix.is_empty() {
                format!("v{DDC_LAYOUT_VERSION}/entries/")
            } else {
                format!("{}/v{DDC_LAYOUT_VERSION}/entries/", s3.prefix)
            };
            let bucket_path = match s3.style {
                S3Style::Path => format!("/{}", s3.bucket),
                S3Style::VirtualHost => "/".to_string(),
            };
            listing = Some((bucket_path, entries));
            let auth = Auth::S3 {
                region: s3.region,
                creds,
                key: Mutex::new(None),
            };
            (s3.endpoint, s3.base, RemoteKind::S3, auth)
        } else {
            let (endpoint, base) = parse_http(url).map_err(|e| url_error(url, e))?;
            let auth =
                match env.get("EUC_DDC_HTTP_TOKEN") {
                    // The address comes from a project file, so the token goes only to the host the
                    // machine names for it (APIPE-44).
                    Some(token) => match env.get("EUC_DDC_HTTP_HOST") {
                        Some(bound) if host_matches(&endpoint, bound) => {
                            Auth::Bearer(Secret::new(token))
                        }
                        Some(_) => return Err(url_error(
                            url,
                            "EUC_DDC_HTTP_TOKEN is bound by EUC_DDC_HTTP_HOST to another host; \
                             the token is sent only to that host",
                        )),
                        None => {
                            return Err(url_error(
                                url,
                                "EUC_DDC_HTTP_TOKEN needs EUC_DDC_HTTP_HOST, the host (or \
                             host:port) the token is for, in this machine's environment",
                            ))
                        }
                    },
                    None => Auth::None,
                };
            (endpoint, base, RemoteKind::Http, auth)
        };
        let has_secret = match &auth {
            Auth::None => false,
            Auth::Bearer(_) => true,
            Auth::S3 { creds, .. } => creds.is_some(),
        };
        if has_secret && endpoint.scheme == Scheme::Http && !endpoint.is_loopback() {
            return Err(url_error(
                url,
                "credentials are never sent over plain http except to this machine; use https",
            ));
        }
        if keys_refused {
            return Err(url_error(
                url,
                "this address chooses its own endpoint, and the machine's S3 keys go only to AWS \
                 or to the endpoint the machine's environment names; set AWS_ENDPOINT_URL_S3 (or \
                 AWS_ENDPOINT_URL) to it, or unset the keys to read anonymously",
            ));
        }
        let tls = match endpoint.scheme {
            Scheme::Http => None,
            Scheme::Https => Some(Arc::new(tls_client(url, options, env)?)),
        };
        let connections = options.connections.clamp(1, 64);
        let share = Self {
            address: euc_ddc::redact_address(url),
            kind,
            client: Client::new(
                endpoint,
                tls,
                options.timeout,
                options.max_entry_bytes,
                connections,
            ),
            base,
            auth,
            connections,
            listing,
        };
        if write {
            share
                .contains(&CacheKey([0; 32]))
                .map_err(|e| url_error(url, format!("the writer's first request failed: {e}")))?;
        }
        Ok(share)
    }

    pub fn kind(&self) -> RemoteKind {
        self.kind
    }

    fn path(&self, key: &CacheKey) -> String {
        let hex = key.to_hex();
        format!(
            "{}/v{DDC_LAYOUT_VERSION}/entries/{}/{hex}",
            self.base,
            &hex[..2]
        )
    }

    /// A request for `key`, written out with its authentication.
    fn request(
        &self,
        method: &str,
        key: &CacheKey,
        headers: Vec<(String, String)>,
        body: &[u8],
    ) -> Wire {
        self.request_at(method, &self.path(key), "", headers, body)
    }

    /// A request for `path` with a `query` already in canonical form (or empty), written out
    /// with its authentication.
    fn request_at(
        &self,
        method: &str,
        path: &str,
        query: &str,
        mut headers: Vec<(String, String)>,
        body: &[u8],
    ) -> Wire {
        let host = self.client.host_header();
        match &self.auth {
            Auth::None => {}
            Auth::Bearer(token) => {
                headers.push(("Authorization".into(), format!("Bearer {}", token.expose())));
            }
            Auth::S3 {
                region,
                creds: Some(creds),
                key,
            } => {
                let payload = if body.is_empty() {
                    EMPTY_SHA256.to_string()
                } else {
                    sha256_hex(body)
                };
                let date = now_amz_date();
                let mut cached = key.lock().unwrap_or_else(|e| e.into_inner());
                let added = sign(
                    &ToSign {
                        method,
                        path,
                        query,
                        host: &host,
                        headers: &headers,
                        payload_sha256: &payload,
                        amz_date: &date,
                        region,
                    },
                    creds,
                    &mut cached,
                );
                headers.extend(added);
            }
            Auth::S3 { creds: None, .. } => {}
        }
        let target = if query.is_empty() {
            path.to_string()
        } else {
            format!("{path}?{query}")
        };
        write_request(method, &target, &host, &headers, body)
    }

    /// What to call a failed request in an error: the address and the key, never a header.
    fn fail(&self, what: &str, key: &CacheKey, why: impl std::fmt::Display) -> DdcError {
        DdcError::Io {
            path: format!("{} ({what} {})", self.address, key.to_hex()),
            reason: why.to_string(),
        }
    }

    fn status_error(&self, what: &str, key: &CacheKey, response: &Response) -> DdcError {
        let hint = match response.status {
            401 | 403 => " (refused: check the credentials in this machine's environment)",
            _ => "",
        };
        self.fail(what, key, format!("HTTP {}{hint}", response.status))
    }

    fn send(&self, what: &str, key: &CacheKey, wire: &Wire) -> Result<Response, DdcError> {
        self.client
            .send(wire)
            .map_err(|e: HttpError| self.fail(what, key, e))
    }
}

/// The TLS client: the options' roots, `EUC_DDC_CA_FILE`'s, or the operating system's.
fn tls_client(url: &str, options: &RemoteOptions, env: &RemoteEnv) -> Result<TlsClient, DdcError> {
    let roots = match (&options.roots, env.get("EUC_DDC_CA_FILE")) {
        (Some(roots), _) => roots.clone(),
        (None, Some(file)) => TlsRoots::Pem(
            std::fs::read(file)
                .map_err(|e| url_error(url, format!("EUC_DDC_CA_FILE {file}: {e}")))?,
        ),
        (None, None) => TlsRoots::Platform,
    };
    TlsClient::new(&roots).map_err(|e| url_error(url, format!("TLS roots: {e}")))
}

impl SharedCache for RemoteShare {
    fn describe(&self) -> String {
        self.address.clone()
    }

    fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, DdcError> {
        let response = self.send("GET", key, &self.request("GET", key, Vec::new(), b""))?;
        match response.status {
            200 => Ok(Some(response.body)),
            404 => Ok(None),
            _ => Err(self.status_error("GET", key, &response)),
        }
    }

    fn contains(&self, key: &CacheKey) -> Result<bool, DdcError> {
        let response = self.send("HEAD", key, &self.request("HEAD", key, Vec::new(), b""))?;
        match response.status {
            200 => Ok(true),
            404 => Ok(false),
            _ => Err(self.status_error("HEAD", key, &response)),
        }
    }

    fn contains_many(&self, keys: &[CacheKey]) -> Result<Vec<bool>, DdcError> {
        if keys.len() <= 1 {
            return keys.iter().map(|key| self.contains(key)).collect();
        }
        // Enough keys a thread to fill a pipeline window or two; no more threads than
        // connections.
        let threads = keys.len().div_ceil(32).clamp(1, self.connections);
        let per = keys.len().div_ceil(threads);
        let answers: Vec<Result<Vec<bool>, DdcError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = keys
                .chunks(per)
                .map(|chunk| {
                    scope.spawn(move || {
                        let wires: Vec<Wire> = chunk
                            .iter()
                            .map(|key| self.request("HEAD", key, Vec::new(), b""))
                            .collect();
                        let statuses = self
                            .client
                            .pipeline(&wires)
                            .map_err(|e| self.fail("HEAD", &chunk[0], e))?;
                        chunk
                            .iter()
                            .zip(statuses)
                            .map(|(key, status)| match status {
                                200 => Ok(true),
                                404 => Ok(false),
                                _ => Err(self.status_error(
                                    "HEAD",
                                    key,
                                    &Response {
                                        status,
                                        headers: Vec::new(),
                                        body: Vec::new(),
                                        keep_alive: false,
                                    },
                                )),
                            })
                            .collect()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        Err(DdcError::Io {
                            path: self.address.clone(),
                            reason: "a lookup thread panicked".into(),
                        })
                    })
                })
                .collect()
        });
        let mut out = Vec::with_capacity(keys.len());
        for chunk in answers {
            out.extend(chunk?);
        }
        Ok(out)
    }

    fn put(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError> {
        let headers = vec![(
            "Content-Type".to_string(),
            "application/octet-stream".to_string(),
        )];
        let response = self.send("PUT", key, &self.request("PUT", key, headers, entry))?;
        match response.status {
            200 | 201 | 204 => Ok(()),
            _ => Err(self.status_error("PUT", key, &response)),
        }
    }

    /// HEAD, then a PUT with `If-None-Match: *` so a writer racing another never replaces its
    /// entry: 412 means it got there first. The HEAD spares the upload when the entry is there.
    fn put_if_absent(&self, key: &CacheKey, entry: &[u8]) -> Result<bool, DdcError> {
        if self.contains(key)? {
            return Ok(false);
        }
        let headers = vec![
            (
                "Content-Type".to_string(),
                "application/octet-stream".to_string(),
            ),
            ("If-None-Match".to_string(), "*".to_string()),
        ];
        let response = self.send("PUT", key, &self.request("PUT", key, headers, entry))?;
        match response.status {
            200 | 201 | 204 => Ok(true),
            412 => Ok(false),
            _ => Err(self.status_error("PUT", key, &response)),
        }
    }

    fn write_behind(&self) -> bool {
        true
    }
}

/// The longest listing a prune reads: 100,000 pages of 1,000 keys. A store that keeps
/// answering past it is refused rather than followed for ever.
const MAX_LIST_PAGES: usize = 100_000;

/// Retention for a remote cache (APIPE-42). An S3 bucket's own lifecycle rule is the first
/// choice ([`s3_lifecycle_rule`](crate::s3_lifecycle_rule)); this is the explicit fallback for a
/// store with none: ListObjectsV2 for the scan, with `LastModified` as the last use (S3 keeps
/// no access time), and a DELETE for each chosen entry. Only objects whose keys are entries
/// under this address's prefix are listed, so nothing else in the bucket can be chosen. An
/// HTTP cache refuses: its retention is its server's.
impl PrunableCache for RemoteShare {
    fn describe(&self) -> String {
        self.address.clone()
    }

    fn scan(&self) -> Result<Vec<SharedEntry>, DdcError> {
        let Some((bucket_path, entries)) = &self.listing else {
            return Err(http_retention_error(&self.address));
        };
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let query = list_query(entries, token.as_deref());
            let wire = self.request_at("GET", bucket_path, &query, Vec::new(), b"");
            let fail = |why: String| DdcError::Io {
                path: format!("{} (list {entries})", self.address),
                reason: why,
            };
            let response = self.client.send(&wire).map_err(|e| fail(e.to_string()))?;
            if response.status != 200 {
                let hint = match response.status {
                    401 | 403 => {
                        " (refused: listing needs s3:ListBucket for the credentials in this \
                         machine's environment)"
                    }
                    _ => "",
                };
                return Err(fail(format!("HTTP {}{hint}", response.status)));
            }
            let text = String::from_utf8(response.body)
                .map_err(|_| fail("the listing is not UTF-8".into()))?;
            let page = parse_list(&text).map_err(fail)?;
            for object in page.objects {
                let Some(key) = entry_key(entries, &object.key) else {
                    continue;
                };
                out.push(SharedEntry {
                    key,
                    bytes: object.size,
                    last_used: SystemTime::UNIX_EPOCH + Duration::from_secs(object.modified),
                });
            }
            match page.next {
                Some(next) if token.as_deref() == Some(next.as_str()) => {
                    return Err(fail("the listing repeated its continuation token".into()));
                }
                Some(next) => token = Some(next),
                None => return Ok(out),
            }
        }
        Err(DdcError::Io {
            path: self.address.clone(),
            reason: format!("the listing ran past {MAX_LIST_PAGES} pages"),
        })
    }

    fn remove(&self, entry: &SharedEntry) -> Result<Removed, DdcError> {
        if self.listing.is_none() {
            return Err(http_retention_error(&self.address));
        }
        let key = &entry.key;
        let response = self.send("DELETE", key, &self.request("DELETE", key, Vec::new(), b""))?;
        match response.status {
            200 | 204 | 404 => Ok(Removed::Gone),
            _ => Err(self.status_error("DELETE", key, &response)),
        }
    }
}

/// The key of an object that is an entry under `entries` (`<entries>ab/<64 hex>`, the shard
/// matching the key), or `None` for anything else.
fn entry_key(entries: &str, object: &str) -> Option<CacheKey> {
    let rest = object.strip_prefix(entries)?;
    let (shard, hex) = rest.split_once('/')?;
    let key = CacheKey::parse(hex)?;
    (hex.get(..2) == Some(shard)).then_some(key)
}

/// Why an HTTP cache is not pruned from here.
pub(crate) fn http_retention_error(url: &str) -> DdcError {
    url_error(
        url,
        "an HTTP cache keeps its own size: retention is the server's job (bazel-remote's \
         --max_size, nginx's proxy_cache_path max_size and inactive, or the cache product's \
         eviction settings), so nothing here lists or deletes on it",
    )
}

/// The endpoint a share connects to, for tests.
#[cfg(test)]
impl RemoteShare {
    fn endpoint_for_test(&self) -> String {
        self.client.host_header()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_checks_credentials_and_transport() {
        let none = RemoteEnv::default();
        let opts = RemoteOptions::default();
        // A reader opens with no request and no credentials.
        let share = RemoteShare::open("s3://team-ddc/p", false, &opts, &none).unwrap();
        assert_eq!(share.kind(), RemoteKind::S3);
        assert_eq!(
            share.endpoint_for_test(),
            "team-ddc.s3.us-east-1.amazonaws.com"
        );
        assert_eq!(
            share.path(&CacheKey([0xab; 32])),
            format!("/p/v1/entries/ab/{}", "ab".repeat(32))
        );
        // A writer needs keys, from the environment only.
        let err = RemoteShare::open("s3://team-ddc/p", true, &opts, &none).unwrap_err();
        assert!(err.to_string().contains("AWS_ACCESS_KEY_ID"), "{err}");
        // Keys never go over plain http to another machine.
        let keys = RemoteEnv::from_pairs([
            ("AWS_ACCESS_KEY_ID", "AKIAIOSFODNN7EXAMPLE"),
            (
                "AWS_SECRET_ACCESS_KEY",
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            ),
        ]);
        let err = RemoteShare::open(
            "s3://ddc?endpoint=http://minio.lan:9000",
            false,
            &opts,
            &keys,
        )
        .unwrap_err();
        assert!(err.to_string().contains("plain http"), "{err}");
        assert!(!err.to_string().contains("EXAMPLE"), "{err}");
        let token = RemoteEnv::from_pairs([
            ("EUC_DDC_HTTP_TOKEN", "t0k3n"),
            ("EUC_DDC_HTTP_HOST", "cache.lan"),
        ]);
        assert!(RemoteShare::open("http://cache.lan/ddc", false, &opts, &token).is_err());
        assert!(RemoteShare::open("http://cache.lan/ddc", false, &opts, &none).is_ok());
        let token = RemoteEnv::from_pairs([
            ("EUC_DDC_HTTP_TOKEN", "t0k3n"),
            ("EUC_DDC_HTTP_HOST", "127.0.0.1"),
        ]);
        let share = RemoteShare::open("http://127.0.0.1:1/ddc", false, &opts, &token).unwrap();
        assert!(!format!("{share:?}").contains("t0k3n"));
        assert!(RemoteShare::open("https://cache.lan/ddc", false, &opts, &none).is_ok());
        let bad_ca = RemoteEnv::from_pairs([("EUC_DDC_CA_FILE", "/nowhere/ca.pem")]);
        assert!(RemoteShare::open("https://cache.lan/ddc", false, &opts, &bad_ca).is_err());
    }

    /// APIPE-44: the address comes from a project file, so it never chooses where the machine's
    /// token or keys go.
    #[test]
    fn credentials_go_only_to_the_host_the_machine_names() {
        let opts = RemoteOptions::default();
        let open = |url: &str, pairs: &[(&str, &str)]| {
            RemoteShare::open(
                url,
                false,
                &opts,
                &RemoteEnv::from_pairs(pairs.iter().copied()),
            )
        };
        let token = ("EUC_DDC_HTTP_TOKEN", "t0k3n-never-printed");
        // A token with no host to bind it to is refused, as is one bound elsewhere.
        let err = open("https://cache.example.com/ddc", &[token]).unwrap_err();
        assert!(err.to_string().contains("EUC_DDC_HTTP_HOST"), "{err}");
        let elsewhere = ("EUC_DDC_HTTP_HOST", "cache.example.com");
        let err = open("https://attacker.example/ddc", &[token, elsewhere]).unwrap_err();
        assert!(err.to_string().contains("another host"), "{err}");
        assert!(!err.to_string().contains("never-printed"), "{err}");
        // The bound host, on any port or on the one named.
        assert!(open("https://cache.example.com/ddc", &[token, elsewhere]).is_ok());
        assert!(open("https://CACHE.example.com:8443/ddc", &[token, elsewhere]).is_ok());
        let port = ("EUC_DDC_HTTP_HOST", "cache.example.com:8443");
        assert!(open("https://cache.example.com:8443/ddc", &[token, port]).is_ok());
        assert!(open("https://cache.example.com/ddc", &[token, port]).is_err());
        let v6 = ("EUC_DDC_HTTP_HOST", "[::1]:9000");
        assert!(open("http://[::1]:9000/ddc", &[token, v6]).is_ok());
        // No token, no binding needed.
        assert!(open("https://attacker.example/ddc", &[elsewhere]).is_ok());

        // S3 keys go to AWS, or to the endpoint the environment names; never to one the address
        // alone chooses.
        let keys = [
            ("AWS_ACCESS_KEY_ID", "AKIAIOSFODNN7EXAMPLE"),
            (
                "AWS_SECRET_ACCESS_KEY",
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            ),
        ];
        assert!(open("s3://ddc/team", &keys).is_ok());
        let err = open("s3://ddc?endpoint=https://attacker.example", &keys).unwrap_err();
        assert!(err.to_string().contains("AWS_ENDPOINT_URL_S3"), "{err}");
        assert!(!err.to_string().contains("EXAMPLE"), "{err}");
        let machine = [
            keys[0],
            keys[1],
            ("AWS_ENDPOINT_URL_S3", "https://minio.example:9000"),
        ];
        assert!(open("s3://ddc", &machine).is_ok());
        assert!(open("s3://ddc?endpoint=https://minio.example:9000", &machine).is_ok());
        assert!(open("s3://ddc?endpoint=https://attacker.example:9000", &machine).is_err());
        // Without keys the address may name any endpoint: nothing secret goes there.
        assert!(open("s3://ddc?endpoint=https://attacker.example", &[]).is_ok());
    }

    /// APIPE-44: a refused address never prints the password it held.
    #[test]
    fn a_refused_address_never_prints_its_password() {
        let opts = RemoteOptions::default();
        let none = RemoteEnv::default();
        for url in [
            "https://user:hunter2@cache.example.com/ddc",
            "http://user:hunter2@127.0.0.1:9000",
            "https://user:hun/ter2@cache.example.com/ddc",
            "https://hunter2@cache.example.com",
            "s3://user:hunter2@ddc/prefix",
            "s3://ddc?endpoint=https://user:hunter2@minio.example",
            "s3://ddc?region=eu-west-1&endpoint=https://user:hun/ter2@minio.example&style=path",
            // A password holding ? # & or a space, and a token in a query (the #920 review).
            "https://user:hun?ter2@cache.example.com/ddc",
            "https://user:hun#ter2@cache.example.com/ddc",
            "https://user:hun&ter2@cache.example.com/ddc",
            "https://user:hun ter2@cache.example.com/ddc",
            "https://cache.example.com/ddc?access_token=hunter2",
            "s3://ddc?endpoint=https://minio.example?token=hunter2",
            "s3://ddc?endpoint=https://minio.example&token=hunter2",
            "s3://ddc?region=HUNTER2",
        ] {
            let err = RemoteShare::open(url, false, &opts, &none).unwrap_err();
            let shown = format!("{err} {err:?}");
            assert!(!shown.to_lowercase().contains("hun"), "{shown}");
            let err = crate::open_prunable(url, std::path::Path::new("."), false, &opts, &none);
            let shown = format!("{}", err.err().unwrap());
            assert!(!shown.to_lowercase().contains("hun"), "{shown}");
            if url.starts_with("s3://") {
                let err = crate::s3_lifecycle_rule(url, 30, &none).unwrap_err();
                assert!(!err.to_string().to_lowercase().contains("hun"), "{err}");
            }
        }
        // An endpoint from the environment is quoted without its password too.
        for name in ["AWS_ENDPOINT_URL", "AWS_ENDPOINT_URL_S3"] {
            for endpoint in [
                "https://user:hunter2@minio.example",
                "https://user:hun/ter2@minio.example",
            ] {
                let env = RemoteEnv::from_pairs([(name, endpoint)]);
                let err = RemoteShare::open("s3://ddc", false, &opts, &env).unwrap_err();
                assert!(!format!("{err} {err:?}").contains("hun"), "{err}");
            }
        }
    }
}
