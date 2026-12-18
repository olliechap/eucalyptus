//! The release matrix (BUILD-13): every build the engine ships, as rows in
//! `engine/ci/release-matrix.ron`, each a kind, a rustc triple and, for a native row, the build
//! profile in `ci/profiles.ron` that builds it.
//!
//! [`ReleaseMatrix::check`] holds the rows to the profiles and to the triples rustc knows; this
//! crate runs nothing, so the caller (`xtask release-matrix`, `xtask build --row`) passes in
//! `rustc --print target-list`. [`ReleaseMatrix::triples`] is the list the per-triple server
//! check reads (BUILD-18). Console rows wait for BUILD-49: [`ReleaseKind`] has no console kind.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{BuildProfile, ProfileSide};

/// The release matrix file, relative to the engine workspace.
pub const RELEASE_MATRIX: &str = "ci/release-matrix.ron";

/// What a row ships.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseKind {
    /// A game client for a PC, built by a `Client` profile that ships.
    Client,
    /// A dedicated server, built by a `Server` profile that ships.
    Server,
    /// A game for the browser, built by `xtask web`, not by a profile.
    Web,
}

/// One shipped build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRow {
    /// A native row's name is its `euc_package::PlatformTarget::tag()`.
    pub name: String,
    pub kind: ReleaseKind,
    /// A rustc triple.
    pub target: String,
    /// The profile in `ci/profiles.ron` that builds the row; `None` for a Web row.
    #[serde(default)]
    pub profile: Option<String>,
}

/// Every row of `engine/ci/release-matrix.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseMatrix {
    pub rows: Vec<ReleaseRow>,
}

