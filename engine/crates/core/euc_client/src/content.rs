//! Where a game's content is, run from cargo or from its package.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_pipeline::{ContentSource, PACKAGE_FILE};
use euc_io::package::PackageDigest;

/// A game's content source: the path in the environment variable `env` when it is set (a
/// package file, a folder holding the cook's `content.mpak`, or a content folder); else what a
/// package keeps beside the executable ([`packaged_content`]); else the folder `dev`, the
/// crate's own `content/` when the game runs from cargo.
///
/// A browser build (wasm32) has no files or environment: its source is the cook's package beside
/// the page, `content.mpak`, a URL relative to the page, which [`crate::run`] fetches whole before
/// the game starts (IO-16). `xtask web --content` puts it there. A web release names its
/// content-hashed package in the page's `<meta name="euc-content">` instead (PKG-24).
pub fn content_source(env: &str, dev: impl Into<PathBuf>) -> ContentSource {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (env, dev.into());
        ContentSource::Package(page_package(crate::web::page_content_url()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    content_source_from(|name| std::env::var_os(name), env, dev)
}

/// The package URL a browser build fetches: the one its page names, else `content.mpak` beside
/// the page.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn page_package(named: Option<String>) -> PathBuf {
    named
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
        .map_or_else(|| PathBuf::from(PACKAGE_FILE), PathBuf::from)
}

/// One entry of a web page's ordered package list (`<meta name="euc-content-variants">`,
/// APIPE-50 C8): a package URL and the WebGPU features an adapter needs to load it as cooked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentVariant {
    pub url: String,
    pub requires: Vec<String>,
}

/// The texture-compression features a page checks. An entry naming another feature is
/// skipped, so a list a newer release wrote (`texture-compression-astc` first, say) still
/// picks among the entries this client knows.
pub const KNOWN_CONTENT_FEATURES: [&str; 3] = [
    "texture-compression-bc",
    "texture-compression-etc2",
    "texture-compression-astc",
];

/// The package list in a page's `euc-content-variants` meta: entries separated by `;`, each a
/// URL then its features separated by spaces. Empty entries are dropped.
pub fn parse_content_variants(text: &str) -> Vec<ContentVariant> {
    text.split(';')
        .filter_map(|entry| {
            let mut words = entry.split_whitespace();
            let url = words.next()?.to_string();
            Some(ContentVariant {
                url,
                requires: words.map(str::to_string).collect(),
            })
        })
        .collect()
}

/// The first entry whose features the adapter has (`has`), skipping any that names a feature
/// this client does not know; `None` when none fits.
pub fn pick_content_variant(
    variants: &[ContentVariant],
    has: impl Fn(&str) -> bool,
) -> Option<&ContentVariant> {
    variants.iter().find(|v| {
        v.requires
            .iter()
            .all(|f| KNOWN_CONTENT_FEATURES.contains(&f.as_str()) && has(f))
    })
}

/// The `<meta name>` under which a web release pins each package the page names (IO-24):
/// `euc_package::web::CONTENT_DIGESTS_META`, the same literal.
pub const CONTENT_DIGESTS_META: &str = "euc-content-digests";

