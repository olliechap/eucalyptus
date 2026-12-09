//! `schema_read` (MCP-35): reflection's schema export (REFL-18, `euc.reflect.schema_export`
//! version 1) for the engine's script API registry, so agents see the script API's functions,
//! script types and every reflected type's JSON Schema before scripting's `script.api` exists.
//!
//! It reads the server's registry, `euc_script_engine_api::engine_registry()`: the engine's own
//! script API, the same for every session, which a game's items extend only inside the game. A
//! session's world types are already served by `ecs_*`. One section is read at a time, in path
//! order, filtered by a path prefix and paged, so a page stays well inside
//! `mcp.inline_result_max_bytes`; a type is also found by its `$id`
//! (`euc://schema/<path>/<version>`).

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_reflect::TypeRegistry;
use serde_json::{json, Value};

/// A page's default and largest sizes, in entries.
const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;
const SECTIONS: [&str; 3] = ["functions", "script_types", "types"];

/// Serves a registry's schema export.
pub struct SchemaSurface {
    export: Value,
}

impl SchemaSurface {
    /// The export of `registry`, taken once.
    pub fn new(registry: &TypeRegistry) -> Self {
        let text = registry.schema_export().to_json();
        let export = serde_json::from_str(&text).expect("the schema export is JSON");
        Self { export }
    }

    /// The engine's script API registry, as the server serves it.
    pub fn engine() -> Self {
        Self::new(&euc_script_engine_api::engine_registry())
    }

    fn entries(&self, section: &str) -> &[Value] {
        self.export[section].as_array().map_or(&[], Vec::as_slice)
    }

    fn read(&self, args: Args<'_>) -> Result<Value, ToolError> {
        if let Some(id) = args.str("id") {
            let found = self
                .entries("types")
                .iter()
                .find(|t| t["schema"]["$id"].as_str() == Some(id));
            return match found {
                Some(entry) => Ok(json!({ "type": entry })),
                None => Err(ToolError::not_found(
                    format!("type `{id}`"),
                    "Call schema_read with section `types` and a path prefix to list the type ids.",
                )),
            };
        }
        let section = args.str("section").unwrap_or("functions");
        if !SECTIONS.contains(&section) {
            return Err(ToolError::invalid(
                "/section",
                format!("expected one of {}", SECTIONS.join(", ")),
            ));
        }
        let prefix = args.str("prefix").unwrap_or("");
        let offset = args.u64("offset").unwrap_or(0);
        let limit = args.u64("limit").unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(ToolError::invalid(
                "/limit",
                format!("expected 1 to {MAX_LIMIT}"),
            ));
        }
        let matching: Vec<&Value> = self
            .entries(section)
            .iter()
            .filter(|e| e["path"].as_str().is_some_and(|p| p.starts_with(prefix)))
            .collect();
        let total = matching.len() as u64;
        let start = offset.min(total) as usize;
        let end = (offset.saturating_add(limit)).min(total) as usize;
        Ok(json!({
            "format": self.export["format"],
            "version": self.export["version"],
            "section": section,
            "prefix": prefix,
            "total": total,
            "offset": start,
            "items": &matching[start..end],
            "next_offset": (end < matching.len()).then_some(end),
        }))
    }
}

