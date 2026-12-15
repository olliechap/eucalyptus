//! One userinfo redaction for every log that leaves a process (DIAG-16): the capture log and
//! crash messages (`euc_diagnostics`) and the engine tools' audit log (`euc_agent_surface`).
//!
//! [`redact_url_userinfo`] replaces the credentials a URL or a DSN carries before its host and
//! keeps the rest of the text. It is a leaf: it depends on no `euc_*` crate, so any L0 crate may
//! link it (`engine/layers.ron`).
//!
//! The rule, in order:
//!
//! 1. **URLs.** At each `://`, the scheme is the run of letters, digits, `+`, `-` and `.` right
//!    before it, trimmed to its first letter, so `-https://u:p@db` and `1http://u:p@h` are URLs
//!    too; a run with no letter is no scheme. The authority runs to the first `/`, `?`, `#` or
//!    whitespace (RFC 3986), and when it holds an `@`, the userinfo runs to its last `@`.
//! 2. **Broken URLs.** When the authority holds no `@` but the token does (the token runs from
//!    the authority to ASCII whitespace, a control character, `"`, `<`, `>` or `` ` ``, or the
//!    next `://`), and the authority's text after its first `:` (after the `]` of a bracketed
//!    host) is not a port (digits only), everything up to the token's last `@` is userinfo. So a
//!    password holding a raw `/`, `?`, `#` or Unicode whitespace
//!    (`postgres://app:Xy/9+k=@db`) goes, while `http://h:8080/a@b`, `http://[::1]/a@b` and
//!    `https://x.test/@me` (no `:`) are kept.
//! 3. **No scheme.** A token with no `://` before its first `@`, whose first `:` comes before
//!    that `@` with text between them, is `x:y@host`: its userinfo goes, up to its last `@`
//!    (`app:pw@tcp(127.0.0.1:3306)/db`, `user:pw@db`, `:pw@cache`, and
//!    `app:pw@db?next=https://h`, where the URL is later text). The userinfo starts after the
//!    last `=`, `;`, `,` or `(` before that first `:`, so a key name stays (`key=<redacted>@host`,
//!    `DSN=<redacted>@db;…`). `user@host:path` (the `@` first) and `user:@host` (no password)
//!    are kept, and so is `mailto:jo@host`, whose part before the `@` is an email's local part
//!    for an email pass to take. Two shapes are not userinfo (DIAG-18):
//!    - a userinfo that starts with a drive letter, `:\` or `:/`, and has another `\` or `/`
//!      before the last `@` (`D:\game\ui\button@2x.png`) is a Windows path. `u:/pw@db` has
//!      no second separator and goes; `u:/p/w@db` reads as a path and is kept, the price of the
//!      exception;
//!    - an image digest at the token's last `@`, `@sha256:` and 64 hex digits or `@sha512:` and
//!      128, then the token's end or a byte that is not alphanumeric, is the reference's own, so
//!      `nginx:1.25@sha256:…` is kept while `u:pw@registry/nginx@sha256:…` still loses
//!      `u:pw`. The form tells a digest from a password; no list of registries is needed.
//!
//!    The `mailto:` and drive-path exceptions hold only when their `:` is the token's one `:`
//!    before its last `@`, so a credential later in the token still goes
//!    (`path=C:\x\y.log,dsn=app:pw@db` is `path=<redacted>@db`, `mailto:u:pw@x` is
//!    `<redacted>@x`).
//!
//! Each byte is scanned a fixed number of times, so the pass is linear in the text's length.
//! It errs toward hiding: a broken URL or an `x:y@` token whose last `@` belongs to later text
//! hides that text too. Slicing happens only at ASCII bytes, so any UTF-8 text is safe.

use std::borrow::Cow;

