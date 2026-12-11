//! The services' CORS rules for a game's web origins (ONLN-26). A browser build calls the
//! services with `fetch` from the game's page, another origin, and its gRPC-Web headers are not
//! CORS-safelisted, so the browser asks first with a preflight (`OPTIONS` with `origin` and
//! `access-control-request-method`). This layer sits outside gRPC-Web and answers it:
//!
//! - **Preflight.** From an origin on `online.web_origins` asking for `POST`: `204` allowing
//!   `POST`, the headers the client sends ([`ALLOW_HEADERS`]), and a cache of
//!   [`PREFLIGHT_MAX_AGE_S`]. Anything else: `403` with no CORS header, so the browser refuses
//!   the call. A preflight never reaches a service.
//! - **A call with `origin`.** From a listed origin: served, and its reply allows that origin and
//!   exposes `grpc-status` and `grpc-message`, so the page can read a trailers-only status. From
//!   any other origin: refused with `PermissionDenied` before a service or the authenticator
//!   sees it.
//! - **A call without `origin`** (the native SDK, tools): served as before.
//!
//! With the list empty, the default, every preflight and every call that carries `origin` is
//! refused: a game turns browser access on by listing its page's origin. No wildcard is
//! accepted, and no credentials are allowed: the SDK's auth token travels in `authorization`,
//! never in a cookie.

use std::sync::Arc;

use tonic::codegen::{http, Service};

/// The setting that lists the web origins the services answer (ONLN-26).
pub const WEB_ORIGINS_KEY: &str = "online.web_origins";
/// The most origins the list may hold.
pub const MAX_WEB_ORIGINS: usize = 16;
/// How long a browser may keep a preflight's answer. Browsers cap it lower (Chromium at 2 h).
pub const PREFLIGHT_MAX_AGE_S: u32 = 600;
/// The request headers a preflight allows: what `euc_online`'s fetch transport sends, plus the
/// `x-user-agent` grpc-web JavaScript clients send.
pub const ALLOW_HEADERS: &str =
    "content-type, x-grpc-web, grpc-timeout, authorization, x-user-agent";
/// The reply headers a page may read: a trailers-only reply's status.
pub const EXPOSE_HEADERS: &str = "grpc-status, grpc-message";

/// The game's web origins, each as a browser serializes it: `https://host` or
/// `https://host:port`, lowercase, with no path and no default port. Plain `http` is allowed only
/// for `localhost` and loopback literals, for local runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebOrigins(Arc<[String]>);

impl WebOrigins {
    /// No origins: browser access is off.
    pub fn none() -> Self {
        Self::default()
    }

    /// Parses `online.web_origins`: origins separated by commas, spaces around them ignored.
    /// An empty text is the empty list. Each origin is checked and put in the form a browser
    /// sends; a bad one is an error that names it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut out: Vec<String> = Vec::new();
        for item in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let origin = canonical_origin(item)
                .ok_or_else(|| format!("{WEB_ORIGINS_KEY}: `{item}` is not a web origin"))?;
            if !out.contains(&origin) {
                out.push(origin);
            }
        }
        if out.len() > MAX_WEB_ORIGINS {
            return Err(format!(
                "{WEB_ORIGINS_KEY}: at most {MAX_WEB_ORIGINS} origins"
            ));
        }
        Ok(Self(out.into()))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    /// Whether a request's `origin` header is on the list. Browsers send the serialized origin,
    /// so the match is exact after ASCII lowercasing.
    pub fn allows(&self, origin: &[u8]) -> bool {
        self.0
            .iter()
            .any(|o| o.as_bytes().eq_ignore_ascii_case(origin))
    }
}

/// `scheme://host[:port]` in a browser's serialization, or `None`.
fn canonical_origin(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    let default_port = match scheme {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', '*', ' ']) {
        return None;
    }
    let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
        let (inner, after) = v6.split_once(']')?;
        inner.parse::<std::net::Ipv6Addr>().ok()?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':')?),
        };
        (format!("[{inner}]"), port)
    } else {
        match rest.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (rest.to_string(), None),
        }
    };
    let port = match port {
        None => default_port,
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse::<u16>().ok().filter(|&p| p != 0)?
        }
        Some(_) => return None,
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if !euc_online::grpc_web::host_is_valid(bare) {
        return None;
    }
    if scheme == "http" {
        let loopback = bare == "localhost"
            || bare
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        if !loopback {
            return None;
        }
    }
    Some(if port == default_port {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    })
}

/// Wraps the services in [`Cors`]: give it to `tonic::transport::Server::layer` before the
/// gRPC-Web layer, so it is outside it.
#[derive(Clone, Debug)]
pub struct CorsLayer {
    origins: WebOrigins,
}

impl CorsLayer {
    pub fn new(origins: WebOrigins) -> Self {
        Self { origins }
    }
}

impl<S> tower_layer::Layer<S> for CorsLayer {
    type Service = Cors<S>;

    fn layer(&self, inner: S) -> Cors<S> {
        Cors {
            origins: self.origins.clone(),
            inner,
        }
    }
}

/// The CORS rules around the services: see the module docs.
#[derive(Clone, Debug)]
pub struct Cors<S> {
    origins: WebOrigins,
    inner: S,
}

type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'static>>;

fn empty(status: http::StatusCode) -> http::Response<tonic::body::Body> {
    let mut response = http::Response::new(tonic::body::Body::default());
    *response.status_mut() = status;
    response
}

