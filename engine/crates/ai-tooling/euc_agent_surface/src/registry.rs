//! The registry: every surface's tools in one catalogue, with checks and an audit trail.

use std::time::Instant;

use serde_json::{json, Value};

use crate::profile::ToolProfile;
use crate::resources::Resources;
use crate::token::{Authority, TokenLedger};
use crate::{
    validate, AgentSurface, Args, AuditEntry, AuditLog, CallContext, Grants, Outcome, Permission,
    TokenClaims, TokenError, TokenVerifier, ToolDesc, ToolError, ToolOutput,
};

/// Why a surface could not be registered.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("namespace `{0}` must be lower-case letters and digits, starting with a letter")]
    BadNamespace(String),
    #[error("namespace `{0}` is already registered")]
    DuplicateNamespace(String),
    #[error("tool `{tool}` must be named `{namespace}_<verb>` in lower case")]
    BadToolName { tool: String, namespace: String },
    #[error("tool `{0}` is listed twice")]
    DuplicateTool(String),
    #[error("tool `{0}` needs an object input schema")]
    BadSchema(String),
    #[error("{0}")]
    BadProfile(String),
    #[error("no tool profile `{id}`; profiles: {known}")]
    UnknownProfile { id: String, known: String },
}

/// A namespace as discovery shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamespaceInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub tools: usize,
}

struct Entry {
    namespace: &'static str,
    summary: &'static str,
    tools: Vec<ToolDesc>,
    surface: Option<Box<dyn AgentSurface>>,
}

/// Every registered surface. Calls go through [`Registry::call`], which checks the tool's
/// permission against the [`Grants`], validates the arguments against its schema, runs it,
/// and appends an [`AuditEntry`].
///
/// The registry adds a `surface` namespace for discovery: `surface_namespaces`,
/// `surface_describe`, `surface_search` and `surface_profiles`. They keep a model's context
/// small when the catalogue grows past what fits in one tool list, as do tool profiles
/// ([`ToolProfile`], [`Registry::use_profile`]).
pub struct Registry {
    entries: Vec<Entry>,
    grants: Grants,
    audit: Option<AuditLog>,
    /// Set when calls need a capability token.
    authority: Option<Authority>,
    /// Where token quota use is counted: this registry's own unless one is shared with it.
    ledger: TokenLedger,
    /// Unix milliseconds, for token expiry and quotas.
    clock: fn() -> u64,
    router: Option<Box<dyn CallRouter>>,
    resources: Option<Resources>,
    /// The tool profiles a client may pick (MCP-12), sorted by id.
    profiles: Vec<ToolProfile>,
    /// The profile [`Registry::listed_tools`] lists, if one is picked.
    profile: Option<usize>,
}

/// Sees every admitted call, before and after it runs, and may run it somewhere else: a host
/// forwards calls on a session that lives in another process, and records the calls that
/// change a session. A routed call is still checked, audited and charged here.
pub trait CallRouter: Send {
    /// Runs the call elsewhere and returns its result, or `None` to run it here.
    fn route(
        &mut self,
        tool: &str,
        args: &Value,
        permission: Permission,
        ctx: &CallContext,
    ) -> Option<Result<ToolOutput, ToolError>>;

    /// Called with the result of a call [`CallRouter::route`] left to run here.
    fn after(
        &mut self,
        _tool: &str,
        _args: &Value,
        _permission: Permission,
        _result: &Result<ToolOutput, ToolError>,
    ) {
    }
}

impl Registry {
    pub fn new(grants: Grants) -> Self {
        Self {
            entries: vec![Entry {
                namespace: "surface",
                summary: "Find tools: list namespaces, describe one, or search by keyword.",
                tools: discovery_tools(),
                surface: None,
            }],
            grants,
            audit: None,
            authority: None,
            ledger: TokenLedger::new(),
            clock: crate::audit::unix_ms,
            router: None,
            resources: None,
            profiles: Vec::new(),
            profile: None,
        }
    }

    /// Offers `profiles` to clients ([`ToolProfile`]): checked, sorted by id, one per id.
    pub fn with_profiles(mut self, profiles: Vec<ToolProfile>) -> Result<Self, RegistryError> {
        let mut profiles = profiles;
        profiles.sort_by(|a, b| a.id.cmp(&b.id));
        for (i, profile) in profiles.iter().enumerate() {
            profile.validate().map_err(RegistryError::BadProfile)?;
            if i > 0 && profiles[i - 1].id == profile.id {
                return Err(RegistryError::BadProfile(format!(
                    "profile `{}` is listed twice",
                    profile.id
                )));
            }
        }
        self.profiles = profiles;
        self.profile = None;
        Ok(self)
    }

