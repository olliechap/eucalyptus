//! Where a game's content is, run from cargo or from its package.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_pipeline::{ContentSource, PACKAGE_FILE};
use euc_io::package::PackageDigest;
use euc_io::VerifyingKey;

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
/// first (IO-24), then as signed with `key` (IO-37), on the same immutable bytes `Content` then
/// mounts. It is refused when it is another package than the pinned one
/// ([`euc_io::IoError::WrongPackage`]), has no block hash table, or is not signed with the key
/// ([`euc_io::IoError::Untrusted`]). Without a pin and a key the bytes are returned unchecked.
pub fn pinned_memory(
    url: &str,
    bytes: Arc<[u8]>,
    pin: Option<PackageDigest>,
    key: Option<&VerifyingKey>,
) -> Result<ContentSource, String> {
    if pin.is_some() || key.is_some() {
        let reader =
            euc_io::PackageReader::from_shared(url, Arc::clone(&bytes), euc_io::VerifyMode::Never)
                .map_err(|e| format!("{url}: {e}"))?;
        if let Some(pin) = pin {
            reader.check_pin(&pin).map_err(|e| e.to_string())?;
        }
        if let Some(key) = key {
            euc_io::Vfs::new()
                .mount_verified(
                    euc_io::PackageMount::new(reader),
                    key,
                    euc_io::priority::BASE,
                )
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(ContentSource::Memory(bytes))
}

/// The console line of a package whose signature was checked (IO-37), read by the browser smoke.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn signed_line(key: &VerifyingKey, build_id: u128) -> String {
    format!(
        "euc: content signed by {} (build {build_id:032x})",
        key.id()
    )
}

/// The console line of a build without a content key (IO-37).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) const NO_CONTENT_KEY: &str =
    "euc: content signature not checked: this build carries no content key";

/// The key a game's content package must be signed with, compiled into the game by the tool that
/// signs the package (IO-37): [`content_key!`](crate::content_key) takes it for
/// [`ClientDesc::content_key`](crate::ClientDesc::content_key).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentKey(&'static str);

impl ContentKey {
    /// The key in the build variable's `value`; `None` when the variable was not set.
    ///
    /// # Panics
    ///
    /// When the value is malformed. [`content_key!`](crate::content_key) calls this in a `const`,
    /// so there it is a compile error.
    pub const fn from_build(value: Option<&'static str>) -> Option<Self> {
        match value {
            None => None,
            Some(value) if euc_package::content_key::content_key_well_formed(value) => {
                Some(Self(value))
            }
            Some(_) => panic!(
                "EUC_CONTENT_KEY is malformed: `euc-package content-key --key <file>` prints its value"
            ),
        }
    }

    /// The key itself. One that is not a valid ed25519 key is an error, which stops the game from
    /// starting: never "no key". The text is read through `black_box`, so it stays whole in the
    /// program, where packaging looks for it.
    pub fn verifying_key(&self) -> Result<VerifyingKey, String> {
        euc_package::parse_content_key(std::hint::black_box(self.0)).map_err(|e| e.to_string())
    }
}

/// The content key this build carries, for [`ClientDesc::content_key`]: from the build variable
/// `EUC_CONTENT_KEY`, which `euc-package package` and `xtask web --key` set to the key they sign
/// the content with (IO-37). `None` when it is not set, so a run from cargo loads its content
/// folder; a malformed value fails the build.
///
/// ```
/// let mut desc = euc_client::ClientDesc::new("My Game", "my-game");
/// desc.content_key = euc_client::content_key!();
/// ```
///
/// [`ClientDesc::content_key`]: crate::ClientDesc::content_key
#[macro_export]
macro_rules! content_key {
    () => {{
        const KEY: ::core::option::Option<$crate::ContentKey> =
            $crate::ContentKey::from_build(::core::option_env!("EUC_CONTENT_KEY"));
        KEY
    }};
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
            pinned_memory("c.mpak", Arc::clone(&v2), Some(pin), None),
            Ok(ContentSource::Memory(Arc::clone(&v2)))
        );
        let err = pinned_memory("c.mpak", Arc::clone(&v1), Some(pin), None).unwrap_err();
        assert!(
            err.contains("is not the package this build expects")
                && err.contains(&pin.to_hex())
                && err.contains(&digest_of(&v1).to_hex())
                && err.contains(&format!("{:032x}", 1)),
            "{err}"
        );
        let plain = package(2, false);
        let err = pinned_memory("c.mpak", Arc::clone(&plain), Some(pin), None).unwrap_err();
        assert!(err.contains("cannot be pinned: re-cook it"), "{err}");
        let err = pinned_memory("c.mpak", vec![0u8; 16].into(), Some(pin), None).unwrap_err();
        assert!(err.starts_with("c.mpak: "), "{err}");
        // Unpinned, any package is handed on as before.
        assert_eq!(
            pinned_memory("c.mpak", Arc::clone(&v1), None, None),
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

    /// A key made for one test, the seed `byte` 32 times; never a real one.
    struct TestKey(ed25519_dalek::SigningKey);

    impl euc_io::PackageSigner for TestKey {
        fn public_key(&self) -> [u8; 32] {
            self.0.verifying_key().to_bytes()
        }

        fn sign(&self, message: &[u8]) -> [u8; 64] {
            ed25519_dalek::Signer::sign(&self.0, message).to_bytes()
        }
    }

    impl TestKey {
        fn new(byte: u8) -> Self {
            Self(ed25519_dalek::SigningKey::from_bytes(&[byte; 32]))
        }

        fn verifying(&self) -> VerifyingKey {
            VerifyingKey::from_bytes(self.0.verifying_key().to_bytes()).unwrap()
        }

        fn public(&self) -> euc_package::PublicKey {
            let bytes = self.0.verifying_key().to_bytes();
            euc_package::PublicKey::from_bytes(euc_package::KeyKind::Dev, bytes).unwrap()
        }

        fn value(&self) -> &'static str {
            euc_package::content_key_value(&self.public()).leak()
        }

        fn signed(&self, bytes: &Arc<[u8]>) -> Arc<[u8]> {
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("euc_client_signed_{}_{n}.mpak", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            euc_io::sign_package(&path, self).unwrap();
            let signed = std::fs::read(&path).unwrap().into();
            let _ = std::fs::remove_file(&path);
            signed
        }
    }

    /// IO-37: the build's key reads as packaging wrote it, no variable is no key, and a value
    /// that is no key is an error, never "no key".
    #[test]
    fn a_content_key_reads_or_is_an_error() {
        assert_eq!(ContentKey::from_build(None), None);
        let key = TestKey::new(1);
        let read = ContentKey::from_build(Some(key.value())).unwrap();
        assert_eq!(read.verifying_key().unwrap(), key.verifying());
        // Well formed, but no point on the curve.
        let not_a_point = (0u8..=255)
            .find(|byte| VerifyingKey::from_bytes([*byte; 32]).is_err())
            .unwrap();
        let bad = format!(
            "{}{}",
            euc_package::CONTENT_KEY_PREFIX,
            format!("{not_a_point:02x}").repeat(32)
        );
        let bad = ContentKey::from_build(Some(bad.leak())).unwrap();
        let err = bad.verifying_key().unwrap_err();
        assert!(err.contains("not an ed25519 public key"), "{err}");
        // A malformed value stops the build; here it panics.
        for bad in ["", "yes", &key.value()[1..], &key.value()[..79]] {
            let bad: &'static str = bad.to_string().leak();
            assert!(
                std::panic::catch_unwind(|| ContentKey::from_build(Some(bad))).is_err(),
                "{bad:?}"
            );
        }
        // This crate's tests are built without the variable.
        assert_eq!(crate::content_key!(), None);
    }

    /// The macro needs its variable's name as a literal, so this holds it to packaging's.
    #[test]
    fn the_key_variable_is_packagings() {
        let source = include_str!("content.rs");
        let taken = format!("option_env!(\"{}\")", euc_package::CONTENT_KEY_ENV);
        assert_eq!(source.matches(&taken).count(), 1);
        assert_eq!(source.matches(concat!("option_env", "!(")).count(), 2);
        assert!(source.contains(&format!("\"{} is malformed", euc_package::CONTENT_KEY_ENV)));
    }

    /// IO-37: a package fetched whole is the pinned one and signed with the key; each is checked
    /// by itself, the pin first.
    #[test]
    fn pinned_memory_wants_the_pin_and_the_signature() {
        let (key, other) = (TestKey::new(2), TestKey::new(3));
        let trusted = key.verifying();
        let v2 = package(2, true);
        let (signed, pin) = (key.signed(&v2), digest_of(&v2));
        assert_eq!(
            digest_of(&signed),
            pin,
            "the digest leaves the signature out"
        );
        let open = |bytes: &Arc<[u8]>, pin| {
            pinned_memory("c.mpak", Arc::clone(bytes), pin, Some(&trusted))
        };
        assert_eq!(
            open(&signed, Some(pin)),
            Ok(ContentSource::Memory(Arc::clone(&signed)))
        );
        assert!(open(&signed, None).is_ok());
        // An older release, signed with the right key: the wrong package, and that is said.
        let old = key.signed(&package(1, true));
        let err = open(&old, Some(pin)).unwrap_err();
        assert!(
            err.contains("is not the package this build expects"),
            "{err}"
        );
        assert!(open(&package(1, true), Some(pin))
            .unwrap_err()
            .contains("is not the package this build expects"));
        // The pinned digest, signed with another key or not at all.
        for pin in [Some(pin), None] {
            for (bytes, why) in [
                (other.signed(&v2), "its signature does not match"),
                (Arc::clone(&v2), "the package is not signed"),
            ] {
                let err = open(&bytes, pin).unwrap_err();
                assert!(
                    err.contains(&format!(
                        "`c.mpak` is not signed with this game's content key {}: {why}",
                        trusted.id()
                    )),
                    "{err}"
                );
            }
        }
        assert_eq!(
            signed_line(&trusted, 2),
            format!(
                "euc: content signed by {} (build {:032x})",
                key.public().key_id(),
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
