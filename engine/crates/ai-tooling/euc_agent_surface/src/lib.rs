//! The engine's agent surface: one tool catalogue that any agent harness can drive.
//!
//! A module describes what an agent may do with it as tools ([`ToolDesc`]) on an
//! [`AgentSurface`]. With the `host` feature, a `Registry` collects the surfaces, checks each
//! call's [`Permission`] and arguments, runs it, and writes it to the `AuditLog`. A registry given
//! a `TokenVerifier` also needs a capability token (`token`) that grants the scope and is within
//! its quotas. A module that only implements a surface leaves `host` off, so it carries neither
//! the registry nor the token crypto and audit chain (EMCP-D1).
//!
//! Protocols sit on top. `euc_engine_mcp` serves a registry over the Model Context
//! Protocol, which Claude Code, Codex CLI, Gemini CLI, Cursor and most other harnesses
//! speak. Nothing in this crate knows about a protocol, a model, or the network, so a new
//! harness or protocol is an adapter over the same registry.
//!
//! A tool can be declared as a function with [`agent_tool`], which writes its [`ToolDesc`]: the
//! description from the doc comment and the input schema from the argument type's reflection
//! ([`input_schema`]).
//!
//! Tool names are `<namespace>_<verb>` in lower case (`asset_inspect`). That shape is a
//! valid tool name for every model API, including those that reject dots.
//!
//! This crate sits at L0 (EMCP-D1 in `docs/game-engine/modules/ai-tooling/engine-mcp.md`), so a
//! module at any layer may implement [`AgentSurface`] without depending on tooling crates; an L0
//! crate that implements it still lists a peer edge, optional under its `tools` feature.

#![forbid(unsafe_code)]

#[cfg(feature = "host")]
mod audit;
mod contract;
#[cfg(feature = "host")]
mod profile;
mod reflect;
#[cfg(feature = "host")]
mod registry;
#[cfg(feature = "host")]
pub mod resources;
mod schema;
pub mod session;
#[cfg(feature = "host")]
pub mod token;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

#[cfg(feature = "host")]
pub use audit::{
    AuditEntry, AuditLog, AuditSettings, ChainProblem, ChainReport, Outcome, SegmentHeader,
    SegmentSeal,
};
pub use euc_agent_surface_macros::agent_tool;
#[cfg(feature = "host")]
pub use profile::ToolProfile;
pub use reflect::{args_from_json, input_schema, unsupported_fields};
#[cfg(feature = "host")]
pub use registry::{CallRouter, NamespaceInfo, Registry, RegistryError};
#[cfg(feature = "host")]
pub use resources::{ResourceError, ResourceInfo, Resources, RESOURCE_SCHEME};