    /// Every profile, sorted by id.
    pub fn profiles(&self) -> &[ToolProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: &str) -> Option<&ToolProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The profile picked with [`Registry::use_profile`].
    pub fn active_profile(&self) -> Option<&ToolProfile> {
        self.profile.map(|i| &self.profiles[i])
    }

    /// Lists only `id`'s tools from now on, or every allowed tool for `None`.
    pub fn use_profile(&mut self, id: Option<&str>) -> Result<(), RegistryError> {
        self.profile = match id {
            None => None,
            Some(id) => Some(
                self.profiles
                    .iter()
                    .position(|p| p.id == id)
                    .ok_or_else(|| RegistryError::UnknownProfile {
                        id: id.to_string(),
                        known: self
                            .profiles
                            .iter()
                            .map(|p| p.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    })?,
            ),
        };
        Ok(())
    }

    /// What a client lists: the allowed tools, only the active profile's when one is picked,
    /// and always the discovery tools (`surface_*`), so the rest can still be found.
    pub fn listed_tools(&self) -> Vec<&ToolDesc> {
        let profile = self.active_profile();
        self.allowed_tools()
            .into_iter()
            .filter(|tool| {
                profile.is_none_or(|p| tool.namespace() == "surface" || p.includes(tool.name))
            })
            .collect()
    }

    /// Passes every admitted call through `router` ([`CallRouter`]).
    pub fn with_router(mut self, router: impl CallRouter + 'static) -> Self {
        self.router = Some(Box::new(router));
        self
    }

    /// Run calls only under a capability token signed by `verifier`'s issuer
    /// ([`Registry::present_token`]). A call then needs the scope in both the grants and the
    /// token, and the token's quotas apply.
    pub fn with_token_verifier(mut self, verifier: TokenVerifier) -> Self {
        self.authority = Some(Authority::new(verifier, self.ledger.clone()));
        self
    }

    /// Counts token quota use in `ledger` instead of a ledger of this registry's own, so the
    /// registries a server makes for its connections count a token's use once between them.
    /// It may be called before or after [`Registry::with_token_verifier`].
    pub fn with_token_ledger(mut self, ledger: TokenLedger) -> Self {
        if let Some(authority) = self.authority.as_mut() {
            authority.usage = ledger.clone();
        }
        self.ledger = ledger;
        self
    }

    /// Reads time from `clock` (Unix milliseconds) instead of the system clock, for tests.
    pub fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    /// Takes the caller's capability token for later calls. A token whose signature does not
    /// check is kept as the reason later calls are refused. Without a verifier this does
    /// nothing and returns [`TokenError::Missing`].
    pub fn present_token(&mut self, token: &str) -> Result<TokenClaims, TokenError> {
        match self.authority.as_mut() {
            Some(authority) => authority.present(token).cloned(),
            None => Err(TokenError::Missing),
        }
    }

    /// The claims of the token calls run under, when there is a valid one.
    pub fn token(&self) -> Option<&TokenClaims> {
        self.authority.as_ref()?.token.as_ref().ok()
    }

    /// True when calls need a capability token.
    pub fn needs_token(&self) -> bool {
        self.authority.is_some()
    }

    /// True when a caller may use a tool with `permission`: the grants allow it and, when
    /// tokens are needed, so does the token.
    pub fn permits(&self, permission: Permission) -> bool {
        self.grants.allows(permission)
            && self
                .authority
                .as_ref()
                .is_none_or(|authority| authority.allows(permission))
    }

    /// Write every call to `audit`.
    pub fn with_audit(mut self, audit: AuditLog) -> Self {
        self.audit = Some(audit);
        self
    }

    /// Where a protocol adapter puts results too large to return inline, and the inline limit.
    pub fn with_resources(mut self, resources: Resources) -> Self {
        self.resources = Some(resources);
        self
    }

    pub fn resources(&self) -> Option<&Resources> {
        self.resources.as_ref()
    }

    pub fn grants(&self) -> &Grants {
        &self.grants
    }

    pub fn audit(&self) -> Option<&AuditLog> {
        self.audit.as_ref()
    }

    pub fn register(&mut self, surface: impl AgentSurface + 'static) -> Result<(), RegistryError> {
        let namespace = surface.namespace();
        let valid = namespace.starts_with(|c: char| c.is_ascii_lowercase())
            && namespace
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !valid {
            return Err(RegistryError::BadNamespace(namespace.into()));
        }
        if self
            .entries
            .iter()
            .any(|entry| entry.namespace == namespace)
        {
            return Err(RegistryError::DuplicateNamespace(namespace.into()));
        }
        let tools = surface.tools();
        for (index, tool) in tools.iter().enumerate() {
            check_tool(namespace, tool, &tools[..index])?;
        }
        self.entries.push(Entry {
            namespace,
            summary: surface.summary(),
            tools,
            surface: Some(Box::new(surface)),
        });
        Ok(())
    }

    /// Asks every surface whether its tools changed ([`AgentSurface::refresh`]) and reads the
    /// new list of each one that did. A tool whose name or schema breaks the rules
    /// [`Registry::register`] checks is left out, with a line on stderr. True when any list
    /// changed, so a protocol adapter can tell its client to list the tools again.
    pub fn refresh(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            let Some(surface) = entry.surface.as_mut() else {
                continue;
            };
            if !surface.refresh() {
                continue;
            }
            let mut kept: Vec<ToolDesc> = Vec::new();
            for tool in surface.tools() {
                match check_tool(entry.namespace, &tool, &kept) {
                    Ok(()) => kept.push(tool),
                    Err(error) => eprintln!("eucalyptus: left out a tool: {error}"),
                }
            }
            if kept != entry.tools {
                entry.tools = kept;
                changed = true;
            }
        }
        changed
    }

