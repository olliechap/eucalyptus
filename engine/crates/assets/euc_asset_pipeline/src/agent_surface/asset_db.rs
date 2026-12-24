//! The asset database's tools in the `asset` namespace (ADB-02): records, queries, full-text
//! search, the dependency graph, provenance, and recording the provenance of bytes an agent
//! wrote. No tool approves generated or third-party bytes; that stays a person's action on the
//! task board.

use std::collections::BTreeSet;

use euc_agent_surface::{Args, CallContext, Permission, ToolDesc, ToolError};
use euc_asset_db::{
    types, AssetDb, AssetId, AssetQuery, AssetRecord, ContentHash, DbSettings, EdgeKind, EdgeMask,
    ImporterMeta, NewAsset, Origin, OriginKind, Severity,
};
use serde_json::{json, Value};

use super::{fail, AssetSurface};
use crate::importer_for;

/// The most nodes a dependency walk returns.
const MAX_GRAPH_NODES: usize = 500;
/// The licence an agent's write gets when the call names none.
const DEFAULT_LICENCE: &str = "LicenseRef-Studio-Internal";

fn content_arg() -> Value {
    json!({ "type": "string", "default": "content", "description": "Content folder relative to the project root." })
}

fn asset_arg() -> Value {
    json!({
        "type": "object",
        "properties": {
            "content": content_arg(),
            "id": { "type": "string", "description": "An asset id in UUID form." },
            "path": { "type": "string", "description": "A content-relative path, or `source#sub/path` for a sub-asset." }
        },
        "additionalProperties": false
    })
}

/// The tools this module adds to the asset surface.
pub(crate) fn tools() -> Vec<ToolDesc> {
    let walk = json!({
        "type": "object",
        "properties": {
            "content": content_arg(),
            "id": { "type": "string" },
            "path": { "type": "string" },
            "kinds": { "type": "array", "items": { "enum": ["hard", "soft", "build"] } },
            "depth": { "type": "integer", "minimum": 1, "maximum": 16, "default": 1 }
        },
        "additionalProperties": false
    });
    vec![
        ToolDesc::new(
            "asset_get",
            "Read an asset record",
            "One asset's record from the content folder's database: id, type, path, parent, tags, extracted metadata, description, budget profile, importer, source hash, provenance count, stored validation results and direct dependencies.",
            Permission::AssetRead,
        )
        .input(asset_arg()),
        ToolDesc::new(
            "asset_query",
            "Query assets",
            "Assets matching every filter given, sorted by path, one page at a time: types, tags (all or any), path prefix, name, the newest provenance origin, and stored validation severity.",
            Permission::AssetRead,
        )
        .input(json!({
            "type": "object",
            "properties": {
                "content": content_arg(),
                "types": { "type": "array", "items": { "type": "string" } },
                "tags_all": { "type": "array", "items": { "type": "string" } },
                "tags_any": { "type": "array", "items": { "type": "string" } },
                "path_prefix": { "type": "string" },
                "name_contains": { "type": "string" },
                "origin": { "enum": ["human", "agent", "generated", "third_party", "procedural"] },
                "validation": { "enum": ["info", "warning", "error", "ship_blocker"] },
                "offset": { "type": "integer", "minimum": 0 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50 }
            },
            "additionalProperties": false
        })),
        ToolDesc::new(
            "asset_search",
            "Search assets",
            "Full-text BM25 search over asset names, paths, types, tags, descriptions and what the last cook extracted from each source (a texture's `2048px`, `1200 triangles`, `12s`), with prefix matching on the last word. Ranking by meaning is the caller's job.",
            Permission::AssetRead,
        )
        .example("Meshes named box", serde_json::json!({"text": "box"}))
        .input(json!({
            "type": "object",
            "properties": {
                "content": content_arg(),
                "text": { "type": "string" },
                "k": { "type": "integer", "minimum": 1, "maximum": 200, "default": 20 }
            },
            "required": ["text"],
            "additionalProperties": false
        })),
        ToolDesc::new(
            "asset_dependencies",
            "Asset dependencies",
            "What an asset needs, following hard, soft and build edges (all by default) to `depth` levels: the nodes with their paths and every edge.",
            Permission::AssetRead,
        )
        .input(walk.clone()),
        ToolDesc::new(
            "asset_dependents",
            "Asset dependents",
            "What needs an asset, following edges backwards to `depth` levels: the nodes with their paths and every edge.",
            Permission::AssetRead,
        )
        .input(walk),
        ToolDesc::new(
            "asset_provenance",
            "Asset provenance",
            "An asset's provenance, oldest first: the bytes each entry describes, who or what made them, the licence, and who approved them, if anyone. A sub-asset shows its source's.",
            Permission::AssetRead,
        )
        .input(asset_arg()),
        ToolDesc::new(
            "asset_duplicates",
            "Find duplicate sources",
            "Sources in the content folder whose bytes are the same, by content hash (ADB-06): each group's kept asset (the oldest id) and its copies, sorted by the kept asset's path. Hashes come from the source-hash cache where files have not changed. Empty files are not counted.",
            Permission::AssetRead,
        )
        .input(json!({
            "type": "object",
            "properties": {
                "content": content_arg(),
                "path_prefix": { "type": "string", "description": "Only groups with a source under this content-relative prefix." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100 }
            },
            "additionalProperties": false
        })),
        ToolDesc::new(
            "asset_record_write",
            "Record an agent's write",
            "Records that this agent wrote the file at `path` (content-relative): hashes its bytes and appends an agent provenance entry with this run and `task`, creating the asset's record and .meta when it has none. Bytes already recorded add nothing. It never approves; a person does that on the task board.",
            Permission::AssetWrite,
        )
        .example("Record a written asset", serde_json::json!({"path": "content/meshes/crate.gltf"}))
        .input(json!({
            "type": "object",
            "properties": {
                "content": content_arg(),
                "path": { "type": "string" },
                "task": { "type": "string", "description": "The task-board id the write is for." },
                "licence": { "type": "string", "description": "SPDX expression; LicenseRef-Studio-Internal when left out." }
            },
            "required": ["path"],
            "additionalProperties": false
        })),
    ]
}

