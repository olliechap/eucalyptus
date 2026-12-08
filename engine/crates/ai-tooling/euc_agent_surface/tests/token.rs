//! Capability tokens: a registry with a verifier runs a call only under a valid, unexpired token
//! that grants the scope and is within its quotas, and audits every refusal once.

use std::sync::atomic::{AtomicU64, Ordering};

use ed25519_dalek::Signer as _;
use euc_agent_surface::{
    issue, AgentSurface, Args, AuditLog, CallContext, Grants, Image, Outcome, Permission, Quotas,
    Registry, Signer, TokenClaims, TokenError, TokenLedger, TokenVerifier, ToolDesc, ToolError,
    ToolOutput,
};
use serde_json::{json, Value};

/// A key made fresh for each test run; none is stored.
struct Key(ed25519_dalek::SigningKey);

impl Key {
    fn new() -> Self {
        let mut seed = [0u8; 32];
        // A test key: real randomness, never on the tick.
        #[allow(clippy::disallowed_methods)]
        getrandom::fill(&mut seed).unwrap();
        Self(ed25519_dalek::SigningKey::from_bytes(&seed))
    }

    fn verifier(&self) -> TokenVerifier {
        TokenVerifier::new(self.public_key()).unwrap()
    }
}

impl Signer for Key {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

struct Probe;

impl AgentSurface for Probe {
    fn namespace(&self) -> &'static str {
        "probe"
    }

    fn summary(&self) -> &'static str {
        "Test tools."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new("probe_read", "Read", "Reads.", Permission::CatalogueRead),
            ToolDesc::new("probe_write", "Write", "Writes.", Permission::TaskWrite),
            ToolDesc::new("probe_shot", "Shot", "A 1 MB image.", Permission::Capture),
            ToolDesc::new(
                "probe_capture",
                "Capture",
                "Writes 1 MB to disk.",
                Permission::DiagWrite,
            ),
        ]
    }

    fn call(&mut self, tool: &str, _: Args<'_>, _: &CallContext) -> Result<ToolOutput, ToolError> {
        let out = ToolOutput::new(json!({ "tool": tool }));
        Ok(match tool {
            "probe_shot" => out.with_image(Image::png(vec![0; 1 << 20])),
            "probe_capture" => out.with_written_bytes(1 << 20),
            _ => out,
        })
    }
}

fn claims(scopes: Grants, quotas: Quotas) -> TokenClaims {
    TokenClaims {
        token_id: [7; 16],
        task: "MCP-02".into(),
        caller: "claude-code".into(),
        scopes,
        quotas,
        issued_s: 1_000,
        expires_s: 1_000 + 3_600,
    }
}