    /// Every tool, sorted by name, including tools the grants do not allow.
    pub fn tools(&self) -> Vec<&ToolDesc> {
        let mut tools: Vec<&ToolDesc> =
            self.entries.iter().flat_map(|entry| &entry.tools).collect();
        tools.sort_by_key(|tool| tool.name);
        tools
    }

    /// The tools a caller may use. This is what a client should list.
    pub fn allowed_tools(&self) -> Vec<&ToolDesc> {
        self.tools()
            .into_iter()
            .filter(|tool| self.permits(tool.permission))
            .collect()
    }

    pub fn tool(&self, name: &str) -> Option<&ToolDesc> {
        self.entries
            .iter()
            .flat_map(|entry| &entry.tools)
            .find(|tool| tool.name == name)
    }

    pub fn namespaces(&self) -> Vec<NamespaceInfo> {
        self.entries
            .iter()
            .map(|entry| NamespaceInfo {
                name: entry.namespace,
                summary: entry.summary,
                tools: entry.tools.len(),
            })
            .collect()
    }

    /// The whole catalogue as JSON, for spec search and verification's `DocFreshness` gate:
    /// `{engine_build, namespaces: [{name, summary, tools: [{name, title, summary, permission,
    /// version, input, examples}]}]}`, namespaces and tools sorted by name. It holds no time, so
    /// the same catalogue always exports the same bytes.
    pub fn export_catalogue(&self, engine_build: &str) -> Value {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        entries.sort_by_key(|entry| entry.namespace);
        let namespaces: Vec<Value> = entries
            .into_iter()
            .map(|entry| {
                let mut tools: Vec<&ToolDesc> = entry.tools.iter().collect();
                tools.sort_by_key(|tool| tool.name);
                let tools: Vec<Value> = tools
                    .into_iter()
                    .map(|tool| {
                        let mut entry = json!({
                            "name": tool.name,
                            "title": tool.title,
                            "summary": tool.summary,
                            "permission": tool.permission.as_str(),
                            "version": tool.version,
                            "input": tool.input,
                            "examples": examples_json(tool),
                        });
                        // Only a tool that declares one has `output` (MCP-38).
                        if let Some(output) = &tool.output {
                            entry["output"] = output.clone();
                        }
                        entry
                    })
                    .collect();
                json!({ "name": entry.namespace, "summary": entry.summary, "tools": tools })
            })
            .collect();
        json!({ "engine_build": engine_build, "namespaces": namespaces })
    }

