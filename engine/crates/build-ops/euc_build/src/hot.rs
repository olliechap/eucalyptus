//! Hot builds of gameplay plugin libraries (BUILD-09): the Cargo invocation, the copy of the
//! library under a name of its own, the build fingerprint read back out of the library, and the
//! `check-hot-reload` lint.
//!
//! The swap itself is scripting's (`euc_script::ScriptHost::swap_plugin`). A hot build only
//! produces the library and says which fingerprint it carries, so a host can tell before it
//! loads anything whether the library was built the way the host was.
//!
//! The lint reads a plugin crate's sources for what dangles once the library unloads: `static`
//! items (`static mut` and `lazy_static!` among them), thread-locals, and `&'static` borrows
//! of anything but `str`. A `&'static str` is allowed because `GamePlugin::name` returns one and
//! the host copies it into a `String`; any other `'static` borrow outlives the code that made it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where hot builds put their libraries and reports, relative to the engine workspace.
pub const HOT_DIR: &str = "target/hot";
/// The four bytes a plugin header starts with: `euc_platform::PLUGIN_MAGIC`, little-endian.
pub const PLUGIN_MAGIC_BYTES: [u8; 4] = *b"EUCP";
/// Hot-built copies kept per package; older ones are removed.
pub const KEEP_COPIES: usize = 4;

/// One hot build: a plugin package, and the crates built with it so they share one build of
/// every dependency (the host's crate, usually).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotBuild {
    pub package: String,
    pub with: Vec<String>,
}

impl HotBuild {
    /// `cargo build` for the plugin's library in the dev profile, with the crates in `with`.
    /// The dev profile is what the host is built with, and its fingerprint covers it.
    pub fn cargo_args(&self) -> Vec<String> {
        let mut args = vec!["build".to_string(), "-p".into(), self.package.clone()];
        for crate_name in &self.with {
            args.extend(["-p".to_string(), crate_name.clone()]);
        }
        args.push("--lib".into());
        args
    }
}

/// The file Cargo writes for a library target named `lib_name` on this platform.
pub fn library_file(lib_name: &str) -> String {
    format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        lib_name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    )
}

/// The name of hot build `serial` of `lib_name`. Every build gets a path of its own, because a
/// loader can hand back the library it already mapped when asked for the same path again.
pub fn hot_copy_name(lib_name: &str, serial: u64) -> String {
    format!(
        "{}{}-{serial}{}",
        std::env::consts::DLL_PREFIX,
        lib_name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    )
}

/// The copies in `names` past the newest [`KEEP_COPIES`], oldest first: the ones to remove.
/// Names that are not hot copies of `lib_name` are left alone.
pub fn stale_copies(lib_name: &str, names: &[String]) -> Vec<String> {
    let prefix = format!(
        "{}{}-",
        std::env::consts::DLL_PREFIX,
        lib_name.replace('-', "_")
    );
    let mut serials: Vec<(u64, &String)> = names
        .iter()
        .filter_map(|name| {
            let serial = name
                .strip_prefix(&prefix)?
                .strip_suffix(std::env::consts::DLL_SUFFIX)?;
            Some((serial.parse().ok()?, name))
        })
        .collect();
    serials.sort();
    let stale = serials.len().saturating_sub(KEEP_COPIES);
    serials[..stale].iter().map(|(_, n)| (*n).clone()).collect()
}

/// The header a plugin library carries, read from its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoundHeader {
    pub abi_version: u32,
    pub fingerprint: [u8; 32],
}

impl FoundHeader {
    pub fn fingerprint_hex(&self) -> String {
        self.fingerprint
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// Finds the plugin header in a library's bytes: the magic, then the ABI version and the
/// 32-byte fingerprint (`euc_platform::PluginHeader`, C layout). The magic can also turn up in
/// code, so a match counts only when the ABI version after it is a small number, and the
/// matches must agree. `None` when there is no header or two that disagree.
pub fn find_plugin_header(bytes: &[u8]) -> Option<FoundHeader> {
    const LEN: usize = 4 + 4 + 32;
    let mut found: Option<FoundHeader> = None;
    let mut at = 0;
    while at + LEN <= bytes.len() {
        let Some(offset) = bytes[at..].windows(4).position(|w| w == PLUGIN_MAGIC_BYTES) else {
            break;
        };
        let start = at + offset;
        at = start + 1;
        if start + LEN > bytes.len() {
            break;
        }
        let abi = u32::from_le_bytes(bytes[start + 4..start + 8].try_into().ok()?);
        if abi == 0 || abi > 1024 {
            continue;
        }
        let header = FoundHeader {
            abi_version: abi,
            fingerprint: bytes[start + 8..start + LEN].try_into().ok()?,
        };
        match found {
            None => found = Some(header),
            Some(seen) if seen == header => {}
            Some(_) => return None,
        }
    }
    found
}

/// What `xtask hot-build` writes to `target/hot/<package>/report.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotBuildReport {
    pub package: String,
    /// The hot-built copy, a path of its own for this build.
    pub library: PathBuf,
    pub abi_version: u32,
    /// The build fingerprint the library carries, as hex; the host loads it only when this
    /// equals its own.
    pub fingerprint: String,
    /// Wall time of the Cargo build.
    pub build_ms: u64,
}

impl HotBuildReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Where a package's report goes, under the engine workspace.
    pub fn path(workspace: &Path, package: &str) -> PathBuf {
        workspace.join(HOT_DIR).join(package).join("report.json")
    }
}