/// `text` with every credential the rule above finds replaced by `marker`, the host after it
/// kept: `Cow::Borrowed` when nothing is found, so a caller can tell (the audit log does).
pub fn redact_url_userinfo<'a>(text: &'a str, marker: &str) -> Cow<'a, str> {
    match redact_urls(text, marker) {
        Some(urls) => match redact_schemeless(&urls, marker) {
            Some(both) => Cow::Owned(both),
            None => Cow::Owned(urls),
        },
        None => redact_schemeless(text, marker).map_or(Cow::Borrowed(text), Cow::Owned),
    }
}

/// A byte of a scheme after its first letter (RFC 3986).
fn scheme_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')
}

/// A byte that ends a token: ASCII whitespace or control, or a character no URL holds raw that
/// text puts around one (`"`, `<`, `>`, `` ` ``). Unicode whitespace does not end a token, so a
/// password holding one is still found.
fn token_end(c: u8) -> bool {
    c.is_ascii_whitespace() || c.is_ascii_control() || matches!(c, b'"' | b'<' | b'>' | b'`')
}

/// Rules 1 and 2: `None` when no URL in `text` has userinfo.
fn redact_urls(text: &str, marker: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut out = String::new();
    // The end of the text already copied to `out`.
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = text[search..].find("://") {
        let at = search + found;
        let authority = at + 3;
        search = authority;
        // The scheme run looks back over scheme bytes only, which hold no `:` or `/`, so it
        // never crosses an earlier `://`; it is then trimmed to its first letter.
        let mut start = at;
        while start > copied && scheme_byte(b[start - 1]) {
            start -= 1;
        }
        if !b[start..at].iter().any(u8::is_ascii_alphabetic) {
            continue;
        }
        let len = text[authority..]
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(b.len() - authority);
        let end = authority + len;
        let userinfo_end = match b[authority..end].iter().rposition(|&c| c == b'@') {
            Some(last) => authority + last,
            None => match broken_userinfo(b, authority, end) {
                Some(last) => last,
                None => continue,
            },
        };
        out.push_str(&text[copied..authority]);
        out.push_str(marker);
        copied = userinfo_end;
        search = copied;
    }
    (copied > 0).then(|| {
        out.push_str(&text[copied..]);
        out
    })
}

/// Rule 2: for an authority `b[authority..end]` with no `@`, the position of the `@` that ends
/// a userinfo the authority's end cut short, if there is one.
///
/// The scans stay inside the authority, and past it inside the token up to the next `://`,
/// which the next URL's scans start after, so every byte is read once.
fn broken_userinfo(b: &[u8], authority: usize, end: usize) -> Option<usize> {
    // A bracketed host's `:`s are its address's; a port or password comes after the `]`.
    let from = if b.get(authority) == Some(&b'[') {
        authority + b[authority..end].iter().position(|&c| c == b']')?
    } else {
        authority
    };
    let colon = from + b[from..end].iter().position(|&c| c == b':')?;
    if b[colon + 1..end].iter().all(u8::is_ascii_digit) {
        // `host:port`, or `host:` with an empty port: the `@` past it is in a path, query or
        // fragment.
        return None;
    }
    let mut last = None;
    let mut i = end;
    while i < b.len() && !token_end(b[i]) && !b[i..].starts_with(b"://") {
        if b[i] == b'@' {
            last = Some(i);
        }
        i += 1;
    }
    last
}

/// Rule 3: `None` when no token in `text` is a scheme-less `x:y@host`.
fn redact_schemeless(text: &str, marker: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        if token_end(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && !token_end(b[i]) {
            i += 1;
        }
        if let Some((from, last_at)) = schemeless_userinfo(&b[start..i]) {
            out.push_str(&text[copied..start + from]);
            out.push_str(marker);
            copied = start + last_at;
        }
    }
    (copied > 0).then(|| {
        out.push_str(&text[copied..]);
        out
    })
}

