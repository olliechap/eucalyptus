//! `gameplay_*`: check a project's gameplay assets and run movement scenarios headless.
//!
//! It lives here behind the `tools` feature (GAME-25); `euc_engine_mcp` registers it.
//!
//! Assets live under `content/`: movement params end in `.move.ron`, scenarios in
//! `.scenario.ron` (`crate::scenario`), items in `.item.ron`, inventory layouts in
//! `.inventory.ron` and loot tables in `.loot.ron` (GAME-17). A scenario runs in a world of its own on the fixed
//! tick, so it never touches an open session.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::scenario::{is_tag_table, EFFECT_EXTENSION, MOVE_PARAMS_EXTENSION, SCENARIO_EXTENSION};
use crate::{
    run_scenario, simulate_loot, validate_gameplay_assets, ItemCatalog, ItemDef, LootTableDef,
    LootTables, MovementParams, Scenario, ABILITY_EXTENSION, INVENTORY_LAYOUT_EXTENSION,
    ITEM_EXTENSION, LOOT_EXTENSION,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

/// Where gameplay assets are looked for, relative to the project root.
pub const GAMEPLAY_CONTENT_DIR: &str = "content";
/// Deepest folder nesting searched under it.
const MAX_DEPTH: usize = 16;
/// The largest gameplay asset a tool reads: 1 MiB. Movement params and scenarios are a few KiB
/// of RON (GAME-50).
pub const MAX_GAMEPLAY_ASSET_BYTES: u64 = 1 << 20;

/// The most rolls `gameplay_simulate_loot` makes in one call.
pub const MAX_SIMULATED_ROLLS: u64 = 100_000;

fn is_gameplay_asset(name: &str) -> bool {
    [
        MOVE_PARAMS_EXTENSION,
        SCENARIO_EXTENSION,
        ITEM_EXTENSION,
        INVENTORY_LAYOUT_EXTENSION,
        LOOT_EXTENSION,
        EFFECT_EXTENSION,
        ABILITY_EXTENSION,
    ]
    .iter()
    .any(|ext| name.ends_with(ext))
        || is_tag_table(name)
}

/// The kind name `gameplay_validate_assets` filters by.
/// Every asset kind `gameplay_validate_assets` checks.
const ALL_KINDS: [&str; 8] = [
    "movement",
    "scenario",
    "item",
    "inventory",
    "loot",
    "effect",
    "ability",
    "tags",
];

fn kind_of(path: &str) -> &'static str {
    if path.ends_with(MOVE_PARAMS_EXTENSION) {
        "movement"
    } else if path.ends_with(SCENARIO_EXTENSION) {
        "scenario"
    } else if path.ends_with(ITEM_EXTENSION) {
        "item"
    } else if path.ends_with(INVENTORY_LAYOUT_EXTENSION) {
        "inventory"
    } else if path.ends_with(EFFECT_EXTENSION) {
        "effect"
    } else if path.ends_with(ABILITY_EXTENSION) {
        "ability"
    } else if is_tag_table(path) {
        "tags"
    } else {
        "loot"
    }
}

/// Gameplay tools over the project at `root`.
pub struct GameplaySurface {
    root: PathBuf,
}

