//! Build profiles (BUILD-07): named sets of crates, features and codegen options in
//! `engine/ci/profiles.ron`, each turned into one Cargo invocation by [`BuildProfile::plan`].
//!
//! Shipping profiles keep two rules (module spec, "Profiles that matter"): they never turn on an
//! `editor` or `tools` feature, a server build never links a `client` or `tool` crate, and no
//! shipping build links a `service` crate (ONLN-02). The
//! first is checked on the profile itself ([`BuildProfile::check`]); the second needs the crates
//! a build reaches, which the caller resolves from `cargo metadata` and hands to
//! [`BuildProfile::check_closure`].

use std::fs;
use std::path::{Path, PathBuf};

use euc_reflect::settings::{SettingValue, Values};

use crate::ShipTree;
use serde::{Deserialize, Serialize};

/// The profiles file, relative to the engine workspace.
pub const PROFILES: &str = "ci/profiles.ron";

/// The engine's own profiles file, for a workspace that keeps none ([`BuildProfile::get_or_engine`]).
const ENGINE_PROFILES: &str = include_str!("../../../../ci/profiles.ron");

/// Features a shipping profile may never turn on, by name or as `crate/name`. `interpreter` is
/// `euc_script`'s graph interpreter: a shipped game runs its graphs only as compiled code
/// (SCRIPT-25).
pub const DEV_ONLY_FEATURES: &[&str] =
    &["editor", "tools", "leak-sampling", "fuzzing", "interpreter"];

/// What a profile builds for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileSide {
    Client,
    Server,
    Tool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OptLevel {
    Zero,
    One,
    Two,
    Three,
    Size,
    SizeMin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lto {
    Off,
    Thin,
    Fat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugInfo {
    None,
    LineTables,
    Full,
}

/// One named build.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildProfile {
    pub name: String,
    pub side: ProfileSide,
    /// True for builds that reach players: the shipping rules apply.
    pub ships: bool,
    /// Crates built when the command names none; empty builds the workspace.
    #[serde(default)]
    pub packages: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub no_default_features: bool,
    pub opt_level: OptLevel,
    pub lto: Lto,
    pub codegen_units: u16,
    pub debug: DebugInfo,
    /// Strip at link time. Never for a profile that ships: the packer strips after it has
    /// published the symbols (TELE-06).
    pub strip: bool,
    /// A rustc triple; `None` builds for the host.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub rustflags: Vec<String>,
}

#[derive(Deserialize)]
struct ProfileFile {
    profiles: Vec<BuildProfile>,
}

/// The build-system settings a build reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildSettings {
    /// `build.jobs`: 0 leaves Cargo's default on a developer machine and uses the cores minus 2
    /// on shared CI.
    pub jobs: u16,
    /// `build.sccache`: put sccache in front of rustc when it is installed.
    pub sccache: bool,
    /// `build.snapshot_keep`: the most warm target snapshots `xtask cache` keeps (BUILD-10).
    pub snapshot_keep: u16,
    /// `build.snapshot_max_gib`: the most disk, in GiB, those snapshots take together.
    pub snapshot_max_gib: u32,
    /// `build.sccache_max_gib`: the size `xtask cache env` gives sccache's local cache.
    pub sccache_max_gib: u32,
}

impl Default for BuildSettings {
    fn default() -> Self {
        Self {
            jobs: 0,
            sccache: true,
            snapshot_keep: 3,
            snapshot_max_gib: 20,
            sccache_max_gib: 10,
        }
    }
}

impl BuildSettings {
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        if let Some(jobs) = values
            .get("build.jobs")
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
        {
            out.jobs = jobs.clamp(0.0, 256.0) as u16;
        }
        if let Some(SettingValue::Bool(on)) = values.get("build.sccache") {
            out.sccache = *on;
        }
        let int = |key: &str, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(1.0, max))
        };
        if let Some(v) = int("build.snapshot_keep", 64.0) {
            out.snapshot_keep = v as u16;
        }
        if let Some(v) = int("build.snapshot_max_gib", 4096.0) {
            out.snapshot_max_gib = v as u32;
        }
        if let Some(v) = int("build.sccache_max_gib", 4096.0) {
            out.sccache_max_gib = v as u32;
        }
        out
    }

    /// The project's saved values (`config/build-system.ron` under the project root); the
    /// defaults when it is missing or does not read.
    pub fn load(project: &Path) -> Self {
        fs::read_to_string(project.join(crate::CiSettings::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }
}

/// Where the build runs, for the parts of a plan that depend on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildHost {
    /// Shared CI (the `CI` variable is set).
    pub ci: bool,
    /// Cores the machine has.
    pub cores: u16,
    /// `sccache` is on `PATH`.
    pub sccache_installed: bool,
    /// The build machine's own folders, which a shipping build remaps (PKG-15).
    pub paths: BuildPaths,
}

