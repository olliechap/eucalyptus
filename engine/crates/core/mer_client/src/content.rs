//! Where a game's content is, run from cargo or from its package.

use std::path::{Path, PathBuf};

/// A game's content folder: the folder named by the environment variable `env` when it is set;
/// else beside the executable, as `mer_package` lays a package out on Windows and Linux
/// (`<exe dir>/content`) or in a macOS app bundle (`Contents/Resources/content`), when that
/// folder holds `marker` (a file or folder every copy of the content has); else `dev`, the
/// crate's own content folder when the game runs from cargo.
pub fn content_dir(env: &str, marker: &str, dev: impl Into<PathBuf>) -> PathBuf {
    if let Some(dir) = std::env::var_os(env) {
        return PathBuf::from(dir);
    }
    let packaged = std::env::current_exe()
        .ok()
        .and_then(|exe| packaged_content(&exe, marker));
    packaged.unwrap_or_else(|| dev.into())
}

/// The content folder a package keeps beside `exe`, when it holds `marker`.
pub fn packaged_content(exe: &Path, marker: &str) -> Option<PathBuf> {
    let dir = exe.parent()?.to_path_buf();
    [dir.join("content"), dir.join("../Resources/content")]
        .into_iter()
        .find(|d| d.join(marker).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_keeps_its_content_beside_the_program_or_in_the_bundle() {
        let root = std::env::temp_dir().join(format!("mer_client_content_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let flat = root.join("flat");
        std::fs::create_dir_all(flat.join("content/scenes")).unwrap();
        assert_eq!(
            packaged_content(&flat.join("game"), "scenes"),
            Some(flat.join("content"))
        );
        // A macOS bundle keeps it in Contents/Resources beside Contents/MacOS.
        let bundle = root.join("Game.app/Contents");
        std::fs::create_dir_all(bundle.join("MacOS")).unwrap();
        std::fs::create_dir_all(bundle.join("Resources/content/scenes")).unwrap();
        let found = packaged_content(&bundle.join("MacOS/game"), "scenes").unwrap();
        assert!(found.join("scenes").is_dir(), "{}", found.display());
        // A folder without the marker is not the game's content.
        assert_eq!(packaged_content(&flat.join("game"), "sounds"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_variable_wins_and_cargo_runs_read_the_crate() {
        let dev = PathBuf::from("/nowhere/content");
        assert_eq!(
            content_dir("MER_CLIENT_TEST_UNSET_CONTENT", "scenes", dev.clone()),
            dev
        );
        std::env::set_var("MER_CLIENT_TEST_CONTENT", "/elsewhere");
        assert_eq!(
            content_dir("MER_CLIENT_TEST_CONTENT", "scenes", dev),
            PathBuf::from("/elsewhere")
        );
    }
}