/// Rule 3 for one token: where its userinfo starts and ends (its last `@`), if it is
/// `x:y@host`.
fn schemeless_userinfo(token: &[u8]) -> Option<(usize, usize)> {
    let token = without_digest(token);
    let first_at = token.iter().position(|&c| c == b'@')?;
    // A `://` before the first `@` makes the token a URL, which rules 1 and 2 own; one after it
    // belongs to later text (`app:pw@db?next=https://h`) and keeps the token `x:y@host`.
    if token[..first_at].windows(3).any(|w| w == b"://") {
        return None;
    }
    let colon = token[..first_at].iter().position(|&c| c == b':')?;
    // A key name before the user stays: `key=user:pw@host`, `DSN=app:pw@db`.
    let from = token[..colon]
        .iter()
        .rposition(|&c| matches!(c, b'=' | b';' | b',' | b'('))
        .map_or(0, |p| p + 1);
    if colon + 1 == first_at {
        return None;
    }
    let last_at = token.iter().rposition(|&c| c == b'@')?;
    // The two exceptions below hold only for a token whose one `:` before its last `@` is
    // theirs, so a credential later in the token is still found (#1090 review, C1).
    let one_colon = token[..last_at].iter().filter(|&&c| c == b':').count() == 1;
    if one_colon && token[from..colon].eq_ignore_ascii_case(b"mailto") {
        return None;
    }
    // `X:\…\…@` or `X:/…/…@`: a Windows path, with another separator after the drive's (C2),
    // not a one-letter user whose password starts with one.
    if one_colon
        && colon == from + 1
        && token[from].is_ascii_alphabetic()
        && matches!(token[colon + 1], b'\\' | b'/')
        && token[colon + 2..last_at]
            .iter()
            .any(|&c| matches!(c, b'\\' | b'/'))
    {
        return None;
    }
    Some((from, last_at))
}

