//! Hidden variants (VER-38): held-out seeds, maps and parameters that live outside the
//! repository (VER-D5) and run only on the gate host.
//!
//! - Where the store is comes from the gate host's environment and nowhere else ([`ENV_NAMES`]):
//!   [`STORE_ENV`] names it, [`TOKEN_ENV`] carries a remote store's token, and [`POLICY_ENV`]
//!   is the marker a person sets once they have signed the access policy
//!   (`verify/hidden-variants-policy.md`). [`Setup::from_env`] refuses to open a store without
//!   a marker for [`POLICY_VERSION`], so nothing is fetched before the policy is signed.
//! - A [`VariantStore`] lists families (`fuzz.<target>`, `scenario.<id>`, `prop.<name>`) and
//!   fetches variants by [`VariantId`]: the family and an index, never a file name or a hash.
//!   [`LocalFolderStore`] is the backend for tests; [`RemoteStore`] is the shape of a remote one.
//! - A [`Guard`] holds every variant a run fetched and the store's address, and fails any text
//!   that contains either (invariant 5). Whatever leaves a hidden-variant run is checked by it.
//!
//! Nothing here prints, formats or returns the store's address, folder or token: errors and
//! `Debug` name a variant by its id and a store by its kind.

use std::fmt;
use std::path::{Path, PathBuf};

/// The store: `file:///absolute/folder` or `https://host/prefix`.
pub const STORE_ENV: &str = "EUC_HIDDEN_VARIANTS";
/// A remote store's bearer token. Never in the address, never in a file.
pub const TOKEN_ENV: &str = "EUC_HIDDEN_VARIANTS_TOKEN";
/// `<version>:<signer>`: set on the gate host once a person has signed the access policy.
pub const POLICY_ENV: &str = "EUC_HIDDEN_VARIANTS_POLICY";
/// The variables this module reads, and no others.
pub const ENV_NAMES: &[&str] = &[STORE_ENV, TOKEN_ENV, POLICY_ENV];
/// The version of `verify/hidden-variants-policy.md` this code obeys. A changed policy bumps
/// it, and every gate host signs again.
pub const POLICY_VERSION: u32 = 1;
/// The largest variant a store hands out.
pub const MAX_VARIANT_BYTES: usize = 16 << 20;
/// Family prefixes: what kind of check a family's variants feed.
pub const FUZZ_PREFIX: &str = "fuzz.";
pub const SCENARIO_PREFIX: &str = "scenario.";
pub const PROPERTY_PREFIX: &str = "prop.";
const PREFIXES: [&str; 3] = [FUZZ_PREFIX, SCENARIO_PREFIX, PROPERTY_PREFIX];

/// What went wrong. No variant's bytes, no path, address or token is ever in one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HiddenError {
    /// A family name that is not a prefix and a plain name.
    BadFamily(String),
    /// The store address does not parse or carries credentials. The text says why, never what.
    BadAddress(String),
    /// No signed policy marker, or one for another version.
    Unsigned(String),
    NotFound(VariantId),
    TooLarge(VariantId),
    /// An IO error reading a family or a variant: what was read and the error's kind.
    Io {
        what: String,
        kind: std::io::ErrorKind,
    },
    /// The remote backend's client is not built until the policy picks a store.
    RemoteNotBuilt,
}

impl fmt::Display for HiddenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadFamily(why) => write!(f, "bad hidden-variant family: {why}"),
            Self::BadAddress(why) => write!(f, "{STORE_ENV} refused: {why}"),
            Self::Unsigned(why) => write!(f, "hidden-variant store refused: {why}"),
            Self::NotFound(id) => write!(f, "hidden variant {id} is not in the store"),
            Self::TooLarge(id) => write!(
                f,
                "hidden variant {id} is over the {MAX_VARIANT_BYTES}-byte limit"
            ),
            Self::Io { what, kind } => write!(f, "could not read {what} from the store: {kind}"),
            Self::RemoteNotBuilt => f.write_str(
                "the remote hidden-variant store has no client yet; it is built once the access \
                 policy is signed and picks the store",
            ),
        }
    }
}

impl std::error::Error for HiddenError {}

/// A family of variants: a prefix (`fuzz.`, `scenario.`, `prop.`) and a plain name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Family(String);

