//! Remote config: a signed document of cvar overrides, fetched, checked and cached.
//!
//! The document is RON. It travels inside an envelope with an ed25519 signature over the
//! document's exact bytes; the client checks it against the build's trusted key before reading
//! a single entry. A generation older than (or equal to) the cached one is ignored. Locked
//! cvars (hit registration, damage, economy amounts) are never applied, and a value that fails
//! its setting's type or range is ignored and reported. The last good envelope is cached on disk
//! and checked again when it is loaded.

use std::collections::BTreeSet;
use std::path::PathBuf;

use ed25519_dalek::{Signature, VerifyingKey};
use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

use crate::event::{BuildId, TelemetryAccount};
use crate::policy::valid_region;
use crate::upload::{Request, Transport, CONFIG_PATH};
use crate::TelemetryError;

/// Cvars a remote config document may never set.
pub const LOCKED_CVARS: [&str; 5] = [
    "netcode.max_rewind_ms",
    "gameplay.competitive",
    "telemetry.consent",
    // Accepting dev connect tokens is never a remote-config change (TRAN-04).
    "net.allow_insecure",
    // Which addresses may claim a player's address is the deployment's, never remote config's
    // (TRAN-35; reviews/tran35-relay-framing-ruling.md C7).
    "net.trusted_gateways",
];

/// One override.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigEntry {
    pub cvar: String,
    pub value: SettingValue,
    /// The share of accounts that get the value, 0 to 100.
    #[serde(default = "hundred")]
    pub rollout_percent: u8,
    /// Only sessions in this region, when set.
    #[serde(default)]
    pub region: Option<String>,
    /// Retired (TELE-26): a release id is content-derived and has no order, so "at least this
    /// id" matched almost every build. An entry that still carries it is ignored, with a reason
    /// naming [`ConfigEntry::builds`]; the field stays readable so a document written for older
    /// builds is not refused whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_min: Option<u64>,
    /// Only these releases, when not empty: release ids as 32 hex digits, the installed
    /// manifest's `build_id` (`euc_package::BuildId::to_hex`), from the publish records. "This
    /// release and later" is the list of releases shipped since, which the config tool keeps.
    /// A development build (release id 0, `dev`) is never named, so it gets no such entry.
    /// Builds before TELE-26 refuse a document that carries it, so a game names releases only
    /// once no live build predates TELE-26.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub builds: Vec<String>,
}

/// The most releases one entry may name.
pub const MAX_ENTRY_BUILDS: usize = 256;

/// Why an entry's release list is unusable, or `None` when it is fine.
fn builds_problem(entry: &ConfigEntry) -> Option<String> {
    if entry.build_min.is_some() {
        return Some(
            "build_min has no order (release ids are content-derived): name the releases in \
             `builds`"
                .into(),
        );
    }
    if entry.builds.len() > MAX_ENTRY_BUILDS {
        return Some(format!("more than {MAX_ENTRY_BUILDS} builds"));
    }
    entry
        .builds
        .iter()
        .find(|b| b.len() != 32 || !b.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
        .map(|b| format!("build {b:?} is not a release id (32 lowercase hex digits)"))
}

fn hundred() -> u8 {
    100
}

/// A config document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteConfig {
    pub generation: u64,
    pub entries: Vec<ConfigEntry>,
    /// The residency regions where a minimal crash report may be sent before the player chooses
    /// (TELE-14). Each is a region id ([`valid_region`]), or the whole document is refused.
    /// Empty or missing means no region. Builds before TELE-14 refuse a document that carries
    /// it, so a game lists a region only once no live build predates TELE-14, and only after
    /// that region's signed policy entry turns `crashes_without_consent` on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crashes_without_consent: Vec<String>,
}

/// The envelope on the wire and in the cache: the document text and its signature in hex.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedConfig {
    pub document: String,
    pub signature: String,
}

impl SignedConfig {
    /// Signs a document with an ed25519 seed. For the config service and tests; the seed never
    /// ships in a client.
    pub fn sign(doc: &RemoteConfig, seed: &[u8; 32]) -> Result<SignedConfig, TelemetryError> {
        use ed25519_dalek::Signer;
        let document = ron::to_string(doc).map_err(|e| TelemetryError::Config(e.to_string()))?;
        let key = ed25519_dalek::SigningKey::from_bytes(seed);
        let signature = key.sign(document.as_bytes()).to_bytes();
        Ok(SignedConfig {
            document,
            signature: hex(&signature),
        })
    }

    /// The envelope as bytes (RON).
    pub fn to_bytes(&self) -> Result<Vec<u8>, TelemetryError> {
        ron::to_string(self)
            .map(String::into_bytes)
            .map_err(|e| TelemetryError::Config(e.to_string()))
    }