impl AssetSurface {
    /// The database for the read tools: opened read-only, so an `asset.read` grant never
    /// rewrites a `.meta` or writes the index cache (APIPE-27). Only `asset_record_write`,
    /// which needs `asset.write`, opens it for writing.
    fn db(&self, args: Args<'_>) -> Result<AssetDb, ToolError> {
        AssetDb::open_read_only(&self.content(args)?, DbSettings::default()).map_err(fail)
    }

    /// Runs one of this module's tools; `None` when `tool` is not one of them.
    pub(crate) fn call_db(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Option<Result<Value, ToolError>> {
        let result = match tool {
            "asset_get" => self.db(args).and_then(|db| {
                let id = asset_id(&db, args)?;
                Ok(record_json(&db, db.get(id).expect("found by asset_id")))
            }),
            "asset_query" => self.db(args).and_then(|db| query(&db, args)),
            "asset_search" => self.db(args).and_then(|db| {
                let text = args.required_str("text")?;
                let k = args.u64("k").unwrap_or(20).clamp(1, 200) as usize;
                let hits: Vec<Value> = db
                    .search_text(text, &AssetQuery::default(), k)
                    .into_iter()
                    .map(|hit| {
                        json!({
                            "id": hit.id.to_string(),
                            "path": db.display_path(hit.id),
                            "score": hit.score,
                        })
                    })
                    .collect();
                Ok(json!({ "results": hits }))
            }),
            "asset_dependencies" => self.db(args).and_then(|db| walk(&db, args, false)),
            "asset_dependents" => self.db(args).and_then(|db| walk(&db, args, true)),
            "asset_provenance" => self.db(args).and_then(|db| {
                let id = asset_id(&db, args)?;
                let record = db.get(id).expect("found by asset_id");
                let source = record.parent.and_then(|p| db.get(p)).unwrap_or(record);
                Ok(json!({
                    "id": id.to_string(),
                    "source": db.display_path(source.id),
                    "entries": serde_json::to_value(&source.provenance.entries).map_err(fail)?,
                }))
            }),
            "asset_duplicates" => self.db(args).and_then(|mut db| duplicates(&mut db, args)),
            "asset_record_write" => self.record_write(args, ctx),
            _ => return None,
        };
        Some(result)
    }

    fn record_write(&mut self, args: Args<'_>, ctx: &CallContext) -> Result<Value, ToolError> {
        let content = self.content(args)?;
        let path = args.required_str("path")?.replace('\\', "/");
        let inside = std::path::Path::new(&path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        if !inside {
            return Err(ToolError::invalid(
                "/path",
                "use a path relative to the content folder, without `..`",
            ));
        }
        if !content.join(&path).is_file() {
            return Err(ToolError::not_found(
                format!("`{path}`"),
                "Write the file first; `path` is relative to the content folder.",
            ));
        }
        // Resolving follows links, so a file that leads out of the project is refused.
        let file = self.resolve(&format!(
            "{}/{path}",
            self.relative(&content).trim_end_matches('/')
        ))?;
        let bytes = std::fs::read(&file).map_err(fail)?;
        let produced = ContentHash::of(&bytes);
        let (type_id, importer) = match importer_for(&path) {
            Some((type_id, name, version)) => (
                type_id,
                ImporterMeta {
                    name: name.into(),
                    version,
                    ..ImporterMeta::default()
                },
            ),
            None => (types::FILE, ImporterMeta::default()),
        };
        let origin = Origin::Agent {
            role: ctx.client.clone(),
            run: ctx.run.clone().unwrap_or_else(|| ctx.client.clone()),
            task: args.str("task").map(str::to_string),
        };
        let licence = args.str("licence").unwrap_or(DEFAULT_LICENCE);
        let mut db = AssetDb::open(&content, DbSettings::default()).map_err(fail)?;
        let (id, added) = db
            .record_write(
                NewAsset {
                    path: path.clone(),
                    type_id: type_id.into(),
                    importer,
                    ..NewAsset::default()
                },
                produced,
                origin,
                licence,
            )
            .map_err(fail)?;
        Ok(json!({
            "id": id.to_string(),
            "path": path,
            "produced": produced.to_string(),
            "added": added,
            "entries": db.get(id).map_or(0, |r| r.provenance.entries.len()),
            "approved": false,
        }))
    }
}

/// The asset `id` or `path` names.
fn asset_id(db: &AssetDb, args: Args<'_>) -> Result<AssetId, ToolError> {
    let id = match (args.str("id"), args.str("path")) {
        (Some(text), _) => AssetId::parse(text)
            .ok_or_else(|| ToolError::invalid("/id", "expected a UUID such as 0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11"))?,
        (None, Some(path)) => db.lookup_path(path).ok_or_else(|| {
            ToolError::not_found(
                format!("asset `{path}`"),
                "asset_query or asset_search finds registered assets; a file needs a .meta to be one.",
            )
        })?,
        (None, None) => return Err(ToolError::invalid("", "give `id` or `path`")),
    };
    if db.get(id).is_none() {
        return Err(ToolError::not_found(
            format!("asset {id}"),
            "asset_query lists the registered assets.",
        ));
    }
    Ok(id)
}

fn record_json(db: &AssetDb, record: &AssetRecord) -> Value {
    json!({
        "id": record.id.to_string(),
        "type": record.type_id,
        "name": record.name,
        "path": db.display_path(record.id),
        "parent": record.parent.map(|p| p.to_string()),
        "tags": record.tags,
        "metadata": serde_json::to_value(&record.metadata).unwrap_or(Value::Null),
        "description": record.description,
        "budget": record.budget,
        "importer": record.importer.as_ref().map(|i| json!({ "name": i.name, "version": i.version })),
        "source_hash": record.source_hash.map(|h| h.to_string()),
        "provenance_entries": record.provenance.entries.len(),
        "validation": record.validation.iter().map(|r| json!({
            "rule": r.rule,
            "severity": r.severity.as_str(),
            "message": r.message,
        })).collect::<Vec<_>>(),
        "dependencies": db.dependencies(record.id).iter().map(|d| db.display_path(*d)).collect::<Vec<_>>(),
    })
}

fn strings(args: Args<'_>, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn query(db: &AssetDb, args: Args<'_>) -> Result<Value, ToolError> {
    let origin = match args.str("origin") {
        None => None,
        Some("human") => Some(OriginKind::Human),
        Some("agent") => Some(OriginKind::Agent),
        Some("generated") => Some(OriginKind::Generated),
        Some("third_party") => Some(OriginKind::ThirdParty),
        Some("procedural") => Some(OriginKind::Procedural),
        Some(_) => {
            return Err(ToolError::invalid(
                "/origin",
                "use human, agent, generated, third_party or procedural",
            ))
        }
    };
    let validation = match args.str("validation") {
        None => None,
        Some("info") => Some(Severity::Info),
        Some("warning") => Some(Severity::Warning),
        Some("error") => Some(Severity::Error),
        Some("ship_blocker") => Some(Severity::ShipBlocker),
        Some(_) => {
            return Err(ToolError::invalid(
                "/validation",
                "use info, warning, error or ship_blocker",
            ))
        }
    };
    let page = db.query(&AssetQuery {
        types: strings(args, "types"),
        tags_all: strings(args, "tags_all"),
        tags_any: strings(args, "tags_any"),
        path_prefix: args.str("path_prefix").map(str::to_string),
        name_contains: args.str("name_contains").map(str::to_string),
        origin,
        validation,
        offset: args.u64("offset").unwrap_or(0) as usize,
        limit: args.u64("limit").unwrap_or(50).clamp(1, 500) as usize,
        ..AssetQuery::default()
    });
    let items: Vec<Value> = page
        .items
        .iter()
        .filter_map(|id| db.get(*id))
        .map(|r| {
            json!({
                "id": r.id.to_string(),
                "type": r.type_id,
                "path": db.display_path(r.id),
                "tags": r.tags,
            })
        })
        .collect();
    Ok(json!({ "items": items, "total": page.total, "next_offset": page.next_offset }))
}

fn kind_name(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Hard => "hard",
        EdgeKind::Soft => "soft",
        EdgeKind::Build => "build",
    }
}

/// The nodes and edges `depth` levels from an asset, forwards or `backwards`.
fn walk(db: &AssetDb, args: Args<'_>, backwards: bool) -> Result<Value, ToolError> {
    let root = asset_id(db, args)?;
    let names = strings(args, "kinds");
    let mut mask: Option<EdgeMask> = None;
    for name in &names {
        let (kind, only) = match name.as_str() {
            "hard" => (EdgeKind::Hard, EdgeMask::HARD),
            "soft" => (EdgeKind::Soft, EdgeMask::SOFT),
            "build" => (EdgeKind::Build, EdgeMask::BUILD),
            _ => return Err(ToolError::invalid("/kinds", "use hard, soft or build")),
        };
        mask = Some(mask.map_or(only, |m| m.with(kind)));
    }
    let mask = mask.unwrap_or(EdgeMask::ALL);
    let depth = args.u64("depth").unwrap_or(1).clamp(1, 16);
    let graph = db.graph();
    let mut seen = BTreeSet::from([root]);
    let mut frontier = vec![root];
    let mut edges = Vec::new();
    let mut truncated = false;
    for _ in 0..depth {
        let mut next = Vec::new();
        for &at in &frontier {
            let linked: Vec<(AssetId, AssetId, EdgeKind)> = if backwards {
                graph
                    .dependents(at, mask)
                    .into_iter()
                    .flat_map(|from| {
                        graph
                            .edges(from)
                            .into_iter()
                            .filter(move |(to, kind)| *to == at && mask.contains(*kind))
                            .map(move |(_, kind)| (from, at, kind))
                    })
                    .collect()
            } else {
                graph
                    .edges(at)
                    .into_iter()
                    .filter(|(_, kind)| mask.contains(*kind))
                    .map(|(to, kind)| (at, to, kind))
                    .collect()
            };
            for (from, to, kind) in linked {
                edges.push(json!({ "from": from.to_string(), "to": to.to_string(), "kind": kind_name(kind) }));
                let other = if backwards { from } else { to };
                if seen.len() >= MAX_GRAPH_NODES {
                    truncated = true;
                } else if seen.insert(other) {
                    next.push(other);
                }
            }
        }
        frontier = next;
    }
    let nodes: Vec<Value> = seen
        .iter()
        .map(|id| json!({ "id": id.to_string(), "path": db.display_path(*id), "known": db.get(*id).is_some() }))
        .collect();
    Ok(json!({ "root": root.to_string(), "nodes": nodes, "edges": edges, "truncated": truncated }))
}

/// `asset_duplicates`: groups of sources with the same bytes, read-only.
fn duplicates(db: &mut AssetDb, args: Args<'_>) -> Result<Value, ToolError> {
    let prefix = args.str("path_prefix").unwrap_or("");
    let limit = args.u64("limit").unwrap_or(100).clamp(1, 500) as usize;
    let hashed = db.refresh_source_hashes();
    let entry = |id: AssetId| json!({ "id": id.to_string(), "path": db.display_path(id) });
    let groups: Vec<_> = db
        .duplicates()
        .into_iter()
        .filter(|g| {
            g.ids
                .iter()
                .any(|id| db.display_path(*id).starts_with(prefix))
        })
        .collect();
    let copies: usize = groups.iter().map(|g| g.ids.len() - 1).sum();
    let listed: Vec<Value> = groups
        .iter()
        .take(limit)
        .map(|g| {
            json!({
                "hash": g.hash.to_string(),
                "kept": entry(g.ids[0]),
                "copies": g.ids[1..].iter().map(|id| entry(*id)).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "groups": listed,
        "total_groups": groups.len(),
        "total_copies": copies,
        "truncated": groups.len() > limit,
        "sources": { "hashed": hashed.hashed, "cached": hashed.cached, "missing": hashed.missing },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};
    use euc_asset_db::DeclaredRef;

    struct Project(std::path::PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A project with a level that hard-references a texture, both written by an agent.
    fn project(name: &str) -> (Project, Registry) {
        let root =
            std::env::temp_dir().join(format!("euc_assetdb_mcp_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("content/levels")).unwrap();
        std::fs::create_dir_all(root.join("content/textures")).unwrap();
        std::fs::write(root.join("content/levels/forest_glade.ron"), b"(cells: [])").unwrap();
        std::fs::write(root.join("content/textures/bark.png"), b"not really a png").unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(AssetSurface::new(&root)).unwrap();
        (Project(root), registry)
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        let mut ctx = CallContext::new("claude-code");
        ctx.run = Some("run-7".into());
        registry.call(tool, &args, &ctx).map(|out| out.value)
    }

    #[test]
    fn agent_write_records_agent_provenance() {
        let (project, mut registry) = project("write");
        let written = call(
            &mut registry,
            "asset_record_write",
            json!({ "path": "levels/forest_glade.ron", "task": "LVL-3" }),
        )
        .unwrap();
        assert_eq!(written["added"], true);
        assert_eq!(written["approved"], false);
        let again = call(
            &mut registry,
            "asset_record_write",
            json!({ "path": "levels/forest_glade.ron", "task": "LVL-3" }),
        )
        .unwrap();
        assert_eq!(again["added"], false, "the same bytes are recorded once");
        let provenance = call(
            &mut registry,
            "asset_provenance",
            json!({ "path": "levels/forest_glade.ron" }),
        )
        .unwrap();
        let entry = &provenance["entries"][0];
        assert_eq!(
            entry["origin"]["Agent"],
            json!({ "role": "claude-code", "run": "run-7", "task": "LVL-3" })
        );
        assert_eq!(entry["produced"], written["produced"]);
        assert_eq!(entry["approved_by"], Value::Null);
        // Reading needs only asset.read; recording a write needs asset.write.
        let mut readers = Registry::new(Grants::only([Permission::AssetRead]));
        readers.register(AssetSurface::new(&project.0)).unwrap();
        assert!(call(
            &mut readers,
            "asset_provenance",
            json!({ "path": "levels/forest_glade.ron" })
        )
        .is_ok());
        assert!(call(
            &mut readers,
            "asset_record_write",
            json!({ "path": "levels/forest_glade.ron" })
        )
        .is_err());
        let err = call(
            &mut registry,
            "asset_record_write",
            json!({ "path": "levels/missing.ron" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("Write the file first"), "{err}");
        assert!(call(
            &mut registry,
            "asset_record_write",
            json!({ "path": "../outside.ron" })
        )
        .is_err());
    }

    /// Every file and folder under `root` with its size and modification time.
    fn snapshot(root: &std::path::Path) -> Vec<(String, u64, std::time::SystemTime)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let meta = std::fs::metadata(&path).unwrap();
                let rel = path.strip_prefix(root).unwrap().display().to_string();
                out.push((rel, meta.len(), meta.modified().unwrap()));
                if meta.is_dir() {
                    stack.push(path);
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn the_read_tools_change_nothing_in_the_project() {
        let (project, _) = project("readonly");
        let content = project.0.join("content");
        // Two sidecars that claim one id: a writing open gives the second a new id in its
        // `.meta`, and any writing open leaves an index cache.
        let meta = euc_asset_db::MetaFile::new(
            AssetId::new_v7(),
            types::TEXTURE,
            ImporterMeta {
                name: "png".into(),
                version: 1,
                ..Default::default()
            },
        );
        for name in ["one.png", "two.png"] {
            std::fs::write(content.join("textures").join(name), b"not really a png").unwrap();
            meta.write(&content.join("textures").join(format!("{name}.meta")))
                .unwrap();
        }
        let before = snapshot(&project.0);
        let mut readers = Registry::new(Grants::only([Permission::AssetRead]));
        readers.register(AssetSurface::new(&project.0)).unwrap();
        let one = json!({ "path": "textures/one.png" });
        for (tool, args) in [
            ("asset_get", one.clone()),
            ("asset_query", json!({})),
            ("asset_search", json!({ "text": "one" })),
            ("asset_dependencies", one.clone()),
            ("asset_dependents", one.clone()),
            ("asset_provenance", one.clone()),
            ("asset_duplicates", json!({})),
        ] {
            let out = call(&mut readers, tool, args).unwrap();
            assert_ne!(out, Value::Null, "{tool}");
            // Nothing in the project changed: no `.meta` rewritten, no index cache, no
            // `.eucalyptus` folder, no stray file.
            assert_eq!(snapshot(&project.0), before, "{tool} changed the project");
        }
        assert!(!content.join(euc_asset_db::CACHE_PATH).exists());
        assert!(!content.join(euc_asset_db::SOURCE_HASH_CACHE_PATH).exists());

        // The two textures are the same bytes: one group, the older id kept.
        let found = call(&mut readers, "asset_duplicates", json!({})).unwrap();
        assert_eq!(found["total_groups"], 1, "{found}");
        assert_eq!(found["total_copies"], 1);
        assert_eq!(found["sources"]["hashed"], 2);
        let group = &found["groups"][0];
        let paths = [&group["kept"]["path"], &group["copies"][0]["path"]];
        assert!(paths.contains(&&json!("textures/one.png")), "{group}");
        assert!(paths.contains(&&json!("textures/two.png")), "{group}");
        let none = call(
            &mut readers,
            "asset_duplicates",
            json!({ "path_prefix": "levels/" }),
        )
        .unwrap();
        assert_eq!(none["total_groups"], 0);
    }

    #[test]
    fn get_query_search_and_walk_the_graph() {
        let (project, mut registry) = project("read");
        for path in ["levels/forest_glade.ron", "textures/bark.png"] {
            call(&mut registry, "asset_record_write", json!({ "path": path })).unwrap();
        }
        // The level declares a hard reference to the texture.
        let content = project.0.join("content");
        let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
        let level = db.lookup_path("levels/forest_glade.ron").unwrap();
        let bark = db.lookup_path("textures/bark.png").unwrap();
        let mut txn = db.write();
        txn.set_references(
            level,
            &[DeclaredRef {
                id: bark,
                kind: EdgeKind::Hard,
            }],
        );
        txn.set_tags(bark, &["wood".to_string()]);
        txn.commit().unwrap();

        let record = call(
            &mut registry,
            "asset_get",
            json!({ "path": "textures/bark.png" }),
        )
        .unwrap();
        assert_eq!(record["type"], "euc.texture");
        assert_eq!(record["tags"], json!(["wood"]));
        assert_eq!(record["importer"]["name"], "png");
        let by_id = call(&mut registry, "asset_get", json!({ "id": record["id"] })).unwrap();
        assert_eq!(by_id["path"], "textures/bark.png");

        let agents = call(&mut registry, "asset_query", json!({ "origin": "agent" })).unwrap();
        assert_eq!(agents["total"], 2);
        let wood = call(
            &mut registry,
            "asset_query",
            json!({ "tags_all": ["wood"] }),
        )
        .unwrap();
        assert_eq!(wood["items"][0]["path"], "textures/bark.png");
        let paged = call(&mut registry, "asset_query", json!({ "limit": 1 })).unwrap();
        assert_eq!(paged["next_offset"], 1);

        let found = call(&mut registry, "asset_search", json!({ "text": "fore" })).unwrap();
        assert_eq!(found["results"][0]["path"], "levels/forest_glade.ron");

        let needs = call(
            &mut registry,
            "asset_dependencies",
            json!({ "path": "levels/forest_glade.ron" }),
        )
        .unwrap();
        assert_eq!(needs["edges"][0]["kind"], "hard");
        assert_eq!(needs["nodes"].as_array().unwrap().len(), 2);
        let needed_by = call(
            &mut registry,
            "asset_dependents",
            json!({ "path": "textures/bark.png" }),
        )
        .unwrap();
        assert_eq!(needed_by["edges"][0]["from"], needs["root"]);
        let soft = call(
            &mut registry,
            "asset_dependencies",
            json!({ "path": "levels/forest_glade.ron", "kinds": ["soft"] }),
        )
        .unwrap();
        assert_eq!(soft["edges"], json!([]));

        let err = call(&mut registry, "asset_get", json!({ "path": "nowhere.png" })).unwrap_err();
        assert!(err.to_string().contains("asset_query"), "{err}");
        assert!(call(&mut registry, "asset_get", json!({ "id": "not-a-uuid" })).is_err());
        assert!(call(&mut registry, "asset_query", json!({ "origin": "aliens" })).is_err());
    }
}