/// `#[agent_tool]` mistakes, each a compile error (MCP-01). The macro's own tests check that
/// each message names the problem.
///
/// A tool that works: the scaffold every case below shares.
///
/// ```
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> {
///     Ok(serde_json::json!({ "limit": args.limit }))
/// }
/// let desc = demo_list_tool();
/// assert_eq!(desc.name, "demo_list");
/// assert_eq!(desc.summary, "Lists demos.");
/// let out = demo_list_call(Args(&serde_json::json!({ "limit": 3 })), &CallContext::new("doc")).unwrap();
/// assert_eq!(out.value["limit"], 3);
/// ```
///
/// No doc comment.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// An argument type that is not reflected.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// struct Plain;
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// fn demo_list(args: Plain) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// An unknown permission.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = Everything, version = 1)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// A name that is not `<namespace>_<verb>`.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "DemoList", permission = CatalogueRead, version = 1)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// No name.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(permission = CatalogueRead, version = 1)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// Version 0.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 0)]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// An unknown option.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1, colour = "red")]
/// fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// An `async` function.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// async fn demo_list(args: DemoArgs) -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// No argument type.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// fn demo_list() -> Result<serde_json::Value, ToolError> { todo!() }
/// ```
///
/// A return type that is not a `Result`.
///
/// ```compile_fail
/// # use euc_agent_surface::{agent_tool, Args, CallContext, ToolError};
/// # #[derive(euc_reflect::Reflect)]
/// # struct DemoArgs {
/// #     /// How many.
/// #     limit: Option<u32>,
/// # }
/// /// Lists demos.
/// #[agent_tool(name = "demo_list", permission = CatalogueRead, version = 1)]
/// fn demo_list(args: DemoArgs) -> serde_json::Value { todo!() }
/// ```
#[cfg(doctest)]
pub mod agent_tool_mistakes {}

/// What `#[agent_tool]`'s expansion names. Not part of the API.
#[doc(hidden)]
pub mod __private {
    pub use euc_reflect::Reflect;
}
pub use contract::{check_contract, contract_examples, ContractProblem};
pub use schema::validate;
#[cfg(feature = "host")]
pub use token::{issue, Quotas, Signer, TokenClaims, TokenError, TokenLedger, TokenVerifier};

/// What a tool needs before it may run. Scopes are coarse so a person can reason about them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// Discovery, engine status, and module specs.
    CatalogueRead,
    /// Read project files and decode assets.
    AssetRead,
    /// Render images of assets and sessions.
    Capture,
    /// Open, step, snapshot and close headless sessions.
    SessionManage,
    /// Query worlds in open sessions.
    WorldRead,
    /// Change worlds in open sessions. Sessions live in memory, so the project is untouched.
    WorldWrite,
    /// Create and update tasks on the project's task board.
    TaskWrite,
    /// Write project files: today the saved settings (`settings_set`), later assets.
    AssetWrite,
    /// Drive a person's running studio through its `editor_*` tools. Its edits are staged for
    /// the person to accept.
    EditorDrive,
    /// Simulate network conditions on a session's transport (`netcode_inject_latency`, NETC-08).
    /// Dev and test builds only: the tools that need it exist only with a `tools` feature.
    NetSimulate,
    /// Write diagnostics captures into the project's capture folder, and remove the oldest
    /// past `diag.capture_keep` (`diag_capture_start`, `diag_capture_stop`; DIAG-14). It
    /// changes the project, so `--read-only` refuses it, and what a capture writes counts
    /// toward the token's capture quota.
    DiagWrite,
}

impl Permission {
    /// In token bit order: a new permission goes last, so earlier tokens keep their bits.
    pub const ALL: [Permission; 11] = [
        Permission::CatalogueRead,
        Permission::AssetRead,
        Permission::Capture,
        Permission::SessionManage,
        Permission::WorldRead,
        Permission::WorldWrite,
        Permission::TaskWrite,
        Permission::AssetWrite,
        Permission::EditorDrive,
        Permission::NetSimulate,
        Permission::DiagWrite,
    ];

    /// The scope name used in docs, logs and protocol metadata: `asset.read`.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::CatalogueRead => "catalogue.read",
            Permission::AssetRead => "asset.read",
            Permission::Capture => "capture",
            Permission::SessionManage => "session.manage",
            Permission::WorldRead => "world.read",
            Permission::WorldWrite => "world.write",
            Permission::TaskWrite => "task.write",
            Permission::AssetWrite => "asset.write",
            Permission::EditorDrive => "editor.drive",
            Permission::NetSimulate => "net.simulate",
            Permission::DiagWrite => "diag.write",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == name)
    }

    /// True when a tool with this permission only observes.
    pub fn is_read(self) -> bool {
        matches!(
            self,
            Permission::CatalogueRead
                | Permission::AssetRead
                | Permission::Capture
                | Permission::WorldRead
        )
    }

    /// True when a tool with this permission changes the project or the person's studio.
    pub fn changes_project(self) -> bool {
        matches!(
            self,
            Permission::TaskWrite
                | Permission::AssetWrite
                | Permission::EditorDrive
                | Permission::DiagWrite
        )
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The permissions a registry hands out to its callers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grants(BTreeSet<Permission>);

impl Grants {
    pub fn all() -> Self {
        Self(Permission::ALL.into_iter().collect())
    }

    /// Everything that leaves the project unchanged. Agents may still use throwaway sessions.
    pub fn read_only() -> Self {
        Self(
            Permission::ALL
                .into_iter()
                .filter(|p| !p.changes_project())
                .collect(),
        )
    }

    pub fn only(permissions: impl IntoIterator<Item = Permission>) -> Self {
        Self(permissions.into_iter().collect())
    }

    pub fn allows(&self, permission: Permission) -> bool {
        self.0.contains(&permission)
    }

    pub fn iter(&self) -> impl Iterator<Item = Permission> + '_ {
        self.0.iter().copied()
    }

    /// One bit per permission, at its index in [`Permission::ALL`], as tokens carry them.
    pub fn bits(&self) -> u32 {
        Permission::ALL
            .iter()
            .enumerate()
            .filter(|(_, p)| self.allows(**p))
            .fold(0, |bits, (index, _)| bits | (1 << index))
    }

    /// The permissions whose bits are set; bits past [`Permission::ALL`] are ignored.
    pub fn from_bits(bits: u32) -> Self {
        Self::only(
            Permission::ALL
                .into_iter()
                .enumerate()
                .filter(|(index, _)| bits & (1 << index) != 0)
                .map(|(_, p)| p),
        )
    }
}

