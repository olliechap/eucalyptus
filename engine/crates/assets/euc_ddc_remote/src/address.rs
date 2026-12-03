//! `ddc.shared_url` for a remote cache, and the environment that carries its credentials.

use std::collections::BTreeMap;
use std::net::IpAddr;

use euc_ddc::redact_address as redact;

/// The environment variables this crate reads, and no others. Credentials live here, on CI and
/// farm workers, never in a project file.
pub const ENV_NAMES: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "AWS_ENDPOINT_URL_S3",
    "AWS_ENDPOINT_URL",
    "EUC_DDC_HTTP_TOKEN",
    "EUC_DDC_HTTP_HOST",
    "EUC_DDC_CA_FILE",
];

/// The variables of [`ENV_NAMES`] that are set. Tests build one from pairs rather than change
/// the process environment.
#[derive(Clone, Default)]
pub struct RemoteEnv {
    vars: BTreeMap<String, String>,
}

impl std::fmt::Debug for RemoteEnv {
    /// Names only: the values may be secrets.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.vars.keys()).finish()
    }
}

impl RemoteEnv {
    /// This process's values of [`ENV_NAMES`]; an empty value counts as unset.
    pub fn from_process() -> Self {
        Self::from_pairs(
            ENV_NAMES
                .iter()
                .filter_map(|name| std::env::var(name).ok().map(|value| (*name, value))),
        )
    }

    /// The given pairs; names outside [`ENV_NAMES`] and empty values are left out.
    pub fn from_pairs<N: AsRef<str>, V: Into<String>>(
        pairs: impl IntoIterator<Item = (N, V)>,
    ) -> Self {
        let mut vars = BTreeMap::new();
        for (name, value) in pairs {
            let (name, value) = (name.as_ref(), value.into());
            if ENV_NAMES.contains(&name) && !value.trim().is_empty() {
                vars.insert(name.to_string(), value.trim().to_string());
            }
        }
        Self { vars }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }
}

/// A value that must never be printed: a secret key or a token.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new(value: &str) -> Self {
        Self(value.to_string())
    }
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// S3 credentials from the environment.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Credentials {
    pub access_key: Secret,
    pub secret_key: Secret,
    pub session_token: Option<Secret>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials(<redacted>)")
    }
}

impl Credentials {
    /// The keys in `env`, or `None` when either is missing (anonymous access).
    pub(crate) fn from_env(env: &RemoteEnv) -> Option<Self> {
        Some(Self {
            access_key: Secret::new(env.get("AWS_ACCESS_KEY_ID")?),
            secret_key: Secret::new(env.get("AWS_SECRET_ACCESS_KEY")?),
            session_token: env.get("AWS_SESSION_TOKEN").map(Secret::new),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scheme {
    Http,
    Https,
}

/// Where to connect: scheme, host and port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub scheme: Scheme,
    /// A DNS name or an IP address; an IPv6 address without its brackets.
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    /// The `Host` header: the host, bracketed when IPv6, with the port unless it is the
    /// scheme's default.
    pub(crate) fn host_header(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let default = match self.scheme {
            Scheme::Http => 80,
            Scheme::Https => 443,
        };
        if self.port == default {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// Whether the host is this machine: `localhost` or a loopback address.
    pub(crate) fn is_loopback(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
}

/// A path the client sends as it is: letters, digits, `-._~` and `/`. Anything else would need
/// percent-encoding, and SigV4's canonical path must match the wire byte for byte, so it is
/// refused instead.
pub(crate) fn path_ok(path: &str) -> bool {
    path.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b))
}

fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// `http://host[:port]/path` or `https://…`: the endpoint and the path without its trailing
/// slash. A user or password, a query or a fragment is refused.
pub(crate) fn parse_http(url: &str) -> Result<(Endpoint, String), String> {
    let (scheme, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (Scheme::Https, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (Scheme::Http, rest)
    } else {
        return Err("expected http:// or https://".into());
    };
    if rest.contains(['?', '#']) {
        return Err("a query or fragment has no place in a cache address".into());
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // Anywhere in the address, not only the authority: a password with a `/` in it would
    // otherwise split into a host, a port and a path, and an error would quote a piece of it.
    if rest.contains('@') {
        return Err(
            "credentials never go in the address; set them in the environment of the machine"
                .into(),
        );
    }
    let default_port = match scheme {
        Scheme::Http => 80,
        Scheme::Https => 443,
    };
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, after) = v6
            .split_once(']')
            .ok_or_else(|| "an IPv6 host is [address]".to_string())?;
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return Err("an IPv6 host is [address]".into());
        }
        let port = match after.strip_prefix(':') {
            Some(port) => Some(port),
            None if after.is_empty() => None,
            None => return Err("unexpected text after the host".into()),
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), Some(port)),
            None => (authority.to_string(), None),
        }
    };
    if !host.contains(':') && !host_ok(&host) {
        return Err(format!("{host:?} is not a host name"));
    }
    let port = match port {
        Some(port) => port
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| format!("{port:?} is not a port"))?,
        None => default_port,
    };
    let path = path.trim_end_matches('/');
    if !path_ok(path) || path.contains("//") || path.split('/').any(|s| s == ".." || s == ".") {
        return Err("the path may hold only letters, digits, -._~ and single slashes".into());
    }
    Ok((Endpoint { scheme, host, port }, path.to_string()))
}