impl GameplaySurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Every gameplay asset under `content/`, as project-relative paths, sorted.
    fn assets(&self) -> Vec<String> {
        fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let hidden = entry.file_name().to_string_lossy().starts_with('.');
                if hidden {
                    continue;
                }
                // `file_type` does not follow links, so a linked folder is never walked into
                // (GAME-50): no loop, and nothing outside `content/` is listed through it.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if depth < MAX_DEPTH {
                        walk(&path, depth + 1, out);
                    }
                } else if (kind.is_file() || (kind.is_symlink() && path.is_file()))
                    && is_gameplay_asset(&path.to_string_lossy())
                {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.root.join(GAMEPLAY_CONTENT_DIR), 0, &mut files);
        let mut paths: Vec<String> = files
            .iter()
            .filter_map(|p| p.strip_prefix(&self.root).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        paths.sort();
        paths
    }

    /// Reads a project-relative gameplay asset (`.move.ron` or `.scenario.ron`), refusing paths
    /// that leave the root and files over [`MAX_GAMEPLAY_ASSET_BYTES`]. The checked, canonical
    /// path is the one read (GAME-50).
    fn read(&self, relative: &str, pointer: &str) -> Result<String, ToolError> {
        use std::io::Read;
        if !is_gameplay_asset(relative) {
            return Err(ToolError::invalid(
                pointer,
                format!(
                    "a gameplay asset ends in `{MOVE_PARAMS_EXTENSION}`, `{SCENARIO_EXTENSION}`, `{ITEM_EXTENSION}`, `{INVENTORY_LAYOUT_EXTENSION}` or `{LOOT_EXTENSION}`"
                ),
            ));
        }
        let path = Path::new(relative);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(path);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Call gameplay_validate_assets to list the gameplay assets.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        if !is_gameplay_asset(&real.to_string_lossy()) {
            return Err(ToolError::invalid(
                pointer,
                "the path links to a file that is not a gameplay asset",
            ));
        }
        let failed = |e: std::io::Error| ToolError::failed(format!("{relative}: {e}"));
        // Only a regular file: a FIFO or device would block or never end the read.
        if !fs::metadata(&real).map_err(failed)?.is_file() {
            return Err(ToolError::invalid(
                pointer,
                "the path is not a regular file",
            ));
        }
        let file = fs::File::open(&real).map_err(failed)?;
        let mut bytes = Vec::new();
        file.take(MAX_GAMEPLAY_ASSET_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if bytes.len() as u64 > MAX_GAMEPLAY_ASSET_BYTES {
            return Err(ToolError::invalid(
                pointer,
                format!("`{relative}` is larger than {MAX_GAMEPLAY_ASSET_BYTES} bytes"),
            ));
        }
        String::from_utf8(bytes).map_err(|_| ToolError::failed(format!("{relative}: not UTF-8")))
    }

    fn validate(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let kinds: Vec<String> = match args.0.get("asset_kinds") {
            Some(Value::Array(list)) => list
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => ALL_KINDS.map(String::from).to_vec(),
        };
        // Items and abilities are cross-checked against the abilities, effects and tags.
        let mut kinds = kinds;
        if kinds.iter().any(|k| k == "item" || k == "ability") {
            for k in ["ability", "effect", "tags"] {
                if !kinds.iter().any(|have| have == k) {
                    kinds.push(k.to_string());
                }
            }
        }
        let paths: Vec<String> = self
            .assets()
            .into_iter()
            .filter(|p| kinds.iter().any(|k| k == kind_of(p)))
            .collect();
        let (findings, checked) = validate_gameplay_assets(&paths, |p| {
            self.read(p, "/asset_kinds").map_err(|e| e.to_string())
        });
        Ok(json!({
            "checked": checked,
            "ok": findings.is_empty(),
            "findings": findings
                .iter()
                .map(|f| json!({ "path": f.path, "message": f.message }))
                .collect::<Vec<_>>(),
        }))
    }

    /// `gameplay_simulate_loot`: the project's items and loot tables, one table rolled many
    /// times from a seed, as a histogram of items.
    fn simulate(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let table = args
            .str("table")
            .ok_or_else(|| ToolError::invalid("/table", "name the loot table to roll"))?;
        let rolls = args.u64("rolls").unwrap_or(10_000);
        if rolls == 0 || rolls > MAX_SIMULATED_ROLLS {
            return Err(ToolError::invalid(
                "/rolls",
                format!("roll 1 to {MAX_SIMULATED_ROLLS} times"),
            ));
        }
        let seed = args.u64("seed").unwrap_or(0);
        let mut items = Vec::new();
        let mut loot = Vec::new();
        for path in self.assets() {
            if path.ends_with(ITEM_EXTENSION) {
                items.push(
                    ItemDef::from_ron(&self.read(&path, "/table")?)
                        .map_err(|e| ToolError::failed(format!("{path}: {e}")))?,
                );
            } else if path.ends_with(LOOT_EXTENSION) {
                loot.push(
                    LootTableDef::from_ron(&self.read(&path, "/table")?)
                        .map_err(|e| ToolError::failed(format!("{path}: {e}")))?,
                );
            }
        }
        let catalog = ItemCatalog::new(items).map_err(|e| ToolError::failed(e.to_string()))?;
        let tables =
            LootTables::new(loot, &catalog).map_err(|e| ToolError::failed(e.to_string()))?;
        let index = tables.table(table).ok_or_else(|| {
            ToolError::not_found(
                format!("loot table `{table}`"),
                "Call gameplay_validate_assets to list the .loot.ron files under content/.",
            )
        })?;
        let histogram = simulate_loot(&tables, &catalog, index, rolls as u32, seed);
        Ok(json!({
            "table": table,
            "rolls": rolls,
            "seed": seed,
            "items": histogram,
        }))
    }

    fn run(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let text = match (args.str("scenario_asset"), args.str("scenario")) {
            (Some(path), None) => self.read(path, "/scenario_asset")?,
            (None, Some(text)) => text.to_string(),
            _ => return Err(ToolError::invalid(
                "/scenario_asset",
                "give scenario_asset (a .scenario.ron path) or scenario (its RON text), not both",
            )),
        };
        let scenario = Scenario::from_ron(&text)
            .map_err(|e| ToolError::invalid("/scenario", e.to_string()))?;
        let params = match args.str("params_asset") {
            Some(path) => MovementParams::from_ron(&self.read(path, "/params_asset")?)
                .map_err(|e| ToolError::invalid("/params_asset", e.to_string()))?,
            None => MovementParams::default(),
        };
        let report =
            run_scenario(&scenario, params).map_err(|e| ToolError::failed(e.to_string()))?;
        let p = report.end.0;
        Ok(json!({
            "name": report.name,
            "passed": report.passed,
            "seed": args.u64("seed").unwrap_or(0),
            "ticks": report.ticks,
            "assertions": report.assertions.iter().map(|a| json!({
                "expect": format!("{:?}", a.expect),
                "passed": a.passed,
                "actual": a.actual,
            })).collect::<Vec<_>>(),
            "modes": report.modes.iter().map(|(m, tick)| json!({ "mode": format!("{m:?}"), "first_tick": tick })).collect::<Vec<_>>(),
            "end": { "position": [p.x, p.y, p.z], "mode": format!("{:?}", report.end_mode) },
            "max_y": report.max_y,
            "trace_hash": format!("{:016x}", report.trace_hash),
        }))
    }
}

