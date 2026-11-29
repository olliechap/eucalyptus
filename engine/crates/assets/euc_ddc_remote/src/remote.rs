//! `RemoteShare`: the shared cache in an S3-compatible bucket or behind a plain HTTP cache.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_ddc::{CacheKey, DdcError, SharedCache, DDC_LAYOUT_VERSION};
use euc_tls::{TlsClient, TlsRoots};

use crate::address::{parse_http, parse_s3, Credentials, RemoteEnv, Scheme, Secret};
use crate::http::{write_request, Client, HttpError, Response, Wire};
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
}

impl std::fmt::Debug for RemoteShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteShare")
            .field("address", &self.address)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

fn url_error(url: &str, reason: impl Into<String>) -> DdcError {
    DdcError::SharedUrl {
        url: url.into(),
        reason: reason.into(),
    }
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
        let (endpoint, base, kind, auth) = if url.starts_with("s3://") {
            let s3 = parse_s3(url, env).map_err(|e| url_error(url, e))?;
            let creds = Credentials::from_env(env);
            if write && creds.is_none() {
                return Err(url_error(
                    url,
                    "ddc.shared_write needs AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY in this \
                     machine's environment",
                ));
            }
            let auth = Auth::S3 {
                region: s3.region,
                creds,
                key: Mutex::new(None),
            };
            (s3.endpoint, s3.base, RemoteKind::S3, auth)
        } else {
            let (endpoint, base) = parse_http(url).map_err(|e| url_error(url, e))?;
            let auth = match env.get("EUC_DDC_HTTP_TOKEN") {
                Some(token) => Auth::Bearer(Secret::new(token)),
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
        let tls = match endpoint.scheme {
            Scheme::Http => None,
            Scheme::Https => Some(Arc::new(tls_client(url, options, env)?)),
        };
        let connections = options.connections.clamp(1, 64);
        let share = Self {
            address: url.to_string(),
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
        mut headers: Vec<(String, String)>,
        body: &[u8],
    ) -> Wire {
        let path = self.path(key);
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
                        path: &path,
                        query: "",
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
        write_request(method, &path, &host, &headers, body)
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
        let token = RemoteEnv::from_pairs([("EUC_DDC_HTTP_TOKEN", "t0k3n")]);
        assert!(RemoteShare::open("http://cache.lan/ddc", false, &opts, &token).is_err());
        assert!(RemoteShare::open("http://cache.lan/ddc", false, &opts, &none).is_ok());
        let share = RemoteShare::open("http://127.0.0.1:1/ddc", false, &opts, &token).unwrap();
        assert!(!format!("{share:?}").contains("t0k3n"));
        assert!(RemoteShare::open("https://cache.lan/ddc", false, &opts, &none).is_ok());
        let bad_ca = RemoteEnv::from_pairs([("EUC_DDC_CA_FILE", "/nowhere/ca.pem")]);
        assert!(RemoteShare::open("https://cache.lan/ddc", false, &opts, &bad_ca).is_err());
    }
}