impl BuildHost {
    /// The machine this runs on, building the workspace at `root`: `CI`, its cores, whether
    /// `sccache` is installed, and its folders a shipping build remaps (PKG-15). `xtask build`
    /// and `euc-package`'s own build both use it (PKG-30).
    pub fn detect(root: &Path) -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        BuildHost {
            ci: std::env::var_os("CI").is_some(),
            cores: cores.min(u16::MAX as usize) as u16,
            sccache_installed: std::process::Command::new("sccache")
                .arg("--version")
                .output()
                .is_ok_and(|out| out.status.success()),
            paths: BuildPaths::detect(root),
        }
    }
}

/// The C and C++ compiler a shipping build of an MSVC target uses (PKG-23): Clang's MSVC
/// driver, which Visual Studio installs with its "C++ Clang tools for Windows" component and
/// LLVM's Windows installer puts on `PATH`. It must be on `PATH` for such a build.
pub const MSVC_C_COMPILER: &str = "clang-cl";

/// The CMake generator a shipping build of an MSVC target uses (PKG-23): the `cmake` crate
/// hands CMake the `clang-cl` of `CC` on a Windows host only under Ninja, so libopus and SDL3
/// build with it. Ninja must be on `PATH` for such a build; Visual Studio's CMake component
/// installs it.
pub const MSVC_CMAKE_GENERATOR: &str = "Ninja";

/// The build machine's folders that would otherwise end up in a binary's panic and
/// `#[track_caller]` locations, and in the `__FILE__` of C code built by build scripts
/// (libopus, SDL3, zstd, ring): `strip` removes neither, and on a person's machine the home
/// folder often holds their user name (PKG-15). A shipping plan remaps each one to a fixed
/// name: `--remap-path-prefix` for rustc (Cargo's `trim-paths` is not stable on the pinned
/// toolchain) and `-ffile-prefix-map` in `CFLAGS` and `CXXFLAGS`, which `cc` and `cmake` build
/// scripts read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildPaths {
    /// `HOME` (`USERPROFILE` on Windows), remapped to `/home`.
    pub home: Option<PathBuf>,
    /// `RUSTUP_HOME`, remapped to `/rustup`.
    pub rustup_home: Option<PathBuf>,
    /// `CARGO_HOME` (registry and git sources), remapped to `/cargo`.
    pub cargo_home: Option<PathBuf>,
    /// The workspace being built, remapped to `/build`.
    pub workspace: Option<PathBuf>,
    /// Cargo's target folder (build scripts' `OUT_DIR`s), remapped to `/target`.
    pub target_dir: Option<PathBuf>,
}