    /// Runs one tool call and records it in the audit log.
    pub fn call(
        &mut self,
        name: &str,
        args: &Value,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        // Tool calls run outside the fixed tick; the audit log records how long each took.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        let empty = json!({});
        let args = if args.is_null() { &empty } else { args };
        let (result, admitted) = self.dispatch(name, args, ctx);
        #[allow(clippy::disallowed_methods)]
        let duration_us = started.elapsed().as_micros() as u64;
        if let (Some(authority), Some(permission)) = (self.authority.as_mut(), admitted) {
            authority.record(permission, duration_us, result.as_ref().ok());
        }
        if let Some(audit) = &self.audit {
            let mut entry = AuditEntry::new(&ctx.client, name, args);
            entry.duration_us = duration_us;
            entry.token = self.authority.as_ref().and_then(Authority::token_id);
            if let Err(error) = &result {
                entry.outcome = match error {
                    ToolError::PermissionDenied { .. }
                    | ToolError::Unauthorized(_)
                    | ToolError::QuotaExceeded { .. } => Outcome::Denied,
                    ToolError::OutcomeUnknown(_) => Outcome::Unknown,
                    _ => Outcome::Error,
                };
                let error = error.to_string();
                entry.error = Some(crate::audit::redact_urls(&error).unwrap_or(error));
            }
            if let Err(error) = audit.append(&entry) {
                eprintln!(
                    "eucalyptus: audit log {} not written: {error}",
                    audit.path().display()
                );
            }
        }
        result
    }

    /// Runs the call, and names the permission it was admitted under, if it was.
    fn dispatch(
        &mut self,
        name: &str,
        args: &Value,
        ctx: &CallContext,
    ) -> (Result<ToolOutput, ToolError>, Option<Permission>) {
        match self.admit(name, args) {
            Ok((index, permission)) => {
                if let Some(routed) = self
                    .router
                    .as_mut()
                    .and_then(|router| router.route(name, args, permission, ctx))
                {
                    return (routed, Some(permission));
                }
                let result = match self.entries[index].surface.as_mut() {
                    Some(surface) => surface.call(name, Args(args), ctx),
                    None => self.discover(name, Args(args)),
                };
                if let Some(router) = self.router.as_mut() {
                    router.after(name, args, permission, &result);
                }
                (result, Some(permission))
            }
            Err(error) => (Err(error), None),
        }
    }

    /// Checks a call before it runs: the tool exists, the grants and token allow it, it is
    /// within the token's quotas, and its arguments match the schema.
    fn admit(&mut self, name: &str, args: &Value) -> Result<(usize, Permission), ToolError> {
        let Some((index, tool)) = self.entries.iter().enumerate().find_map(|(index, entry)| {
            entry
                .tools
                .iter()
                .find(|tool| tool.name == name)
                .map(|tool| (index, tool))
        }) else {
            // An unknown name still costs a call against the token's quota: each refusal is an
            // audit entry, and free ones could push every kept segment out (MCP-03).
            if let Some(authority) = self.authority.as_mut() {
                authority.admit_unknown((self.clock)())?;
            }
            return Err(ToolError::UnknownTool {
                name: name.into(),
                hint: self.unknown_tool_hint(name),
            });
        };
        let permission = tool.permission;
        if !self.grants.allows(permission) {
            return Err(ToolError::PermissionDenied {
                tool: name.into(),
                permission,
            });
        }
        validate(&tool.input, args)?;
        if let Some(authority) = self.authority.as_mut() {
            authority.admit(name, permission, (self.clock)())?;
        }
        Ok((index, permission))
    }

    fn unknown_tool_hint(&self, name: &str) -> String {
        let namespace = name.split('_').next().unwrap_or(name);
        let close: Vec<&str> = self
            .tools()
            .into_iter()
            .filter(|tool| tool.namespace() == namespace)
            .map(|tool| tool.name)
            .collect();
        if close.is_empty() {
            "Call `surface_namespaces` or `surface_search` to find tools.".into()
        } else {
            format!("Tools in `{namespace}`: {}.", close.join(", "))
        }
    }