impl AgentSurface for GameplaySurface {
    fn namespace(&self) -> &'static str {
        "gameplay"
    }

    fn summary(&self) -> &'static str {
        "Check the project's gameplay assets (movement params, scenarios, items, inventory layouts and loot tables), run a movement scenario headless on the standard traversal course, and roll a loot table many times."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "gameplay_validate_assets",
                "Validate gameplay assets",
                "Parses and checks every movement params file (.move.ron), scenario file (.scenario.ron), item (.item.ron), inventory layout (.inventory.ron), loot table (.loot.ron), effect (.effect.ron), ability (.ability.ron) and tag table (tags.ron) under content/, and returns a finding for each that is broken: an out-of-range number, an unknown movement mode, a scenario that checks nothing, a bad item id, a loot entry with no weight, an ability whose cost or cooldown effect is missing or of the wrong kind, an item whose use_ability no ability file defines.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"checked": {"type": "integer"}, "findings": {"type": "array"}, "ok": {"type": "boolean"}}, "required": ["checked", "findings", "ok"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "asset_kinds": {
                        "type": "array",
                        "items": { "enum": ALL_KINDS },
                        "uniqueItems": true,
                        "description": "Which kinds to check. Default: all."
                    }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "gameplay_simulate_loot",
                "Simulate a loot table",
                "Reads the items (.item.ron) and loot tables (.loot.ron) under content/, rolls one table many times from a seed with the streams the game uses, and returns how many of each item the rolls gave. The same seed gives the same counts.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"items": {"type": "object"}, "rolls": {"type": "integer"}, "seed": {"type": "integer"}, "table": {"type": "string"}}, "required": ["items", "rolls", "seed", "table"]}))
            .example(
                "Roll a table 1,000 times from seed 7",
                json!({ "table": "chest_common", "rolls": 1000, "seed": 7 }),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "table": { "type": "string", "minLength": 1, "description": "The loot table's id." },
                    "rolls": { "type": "integer", "minimum": 1, "maximum": MAX_SIMULATED_ROLLS, "description": "How many times to roll it. Default 10,000." },
                    "seed": { "type": "integer", "minimum": 0, "description": "The world seed the rolls draw from. Default 0." }
                },
                "required": ["table"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "gameplay_run_scenario",
                "Run a scenario",
                "Runs a movement scenario in a world of its own: a pawn on a lane of the standard traversal course holds the scenario's intents on the fixed tick, then each expectation is checked. Returns pass or fail per expectation with what happened, the modes the pawn went through, where it ended and a hash of the trace, which is the same on every run; with strict maths (`math.strict`) it is the same on every platform.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"assertions": {"type": "array", "items": {"type": "object", "properties": {"actual": {"type": "string"}, "expect": {"type": "string"}, "passed": {"type": "boolean"}}}}, "end": {"type": "object", "properties": {"mode": {"type": "string"}, "position": {"type": "array", "items": {"type": "number"}}}}, "max_y": {"type": "number"}, "modes": {"type": "array", "items": {"type": "object", "properties": {"first_tick": {"type": "integer"}, "mode": {"type": "string"}}}}, "name": {"type": "string"}, "passed": {"type": "boolean"}, "seed": {"type": "integer"}, "ticks": {"type": "integer"}, "trace_hash": {"type": "string"}}, "required": ["assertions", "end", "max_y", "modes", "name", "passed", "seed", "ticks", "trace_hash"]}))
            .example(
                "Vault the low wall, as RON text",
                json!({ "scenario": "(version: 1, name: \"vault\", lane: Vault, steps: [(ticks: 200, forward: 1.0, until_x: Some(8.9)), (ticks: 1, forward: 1.0, jump: true), (ticks: 60, forward: 1.0)], expect: [ReachesMode(Mantling), EndsPastX(10.65), EndsGrounded])" }),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "scenario_asset": { "type": "string", "minLength": 1, "description": "A .scenario.ron file relative to the project root." },
                    "scenario": { "type": "string", "minLength": 1, "description": "A scenario's RON text, instead of a file." },
                    "params_asset": { "type": "string", "minLength": 1, "description": "A .move.ron file relative to the project root. Default: the engine's template params." },
                    "seed": { "type": "integer", "minimum": 0, "description": "Recorded in the report. Nothing in a movement scenario is random yet." }
                },
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "gameplay_validate_assets" => self.validate(args).map(ToolOutput::new),
            "gameplay_run_scenario" => self.run(args).map(ToolOutput::new),
            "gameplay_simulate_loot" => self.simulate(args).map(ToolOutput::new),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    const VAULT: &str = r#"(
        version: 1,
        name: "vault",
        lane: Vault,
        steps: [
            (ticks: 200, forward: 1.0, until_x: Some(8.9)),
            (ticks: 1, forward: 1.0, jump: true),
            (ticks: 60, forward: 1.0),
        ],
        expect: [ReachesMode(Mantling), EndsPastX(10.65), EndsGrounded],
    )"#;

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_gameplay_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("content/scenarios")).unwrap();
        fs::create_dir_all(root.join("content/chars")).unwrap();
        fs::write(root.join("content/scenarios/vault.scenario.ron"), VAULT).unwrap();
        fs::write(
            root.join("content/chars/hero.move.ron"),
            "(walk_speed: 5.0)",
        )
        .unwrap();
        root
    }

    fn registry(root: &Path, grants: Grants) -> Registry {
        let mut registry = Registry::new(grants);
        registry.register(GameplaySurface::new(root)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn validate_assets_finds_broken_files() {
        let root = project("validate");
        let mut reg = registry(&root, Grants::only([Permission::AssetRead]));
        let clean = call(&mut reg, "gameplay_validate_assets", json!({})).unwrap();
        assert_eq!(clean["checked"], 2);
        assert_eq!(clean["ok"], true, "{clean}");
        fs::write(
            root.join("content/chars/bad.move.ron"),
            "(radius: 0.1, skin: 0.2)",
        )
        .unwrap();
        fs::write(
            root.join("content/scenarios/typo.scenario.ron"),
            VAULT.replace("Mantling", "Mantel"),
        )
        .unwrap();
        let found = call(&mut reg, "gameplay_validate_assets", json!({})).unwrap();
        let paths: Vec<&str> = found["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            [
                "content/chars/bad.move.ron",
                "content/scenarios/typo.scenario.ron"
            ]
        );
        let movement = call(
            &mut reg,
            "gameplay_validate_assets",
            json!({ "asset_kinds": ["movement"] }),
        )
        .unwrap();
        assert_eq!(movement["checked"], 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn simulate_loot_rolls_the_projects_table_the_same_way_twice() {
        let root = project("loot");
        fs::create_dir_all(root.join("content/items")).unwrap();
        fs::write(
            root.join("content/items/bolt.item.ron"),
            r#"(id: "bolt", name: 1, max_stack: 5)"#,
        )
        .unwrap();
        fs::write(
            root.join("content/items/chest.loot.ron"),
            r#"(id: "chest", rolls: (1, 1), entries: [(weight: 1, kind: Item(id: "bolt", min: 2, max: 2)), (weight: 1, kind: Nothing)])"#,
        )
        .unwrap();
        let mut reg = registry(&root, Grants::only([Permission::AssetRead]));
        let args = json!({ "table": "chest", "rolls": 1000, "seed": 4 });
        let once = call(&mut reg, "gameplay_simulate_loot", args.clone()).unwrap();
        assert_eq!(
            once,
            call(&mut reg, "gameplay_simulate_loot", args).unwrap()
        );
        let bolts = once["items"]["bolt"].as_u64().unwrap();
        assert!(
            bolts.is_multiple_of(2) && (800..1200).contains(&bolts),
            "{once}"
        );
        let valid = call(&mut reg, "gameplay_validate_assets", json!({})).unwrap();
        assert_eq!(valid["checked"], 4);
        assert!(call(
            &mut reg,
            "gameplay_simulate_loot",
            json!({ "table": "none" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "gameplay_simulate_loot",
            json!({ "table": "chest", "rolls": MAX_SIMULATED_ROLLS + 1 })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn oversize_assets_other_files_and_linked_folders_are_refused_or_skipped() {
        let root = project("bounds");
        let mut reg = registry(&root, Grants::only([Permission::SessionManage]));
        // An oversize scenario is refused before it is parsed.
        let big = "x".repeat(MAX_GAMEPLAY_ASSET_BYTES as usize + 1);
        fs::write(root.join("content/scenarios/big.scenario.ron"), big).unwrap();
        let err = call(
            &mut reg,
            "gameplay_run_scenario",
            json!({ "scenario_asset": "content/scenarios/big.scenario.ron" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("larger than"), "{err}");
        // A file that is not a gameplay asset is not read.
        fs::write(root.join("secret.txt"), "(not a scenario)").unwrap();
        let err = call(
            &mut reg,
            "gameplay_run_scenario",
            json!({ "scenario_asset": "secret.txt" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains(".scenario.ron"), "{err}");
        fs::remove_file(root.join("content/scenarios/big.scenario.ron")).unwrap();
        #[cfg(unix)]
        {
            // A link loop and a link out of `content/` are not walked into.
            let outside = root.join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("far.scenario.ron"), VAULT).unwrap();
            std::os::unix::fs::symlink(&outside, root.join("content/out")).unwrap();
            std::os::unix::fs::symlink(root.join("content"), root.join("content/chars/loop"))
                .unwrap();
            // A FIFO named like an asset is neither listed nor opened, so nothing blocks.
            let fifo = root.join("content/scenarios/pipe.scenario.ron");
            let made = std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap();
            assert!(made.success());
            let mut readers = registry(&root, Grants::only([Permission::AssetRead]));
            let listed = call(&mut readers, "gameplay_validate_assets", json!({})).unwrap();
            assert_eq!(listed["checked"], 2, "{listed}");
            let err = call(
                &mut reg,
                "gameplay_run_scenario",
                json!({ "scenario_asset": "content/scenarios/pipe.scenario.ron" }),
            )
            .unwrap_err();
            assert!(err.to_string().contains("not a regular file"), "{err}");
            // A link that names a gameplay asset but points at another file is refused.
            std::os::unix::fs::symlink(
                root.join("secret.txt"),
                root.join("content/scenarios/sneaky.scenario.ron"),
            )
            .unwrap();
            let err = call(
                &mut reg,
                "gameplay_run_scenario",
                json!({ "scenario_asset": "content/scenarios/sneaky.scenario.ron" }),
            )
            .unwrap_err();
            assert!(err.to_string().contains("not a gameplay asset"), "{err}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_scenario_passes_the_same_way_twice_and_needs_session_manage() {
        let root = project("run");
        let mut readers = registry(&root, Grants::only([Permission::AssetRead]));
        let args = json!({ "scenario_asset": "content/scenarios/vault.scenario.ron", "seed": 7 });
        assert!(call(&mut readers, "gameplay_run_scenario", args.clone()).is_err());
        let mut reg = registry(&root, Grants::only([Permission::SessionManage]));
        let a = call(&mut reg, "gameplay_run_scenario", args.clone()).unwrap();
        assert_eq!(a["passed"], true, "{a}");
        assert_eq!(a["seed"], 7);
        assert!(a["modes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["mode"] == "Mantling"));
        let b = call(&mut reg, "gameplay_run_scenario", args).unwrap();
        assert_eq!(a["trace_hash"], b["trace_hash"]);
        // Inline text with other params: slower walking still clears the box.
        let inline = call(
            &mut reg,
            "gameplay_run_scenario",
            json!({ "scenario": VAULT, "params_asset": "content/chars/hero.move.ron" }),
        )
        .unwrap();
        assert!(
            inline["assertions"].as_array().unwrap().len() == 3,
            "{inline}"
        );
        for bad in [
            json!({}),
            json!({ "scenario_asset": "../outside.scenario.ron" }),
            json!({ "scenario": "(version: 1)" }),
            json!({ "scenario_asset": "content/scenarios/vault.scenario.ron", "scenario": VAULT }),
        ] {
            assert!(call(&mut reg, "gameplay_run_scenario", bad).is_err());
        }
        let _ = fs::remove_dir_all(&root);
    }
}