impl BuildPaths {
    /// This machine's folders a shipping build remaps (PKG-15), as the environment gives them:
    /// Cargo hands rustc a dependency's path under `CARGO_HOME` as set. The workspace is
    /// resolved, and so is a `CARGO_TARGET_DIR` outside it.
    pub fn detect(root: &Path) -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").or_else(|| var("USERPROFILE"));
        BuildPaths {
            rustup_home: var("RUSTUP_HOME").or_else(|| home.as_ref().map(|h| h.join(".rustup"))),
            cargo_home: var("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo"))),
            workspace: Some(fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())),
            // Only when it is set: by default it is inside the workspace.
            target_dir: var("CARGO_TARGET_DIR").map(|dir| fs::canonicalize(&dir).unwrap_or(dir)),
            home,
        }
    }

    /// The `--remap-path-prefix` flags, least specific first: rustc applies the last mapping
    /// that matches, so a workspace or Cargo home inside the home folder keeps its own name.
    /// A folder that is the file system root, or empty, is left alone.
    pub fn remap_flags(&self) -> Vec<String> {
        self.mappings()
            .map(|(from, to)| format!("--remap-path-prefix={from}={to}"))
            .collect()
    }

    /// The same mappings for C and C++ compilers, `-ffile-prefix-map=<from>=<to>` (GCC and
    /// Clang; it covers `__FILE__` and debug info).
    pub fn c_flags(&self) -> Vec<String> {
        self.mappings()
            .map(|(from, to)| format!("-ffile-prefix-map={from}={to}"))
            .collect()
    }

    /// The same mappings for an MSVC target's C and C++ code, which the plan builds with
    /// `clang-cl` (PKG-23): `cl.exe` has no documented prefix map (`/d1trimfile` is
    /// undocumented, and `/pathmap` is documented only for the .NET compilers), while `clang-cl`
    /// takes Clang's documented `-ffile-prefix-map` through its documented `/clang:` pass-through.
    /// With debug info (`/Z7`) CodeView also records the compiler's whole command line, folders
    /// and all, so `-gno-codeview-command-line` leaves it out. Empty when nothing is mapped.
    pub fn msvc_c_flags(&self) -> Vec<String> {
        let mut flags: Vec<String> = self
            .mappings()
            .map(|(from, to)| format!("/clang:-ffile-prefix-map={from}={to}"))
            .collect();
        if !flags.is_empty() {
            flags.push("/clang:-gno-codeview-command-line".into());
        }
        flags
    }

    /// Each folder and its fixed name, least specific first.
    fn mappings(&self) -> impl Iterator<Item = (&str, &'static str)> {
        [
            (&self.home, "/home"),
            (&self.rustup_home, "/rustup"),
            (&self.cargo_home, "/cargo"),
            (&self.workspace, "/build"),
            (&self.target_dir, "/target"),
        ]
        .into_iter()
        .filter_map(|(path, to)| {
            let path = path.as_ref()?;
            path.parent()?;
            let text = path.to_str()?.trim_end_matches(['/', '\\']);
            (!text.is_empty()).then_some((text, to))
        })
    }
}

