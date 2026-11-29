//! AWS Signature Version 4 for S3 requests, over SHA-256 and HMAC-SHA-256.

use sha2::{Digest, Sha256};

use crate::address::Credentials;

/// SHA-256 of `bytes`, as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The SHA-256 of no bytes: the payload hash of a GET or HEAD.
pub(crate) const EMPTY_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

/// HMAC-SHA-256 (RFC 2104).
pub(crate) fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// The signing key for a day, region and service: four chained HMACs.
pub(crate) fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> [u8; 32] {
    let k_date = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac(&k_date, region.as_bytes());
    let k_service = hmac(&k_region, service.as_bytes());
    hmac(&k_service, b"aws4_request")
}

/// A UTC time as SigV4's `YYYYMMDDTHHMMSSZ`, from seconds since 1970.
pub(crate) fn amz_date(unix_seconds: u64) -> String {
    let days = (unix_seconds / 86_400) as i64;
    let secs = unix_seconds % 86_400;
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Now, for a request's date. The one wall-clock read in this crate: a signature carries the
/// time it was made, and S3 refuses one more than 15 minutes off.
pub(crate) fn now_amz_date() -> String {
    #[allow(clippy::disallowed_methods)] // A request date is wall-clock by nature.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    amz_date(now)
}

/// One request to sign.
pub(crate) struct ToSign<'a> {
    pub method: &'a str,
    /// The path as sent: already in its canonical form (see `address::path_ok`).
    pub path: &'a str,
    /// The query as sent, `name=value` pairs joined by `&`, or empty.
    pub query: &'a str,
    /// The `Host` header.
    pub host: &'a str,
    /// Headers besides `host` and the ones signing adds.
    pub headers: &'a [(String, String)],
    pub payload_sha256: &'a str,
    pub amz_date: &'a str,
    pub region: &'a str,
}

/// The headers to add to a request, `Authorization` last: `x-amz-date`,
/// `x-amz-content-sha256`, the session token when there is one, and the signature.
/// `key` caches the signing key by day: (date, key).
pub(crate) fn sign(
    req: &ToSign<'_>,
    creds: &Credentials,
    key: &mut Option<(String, [u8; 32])>,
) -> Vec<(String, String)> {
    let mut added = vec![
        (
            "x-amz-content-sha256".to_string(),
            req.payload_sha256.to_string(),
        ),
        ("x-amz-date".to_string(), req.amz_date.to_string()),
    ];
    if let Some(token) = &creds.session_token {
        added.push(("x-amz-security-token".into(), token.expose().to_string()));
    }
    let mut all: Vec<(String, String)> = req
        .headers
        .iter()
        .chain(added.iter())
        .map(|(n, v)| (n.to_ascii_lowercase(), v.trim().to_string()))
        .chain(std::iter::once(("host".to_string(), req.host.to_string())))
        .collect();
    all.sort();
    let signed: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
    let signed = signed.join(";");
    let mut query: Vec<&str> = req.query.split('&').filter(|p| !p.is_empty()).collect();
    query.sort_unstable();
    let query: Vec<String> = query
        .iter()
        .map(|p| {
            if p.contains('=') {
                p.to_string()
            } else {
                format!("{p}=")
            }
        })
        .collect();
    let mut canonical = format!("{}\n{}\n{}\n", req.method, req.path, query.join("&"));
    for (name, value) in &all {
        canonical.push_str(&format!("{name}:{value}\n"));
    }
    canonical.push_str(&format!("\n{signed}\n{}", req.payload_sha256));
    let date = &req.amz_date[..8];
    let scope = format!("{date}/{}/s3/aws4_request", req.region);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        req.amz_date,
        sha256_hex(canonical.as_bytes())
    );
    let cache_tag = format!("{date}/{}", req.region);
    let signing = match key {
        Some((tag, k)) if *tag == cache_tag => *k,
        _ => {
            let k = signing_key(creds.secret_key.expose(), date, req.region, "s3");
            *key = Some((cache_tag, k));
            k
        }
    };
    let signature = hex(&hmac(&signing, to_sign.as_bytes()));
    added.push((
        "Authorization".into(),
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={signed},Signature={signature}",
            creds.access_key.expose()
        ),
    ));
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Secret;

    /// AWS's published example keys (S3 API reference, "Signature Calculations for the
    /// Authorization Header"). They open nothing.
    fn example() -> Credentials {
        Credentials {
            access_key: Secret::new("AKIAIOSFODNN7EXAMPLE"),
            secret_key: Secret::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            session_token: None,
        }
    }

    fn signature(headers: &[(String, String)]) -> &str {
        let auth = &headers.last().unwrap().1;
        auth.rsplit_once("Signature=").unwrap().1
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block.
        assert_eq!(
            hex(&hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        assert_eq!(sha256_hex(b""), EMPTY_SHA256);
    }

    #[test]
    fn dates() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        assert_eq!(amz_date(951_782_400 + 3661), "20000229T010101Z");
        assert_eq!(amz_date(4_102_444_799), "20991231T235959Z");
        assert_eq!(now_amz_date().len(), 16);
    }

    #[test]
    fn aws_example_get_object() {
        let range = [("Range".to_string(), "bytes=0-9".to_string())];
        let mut key = None;
        let added = sign(
            &ToSign {
                method: "GET",
                path: "/test.txt",
                query: "",
                host: "examplebucket.s3.amazonaws.com",
                headers: &range,
                payload_sha256: EMPTY_SHA256,
                amz_date: "20130524T000000Z",
                region: "us-east-1",
            },
            &example(),
            &mut key,
        );
        assert_eq!(
            signature(&added),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert!(added.last().unwrap().1.contains(
            "Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,\
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,"
        ));
        assert_eq!(key.as_ref().unwrap().0, "20130524/us-east-1");
    }

    #[test]
    fn aws_example_list_objects_sorts_the_query() {
        let mut key = None;
        let added = sign(
            &ToSign {
                method: "GET",
                path: "/",
                query: "prefix=J&max-keys=2",
                host: "examplebucket.s3.amazonaws.com",
                headers: &[],
                payload_sha256: EMPTY_SHA256,
                amz_date: "20130524T000000Z",
                region: "us-east-1",
            },
            &example(),
            &mut key,
        );
        assert_eq!(
            signature(&added),
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        );
    }

    #[test]
    fn a_session_token_is_signed_and_sent() {
        let mut creds = example();
        creds.session_token = Some(Secret::new("example-token"));
        let added = sign(
            &ToSign {
                method: "HEAD",
                path: "/b/k",
                query: "",
                host: "127.0.0.1:9000",
                headers: &[],
                payload_sha256: EMPTY_SHA256,
                amz_date: "20261129T120000Z",
                region: "us-east-1",
            },
            &creds,
            &mut None,
        );
        assert!(added
            .iter()
            .any(|(n, v)| n == "x-amz-security-token" && v == "example-token"));
        assert!(added
            .last()
            .unwrap()
            .1
            .contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token,"));
    }
}