/// The pins in a page's `euc-content-digests` meta (IO-24): entries separated by `;`, each a
/// package URL, as the page names it, then its digest (64 lowercase hex digits), separated by
/// spaces. Empty entries are dropped. A malformed meta is an error, never ignored: a digest that
/// does not read, an entry without one or with more than one, and one URL given two different
/// digests. One URL listed twice with the same digest is fine (a page lists its BC package
/// twice, as a variant and as the fallback).
pub fn parse_content_digests(text: &str) -> Result<BTreeMap<String, PackageDigest>, String> {
    let mut out = BTreeMap::new();
    for entry in text.split(';') {
        let mut words = entry.split_whitespace();
        let Some(url) = words.next() else {
            continue;
        };
        let (Some(hex), None) = (words.next(), words.next()) else {
            return Err(format!(
                "the page's {CONTENT_DIGESTS_META} meta is malformed: the entry {:?} is not a package URL and its digest",
                entry.trim()
            ));
        };
        let digest = PackageDigest::from_hex(hex).map_err(|_| {
            format!(
                "the page's {CONTENT_DIGESTS_META} meta is malformed: {url} has the digest {hex:?}, not 64 lowercase hex digits"
            )
        })?;
        match out.insert(url.to_string(), digest) {
            Some(before) if before != digest => {
                return Err(format!(
                    "the page's {CONTENT_DIGESTS_META} meta is malformed: it pins {url} twice, to {before} and to {digest}"
                ));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The pin for the package at `url` (IO-24): `None` when the page has no
/// `euc-content-digests` meta (`digests` is `None`), an error when it has one without `url`,
/// else the digest it gives. `url` is matched as the exact string the page names, trimmed.
pub fn content_pin(
    digests: Option<&BTreeMap<String, PackageDigest>>,
    url: &str,
) -> Result<Option<PackageDigest>, String> {
    let Some(digests) = digests else {
        return Ok(None);
    };
    let url = url.trim();
    digests
        .get(url)
        .copied()
        .map(Some)
        .ok_or_else(|| format!("the page pins its packages but not {url}"))
}

/// The content source for a package fetched whole into `bytes` (IO-16), checked against `pin`
/// first (IO-24): a pinned package is opened on the same immutable bytes, which `Content` then
/// mounts, and refused when it is another package ([`euc_io::IoError::WrongPackage`]) or has no
/// block hash table. Without a pin the bytes are returned unchecked, as before.
pub fn pinned_memory(
    url: &str,
    bytes: Arc<[u8]>,
    pin: Option<PackageDigest>,
) -> Result<ContentSource, String> {
    if let Some(pin) = pin {
        let reader =
            euc_io::PackageReader::from_shared(url, Arc::clone(&bytes), euc_io::VerifyMode::Never)
                .map_err(|e| format!("{url}: {e}"))?;
        reader.check_pin(&pin).map_err(|e| e.to_string())?;
    }
    Ok(ContentSource::Memory(bytes))
}

/// The console line a pinned package logs once it is checked (IO-24).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn pinned_line(pin: &PackageDigest, build_id: u128) -> String {
    format!(
        "euc: content pinned {} (build {build_id:032x})",
        &pin.to_hex()[..16]
    )
}

/// [`content_source`], with the environment read through `lookup`, so a test can give the
/// variable without writing the process environment.
pub fn content_source_from(
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
    env: &str,
    dev: impl Into<PathBuf>,
) -> ContentSource {
    if let Some(path) = lookup(env) {
        return ContentSource::at(PathBuf::from(path));
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| packaged_content(&exe))
        .unwrap_or_else(|| ContentSource::Folder(dev.into()))
}

/// The content a package keeps beside `exe`, where `euc_package` lays it out: `<exe dir>/content`
/// on Windows and Linux, or `Contents/Resources/content` in a macOS app bundle. That is the
/// cook's `content.mpak` when the folder holds one, else the folder itself, for a game that
/// ships its source files.
pub fn packaged_content(exe: &Path) -> Option<ContentSource> {
    let dir = exe.parent()?;
    [dir.join("content"), dir.join("../Resources/content")]
        .into_iter()
        .find_map(|folder| {
            let package = folder.join(PACKAGE_FILE);
            if package.is_file() {
                Some(ContentSource::Package(package))
            } else {
                folder.is_dir().then_some(ContentSource::Folder(folder))
            }
        })
}

/// The range and the file's length (when the server gives it) of a `Content-Range` header:
/// `bytes 0-4095/1048576` is `(0..4096, Some(1048576))`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn parse_content_range(value: &str) -> Option<(std::ops::Range<u64>, Option<u64>)> {
    let (range, len) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let (first, last): (u64, u64) = (first.parse().ok()?, last.parse().ok()?);
    let len = match len {
        "*" => None,
        len => Some(len.parse().ok()?),
    };
    (first <= last).then_some((first..last.checked_add(1)?, len))
}

/// Checks a 206's `Content-Range` against what was asked (IO-17, IO-24) and returns the file's
/// length it gives. The range must be `asked`; and once a length is known (`expected_len`, the
/// tables' answer), every later answer must give the same one, or the server is serving another
/// build under the same URL.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn check_range_answer(
    url: &str,
    asked: &std::ops::Range<u64>,
    content_range: &str,
    expected_len: Option<u64>,
) -> Result<Option<u64>, String> {
    let (answered, len) = parse_content_range(content_range).ok_or_else(|| {
        format!("the content package {url} bytes {asked:?}: the server answered with Content-Range {content_range:?}")
    })?;
    if answered != *asked {
        return Err(format!(
            "the content package {url}: bytes {asked:?} were asked for and {answered:?} came back"
        ));
    }
    if let Some(before) = expected_len
        && len != Some(before)
    {
        let now = len.map_or_else(|| "not given".to_string(), |len| len.to_string());
        return Err(format!(
            "`{url}` changed under its URL (its length was {before}, now {now}): the server is serving another build"
        ));
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_keeps_its_content_beside_the_program_or_in_the_bundle() {
        let root = std::env::temp_dir().join(format!("euc_client_content_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // The cook's package beside the program.
        let flat = root.join("flat");
        std::fs::create_dir_all(flat.join("content/notices")).unwrap();
        std::fs::write(flat.join("content").join(PACKAGE_FILE), b"mpak").unwrap();
        assert_eq!(
            packaged_content(&flat.join("game")),
            Some(ContentSource::Package(
                flat.join("content").join(PACKAGE_FILE)
            ))
        );
        // A macOS bundle keeps it in Contents/Resources beside Contents/MacOS; this one ships
        // its source files.
        let bundle = root.join("Game.app/Contents");
        std::fs::create_dir_all(bundle.join("MacOS")).unwrap();
        std::fs::create_dir_all(bundle.join("Resources/content/scenes")).unwrap();
        let found = packaged_content(&bundle.join("MacOS/game")).unwrap();
        assert!(!found.is_package());
        assert!(
            found.path().join("scenes").is_dir(),
            "{}",
            found.path().display()
        );
        // A program with nothing beside it has no packaged content.
        std::fs::create_dir_all(root.join("bare")).unwrap();
        assert_eq!(packaged_content(&root.join("bare/game")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// APIPE-50 C8: the page takes the first package whose features the adapter has, skips an
    /// entry naming a feature it does not know, and falls back to the entry needing none.
    #[test]
    fn the_page_picks_the_first_package_the_adapter_can_load() {
        let list = parse_content_variants(
            "c.1.mpak texture-compression-bc; e.2.mpak texture-compression-etc2 ;; c.1.mpak",
        );
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].url, "e.2.mpak");
        assert_eq!(list[1].requires, ["texture-compression-etc2"]);
        assert!(list[2].requires.is_empty());
        let pick = |features: &[&str]| {
            pick_content_variant(&list, |f| features.contains(&f)).map(|v| v.url.clone())
        };
        assert_eq!(
            pick(&["texture-compression-bc"]).as_deref(),
            Some("c.1.mpak")
        );
        assert_eq!(
            pick(&["texture-compression-bc", "texture-compression-etc2"]).as_deref(),
            Some("c.1.mpak"),
            "BC first where both are there"
        );
        assert_eq!(
            pick(&["texture-compression-etc2"]).as_deref(),
            Some("e.2.mpak")
        );
        assert_eq!(
            pick(&[]).as_deref(),
            Some("c.1.mpak"),
            "the CPU-decode fallback"
        );
        // A feature the page does not know is skipped, even when the adapter claims it.
        let list = parse_content_variants(
            "x.mpak texture-compression-new; a.mpak texture-compression-astc; c.mpak",
        );
        let pick = |features: &[&str]| {
            pick_content_variant(&list, |f| features.contains(&f)).map(|v| v.url.clone())
        };
        assert_eq!(
            pick(&["texture-compression-new", "texture-compression-astc"]).as_deref(),
            Some("a.mpak")
        );
        assert_eq!(
            pick(&["texture-compression-new"]).as_deref(),
            Some("c.mpak")
        );
        assert_eq!(
            pick_content_variant(&parse_content_variants(""), |_| true),
            None
        );
    }

    #[test]
    fn the_page_names_the_package_or_it_is_content_mpak() {
        let named = "content.0123456789abcdef.mpak";
        assert_eq!(
            page_package(Some(format!(" {named}\n"))),
            PathBuf::from(named)
        );
        assert_eq!(page_package(None), PathBuf::from(PACKAGE_FILE));
        assert_eq!(page_package(Some("  ".into())), PathBuf::from(PACKAGE_FILE));
    }

    #[test]
    fn the_variable_wins_and_cargo_runs_read_the_crate() {
        let dev = PathBuf::from("/nowhere/content");
        assert_eq!(
            content_source("EUC_CLIENT_TEST_UNSET_CONTENT", dev.clone()),
            ContentSource::Folder(dev.clone())
        );
        let lookup = |name: &str| (name == "EUC_CLIENT_TEST_CONTENT").then(|| "/elsewhere".into());
        assert_eq!(
            content_source_from(lookup, "EUC_CLIENT_TEST_CONTENT", dev),
            ContentSource::Folder(PathBuf::from("/elsewhere"))
        );
    }

    /// IO-17: a browser checks the range a server answered is the one it asked for.
    #[test]
    fn a_content_range_gives_the_range_and_the_length() {
        assert_eq!(
            parse_content_range("bytes 0-4095/1048576"),
            Some((0..4096, Some(1_048_576)))
        );
        assert_eq!(parse_content_range("bytes 5-5/*"), Some((5..6, None)));
        for bad in [
            "",
            "bytes */10",
            "bytes 9-2/10",
            "items 0-1/2",
            "bytes 0-1",
            "bytes a-b/2",
        ] {
            assert_eq!(parse_content_range(bad), None, "{bad}");
        }
    }

    /// A package with leaves, as a `web-client` cook writes it, of build `build`.
    fn package(build: u128, leaves: bool) -> Arc<[u8]> {
        let mut writer = euc_io::PackageWriter::new(build, 0);
        writer.set_block_leaves(leaves);
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path("a.bin"),
                type_name: "euc.data".into(),
                path: Some("a.bin".into()),
                locality: 0,
                levels: vec![vec![build as u8; 5000]],
            })
            .unwrap();
        writer.finish().unwrap().into()
    }

    fn digest_of(bytes: &Arc<[u8]>) -> PackageDigest {
        euc_io::PackageReader::from_shared("p", Arc::clone(bytes), euc_io::VerifyMode::Never)
            .unwrap()
            .digest()
            .unwrap()
    }

    /// IO-24: the page's pins read, and a malformed meta is an error.
    #[test]
    fn the_pages_digests_read_and_a_malformed_meta_is_refused() {
        let a = "0123456789abcdef".repeat(4);
        let b = "fedcba9876543210".repeat(4);
        let pins =
            parse_content_digests(&format!(" c.1.mpak {a}; e.2.mpak {b} ;; c.1.mpak {a}")).unwrap();
        assert_eq!(pins.len(), 2);
        assert_eq!(pins["c.1.mpak"].to_hex(), a);
        assert_eq!(pins["e.2.mpak"].to_hex(), b);
        assert!(parse_content_digests("").unwrap().is_empty());
        for (bad, says) in [
            (format!("c.mpak {}", &a[..63]), "not 64 lowercase hex"),
            (
                format!("c.mpak {}", a.to_uppercase()),
                "not 64 lowercase hex",
            ),
            (format!("c.mpak {}x", &a[..63]), "not 64 lowercase hex"),
            ("c.mpak".to_string(), "not a package URL and its digest"),
            (
                format!("c.mpak {a}; e.mpak"),
                "not a package URL and its digest",
            ),
            (
                format!("c.mpak {a} {b}"),
                "not a package URL and its digest",
            ),
            (format!("c.mpak {a}; c.mpak {b}"), "pins c.mpak twice"),
        ] {
            let err = parse_content_digests(&bad).unwrap_err();
            assert!(err.contains(says), "{bad}: {err}");
        }
    }

    /// IO-24: without the meta nothing is pinned; with it, a URL it leaves out is an error, not
    /// an unpinned load.
    #[test]
    fn a_page_that_pins_must_pin_the_package_it_loads() {
        let a = "0123456789abcdef".repeat(4);
        let pins = parse_content_digests(&format!("c.1.mpak {a}")).unwrap();
        assert_eq!(content_pin(None, "c.1.mpak"), Ok(None));
        assert_eq!(
            content_pin(Some(&pins), " c.1.mpak\n")
                .unwrap()
                .unwrap()
                .to_hex(),
            a
        );
        let err = content_pin(Some(&pins), "content.mpak").unwrap_err();
        assert_eq!(err, "the page pins its packages but not content.mpak");
        let none = BTreeMap::new();
        assert!(content_pin(Some(&none), "c.1.mpak").is_err());
    }

    /// IO-24: a package fetched whole mounts only when it is the pinned one; without a pin it
    /// mounts as before.
    #[test]
    fn a_whole_package_mounts_only_when_it_is_the_pinned_one() {
        let v1 = package(1, true);
        let v2 = package(2, true);
        let pin = digest_of(&v2);
        assert_eq!(
            pinned_memory("c.mpak", Arc::clone(&v2), Some(pin)),
            Ok(ContentSource::Memory(Arc::clone(&v2)))
        );
        let err = pinned_memory("c.mpak", Arc::clone(&v1), Some(pin)).unwrap_err();
        assert!(
            err.contains("is not the package this build expects")
                && err.contains(&pin.to_hex())
                && err.contains(&digest_of(&v1).to_hex())
                && err.contains(&format!("{:032x}", 1)),
            "{err}"
        );
        let plain = package(2, false);
        let err = pinned_memory("c.mpak", Arc::clone(&plain), Some(pin)).unwrap_err();
        assert!(err.contains("cannot be pinned: re-cook it"), "{err}");
        let err = pinned_memory("c.mpak", vec![0u8; 16].into(), Some(pin)).unwrap_err();
        assert!(err.starts_with("c.mpak: "), "{err}");
        // Unpinned, any package is handed on as before.
        assert_eq!(
            pinned_memory("c.mpak", Arc::clone(&v1), None),
            Ok(ContentSource::Memory(v1))
        );
        assert_eq!(
            pinned_line(&pin, 2),
            format!(
                "euc: content pinned {} (build {:032x})",
                &pin.to_hex()[..16],
                2
            )
        );
    }

    /// IO-24: every 206 after the first must give the same length, and the range asked for.
    #[test]
    fn a_range_answer_must_keep_the_length_and_the_range() {
        let asked = 0..4096;
        assert_eq!(
            check_range_answer("c.mpak", &asked, "bytes 0-4095/90000", None),
            Ok(Some(90_000))
        );
        assert_eq!(
            check_range_answer("c.mpak", &asked, "bytes 0-4095/90000", Some(90_000)),
            Ok(Some(90_000))
        );
        assert_eq!(
            check_range_answer("c.mpak", &asked, "bytes 0-4095/*", None),
            Ok(None)
        );
        let err =
            check_range_answer("c.mpak", &asked, "bytes 0-4095/90001", Some(90_000)).unwrap_err();
        assert_eq!(
            err,
            "`c.mpak` changed under its URL (its length was 90000, now 90001): the server is serving another build"
        );
        let err = check_range_answer("c.mpak", &asked, "bytes 0-4095/*", Some(90_000)).unwrap_err();
        assert!(err.contains("its length was 90000, now not given"), "{err}");
        let err = check_range_answer("c.mpak", &asked, "bytes 4096-8191/90000", Some(90_000))
            .unwrap_err();
        assert!(
            err.contains("were asked for and 4096..8192 came back"),
            "{err}"
        );
        let err = check_range_answer("c.mpak", &asked, "", None).unwrap_err();
        assert!(err.contains("answered with Content-Range"), "{err}");
    }
}