/// One tool: its name, what it does, its input schema, and the permission it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolDesc {
    /// `<namespace>_<verb>`, lower case: `asset_inspect`.
    pub name: &'static str,
    /// A short title for people: "Inspect an asset".
    pub title: &'static str,
    /// What the tool does and when to use it, written for a model.
    pub summary: &'static str,
    /// JSON Schema of the arguments (an object schema; see [`validate`] for the keywords).
    pub input: Value,
    pub permission: Permission,
    /// The tool's contract version, raised when its arguments or result change incompatibly.
    pub version: u32,
    /// Calls that show how the tool is used. Each one must pass the input schema; the contract
    /// tests check them ([`check_contract`]).
    pub examples: Vec<ToolExample>,
    /// JSON Schema of the result's value, when the tool declares one (MCP-38): exported as the
    /// catalogue entry's `output`, and checked by verification's surface gate against what each
    /// example returns. Same keywords as [`ToolDesc::input`] ([`validate`]).
    pub output: Option<Value>,
}

/// One example call of a tool: what it shows, and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolExample {
    pub title: &'static str,
    pub args: Value,
}

impl ToolDesc {
    /// A tool that takes no arguments. Add them with [`ToolDesc::input`].
    pub fn new(
        name: &'static str,
        title: &'static str,
        summary: &'static str,
        permission: Permission,
    ) -> Self {
        Self {
            name,
            title,
            summary,
            input: serde_json::json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            permission,
            version: 1,
            examples: Vec::new(),
            output: None,
        }
    }

    /// Adds an example call.
    pub fn example(mut self, title: &'static str, args: Value) -> Self {
        self.examples.push(ToolExample { title, args });
        self
    }

    /// Adds an example call written as JSON text, as `#[agent_tool(example = "...")]` does.
    ///
    /// # Panics
    ///
    /// When `json` is not JSON, naming the tool.
    pub fn example_json(self, title: &'static str, json: &str) -> Self {
        let args = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("{}: example {json:?} is not JSON: {e}", self.name));
        self.example(title, args)
    }

    pub fn version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    pub fn input(mut self, schema: Value) -> Self {
        self.input = schema;
        self
    }

    /// Declares the JSON Schema of the result's value (MCP-38).
    pub fn output(mut self, schema: Value) -> Self {
        self.output = Some(schema);
        self
    }

    /// The part of the name before the first `_`.
    pub fn namespace(&self) -> &'static str {
        self.name.split('_').next().unwrap_or(self.name)
    }
}

/// What a tool returns: JSON for the model, plus images for clients that can show them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    pub value: Value,
    pub images: Vec<Image>,
    /// Bytes the call wrote to disk that count toward the token's capture quota, beside its
    /// images: a stopped diagnostics capture's files (DIAG-14).
    pub written_bytes: u64,
}

impl ToolOutput {
    pub fn new(value: Value) -> Self {
        Self {
            value,
            images: Vec::new(),
            written_bytes: 0,
        }
    }

    /// Charges `bytes` written to disk to the caller's capture quota (DIAG-14).
    pub fn with_written_bytes(mut self, bytes: u64) -> Self {
        self.written_bytes = bytes;
        self
    }

    pub fn with_image(mut self, image: Image) -> Self {
        self.images.push(image);
        self
    }
}

impl From<Value> for ToolOutput {
    fn from(value: Value) -> Self {
        Self::new(value)
    }
}

/// An encoded image, such as a PNG. Protocol adapters choose the transport encoding.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl Image {
    pub fn png(bytes: Vec<u8>) -> Self {
        Self {
            mime: "image/png",
            bytes,
        }
    }
}