impl Family {
    pub fn new(name: &str) -> Result<Self, HiddenError> {
        let Some(prefix) = PREFIXES.iter().find(|p| name.starts_with(**p)) else {
            return Err(HiddenError::BadFamily(format!(
                "{name:?} does not start with one of {PREFIXES:?}"
            )));
        };
        let rest = &name[prefix.len()..];
        let plain = !rest.is_empty()
            && !rest.starts_with('.')
            && !rest.contains("..")
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        if !plain || name.len() > 128 {
            return Err(HiddenError::BadFamily(format!(
                "{name:?} is not a prefix and a plain name of letters, digits, '_', '-' and '.'"
            )));
        }
        Ok(Self(name.to_string()))
    }

    /// `fuzz.<target>`.
    pub fn fuzz(target: &str) -> Result<Self, HiddenError> {
        Self::new(&format!("{FUZZ_PREFIX}{target}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Family {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A variant's opaque name: its family and its index in the store's order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VariantId {
    pub family: Family,
    pub index: u32,
}

impl fmt::Display for VariantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.family, self.index)
    }
}

/// One variant's bytes. `Debug` shows the id and the length only.
#[derive(Clone, PartialEq, Eq)]
pub struct Variant {
    pub id: VariantId,
    bytes: Vec<u8>,
}

impl Variant {
    pub fn new(id: VariantId, bytes: Vec<u8>) -> Self {
        Self { id, bytes }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Variant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Variant({}, {} bytes)", self.id, self.bytes.len())
    }
}

/// A value that must never be printed: a token, or where the store is.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: &str) -> Self {
        Self(value.to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Where hidden variants come from. Read-only: nothing in the engine writes to a store.
pub trait VariantStore: Send + Sync {
    /// What kind of store this is (`local folder`, `remote`), for printed lines. Never where.
    fn kind(&self) -> &'static str;
    /// Every family the store holds, sorted.
    fn families(&self) -> Result<Vec<Family>, HiddenError>;
    /// How many variants `family` has; 0 when the store has no such family.
    fn count(&self, family: &Family) -> Result<u32, HiddenError>;
    fn fetch(&self, id: &VariantId) -> Result<Variant, HiddenError>;
    /// Every variant of `family`, in order.
    fn fetch_family(&self, family: &Family) -> Result<Vec<Variant>, HiddenError> {
        (0..self.count(family)?)
            .map(|index| {
                self.fetch(&VariantId {
                    family: family.clone(),
                    index,
                })
            })
            .collect()
    }
    /// The strings no output may hold: the address, the folder, the token.
    fn secrets(&self) -> Vec<String>;
}

/// A folder of variants: `<root>/<family>/<file>`, numbered by file name. For tests and for a
/// gate host that mounts its store. Symbolic links and folders inside a family are skipped,
/// so nothing it reads is outside the root.
pub struct LocalFolderStore {
    root: Secret,
}

impl fmt::Debug for LocalFolderStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LocalFolderStore(<redacted>)")
    }
}

fn io(what: impl Into<String>, err: &std::io::Error) -> HiddenError {
    HiddenError::Io {
        what: what.into(),
        kind: err.kind(),
    }
}

impl LocalFolderStore {
    pub fn open(root: &Path) -> Result<Self, HiddenError> {
        if !root.is_absolute() {
            return Err(HiddenError::BadAddress(
                "a local store is an absolute folder".into(),
            ));
        }
        let meta = std::fs::metadata(root).map_err(|err| io("the store's folder", &err))?;
        if !meta.is_dir() {
            return Err(HiddenError::BadAddress("a local store is a folder".into()));
        }
        Ok(Self {
            root: Secret::new(&root.to_string_lossy()),
        })
    }

    fn root(&self) -> &Path {
        Path::new(self.root.expose())
    }

    /// A family's regular files, sorted by name.
    fn files(&self, family: &Family) -> Result<Vec<PathBuf>, HiddenError> {
        let dir = self.root().join(family.as_str());
        let meta = match std::fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(io(format!("family {family}"), &err)),
        };
        if !meta.is_dir() {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|err| io(format!("family {family}"), &err))? {
            let entry = entry.map_err(|err| io(format!("family {family}"), &err))?;
            let kind = entry
                .file_type()
                .map_err(|err| io(format!("family {family}"), &err))?;
            if kind.is_file() {
                files.push(entry.path());
            }
        }
        files.sort();
        Ok(files)
    }
}

