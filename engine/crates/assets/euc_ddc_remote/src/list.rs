//! S3 ListObjectsV2 for the shared-cache prune (APIPE-42): the query, the response and its
//! times. Only what the prune needs: each object's key, size and `LastModified`, and the token
//! for the next page.

/// Keys a page asks for: S3's own maximum.
pub(crate) const LIST_PAGE: usize = 1000;

/// Percent-encodes everything but the unreserved characters, as SigV4's canonical query wants
/// and as the request sends it.
pub(crate) fn uri_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Reverses [`uri_encode`] (and any other percent-encoding); `None` for a bad escape or bytes
/// that are not UTF-8.
#[cfg(any(test, feature = "loopback"))]
pub(crate) fn uri_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The query of one ListObjectsV2 page, its pairs sorted by name (the canonical order, so the
/// signed query and the sent one are the same bytes).
pub(crate) fn list_query(prefix: &str, token: Option<&str>) -> String {
    let mut pairs = Vec::new();
    if let Some(token) = token {
        pairs.push(format!("continuation-token={}", uri_encode(token)));
    }
    pairs.push("list-type=2".to_string());
    pairs.push(format!("max-keys={LIST_PAGE}"));
    pairs.push(format!("prefix={}", uri_encode(prefix)));
    pairs.join("&")
}

/// One object a page listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub key: String,
    pub size: u64,
    /// `LastModified`, in seconds since 1970.
    pub modified: u64,
}

/// One page: its objects, and the token for the next page when there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ListPage {
    pub objects: Vec<Listed>,
    pub next: Option<String>,
}

/// The text of the first `<tag>…</tag>` in `xml`, entities decoded.
fn element(xml: &str, tag: &str) -> Option<Result<String, String>> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let Some(len) = xml[start..].find(&close) else {
        return Some(Err(format!("<{tag}> is not closed")));
    };
    Some(xml_text(&xml[start..start + len]))
}

/// Decodes the five named entities and numeric references.
fn xml_text(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let semi = tail
            .find(';')
            .filter(|&s| s <= 12)
            .ok_or_else(|| "an unterminated entity".to_string())?;
        let name = &tail[1..semi];
        let ch = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| format!("an unknown entity &{name};"))?
            }
        };
        out.push(ch);
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Reads a ListObjectsV2 response body. Anything malformed is an error, never a guess: a prune
/// that misread a listing could choose the wrong objects.
pub(crate) fn parse_list(xml: &str) -> Result<ListPage, String> {
    if !xml.contains("<ListBucketResult") {
        return Err("not a ListBucketResult".into());
    }
    let mut page = ListPage::default();
    // The page's own fields, with every object cut out.
    let mut outside = String::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Contents>") {
        outside.push_str(&rest[..start]);
        let body = &rest[start + "<Contents>".len()..];
        let end = body
            .find("</Contents>")
            .ok_or_else(|| "<Contents> is not closed".to_string())?;
        let item = &body[..end];
        let key = element(item, "Key").ok_or("an object with no Key")??;
        let size = element(item, "Size")
            .ok_or("an object with no Size")??
            .trim()
            .parse::<u64>()
            .map_err(|_| "a Size that is not a number".to_string())?;
        let modified = element(item, "LastModified").ok_or("an object with no LastModified")??;
        let modified = parse_iso8601(modified.trim())
            .ok_or_else(|| format!("LastModified {modified:?} is not a UTC time"))?;
        page.objects.push(Listed {
            key,
            size,
            modified,
        });
        rest = &body[end + "</Contents>".len()..];
    }
    outside.push_str(rest);
    let tail = outside.as_str();
    let truncated = match element(tail, "IsTruncated").transpose()? {
        Some(t) => t.trim() == "true",
        None => false,
    };
    if truncated {
        let token = element(tail, "NextContinuationToken")
            .ok_or("a truncated page with no NextContinuationToken")??;
        if token.is_empty() {
            return Err("a truncated page with an empty NextContinuationToken".into());
        }
        page.next = Some(token);
    }
    Ok(page)
}

