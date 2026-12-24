//! What a module says about itself, and what the host allows it.

use std::collections::BTreeSet;

use euc_script::wit::{CapabilityGroup, WIT_PACKAGE};
use euc_script::ApiVersion;
use serde::{Deserialize, Serialize};

use crate::error::short;
use crate::WasmError;

/// The largest manifest the host reads, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 64 << 10;
/// The most systems one module may list.
pub const MAX_SYSTEMS: usize = 16;

fn yes() -> bool {
    true
}

/// A module's `manifest.ron`:
///
/// ```ron
/// (
///     id: "wind-chimes",
///     name: "Wind chimes",
///     version: "1.0.0",
///     api: "euc:game@0.1",
///     capabilities: ["ecs-read"],
///     systems: ["chime"],
///     memory_mb: Some(16),
/// )
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The API the module was built against, `euc:game@MAJOR.MINOR`.
    pub api: String,
    /// The groups the module asks for. Only those its grant also holds are linked.
    #[serde(default)]
    pub capabilities: BTreeSet<CapabilityGroup>,
    /// The module's systems, 1 to [`MAX_SYSTEMS`], each name once. They run in this order, and a
    /// system's index is the `system` its `run-system` is given.
    pub systems: Vec<String>,
    /// A memory cap below `script.wasm.max_memory_mb`. More than the setting is refused.
    #[serde(default)]
    pub memory_mb: Option<u32>,
    /// Always true for now: a module limited by time instead of fuel is SCRIPT-34.
    #[serde(default = "yes")]
    pub deterministic: bool,
}

impl ModManifest {
    /// Reads and checks a manifest.
    pub fn from_ron(text: &str) -> Result<Self, WasmError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(WasmError::Manifest(format!(
                "it is {} bytes, more than the {MAX_MANIFEST_BYTES} allowed",
                text.len()
            )));
        }
        let manifest: Self =
            ron::from_str(text).map_err(|err| WasmError::Manifest(short(&err.to_string())))?;
        manifest.check()?;
        Ok(manifest)
    }

    /// Every rule a manifest must meet, for one built in code too.
    pub(crate) fn check(&self) -> Result<ApiVersion, WasmError> {
        let bad = |why: String| Err(WasmError::Manifest(why));
        for (field, text) in [
            ("id", &self.id),
            ("name", &self.name),
            ("version", &self.version),
        ]
        .into_iter()
        .chain(self.systems.iter().map(|system| ("a system", system)))
        {
            if text.trim().is_empty() {
                return bad(format!("{field} is empty"));
            }
            if text.chars().any(char::is_control) {
                return bad(format!("{field} holds a control character"));
            }
        }
        if self.systems.is_empty() || self.systems.len() > MAX_SYSTEMS {
            return bad(format!(
                "it lists {} systems; a module has 1 to {MAX_SYSTEMS}",
                self.systems.len()
            ));
        }
        let mut seen = BTreeSet::new();
        if let Some(twice) = self.systems.iter().find(|system| !seen.insert(*system)) {
            return bad(format!("system `{}` is listed twice", short(twice)));
        }
        if self.memory_mb == Some(0) {
            return bad("memory_mb is 0".into());
        }
        if !self.deterministic {
            return bad("deterministic: false is not supported yet (SCRIPT-34)".into());
        }
        parse_api(&self.api).ok_or_else(|| {
            WasmError::Manifest(format!(
                "api `{}` is not `{WIT_PACKAGE}@MAJOR.MINOR`",
                short(&self.api)
            ))
        })
    }
}

/// `MAJOR.MINOR` as numbers, digits only and without leading zeros, so a version has one form.
pub(crate) fn parse_version(text: &str) -> Option<ApiVersion> {
    let number = |digits: &str| {
        let plain = digits.bytes().all(|b| b.is_ascii_digit())
            && (digits.len() == 1 || !digits.starts_with('0'));
        plain.then(|| digits.parse::<u16>().ok()).flatten()
    };
    let (major, minor) = text.split_once('.')?;
    Some(ApiVersion::new(number(major)?, number(minor)?))
}

fn parse_api(api: &str) -> Option<ApiVersion> {
    parse_version(api.strip_prefix(WIT_PACKAGE)?.strip_prefix('@')?)
}

/// The capability groups a player, a server or a policy allows one module. A group covers every
/// function in it: grants for single components come with SCRIPT-08's query views.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityGrant(pub BTreeSet<CapabilityGroup>);

#[cfg(test)]
mod tests {
    use super::*;

    fn text(rest: &str) -> String {
        format!(r#"(id: "a", name: "A", version: "1.0", api: "euc:game@0.1", {rest})"#)
    }

    fn refused(rest: &str) -> String {
        match ModManifest::from_ron(&text(rest)) {
            Err(WasmError::Manifest(why)) => why,
            other => panic!("{rest}: {other:?}"),
        }
    }

    #[test]
    fn a_manifest_reads_with_its_defaults() {
        let manifest = ModManifest::from_ron(&text(r#"systems: ["go"]"#)).unwrap();
        assert!(manifest.deterministic);
        assert!(manifest.capabilities.is_empty());
        assert_eq!(manifest.memory_mb, None);
        assert_eq!(manifest.check(), Ok(ApiVersion::new(0, 1)));
        let manifest = ModManifest::from_ron(&text(
            r#"systems: ["go"], capabilities: ["log", "ecs-read"], memory_mb: Some(16)"#,
        ))
        .unwrap();
        assert_eq!(
            manifest.capabilities,
            BTreeSet::from([CapabilityGroup::EcsRead, CapabilityGroup::Log])
        );
        // It is written back in the form it is read in.
        let written = ron::to_string(&manifest).unwrap();
        assert_eq!(ModManifest::from_ron(&written).unwrap(), manifest);
    }

    #[test]
    fn bad_manifests_are_refused() {
        assert!(refused(r#"systems: []"#).contains("1 to 16"));
        assert!(refused(r#"systems: ["a", "b", "a"]"#).contains("`a` is listed twice"));
        let many: Vec<String> = (0..17).map(|i| format!("\"s{i}\"")).collect();
        assert!(refused(&format!("systems: [{}]", many.join(","))).contains("17 systems"));
        assert!(refused(r#"systems: [""]"#).contains("empty"));
        assert!(refused("systems: [\"a\\nb\"]").contains("control character"));
        assert!(refused(r#"systems: ["a"], deterministic: false"#).contains("SCRIPT-34"));
        assert!(refused(r#"systems: ["a"], memory_mb: Some(0)"#).contains("memory_mb"));
        assert!(
            refused(r#"systems: ["a"], capabilities: ["wasi"]"#).contains("not a capability group")
        );
        assert!(refused(r#"systems: ["a"], filesystem: true"#).contains("filesystem"));
    }

    #[test]
    fn api_versions_have_one_form() {
        for bad in [
            "euc:game",
            "euc:game@1",
            "euc:game@0.1.0",
            "euc:game@00.1",
            "euc:game@+0.1",
            "euc:game@0.",
            "wasi:cli@0.1",
            "euc:game@0.65536",
        ] {
            assert_eq!(parse_api(bad), None, "{bad}");
        }
        assert_eq!(parse_api("euc:game@12.3"), Some(ApiVersion::new(12, 3)));
    }

    #[test]
    fn an_oversized_manifest_is_refused_unread() {
        let big = format!("{}{}", " ".repeat(MAX_MANIFEST_BYTES), "(");
        assert!(matches!(
            ModManifest::from_ron(&big),
            Err(WasmError::Manifest(why)) if why.contains("allowed")
        ));
    }
}
