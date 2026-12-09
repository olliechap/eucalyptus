//! Where a game's content is, run from cargo or from its package.

use std::path::{Path, PathBuf};

use euc_asset_pipeline::{ContentSource, PACKAGE_FILE};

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
}