impl AgentSurface for SchemaSurface {
    fn namespace(&self) -> &'static str {
        "schema"
    }

    fn summary(&self) -> &'static str {
        "The engine's script API and reflected type schemas: reflection's schema export, read a section at a time."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![ToolDesc::new(
            "schema_read",
            "Read the script API and type schemas",
            "Reflection's schema export (format euc.reflect.schema_export, version 1) of the engine's script API registry. `section` picks `functions` (each script API function's path, id, signature, parameters, stability, since, docs and deprecation), `script_types` or `types` (every reflected type's JSON Schema at its `$id`, euc://schema/<path>/<version>), in path order, filtered by a path `prefix` and paged with `offset` and `limit` (next_offset is null on the last page). `id` returns one type by its `$id` instead. A game's own items are not in it.",
            Permission::CatalogueRead,
        )
        .output(serde_json::json!({"type": "object", "properties": {"format": {"type": "string"}, "items": {"type": "array", "items": {"type": "object", "properties": {"attrs": {"type": "array", "items": {"type": "object"}}, "callable": {"type": "boolean"}, "context": {"type": "array", "items": {"type": "object"}}, "deprecated": {}, "doc": {"type": "string"}, "fallible": {"type": "boolean"}, "id": {"type": "string"}, "name": {"type": "string"}, "owner": {}, "params": {"type": "array", "items": {"type": "object"}}, "path": {"type": "string"}, "receiver": {"type": "string"}, "returns": {"type": "object", "properties": {"schema": {"type": "object"}, "type": {"type": "string"}}}, "signature": {"type": "string"}, "since": {"type": ["null", "string"]}, "stability": {"type": "string"}, "kind": {"type": "string"}, "schema": {"type": "object", "properties": {"$id": {"type": "string"}, "$schema": {"type": "string"}, "oneOf": {"type": "array"}, "title": {"type": "string"}, "additionalProperties": {"type": "boolean"}, "properties": {"type": "object"}, "required": {"type": "array"}, "type": {"type": "string"}}}, "version": {"type": "integer"}}}}, "next_offset": {}, "offset": {"type": "integer"}, "prefix": {"type": "string"}, "section": {"type": "string"}, "total": {"type": "integer"}, "version": {"type": "integer"}}, "required": ["format", "items", "next_offset", "offset", "prefix", "section", "total", "version"]}))
        .example("The script API's functions", json!({}))
        .example("Weather's types", json!({ "section": "types", "prefix": "euc_weather" }))
        .input(json!({
            "type": "object",
            "properties": {
                "section": { "type": "string", "enum": SECTIONS },
                "prefix": { "type": "string", "description": "Only entries whose path starts with it." },
                "offset": { "type": "integer", "minimum": 0 },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT },
                "id": { "type": "string", "description": "A type's $id, euc://schema/<path>/<version>." }
            },
            "additionalProperties": false
        }))]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "schema_read" => self.read(args).map(ToolOutput::new),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(surface: &SchemaSurface, args: Value) -> Result<Value, ToolError> {
        surface.read(Args(&args))
    }

    /// The engine's export through the tool: functions by default, paged in path order, a
    /// prefix filter, a type by its `$id`, and refusals.
    #[test]
    fn schema_read_pages_the_engine_export() {
        let surface = SchemaSurface::engine();
        let all = read(&surface, json!({ "limit": 200 })).unwrap();
        assert_eq!(all["format"], "euc.reflect.schema_export");
        assert_eq!(all["version"], 1);
        assert_eq!(all["section"], "functions");
        let total = all["total"].as_u64().unwrap();
        assert!(total > 0, "the engine has script API functions");
        let paths: Vec<&str> = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted, "path order");
        // Two pages of one give the first two entries.
        let first = read(&surface, json!({ "limit": 1 })).unwrap();
        assert_eq!(first["items"][0]["path"], paths[0]);
        if total > 1 {
            assert_eq!(first["next_offset"], 1);
            let second = read(&surface, json!({ "limit": 1, "offset": 1 })).unwrap();
            assert_eq!(second["items"][0]["path"], paths[1]);
        }
        // A prefix keeps only its paths; one that matches nothing is an empty page.
        let prefix = paths[0].split("::").next().unwrap();
        let some = read(&surface, json!({ "prefix": prefix, "limit": 200 })).unwrap();
        assert!(some["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"].as_str().unwrap().starts_with(prefix)));
        let none = read(&surface, json!({ "prefix": "no_such_crate::" })).unwrap();
        assert_eq!(none["total"], 0);
        assert_eq!(none["next_offset"], Value::Null);
        // A type by its $id.
        let types = read(&surface, json!({ "section": "types", "limit": 1 })).unwrap();
        let id = types["items"][0]["schema"]["$id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(id.starts_with("euc://schema/"), "{id}");
        let one = read(&surface, json!({ "id": id })).unwrap();
        assert_eq!(one["type"], types["items"][0]);
        // Refusals.
        assert!(read(&surface, json!({ "id": "euc://schema/nope/1" })).is_err());
        assert!(read(&surface, json!({ "section": "modules" })).is_err());
        assert!(read(&surface, json!({ "limit": 201 })).is_err());
    }

    /// The largest page at `MAX_LIMIT`, in every section, fits `mcp.inline_result_max_bytes`'
    /// default, so a full page is never moved to the resource store (MCP-41). Every window of
    /// `MAX_LIMIT` entries is read, since a prefix's matches are a run of the path order.
    #[test]
    fn the_largest_page_fits_the_inline_result_cap() {
        let surface = SchemaSurface::engine();
        let cap = euc_agent_surface::resources::DEFAULT_INLINE_MAX_BYTES;
        for section in SECTIONS {
            let total = surface.entries(section).len() as u64;
            let mut largest = (0, 0);
            for offset in 0..=total.saturating_sub(MAX_LIMIT) {
                let page = read(
                    &surface,
                    json!({ "section": section, "offset": offset, "limit": MAX_LIMIT }),
                )
                .unwrap();
                // The text the server measures (`mcp::tool_result`).
                let bytes = page.to_string().len();
                if bytes > largest.0 {
                    largest = (bytes, offset);
                }
            }
            assert!(
                largest.0 <= cap,
                "the {section} page of {MAX_LIMIT} at offset {} is {} bytes, over the {cap}-byte inline cap",
                largest.1,
                largest.0
            );
        }
    }
}