/// A Cargo invocation: its arguments and the environment it adds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CargoPlan {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl BuildProfile {
    /// Every profile in `engine/ci/profiles.ron` under `workspace`, each checked.
    pub fn load_all(workspace: &Path) -> Result<Vec<BuildProfile>, String> {
        let path = workspace.join(PROFILES);
        let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::parse_all(&text)
    }

    pub fn parse_all(text: &str) -> Result<Vec<BuildProfile>, String> {
        let file: ProfileFile = ron::from_str(text).map_err(|err| format!("{PROFILES}: {err}"))?;
        for profile in &file.profiles {
            profile.check()?;
        }
        Ok(file.profiles)
    }

    /// The profile called `name` in `engine/ci/profiles.ron`.
    pub fn get(workspace: &Path, name: &str) -> Result<BuildProfile, String> {
        let profiles = Self::load_all(workspace)?;
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        let known = names.join(", ");
        profiles
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("no build profile {name}; the profiles are {known}"))
    }

    /// The profile called `name` in `workspace`'s profiles file, or in the engine's own
    /// (built in) when the workspace has none: a game's workspace builds with the engine's
    /// shipping profiles unless it keeps its own (PKG-30).
    pub fn get_or_engine(workspace: &Path, name: &str) -> Result<BuildProfile, String> {
        if workspace.join(PROFILES).is_file() {
            return Self::get(workspace, name);
        }
        Self::parse_all(ENGINE_PROFILES)?
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("the engine has no build profile {name}"))
    }

    /// True when the profile turns on an `editor`, `tools` or `leak-sampling` feature.
    pub fn is_dev_only(&self) -> bool {
        self.features.iter().any(|f| {
            let name = f.rsplit('/').next().unwrap_or(f);
            DEV_ONLY_FEATURES.contains(&name)
        })
    }

    /// The rules a profile keeps on its own: a shipping profile turns on no dev-only feature
    /// and keeps its symbols.
    pub fn check(&self) -> Result<(), String> {
        if self.ships && self.strip {
            // The linker's strip gives the binary another build id and leaves no symbol table,
            // so its crashes could never be read (TELE-06).
            return Err(format!(
                "profile {} ships, so it may not strip at link time: the packer publishes the \
                 binary's symbols and then strips it",
                self.name
            ));
        }
        if self.ships && self.is_dev_only() {
            return Err(format!(
                "profile {} ships, so it may not turn on an editor, tools or leak-sampling feature: {:?}",
                self.name, self.features
            ));
        }
        if self.codegen_units == 0 {
            return Err(format!("profile {}: codegen_units is 0", self.name));
        }
        Ok(())
    }

    /// The rule that needs the build's crates: a shipping server build links no `client` or
    /// `tool` crate, and no shipping build links a `service` crate. `closure` is each workspace
    /// crate the build reaches, with its side.
    pub fn check_closure(&self, closure: &[(String, String)]) -> Result<(), String> {
        if !self.ships {
            return Ok(());
        }
        let server = self.side == ProfileSide::Server;
        let wrong: Vec<String> = closure
            .iter()
            .filter(|(_, side)| {
                side == "service" || (server && (side == "client" || side == "tool"))
            })
            .map(|(name, side)| format!("{name} ({side})"))
            .collect();
        if wrong.is_empty() {
            Ok(())
        } else if server {
            Err(format!(
                "profile {} is a shipping server build, but it links {}",
                self.name,
                wrong.join(", ")
            ))
        } else {
            Err(format!(
                "profile {} is a shipping build, but it links {}",
                self.name,
                wrong.join(", ")
            ))
        }
    }

    /// The rule that needs the resolved feature graph (BUILD-16, BUILD-24): a shipping build
    /// turns on no dev-only or test-only feature of a workspace crate anywhere in its graph, not
    /// only in its own list, so a game crate that depends on `euc_diagnostics` with `tools`, on
    /// `euc_memory` with `leak-sampling` or on `euc_platform` with `test-net`, or turns one on
    /// from its own features, is refused ([`crate::check_shipped_features`], which runs `cargo
    /// tree` through `cargo_tree`). The error names each feature and what turned it on.
    pub fn check_features(
        &self,
        tree: &ShipTree,
        cargo_tree: impl FnMut(Vec<String>) -> Result<String, String>,
    ) -> Result<(), String> {
        if !self.ships {
            return Ok(());
        }
        crate::check_shipped_features(tree, cargo_tree)
            .map_err(|err| format!("profile {} ships: {err}", self.name))
    }

    /// The crates this build compiles: `packages` when given, else the profile's own.
    pub fn packages<'a>(&'a self, packages: &'a [String]) -> &'a [String] {
        if packages.is_empty() {
            &self.packages
        } else {
            packages
        }
    }

    /// Whether the linker strips this profile's binaries, building on a host whose
    /// `std::env::consts::OS` is `host_os`. A profile that strips says so. A shipping profile
    /// for a target other than Linux strips at link time too: the packer publishes and strips
    /// only ELF binaries (TELE-06), so a Mach-O or PE binary is not published, and the linker's
    /// strip keeps its symbol table out of the package until TELE-19. The target is the
    /// profile's `target`, or the host when it has none.
    pub fn strips_at_link(&self, host_os: &str) -> bool {
        if self.strip {
            return true;
        }
        let linux = match &self.target {
            Some(triple) => triple.contains("-linux"),
            None => host_os == "linux",
        };
        self.ships && !linux
    }

    /// The Cargo invocation for this profile. Profile options go in as `--config` overrides of
    /// Cargo's `release` profile, so the workspace manifest needs no profile tables.
    pub fn plan(
        &self,
        packages: &[String],
        settings: &BuildSettings,
        host: &BuildHost,
    ) -> CargoPlan {
        let mut args = vec!["build".to_string()];
        let release = self.opt_level != OptLevel::Zero;
        if release {
            args.push("--release".into());
        }
        let profile = if release { "release" } else { "dev" };
        let mut config = |key: &str, value: String| {
            args.push("--config".into());
            args.push(format!("profile.{profile}.{key}={value}"));
        };
        config(
            "opt-level",
            match self.opt_level {
                OptLevel::Zero => "0".into(),
                OptLevel::One => "1".into(),
                OptLevel::Two => "2".into(),
                OptLevel::Three => "3".into(),
                OptLevel::Size => "\"s\"".into(),
                OptLevel::SizeMin => "\"z\"".into(),
            },
        );
        config(
            "lto",
            match self.lto {
                Lto::Off => "false",
                Lto::Thin => "\"thin\"",
                Lto::Fat => "\"fat\"",
            }
            .into(),
        );
        config("codegen-units", self.codegen_units.to_string());
        config(
            "debug",
            match self.debug {
                DebugInfo::None => "0",
                DebugInfo::LineTables => "\"line-tables-only\"",
                DebugInfo::Full => "2",
            }
            .into(),
        );
        config(
            "strip",
            self.strips_at_link(std::env::consts::OS).to_string(),
        );
        if let Some(target) = &self.target {
            args.push("--target".into());
            args.push(target.clone());
        }
        let packages = self.packages(packages);
        if packages.is_empty() {
            args.push("--workspace".into());
        }
        for package in packages {
            args.push("-p".into());
            args.push(package.clone());
        }
        if self.no_default_features {
            args.push("--no-default-features".into());
        }
        if !self.features.is_empty() {
            args.push("--features".into());
            args.push(self.features.join(","));
        }
        let jobs = match settings.jobs {
            0 if host.ci => Some(host.cores.saturating_sub(2).max(1)),
            0 => None,
            n => Some(n),
        };
        if let Some(jobs) = jobs {
            args.push("-j".into());
            args.push(jobs.to_string());
        }
        let mut env = Vec::new();
        if settings.sccache && host.sccache_installed {
            env.push(("RUSTC_WRAPPER".into(), "sccache".into()));
        }
        let remap = if self.ships {
            host.paths.remap_flags()
        } else {
            Vec::new()
        };
        if !remap.is_empty() {
            // Encoded, so a folder with a space in its name stays one flag.
            let flags: Vec<String> = self.rustflags.iter().cloned().chain(remap).collect();
            env.push(("CARGO_ENCODED_RUSTFLAGS".into(), flags.join("\x1f")));
            // `cl.exe` has no documented prefix map, so an MSVC target's C and C++ code is built
            // with `clang-cl`, which takes Clang's (PKG-23); the packer's path check refuses a
            // binary whose C code still names a folder.
            let msvc = match &self.target {
                Some(triple) => triple.ends_with("-msvc"),
                None => cfg!(target_env = "msvc"),
            };
            let c_flags = if msvc {
                // `cc` reads `CC` and `CXX` (ring, zstd). The `cmake` crate passes `cc`'s
                // compiler to CMake on a Windows host only under Ninja: its default there is the
                // Visual Studio generator, which builds with the toolset's `cl.exe` whatever
                // `CC` says, so libopus and SDL3 would keep their folders. Ninja must be on
                // `PATH` (Visual Studio's CMake component ships it).
                env.push(("CC".into(), MSVC_C_COMPILER.into()));
                env.push(("CXX".into(), MSVC_C_COMPILER.into()));
                env.push(("CMAKE_GENERATOR".into(), MSVC_CMAKE_GENERATOR.into()));
                host.paths.msvc_c_flags()
            } else {
                host.paths.c_flags()
            };
            // Shell-quoted, read back by `cc` under `CC_SHELL_ESCAPED_FLAGS`.
            let quoted: Vec<String> = c_flags
                .iter()
                .map(|flag| format!("'{}'", flag.replace('\'', "'\\''")))
                .collect();
            let quoted = quoted.join(" ");
            env.push(("CFLAGS".into(), quoted.clone()));
            env.push(("CXXFLAGS".into(), quoted));
            env.push(("CC_SHELL_ESCAPED_FLAGS".into(), "1".into()));
        } else if !self.rustflags.is_empty() {
            env.push(("RUSTFLAGS".into(), self.rustflags.join(" ")));
        }
        CargoPlan { args, env }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_shipping_profile_runs_the_feature_check() {
        let packages = ["my_game".to_string()];
        let tree = ShipTree {
            packages: &packages,
            ..ShipTree::default()
        };
        let listing = "my_game v0.1.0 (/g)|default\neuc_platform v0.1.0 (/e)|test-net\n";
        let inverted =
            "0euc_platform v0.1.0 (/e)\n1euc_platform feature \"test-net\"\n2my_game v0.1.0 (/g)\n";
        let run = |args: Vec<String>| -> Result<String, String> {
            Ok(if args.contains(&"-i".to_string()) {
                inverted
            } else {
                listing
            }
            .to_string())
        };
        let err = profile("client-ship")
            .check_features(&tree, run)
            .unwrap_err();
        assert!(
            err.starts_with("profile client-ship ships: a shipped build of my_game"),
            "{err}"
        );
        assert!(
            err.contains("euc_platform/test-net (turned on by my_game)"),
            "{err}"
        );
        assert!(profile("dev")
            .check_features(&tree, |_| Err("a dev build runs no cargo tree".into()))
            .is_ok());
    }

    fn profiles() -> Vec<BuildProfile> {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        BuildProfile::load_all(&workspace).unwrap()
    }

    fn profile(name: &str) -> BuildProfile {
        profiles().into_iter().find(|p| p.name == name).unwrap()
    }

    const LAPTOP: BuildHost = BuildHost {
        ci: false,
        cores: 12,
        sccache_installed: false,
        paths: BuildPaths {
            home: None,
            rustup_home: None,
            cargo_home: None,
            workspace: None,
            target_dir: None,
        },
    };

    fn args(name: &str) -> String {
        profile(name)
            .plan(&[], &BuildSettings::default(), &LAPTOP)
            .args
            .join(" ")
    }

    #[test]
    fn golden_cargo_arguments_per_profile() {
        assert_eq!(
            args("client-ship"),
            "build --release --config profile.release.opt-level=3 \
             --config profile.release.lto=\"thin\" --config profile.release.codegen-units=1 \
             --config profile.release.debug=\"line-tables-only\" --config profile.release.strip=false \
             -p euc_client"
        );
        assert_eq!(
            args("server-ship"),
            "build --release --config profile.release.opt-level=3 \
             --config profile.release.lto=\"thin\" --config profile.release.codegen-units=16 \
             --config profile.release.debug=\"line-tables-only\" --config profile.release.strip=false \
             -p euc_gameplay"
        );
        assert_eq!(
            args("headless"),
            "build --release --config profile.release.opt-level=3 \
             --config profile.release.lto=false --config profile.release.codegen-units=16 \
             --config profile.release.debug=\"line-tables-only\" \
             --config profile.release.strip=false -p euc_engine_mcp"
        );
        assert_eq!(
            args("dev"),
            "build --config profile.dev.opt-level=0 --config profile.dev.lto=false \
             --config profile.dev.codegen-units=256 --config profile.dev.debug=2 \
             --config profile.dev.strip=false --workspace"
        );
    }

    #[test]
    fn a_game_crate_jobs_and_sccache_come_from_the_command_and_settings() {
        let ship = profile("client-ship");
        let ci = BuildHost {
            ci: true,
            cores: 16,
            sccache_installed: true,
            paths: BuildPaths::default(),
        };
        let plan = ship.plan(&["my_game".into()], &BuildSettings::default(), &ci);
        assert!(plan
            .args
            .ends_with(&["-p".into(), "my_game".into(), "-j".into(), "14".into()]));
        assert_eq!(plan.env, [("RUSTC_WRAPPER".into(), "sccache".into())]);
        let settings = BuildSettings {
            jobs: 3,
            sccache: false,
            ..BuildSettings::default()
        };
        let plan = ship.plan(&[], &settings, &ci);
        assert!(plan.args.ends_with(&["-j".into(), "3".into()]));
        assert!(plan.env.is_empty(), "sccache off");
        // Installed nowhere, sccache is skipped even when on.
        assert!(ship
            .plan(&[], &BuildSettings::default(), &LAPTOP)
            .env
            .is_empty());
        let values = Values::from_ron(r#"{ "build.jobs": 6, "build.sccache": false }"#).unwrap();
        assert_eq!(
            BuildSettings::from_values(&values),
            BuildSettings {
                jobs: 6,
                sccache: false,
                ..BuildSettings::default()
            }
        );
        // BUILD-10: the cache's limits, clamped to their ranges.
        let values = Values::from_ron(
            r#"{ "build.snapshot_keep": 5, "build.snapshot_max_gib": 0, "build.sccache_max_gib": 99999 }"#,
        )
        .unwrap();
        let s = BuildSettings::from_values(&values);
        assert_eq!(
            (s.snapshot_keep, s.snapshot_max_gib, s.sccache_max_gib),
            (5, 1, 4096)
        );
    }

    #[test]
    fn server_ship_with_client_crate_refused() {
        let server = profile("server-ship");
        let closure = vec![
            ("euc_gameplay".to_string(), "shared".to_string()),
            ("euc_ecs".to_string(), "shared".to_string()),
        ];
        server.check_closure(&closure).unwrap();
        let mut bad = closure.clone();
        bad.push(("euc_renderer".into(), "client".into()));
        let err = server.check_closure(&bad).unwrap_err();
        assert!(err.contains("euc_renderer (client)"), "{err}");
        // A client build may link client crates.
        profile("client-ship").check_closure(&bad).unwrap();
    }

    #[test]
    fn shipping_build_with_service_crate_refused() {
        let svc = vec![
            ("euc_ecs".to_string(), "shared".to_string()),
            ("euc_online_svc".to_string(), "service".to_string()),
        ];
        for name in ["server-ship", "client-ship"] {
            let err = profile(name).check_closure(&svc).unwrap_err();
            assert!(err.contains("euc_online_svc (service)"), "{name}: {err}");
        }
        for p in profiles().iter().filter(|p| !p.ships) {
            p.check_closure(&svc).unwrap();
        }
    }

    /// TELE-06 (review F1): a shipping profile strips at link time for every target but Linux,
    /// whose binaries the packer publishes and strips itself.
    #[test]
    fn a_shipping_build_for_another_target_strips_at_link_time() {
        let all = profiles();
        let ship = all.iter().find(|p| p.name == "client-ship").unwrap();
        let dev = all.iter().find(|p| !p.ships).unwrap();
        assert!(!ship.strips_at_link("linux"));
        assert!(ship.strips_at_link("macos"));
        assert!(ship.strips_at_link("windows"));
        assert!(!dev.strips_at_link("macos"));
        let mut target = ship.clone();
        for (triple, strips) in [
            ("x86_64-unknown-linux-gnu", false),
            ("aarch64-unknown-linux-musl", false),
            ("aarch64-apple-darwin", true),
            ("x86_64-pc-windows-msvc", true),
        ] {
            target.target = Some(triple.into());
            assert_eq!(target.strips_at_link("linux"), strips, "{triple}");
            assert_eq!(target.strips_at_link("macos"), strips, "{triple}");
            let plan = target.plan(&[], &BuildSettings::default(), &LAPTOP);
            let arg = format!("profile.release.strip={strips}");
            assert!(plan.args.contains(&arg), "{triple}: {:?}", plan.args);
        }
    }

    /// PKG-15: a shipping build remaps the machine's folders, least specific first, so a
    /// person's user name never reaches a binary; a dev build keeps its paths.
    #[test]
    fn a_shipping_build_remaps_the_build_machines_folders() {
        let host = BuildHost {
            paths: BuildPaths {
                home: Some("/home/ana".into()),
                rustup_home: Some("/home/ana/.rustup".into()),
                cargo_home: Some("/home/ana/.cargo/".into()),
                workspace: Some("/home/ana/my game".into()),
                target_dir: Some("/scratch/target".into()),
            },
            ..LAPTOP
        };
        let plan = profile("client-ship").plan(&[], &BuildSettings::default(), &host);
        let (key, flags) = plan
            .env
            .iter()
            .find(|(key, _)| key == "CARGO_ENCODED_RUSTFLAGS")
            .expect("a shipping plan remaps");
        assert_eq!(key, "CARGO_ENCODED_RUSTFLAGS");
        assert_eq!(
            flags.split('\x1f').collect::<Vec<_>>(),
            [
                "--remap-path-prefix=/home/ana=/home",
                "--remap-path-prefix=/home/ana/.rustup=/rustup",
                "--remap-path-prefix=/home/ana/.cargo=/cargo",
                "--remap-path-prefix=/home/ana/my game=/build",
                "--remap-path-prefix=/scratch/target=/target",
            ]
        );
        // C and C++ build scripts get the same mappings, quoted for `cc`.
        let cflags = plan.env.iter().find(|(key, _)| key == "CFLAGS").unwrap();
        assert!(cflags.1.starts_with("'-ffile-prefix-map=/home/ana=/home' "));
        assert!(cflags
            .1
            .contains("'-ffile-prefix-map=/home/ana/my game=/build'"));
        assert!(plan
            .env
            .contains(&("CC_SHELL_ESCAPED_FLAGS".into(), "1".into())));
        assert!(plan.env.iter().any(|(key, _)| key == "CXXFLAGS"));
        let mut windows = profile("client-ship");
        windows.target = Some("x86_64-pc-windows-msvc".into());
        let plan = windows.plan(&[], &BuildSettings::default(), &host);
        // PKG-23: an MSVC target's C code is built with clang-cl, whose `/clang:` pass-through
        // takes the prefix map.
        assert!(plan.env.contains(&("CC".into(), "clang-cl".into())));
        assert!(plan.env.contains(&("CXX".into(), "clang-cl".into())));
        // And CMake builds (libopus, SDL3) get it too: under the Visual Studio generator the
        // `cmake` crate would leave CMake on `cl.exe` (review B1).
        assert!(plan
            .env
            .contains(&("CMAKE_GENERATOR".into(), "Ninja".into())));
        let cflags = plan.env.iter().find(|(key, _)| key == "CFLAGS").unwrap();
        assert!(cflags
            .1
            .starts_with("'/clang:-ffile-prefix-map=/home/ana=/home' "));
        assert!(cflags
            .1
            .contains("'/clang:-ffile-prefix-map=/home/ana/my game=/build'"));
        assert!(plan
            .env
            .contains(&("CC_SHELL_ESCAPED_FLAGS".into(), "1".into())));
        let linux = profile("client-ship").plan(&[], &BuildSettings::default(), &host);
        assert!(
            !linux
                .env
                .iter()
                .any(|(key, _)| key == "CC" || key == "CXX" || key == "CMAKE_GENERATOR"),
            "GCC and Clang keep the machine's compiler"
        );
        assert!(!plan.env.iter().any(|(key, _)| key == "RUSTFLAGS"));
        // A profile's own flags come first.
        let mut flagged = profile("server-ship");
        flagged.rustflags = vec!["-Ctarget-cpu=x86-64-v2".into()];
        let plan = flagged.plan(&[], &BuildSettings::default(), &host);
        let flags = &plan
            .env
            .iter()
            .find(|(k, _)| k == "CARGO_ENCODED_RUSTFLAGS")
            .unwrap()
            .1;
        assert!(flags.starts_with("-Ctarget-cpu=x86-64-v2\x1f--remap-path-prefix=/home/ana=/home"));
        // A dev build is left alone, and so is a home that is the root.
        let dev = profile("dev").plan(&[], &BuildSettings::default(), &host);
        assert!(dev.env.is_empty(), "{:?}", dev.env);
        let root = BuildPaths {
            home: Some("/".into()),
            ..BuildPaths::default()
        };
        assert!(root.remap_flags().is_empty());
    }

    /// TELE-06: a binary stripped by the linker has another build id and no table to publish.
    #[test]
    fn shipping_profiles_keep_their_symbols_for_the_packer() {
        for p in profiles().iter().filter(|p| p.ships) {
            assert!(!p.strip, "{} strips at link time", p.name);
        }
        let mut ship = profile("server-ship");
        ship.strip = true;
        assert!(ship
            .check()
            .unwrap_err()
            .contains("may not strip at link time"));
        let mut dev = profile("dev");
        dev.strip = true;
        dev.check().unwrap();
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ci/profiles.ron"),
        )
        .unwrap();
        // `client-ship` is the third profile in the file.
        let parts: Vec<&str> = text.splitn(4, "strip: false").collect();
        assert_eq!(parts.len(), 4);
        let stripped = format!(
            "{}strip: false{}strip: false{}strip: true{}",
            parts[0], parts[1], parts[2], parts[3]
        );
        assert_ne!(stripped, text);
        assert!(BuildProfile::parse_all(&stripped).is_err());
    }

    #[test]
    fn shipping_profiles_refuse_editor_and_tools() {
        for p in profiles().iter().filter(|p| p.ships) {
            assert!(!p.is_dev_only(), "{}", p.name);
        }
        let mut ship = profile("client-ship");
        ship.features = vec!["euc_client/tools".into()];
        assert!(ship
            .check()
            .unwrap_err()
            .contains("editor, tools or leak-sampling"));
        ship.features = vec!["euc_memory/leak-sampling".into()];
        assert!(ship.check().is_err());
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ci/profiles.ron"),
        )
        .unwrap()
        .replacen("features: [],\n            opt_level: Three,\n            lto: Thin,\n            codegen_units: 1", "features: [\"editor\"],\n            opt_level: Three,\n            lto: Thin,\n            codegen_units: 1", 1);
        assert!(BuildProfile::parse_all(&text).is_err());
    }
}