    fn discover(&self, name: &str, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        match name {
            "surface_namespaces" => {
                let namespaces: Vec<Value> = self
                    .namespaces()
                    .into_iter()
                    .map(|ns| json!({ "name": ns.name, "summary": ns.summary, "tools": ns.tools }))
                    .collect();
                Ok(json!({ "namespaces": namespaces }).into())
            }
            "surface_describe" => {
                let namespace = args.required_str("namespace")?;
                let Some(entry) = self.entries.iter().find(|e| e.namespace == namespace) else {
                    let known: Vec<&str> = self.entries.iter().map(|e| e.namespace).collect();
                    return Err(ToolError::not_found(
                        format!("namespace `{namespace}`"),
                        format!("Namespaces: {}.", known.join(", ")),
                    ));
                };
                let tools: Vec<Value> = entry.tools.iter().map(|t| self.describe(t)).collect();
                Ok(
                    json!({ "namespace": namespace, "summary": entry.summary, "tools": tools })
                        .into(),
                )
            }
            "surface_profiles" => {
                let profiles: Vec<Value> = self
                    .profiles
                    .iter()
                    .map(|p| {
                        let count = self.tools().iter().filter(|t| p.includes(t.name)).count();
                        json!({
                            "id": p.id,
                            "summary": p.summary,
                            "tool_count": count,
                            "active": self.active_profile().is_some_and(|a| a.id == p.id)
                        })
                    })
                    .collect();
                Ok(json!({ "profiles": profiles }).into())
            }
            "surface_search" => {
                let query = args.required_str("query")?.to_lowercase();
                let words: Vec<&str> = query.split_whitespace().collect();
                let limit = args.u64("limit").unwrap_or(8) as usize;
                let mut hits: Vec<(u32, &ToolDesc)> = self
                    .tools()
                    .into_iter()
                    .map(|tool| (score(tool, &words), tool))
                    .filter(|(score, _)| *score > 0)
                    .collect();
                hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(b.1.name)));
                let tools: Vec<Value> = hits
                    .into_iter()
                    .take(limit)
                    .map(|(_, tool)| self.describe(tool))
                    .collect();
                Ok(json!({ "query": query, "tools": tools }).into())
            }
            _ => Err(ToolError::failed(format!("`{name}` has no handler"))),
        }
    }

    fn describe(&self, tool: &ToolDesc) -> Value {
        json!({
            "name": tool.name,
            "title": tool.title,
            "summary": tool.summary,
            "permission": tool.permission.as_str(),
            "allowed": self.permits(tool.permission),
            "input": tool.input,
            "examples": examples_json(tool),
        })
    }
}

/// A tool's name is `<namespace>_<verb>` in lower case, not listed in `before`, and its input
/// schema is an object schema.
fn check_tool(
    namespace: &'static str,
    tool: &ToolDesc,
    before: &[ToolDesc],
) -> Result<(), RegistryError> {
    let verb = tool
        .name
        .strip_prefix(namespace)
        .and_then(|rest| rest.strip_prefix('_'));
    let verb_ok = verb.is_some_and(|verb| {
        verb.starts_with(|c: char| c.is_ascii_lowercase())
            && verb
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    });
    if !verb_ok {
        return Err(RegistryError::BadToolName {
            tool: tool.name.into(),
            namespace: namespace.into(),
        });
    }
    if before.iter().any(|other| other.name == tool.name) {
        return Err(RegistryError::DuplicateTool(tool.name.into()));
    }
    if tool.input.get("type") != Some(&json!("object")) {
        return Err(RegistryError::BadSchema(tool.name.into()));
    }
    Ok(())
}

/// A tool's contract examples ([`crate::contract_examples`]) as `[{title, args}]`.
fn examples_json(tool: &ToolDesc) -> Vec<Value> {
    crate::contract_examples(tool)
        .into_iter()
        .map(|example| json!({ "title": example.title, "args": example.args }))
        .collect()
}

/// Name hits count three, title hits two, summary hits one.
fn score(tool: &ToolDesc, words: &[&str]) -> u32 {
    let title = tool.title.to_lowercase();
    let summary = tool.summary.to_lowercase();
    words
        .iter()
        .map(|word| {
            3 * u32::from(tool.name.contains(word))
                + 2 * u32::from(title.contains(word))
                + u32::from(summary.contains(word))
        })
        .sum()
}