/// The answer to a preflight: `204` with the CORS headers for an allowed origin asking for
/// `POST`, otherwise `403` with none.
pub(crate) fn preflight(
    origins: &WebOrigins,
    origin: &http::HeaderValue,
    method: &http::HeaderValue,
) -> http::Response<tonic::body::Body> {
    use http::header;
    if !origins.allows(origin.as_bytes()) || method.as_bytes() != b"POST" {
        return empty(http::StatusCode::FORBIDDEN);
    }
    let mut response = empty(http::StatusCode::NO_CONTENT);
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        http::HeaderValue::from_static("POST"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        http::HeaderValue::from_static(ALLOW_HEADERS),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        http::HeaderValue::from(PREFLIGHT_MAX_AGE_S),
    );
    headers.insert(
        header::VARY,
        http::HeaderValue::from_static(
            "origin, access-control-request-method, access-control-request-headers",
        ),
    );
    response
}

/// Adds the CORS headers for an allowed origin to a call's reply.
pub(crate) fn allow(response: &mut http::Response<tonic::body::Body>, origin: http::HeaderValue) {
    use http::header;
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        http::HeaderValue::from_static(EXPOSE_HEADERS),
    );
    headers.append(header::VARY, http::HeaderValue::from_static("origin"));
}

impl<S, B> Service<http::Request<B>> for Cors<S>
where
    S: Service<http::Request<B>, Response = http::Response<tonic::body::Body>>
        + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
    B: Send + 'static,
{
    type Response = http::Response<tonic::body::Body>;
    type Error = S::Error;
    type Future = BoxFuture<Result<Self::Response, Self::Error>>;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: http::Request<B>) -> Self::Future {
        let Some(origin) = request.headers().get(http::header::ORIGIN).cloned() else {
            return self.forward(request);
        };
        if request.method() == http::Method::OPTIONS
            && let Some(method) = request
                .headers()
                .get(http::header::ACCESS_CONTROL_REQUEST_METHOD)
        {
            let answer = preflight(&self.origins, &origin, method);
            return Box::pin(std::future::ready(Ok(answer)));
        }
        if !self.origins.allows(origin.as_bytes()) {
            let refused = tonic::Status::permission_denied("origin not allowed").into_http();
            return Box::pin(std::future::ready(Ok(refused)));
        }
        let call = self.forward(request);
        Box::pin(async move {
            let mut response = call.await?;
            allow(&mut response, origin);
            Ok(response)
        })
    }
}

impl<S> Cors<S> {
    fn forward<B>(&mut self, request: http::Request<B>) -> BoxFuture<Result<S::Response, S::Error>>
    where
        S: Service<http::Request<B>> + Clone + Send + 'static,
        S::Future: Send + 'static,
    {
        // The inner service was made ready; take it and leave a clone for the next call.
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(inner.call(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_are_kept_as_a_browser_sends_them() {
        let list = WebOrigins::parse(
            " https://Game.Example.com , https://play.example.com:8443,https://game.example.com:443,\
             http://localhost:8080, http://127.0.0.1, https://[::1]:9000 ",
        )
        .unwrap();
        assert_eq!(
            list.as_slice(),
            [
                "https://game.example.com",
                "https://play.example.com:8443",
                "http://localhost:8080",
                "http://127.0.0.1",
                "https://[::1]:9000",
            ]
        );
        assert!(list.allows(b"https://GAME.example.com"));
        assert!(list.allows(b"https://play.example.com:8443"));
        assert!(!list.allows(b"https://play.example.com"));
        assert!(!list.allows(b"https://game.example.com.evil.test"));
        assert!(!list.allows(b"null"));
        assert!(WebOrigins::parse("").unwrap().is_empty());
        assert!(WebOrigins::none().is_empty());
    }

    #[test]
    fn a_bad_origin_is_refused_by_name() {
        for bad in [
            "*",
            "null",
            "game.example.com",
            "ftp://game.example.com",
            "https://game.example.com/",
            "https://game.example.com/play",
            "https://*.example.com",
            "https://user@game.example.com",
            "https://game.example.com:0",
            "https://game.example.com:99999",
            "https://game.example.com:",
            "https://127.1",
            "http://game.example.com",
            "http://10.0.0.1",
            "https://[::1",
            "https://",
        ] {
            let err = WebOrigins::parse(bad).unwrap_err();
            assert!(err.contains(bad), "{bad}: {err}");
        }
        let many: Vec<String> = (0..=MAX_WEB_ORIGINS)
            .map(|i| format!("https://g{i}.example.com"))
            .collect();
        assert!(WebOrigins::parse(&many.join(",")).is_err());
    }

    #[test]
    fn a_preflight_is_allowed_only_for_a_listed_origin_asking_for_post() {
        let list = WebOrigins::parse("https://game.example.com").unwrap();
        let origin = http::HeaderValue::from_static("https://game.example.com");
        let post = http::HeaderValue::from_static("POST");
        let ok = preflight(&list, &origin, &post);
        assert_eq!(ok.status(), http::StatusCode::NO_CONTENT);
        let h = ok.headers();
        assert_eq!(h["access-control-allow-origin"], "https://game.example.com");
        assert_eq!(h["access-control-allow-methods"], "POST");
        assert_eq!(h["access-control-allow-headers"], ALLOW_HEADERS);
        assert_eq!(h["access-control-max-age"], "600");
        assert!(!h.contains_key("access-control-allow-credentials"));

        let other = http::HeaderValue::from_static("https://evil.test");
        for (o, m) in [
            (&other, &post),
            (&origin, &http::HeaderValue::from_static("GET")),
        ] {
            let refused = preflight(&list, o, m);
            assert_eq!(refused.status(), http::StatusCode::FORBIDDEN);
            assert!(refused.headers().is_empty());
        }
        let off = preflight(&WebOrigins::none(), &origin, &post);
        assert_eq!(off.status(), http::StatusCode::FORBIDDEN);
    }
}
