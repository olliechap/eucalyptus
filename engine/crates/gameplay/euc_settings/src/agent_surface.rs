//! `settings_*`: every module's settings, their values for a game, and the rules between them.
//!
//! It lives here behind the `tools` feature (SET-10); `euc_engine_mcp` registers it.
//!
//! The declarations are the `.settings.ron` files beside the module specs, or the engine's own
//! built into the server when the project has none (a game's own repository, MCP-19); values are
//! saved in `config/` (project) and `engine/games/<game>/config/` (one game), or in `config/`
//! for the game whose own repository the project is (its `game.ron` names an `engine`). See
//! `docs/game-engine/settings.md`. The studio's Settings page reads the same files and saves
//! through `settings_set`, so people and agents share one set of checks.
//!
//! The player's settings (`euc_settings`) have their own tools over a headless store kept in
//! memory: `settings_catalogue`, `settings_document`, `settings_apply`, `settings_revert_display`
//! and `settings_locks`. Writes go through the same session locks the Settings screen obeys.

use std::path::{Path, PathBuf};

use crate::{
    build_menu, LockRule, MenuOptions, PlayerSettings, PlayerSettingsDesc, SessionLocks,
    SettingsError,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_reflect::settings::files::{
    config_dir, game_config_dir, games, load_catalogue, load_values, save_value, MODULES_DIR,
};
use euc_reflect::settings::{
    Catalogue, Kind, Resolved, Scope, Setting, SettingValue, Tier, Values, Violation,
};
use euc_reflect::LocKey;
use serde_json::{json, Value};

/// Most settings one `settings_list` call returns.
const LIST_LIMIT: usize = 200;

/// The settings catalogue for one project, and a headless player settings store.
pub struct SettingsSurface {
    root: PathBuf,
    player: Option<PlayerSettings>,
    /// The store is a running game's, whose session locks the game sets: `settings_locks` is
    /// refused, so an agent cannot lift a lock and then write (SET-12).
    game_store: bool,
}

impl SettingsSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            player: None,
            game_store: false,
        }
    }

    /// The surface over a running game's player settings rather than a headless store. Its
    /// session locks stay the game's: `settings_locks` is refused, and `settings_apply` obeys
    /// them as the Settings screen does.
    pub fn with_game_store(root: &Path, player: PlayerSettings) -> Self {
        Self {
            root: root.to_path_buf(),
            player: Some(player),
            game_store: true,
        }
    }

    /// The headless player settings: every live player row of the engine, kept in memory.
    fn player(&mut self) -> &mut PlayerSettings {
        self.player
            .get_or_insert_with(|| PlayerSettings::open(PlayerSettingsDesc::default(), None).0)
    }

    fn catalogue_rows(&mut self) -> Value {
        let store = &self.player().store;
        let options = MenuOptions {
            show_unbuilt: true,
            max_phase: u8::MAX,
        };
        let rows: Vec<Value> = build_menu(store, &options)
            .iter()
            .flat_map(|page| page.rows.iter().map(move |row| (page.page, row)))
            .map(|(page, row)| {
                let lock = store.locks().get(&row.key);
                let setting = store.catalogue().setting(&row.key);
                json!({
                    "key": row.key,
                    "page": page.id(),
                    "value": row.value.to_json(),
                    "scope": setting.and_then(|s| s.player).map(|p| format!("{p:?}").to_lowercase()),
                    "state": format!("{:?}", row.state).to_lowercase(),
                    "cost": row.cost.iter().map(|c| format!("{c:?}").to_lowercase()).collect::<Vec<_>>(),
                    "locked": lock.is_some(),
                    "lock_reason": lock.map(|l| format!("{:016x}", l.reason.0)),
                })
            })
            .collect();
        json!({ "count": rows.len(), "rows": rows })
    }

    fn document(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let which = args.required_str("store")?.to_string();
        let store = &self.player().store;
        let doc = match which.as_str() {
            "machine" => serde_json::to_value(store.machine()),
            "profile" => serde_json::to_value(store.profile()),
            _ => return Err(ToolError::invalid("/store", "machine or profile")),
        };
        doc.map_err(|e| ToolError::failed(e.to_string()))
    }

    fn apply(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let Some(Value::Object(patch)) = args.0.get("patch") else {
            return Err(ToolError::invalid(
                "/patch",
                "an object of setting keys to values",
            ));
        };
        let mut applied = Vec::new();
        let mut refused = Vec::new();
        let mut display = false;
        for (key, value) in patch {
            let Some(value) = SettingValue::from_json(value) else {
                return Err(ToolError::invalid(format!("/patch/{key}"), "a value"));
            };
            match self.player().apply(key, value) {
                Ok(staged) => {
                    applied.push(key.clone());
                    display |= staged.is_some();
                }
                Err(e) => refused.push(json!({
                    "key": key,
                    "locked": matches!(e, SettingsError::Locked { .. }),
                    "reason": e.to_string(),
                })),
            }
        }
        let store = &self.player().store;
        Ok(json!({
            "ok": refused.is_empty(),
            "applied": applied,
            "refused": refused,
            "pending_restart": store.pending_restart(),
            "display_staged": display,
        }))
    }

    fn revert_display(&mut self) -> Value {
        let reverted = self.player().revert_display().is_some();
        json!({ "ok": reverted, "reverted": reverted })
    }

    fn locks(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        if self.game_store {
            return Err(ToolError::Failed(
                "settings_locks: this store is a running game's, and its session locks are the \
                 game's to set"
                    .into(),
            ));
        }
        let Some(Value::Array(list)) = args.0.get("locks") else {
            return Err(ToolError::invalid(
                "/locks",
                "an array of locks; [] lifts them all",
            ));
        };
        let mut locks = SessionLocks::new();
        for (i, lock) in list.iter().enumerate() {
            let at = |field: &str| format!("/locks/{i}/{field}");
            let key = lock
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::invalid(at("key"), "a setting key"))?;
            let reason = LocKey::from_id(
                lock.get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("settings.locked"),
            );
            let rule = if let Some(value) = lock.get("value") {
                LockRule::Value(
                    SettingValue::from_json(value)
                        .ok_or_else(|| ToolError::invalid(at("value"), "a value"))?,
                )
            } else if let Some(Value::Array(values)) = lock.get("forbid") {
                LockRule::Forbid(values.iter().filter_map(SettingValue::from_json).collect())
            } else {
                let number = |field: &str| {
                    lock.get(field).and_then(Value::as_f64).ok_or_else(|| {
                        ToolError::invalid(at(field), "value, forbid, or min and max")
                    })
                };
                LockRule::Range {
                    min: number("min")?,
                    max: number("max")?,
                }
            };
            locks.add(key, rule, reason);
        }
        self.player().set_locks(locks);
        Ok(json!({ "applied": list.len() }))
    }

    /// The project's module settings files; in a project without them (a game's own
    /// repository, MCP-19) the engine's own, built into this server from the commit it was
    /// built at.
    fn catalogue(&self) -> Result<Catalogue, ToolError> {
        if !self.root.join(MODULES_DIR).is_dir() {
            return Ok(crate::engine_catalogue::engine_catalogue());
        }
        load_catalogue(&self.root)
            .map(|loaded| loaded.catalogue)
            .map_err(|err| {
                ToolError::not_found(
                    format!("settings files in {MODULES_DIR}"),
                    format!(
                        "The server's project root is {}. ({err})",
                        self.root.display()
                    ),
                )
            })
    }

    /// The game a call means: the one named, or the only one there is.
    fn game(&self, args: Args<'_>) -> Result<Option<String>, ToolError> {
        let known = games(&self.root);
        match args.str("game") {
            Some(game) if known.iter().any(|name| name == game) => Ok(Some(game.to_string())),
            Some(game) => Err(ToolError::not_found(
                format!("game {game}"),
                format!("Games in this project: {}.", list_or_none(&known)),
            )),
            None if known.len() == 1 => Ok(known.into_iter().next()),
            None => Ok(None),
        }
    }

    /// The project's saved values, then the game's.
    fn saved(&self, catalogue: &Catalogue, game: Option<&str>) -> Values {
        let mut values = Values::new();
        let mut dirs: Vec<PathBuf> = config_dir(Scope::Project, None).into_iter().collect();
        if let Some(game) = game {
            let dir = game_config_dir(&self.root, game);
            // In a game's own repository its values and the project's share `config/`.
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        for dir in dirs {
            values.extend(load_values(&self.root.join(dir), catalogue).0);
        }
        values
    }

    fn list(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let catalogue = self.catalogue()?;
        let module = args.str("module");
        if let Some(name) = module
            && catalogue.module(name).is_none()
        {
            return Err(ToolError::not_found(
                format!("module {name}"),
                "engine_modules lists the modules; every one has settings.",
            ));
        }
        let scope = args.str("scope");
        let query = args.str("query").unwrap_or("").to_lowercase();
        let player = args.bool("player").unwrap_or(false);
        let live = args.bool("live").unwrap_or(false);
        let found: Vec<(&str, &Setting)> = catalogue
            .settings()
            .filter(|(owner, _)| module.is_none_or(|name| owner.module == name))
            .filter(|(_, setting)| scope.is_none_or(|scope| setting.scope.as_str() == scope))
            .filter(|(_, setting)| !player || setting.player.is_some())
            .filter(|(_, setting)| !live || setting.live)
            .filter(|(_, setting)| {
                let text = format!(
                    "{} {} {} {}",
                    setting.key, setting.name, setting.help, setting.section
                )
                .to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .map(|(owner, setting)| (owner.module.as_str(), setting))
            .collect();
        let rows: Vec<Value> = found
            .iter()
            .take(LIST_LIMIT)
            .map(|(owner, setting)| summary(owner, setting))
            .collect();
        Ok(json!({
            "count": found.len(),
            "truncated": found.len() > LIST_LIMIT,
            "settings": rows,
            "next": "settings_get reads a game's values and the rules on them; only live settings can be changed with settings_set."
        }))
    }

    fn get(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let catalogue = self.catalogue()?;
        let game = self.game(args)?;
        let preview = match args.str("preset") {
            Some(name) => Some(Tier::parse(name).ok_or_else(|| {
                ToolError::invalid("/preset", "expected phone, low, medium, high or ultra")
            })?),
            None => None,
        };
        let saved = self.saved(&catalogue, game.as_deref());
        let resolved = catalogue.resolve(&saved, preview);
        let mut keys: Vec<String> = Vec::new();
        if let Some(Value::Array(asked)) = args.get("keys") {
            for key in asked.iter().filter_map(Value::as_str) {
                if catalogue.setting(key).is_none() {
                    return Err(ToolError::not_found(
                        format!("setting {key}"),
                        "settings_list finds settings by module or words.",
                    ));
                }
                keys.push(key.to_string());
            }
        }
        if let Some(name) = args.str("module") {
            let module = catalogue.module(name).ok_or_else(|| {
                ToolError::not_found(
                    format!("module {name}"),
                    "engine_modules lists the modules.",
                )
            })?;
            keys.extend(module.settings.iter().map(|setting| setting.key.clone()));
        }
        let only_saved = keys.is_empty();
        if only_saved {
            keys.extend(saved.iter().map(|(key, _)| key.clone()));
        }
        let detail = keys.len() == 1;
        let values: Vec<Value> = keys
            .iter()
            .filter_map(|key| {
                let setting = catalogue.setting(key)?;
                let mut row = value_row(&catalogue, setting, &resolved);
                if detail {
                    row["declaration"] = declaration(setting);
                    row["rules"] = catalogue
                        .rules_for(key)
                        .into_iter()
                        .map(|(module, rule)| {
                            json!({
                                "module": module.module,
                                "when": rule.when.describe(&catalogue),
                                "then": rule.then.describe(&catalogue),
                                "why": rule.why,
                            })
                        })
                        .collect();
                }
                Some(row)
            })
            .collect();
        Ok(json!({
            "game": game,
            "preset": resolved.tier.map(Tier::as_str),
            "previewing": preview.is_some(),
            "values": values,
            "broken_rules": violations(&catalogue, &resolved),
            "note": if only_saved {
                "Only saved values are listed. Pass keys or a module for any other setting."
            } else {
                "source says where each value comes from: the default, the quality preset, or a saved file."
            }
        }))
    }

    fn set(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let catalogue = self.catalogue()?;
        let key = args.required_str("key")?;
        let setting = catalogue.setting(key).ok_or_else(|| {
            ToolError::not_found(
                format!("setting {key}"),
                "settings_list finds settings by module or words.",
            )
        })?;
        let module = catalogue
            .owner(key)
            .map(|module| module.module.clone())
            .unwrap_or_default();
        let game = match setting.scope {
            Scope::Game => Some(self.game(args)?.ok_or_else(|| {
                ToolError::invalid(
                    "/game",
                    format!(
                        "{key} is saved per game; name one of: {}",
                        list_or_none(&games(&self.root))
                    ),
                )
            })?),
            Scope::Project => None,
            Scope::Studio => {
                return Err(ToolError::failed(format!(
                    "{key} is a studio preference, kept by each person's studio. Change it on the studio's Settings page."
                )))
            }
            Scope::Session => {
                return Err(ToolError::failed(format!(
                    "{key} is set in a running session and never saved."
                )))
            }
        };
        let value = match args.get("value") {
            None => None,
            Some(json) => {
                let value = SettingValue::from_json(json)
                    .ok_or_else(|| ToolError::invalid("/value", "expected a value or null"))?;
                let value = setting
                    .kind
                    .accept(&value)
                    .map_err(|err| ToolError::invalid("/value", err))?;
                setting
                    .settable(&value)
                    .map_err(|err| ToolError::invalid("/value", err))?;
                if !setting.live {
                    return Err(ToolError::failed(format!(
                        "{key} is not built yet: it arrives in phase {} with {module}, and the engine would ignore it, so it was not saved.",
                        setting.phase
                    )));
                }
                if let Some(option) = value.as_str().and_then(|v| setting.kind.choice(v))
                    && !setting.option_live(option)
                {
                    return Err(ToolError::failed(format!(
                        "{} is not built yet: it arrives in phase {}, so it was not saved.",
                        option.name,
                        setting.phase_of(&value)
                    )));
                }
                Some(value)
            }
        };
        let dir = match (setting.scope, game.as_deref()) {
            (Scope::Game, Some(game)) => game_config_dir(&self.root, game),
            (scope, _) => config_dir(scope, None)
                .ok_or_else(|| ToolError::failed(format!("{key} has nowhere to be saved")))?,
        };
        // A value equal to the default is removed, so the file holds only what differs. A
        // setting that follows the quality preset keeps it: at another preset it differs.
        let stored = value.filter(|value| setting.follows_preset() || value != &setting.default);
        let path = save_value(&self.root.join(&dir), &catalogue, key, stored.clone())
            .map_err(|err| ToolError::failed(format!("saving {key}: {err}")))?;
        let resolved = catalogue.resolve(&self.saved(&catalogue, game.as_deref()), None);
        Ok(json!({
            "key": key,
            "saved": stored.as_ref().map(SettingValue::to_json),
            "value": resolved.get(key).map(SettingValue::to_json),
            "file": path.strip_prefix(&self.root).unwrap_or(&path).to_string_lossy().replace('\\', "/"),
            "game": game,
            "restart": setting.restart,
            "broken_rules": violations(&catalogue, &resolved),
        }))
    }
}

fn list_or_none(names: &[String]) -> String {
    if names.is_empty() {
        "none yet".into()
    } else {
        names.join(", ")
    }
}

/// One line of `settings_list`.
fn summary(module: &str, setting: &Setting) -> Value {
    json!({
        "key": setting.key,
        "name": setting.name,
        "module": module,
        "section": setting.section,
        "kind": setting.kind.summary(),
        "default": setting.default.to_json(),
        "scope": setting.scope.as_str(),
        "player": setting.player.map(|player| player.label()),
        "phase": setting.phase,
        "live": setting.live,
    })
}

/// Everything a declaration says, for `settings_get` on one key.
fn declaration(setting: &Setting) -> Value {
    let options: Option<Vec<Value>> = match &setting.kind {
        Kind::Choice(options) => Some(
            options
                .iter()
                .map(|option| {
                    json!({
                        "value": option.value,
                        "name": option.name,
                        "phase": option.phase.unwrap_or(setting.phase),
                        "live": setting.option_live(option),
                    })
                })
                .collect(),
        ),
        _ => None,
    };
    json!({
        "help": setting.help,
        "kind": setting.kind.summary(),
        "options": options,
        "unit": setting.unit,
        "default": setting.default.to_json(),
        "tiers": setting.follows_preset().then(|| {
            Tier::ALL
                .iter()
                .map(|tier| (tier.as_str().to_string(), setting.at_tier(*tier).to_json()))
                .collect::<serde_json::Map<_, _>>()
        }),
        "scope": setting.scope.as_str(),
        "player": setting.player.map(|player| player.label()),
        "cost": setting.cost.iter().map(|cost| cost.label()).collect::<Vec<_>>(),
        "restart": setting.restart,
        "phase": setting.phase,
        "live": setting.live,
        "spec": setting.spec,
    })
}

/// A setting's effective value and where it came from.
fn value_row(catalogue: &Catalogue, setting: &Setting, resolved: &Resolved) -> Value {
    let value = resolved.get(&setting.key).unwrap_or(&setting.default);
    json!({
        "key": setting.key,
        "name": setting.name,
        "module": catalogue.owner(&setting.key).map(|module| module.module.as_str()),
        "value": value.to_json(),
        "shown": setting.display(value),
        "source": resolved.source(&setting.key).map(|source| source.label()),
        "live": setting.live,
        "phase": setting.phase_of(value),
    })
}

fn violations(catalogue: &Catalogue, resolved: &Resolved) -> Vec<Value> {
    catalogue
        .violations(resolved)
        .into_iter()
        .map(|Violation { module, rule, when, then }| {
            json!({
                "module": module,
                "when": when,
                "then": then,
                "why": rule.why,
                "fix": rule.then.fix().map(|(key, value)| json!({ "key": key, "value": value.to_json() })),
            })
        })
        .collect()
}

impl AgentSurface for SettingsSurface {
    fn namespace(&self) -> &'static str {
        "settings"
    }

    fn summary(&self) -> &'static str {
        "Every module's settings: find them, read a game's values and the rules between them, and change the ones the engine reads. The player's settings in a headless store: rows, documents, edits and session locks."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let scopes: Vec<&str> = Scope::ALL.iter().map(|scope| scope.as_str()).collect();
        let game = json!({
            "type": "string",
            "description": "A game under engine/games/, or the game whose own repository the project is. Optional when the project has one game."
        });
        vec![
            ToolDesc::new(
                "settings_list",
                "List settings",
                "Lists declared settings with their kind, default, scope, phase and whether the engine reads them yet (live). Filter by module, scope, words, player-facing rows or live settings.",
                Permission::CatalogueRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"count": {"type": "integer"}, "next": {"type": "string"}, "settings": {"type": "array", "items": {"type": "object", "properties": {"default": {"type": ["boolean", "number", "string"]}, "key": {"type": "string"}, "kind": {"type": "string"}, "live": {"type": "boolean"}, "module": {"type": "string"}, "name": {"type": "string"}, "phase": {"type": "integer"}, "player": {"type": ["null", "string"]}, "scope": {"type": "string"}, "section": {"type": "string"}}}}, "truncated": {"type": "boolean"}}, "required": ["count", "next", "settings", "truncated"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "module": { "type": "string", "description": "A module name, such as lighting-gi." },
                    "query": { "type": "string", "description": "Words that must all appear in the key, name, help or section." },
                    "scope": { "type": "string", "enum": scopes },
                    "player": { "type": "boolean", "description": "Only rows in the game's settings menu." },
                    "live": { "type": "boolean", "description": "Only settings the engine reads today." }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "settings_get",
                "Read setting values",
                "Reads effective values for a game (default, then the quality preset, then saved files), and every rule the values break. With no keys or module it lists the saved values. One key also returns its full declaration and rules. preset previews a quality preset without saving it.",
                Permission::CatalogueRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"broken_rules": {"type": "array"}, "game": {}, "note": {"type": "string"}, "preset": {"type": "string"}, "previewing": {"type": "boolean"}, "values": {"type": "array"}}, "required": ["broken_rules", "game", "note", "preset", "previewing", "values"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "keys": { "type": "array", "items": { "type": "string" }, "maxItems": 200 },
                    "module": { "type": "string" },
                    "game": game.clone(),
                    "preset": { "type": "string", "enum": ["phone", "low", "medium", "high", "ultra"] }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "settings_set",
                "Change a setting",
                "Saves a game or project setting in its config file, or removes it when value is null so the default applies. Only live settings can be saved. Returns the rules the new values break.",
                Permission::AssetWrite,
            )
            .example("Cap frames at 120", serde_json::json!({"key": "kernel.pacing_hz", "value": 120}))
            .example("Back to the default", serde_json::json!({"key": "kernel.pacing_hz", "value": null}))
            .input(json!({
                "type": "object",
                "properties": {
                    "key": { "type": "string" },
                    "value": {
                        "type": ["boolean", "number", "string", "null"],
                        "description": "The new value, or null for the default."
                    },
                    "game": game
                },
                "required": ["key", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "settings_catalogue",
                "List player settings rows",
                "Lists the player's Settings rows in a headless store: key, page, value, machine or profile, whether the engine reads it, cost tags, and any session lock.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"count": {"type": "integer"}, "rows": {"type": "array", "items": {"type": "object", "properties": {"cost": {"type": "array", "items": {"type": "string"}}, "key": {"type": "string"}, "lock_reason": {}, "locked": {"type": "boolean"}, "page": {"type": "string"}, "scope": {"type": "string"}, "state": {"type": "string"}, "value": {"type": ["string", "number", "boolean"]}}}}}, "required": ["count", "rows"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "settings_document",
                "Read a player settings document",
                "Reads the headless store's machine document (display, graphics, the GPU probe) or profile document (controls, audio, interface, bindings), non-default values only.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"probe": {}, "schema_version": {"type": "integer"}, "values": {"type": "object"}}, "required": ["probe", "schema_version", "values"]}))
            .example("This machine's settings", serde_json::json!({"store": "machine"}))
            .input(json!({
                "type": "object",
                "properties": { "store": { "type": "string", "enum": ["machine", "profile"] } },
                "required": ["store"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "settings_apply",
                "Change player settings",
                "Writes rows in the headless store as the Settings screen does: display rows are staged (settings_revert_display puts them back), others are saved. Session locks refuse what they forbid; refused rows come back with the reason.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"applied": {"type": "array", "items": {"type": "string"}}, "display_staged": {"type": "boolean"}, "ok": {"type": "boolean"}, "pending_restart": {"type": "array"}, "refused": {"type": "array"}}, "required": ["applied", "display_staged", "ok", "pending_restart", "refused"]}))
            .example("Cap frames at 60", serde_json::json!({"patch": {"kernel.pacing_hz": 60}}))
            .input(json!({
                "type": "object",
                "properties": {
                    "patch": {
                        "type": "object",
                        "description": "Setting keys to new values.",
                        "additionalProperties": { "type": ["boolean", "number", "string"] }
                    }
                },
                "required": ["patch"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "settings_revert_display",
                "Revert a staged display mode",
                "Puts back the last confirmed display mode in the headless store.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "reverted": {"type": "boolean"}}, "required": ["ok", "reverted"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "settings_locks",
                "Set session locks",
                "Replaces the headless store's session locks, as a game mode would: pin a value, keep a number between min and max, or forbid choices. input.bindings locks every binding. An empty list lifts them all. Refused over a running game's store, whose locks are the game's.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"applied": {"type": "integer"}}, "required": ["applied"]}))
            .example("Pin the frame cap", serde_json::json!({"locks": [{"key": "kernel.pacing", "value": "low_latency", "reason": "settings.locked_by_mode"}]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "locks": {
                        "type": "array",
                        "maxItems": 200,
                        "items": {
                            "type": "object",
                            "properties": {
                                "key": { "type": "string" },
                                "value": { "type": ["boolean", "number", "string"] },
                                "min": { "type": "number" },
                                "max": { "type": "number" },
                                "forbid": { "type": "array", "items": { "type": ["boolean", "number", "string"] } },
                                "reason": { "type": "string", "description": "A string id the screen shows." }
                            },
                            "required": ["key"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["locks"],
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
        let value = match tool {
            "settings_list" => self.list(args)?,
            "settings_get" => self.get(args)?,
            "settings_set" => self.set(args)?,
            "settings_catalogue" => self.catalogue_rows(),
            "settings_document" => self.document(args)?,
            "settings_apply" => self.apply(args)?,
            "settings_revert_display" => self.revert_display(),
            "settings_locks" => self.locks(args)?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    const LIGHTING: &str = r#"(
    module: "lighting-gi",
    prefixes: ["r.gi.", "r.light."],
    settings: [
        (
            key: "r.light.ray_tracing",
            name: "Ray tracing",
            help: "Traces rays on the GPU.",
            kind: Toggle,
            default: true,
            tiers: (low: false, medium: false, high: true, ultra: true),
            scope: Game,
            player: Machine,
            phase: 5,
            live: true,
            spec: "What to build",
        ),
        (
            key: "r.gi.method",
            name: "Global illumination",
            help: "How bounced light is found.",
            kind: Choice([
                (value: "baked", name: "Baked probes"),
                (value: "hwrt", name: "Hardware ray tracing", phase: 5),
            ]),
            default: "hwrt",
            tiers: (low: "baked", medium: "baked", high: "hwrt", ultra: "hwrt"),
            scope: Game,
            phase: 2,
            live: true,
            spec: "What to build",
        ),
        (
            key: "r.gi.debug_view",
            name: "Debug view",
            help: "Shows a buffer.",
            kind: Toggle,
            default: false,
            scope: Session,
            phase: 2,
            spec: "What to build",
        ),
    ],
    rules: [
        (
            when: Is("r.gi.method", "hwrt"),
            then: On("r.light.ray_tracing"),
            why: "Ray-traced GI needs ray tracing.",
        ),
    ],
)"#;

    const PRESET: &str = r#"(
    module: "player-settings",
    prefixes: ["settings."],
    settings: [
        (
            key: "settings.preset",
            name: "Quality preset",
            help: "Sets every setting that scales with quality.",
            kind: Choice([
                (value: "phone", name: "Phone"),
                (value: "low", name: "Low"),
                (value: "medium", name: "Medium"),
                (value: "high", name: "High"),
                (value: "ultra", name: "Ultra"),
            ]),
            default: "high",
            scope: Game,
            phase: 2,
            spec: "Pages by phase",
        ),
    ],
)"#;

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_settings_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let modules = root.join(MODULES_DIR);
        std::fs::create_dir_all(modules.join("rendering")).unwrap();
        std::fs::create_dir_all(modules.join("gameplay")).unwrap();
        std::fs::write(modules.join("rendering/lighting-gi.settings.ron"), LIGHTING).unwrap();
        std::fs::write(
            modules.join("gameplay/player-settings.settings.ron"),
            PRESET,
        )
        .unwrap();
        std::fs::create_dir_all(root.join("engine/games/demo")).unwrap();
        std::fs::write(root.join("engine/games/demo/Cargo.toml"), "").unwrap();
        root
    }

    #[test]
    fn agents_read_values_and_change_live_settings() {
        let root = project("set");
        let mut registry = Registry::new(Grants::all());
        registry.register(SettingsSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);

        let listed = call("settings_list", json!({ "module": "lighting-gi" })).unwrap();
        assert_eq!(listed["count"], 3);
        let live = call("settings_list", json!({ "live": true })).unwrap();
        assert_eq!(live["count"], 2);

        let low = call(
            "settings_get",
            json!({ "keys": ["r.gi.method"], "preset": "low" }),
        )
        .unwrap();
        assert_eq!(low["game"], "demo");
        assert_eq!(low["values"][0]["value"], "baked");
        assert_eq!(low["values"][0]["source"], "preset");
        assert_eq!(low["values"][0]["rules"][0]["then"], "Ray tracing is on");

        let saved = call(
            "settings_set",
            json!({ "key": "r.light.ray_tracing", "value": false }),
        )
        .unwrap();
        assert_eq!(saved["file"], "engine/games/demo/config/lighting-gi.ron");
        assert_eq!(
            saved["broken_rules"][0]["when"],
            "Global illumination is Hardware ray tracing"
        );
        assert_eq!(
            saved["broken_rules"][0]["fix"]["key"],
            "r.light.ray_tracing"
        );
        let now = call("settings_get", json!({})).unwrap();
        assert_eq!(now["values"][0]["key"], "r.light.ray_tracing");
        assert_eq!(now["values"][0]["source"], "saved");

        call(
            "settings_set",
            json!({ "key": "r.light.ray_tracing", "value": null }),
        )
        .unwrap();
        assert!(!root
            .join("engine/games/demo/config/lighting-gi.ron")
            .exists());

        let not_built = call(
            "settings_set",
            json!({ "key": "settings.preset", "value": "low" }),
        )
        .unwrap_err();
        assert!(
            not_built.to_string().contains("not built yet"),
            "{not_built}"
        );
        let option = call(
            "settings_set",
            json!({ "key": "r.gi.method", "value": "hwrt" }),
        )
        .unwrap_err();
        assert!(
            option
                .to_string()
                .contains("Hardware ray tracing is not built yet"),
            "{option}"
        );
        let session = call(
            "settings_set",
            json!({ "key": "r.gi.debug_view", "value": true }),
        )
        .unwrap_err();
        assert!(session.to_string().contains("running session"), "{session}");
        let wrong = call(
            "settings_set",
            json!({ "key": "r.light.ray_tracing", "value": 3 }),
        )
        .unwrap_err();
        assert!(
            matches!(wrong, ToolError::InvalidInput { ref pointer, .. } if pointer == "/value")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// MCP-19: a game's own repository has `game.ron` naming its engine commit at its root and no
    /// module specs. The tools take the engine's built-in settings and save the game's values in
    /// the repository's `config/`.
    #[test]
    fn a_games_own_repository_is_its_game() {
        let root =
            std::env::temp_dir().join(format!("euc_settings_own_repo_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("game.ron"),
            r#"(name: "Lift Shaft", slug: "lift-shaft", crate_name: "lift_shaft", engine: Some((git: "https://example.com/engine", rev: "0123456789012345678901234567890123456789")))"#,
        )
        .unwrap();
        assert_eq!(games(&root), ["lift-shaft"]);
        let mut registry = Registry::new(Grants::all());
        registry.register(SettingsSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);
        // The engine's whole catalogue, from the files built into the server.
        let all = call("settings_list", json!({})).unwrap();
        assert_eq!(
            all["count"],
            crate::engine_catalogue::engine_catalogue()
                .settings()
                .count()
        );
        let catalogue = crate::engine_catalogue::engine_catalogue();
        let (owner, setting) = catalogue
            .settings()
            .find(|(_, s)| {
                s.scope == Scope::Game
                    && s.live
                    && s.tiers.is_none()
                    && matches!(s.kind, Kind::Toggle)
            })
            .expect("a live game toggle");
        let flipped = !setting.default.as_bool().unwrap();
        let saved = call(
            "settings_set",
            json!({ "key": setting.key, "value": flipped }),
        )
        .unwrap();
        assert_eq!(saved["game"], "lift-shaft");
        assert_eq!(saved["file"], format!("config/{}.ron", owner.module));
        let read = call("settings_get", json!({ "game": "lift-shaft" })).unwrap();
        assert_eq!(read["values"][0]["key"], setting.key);
        assert_eq!(read["values"][0]["value"], flipped);
        // A manifest without an engine is a game in the engine's workspace, not this project.
        std::fs::write(
            root.join("game.ron"),
            r#"(name: "Lift Shaft", slug: "lift-shaft")"#,
        )
        .unwrap();
        assert!(games(&root).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_game_stores_locks_cannot_be_lifted_by_an_agent() {
        let root = project("game_locks");
        let mut player = PlayerSettings::open(PlayerSettingsDesc::default(), None).0;
        let mut locks = SessionLocks::new();
        locks.add(
            "snd.master_db",
            LockRule::Value(SettingValue::Float(0.0)),
            LocKey::from_id("mode.ranked"),
        );
        player.set_locks(locks);
        let mut registry = Registry::new(Grants::all());
        registry
            .register(SettingsSurface::with_game_store(&root, player))
            .unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);
        let lifted = call("settings_locks", json!({ "locks": [] })).unwrap_err();
        assert!(lifted.to_string().contains("game's to set"), "{lifted}");
        let refused = call(
            "settings_apply",
            json!({ "patch": { "snd.master_db": -12.0 } }),
        )
        .unwrap();
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["refused"][0]["locked"], true);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn player_rows_are_edited_headless_and_locks_hold() {
        let root = project("player");
        let mut registry = Registry::new(Grants::all());
        registry.register(SettingsSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);

        let rows = call("settings_catalogue", json!({})).unwrap();
        let master = rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == "snd.master_db")
            .expect("the master volume row")
            .clone();
        assert_eq!(master["page"], "audio");
        assert_eq!(master["scope"], "profile");
        assert_eq!(master["locked"], false);

        let applied = call(
            "settings_apply",
            json!({ "patch": { "snd.master_db": -6.0 } }),
        )
        .unwrap();
        assert_eq!(applied["ok"], true);
        assert_eq!(applied["applied"][0], "snd.master_db");
        let profile = call("settings_document", json!({ "store": "profile" })).unwrap();
        assert!(profile.to_string().contains("snd.master_db"), "{profile}");

        // A lock refuses the write and keeps the saved value; lifting it allows writes again.
        call(
            "settings_locks",
            json!({ "locks": [{ "key": "snd.master_db", "value": 0.0, "reason": "mode.ranked" }] }),
        )
        .unwrap();
        let refused = call(
            "settings_apply",
            json!({ "patch": { "snd.master_db": -12.0 } }),
        )
        .unwrap();
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["refused"][0]["locked"], true);
        let rows = call("settings_catalogue", json!({})).unwrap();
        assert!(rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["key"] == "snd.master_db" && r["locked"] == true));
        // The display path obeys locks too.
        call(
            "settings_locks",
            json!({ "locks": [{ "key": "plat.window_mode", "value": "borderless" }] }),
        )
        .unwrap();
        let display = call(
            "settings_apply",
            json!({ "patch": { "plat.window_mode": "windowed" } }),
        )
        .unwrap();
        assert_eq!(display["refused"][0]["locked"], true);
        call("settings_locks", json!({ "locks": [] })).unwrap();
        let staged = call(
            "settings_apply",
            json!({ "patch": { "plat.window_mode": "windowed" } }),
        )
        .unwrap();
        assert_eq!(staged["display_staged"], true);
        let reverted = call("settings_revert_display", json!({})).unwrap();
        assert_eq!(reverted["reverted"], true);
        let bad = call("settings_document", json!({ "store": "nope" })).unwrap_err();
        assert!(matches!(bad, ToolError::InvalidInput { .. }));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn this_project_lists_its_settings() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut registry = Registry::new(Grants::all());
        registry.register(SettingsSurface::new(&root)).unwrap();
        let ctx = CallContext::new("test");
        let found = registry
            .call("settings_list", &json!({ "query": "ray tracing" }), &ctx)
            .unwrap()
            .value;
        assert!(found["settings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == "r.light.ray_tracing"));
    }

    /// TELE-14: `settings_set` never writes a value that is not offered (`telemetry.consent`'s
    /// `unasked`, which only a first launch writes); the offered ones still save.
    #[test]
    fn settings_set_refuses_a_value_that_is_not_offered() {
        let root = project("unoffered");
        std::fs::create_dir_all(root.join(MODULES_DIR).join("build-ops")).unwrap();
        std::fs::write(
            root.join(MODULES_DIR)
                .join("build-ops/telemetry-liveops.settings.ron"),
            include_str!(
                "../../../../../docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron"
            ),
        )
        .unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(SettingsSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);
        let refused = call(
            "settings_set",
            json!({ "key": "telemetry.consent", "value": "unasked" }),
        )
        .unwrap_err();
        assert!(refused.to_string().contains("never offered"), "{refused}");
        assert!(!root
            .join("engine/games/demo/config/telemetry-liveops.ron")
            .exists());
        call(
            "settings_set",
            json!({ "key": "telemetry.consent", "value": "crashes" }),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