/// What the hot-reload lint found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotReloadIssue {
    /// A `static` item, `static mut` or `lazy_static!`.
    Static,
    /// `thread_local!` or `#[thread_local]`.
    ThreadLocal,
    /// A `&'static` borrow of anything but `str`.
    StaticBorrow,
}

impl HotReloadIssue {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Static => "a static outlives the library and dangles after a reload",
            Self::ThreadLocal => "a thread-local outlives the library and dangles after a reload",
            Self::StaticBorrow => {
                "a 'static borrow into the library dangles after a reload (only &'static str is allowed)"
            }
        }
    }
}

/// One finding: the file, its 1-based line and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotReloadFinding {
    pub file: PathBuf,
    pub line: usize,
    pub issue: HotReloadIssue,
}

impl std::fmt::Display for HotReloadFinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.file.display(),
            self.line,
            self.issue.describe()
        )
    }
}

/// Lints one source file of a plugin crate. Comments and the insides of string and character
/// literals are skipped.
pub fn lint_source(file: &Path, text: &str) -> Vec<HotReloadFinding> {
    let code = strip_comments_and_literals(text);
    let mut out = Vec::new();
    for (index, line) in code.lines().enumerate() {
        let mut push = |issue| {
            out.push(HotReloadFinding {
                file: file.to_path_buf(),
                line: index + 1,
                issue,
            })
        };
        let words = words(line);
        if words
            .iter()
            .any(|&(at, w)| (w == "static" && !line[..at].ends_with('\'')) || w == "lazy_static")
        {
            push(HotReloadIssue::Static);
        }
        if words.iter().any(|&(_, w)| w == "thread_local") {
            push(HotReloadIssue::ThreadLocal);
        }
        if static_borrow(line) {
            push(HotReloadIssue::StaticBorrow);
        }
    }
    out
}

/// The identifiers on a line with their byte offsets.
fn words(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices() {
        let ident = c.is_alphanumeric() || c == '_';
        match (ident, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, &line[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, &line[s..]));
    }
    out
}

/// True when the line borrows `&'static` anything but `str`.
fn static_borrow(line: &str) -> bool {
    let mut rest = line;
    while let Some(at) = rest.find('&') {
        let after = rest[at + 1..].trim_start();
        if let Some(tail) = after.strip_prefix("'static") {
            let tail = tail.trim_start();
            let tail = tail.strip_prefix("mut ").unwrap_or(tail).trim_start();
            let ty: String = tail
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if ty != "str" {
                return true;
            }
        }
        rest = &rest[at + 1..];
    }
    false
}