    /// Reads an envelope and checks its signature with `trusted`, returning the document.
    pub fn verify(bytes: &[u8], trusted: &[u8; 32]) -> Result<RemoteConfig, TelemetryError> {
        let text = std::str::from_utf8(bytes).map_err(|_| TelemetryError::BadSignature)?;
        let env: SignedConfig = ron::from_str(text).map_err(|_| TelemetryError::BadSignature)?;
        let sig: [u8; 64] = unhex(&env.signature)
            .and_then(|b| b.try_into().ok())
            .ok_or(TelemetryError::BadSignature)?;
        let key = VerifyingKey::from_bytes(trusted).map_err(|_| TelemetryError::BadSignature)?;
        key.verify_strict(env.document.as_bytes(), &Signature::from_bytes(&sig))
            .map_err(|_| TelemetryError::BadSignature)?;
        let doc: RemoteConfig =
            ron::from_str(&env.document).map_err(|e| TelemetryError::Config(e.to_string()))?;
        if let Some(bad) = doc
            .crashes_without_consent
            .iter()
            .find(|r| !valid_region(r))
        {
            return Err(TelemetryError::Config(format!(
                "crashes_without_consent: {bad:?} is not a region id"
            )));
        }
        Ok(doc)
    }
}

/// The public key for an ed25519 seed (for tests and the service's key tooling).
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Which bucket (0 to 99) an account falls in for an id: a cvar for rollouts, an experiment id
/// for experiments. Stable for the life of the account and the id.
pub fn rollout_bucket(account: TelemetryAccount, id: &str) -> u8 {
    // FNV-1a, 64-bit: fixed, portable and fast.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in account.0.to_le_bytes().iter().chain(id.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h % 100) as u8
}

/// What accepting a document did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApplyReport {
    pub generation: u64,
    /// Entries kept.
    pub kept: Vec<String>,
    /// Entries ignored, with the reason.
    pub ignored: Vec<(String, String)>,
}

/// The last good document, its cache file and the locked cvars.
#[derive(Clone, Debug)]
pub struct ConfigCache {
    trusted: [u8; 32],
    path: Option<PathBuf>,
    current: Option<RemoteConfig>,
    locked: BTreeSet<String>,
}