/// Why a call failed. Every message is written for a model, so it says what to do next.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ToolError {
    #[error("unknown tool `{name}`. {hint}")]
    UnknownTool { name: String, hint: String },
    #[error("invalid input{}: {message}", at(.pointer))]
    InvalidInput { pointer: String, message: String },
    #[error("`{tool}` needs the `{permission}` permission, which this server does not grant")]
    PermissionDenied {
        tool: String,
        permission: Permission,
    },
    /// The caller's capability token is missing, does not check, or has expired.
    #[error("{0}")]
    Unauthorized(String),
    /// The token used up a quota. `retry_after_s` is set when waiting helps.
    #[error("quota {quota} used up{}", retry(.retry_after_s))]
    QuotaExceeded {
        quota: String,
        retry_after_s: Option<u64>,
    },
    #[error("{what} not found. {hint}")]
    NotFound { what: String, hint: String },
    #[error("{0}")]
    Failed(String),
    /// The call started and may still apply, but its result did not arrive in time. Unlike
    /// [`ToolError::Failed`], it must not be retried: read the state to see whether it applied
    /// (MCP-33).
    #[error("{0}")]
    OutcomeUnknown(String),
}

fn retry(after: &Option<u64>) -> String {
    match after {
        Some(s) => format!("; try again in {s} s"),
        None => "; ask for a new token".into(),
    }
}

fn at(pointer: &str) -> String {
    if pointer.is_empty() {
        String::new()
    } else {
        format!(" at `{pointer}`")
    }
}

impl ToolError {
    /// `pointer` is a JSON Pointer into the arguments, such as `/components/Name`.
    pub fn invalid(pointer: impl Into<String>, message: impl Into<String>) -> Self {
        Self::InvalidInput {
            pointer: pointer.into(),
            message: message.into(),
        }
    }

    pub fn not_found(what: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::NotFound {
            what: what.into(),
            hint: hint.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    /// A stable code for logs: `invalid_input`.
    pub fn code(&self) -> &'static str {
        match self {
            ToolError::UnknownTool { .. } => "unknown_tool",
            ToolError::InvalidInput { .. } => "invalid_input",
            ToolError::PermissionDenied { .. } => "permission_denied",
            ToolError::Unauthorized(_) => "unauthorized",
            ToolError::QuotaExceeded { .. } => "quota_exceeded",
            ToolError::NotFound { .. } => "not_found",
            ToolError::Failed(_) => "failed",
            ToolError::OutcomeUnknown(_) => "outcome_unknown",
        }
    }
}

/// Who is calling. Protocol adapters fill it in (MCP sends the client's name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallContext {
    /// The harness or person, such as `claude-code` or `studio`.
    pub client: String,
    /// The agent run the call belongs to, when the adapter knows one, such as one harness
    /// connection. The editor stages every change of one run as one group for review.
    pub run: Option<String>,
    /// The call replays a logged one. Only [`CallContext::replay`] sets it, never a name or any
    /// other value a client sends, so a client cannot claim what a replay may do.
    replay: bool,
}

impl CallContext {
    pub fn new(client: impl Into<String>) -> Self {
        Self {
            client: client.into(),
            run: None,
            replay: false,
        }
    }

    /// The context a host replays a logged call in, as `client`, which is only a label.
    pub fn replay(client: impl Into<String>) -> Self {
        Self {
            replay: true,
            ..Self::new(client)
        }
    }

    /// Whether the call replays a logged one ([`CallContext::replay`]).
    pub fn is_replay(&self) -> bool {
        self.replay
    }

    pub fn with_run(mut self, run: impl Into<String>) -> Self {
        self.run = Some(run.into());
        self
    }
}

/// A `&'static str` with the text of `text`, for tool names and descriptions that arrive at
/// run time (a studio's commands, a catalogue read from a file). Each distinct text is leaked
/// once per process, so memory grows only with the number of different names.
pub fn intern(text: &str) -> &'static str {
    static TEXTS: OnceLock<Mutex<BTreeMap<String, &'static str>>> = OnceLock::new();
    let texts = TEXTS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut texts = texts
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = texts.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_string().into_boxed_str());
    texts.insert(text.to_string(), leaked);
    leaked
}

/// Read access to arguments that already passed the tool's input schema.
#[derive(Clone, Copy, Debug)]
pub struct Args<'a>(pub &'a Value);