fn registry(name: &str, key: &Key, clock: fn() -> u64) -> (Registry, AuditLog, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("euc_token_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let audit = AuditLog::at(dir.join("audit.jsonl"));
    let mut registry = Registry::new(Grants::all())
        .with_audit(audit.clone())
        .with_token_verifier(key.verifier())
        .with_clock(clock);
    registry.register(Probe).unwrap();
    (registry, audit, dir)
}

fn call(registry: &mut Registry, tool: &str) -> Result<Value, ToolError> {
    registry
        .call(tool, &json!({}), &CallContext::new("claude-code"))
        .map(|out| out.value)
}

static EXPIRY_NOW: AtomicU64 = AtomicU64::new(2_000_000);

#[test]
fn expired_token_refused() {
    let key = Key::new();
    let (mut registry, audit, dir) =
        registry("expired", &key, || EXPIRY_NOW.load(Ordering::SeqCst));
    let token = issue(&claims(Grants::all(), Quotas::default()), &key);
    registry.present_token(&token).unwrap();
    assert!(call(&mut registry, "probe_read").is_ok());
    // An hour after issue the token has expired, mid-connection.
    EXPIRY_NOW.store(4_600_000, Ordering::SeqCst);
    let error = call(&mut registry, "probe_read").unwrap_err();
    assert!(matches!(error, ToolError::Unauthorized(_)), "{error:?}");
    assert!(error.to_string().contains("expired"));
    assert_eq!(
        key.verifier().verify(&token, 4_600),
        Err(TokenError::Expired {
            expires_s: 4_600,
            now_s: 4_600
        })
    );
    let tail = audit.tail(10);
    assert_eq!(tail.len(), 2);
    assert_eq!(tail[1].outcome, Outcome::Denied);
    assert_eq!(
        tail[1].token.as_deref(),
        Some("07070707070707070707070707070707")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn now() -> u64 {
    2_000_000
}

#[test]
fn token_without_permission_refused() {
    let key = Key::new();
    let (mut registry, _, dir) = registry("scope", &key, now);
    let token = issue(&claims(Grants::read_only(), Quotas::default()), &key);
    registry.present_token(&token).unwrap();
    assert!(call(&mut registry, "probe_read").is_ok());
    assert_eq!(
        call(&mut registry, "probe_write").unwrap_err(),
        ToolError::PermissionDenied {
            tool: "probe_write".into(),
            permission: Permission::TaskWrite
        }
    );
    let listed: Vec<&str> = registry.allowed_tools().iter().map(|t| t.name).collect();
    assert!(listed.contains(&"probe_read"));
    assert!(
        !listed.contains(&"probe_write"),
        "tools the token lacks are not listed"
    );
    // The server's own grants still bound the token: a read-only server never writes.
    let mut read_only = Registry::new(Grants::read_only())
        .with_token_verifier(key.verifier())
        .with_clock(now);
    read_only.register(Probe).unwrap();
    read_only
        .present_token(&issue(&claims(Grants::all(), Quotas::default()), &key))
        .unwrap();
    assert!(matches!(
        call(&mut read_only, "probe_write"),
        Err(ToolError::PermissionDenied { .. })
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tampered_token_refused() {
    let key = Key::new();
    let (mut registry, _, dir) = registry("tampered", &key, now);
    assert!(
        matches!(
            call(&mut registry, "probe_read"),
            Err(ToolError::Unauthorized(_))
        ),
        "no token, no calls"
    );
    let token = issue(&claims(Grants::read_only(), Quotas::default()), &key);
    // Every character of the body changed in turn: none may pass, as a broader scope or at all.
    let body = &token[euc_agent_surface::token::TOKEN_PREFIX.len()..];
    for at in 0..body.len() {
        let mut bytes = body.as_bytes().to_vec();
        bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
        let tampered = format!("euct1.{}", String::from_utf8(bytes).unwrap());
        assert!(
            key.verifier().verify(&tampered, 2_000).is_err(),
            "a change at {at} passed"
        );
    }
    let other = Key::new();
    let forged = issue(&claims(Grants::all(), Quotas::default()), &other);
    assert_eq!(
        registry.present_token(&forged),
        Err(TokenError::BadSignature)
    );
    let error = call(&mut registry, "probe_read").unwrap_err();
    assert!(error.to_string().contains("signature"), "{error}");
    assert!(registry.allowed_tools().is_empty());
    assert!(registry.present_token("not a token").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

static QUOTA_NOW: AtomicU64 = AtomicU64::new(2_000_000);

#[test]
fn quota_exceeded_is_tool_error() {
    let key = Key::new();
    let (mut registry, _, dir) = registry("quota", &key, || QUOTA_NOW.load(Ordering::SeqCst));
    let quotas = Quotas {
        calls_per_min: 3,
        capture_mb: 2,
        session_cpu_s: 60,
    };
    registry
        .present_token(&issue(&claims(Grants::all(), quotas), &key))
        .unwrap();
    for _ in 0..3 {
        call(&mut registry, "probe_read").unwrap();
    }
    QUOTA_NOW.store(2_045_000, Ordering::SeqCst);
    let error = call(&mut registry, "probe_read").unwrap_err();
    assert_eq!(
        error,
        ToolError::QuotaExceeded {
            quota: "mcp.quota_calls_per_min (3)".into(),
            retry_after_s: Some(15)
        }
    );
    assert_eq!(error.code(), "quota_exceeded");
    assert!(error.to_string().contains("try again in 15 s"));
    // A new minute, a new window. Two 1 MB captures use the capture quota up.
    QUOTA_NOW.store(2_060_000, Ordering::SeqCst);
    call(&mut registry, "probe_shot").unwrap();
    call(&mut registry, "probe_shot").unwrap();
    let error = call(&mut registry, "probe_shot").unwrap_err();
    assert!(
        matches!(&error, ToolError::QuotaExceeded { quota, retry_after_s: None } if quota.starts_with("mcp.quota_capture_mb")),
        "{error:?}"
    );
    assert!(
        call(&mut registry, "probe_read").is_ok(),
        "a refused call does not count against the minute"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

static DIAG_NOW: AtomicU64 = AtomicU64::new(2_000_000);

/// DIAG-14: what a diagnostics capture writes counts toward the token's capture quota with the
/// images, and a capture past it is refused; a read-only server refuses the write outright.
#[test]
fn a_capture_s_bytes_count_toward_the_capture_quota() {
    let key = Key::new();
    let (mut registry, _, dir) = registry("diag", &key, || DIAG_NOW.load(Ordering::SeqCst));
    let quotas = Quotas {
        calls_per_min: 100,
        capture_mb: 2,
        session_cpu_s: 60,
    };
    registry
        .present_token(&issue(&claims(Grants::all(), quotas), &key))
        .unwrap();
    call(&mut registry, "probe_shot").unwrap();
    call(&mut registry, "probe_capture").unwrap();
    for tool in ["probe_capture", "probe_shot"] {
        let error = call(&mut registry, tool).unwrap_err();
        assert!(
            matches!(&error, ToolError::QuotaExceeded { quota, retry_after_s: None } if quota.starts_with("mcp.quota_capture_mb")),
            "{tool}: {error:?}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();

    assert!(!Grants::read_only().allows(Permission::DiagWrite));
    assert!(Permission::DiagWrite.changes_project() && !Permission::DiagWrite.is_read());
    assert_eq!(Permission::parse("diag.write"), Some(Permission::DiagWrite));
}

static REPRESENT_NOW: AtomicU64 = AtomicU64::new(2_000_000);

#[test]
fn re_presenting_a_token_keeps_its_quota_use() {
    let key = Key::new();
    let (mut registry, _, dir) =
        registry("represent", &key, || REPRESENT_NOW.load(Ordering::SeqCst));
    let quotas = Quotas {
        calls_per_min: 3,
        capture_mb: 1,
        session_cpu_s: 60,
    };
    let token = issue(&claims(Grants::all(), quotas), &key);
    let other = issue(
        &TokenClaims {
            token_id: [8; 16],
            ..claims(Grants::all(), quotas)
        },
        &key,
    );
    let minute_refused = |registry: &mut Registry| {
        matches!(
            call(registry, "probe_read"),
            Err(ToolError::QuotaExceeded { quota, .. }) if quota.starts_with("mcp.quota_calls_per_min")
        )
    };
    let capture_refused = |registry: &mut Registry| {
        matches!(
            call(registry, "probe_shot"),
            Err(ToolError::QuotaExceeded { quota, .. }) if quota.starts_with("mcp.quota_capture_mb")
        )
    };
    registry.present_token(&token).unwrap();
    call(&mut registry, "probe_read").unwrap();
    call(&mut registry, "probe_read").unwrap();
    call(&mut registry, "probe_shot").unwrap();
    assert!(minute_refused(&mut registry));
    // A second `initialize` presents the same token again: the minute is still used up.
    registry.present_token(&token).unwrap();
    assert!(minute_refused(&mut registry));
    // Another token has its own use, and presenting it does not give the first its use back.
    registry.present_token(&other).unwrap();
    call(&mut registry, "probe_read").unwrap();
    registry.present_token(&token).unwrap();
    assert!(minute_refused(&mut registry));
    // Nor does a token that is refused in between.
    assert!(registry.present_token("not a token").is_err());
    registry.present_token(&token).unwrap();
    assert!(minute_refused(&mut registry));
    // A new minute: the capture quota is a total, so it stays used up across presentations too.
    REPRESENT_NOW.store(2_060_000, Ordering::SeqCst);
    assert!(capture_refused(&mut registry));
    registry.present_token(&token).unwrap();
    assert!(capture_refused(&mut registry));
    registry.present_token(&other).unwrap();
    call(&mut registry, "probe_shot").unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn every_refusal_audited_once() {
    let key = Key::new();
    let (mut registry, audit, dir) = registry("audit", &key, now);
    let _ = call(&mut registry, "probe_read"); // no token
                                               // Two calls a minute: the unknown tool uses one (MCP-03), the read the other.
    let quotas = Quotas {
        calls_per_min: 2,
        ..Quotas::default()
    };
    registry
        .present_token(&issue(&claims(Grants::read_only(), quotas), &key))
        .unwrap();
    let _ = call(&mut registry, "probe_write"); // scope
    let _ = call(&mut registry, "probe_nope"); // unknown tool
    call(&mut registry, "probe_read").unwrap();
    let _ = call(&mut registry, "probe_read"); // quota
    let tail = audit.tail(100);
    let outcomes: Vec<(&str, Outcome)> =
        tail.iter().map(|e| (e.tool.as_str(), e.outcome)).collect();
    assert_eq!(
        outcomes,
        vec![
            ("probe_read", Outcome::Denied),
            ("probe_write", Outcome::Denied),
            ("probe_nope", Outcome::Error),
            ("probe_read", Outcome::Ok),
            ("probe_read", Outcome::Denied),
        ]
    );
    assert_eq!(tail[0].token, None, "no token yet");
    assert!(tail[1..].iter().all(|e| e.token.is_some()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn registries_without_a_verifier_keep_their_grants() {
    let mut registry = Registry::new(Grants::all());
    registry.register(Probe).unwrap();
    assert!(!registry.needs_token());
    assert!(call(&mut registry, "probe_write").is_ok());
    assert_eq!(registry.present_token("euct1.x"), Err(TokenError::Missing));
}

/// MCP-27: registries that share a ledger count a token's use once between them, whichever is
/// asked, and a registry made later starts from what the token has already used.
#[test]
fn registries_sharing_a_ledger_share_a_tokens_quota() {
    let key = Key::new();
    let ledger = TokenLedger::new();
    let quotas = Quotas {
        calls_per_min: 3,
        capture_mb: 1,
        session_cpu_s: 60,
    };
    let token = issue(&claims(Grants::all(), quotas), &key);
    let other = issue(
        &TokenClaims {
            token_id: [8; 16],
            ..claims(Grants::all(), quotas)
        },
        &key,
    );
    // The ledger is given after the verifier in one and before it in the other.
    let make = |order: bool| {
        let registry = Registry::new(Grants::all()).with_clock(|| 2_000_000);
        let mut registry = if order {
            registry
                .with_token_verifier(key.verifier())
                .with_token_ledger(ledger.clone())
        } else {
            registry
                .with_token_ledger(ledger.clone())
                .with_token_verifier(key.verifier())
        };
        registry.register(Probe).unwrap();
        registry
    };
    let minute_refused = |registry: &mut Registry| {
        matches!(
            call(registry, "probe_read"),
            Err(ToolError::QuotaExceeded { quota, .. }) if quota.starts_with("mcp.quota_calls_per_min")
        )
    };
    let (mut first, mut second) = (make(true), make(false));
    first.present_token(&token).unwrap();
    second.present_token(&token).unwrap();
    call(&mut first, "probe_read").unwrap();
    call(&mut second, "probe_read").unwrap();
    call(&mut first, "probe_shot").unwrap();
    assert!(minute_refused(&mut second), "three calls between the two");
    assert!(minute_refused(&mut first));
    // The first connection ends. One made afterwards gets nothing back.
    drop(first);
    let mut third = make(true);
    third.present_token(&token).unwrap();
    assert!(minute_refused(&mut third));
    // Another token has its own count in the same ledger.
    third.present_token(&other).unwrap();
    call(&mut third, "probe_read").unwrap();

    // A registry with a ledger of its own does not see that use.
    let mut alone = Registry::new(Grants::all())
        .with_token_verifier(key.verifier())
        .with_clock(|| 2_000_000);
    alone.register(Probe).unwrap();
    alone.present_token(&token).unwrap();
    call(&mut alone, "probe_read").unwrap();
}

static UNKNOWN_NOW: AtomicU64 = AtomicU64::new(2_000_000);

#[test]
fn unknown_tool_names_count_against_the_quota() {
    // Each refusal is an audit entry; free ones could push every kept segment out.
    let key = Key::new();
    let (mut registry, audit, dir) =
        registry("unknown", &key, || UNKNOWN_NOW.load(Ordering::SeqCst));
    let quotas = Quotas {
        calls_per_min: 3,
        ..Quotas::default()
    };
    registry
        .present_token(&issue(&claims(Grants::all(), quotas), &key))
        .unwrap();
    for _ in 0..3 {
        let error = call(&mut registry, "nope_missing").unwrap_err();
        assert!(matches!(error, ToolError::UnknownTool { .. }), "{error:?}");
    }
    for tool in ["nope_missing", "probe_read"] {
        let error = call(&mut registry, tool).unwrap_err();
        assert!(
            matches!(&error, ToolError::QuotaExceeded { quota, .. } if quota.starts_with("mcp.quota_calls_per_min")),
            "{tool}: {error:?}"
        );
    }
    assert_eq!(audit.count(), 5, "each call is one audit entry");
    // A new minute, a new window.
    UNKNOWN_NOW.store(2_060_000, Ordering::SeqCst);
    assert!(call(&mut registry, "probe_read").is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}