/// The source with comments and the contents of string and character literals turned into
/// spaces, newlines kept, so line numbers still match. Lifetimes stay.
fn strip_comments_and_literals(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if let Some(hashes) = raw_string_start(&chars, i) {
            // r"..", r#".."#, br#".."#: skip to the quote and the same number of hashes.
            while chars[i] != '"' {
                out.push(' ');
                i += 1;
            }
            out.push(' ');
            i += 1;
            while i < chars.len() {
                if chars[i] == '"' && (0..hashes).all(|k| chars.get(i + 1 + k) == Some(&'#')) {
                    for _ in 0..=hashes {
                        out.push(' ');
                    }
                    i += 1 + hashes;
                    break;
                }
                out.push(blank(chars[i]));
                i += 1;
            }
        } else if c == '"' {
            out.push(' ');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    out.push(' ');
                    i += 1;
                }
                if i < chars.len() {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
            out.push(' ');
            i += 1;
        } else if c == '\'' {
            // A character literal is 'x' or '\..'; anything else is a lifetime and stays.
            let len = if next == Some('\\') {
                chars
                    .get(i + 3..)
                    .and_then(|rest| rest.iter().position(|&c| c == '\''))
                    .map(|p| p + 4)
            } else if chars.get(i + 2) == Some(&'\'') {
                Some(3)
            } else {
                None
            };
            match len {
                Some(len) => {
                    for _ in 0..len.min(chars.len() - i) {
                        out.push(' ');
                    }
                    i += len;
                }
                None => {
                    out.push(c);
                    i += 1;
                }
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// The hash count when a raw string starts at `i` (`r"`, `r#"`, `br"`, ...), not inside an
/// identifier.
fn raw_string_start(chars: &[char], i: usize) -> Option<usize> {
    if i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_') {
        return None;
    }
    let mut j = i;
    if chars.get(j) == Some(&'b') {
        j += 1;
    }
    if chars.get(j) != Some(&'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0;
    while chars.get(j) == Some(&'#') {
        hashes += 1;
        j += 1;
    }
    (chars.get(j) == Some(&'"')).then_some(hashes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(text: &str) -> Vec<(usize, HotReloadIssue)> {
        lint_source(Path::new("lib.rs"), text)
            .into_iter()
            .map(|f| (f.line, f.issue))
            .collect()
    }

    #[test]
    fn statics_are_found() {
        let text = "static COUNT: u32 = 0;\n\
                    pub static mut STATE: u8 = 0;\n\
                    lazy_static! { static ref X: u8 = 1; }\n\
                    static CACHE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();\n";
        assert_eq!(
            issues(text),
            vec![
                (1, HotReloadIssue::Static),
                (2, HotReloadIssue::Static),
                (3, HotReloadIssue::Static),
                (4, HotReloadIssue::Static),
            ]
        );
    }

    #[test]
    fn thread_locals_are_found() {
        let text = "thread_local! {\n    static LAST: Cell<u8> = Cell::new(0);\n}\n\
                    #[thread_local]\nstatic mut T: u8 = 0;\n";
        assert_eq!(
            issues(text),
            vec![
                (1, HotReloadIssue::ThreadLocal),
                (2, HotReloadIssue::Static),
                (4, HotReloadIssue::ThreadLocal),
                (5, HotReloadIssue::Static),
            ]
        );
    }

    #[test]
    fn static_borrows_other_than_str_are_found() {
        let text = "fn name(&self) -> &'static str { \"fixture\" }\n\
                    fn table() -> &'static [u8] { &[] }\n\
                    struct Keep { cb: &'static mut Vec<u8> }\n\
                    fn bound<T: 'static>(t: T) -> Box<dyn Fn() + 'static> { todo!() }\n";
        assert_eq!(
            issues(text),
            vec![
                (2, HotReloadIssue::StaticBorrow),
                (3, HotReloadIssue::StaticBorrow),
            ]
        );
    }

    #[test]
    fn comments_strings_and_consts_are_not_findings() {
        let text = "// static X: u8 = 0;\n\
                    /* thread_local! { } /* nested static */ */\n\
                    const VERSION: &str = \"static thread_local\";\n\
                    let s = r#\"static \"inner\" &'static u8\"#;\n\
                    let c = '\\'';\n\
                    let q = '\"'; let w = \"static\";\n\
                    fn f<'a>(x: &'a u8) -> &'a u8 { x }\n";
        assert_eq!(issues(text), vec![]);
    }

    #[test]
    fn the_header_is_read_back_out_of_library_bytes() {
        let mut fingerprint = [0u8; 32];
        for (i, b) in fingerprint.iter_mut().enumerate() {
            *b = i as u8 * 7;
        }
        let mut bytes = vec![0xAAu8; 100];
        // The magic in code, followed by something that is not a small ABI version.
        bytes.extend(b"EUCP");
        bytes.extend(0xFFFF_FFFFu32.to_le_bytes());
        bytes.extend([0u8; 40]);
        bytes.extend(b"EUCP");
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(fingerprint);
        bytes.extend([0u8; 16]);
        let header = find_plugin_header(&bytes).unwrap();
        assert_eq!(header.abi_version, 1);
        assert_eq!(header.fingerprint, fingerprint);
        assert_eq!(&header.fingerprint_hex()[..6], "00070e");

        assert_eq!(find_plugin_header(&[0u8; 64]), None, "no header");
        let mut two = bytes.clone();
        two.extend(b"EUCP");
        two.extend(1u32.to_le_bytes());
        two.extend([9u8; 32]);
        assert_eq!(find_plugin_header(&two), None, "two headers that disagree");
    }

    #[test]
    fn hot_copies_get_their_own_names_and_old_ones_go() {
        let lib = library_file("my-game");
        assert!(lib.contains("my_game"));
        let names: Vec<String> = [3, 10, 1, 7, 12, 5]
            .iter()
            .map(|n| hot_copy_name("my_game", *n))
            .chain(["report.json".to_string()])
            .collect();
        assert_eq!(
            stale_copies("my_game", &names),
            vec![hot_copy_name("my_game", 1), hot_copy_name("my_game", 3)]
        );
        let build = HotBuild {
            package: "my_game".into(),
            with: vec!["my_host".into()],
        };
        assert_eq!(
            build.cargo_args(),
            ["build", "-p", "my_game", "-p", "my_host", "--lib"]
        );
    }
}