impl VariantStore for LocalFolderStore {
    fn kind(&self) -> &'static str {
        "local folder"
    }

    fn families(&self) -> Result<Vec<Family>, HiddenError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.root()).map_err(|err| io("the family list", &err))? {
            let entry = entry.map_err(|err| io("the family list", &err))?;
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if let (true, Some(name)) = (is_dir, entry.file_name().to_str())
                && let Ok(family) = Family::new(name)
            {
                out.push(family);
            }
        }
        out.sort();
        Ok(out)
    }

    fn count(&self, family: &Family) -> Result<u32, HiddenError> {
        Ok(self.files(family)?.len().min(u32::MAX as usize) as u32)
    }

    fn fetch(&self, id: &VariantId) -> Result<Variant, HiddenError> {
        let files = self.files(&id.family)?;
        let path = files
            .get(id.index as usize)
            .ok_or_else(|| HiddenError::NotFound(id.clone()))?;
        let len = std::fs::metadata(path)
            .map_err(|err| io(format!("variant {id}"), &err))?
            .len();
        if len > MAX_VARIANT_BYTES as u64 {
            return Err(HiddenError::TooLarge(id.clone()));
        }
        let bytes = std::fs::read(path).map_err(|err| io(format!("variant {id}"), &err))?;
        if bytes.len() > MAX_VARIANT_BYTES {
            return Err(HiddenError::TooLarge(id.clone()));
        }
        Ok(Variant::new(id.clone(), bytes))
    }

    fn secrets(&self) -> Vec<String> {
        let mut out = vec![self.root.expose().to_string()];
        if let Ok(real) = std::fs::canonicalize(self.root()) {
            out.push(real.to_string_lossy().into_owned());
        }
        out
    }
}

/// The shape of a remote store: an `https` base and a bearer token from [`TOKEN_ENV`]. Every
/// read is [`HiddenError::RemoteNotBuilt`] until the signed policy picks the store; its client
/// then reuses the derived-data cache's blocking HTTP client and credential rules (APIPE-22).
pub struct RemoteStore {
    base: Secret,
    token: Option<Secret>,
}

impl fmt::Debug for RemoteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteStore")
            .field("base", &self.base)
            .field("token", &self.token)
            .finish()
    }
}

impl RemoteStore {
    /// `https://host[:port]/prefix`. A user or password, a query or a fragment is refused.
    pub fn new(address: &str, token: Option<Secret>) -> Result<Self, HiddenError> {
        let rest = address.strip_prefix("https://").ok_or_else(|| {
            HiddenError::BadAddress("a remote store is https://host/prefix".into())
        })?;
        if rest.contains(['?', '#']) {
            return Err(HiddenError::BadAddress(
                "a query or fragment has no place in a store address".into(),
            ));
        }
        let authority = rest.split('/').next().unwrap_or("");
        if authority.contains('@') {
            return Err(HiddenError::BadAddress(format!(
                "credentials never go in the address; set {TOKEN_ENV} in the environment of the \
                 gate host"
            )));
        }
        if authority.is_empty() {
            return Err(HiddenError::BadAddress("the address has no host".into()));
        }
        Ok(Self {
            base: Secret::new(address.trim_end_matches('/')),
            token,
        })
    }
}

impl VariantStore for RemoteStore {
    fn kind(&self) -> &'static str {
        "remote"
    }

    fn families(&self) -> Result<Vec<Family>, HiddenError> {
        Err(HiddenError::RemoteNotBuilt)
    }

    fn count(&self, _: &Family) -> Result<u32, HiddenError> {
        Err(HiddenError::RemoteNotBuilt)
    }

    fn fetch(&self, _: &VariantId) -> Result<Variant, HiddenError> {
        Err(HiddenError::RemoteNotBuilt)
    }

    fn secrets(&self) -> Vec<String> {
        let mut out = vec![self.base.expose().to_string()];
        if let Some(host) = self
            .base
            .expose()
            .strip_prefix("https://")
            .and_then(|r| r.split('/').next())
        {
            out.push(host.to_string());
        }
        out.extend(self.token.iter().map(|t| t.expose().to_string()));
        out
    }
}