fn discovery_tools() -> Vec<ToolDesc> {
    vec![
        ToolDesc::new(
            "surface_namespaces",
            "List tool namespaces",
            "Lists every tool namespace with a one-line summary and its tool count. Start here when you do not know which tools exist.",
            Permission::CatalogueRead,
        )
        .output(serde_json::json!({"type": "object", "properties": {"namespaces": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "summary": {"type": "string"}, "tools": {"type": "integer"}}}}}, "required": ["namespaces"]})),
        ToolDesc::new(
            "surface_describe",
            "Describe a namespace",
            "Lists the tools in one namespace with their summaries, permissions and input schemas.",
            Permission::CatalogueRead,
        )
        .output(serde_json::json!({"type": "object", "properties": {"namespace": {"type": "string"}, "summary": {"type": "string"}, "tools": {"type": "array", "items": {"type": "object", "properties": {"allowed": {"type": "boolean"}, "examples": {"type": "array", "items": {"type": "object"}}, "input": {"type": "object", "properties": {"additionalProperties": {"type": "boolean"}, "properties": {"type": "object"}, "type": {"type": "string"}, "required": {"type": "array"}}}, "name": {"type": "string"}, "permission": {"type": "string"}, "summary": {"type": "string"}, "title": {"type": "string"}}}}}, "required": ["namespace", "summary", "tools"]}))
        .example("The asset tools", serde_json::json!({"namespace": "asset"}))
        .input(json!({
            "type": "object",
            "properties": {
                "namespace": { "type": "string", "description": "A namespace from surface_namespaces, such as `asset`." }
            },
            "required": ["namespace"],
            "additionalProperties": false
        })),
        ToolDesc::new(
            "surface_profiles",
            "List tool profiles",
            "Lists the tool profiles: named sets of tools for one kind of task, such as gameplay_debug, with how many tools each holds and which one this connection lists. A client picks one at initialize (`_meta` `eucalyptus/profile`) or with `eucalyptus-mcp serve --profile`; tools outside it can still be found with surface_search and called.",
            Permission::CatalogueRead,
        )
        .output(serde_json::json!({"type": "object", "properties": {"profiles": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "summary": {"type": "string"}, "tool_count": {"type": "integer"}, "active": {"type": "boolean"}}}}}, "required": ["profiles"]})),
        ToolDesc::new(
            "surface_search",
            "Search tools",
            "Finds tools whose name, title or summary match the query words, best first.",
            Permission::CatalogueRead,
        )
        .output(serde_json::json!({"type": "object", "properties": {"query": {"type": "string"}, "tools": {"type": "array", "items": {"type": "object", "properties": {"allowed": {"type": "boolean"}, "examples": {"type": "array", "items": {"type": "object"}}, "input": {"type": "object", "properties": {"additionalProperties": {"type": "boolean"}, "properties": {"type": "object"}, "required": {"type": "array"}, "type": {"type": "string"}}}, "name": {"type": "string"}, "permission": {"type": "string"}, "summary": {"type": "string"}, "title": {"type": "string"}}}}}, "required": ["query", "tools"]}))
        .example("Tools that preview meshes", serde_json::json!({"query": "mesh preview"}))
        .input(json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "minLength": 1, "description": "Words to match, such as `mesh preview`." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 8 }
            },
            "required": ["query"],
            "additionalProperties": false
        })),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo {
        calls: usize,
    }

    impl AgentSurface for Echo {
        fn namespace(&self) -> &'static str {
            "echo"
        }

        fn summary(&self) -> &'static str {
            "Says things back."
        }

        fn tools(&self) -> Vec<ToolDesc> {
            vec![
                ToolDesc::new(
                    "echo_say",
                    "Say",
                    "Returns the text.",
                    Permission::CatalogueRead,
                )
                .input(json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"],
                    "additionalProperties": false
                }))
                .output(json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" }, "by": { "type": "string" } },
                    "required": ["text", "by"]
                })),
                ToolDesc::new("echo_note", "Note", "Writes a note.", Permission::TaskWrite),
            ]
        }

        fn call(
            &mut self,
            tool: &str,
            args: Args<'_>,
            ctx: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            self.calls += 1;
            match tool {
                "echo_say" => {
                    Ok(json!({ "text": args.required_str("text")?, "by": ctx.client }).into())
                }
                _ => Ok(json!({}).into()),
            }
        }
    }

    /// A surface whose one call starts and never reports back.
    struct Lost;

    impl AgentSurface for Lost {
        fn namespace(&self) -> &'static str {
            "lost"
        }

        fn summary(&self) -> &'static str {
            "Starts calls it cannot finish."
        }

        fn tools(&self) -> Vec<ToolDesc> {
            vec![ToolDesc::new(
                "lost_call",
                "Lost",
                "Starts and never reports back.",
                Permission::CatalogueRead,
            )]
        }

        fn call(
            &mut self,
            _tool: &str,
            _args: Args<'_>,
            _ctx: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            Err(ToolError::OutcomeUnknown("claimed, outcome unknown".into()))
        }
    }

    struct Named(&'static str, &'static str);

    impl AgentSurface for Named {
        fn namespace(&self) -> &'static str {
            self.0
        }

        fn summary(&self) -> &'static str {
            ""
        }

        fn tools(&self) -> Vec<ToolDesc> {
            vec![ToolDesc::new(self.1, "", "", Permission::CatalogueRead)]
        }

        fn call(&mut self, _: &str, _: Args<'_>, _: &CallContext) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::default())
        }
    }

    /// MCP-38: a tool that declares an output schema exports it as `output`; one that does not
    /// has no `output` key.
    #[test]
    fn the_catalogue_exports_declared_output_schemas() {
        let mut registry = Registry::new(Grants::read_only());
        registry.register(Echo { calls: 0 }).unwrap();
        let catalogue = registry.export_catalogue("test");
        let tools = catalogue["namespaces"][0]["tools"].as_array().unwrap();
        let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(
            tool("echo_say")["output"]["required"],
            json!(["text", "by"])
        );
        assert!(tool("echo_note").get("output").is_none());
        // The declared schema holds for what the tool returns.
        let out = registry
            .call(
                "echo_say",
                &json!({ "text": "hi" }),
                &CallContext::new("test"),
            )
            .unwrap();
        crate::validate(&tool("echo_say")["output"], &out.value).unwrap();
    }

    #[test]
    fn calls_are_checked_then_run() {
        let mut registry = Registry::new(Grants::read_only());
        registry.register(Echo { calls: 0 }).unwrap();
        let ctx = CallContext::new("test");
        let out = registry
            .call("echo_say", &json!({ "text": "hi" }), &ctx)
            .unwrap();
        assert_eq!(out.value, json!({ "text": "hi", "by": "test" }));
        assert!(matches!(
            registry.call("echo_say", &json!({}), &ctx),
            Err(ToolError::InvalidInput { .. })
        ));
        assert!(matches!(
            registry.call("echo_note", &Value::Null, &ctx),
            Err(ToolError::PermissionDenied {
                permission: Permission::TaskWrite,
                ..
            })
        ));
        let Err(ToolError::UnknownTool { hint, .. }) =
            registry.call("echo_shout", &json!({}), &ctx)
        else {
            panic!("expected an unknown tool");
        };
        assert_eq!(hint, "Tools in `echo`: echo_note, echo_say.");
        let allowed: Vec<&str> = registry.allowed_tools().iter().map(|t| t.name).collect();
        assert!(allowed.contains(&"echo_say"));
        assert!(!allowed.contains(&"echo_note"));
    }

    #[test]
    fn names_are_enforced() {
        let mut registry = Registry::new(Grants::all());
        assert_eq!(
            registry.register(Named("Bad", "Bad_x")),
            Err(RegistryError::BadNamespace("Bad".into()))
        );
        assert_eq!(
            registry.register(Named("good", "other_x")),
            Err(RegistryError::BadToolName {
                tool: "other_x".into(),
                namespace: "good".into()
            })
        );
        assert_eq!(
            registry.register(Named("good", "good.dot")),
            Err(RegistryError::BadToolName {
                tool: "good.dot".into(),
                namespace: "good".into()
            })
        );
        registry.register(Named("good", "good_list")).unwrap();
        assert_eq!(
            registry.register(Named("good", "good_list")),
            Err(RegistryError::DuplicateNamespace("good".into()))
        );
    }

    #[test]
    fn discovery_lists_describes_and_searches() {
        let mut registry = Registry::new(Grants::read_only());
        registry.register(Echo { calls: 0 }).unwrap();
        let ctx = CallContext::new("test");
        let namespaces = registry
            .call("surface_namespaces", &json!({}), &ctx)
            .unwrap();
        assert_eq!(namespaces.value["namespaces"][1]["name"], "echo");
        assert_eq!(namespaces.value["namespaces"][1]["tools"], 2);
        let described = registry
            .call("surface_describe", &json!({ "namespace": "echo" }), &ctx)
            .unwrap();
        assert_eq!(described.value["tools"][1]["allowed"], false);
        let found = registry
            .call("surface_search", &json!({ "query": "say text" }), &ctx)
            .unwrap();
        assert_eq!(found.value["tools"][0]["name"], "echo_say");
        assert!(matches!(
            registry.call("surface_describe", &json!({ "namespace": "nope" }), &ctx),
            Err(ToolError::NotFound { .. })
        ));
    }

    /// MCP-12: a profile narrows the list a client sees to its tools and the discovery tools;
    /// calls outside it still run, and `surface_profiles` lists every profile.
    #[test]
    fn profiles_narrow_the_listed_tools() {
        let profile = |id: &str, include: &[&str]| ToolProfile {
            id: id.into(),
            summary: format!("{id} work"),
            include: include.iter().map(|s| s.to_string()).collect(),
            exclude: Vec::new(),
        };
        let mut registry = Registry::new(Grants::all())
            .with_profiles(vec![profile("talk", &["echo_say"]), profile("all", &["*"])])
            .unwrap();
        registry.register(Echo { calls: 0 }).unwrap();
        assert_eq!(registry.profiles()[0].id, "all");
        let everything = registry.listed_tools().len();
        assert_eq!(everything, registry.allowed_tools().len());
        registry.use_profile(Some("talk")).unwrap();
        let listed: Vec<&str> = registry.listed_tools().iter().map(|t| t.name).collect();
        assert!(listed.contains(&"echo_say"));
        assert!(listed
            .iter()
            .all(|n| *n == "echo_say" || n.starts_with("surface_")));
        assert!(listed.contains(&"surface_profiles"));
        let ctx = CallContext::new("test");
        let shown = registry.call("surface_profiles", &json!({}), &ctx).unwrap();
        assert_eq!(shown.value["profiles"][1]["id"], "talk");
        assert_eq!(shown.value["profiles"][1]["tool_count"], 1);
        assert_eq!(shown.value["profiles"][1]["active"], true);
        assert_eq!(shown.value["profiles"][0]["active"], false);
        let unknown = registry.use_profile(Some("nope")).unwrap_err();
        assert!(unknown.to_string().contains("all, talk"), "{unknown}");
        registry.use_profile(None).unwrap();
        assert_eq!(registry.listed_tools().len(), everything);
        let twice = Registry::new(Grants::all())
            .with_profiles(vec![profile("a", &["*"]), profile("a", &["*"])])
            .err()
            .unwrap();
        assert!(twice.to_string().contains("twice"));
        assert!(Registry::new(Grants::all())
            .with_profiles(vec![profile("Bad", &["*"])])
            .is_err());
    }

    /// A surface whose tools come and go, like a studio that opens and closes.
    struct Live {
        open: std::sync::Arc<std::sync::atomic::AtomicBool>,
        listed: bool,
    }

    impl AgentSurface for Live {
        fn namespace(&self) -> &'static str {
            "live"
        }

        fn summary(&self) -> &'static str {
            "Comes and goes."
        }

        fn tools(&self) -> Vec<ToolDesc> {
            let mut tools = vec![ToolDesc::new(
                "live_status",
                "Status",
                "Always here.",
                Permission::CatalogueRead,
            )];
            if self.listed {
                tools.push(ToolDesc::new(
                    "live_poke",
                    "Poke",
                    "Only while open.",
                    Permission::CatalogueRead,
                ));
                // Broken names are left out, not fatal.
                tools.push(ToolDesc::new("other_x", "", "", Permission::CatalogueRead));
            }
            tools
        }

        fn refresh(&mut self) -> bool {
            let open = self.open.load(std::sync::atomic::Ordering::SeqCst);
            let changed = open != self.listed;
            self.listed = open;
            changed
        }

        fn call(
            &mut self,
            tool: &str,
            _: Args<'_>,
            _: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            Ok(json!({ "tool": tool }).into())
        }
    }

    #[test]
    fn refresh_picks_up_tools_that_come_and_go() {
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut registry = Registry::new(Grants::read_only());
        registry
            .register(Live {
                open: open.clone(),
                listed: false,
            })
            .unwrap();
        let ctx = CallContext::new("test");
        assert!(!registry.refresh(), "nothing changed yet");
        assert!(matches!(
            registry.call("live_poke", &json!({}), &ctx),
            Err(ToolError::UnknownTool { .. })
        ));
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(registry.refresh());
        assert!(registry.tool("live_poke").is_some());
        assert!(registry.tool("other_x").is_none(), "a bad name is left out");
        assert_eq!(
            registry.call("live_poke", &json!({}), &ctx).unwrap().value,
            json!({ "tool": "live_poke" })
        );
        assert!(!registry.refresh());
        open.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(registry.refresh());
        assert!(registry.tool("live_poke").is_none());
        assert!(registry.tool("live_status").is_some());
    }

    #[test]
    fn every_call_is_audited() {
        let dir = std::env::temp_dir().join(format!("euc_registry_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let audit = AuditLog::for_project(&dir);
        let mut registry = Registry::new(Grants::read_only()).with_audit(audit.clone());
        registry.register(Echo { calls: 0 }).unwrap();
        registry.register(Lost).unwrap();
        let ctx = CallContext::new("claude-code");
        registry
            .call("echo_say", &json!({ "text": "a" }), &ctx)
            .unwrap();
        let _ = registry.call("echo_note", &json!({}), &ctx);
        let _ = registry.call("nope_x", &json!({}), &ctx);
        let _ = registry.call("lost_call", &json!({}), &ctx);
        let tail = audit.tail(10);
        let outcomes: Vec<Outcome> = tail.iter().map(|entry| entry.outcome).collect();
        // A call whose outcome is unknown is not recorded as a plain error (MCP-33).
        assert_eq!(
            outcomes,
            [
                Outcome::Ok,
                Outcome::Denied,
                Outcome::Error,
                Outcome::Unknown
            ]
        );
        assert_eq!(tail[0].client, "claude-code");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
