//! Where a package is allowed to run.

use serde::{Deserialize, Serialize};

/// A desktop operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PcOs {
    Windows,
    Linux,
    Macos,
}

/// A CPU architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// How a PC build reaches players.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PcStore {
    /// A signed archive people download and unpack.
    Sideload,
    /// A Steam-class store: a depot content folder and the store's build scripts.
    Steam,
    /// An Epic-class store. No adapter yet.
    Epic,
    /// The studio's own launcher: the chunk store and the signed manifest.
    FirstParty,
}

/// Where a build is allowed to run. The rustc triple is the one the matching build profile
/// uses; consoles and streaming hosts arrive with their phases.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlatformTarget {
    Pc {
        os: PcOs,
        arch: Arch,
        store: PcStore,
    },
    DedicatedServer {
        arch: Arch,
    },
}

impl PlatformTarget {
    pub fn pc(os: PcOs, arch: Arch, store: PcStore) -> Self {
        Self::Pc { os, arch, store }
    }

    /// The PC target of the computer this runs on, when it is one this crate knows.
    pub fn host(store: PcStore) -> Option<Self> {
        Some(Self::pc(PcOs::host()?, Arch::host()?, store))
    }

    /// A dedicated server target by name: `linux-server` (this machine's CPU, else x86_64),
    /// `linux-server-x86_64` or `linux-server-arm64`.
    pub fn parse_server(text: &str) -> Option<Self> {
        let arch = match text.strip_prefix("linux-server")? {
            "" => Arch::host().unwrap_or(Arch::X86_64),
            "-x86_64" | "-amd64" => Arch::X86_64,
            "-arm64" | "-aarch64" => Arch::Aarch64,
            _ => return None,
        };
        Some(Self::DedicatedServer { arch })
    }

    /// rustc triple of the matching build profile.
    pub fn triple(&self) -> &'static str {
        match (self.os(), self.arch()) {
            (PcOs::Windows, Arch::X86_64) => "x86_64-pc-windows-msvc",
            (PcOs::Windows, Arch::Aarch64) => "aarch64-pc-windows-msvc",
            (PcOs::Linux, Arch::X86_64) => "x86_64-unknown-linux-gnu",
            (PcOs::Linux, Arch::Aarch64) => "aarch64-unknown-linux-gnu",
            (PcOs::Macos, Arch::X86_64) => "x86_64-apple-darwin",
            (PcOs::Macos, Arch::Aarch64) => "aarch64-apple-darwin",
        }
    }

    pub fn os(&self) -> PcOs {
        match self {
            Self::Pc { os, .. } => *os,
            Self::DedicatedServer { .. } => PcOs::Linux,
        }
    }

    pub fn arch(&self) -> Arch {
        match self {
            Self::Pc { arch, .. } | Self::DedicatedServer { arch } => *arch,
        }
    }

    pub fn store(&self) -> Option<PcStore> {
        match self {
            Self::Pc { store, .. } => Some(*store),
            Self::DedicatedServer { .. } => None,
        }
    }

    /// The same target for another store.
    pub fn with_store(self, store: PcStore) -> Self {
        match self {
            Self::Pc { os, arch, .. } => Self::Pc { os, arch, store },
            other => other,
        }
    }

    /// Short name for file names, such as `linux-x86_64` or `server-linux-x86_64`.
    pub fn tag(&self) -> String {
        let base = format!("{}-{}", self.os().as_str(), self.arch().as_str());
        match self {
            Self::Pc { .. } => base,
            Self::DedicatedServer { .. } => format!("server-{base}"),
        }
    }

    /// `.exe` on Windows, nothing elsewhere.
    pub fn exe_suffix(&self) -> &'static str {
        if self.os() == PcOs::Windows {
            ".exe"
        } else {
            ""
        }
    }
}

impl PcOs {
    pub fn host() -> Option<Self> {
        if cfg!(target_os = "windows") {
            Some(Self::Windows)
        } else if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::Macos)
        } else {
            None
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "windows" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            "macos" => Some(Self::Macos),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Macos => "macos",
        }
    }
}

impl Arch {
    pub fn host() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Aarch64)
        } else {
            None
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }
}

impl PcStore {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "sideload" => Some(Self::Sideload),
            "steam" => Some(Self::Steam),
            "epic" => Some(Self::Epic),
            "first-party" | "firstparty" => Some(Self::FirstParty),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sideload => "sideload",
            Self::Steam => "steam",
            Self::Epic => "epic",
            Self::FirstParty => "first-party",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_map_to_triples_tags_and_suffixes() {
        let windows = PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Steam);
        assert_eq!(windows.triple(), "x86_64-pc-windows-msvc");
        assert_eq!(windows.exe_suffix(), ".exe");
        assert_eq!(windows.tag(), "windows-x86_64");
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        assert_eq!(mac.triple(), "aarch64-apple-darwin");
        assert_eq!(mac.exe_suffix(), "");
        let server = PlatformTarget::DedicatedServer { arch: Arch::X86_64 };
        assert_eq!(server.triple(), "x86_64-unknown-linux-gnu");
        assert_eq!(server.tag(), "server-linux-x86_64");
        assert_eq!(server.store(), None);
        assert_eq!(
            windows.with_store(PcStore::Sideload).store(),
            Some(PcStore::Sideload)
        );
        for os in ["windows", "linux", "macos"] {
            assert_eq!(PcOs::parse(os).unwrap().as_str(), os);
        }
        for store in ["sideload", "steam", "epic", "first-party"] {
            assert_eq!(PcStore::parse(store).unwrap().as_str(), store);
        }
        assert_eq!(Arch::parse("riscv64"), None);
    }
}