impl<'a> Args<'a> {
    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.get(key).filter(|value| !value.is_null())
    }

    pub fn str(&self, key: &str) -> Option<&'a str> {
        self.get(key)?.as_str()
    }

    /// Accepts `3` and `3.0`, as JSON Schema's `integer` does.
    pub fn u64(&self, key: &str) -> Option<u64> {
        let value = self.get(key)?;
        value.as_u64().or_else(|| {
            let float = value.as_f64()?;
            (float >= 0.0 && float.fract() == 0.0 && float <= u64::MAX as f64)
                .then_some(float as u64)
        })
    }

    pub fn f64(&self, key: &str) -> Option<f64> {
        self.get(key)?.as_f64()
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        self.get(key)?.as_bool()
    }

    /// For a key the schema marks required. A missing key means the schema and the
    /// handler disagree, which is reported instead of panicking.
    pub fn required_str(&self, key: &str) -> Result<&'a str, ToolError> {
        self.str(key)
            .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected a string"))
    }

    pub fn required_u64(&self, key: &str) -> Result<u64, ToolError> {
        self.u64(key)
            .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected an integer"))
    }
}

/// A module's tools. A host registers it with `Registry::register`.
pub trait AgentSurface: Send {
    /// The prefix of every tool name on this surface: `asset`. Lower-case letters and digits.
    fn namespace(&self) -> &'static str;

    /// One line about the namespace, shown by discovery.
    fn summary(&self) -> &'static str;

    /// The tools. Called when the surface is registered, and again after [`refresh`] says
    /// they changed.
    ///
    /// [`refresh`]: AgentSurface::refresh
    fn tools(&self) -> Vec<ToolDesc>;

    /// Looks again at what the surface offers. True when its tools changed since the last
    /// [`tools`](AgentSurface::tools) call, such as when a studio it serves opened or closed.
    /// `Registry::refresh` calls it. Most surfaces never change, which is the default.
    fn refresh(&mut self) -> bool {
        false
    }

    /// Runs `tool`. The registry has already checked its permission and input schema.
    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_names_round_trip_and_read_only_keeps_the_project_unchanged() {
        for permission in Permission::ALL {
            assert_eq!(Permission::parse(permission.as_str()), Some(permission));
        }
        let read_only = Grants::read_only();
        assert!(read_only.allows(Permission::AssetRead));
        assert!(read_only.allows(Permission::WorldWrite));
        assert!(!read_only.allows(Permission::TaskWrite));
        assert!(!read_only.allows(Permission::EditorDrive));
        assert!(Grants::all().allows(Permission::TaskWrite));
        for grants in [
            Grants::all(),
            read_only,
            Grants::only([Permission::Capture]),
        ] {
            assert_eq!(Grants::from_bits(grants.bits()), grants);
        }
    }

    #[test]
    fn errors_read_as_next_steps() {
        let error = ToolError::invalid("/path", "expected a string");
        assert_eq!(
            error.to_string(),
            "invalid input at `/path`: expected a string"
        );
        assert_eq!(ToolError::invalid("", "x").to_string(), "invalid input: x");
        let denied = ToolError::PermissionDenied {
            tool: "tasks_create".into(),
            permission: Permission::TaskWrite,
        };
        assert!(denied.to_string().contains("`task.write`"));
        assert_eq!(denied.code(), "permission_denied");
    }

    #[test]
    fn interned_text_is_shared_and_runs_ride_on_the_context() {
        let a = intern(&format!("editor_cmd_{}", "x"));
        let b = intern("editor_cmd_x");
        assert!(std::ptr::eq(a, b));
        let ctx = CallContext::new("claude-code").with_run("task-3");
        assert_eq!(ctx.run.as_deref(), Some("task-3"));
        assert_eq!(CallContext::new("cli").run, None);
    }

    #[test]
    fn args_accept_integral_floats() {
        let value = serde_json::json!({ "n": 3.0, "m": 2, "s": "x", "z": null });
        let args = Args(&value);
        assert_eq!(args.u64("n"), Some(3));
        assert_eq!(args.u64("m"), Some(2));
        assert_eq!(args.str("s"), Some("x"));
        assert_eq!(args.get("z"), None);
        assert!(args.required_str("missing").is_err());
    }
}
