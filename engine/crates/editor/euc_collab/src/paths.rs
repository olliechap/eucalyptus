//! Paths inside a repository, checked before they reach a version-control command, and the
//! `.gitattributes`-style patterns hard-lock policy uses.

use std::path::{Component, Path, PathBuf};

use crate::vcs::VcsError;

/// `path` as Git spells it: relative to the repository root, `/`-separated. Refuses absolute
/// paths, `..`, anything inside `.git`, empty paths and NUL bytes, so a caller cannot reach
/// outside the working tree.
pub fn repo_path(path: &Path) -> Result<String, VcsError> {
    let shown = path.to_string_lossy().into_owned();
    let bad = || VcsError::BadPath(shown.clone());
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(bad)?;
                if part.contains('\0') || part.eq_ignore_ascii_case(".git") {
                    return Err(bad());
                }
                parts.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(bad()),
        }
    }
    if parts.is_empty() {
        return Err(bad());
    }
    Ok(parts.join("/"))
}

/// A repository path from Git's `/`-separated spelling.
pub fn from_git(path: &str) -> PathBuf {
    PathBuf::from(path)
}

/// `path` as `/`-separated text, for display and matching.
pub fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// True when `pattern` covers `path`, the way `.gitattributes` reads patterns:
///
/// - a pattern without `/`, such as `*.mtex`, matches the file name at any depth;
/// - a pattern with `/`, such as `terrain/**`, matches from the repository root;
/// - `*` and `?` stay inside one folder, `**` crosses folders;
/// - a pattern ending in `/` covers everything under that folder.
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let mut pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let path = path.trim_start_matches("./").trim_start_matches('/');
    let folder = pattern.ends_with('/');
    pattern = pattern.trim_end_matches('/');
    let anchored = pattern.contains('/');
    let pattern = pattern.trim_start_matches('/');
    let mut segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    if folder {
        segments.push("**");
    }
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if anchored || folder {
        match_segments(&segments, &parts)
    } else {
        parts
            .last()
            .is_some_and(|name| segments.len() == 1 && wildcard(segments[0], name))
    }
}

/// `**` matches any number of folders; other segments match one name each.
fn match_segments(pattern: &[&str], parts: &[&str]) -> bool {
    match pattern.split_first() {
        None => parts.is_empty(),
        Some((&"**", rest)) => (0..=parts.len()).any(|skip| match_segments(rest, &parts[skip..])),
        Some((segment, rest)) => parts
            .split_first()
            .is_some_and(|(part, more)| wildcard(segment, part) && match_segments(rest, more)),
    }
}

/// `*` matches any run of characters and `?` one, within a single name.
fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Patterns from a comma-separated setting: `*.mtex, *.mmesh, terrain/**`.
pub fn split_patterns(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_string)
        .collect()
}

/// True when a pattern can go into `.gitattributes` as one token: no spaces, quotes, control
/// characters or a leading `-` or `!`.
pub fn attribute_pattern_ok(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.starts_with('-')
        && !pattern.starts_with('!')
        && !pattern.starts_with('#')
        && pattern
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && c != '"' && c != '\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_paths_stay_inside_the_working_tree() {
        assert_eq!(repo_path(Path::new("art/a b.png")).unwrap(), "art/a b.png");
        assert_eq!(repo_path(Path::new("./art/x.png")).unwrap(), "art/x.png");
        for bad in [
            "../x",
            "/etc/passwd",
            "",
            ".git/config",
            "a/.GIT/x",
            "a/../../b",
        ] {
            assert!(repo_path(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn patterns_read_like_gitattributes() {
        assert!(pattern_matches("*.mtex", "rock.mtex"));
        assert!(pattern_matches("*.mtex", "art/deep/rock.mtex"));
        assert!(!pattern_matches("*.mtex", "rock.mtex.ron"));
        assert!(pattern_matches("terrain/**", "terrain/tile_0_0.zst"));
        assert!(pattern_matches("terrain/**", "terrain/a/b/c.zst"));
        assert!(!pattern_matches("terrain/**", "art/terrain/x.zst"));
        assert!(pattern_matches("/art/*.png", "art/a.png"));
        assert!(!pattern_matches("art/*.png", "art/sub/a.png"));
        assert!(pattern_matches("art/**/*.png", "art/a.png"));
        assert!(pattern_matches("art/**/*.png", "art/x/y/a.png"));
        assert!(pattern_matches("cells/", "cells/12_40/actors/a.ron"));
        assert!(pattern_matches("tile_?.zst", "tile_3.zst"));
        assert!(!pattern_matches("", "a"));
        assert_eq!(
            split_patterns("*.mtex, *.mmesh,, terrain/** "),
            ["*.mtex", "*.mmesh", "terrain/**"]
        );
        assert!(attribute_pattern_ok("terrain/**"));
        assert!(!attribute_pattern_ok("a b"));
        assert!(!attribute_pattern_ok("--global"));
    }
}
