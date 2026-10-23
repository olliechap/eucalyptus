//! The dev token issuer (EMCP-D4): `eucalyptus-mcp serve --task ID` makes a key for the run,
//! issues one token for the task, and serves only what that token grants.
//!
//! The key is made when the server starts and lives only in its memory; it is never written to
//! disk or to the repository. The orchestrator's own issuer replaces this one later; a server
//! started with `--token` and `--token-key` checks a token from any issuer with that public key.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::Signer as _;
use euc_agent_surface::{issue, AuditSettings, Grants, Quotas, Signer, TokenClaims, TokenVerifier};
use euc_reflect::settings::{SettingValue, Values};

/// Token lifetime and quotas from the project's saved values (`config/engine-mcp.ron`). Unset
/// keys keep the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenSettings {
    /// `mcp.token_ttl_s`: how long an issued token lasts.
    pub ttl_s: u64,
    /// `mcp.quota_calls_per_min`, `mcp.quota_capture_mb`, `mcp.quota_session_cpu_s`.
    pub quotas: Quotas,
}

impl Default for TokenSettings {
    fn default() -> Self {
        Self {
            ttl_s: 3600,
            quotas: Quotas::default(),
        }
    }
}

impl TokenSettings {
    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str, min: u64, max: u64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| (v.max(0.0) as u64).clamp(min, max))
        };
        let mut out = Self::default();
        if let Some(s) = int("mcp.token_ttl_s", 60, 86_400) {
            out.ttl_s = s;
        }
        if let Some(n) = int("mcp.quota_calls_per_min", 10, 100_000) {
            out.quotas.calls_per_min = n as u32;
        }
        if let Some(mb) = int("mcp.quota_capture_mb", 16, 1_048_576) {
            out.quotas.capture_mb = mb as u32;
        }
        if let Some(s) = int("mcp.quota_session_cpu_s", 60, 1_000_000) {
            out.quotas.session_cpu_s = s as u32;
        }
        out
    }

    /// Reads `config/engine-mcp.ron` under the project root; the defaults when it is missing
    /// or does not read.
    pub fn load(root: &Path) -> Self {
        fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }
}

/// The audit log's segment size and age, history and flush interval from the project's saved
/// values (`config/engine-mcp.ron`). Unset keys keep the spec's defaults.
pub fn audit_settings(values: &Values) -> AuditSettings {
    let int = |key: &str, min: u64, max: u64| {
        values
            .get(key)
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| (v.max(0.0) as u64).clamp(min, max))
    };
    let mut out = AuditSettings::default();
    if let Some(mb) = int("mcp.audit_segment_mb", 1, 1024) {
        out.segment_bytes = mb << 20;
    }
    if let Some(s) = int("mcp.audit_segment_s", 60, 86_400) {
        out.segment_ms = s * 1000;
    }
    if let Some(n) = int("mcp.audit_keep_segments", 1, 100_000) {
        out.keep_segments = n as usize;
    }
    if let Some(ms) = int("mcp.audit_fsync_ms", 10, 5000) {
        out.fsync_ms = ms;
    }
    out
}

/// [`audit_settings`] from `config/engine-mcp.ron` under the project root.
pub fn load_audit_settings(root: &Path) -> AuditSettings {
    fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH))
        .ok()
        .and_then(|text| Values::from_ron(&text).ok())
        .map(|values| audit_settings(&values))
        .unwrap_or_default()
}

/// Signs tokens, or audit seals, with a key made for one server run.
pub struct DevIssuer {
    key: ed25519_dalek::SigningKey,
}

impl DevIssuer {
    /// A fresh key from the operating system's random source.
    pub fn generate() -> Result<Self, String> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|err| format!("no random source for a key: {err}"))?;
        Ok(Self {
            key: ed25519_dalek::SigningKey::from_bytes(&seed),
        })
    }

    pub fn verifier(&self) -> TokenVerifier {
        TokenVerifier::new(self.public_key()).expect("an ed25519 key's public half is valid")
    }

    /// A token for `task`, issued to `caller` with `scopes`, valid from now for the settings'
    /// lifetime.
    pub fn issue(
        &self,
        task: &str,
        caller: &str,
        scopes: Grants,
        settings: TokenSettings,
    ) -> Result<(String, TokenClaims), String> {
        let mut token_id = [0u8; 16];
        getrandom::fill(&mut token_id).map_err(|err| format!("no random source: {err}"))?;
        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or(0);
        let claims = TokenClaims {
            token_id,
            task: task.into(),
            caller: caller.into(),
            scopes,
            quotas: settings.quotas,
            issued_s: now_s,
            expires_s: now_s + settings.ttl_s,
        };
        Ok((issue(&claims, self), claims))
    }
}

impl Signer for DevIssuer {
    fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.key.sign(message).to_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::Permission;

    #[test]
    fn settings_read_and_clamp() {
        let values = Values::from_ron(
            r#"{"mcp.token_ttl_s": 5, "mcp.quota_calls_per_min": 120, "mcp.quota_capture_mb": 64}"#,
        )
        .unwrap();
        let settings = TokenSettings::from_values(&values);
        assert_eq!(settings.ttl_s, 60, "clamped to the setting's minimum");
        assert_eq!(settings.quotas.calls_per_min, 120);
        assert_eq!(settings.quotas.capture_mb, 64);
        assert_eq!(settings.quotas.session_cpu_s, 3600);
        assert_eq!(
            TokenSettings::load(Path::new("/nonexistent")),
            TokenSettings::default()
        );
        let audit = audit_settings(
            &Values::from_ron(r#"{"mcp.audit_segment_mb": 2, "mcp.audit_keep_segments": 0}"#)
                .unwrap(),
        );
        assert_eq!(audit.segment_bytes, 2 << 20);
        assert_eq!(audit.keep_segments, 1, "clamped to the setting's minimum");
        assert_eq!(audit.segment_ms, 3_600_000);
    }

    #[test]
    fn issued_tokens_check_with_the_run_key_only() {
        let issuer = DevIssuer::generate().unwrap();
        let scopes = Grants::only([Permission::CatalogueRead]);
        let (token, claims) = issuer
            .issue(
                "MCP-02",
                "claude-code",
                scopes.clone(),
                TokenSettings::default(),
            )
            .unwrap();
        assert_eq!(claims.expires_s - claims.issued_s, 3600);
        let read = issuer.verifier().verify(&token, claims.issued_s).unwrap();
        assert_eq!(read.scopes, scopes);
        assert_eq!(read.task, "MCP-02");
        let other = DevIssuer::generate().unwrap();
        assert!(other.verifier().verify(&token, claims.issued_s).is_err());
    }
}