/// `token` without an image digest that ends it: `@sha256:` and 64 hex digits, or `@sha512:`
/// and 128, at its last `@`, then its end or a byte that is not alphanumeric (a digest at the
/// end of a sentence or a list). The digest's `@` is the reference's own, never a userinfo's.
fn without_digest(token: &[u8]) -> &[u8] {
    let Some(at) = token.iter().rposition(|&c| c == b'@') else {
        return token;
    };
    let rest = &token[at + 1..];
    let hex = if rest.starts_with(b"sha256:") {
        64
    } else if rest.starts_with(b"sha512:") {
        128
    } else {
        return token;
    };
    let digits = &rest[7..];
    let run = digits.iter().take_while(|c| c.is_ascii_hexdigit()).count();
    let tail_ok = digits[run..]
        .first()
        .is_none_or(|c| !c.is_ascii_alphanumeric());
    if run == hex && tail_ok {
        &token[..at]
    } else {
        token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: &str = "<redacted>";

    fn redact(text: &str) -> String {
        redact_url_userinfo(text, M).into_owned()
    }

    #[test]
    fn rfc_userinfo_is_redacted_as_before() {
        // The shapes DIAG-15 and MCP-25 already caught (reviews/p4m-pr966-review-sec.md §1).
        for (text, shown) in [
            (
                "https://user:pw@example.com/e",
                "https://<redacted>@example.com/e",
            ),
            ("HtTpS://U:P@DB", "HtTpS://<redacted>@DB"),
            (
                "redis://:secretpw@cache:6379",
                "redis://<redacted>@cache:6379",
            ),
            (
                "git+ssh://a@b@host:22?x#y",
                "git+ssh://<redacted>@host:22?x#y",
            ),
            ("https://u%3Ap%40ss@db/x", "https://<redacted>@db/x"),
            (
                "https://u:p@[fe80::1%25eth0]:8/x",
                "https://<redacted>@[fe80::1%25eth0]:8/x",
            ),
            (
                "clone https://t@h/a then file:///tmp/x and\thttp://u:p@h2",
                "clone https://<redacted>@h/a then file:///tmp/x and\thttp://<redacted>@h2",
            ),
            (
                "url=\"https://u:p@db\",next=1",
                "url=\"https://<redacted>@db\",next=1",
            ),
            ("https://ü:p@ö.test/ä@b", "https://<redacted>@ö.test/ä@b"),
            ("http://u@", "http://<redacted>@"),
            ("x://@", "x://<redacted>@"),
            (
                "x://@".repeat(3).as_str(),
                "x://<redacted>@".repeat(3).as_str(),
            ),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
    }

    #[test]
    fn a_scheme_glued_to_other_bytes_is_trimmed_to_its_first_letter() {
        // R1: the scheme run starts with `-`, `.`, `+` or a digit.
        for (text, shown) in [
            ("-https://u:p@db", "-https://<redacted>@db"),
            ("1http://u:p@h.test", "1http://<redacted>@h.test"),
            (".https://u:p@db", ".https://<redacted>@db"),
            ("+-.9ws://u:p@db", "+-.9ws://<redacted>@db"),
            ("x=-https://u:p@db/a", "x=-https://<redacted>@db/a"),
            ("1http://x@y", "1http://<redacted>@y"),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
        // No letter in the run: no scheme.
        for text in ["1-://u:p@db", "://x@y", "ö://x@y", "a://"] {
            assert_eq!(redact(text), text, "{text}");
        }
    }

    #[test]
    fn a_password_that_cuts_the_authority_short_is_redacted() {
        // R2: a raw `/`, `?` or `#` in the password ends the RFC authority before its `@`.
        for (text, shown) in [
            (
                "postgres://app:Xy/9+k=@db:5432/app",
                "postgres://<redacted>@db:5432/app",
            ),
            (
                "s3://AKIAEXAMPLE:abc/def+ghi@bucket/key",
                "s3://<redacted>@bucket/key",
            ),
            ("https://u:p?w@db/x", "https://<redacted>@db/x"),
            ("https://u:p#w@db/x", "https://<redacted>@db/x"),
            ("https://u:12a/b@db", "https://<redacted>@db"),
            // The password's `@` is its last one in the token.
            ("https://u:p/w@x@db/a", "https://<redacted>@db/a"),
            // A bracketed host with a password after its `]`.
            ("https://[::1]:p/w@db", "https://<redacted>@db"),
            // R3: Unicode whitespace inside the password.
            ("https://u:p\u{a0}@db", "https://<redacted>@db"),
            ("https://u:p\u{3000}w@db", "https://<redacted>@db"),
            // Quoted and followed by another field.
            (
                "Db { url: \"pg://a:b/c@h\" }",
                "Db { url: \"pg://<redacted>@h\" }",
            ),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
        // An `@` past the authority that is no userinfo: a port, a host with no `:`, a
        // bracketed host with no port, an `@` past whitespace, a quote or the next URL.
        for text in [
            "http://h:8080/a@b",
            "http://h:/a@b",
            "http://h:8080?x=u@y",
            "https://x.test/@me",
            "https://example.com/a@b",
            "https://example.com#jo@h",
            "https://example.com/?to=jo@example.org",
            "http://[::1]/a@b",
            "http://[::1]:80/a@b",
            "https://h:abc/x jo@example.org",
            "https://h:abc/x\"jo@example.org",
            "https://h:abc/x,b=http://h@",
        ] {
            assert_eq!(
                redact(text).as_str(),
                text.replace("http://h@", "http://<redacted>@"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_schemeless_user_and_password_is_redacted() {
        // R4: `x:y@host` with no `://`.
        for (text, shown) in [
            (
                "app:pw@tcp(127.0.0.1:3306)/db",
                "<redacted>@tcp(127.0.0.1:3306)/db",
            ),
            ("user:pw@db", "<redacted>@db"),
            ("smtp:u:p@mail", "<redacted>@mail"),
            (":secretpw@cache", "<redacted>@cache"),
            ("dsn app:p@ss@db next", "dsn <redacted>@db next"),
            ("dsn=\"app:Xy/9+k=@db\"", "dsn=\"<redacted>@db\""),
            ("user:p\u{a0}w@db", "<redacted>@db"),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
        for text in [
            "user@host:path",
            "git@example.com:org/repo",
            "user:@host",
            "mailto:jo@example.com",
            "MailTo:jo@example.com",
            "12:30:05 jo@example.com",
            "a::b",
            "jo@example.com",
            "",
        ] {
            assert_eq!(redact(text), text, "{text}");
        }
    }

    #[test]
    fn a_url_after_a_schemeless_password_does_not_keep_it() {
        // reviews/p4m-pr1033-review.md C2: a `://` after the token's first `@` is later text,
        // so the DSN before it is still `x:y@host`, and the URL after the `@` is kept.
        for (text, shown) in [
            ("app:pw@db?next=https://h", "<redacted>@db?next=https://h"),
            ("u:p@h,https://x", "<redacted>@h,https://x"),
            (
                "DSN=app:pw@db;CB=https://cb.test/x",
                "DSN=<redacted>@db;CB=https://cb.test/x",
            ),
        ] {
            assert_eq!(redact(text), shown, "{text}");
            assert!(
                !redact(text).contains("pw") && !redact(text).contains("u:p"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_schemeless_rule_keeps_paths_key_names_and_digests() {
        // DIAG-18 (reviews/p4m-pr1033-review.md N3): the three shapes rule 3 used to hide.
        let digest = "a".repeat(64);
        let image = format!("pulled nginx:1.25@sha256:{digest}");
        assert_eq!(redact(&image), image);
        let long = format!("x:y@sha512:{}", "0f".repeat(64));
        assert_eq!(redact(&long), long);
        // The price of reading a digest by its form: a "host" named `sha256` with a 64-hex-digit
        // "port" is kept (the Built text says so).
        let lookalike = format!("u:pw@sha256:{digest}");
        assert_eq!(redact(&lookalike), lookalike);
        for text in [
            r"open D:\game\ui\button@2x.png failed",
            "open C:/game/ui/button@2x.png failed",
            r"path=E:\x\y@z",
            r"node_modules\@types",
            // A one-letter user whose password has a second separator reads as a drive path and
            // is kept: the price of the exception (the Built text says so).
            "u:/p/w@db",
        ] {
            assert_eq!(redact(text), text, "{text}");
        }
        // The #1090 review's C1 to C3: one separator is no path, and a credential later in a
        // token with a drive path or a `mailto:` still goes.
        for (text, shown) in [
            ("u:/pw@db", "<redacted>@db"),
            (r"u:\pw@db", "<redacted>@db"),
            ("a:/secret@host", "<redacted>@host"),
            (r"x:\pass@h", "<redacted>@h"),
            (r"path=E:\x@y", "path=<redacted>@y"),
            (r"path=C:\x\y.log,dsn=app:secret@db", "path=<redacted>@db"),
            ("C:/logs/a.txt,u:secret@db", "<redacted>@db"),
            (r"D:\ui\b@2x.png,u:secret@db", "<redacted>@db"),
            ("href=mailto:jo@x;db=u:secret@h", "href=<redacted>@h"),
            ("a=mailto:x,dsn=u:secret@db", "a=<redacted>@db"),
            ("href=mailto:u:secret@x", "href=<redacted>@x"),
            ("mailto:u:pw@x", "<redacted>@x"),
        ] {
            assert_eq!(redact(text), shown, "{text}");
            assert!(
                !redact(text).contains("secret") && !redact(text).contains("pw"),
                "{text}"
            );
        }
        for (text, shown) in [
            ("key=user:pw@host", "key=<redacted>@host"),
            ("a=1;key=user:pw@host", "a=1;key=<redacted>@host"),
            ("Db(user:pw@h)", "Db(<redacted>@h)"),
            ("x,user:pw@h", "x,<redacted>@h"),
            ("key=:pw@cache", "key=<redacted>@cache"),
            ("href=mailto:jo@example.com", "href=mailto:jo@example.com"),
            // A drive letter only counts right after the key name: these are users.
            ("ab:/pw@db", "<redacted>@db"),
            ("u:pw/x@db", "<redacted>@db"),
            ("1:/pw@db", "<redacted>@db"),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
        // A digest's `@` is never the userinfo's: credentials before an earlier `@` still go.
        let pull = format!("u:pw@registry.test/nginx@sha256:{digest}");
        assert_eq!(
            redact(&pull),
            format!("<redacted>@registry.test/nginx@sha256:{digest}")
        );
        assert_eq!(redact(&format!("{image}, done")), format!("{image}, done"));
        // Not a digest: the wrong length, a non-hex or alphanumeric tail, another algorithm.
        for tail in [
            format!("sha256:{}", "a".repeat(63)),
            format!("sha256:{}", "a".repeat(65)),
            format!("sha256:{digest}g"),
            format!("sha256:{digest}x1"),
            format!("sha384:{digest}"),
            "sha256:".to_owned(),
        ] {
            let text = format!("u:pw@{tail}");
            assert_eq!(redact(&text), format!("<redacted>@{tail}"), "{text}");
        }
    }

    #[test]
    fn every_diag16_shape_is_still_redacted() {
        // The DIAG-16 probes rule 3 owns, each still losing its password (DIAG-18's Done when).
        for (text, shown) in [
            (
                "app:pw@tcp(127.0.0.1:3306)/db",
                "<redacted>@tcp(127.0.0.1:3306)/db",
            ),
            ("user:pw@db", "<redacted>@db"),
            (":pw@cache", "<redacted>@cache"),
            ("app:pw@db?next=https://h", "<redacted>@db?next=https://h"),
            ("DSN=app:pw@db;Server=x", "DSN=<redacted>@db;Server=x"),
            ("dsn=\"app:Xy/9+k=@db\"", "dsn=\"<redacted>@db\""),
            ("smtp:u:p@mail", "<redacted>@mail"),
        ] {
            assert_eq!(redact(text), shown, "{text}");
            assert!(!redact(text).contains("pw"), "{text}");
        }
    }

    #[test]
    fn nothing_found_borrows_the_text() {
        for text in ["", "plain", "https://example.com/a@b", "user@host:path"] {
            assert!(
                matches!(redact_url_userinfo(text, M), Cow::Borrowed(_)),
                "{text}"
            );
        }
        for text in ["https://u@h", "-https://u@h", "https://u:p/q@h", "u:p@h"] {
            assert!(
                matches!(redact_url_userinfo(text, M), Cow::Owned(_)),
                "{text}"
            );
        }
        assert_eq!(redact_url_userinfo("u:p@h", "REDACTED"), "REDACTED@h");
    }

    #[test]
    fn the_pass_is_linear() {
        // Shapes that would make a scan that rereads text quadratic, each about 8 MiB: many
        // `://` with no `@`, long schemes, an authority with no end, a token with no end, and
        // the review's slowest shape (`x://u@`, N1). A pass that rescans would not finish in
        // the test's time.
        let mib = if cfg!(miri) { 64 } else { 8 << 20 };
        let values = [
            "a://".repeat(mib / 4),
            format!("{}://", "a".repeat(mib / 4)).repeat(4),
            format!("{}://", "-".repeat(mib / 4)).repeat(4),
            format!("a://{}", "b:".repeat(mib / 2)),
            format!("a://{}@", ":".repeat(mib / 4)).repeat(4),
            "x://u@".repeat(mib / 6),
            "x://h:a/".repeat(mib / 8),
            format!("{}@", "x://h:a/".repeat(mib / 8)),
            "a:b@".repeat(mib / 4),
            "a:".repeat(mib / 2),
            format!("a:{}", "@".repeat(mib)),
            "a://b://".repeat(mib / 8),
            ":/".repeat(mib / 2),
            // DIAG-18: key names and digest look-alikes.
            "=a:b@".repeat(mib / 5),
            format!("a:b@sha256:{}", "a".repeat(mib)),
            "a:b@sha256:".repeat(mib / 11),
        ];
        for value in values {
            let out = redact_url_userinfo(&value, M);
            assert!(out.len() <= value.len() * 3, "{}", value.len());
        }
    }
}