impl ReleaseMatrix {
    /// `engine/ci/release-matrix.ron` under `workspace`, parsed but not checked.
    pub fn load(workspace: &Path) -> Result<Self, String> {
        let path = workspace.join(RELEASE_MATRIX);
        let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|err| format!("{RELEASE_MATRIX}: {err}"))
    }

    /// Every problem with the rows, one per line: an empty matrix, a duplicate name, a target
    /// not in `known_targets`, a Client or Server row whose profile is missing, does not ship,
    /// is on another side or pins another target, a Web row with a profile or a target outside
    /// wasm32, and a second Web row.
    pub fn check(&self, profiles: &[BuildProfile], known_targets: &[&str]) -> Result<(), String> {
        let mut problems = Vec::new();
        if self.rows.is_empty() {
            problems.push(format!("{RELEASE_MATRIX} has no rows"));
        }
        let mut names: Vec<&str> = Vec::new();
        let mut web_rows = 0;
        for row in &self.rows {
            let name = &row.name;
            if names.contains(&name.as_str()) {
                problems.push(format!("row {name} is listed twice"));
            }
            names.push(name);
            if !known_targets.contains(&row.target.as_str()) {
                problems.push(format!(
                    "row {name}: rustc does not know the target {}",
                    row.target
                ));
            }
            let side = match row.kind {
                ReleaseKind::Client => ProfileSide::Client,
                ReleaseKind::Server => ProfileSide::Server,
                ReleaseKind::Web => {
                    web_rows += 1;
                    if web_rows == 2 {
                        problems.push(format!("row {name} is a second Web row"));
                    }
                    if let Some(profile) = &row.profile {
                        problems.push(format!(
                            "row {name} is a Web row, built by `xtask web`, so it names no \
                             profile, not {profile}"
                        ));
                    }
                    if !row.target.starts_with("wasm32-") {
                        problems.push(format!(
                            "row {name} is a Web row, but its target {} is not wasm32",
                            row.target
                        ));
                    }
                    continue;
                }
            };
            let Some(wanted) = &row.profile else {
                problems.push(format!(
                    "row {name} is a {:?} row, so it names the profile that builds it",
                    row.kind
                ));
                continue;
            };
            let Some(profile) = profiles.iter().find(|p| &p.name == wanted) else {
                problems.push(format!("row {name}: there is no build profile {wanted}"));
                continue;
            };
            if !profile.ships {
                problems.push(format!("row {name}: profile {wanted} does not ship"));
            }
            if profile.side != side {
                problems.push(format!(
                    "row {name} is a {:?} row, but profile {wanted} builds for {:?}",
                    row.kind, profile.side
                ));
            }
            if let Some(pinned) = &profile.target
                && pinned != &row.target
            {
                problems.push(format!(
                    "row {name} targets {}, but profile {wanted} is pinned to {pinned}",
                    row.target
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }

    /// The row called `name`.
    pub fn row(&self, name: &str) -> Option<&ReleaseRow> {
        self.rows.iter().find(|row| row.name == name)
    }

    /// The triples of the rows of `kinds`, sorted, each once.
    pub fn triples(&self, kinds: &[ReleaseKind]) -> Vec<&str> {
        let mut triples: Vec<&str> = self
            .rows
            .iter()
            .filter(|row| kinds.contains(&row.kind))
            .map(|row| row.target.as_str())
            .collect();
        triples.sort_unstable();
        triples.dedup();
        triples
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_package::{Arch, PcOs, PcStore, PlatformTarget};

    fn workspace() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn profiles() -> Vec<BuildProfile> {
        BuildProfile::load_all(&workspace()).unwrap()
    }

    const TARGETS: &[&str] = &[
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "aarch64-apple-darwin",
        "wasm32-unknown-unknown",
        "wasm32-wasip1",
    ];

    fn row(name: &str, kind: ReleaseKind, profile: Option<&str>, target: &str) -> ReleaseRow {
        ReleaseRow {
            name: name.into(),
            kind,
            target: target.into(),
            profile: profile.map(String::from),
        }
    }

    fn check(rows: Vec<ReleaseRow>) -> Result<(), String> {
        ReleaseMatrix { rows }.check(&profiles(), TARGETS)
    }

    #[test]
    fn the_engine_release_matrix_loads() {
        let matrix = ReleaseMatrix::load(&workspace()).unwrap();
        assert_eq!(matrix.rows.len(), 6);
        let native = matrix.triples(&[ReleaseKind::Client, ReleaseKind::Server]);
        assert_eq!(
            native,
            [
                "aarch64-apple-darwin",
                "aarch64-unknown-linux-gnu",
                "x86_64-pc-windows-msvc",
                "x86_64-unknown-linux-gnu",
            ]
        );
        // The rules that need no rustc, on the real file with its own triples as the known ones.
        let known: Vec<&str> = matrix.rows.iter().map(|r| r.target.as_str()).collect();
        matrix.check(&profiles(), &known).unwrap();
        assert_eq!(
            matrix
                .row("server-linux-aarch64")
                .unwrap()
                .profile
                .as_deref(),
            Some("server-ship")
        );
        assert!(matrix.row("macos-x86_64").is_none());
        assert_eq!(
            matrix.triples(&[ReleaseKind::Web]),
            ["wasm32-unknown-unknown"]
        );
    }

    #[test]
    fn a_row_must_name_a_shipping_profile_of_its_side() {
        let target = "x86_64-unknown-linux-gnu";
        assert!(check(vec![row(
            "a",
            ReleaseKind::Client,
            Some("client-ship"),
            target
        )])
        .is_ok());
        let err = check(vec![row("a", ReleaseKind::Client, None, target)]).unwrap_err();
        assert!(err.contains("names the profile that builds it"), "{err}");
        let err = check(vec![row("a", ReleaseKind::Client, Some("nope"), target)]).unwrap_err();
        assert!(err.contains("no build profile nope"), "{err}");
        let err = check(vec![row("a", ReleaseKind::Client, Some("dev"), target)]).unwrap_err();
        assert_eq!(err, "row a: profile dev does not ship");
        let err = check(vec![row(
            "a",
            ReleaseKind::Server,
            Some("client-ship"),
            target,
        )])
        .unwrap_err();
        assert_eq!(
            err,
            "row a is a Server row, but profile client-ship builds for Client"
        );
        let err = check(vec![row(
            "a",
            ReleaseKind::Client,
            Some("server-ship"),
            target,
        )])
        .unwrap_err();
        assert!(err.contains("builds for Server"), "{err}");
        // The tools host neither ships nor builds for a side that ships: both are listed.
        let err = check(vec![row(
            "a",
            ReleaseKind::Server,
            Some("headless"),
            target,
        )])
        .unwrap_err();
        assert_eq!(err.lines().count(), 2, "{err}");
    }

    #[test]
    fn a_web_row_names_no_profile_and_a_wasm_target() {
        let wasm = "wasm32-unknown-unknown";
        assert!(check(vec![row("web", ReleaseKind::Web, None, wasm)]).is_ok());
        let err = check(vec![row(
            "web",
            ReleaseKind::Web,
            Some("client-ship"),
            wasm,
        )])
        .unwrap_err();
        assert!(err.contains("names no profile"), "{err}");
        let err = check(vec![row(
            "web",
            ReleaseKind::Web,
            None,
            "x86_64-unknown-linux-gnu",
        )])
        .unwrap_err();
        assert!(err.contains("is not wasm32"), "{err}");
        let err = check(vec![
            row("web", ReleaseKind::Web, None, wasm),
            row("wasi", ReleaseKind::Web, None, "wasm32-wasip1"),
        ])
        .unwrap_err();
        assert_eq!(err, "row wasi is a second Web row");
    }

    #[test]
    fn duplicate_row_names_are_refused() {
        let err = check(vec![
            row(
                "linux-x86_64",
                ReleaseKind::Client,
                Some("client-ship"),
                "x86_64-unknown-linux-gnu",
            ),
            row(
                "linux-x86_64",
                ReleaseKind::Server,
                Some("server-ship"),
                "x86_64-unknown-linux-gnu",
            ),
        ])
        .unwrap_err();
        assert_eq!(err, "row linux-x86_64 is listed twice");
        let err = ReleaseMatrix { rows: Vec::new() }
            .check(&profiles(), TARGETS)
            .unwrap_err();
        assert!(err.contains("has no rows"), "{err}");
    }

    #[test]
    fn a_profile_pinned_to_another_triple_is_refused() {
        let mut profiles = profiles();
        let ship = profiles
            .iter_mut()
            .find(|p| p.name == "client-ship")
            .unwrap();
        ship.target = Some("x86_64-unknown-linux-gnu".into());
        let matrix = ReleaseMatrix {
            rows: vec![
                row(
                    "linux-x86_64",
                    ReleaseKind::Client,
                    Some("client-ship"),
                    "x86_64-unknown-linux-gnu",
                ),
                row(
                    "windows-x86_64",
                    ReleaseKind::Client,
                    Some("client-ship"),
                    "x86_64-pc-windows-msvc",
                ),
            ],
        };
        let err = matrix.check(&profiles, TARGETS).unwrap_err();
        assert_eq!(
            err,
            "row windows-x86_64 targets x86_64-pc-windows-msvc, but profile client-ship is \
             pinned to x86_64-unknown-linux-gnu"
        );
    }

    #[test]
    fn an_unknown_target_is_refused() {
        let err = check(vec![row(
            "linux-x86_64",
            ReleaseKind::Client,
            Some("client-ship"),
            "x86_64-unknown-linux-gnux",
        )])
        .unwrap_err();
        assert_eq!(
            err,
            "row linux-x86_64: rustc does not know the target x86_64-unknown-linux-gnux"
        );
    }

    #[test]
    fn a_console_row_is_refused_until_it_has_a_wp() {
        let err = ReleaseMatrix::parse(
            r#"(rows: [(name: "console", kind: Console, profile: Some("client-ship"), target: "x86_64-unknown-linux-gnu")])"#,
        )
        .unwrap_err();
        assert!(err.contains("Console"), "{err}");
        assert!(err.starts_with(RELEASE_MATRIX), "{err}");
    }

    #[test]
    fn every_native_row_is_a_packaging_target() {
        let mut targets = vec![
            PlatformTarget::DedicatedServer { arch: Arch::X86_64 },
            PlatformTarget::DedicatedServer {
                arch: Arch::Aarch64,
            },
        ];
        for os in [PcOs::Windows, PcOs::Linux, PcOs::Macos] {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                targets.push(PlatformTarget::pc(os, arch, PcStore::Sideload));
            }
        }
        let matrix = ReleaseMatrix::load(&workspace()).unwrap();
        let mut native = 0;
        for row in &matrix.rows {
            let server = match row.kind {
                ReleaseKind::Client => false,
                ReleaseKind::Server => true,
                ReleaseKind::Web => continue,
            };
            native += 1;
            let target = targets
                .iter()
                .find(|t| t.tag() == row.name)
                .unwrap_or_else(|| panic!("row {} is no packaging target's tag", row.name));
            assert_eq!(
                matches!(target, PlatformTarget::DedicatedServer { .. }),
                server,
                "{}",
                row.name
            );
            assert_eq!(target.triple(), row.target, "{}", row.name);
        }
        assert_eq!(native, 5);
    }
}