/// The marker a person sets on the gate host after signing the access policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedPolicy {
    pub version: u32,
    pub signer: String,
}

impl SignedPolicy {
    /// `<version>:<signer>`, for [`POLICY_VERSION`] and a signer that is not blank.
    pub fn parse(text: &str) -> Result<Self, HiddenError> {
        let (version, signer) = text.split_once(':').ok_or_else(|| {
            HiddenError::Unsigned(format!("{POLICY_ENV} is <policy version>:<signer>"))
        })?;
        let version: u32 = version.trim().parse().map_err(|_| {
            HiddenError::Unsigned(format!("{POLICY_ENV}'s version is not a number"))
        })?;
        if version != POLICY_VERSION {
            return Err(HiddenError::Unsigned(format!(
                "{POLICY_ENV} was signed for policy version {version}, and this code obeys \
                 version {POLICY_VERSION}; the policy must be signed again"
            )));
        }
        let signer = signer.trim();
        if signer.is_empty() {
            return Err(HiddenError::Unsigned(format!(
                "{POLICY_ENV} names no signer"
            )));
        }
        Ok(Self {
            version,
            signer: signer.to_string(),
        })
    }
}

/// What the gate host's environment allows.
pub enum Setup {
    /// No store named: hidden variants are skipped.
    NotConfigured,
    /// A store is named but may not be opened: no signed policy, or a bad address. Skipped.
    Refused(String),
    /// A signed policy and a store.
    Ready {
        store: Box<dyn VariantStore>,
        policy: SignedPolicy,
    },
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.line())
    }
}

impl Setup {
    /// From the process's environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// From `lookup`, which is asked only for [`ENV_NAMES`]. The policy is checked before the
    /// address is looked at, so an unsigned host opens nothing.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let get = |key: &str| lookup(key).filter(|v| !v.trim().is_empty());
        let Some(address) = get(STORE_ENV) else {
            return Self::NotConfigured;
        };
        let policy = match get(POLICY_ENV) {
            None => {
                return Self::Refused(format!(
                    "no signed access policy on this host ({POLICY_ENV} is not set); a person \
                     signs verify/hidden-variants-policy.md first"
                ))
            }
            Some(text) => match SignedPolicy::parse(&text) {
                Ok(policy) => policy,
                Err(err) => return Self::Refused(err.to_string()),
            },
        };
        let token = get(TOKEN_ENV).map(|t| Secret::new(t.trim()));
        let store: Result<Box<dyn VariantStore>, HiddenError> =
            if let Some(path) = address.strip_prefix("file://") {
                if token.is_some() {
                    Err(HiddenError::BadAddress(format!(
                        "{TOKEN_ENV} is for a remote store, not a folder"
                    )))
                } else if path.contains(['?', '#']) || address.contains('@') {
                    Err(HiddenError::BadAddress(
                        "a folder address is file:///absolute/folder".into(),
                    ))
                } else {
                    LocalFolderStore::open(Path::new(path)).map(|s| Box::new(s) as _)
                }
            } else if address.starts_with("https://") {
                RemoteStore::new(&address, token).map(|s| Box::new(s) as _)
            } else {
                Err(HiddenError::BadAddress(
                    "expected file:///absolute/folder or https://host/prefix".into(),
                ))
            };
        match store {
            Ok(store) => Self::Ready { store, policy },
            Err(err) => Self::Refused(err.to_string()),
        }
    }

    /// The store, when one may be read.
    pub fn store(&self) -> Option<&dyn VariantStore> {
        match self {
            Self::Ready { store, .. } => Some(store.as_ref()),
            _ => None,
        }
    }

    /// The one line a run prints about hidden variants. Never where the store is.
    pub fn line(&self) -> String {
        match self {
            Self::NotConfigured => {
                format!("hidden variants: skipped, no store configured ({STORE_ENV} is not set)")
            }
            Self::Refused(why) => format!("hidden variants: skipped, {why}"),
            Self::Ready { store, policy } => format!(
                "hidden variants: {} store, policy version {} signed by {}",
                store.kind(),
                policy.version,
                policy.signer
            ),
        }
    }
}