/// S3's two ways of naming a bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S3Style {
    /// `https://endpoint/bucket/key`: every S3-compatible store, and buckets with dots.
    Path,
    /// `https://bucket.endpoint/key`: AWS's default.
    VirtualHost,
}

/// An `s3://` address with the environment applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct S3Address {
    pub bucket: String,
    /// The key prefix, without slashes at either end; may be empty.
    pub prefix: String,
    pub region: String,
    pub style: S3Style,
    /// Where to connect (the bucket's host for a virtual-host bucket).
    pub endpoint: Endpoint,
    /// The path in front of every object key: `/bucket[/prefix]` or `[/prefix]`.
    pub base: String,
    /// Whether the machine's keys may go to this endpoint (APIPE-44): AWS's own, or one the
    /// machine's environment names. An `?endpoint=` in the address, which a project file
    /// chooses, is trusted only when it is the environment's endpoint too.
    pub keys_allowed: bool,
}

fn bucket_ok(bucket: &str) -> bool {
    (3..=63).contains(&bucket.len())
        && bucket
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !bucket.starts_with(['-', '.'])
        && !bucket.ends_with(['-', '.'])
}

/// `s3://bucket[/prefix][?region=…&endpoint=…&style=path|virtual]`, with the region and the
/// endpoint falling back to the environment and then to AWS.
pub(crate) fn parse_s3(url: &str, env: &RemoteEnv) -> Result<S3Address, String> {
    let rest = url
        .strip_prefix("s3://")
        .ok_or_else(|| "expected s3://".to_string())?;
    let (location, query) = match rest.split_once('?') {
        Some((location, query)) => (location, query),
        None => (rest, ""),
    };
    if location.contains(['@', '#']) {
        return Err(
            "credentials never go in the address; set AWS_ACCESS_KEY_ID and \
             AWS_SECRET_ACCESS_KEY in the environment of the machine"
                .into(),
        );
    }
    let (bucket, prefix) = match location.split_once('/') {
        Some((bucket, prefix)) => (bucket, prefix.trim_matches('/')),
        None => (location, ""),
    };
    if !bucket_ok(bucket) {
        return Err(format!(
            "{bucket:?} is not a bucket name (3 to 63 lowercase letters, digits, dots and dashes)"
        ));
    }
    if !path_ok(prefix) || prefix.contains("//") || prefix.split('/').any(|s| s == ".." || s == ".")
    {
        return Err("the prefix may hold only letters, digits, -._~ and single slashes".into());
    }
    let (mut region, mut endpoint, mut style) = (None, None, None);
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair
            .split_once('=')
            .ok_or_else(|| "each s3 address setting is name=value".to_string())?;
        match name {
            "region" => region = Some(value.to_string()),
            "endpoint" => endpoint = Some(value.to_string()),
            "style" => {
                style = Some(match value {
                    "path" => S3Style::Path,
                    "virtual" => S3Style::VirtualHost,
                    _ => return Err("style is path or virtual".into()),
                })
            }
            _ => {
                return Err(format!(
                    "{name:?} is not an s3 address setting (region, endpoint, style); \
                     credentials go in the environment"
                ))
            }
        }
    }
    let region = region
        .or_else(|| env.get("AWS_REGION").map(str::to_string))
        .or_else(|| env.get("AWS_DEFAULT_REGION").map(str::to_string))
        .unwrap_or_else(|| "us-east-1".to_string());
    if region.is_empty()
        || !region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("a region holds only lowercase letters, digits and dashes".into());
    }
    let parse_endpoint = |url: &str| -> Result<Endpoint, String> {
        let (endpoint, path) =
            parse_http(url.trim()).map_err(|e| format!("endpoint {:?}: {e}", redact(url)))?;
        if !path.is_empty() {
            return Err(format!(
                "endpoint {:?}: an endpoint has no path",
                redact(url)
            ));
        }
        Ok(endpoint)
    };
    let machine = env
        .get("AWS_ENDPOINT_URL_S3")
        .or_else(|| env.get("AWS_ENDPOINT_URL"))
        .map(parse_endpoint)
        .transpose()?;
    let from_address = endpoint.as_deref().map(parse_endpoint).transpose()?;
    let keys_allowed = match &from_address {
        Some(chosen) => machine.as_ref().is_some_and(|machine| {
            machine.scheme == chosen.scheme
                && machine.port == chosen.port
                && machine.host.eq_ignore_ascii_case(&chosen.host)
        }),
        None => true,
    };
    let (mut endpoint, aws) = match from_address.or(machine) {
        Some(endpoint) => (endpoint, false),
        None => (
            Endpoint {
                scheme: Scheme::Https,
                host: format!("s3.{region}.amazonaws.com"),
                port: 443,
            },
            true,
        ),
    };
    let style = style.unwrap_or(if aws && !bucket.contains('.') {
        S3Style::VirtualHost
    } else {
        S3Style::Path
    });
    let prefix_path = if prefix.is_empty() {
        String::new()
    } else {
        format!("/{prefix}")
    };
    let base = match style {
        S3Style::Path => format!("/{bucket}{prefix_path}"),
        S3Style::VirtualHost => {
            if endpoint.host.parse::<IpAddr>().is_ok() || endpoint.host.contains(':') {
                return Err("a virtual-host bucket needs an endpoint with a DNS name".into());
            }
            endpoint.host = format!("{bucket}.{}", endpoint.host);
            prefix_path
        }
    };
    Ok(S3Address {
        bucket: bucket.to_string(),
        prefix: prefix.to_string(),
        region,
        style,
        endpoint,
        base,
        keys_allowed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_addresses() {
        let (end, path) = parse_http("https://cache.example.com/team/ddc/").unwrap();
        assert_eq!(
            (end.scheme, end.host.as_str(), end.port, path.as_str()),
            (Scheme::Https, "cache.example.com", 443, "/team/ddc")
        );
        assert_eq!(end.host_header(), "cache.example.com");
        let (end, path) = parse_http("http://127.0.0.1:8080").unwrap();
        assert_eq!((end.port, path.as_str()), (8080, ""));
        assert_eq!(end.host_header(), "127.0.0.1:8080");
        assert!(end.is_loopback());
        let (end, _) = parse_http("http://[::1]:9000/x").unwrap();
        assert_eq!(
            (end.host.as_str(), end.host_header()),
            ("::1", "[::1]:9000".into())
        );
        assert!(end.is_loopback());
        assert!(!parse_http("https://cache.example.com")
            .unwrap()
            .0
            .is_loopback());

        for bad in [
            "https://user:pass@cache.example.com/ddc",
            "https://cache.example.com/ddc?token=x",
            "https://cache.example.com/ddc#x",
            "https://cache.example.com:0/",
            "https://cache.example.com:99999/",
            "https://cache example.com/",
            "https://cache.example.com/a b",
            "https://cache.example.com/a/../b",
            "https://[nope]/",
            "ftp://cache.example.com/",
        ] {
            assert!(parse_http(bad).is_err(), "{bad}");
        }
        let err = parse_http("https://user:pass@cache.example.com/ddc").unwrap_err();
        assert!(
            err.contains("environment") && !err.contains("pass"),
            "{err}"
        );
    }

    #[test]
    fn s3_addresses_and_the_environment() {
        let none = RemoteEnv::default();
        let a = parse_s3("s3://team-ddc/game/v", &none).unwrap();
        assert_eq!(
            (
                a.region.as_str(),
                a.style,
                a.endpoint.host.as_str(),
                a.base.as_str()
            ),
            (
                "us-east-1",
                S3Style::VirtualHost,
                "team-ddc.s3.us-east-1.amazonaws.com",
                "/game/v"
            )
        );
        // A bucket with dots cannot be a TLS host name label: path style.
        let a = parse_s3("s3://team.ddc", &none).unwrap();
        assert_eq!((a.style, a.base.as_str()), (S3Style::Path, "/team.ddc"));

        // The address wins over the environment, which wins over AWS.
        let env = RemoteEnv::from_pairs([
            ("AWS_REGION", "eu-west-2"),
            ("AWS_DEFAULT_REGION", "ap-south-1"),
            ("AWS_ENDPOINT_URL", "http://127.0.0.1:9000"),
            ("NOT_OURS", "ignored"),
        ]);
        assert_eq!(
            format!("{env:?}"),
            r#"{"AWS_DEFAULT_REGION", "AWS_ENDPOINT_URL", "AWS_REGION"}"#
        );
        let a = parse_s3("s3://ddc/p", &env).unwrap();
        assert_eq!(
            (a.region.as_str(), a.style, a.endpoint.port, a.base.as_str()),
            ("eu-west-2", S3Style::Path, 9000, "/ddc/p")
        );
        let a = parse_s3(
            "s3://ddc?region=us-west-1&endpoint=https://minio.studio.lan:9000&style=virtual",
            &env,
        )
        .unwrap();
        assert_eq!(
            (a.region.as_str(), a.endpoint.host.as_str(), a.base.as_str()),
            ("us-west-1", "ddc.minio.studio.lan", "")
        );
        let env = RemoteEnv::from_pairs([
            ("AWS_ENDPOINT_URL_S3", "https://s3.studio.lan"),
            ("AWS_ENDPOINT_URL", "https://other.lan"),
        ]);
        assert_eq!(
            parse_s3("s3://ddc", &env).unwrap().endpoint.host,
            "s3.studio.lan"
        );

        for bad in [
            "s3://AB",
            "s3://ab",
            "s3://key:secret@bucket/p",
            "s3://bucket?secret=x",
            "s3://bucket?region=US_EAST",
            "s3://bucket?style=sideways",
            "s3://bucket?endpoint=https://host/path",
            "s3://bucket?endpoint=http://127.0.0.1:9000&style=virtual",
            "s3://bucket/a b",
        ] {
            assert!(parse_s3(bad, &none).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_never_print() {
        let creds = Credentials::from_env(&RemoteEnv::from_pairs([
            ("AWS_ACCESS_KEY_ID", "AKIAIOSFODNN7EXAMPLE"),
            (
                "AWS_SECRET_ACCESS_KEY",
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            ),
            ("AWS_SESSION_TOKEN", "example-session-token"),
        ]))
        .unwrap();
        let printed = format!("{creds:?} {:?} {:?}", creds.secret_key, creds.session_token);
        assert!(
            !printed.contains("EXAMPLE") && !printed.contains("token"),
            "{printed}"
        );
        assert!(
            Credentials::from_env(&RemoteEnv::from_pairs([("AWS_ACCESS_KEY_ID", "x")])).is_none()
        );
        assert!(RemoteEnv::from_pairs([("AWS_REGION", "  ")])
            .get("AWS_REGION")
            .is_none());
    }
}