impl ConfigCache {
    /// A cache that trusts `trusted` (the build's config key) and keeps the last good envelope at
    /// `path` when given. [`LOCKED_CVARS`] are locked.
    pub fn new(trusted: [u8; 32], path: Option<PathBuf>) -> Self {
        Self {
            trusted,
            path,
            current: None,
            locked: LOCKED_CVARS.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// Locks one more cvar (a registry marked `live_ops: locked`).
    pub fn lock(&mut self, cvar: &str) {
        self.locked.insert(cvar.to_string());
    }

    pub fn is_locked(&self, cvar: &str) -> bool {
        self.locked.contains(cvar)
    }

    /// The document in force.
    pub fn current(&self) -> Option<&RemoteConfig> {
        self.current.as_ref()
    }

    /// Whether the document in force, verified this run (from the network or by
    /// [`ConfigCache::load_cached`]), lists `region` in `crashes_without_consent`. No document,
    /// or an empty region, is false.
    pub fn crashes_without_consent(&self, region: &str) -> bool {
        !region.is_empty()
            && self
                .current
                .as_ref()
                .is_some_and(|d| d.crashes_without_consent.iter().any(|r| r == region))
    }

    /// Every region in the held document's `crashes_without_consent`; none without a document.
    pub fn crashes_without_consent_regions(&self) -> Vec<String> {
        self.current
            .as_ref()
            .map(|d| d.crashes_without_consent.clone())
            .unwrap_or_default()
    }

    pub fn generation(&self) -> u64 {
        self.current.as_ref().map_or(0, |c| c.generation)
    }

    /// Loads the cached envelope, checking its signature again. `Ok(None)` with no cache.
    pub fn load_cached(
        &mut self,
        validate: impl Fn(&str, &SettingValue) -> Result<(), String>,
    ) -> Result<Option<ApplyReport>, TelemetryError> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(TelemetryError::Io {
                    path: path.display().to_string(),
                    message: e.to_string(),
                })
            }
        };
        let doc = SignedConfig::verify(&bytes, &self.trusted)?;
        Ok(Some(self.apply(doc, validate)))
    }

    /// Accepts an envelope from the network: checks the signature and the generation, drops
    /// locked and invalid entries, keeps the rest and caches the envelope.
    pub fn accept(
        &mut self,
        bytes: &[u8],
        validate: impl Fn(&str, &SettingValue) -> Result<(), String>,
    ) -> Result<ApplyReport, TelemetryError> {
        let doc = SignedConfig::verify(bytes, &self.trusted)?;
        if self.current.is_some() && doc.generation <= self.generation() {
            return Err(TelemetryError::StaleConfig {
                got: doc.generation,
                have: self.generation(),
            });
        }
        let report = self.apply(doc, validate);
        if let Some(path) = &self.path {
            let io = |e: std::io::Error| TelemetryError::Io {
                path: path.display().to_string(),
                message: e.to_string(),
            };
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io)?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes).map_err(io)?;
            std::fs::rename(&tmp, path).map_err(io)?;
        }
        Ok(report)
    }

    fn apply(
        &mut self,
        mut doc: RemoteConfig,
        validate: impl Fn(&str, &SettingValue) -> Result<(), String>,
    ) -> ApplyReport {
        let mut report = ApplyReport {
            generation: doc.generation,
            ..ApplyReport::default()
        };
        doc.entries.retain(|e| {
            let why = if self.locked.contains(&e.cvar) {
                Some("locked: live ops may not change it".to_string())
            } else if e.rollout_percent > 100 {
                Some("rollout above 100%".to_string())
            } else if let Some(why) = builds_problem(e) {
                Some(why)
            } else {
                validate(&e.cvar, &e.value).err()
            };
            match why {
                Some(why) => {
                    report.ignored.push((e.cvar.clone(), why));
                    false
                }
                None => {
                    report.kept.push(e.cvar.clone());
                    true
                }
            }
        });
        self.current = Some(doc);
        report
    }

    /// The overrides for one account, region and build, in document order (a later entry for the
    /// same cvar wins when applied in order).
    pub fn values(
        &self,
        account: Option<TelemetryAccount>,
        region: &str,
        build: BuildId,
    ) -> Vec<(String, SettingValue)> {
        let Some(doc) = &self.current else {
            return Vec::new();
        };
        doc.entries
            .iter()
            .filter(|e| e.region.as_deref().is_none_or(|r| r == region))
            .filter(|e| {
                e.builds.is_empty()
                    || (build.0 != 0 && e.builds.iter().any(|b| *b == format!("{:032x}", build.0)))
            })
            .filter(|e| {
                e.rollout_percent >= 100
                    || account.is_some_and(|a| rollout_bucket(a, &e.cvar) < e.rollout_percent)
            })
            .map(|e| (e.cvar.clone(), e.value.clone()))
            .collect()
    }

    /// Fetches the document from the ingest service and accepts it.
    pub fn fetch(
        &mut self,
        transport: &mut dyn Transport,
        validate: impl Fn(&str, &SettingValue) -> Result<(), String>,
    ) -> Result<ApplyReport, TelemetryError> {
        let response = transport.send(&Request::get(CONFIG_PATH))?;
        if !response.ok() {
            return Err(TelemetryError::Transport(format!(
                "config fetch answered {}",
                response.status
            )));
        }
        self.accept(&response.body, validate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: [u8; 32] = [7; 32];

    fn doc(generation: u64) -> RemoteConfig {
        RemoteConfig {
            generation,
            crashes_without_consent: Vec::new(),
            entries: vec![
                ConfigEntry {
                    cvar: "r.test".into(),
                    value: SettingValue::Int(3),
                    rollout_percent: 100,
                    region: None,
                    build_min: None,
                    builds: Vec::new(),
                },
                ConfigEntry {
                    cvar: "netcode.max_rewind_ms".into(),
                    value: SettingValue::Int(400),
                    rollout_percent: 100,
                    region: None,
                    build_min: None,
                    builds: Vec::new(),
                },
                ConfigEntry {
                    cvar: "r.rollout".into(),
                    value: SettingValue::Bool(true),
                    rollout_percent: 10,
                    region: Some("oce".into()),
                    build_min: None,
                    builds: Vec::new(),
                },
            ],
        }
    }

    fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn a_bad_signature_is_ignored_and_a_locked_cvar_is_refused() {
        let signed = SignedConfig::sign(&doc(1), &SEED).unwrap();
        let mut cache = ConfigCache::new(public_key(&SEED), None);
        let other = ConfigCache::new(public_key(&[8; 32]), None);
        assert!(matches!(
            other.clone().accept(&signed.to_bytes().unwrap(), ok),
            Err(TelemetryError::BadSignature)
        ));
        let mut tampered = signed.clone();
        tampered.document = tampered.document.replace("400", "900");
        assert!(matches!(
            cache.accept(&tampered.to_bytes().unwrap(), ok),
            Err(TelemetryError::BadSignature)
        ));
        let report = cache.accept(&signed.to_bytes().unwrap(), ok).unwrap();
        assert_eq!(report.kept, ["r.test", "r.rollout"]);
        assert_eq!(report.ignored[0].0, "netcode.max_rewind_ms");
        assert!(matches!(
            cache.accept(&signed.to_bytes().unwrap(), ok),
            Err(TelemetryError::StaleConfig { .. })
        ));
    }

    #[test]
    fn invalid_values_are_reported_and_the_cache_is_reloaded() {
        let dir = std::env::temp_dir().join(format!("euc-tel-config-{}", std::process::id()));
        let path = dir.join("config.ron");
        let signed = SignedConfig::sign(&doc(4), &SEED).unwrap();
        let mut cache = ConfigCache::new(public_key(&SEED), Some(path.clone()));
        let report = cache
            .accept(&signed.to_bytes().unwrap(), |k, _| {
                if k == "r.test" {
                    Err("out of range".into())
                } else {
                    Ok(())
                }
            })
            .unwrap();
        assert_eq!(report.ignored.len(), 2);
        let mut again = ConfigCache::new(public_key(&SEED), Some(path.clone()));
        let loaded = again.load_cached(ok).unwrap().unwrap();
        assert_eq!(loaded.generation, 4);
        std::fs::write(&path, b"(document: \"x\", signature: \"00\")").unwrap();
        assert!(
            again.load_cached(ok).is_err(),
            "a tampered cache is refused"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rollout_is_stable_and_close_to_its_percent() {
        let signed = SignedConfig::sign(&doc(1), &SEED).unwrap();
        let mut cache = ConfigCache::new(public_key(&SEED), None);
        cache.accept(&signed.to_bytes().unwrap(), ok).unwrap();
        let mut inside = 0;
        for id in 0..10_000u64 {
            let a = TelemetryAccount(id);
            assert_eq!(
                rollout_bucket(a, "r.rollout"),
                rollout_bucket(a, "r.rollout")
            );
            let v = cache.values(Some(a), "oce", BuildId(9));
            if v.iter().any(|(k, _)| k == "r.rollout") {
                inside += 1;
            }
        }
        assert!((900..=1100).contains(&inside), "{inside} of 10,000 at 10%");
        let elsewhere = cache.values(Some(TelemetryAccount(1)), "eu", BuildId(9));
        assert_eq!(elsewhere.len(), 1, "region filter");
        let old = cache.values(None, "oce", BuildId(1));
        assert_eq!(old.len(), 1, "build filter and no account");
    }

    /// TELE-26: an entry names the releases it is for. One written for a later release reaches
    /// that release and not an earlier one, whatever their ids' order; a development build gets
    /// none; `build_min` and a malformed id leave the entry out, with a reason.
    #[test]
    fn an_entry_for_a_later_release_does_not_reach_an_earlier_one() {
        // A later release whose content-derived id is numerically smaller than the earlier
        // one's: `build_min` would have matched both.
        let earlier = BuildId(0xf0e1_d2c3_0000_0000_0000_0000_0000_0001);
        let later = BuildId(0x0123_4567_0000_0000_0000_0000_0000_0002);
        let entry = |cvar: &str, builds: Vec<String>, build_min: Option<u64>| ConfigEntry {
            cvar: cvar.into(),
            value: SettingValue::Int(1),
            rollout_percent: 100,
            region: None,
            build_min,
            builds,
        };
        let doc = RemoteConfig {
            generation: 1,
            crashes_without_consent: Vec::new(),
            entries: vec![
                entry("r.later", vec![format!("{:032x}", later.0)], None),
                entry("r.everyone", Vec::new(), None),
                entry("r.old_style", Vec::new(), Some(5)),
                entry("r.bad_id", vec!["ABC".into()], None),
            ],
        };
        let signed = SignedConfig::sign(&doc, &SEED).unwrap();
        let mut cache = ConfigCache::new(public_key(&SEED), None);
        let report = cache.accept(&signed.to_bytes().unwrap(), ok).unwrap();
        assert_eq!(report.kept, ["r.later", "r.everyone"]);
        assert_eq!(report.ignored.len(), 2);
        assert!(report.ignored[0].1.contains("build_min has no order"));
        assert!(report.ignored[1].1.contains("not a release id"));
        let names = |build| -> Vec<String> {
            cache
                .values(None, "oce", build)
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        };
        assert_eq!(names(later), ["r.later", "r.everyone"]);
        assert_eq!(names(earlier), ["r.everyone"], "no order between releases");
        assert_eq!(
            names(BuildId(0)),
            ["r.everyone"],
            "a dev build is never named"
        );
        // The list round-trips, and a document without it writes no `builds` field.
        let text = ron::to_string(&doc.entries[0]).unwrap();
        assert!(text.contains("builds"));
        assert!(!ron::to_string(&doc.entries[1]).unwrap().contains("build"));
    }
}