/// Found in an output: a variant's content or a store secret. Names the variant by its id and
/// says how it was written; never holds what matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leak {
    /// The variant whose content was found, or `None` for a store secret.
    pub variant: Option<VariantId>,
    /// `raw`, `hex`, `decimal` or `store secret`.
    pub how: &'static str,
}

impl fmt::Display for Leak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.variant {
            Some(id) => write!(f, "content of hidden variant {id} ({})", self.how),
            None => f.write_str("where the hidden-variant store is"),
        }
    }
}

/// Fails any text that holds a fetched variant's content or the store's address (invariant 5).
#[derive(Default)]
pub struct Guard {
    /// Every `WINDOW`-byte window of each variant (or the whole of a shorter one), by length.
    windows: std::collections::HashMap<usize, std::collections::HashMap<Vec<u8>, VariantId>>,
    secrets: Vec<Secret>,
    variants: usize,
}

impl fmt::Debug for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Guard({} variants, {} secrets)",
            self.variants,
            self.secrets.len()
        )
    }
}

/// The shortest variant the guard can match: below this, bytes cannot be told from text.
const SHORTEST: usize = 4;

impl Guard {
    /// How many bytes of a variant, in a row, make a match.
    pub const WINDOW: usize = 12;

    // mutants: equivalent new is the derived default by definition, so the default body is the same body
    pub fn new() -> Self {
        Self::default()
    }

    /// The guard for everything `setup`'s store may show: its secrets. Variants are added as
    /// they are fetched.
    pub fn for_store(store: &dyn VariantStore) -> Self {
        let mut guard = Self::new();
        for secret in store.secrets() {
            guard.with_secret(&secret);
        }
        guard
    }

    pub fn with_variant(&mut self, variant: &Variant) {
        self.variants += 1;
        let bytes = variant.bytes();
        if bytes.len() < SHORTEST {
            return;
        }
        let width = bytes.len().min(Self::WINDOW);
        let set = self.windows.entry(width).or_default();
        for window in bytes.windows(width).filter(|w| varied(w)) {
            set.entry(window.to_vec())
                .or_insert_with(|| variant.id.clone());
        }
    }