/// Days since 1970 from a civil date (Howard Hinnant's days-from-civil).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]Z` to seconds since 1970; `None` for anything else or a time
/// before 1970.
pub(crate) fn parse_iso8601(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    if b[16] != b':' || *b.last()? != b'Z' {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let s = text.get(range)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let fraction = &text[19..text.len() - 1];
    let fraction_ok = fraction.is_empty()
        || (fraction.len() >= 2
            && fraction.starts_with('.')
            && fraction[1..].bytes().all(|c| c.is_ascii_digit()));
    if !fraction_ok
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(secs).ok()
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SS.000Z`, S3's form.
#[cfg_attr(not(feature = "loopback"), allow(dead_code))]
pub(crate) fn iso8601(unix_seconds: u64) -> String {
    // SigV4's date is the same instant in another layout: `YYYYMMDDTHHMMSSZ`.
    let d = crate::sigv4::amz_date(unix_seconds);
    format!(
        "{}-{}-{}T{}:{}:{}.000Z",
        &d[0..4],
        &d[4..6],
        &d[6..8],
        &d[9..11],
        &d[11..13],
        &d[13..15]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip() {
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso8601("2009-10-12T17:50:30.000Z"),
            Some(1_255_369_830)
        );
        assert_eq!(parse_iso8601("2024-02-29T23:59:59.5Z"), Some(1_709_251_199));
        for t in [0, 951_782_400, 1_255_369_830, 1_709_251_199, 4_102_444_800] {
            assert_eq!(parse_iso8601(&iso8601(t)), Some(t), "{t}");
        }
        for bad in [
            "",
            "2009-10-12 17:50:30Z",
            "2009-10-12T17:50:30",
            "2009-13-12T17:50:30Z",
            "2009-10-12T17:50:30.Z",
            "2009-10-12T17:50:30+01:00",
            "1969-12-31T23:59:59Z",
            "20a9-10-12T17:50:30Z",
            "２009-10-12T17:50:30Z",
        ] {
            assert_eq!(parse_iso8601(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn queries_are_encoded_and_sorted() {
        assert_eq!(uri_encode("a/b c+d=é~"), "a%2Fb%20c%2Bd%3D%C3%A9~");
        assert_eq!(uri_decode("a%2Fb%20c%2Bd%3D%C3%A9~").unwrap(), "a/b c+d=é~");
        assert_eq!(uri_decode("%zz"), None);
        assert_eq!(uri_decode("%4"), None);
        assert_eq!(
            list_query("team/v1/entries/", None),
            "list-type=2&max-keys=1000&prefix=team%2Fv1%2Fentries%2F"
        );
        assert_eq!(
            list_query("p/", Some("1/a+b=")),
            "continuation-token=1%2Fa%2Bb%3D&list-type=2&max-keys=1000&prefix=p%2F"
        );
    }

    #[test]
    fn list_pages_parse() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>bucket</Name><Prefix>p/</Prefix><KeyCount>2</KeyCount><MaxKeys>1000</MaxKeys>
  <IsTruncated>true</IsTruncated>
  <Contents><Key>p/a&amp;b</Key><LastModified>2009-10-12T17:50:30.000Z</LastModified>
    <ETag>&quot;x&quot;</ETag><Size>434234</Size><StorageClass>STANDARD</StorageClass></Contents>
  <Contents><Key>p/&#x41;&#66;</Key><LastModified>1970-01-01T00:00:01Z</LastModified>
    <Size>0</Size></Contents>
  <NextContinuationToken>1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=</NextContinuationToken>
</ListBucketResult>"#;
        let page = parse_list(xml).unwrap();
        assert_eq!(
            page.objects,
            [
                Listed {
                    key: "p/a&b".into(),
                    size: 434_234,
                    modified: 1_255_369_830
                },
                Listed {
                    key: "p/AB".into(),
                    size: 0,
                    modified: 1
                },
            ]
        );
        assert_eq!(
            page.next.as_deref(),
            Some("1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=")
        );
        let last =
            parse_list("<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>")
                .unwrap();
        assert_eq!(last, ListPage::default());
    }

    #[test]
    fn hostile_listings_are_refused() {
        for bad in [
            "<Error><Code>AccessDenied</Code></Error>",
            "<ListBucketResult><Contents><Key>a</Key><Size>1</Size>",
            "<ListBucketResult><Contents><Key>a</Key><Size>x</Size>\
             <LastModified>2009-10-12T17:50:30Z</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>a</Key><Size>-1</Size>\
             <LastModified>2009-10-12T17:50:30Z</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Size>1</Size>\
             <LastModified>2009-10-12T17:50:30Z</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>a&bogus;</Key><Size>1</Size>\
             <LastModified>2009-10-12T17:50:30Z</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>a&amp</Key><Size>1</Size>\
             <LastModified>2009-10-12T17:50:30Z</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>a</Key><Size>1</Size>\
             <LastModified>yesterday</LastModified></Contents></ListBucketResult>",
            "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>",
            "<ListBucketResult><IsTruncated>true</IsTruncated>\
             <NextContinuationToken></NextContinuationToken></ListBucketResult>",
            "<ListBucketResult><IsTruncated>true</ListBucketResult>",
        ] {
            assert!(parse_list(bad).is_err(), "{bad}");
        }
    }
}
