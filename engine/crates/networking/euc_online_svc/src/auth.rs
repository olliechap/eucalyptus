//! Platform sign-in: one [`PlatformAuth`] per `LoginRequest.platform`. Dev is the first, and
//! exists only with the `tools` feature; Steam, PSN, Xbox and Epic slot in later without
//! touching the account code.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::store::PlatformIdentity;

/// A sign-in refusal. The service answers every one with the same `Unauthenticated` message,
/// so a caller learns nothing from which check failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthRefused;

/// Verifies one platform's sign-in tokens on the server.
pub trait PlatformAuth: Send + Sync + 'static {
    /// The `LoginRequest.platform` this verifies.
    fn platform(&self) -> &'static str;
    /// The identity a token proves, at `now_s` (Unix seconds).
    fn verify(&self, token: &[u8], now_s: u64) -> Result<PlatformIdentity, AuthRefused>;
}

/// The platforms a service run signs in.
#[derive(Clone, Default)]
pub struct Platforms {
    by_name: BTreeMap<&'static str, Arc<dyn PlatformAuth>>,
}

/// What a login's platform name resolves to.
pub enum Resolved<'a> {
    /// This run verifies the platform.
    On(&'a dyn PlatformAuth),
    /// A platform the services know, which this build or run has off: `Unauthenticated`.
    Off,
    /// Not a platform name at all: `InvalidArgument`.
    Unknown,
}

impl Platforms {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, auth: Arc<dyn PlatformAuth>) -> Self {
        self.by_name.insert(auth.platform(), auth);
        self
    }

    pub fn resolve(&self, platform: &str) -> Resolved<'_> {
        match self.by_name.get(platform) {
            Some(auth) => Resolved::On(auth.as_ref()),
            None if euc_online::PLATFORMS.contains(&platform) => Resolved::Off,
            None => Resolved::Unknown,
        }
    }

    /// Whether dev sign-in is on, for `/healthz`.
    pub fn dev_on(&self) -> bool {
        self.by_name.contains_key("dev")
    }
}

/// The `dev` platform: tokens from `euc_online::dev`, checked with the dev key. Only with the
/// `tools` feature, and the service turns it on only with `--dev-auth` on loopback.
#[cfg(feature = "tools")]
pub struct DevAuth {
    key: euc_online::dev::DevKey,
}

#[cfg(feature = "tools")]
impl DevAuth {
    pub fn new(key: euc_online::dev::DevKey) -> Self {
        Self { key }
    }
}

#[cfg(feature = "tools")]
impl PlatformAuth for DevAuth {
    fn platform(&self) -> &'static str {
        "dev"
    }

    fn verify(&self, token: &[u8], now_s: u64) -> Result<PlatformIdentity, AuthRefused> {
        let name = euc_online::dev::verify_sign_in_token(&self.key, token, now_s)
            .map_err(|_| AuthRefused)?;
        Ok(PlatformIdentity {
            platform: "dev".into(),
            platform_account: name,
        })
    }
}