    pub fn with_secret(&mut self, text: &str) {
        let text = text.trim();
        if text.len() >= SHORTEST && !self.secrets.iter().any(|s| s.expose() == text) {
            self.secrets.push(Secret::new(text));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty() && self.secrets.is_empty()
    }

    pub fn check(&self, text: &str) -> Result<(), Leak> {
        self.check_bytes(text.as_bytes())
    }

    /// Checks `bytes` as they are, and the hex and decimal byte streams written in them.
    pub fn check_bytes(&self, bytes: &[u8]) -> Result<(), Leak> {
        for secret in &self.secrets {
            if contains(bytes, secret.expose().as_bytes()) {
                return Err(Leak {
                    variant: None,
                    how: "store secret",
                });
            }
        }
        if self.windows.is_empty() {
            return Ok(());
        }
        self.scan(bytes, "raw")?;
        for stream in hex_streams(bytes) {
            // A stream can start on either half of a byte.
            for start in 0..2.min(stream.len()) {
                let decoded = decode_hex(&stream[start..]);
                self.scan(&decoded, "hex")?;
            }
        }
        for stream in decimal_streams(bytes) {
            self.scan(&stream, "decimal")?;
        }
        Ok(())
    }

    fn scan(&self, bytes: &[u8], how: &'static str) -> Result<(), Leak> {
        for (width, set) in &self.windows {
            if bytes.len() < *width {
                continue;
            }
            for window in bytes.windows(*width) {
                if let Some(id) = set.get(window) {
                    return Err(Leak {
                        variant: Some(id.clone()),
                        how,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Whether a window has enough different bytes to tell it from padding or indentation: half
/// its width, up to 6. A run of spaces, zeros or one repeated pair is never a match.
fn varied(window: &[u8]) -> bool {
    let need = window.len().div_ceil(2).min(6);
    let mut seen = [false; 256];
    let mut distinct = 0;
    for &b in window {
        if !seen[b as usize] {
            seen[b as usize] = true;
            distinct += 1;
            if distinct >= need {
                return true;
            }
        }
    }
    false
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Runs of hex digits in `bytes`, with the separators people and `Debug` put between bytes
/// (space, `:`, `,`, `-`, `_`, `[`, `]`, `0x`, `\x`) taken out. Each run of 8 digits or more.
fn hex_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if (b == b'0' || b == b'\\') && matches!(next, Some(b'x' | b'X')) {
            i += 2;
            continue;
        }
        if b.is_ascii_hexdigit() {
            run.push(b.to_ascii_lowercase());
        } else if !matches!(b, b' ' | b':' | b',' | b'-' | b'_' | b'[' | b']') {
            if run.len() >= 2 * SHORTEST {
                out.push(std::mem::take(&mut run));
            }
            run.clear();
        }
        i += 1;
    }
    if run.len() >= 2 * SHORTEST {
        out.push(run);
    }
    out
}

fn decode_hex(digits: &[u8]) -> Vec<u8> {
    let value = |d: u8| match d {
        b'0'..=b'9' => d - b'0',
        _ => d - b'a' + 10,
    };
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[high, low]| (value(*high) << 4) | value(*low))
        .collect()
}

/// Runs of decimal numbers 0 to 255 separated by commas, semicolons or spaces (`[1, 2, 3]`).
fn decimal_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut run: Vec<u8> = Vec::new();
    let mut number: Option<u32> = None;
    let mut flush_run = |run: &mut Vec<u8>| {
        if run.len() >= SHORTEST {
            out.push(std::mem::take(run));
        }
        run.clear();
    };
    for &b in bytes.iter().chain(std::iter::once(&b'\n')) {
        if b.is_ascii_digit() {
            let n = number.unwrap_or(0) * 10 + u32::from(b - b'0');
            number = Some(n.min(1000));
            continue;
        }
        let separator = matches!(b, b',' | b';' | b' ' | b'[' | b']');
        match number.take() {
            Some(n) if n <= 255 && separator => run.push(n as u8),
            Some(n) if n <= 255 => {
                run.push(n as u8);
                flush_run(&mut run);
            }
            Some(_) => flush_run(&mut run),
            None if separator => {}
            None => flush_run(&mut run),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(index: u32) -> VariantId {
        VariantId {
            family: Family::fuzz("t").unwrap(),
            index,
        }
    }

    #[test]
    fn debug_and_display_never_show_what_is_held() {
        let secret = Secret::new("tok-123");
        assert_eq!(format!("{secret:?} {secret}"), "<redacted> <redacted>");
        assert_eq!(secret.expose(), "tok-123");
        let remote =
            RemoteStore::new("https://h.example/p/", Some(Secret::new("tok-123"))).unwrap();
        assert_eq!(
            format!("{remote:?}"),
            "RemoteStore { base: <redacted>, token: Some(<redacted>) }"
        );
        assert_eq!(
            remote.secrets(),
            ["https://h.example/p", "h.example", "tok-123"]
        );
        let dir = crate::scratch_dir("hidden_debug");
        let local = LocalFolderStore::open(dir.path()).unwrap();
        assert_eq!(format!("{local:?}"), "LocalFolderStore(<redacted>)");
        let variant = Variant::new(id(2), b"secret bytes".to_vec());
        assert_eq!(format!("{variant:?}"), "Variant(fuzz.t#2, 12 bytes)");
        assert_eq!(
            Leak {
                variant: Some(id(2)),
                how: "hex"
            }
            .to_string(),
            "content of hidden variant fuzz.t#2 (hex)"
        );
        assert_eq!(
            Leak {
                variant: None,
                how: "store secret"
            }
            .to_string(),
            "where the hidden-variant store is"
        );
        let setup = Setup::Refused("why".into());
        assert_eq!(format!("{setup:?}"), setup.line());
        assert_eq!(setup.line(), "hidden variants: skipped, why");
    }

    #[test]
    fn the_guard_counts_what_it_holds_and_keeps_each_secret_once() {
        let mut guard = Guard::new();
        assert!(guard.is_empty());
        assert_eq!(format!("{guard:?}"), "Guard(0 variants, 0 secrets)");
        guard.with_secret("abc");
        assert!(guard.is_empty(), "a secret under four bytes is not held");
        guard.with_secret(" abcd ");
        guard.with_secret("abcd");
        assert!(!guard.is_empty());
        assert_eq!(format!("{guard:?}"), "Guard(0 variants, 1 secrets)");
        assert!(guard.check("x abcd y").is_err());
        let mut variants = Guard::new();
        variants.with_variant(&Variant::new(id(0), b"0123456789abcdef".to_vec()));
        variants.with_variant(&Variant::new(id(1), b"xy".to_vec()));
        assert!(!variants.is_empty(), "a variant alone makes a guard");
        assert_eq!(format!("{variants:?}"), "Guard(2 variants, 0 secrets)");
    }

    #[test]
    fn a_local_store_keeps_its_folder_as_given_and_as_it_resolves() {
        let dir = crate::scratch_dir("hidden_canonical");
        let real = dir.join("real");
        std::fs::create_dir(&real).unwrap();
        // The folder named through `..`: the guard must know both spellings.
        let roundabout = dir.join("real/../real");
        let store = LocalFolderStore::open(&roundabout).unwrap();
        let canonical = std::fs::canonicalize(&real).unwrap();
        assert_eq!(
            store.secrets(),
            [
                roundabout.to_string_lossy().into_owned(),
                canonical.to_string_lossy().into_owned()
            ]
        );
        let guard = Guard::for_store(&store);
        assert!(guard.check(&format!("at {}", canonical.display())).is_err());
    }

    #[test]
    fn a_folder_address_with_a_query_fragment_or_user_is_refused() {
        let dir = crate::scratch_dir("hidden_file_address");
        for address in [
            format!("file://{}?x=1", dir.display()),
            format!("file://{}#top", dir.display()),
            format!("file://user@{}", dir.display()),
        ] {
            let pairs = [
                (STORE_ENV, address.clone()),
                (POLICY_ENV, format!("{POLICY_VERSION}:Signer")),
            ];
            let setup = Setup::from_lookup(|key| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.clone())
            });
            assert_eq!(
                setup.line(),
                format!(
                    "hidden variants: skipped, {STORE_ENV} refused: a folder address is \
                     file:///absolute/folder"
                ),
                "{address}"
            );
        }
    }

    #[test]
    fn padding_and_indentation_are_not_windows() {
        assert!(!varied(b"            "));
        assert!(!varied(&[0; 12]));
        assert!(!varied(b"abababababab"));
        assert!(varied(b"(seed: 9876)"));
        assert!(varied(b"\x01\x02\x03\x04"));
    }

    #[test]
    fn hex_streams_take_out_separators() {
        let streams = hex_streams(b"bytes: 0xde, 0xad, 0xbe, 0xef then \\x01\\x02\\x03\\x04!");
        assert_eq!(streams, vec![b"deadbeef".to_vec(), b"01020304".to_vec()]);
        assert_eq!(decode_hex(b"deadbeef"), vec![0xde, 0xad, 0xbe, 0xef]);
        assert!(hex_streams(b"abc").is_empty());
    }

    #[test]
    fn decimal_streams_read_debug_lists() {
        assert_eq!(
            decimal_streams(b"[1, 2, 255, 7] and 1000, 1"),
            vec![vec![1, 2, 255, 7]]
        );
        assert!(decimal_streams(b"tick 12 of 300").is_empty());
        // A short list is dropped, not joined to the next one.
        assert!(decimal_streams(b"[1, 2] x [3, 4, 5]").is_empty());
        // A number past a byte breaks the list on both sides.
        assert!(decimal_streams(b"1, 2, 300, 4, 5").is_empty());
        // A list ends at its last number, and what follows starts afresh.
        assert_eq!(decimal_streams(b"1,2,3,4.5,6"), vec![vec![1, 2, 3, 4]]);
        assert_eq!(
            decimal_streams(b"9;8;7;6|5,4,3,2,1"),
            vec![vec![9, 8, 7, 6], vec![5, 4, 3, 2, 1]]
        );
    }

    #[test]
    fn families_are_a_prefix_and_a_plain_name() {
        assert!(Family::new("fuzz.mtex_bc7").is_ok());
        assert!(Family::new("scenario.drive-300").is_ok());
        for bad in [
            "fuzz.", "mtex", "fuzz../x", "fuzz.a/b", "fuzz..x", "prop.a b",
        ] {
            assert!(Family::new(bad).is_err(), "{bad}");
        }
    }
}
