//! `mat_*`: the project's materials and instances, their parameters, graph compiles with errors
//! by node and pin, and permutation counts against the budgets (MAT-05).
//!
//! It lives here behind the `tools` feature (MAT-14); `euc_engine_mcp` registers it.
//!
//! The library is the standard materials plus the material and instance RON files and WGSL
//! includes in `content/materials/`, read again on every call. Budgets and cost limits come
//! from the project's `mat.*` settings. Writes change instance files there and need
//! `asset.write`; nothing here needs a GPU.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::{
    BuiltinTexture, Material, MaterialError, MaterialGraph, MaterialInstance, MaterialLibrary,
    MaterialSettings, ParamType, ParameterDecl, ParameterValue, SamplerAddress, SamplerFilter,
    SamplerValue, ShaderDiagnostic, ShadingModelId, TextureRef, GRAPH_VERSION,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_reflect::settings::files::{config_dir, load_catalogue, load_values};
use euc_reflect::settings::{Scope, Values};
use serde_json::{json, Value};

/// Where a project keeps its material and instance RON files and WGSL includes.
pub const MATERIALS_DIR: &str = "content/materials";

/// The project's materials and instances.
pub struct MaterialSurface {
    root: PathBuf,
    /// The shading models the app registers, which graphs may name ([`Self::with_shading_models`]).
    shading_models: BTreeSet<ShadingModelId>,
}

/// The library as read from disk, with where each file-backed entry came from.
struct Loaded {
    library: MaterialLibrary,
    sources: BTreeMap<String, PathBuf>,
    errors: Vec<Value>,
}

impl MaterialSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            shading_models: BTreeSet::new(),
        }
    }

    /// Compiles graphs with these shading models registered besides the standard one, as the
    /// app's runtime has them, such as `euc_char_render`'s skin.
    pub fn with_shading_models(mut self, ids: BTreeSet<ShadingModelId>) -> Self {
        self.shading_models = ids;
        self
    }

    /// The project's `mat.*` settings, or the defaults when there is no settings catalogue.
    fn settings(&self) -> MaterialSettings {
        let Ok(loaded) = load_catalogue(&self.root) else {
            return MaterialSettings::default();
        };
        let catalogue = loaded.catalogue;
        let mut values = Values::new();
        if let Some(dir) = config_dir(Scope::Project, None) {
            values.extend(load_values(&self.root.join(dir), &catalogue).0);
        }
        MaterialSettings::from_resolved(&catalogue.resolve(&values, None))
    }

    fn load(&self) -> Loaded {
        let mut library = MaterialLibrary::standard(self.settings());
        library.set_shading_models(self.shading_models.clone());
        let mut sources = BTreeMap::new();
        let mut errors = Vec::new();
        let dir = self.root.join(MATERIALS_DIR);
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        let mut instances = Vec::new();
        for path in files {
            let rel = self.relative(&path);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(err) => {
                    errors.push(json!({ "path": rel, "error": err.to_string() }));
                    continue;
                }
            };
            match ext {
                "wgsl" => {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        library.set_include(stem, text);
                    }
                }
                "ron" => {
                    if let Ok(material) = Material::from_ron(&text) {
                        let name = material.name.clone();
                        match library.add_material(material) {
                            Ok(()) => {
                                sources.insert(name, path);
                            }
                            Err(err) => {
                                errors.push(json!({ "path": rel, "error": err.to_string() }))
                            }
                        }
                    } else {
                        match MaterialInstance::from_ron(&text) {
                            Ok(instance) => instances.push((instance, path)),
                            Err(err) => errors.push(json!({
                                "path": rel,
                                "error": format!("neither a material nor an instance: {err}")
                            })),
                        }
                    }
                }
                _ => {}
            }
        }
        // Instances may name each other in any order: add what resolves until nothing does.
        loop {
            let before = instances.len();
            let mut rest = Vec::new();
            for (instance, path) in instances {
                let name = instance.name.clone();
                match library.add_instance(instance.clone()) {
                    Ok(()) => {
                        sources.insert(name, path);
                    }
                    Err(_) => rest.push((instance, path)),
                }
            }
            instances = rest;
            if instances.is_empty() || instances.len() == before {
                break;
            }
        }
        for (instance, path) in instances {
            let err = library.add_instance(instance).unwrap_err();
            errors.push(json!({ "path": self.relative(&path), "error": err.to_string() }));
        }
        Loaded {
            library,
            sources,
            errors,
        }
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn list(&self) -> Value {
        let loaded = self.load();
        let lib = &loaded.library;
        let source = |name: &str| loaded.sources.get(name).map(|p| self.relative(p));
        let materials: Vec<Value> = lib
            .materials()
            .map(|m| {
                json!({
                    "name": m.name,
                    "domain": m.domain().name(),
                    "two_sided": m.two_sided,
                    "parameters": m.graph.parameters.len(),
                    "static_switches": m.graph.static_switches.iter().map(|s| &s.name).collect::<Vec<_>>(),
                    "source": source(&m.name).unwrap_or_else(|| "built in".into())
                })
            })
            .collect();
        let instances: Vec<Value> = lib
            .instances()
            .map(|i| {
                let resolved = lib.resolve(&i.name).ok();
                json!({
                    "name": i.name,
                    "parent": i.parent,
                    "material": resolved.as_ref().map(|r| r.material.clone()),
                    "overrides": i.overrides.keys().collect::<Vec<_>>(),
                    "source": source(&i.name),
                    "warnings": resolved.map(|r| r.warnings).unwrap_or_default()
                })
            })
            .collect();
        json!({
            "dir": MATERIALS_DIR,
            "materials": materials,
            "instances": instances,
            "errors": loaded.errors
        })
    }

    fn get(&self, name: &str) -> Result<Value, ToolError> {
        let loaded = self.load();
        let lib = &loaded.library;
        let source = loaded.sources.get(name).map(|p| self.relative(p));
        if let Some(material) = lib.material(name) {
            return Ok(json!({
                "kind": "material",
                "name": name,
                "domain": material.domain().name(),
                "two_sided": material.two_sided,
                "source": source.unwrap_or_else(|| "built in".into()),
                "parameters": material.graph.parameters.iter().map(|d| json!({
                    "name": d.name,
                    "type": type_name(d.ty),
                    "default": value_json(&d.default)
                })).collect::<Vec<_>>(),
                "static_switches": material.graph.static_switches.iter().map(|s| json!({
                    "name": s.name,
                    "default": s.default
                })).collect::<Vec<_>>()
            }));
        }
        let instance = lib.instance(name).ok_or_else(|| unknown(name))?;
        let resolved = lib.resolve(name).map_err(material_error)?;
        let material = lib
            .material(&resolved.material)
            .ok_or_else(|| unknown(name))?;
        let mut chain = vec![instance.name.clone()];
        let mut parent = instance.parent.as_str();
        while let Some(link) = lib.instance(parent) {
            chain.push(link.name.clone());
            parent = link.parent.as_str();
        }
        chain.push(resolved.material.clone());
        Ok(json!({
            "kind": "instance",
            "name": name,
            "parent": instance.parent,
            "chain": chain,
            "material": resolved.material,
            "two_sided": resolved.two_sided,
            "source": source,
            "parameters": material.graph.parameters.iter().map(|d| json!({
                "name": d.name,
                "type": type_name(d.ty),
                "value": resolved.values.get(&d.name).map(value_json),
                "default": value_json(&d.default),
                "overridden": instance.overrides.contains_key(&d.name)
            })).collect::<Vec<_>>(),
            "static_switches": resolved.switches,
            "warnings": resolved.warnings
        }))
    }

    fn set_parameter(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let instance = args.required_str("instance")?;
        let name = args.required_str("name")?;
        let raw = args
            .get("value")
            .ok_or_else(|| ToolError::invalid("/value", "a value is required"))?;
        let mut loaded = self.load();
        let path = loaded
            .sources
            .get(instance)
            .filter(|_| loaded.library.instance(instance).is_some())
            .cloned()
            .ok_or_else(|| {
                if loaded.library.material(instance).is_some() {
                    ToolError::invalid(
                        "/instance",
                        "that is a material; create an instance of it with mat_create_instance",
                    )
                } else {
                    unknown(instance)
                }
            })?;
        let resolved = loaded.library.resolve(instance).map_err(material_error)?;
        let decl = loaded
            .library
            .material(&resolved.material)
            .and_then(|m| m.graph.parameters.iter().find(|d| d.name == name).cloned())
            .ok_or_else(|| {
                ToolError::not_found(
                    format!("parameter {name}"),
                    "mat_get lists an instance's parameters and their types.",
                )
            })?;
        let value = value_from_json(&decl, raw)?;
        let def = loaded
            .library
            .set_parameter(instance, name, value.clone())
            .map_err(material_error)?
            .clone();
        write_instance(&path, &def)?;
        Ok(json!({
            "instance": instance,
            "name": name,
            "value": value_json(&value),
            "saved": self.relative(&path)
        }))
    }

    fn create_instance(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let name = args.required_str("name")?;
        let parent = args.required_str("parent")?;
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            || name.starts_with('.')
        {
            return Err(ToolError::invalid(
                "/name",
                "letters, digits, `_`, `-` and `.`, not starting with `.`",
            ));
        }
        let mut loaded = self.load();
        let path = self.root.join(MATERIALS_DIR).join(format!("{name}.ron"));
        if loaded.library.material(name).is_some()
            || loaded.library.instance(name).is_some()
            || path.exists()
        {
            return Err(ToolError::invalid(
                "/name",
                format!("{name} already exists"),
            ));
        }
        let mut instance = MaterialInstance::new(name, parent);
        instance.two_sided = args.bool("two_sided");
        if let Some(Value::Object(switches)) = args.get("static_switches") {
            for (switch, on) in switches {
                let on = on.as_bool().ok_or_else(|| {
                    ToolError::invalid(format!("/static_switches/{switch}"), "true or false")
                })?;
                instance.static_switches.insert(switch.clone(), on);
            }
        }
        // Resolve the parent first so overrides are read with their declared types.
        let material = loaded
            .library
            .add_instance(MaterialInstance {
                overrides: BTreeMap::new(),
                ..instance.clone()
            })
            .and_then(|()| loaded.library.resolve(name))
            .map_err(material_error)?
            .material;
        let decls: Vec<ParameterDecl> = loaded
            .library
            .material(&material)
            .map(|m| m.graph.parameters.clone())
            .unwrap_or_default();
        if let Some(Value::Object(overrides)) = args.get("overrides") {
            for (key, raw) in overrides {
                let decl = decls.iter().find(|d| &d.name == key).ok_or_else(|| {
                    ToolError::invalid(
                        format!("/overrides/{key}"),
                        format!("{material} has no parameter {key}"),
                    )
                })?;
                instance
                    .overrides
                    .insert(key.clone(), value_from_json(decl, raw)?);
            }
        }
        // A strict resolve of the whole instance, overrides included.
        loaded
            .library
            .add_instance(instance.clone())
            .map_err(material_error)?;
        write_instance(&path, &instance)?;
        Ok(json!({
            "instance": name,
            "material": material,
            "saved": self.relative(&path),
            "next": "mat_get reads its resolved parameters; mat_set_parameter changes one."
        }))
    }

    fn compile(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let loaded = self.load();
        let lib = &loaded.library;
        let material = match (
            args.str("material"),
            args.get("graph"),
            args.str("graph_ron"),
        ) {
            (Some(name), None, None) => lib.material(name).cloned().ok_or_else(|| unknown(name))?,
            (None, Some(graph), None) => {
                let graph: MaterialGraph = serde_json::from_value(graph.clone())
                    .map_err(|err| ToolError::invalid("/graph", err.to_string()))?;
                if graph.graph_version != GRAPH_VERSION {
                    return Err(ToolError::invalid(
                        "/graph/graph_version",
                        format!("this engine reads graph version {GRAPH_VERSION}"),
                    ));
                }
                Material::new("graph", graph)
            }
            (None, None, Some(text)) => match Material::from_ron(text) {
                Ok(material) => material,
                Err(_) => Material::new(
                    "graph",
                    MaterialGraph::from_ron(text)
                        .map_err(|err| ToolError::invalid("/graph_ron", err.to_string()))?,
                ),
            },
            _ => {
                return Err(ToolError::invalid(
                    "",
                    "give exactly one of material, graph or graph_ron",
                ))
            }
        };
        let only = match args.get("switches") {
            Some(Value::Object(map)) => {
                let mut switches = BTreeMap::new();
                for (name, on) in map {
                    let on = on.as_bool().ok_or_else(|| {
                        ToolError::invalid(format!("/switches/{name}"), "true or false")
                    })?;
                    switches.insert(name.clone(), on);
                }
                Some(switches)
            }
            _ => None,
        };
        let compiles = lib
            .compile(&material, only.as_ref())
            .map_err(material_error)?;
        let worst = MaterialLibrary::worst_cost(&compiles);
        let limits = lib.settings().cost_limits();
        Ok(json!({
            "material": material.name,
            "domain": material.domain().name(),
            "ok": compiles.iter().all(|p| p.compiled.is_some()),
            "permutations": compiles.iter().map(|p| json!({
                "switches": p.switches,
                "ok": p.compiled.is_some(),
                "hash": p.compiled.as_ref().map(|c| format!("{:016x}", c.hash.0)),
                "lines": p.compiled.as_ref().map(|c| c.wgsl.lines().count()),
                "cost": p.compiled.as_ref().map(|c| json!({
                    "texture_samples": c.cost.texture_samples,
                    "alu": c.cost.alu
                })),
                "diagnostics": p.diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>()
            })).collect::<Vec<_>>(),
            "worst_cost": { "texture_samples": worst.texture_samples, "alu": worst.alu },
            "limits": material.domain().is_deferred().then(|| json!({
                "texture_samples": limits.texture_samples,
                "alu": limits.alu
            }))
        }))
    }

    fn permutation_report(&self) -> Value {
        let loaded = self.load();
        let report = loaded.library.permutation_report();
        json!({
            "materials": report.materials.iter().map(|m| json!({
                "material": m.material,
                "domain": m.domain.name(),
                "static_switches": m.switches,
                "count": m.count,
                "over_budget": m.count > report.max_permutations,
                "pipelines": m.pipelines,
                "cull_states": m.culls.iter().map(|two| if *two { "two_sided" } else { "back" }).collect::<Vec<_>>()
            })).collect::<Vec<_>>(),
            "max_permutations": report.max_permutations,
            "surface": report.surface,
            "surface_budget": report.surface_budget,
            "pipelines": report.pipelines,
            "error": report.error.map(|e| e.to_string()),
            "errors": loaded.errors
        })
    }
}

fn unknown(name: &str) -> ToolError {
    ToolError::not_found(
        format!("material or instance {name}"),
        "mat_list lists the project's materials and instances.",
    )
}

fn material_error(err: MaterialError) -> ToolError {
    match err {
        MaterialError::Unknown(name) => unknown(&name),
        other => ToolError::failed(other.to_string()),
    }
}

fn write_instance(path: &Path, instance: &MaterialInstance) -> Result<(), ToolError> {
    let text = instance.to_ron().map_err(material_error)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| ToolError::failed(err.to_string()))?;
    }
    fs::write(path, text).map_err(|err| ToolError::failed(err.to_string()))
}

fn diagnostic_json(d: &ShaderDiagnostic) -> Value {
    json!({
        "severity": if d.is_error() { "error" } else { "warning" },
        "node": d.node.map(|n| n.0),
        "pin": d.pin,
        "include": d.include,
        "line": d.line,
        "column": d.column,
        "message": d.message
    })
}

fn type_name(ty: ParamType) -> &'static str {
    match ty {
        ParamType::Float => "float",
        ParamType::Vec2 => "vec2",
        ParamType::Vec3 => "vec3",
        ParamType::Vec4 => "vec4",
        ParamType::Color => "color",
        ParamType::Texture2D => "texture2d",
        ParamType::Sampler => "sampler",
        ParamType::VirtualTexture => "virtual_texture",
    }
}

fn lower(debug: impl std::fmt::Debug) -> String {
    format!("{debug:?}").to_lowercase()
}

fn value_json(value: &ParameterValue) -> Value {
    match value {
        ParameterValue::Float(v) => json!(v),
        ParameterValue::Vec2(v) => json!(v),
        ParameterValue::Vec3(v) => json!(v),
        ParameterValue::Vec4(v) => json!(v),
        ParameterValue::Texture(TextureRef::Builtin(BuiltinTexture::White)) => json!("white"),
        ParameterValue::Texture(TextureRef::Builtin(BuiltinTexture::Black)) => json!("black"),
        ParameterValue::Texture(TextureRef::Builtin(BuiltinTexture::FlatNormal)) => {
            json!("flat_normal")
        }
        ParameterValue::Texture(TextureRef::Named(name)) => json!({ "texture": name }),
        ParameterValue::Sampler(s) => json!({
            "filter": lower(s.filter),
            "address": lower(s.address),
            "anisotropy": s.anisotropy
        }),
        ParameterValue::VirtualTexture(name) => json!({ "virtual_texture": name }),
    }
}

/// A JSON value for a parameter of `decl`'s type: a number, an array of 2 to 4 numbers (a
/// colour may leave out alpha), a texture as `white`, `black`, `flat_normal` or
/// `{"texture": name}`, a sampler as `{filter, address, anisotropy}`, or a virtual texture as
/// `{"virtual_texture": name}` or its name.
fn value_from_json(decl: &ParameterDecl, raw: &Value) -> Result<ParameterValue, ToolError> {
    let bad = |what: &str| ToolError::invalid("/value", format!("{} takes {what}", decl.name));
    let numbers = |n: usize| -> Option<Vec<f32>> {
        let items = raw.as_array()?;
        (items.len() == n)
            .then(|| items.iter().map(|v| v.as_f64().map(|f| f as f32)).collect())
            .flatten()
    };
    let value = match decl.ty {
        ParamType::Float => {
            ParameterValue::Float(raw.as_f64().ok_or_else(|| bad("a number"))? as f32)
        }
        ParamType::Vec2 => {
            let v = numbers(2).ok_or_else(|| bad("2 numbers"))?;
            ParameterValue::Vec2([v[0], v[1]])
        }
        ParamType::Vec3 => {
            let v = numbers(3).ok_or_else(|| bad("3 numbers"))?;
            ParameterValue::Vec3([v[0], v[1], v[2]])
        }
        ParamType::Vec4 => {
            let v = numbers(4).ok_or_else(|| bad("4 numbers"))?;
            ParameterValue::Vec4([v[0], v[1], v[2], v[3]])
        }
        ParamType::Color => match (numbers(4), numbers(3)) {
            (Some(v), _) => ParameterValue::Vec4([v[0], v[1], v[2], v[3]]),
            (None, Some(v)) => ParameterValue::Vec4([v[0], v[1], v[2], 1.0]),
            _ => return Err(bad("a linear RGB or RGBA colour")),
        },
        ParamType::Texture2D => ParameterValue::Texture(match raw {
            Value::String(s) if s == "white" => TextureRef::Builtin(BuiltinTexture::White),
            Value::String(s) if s == "black" => TextureRef::Builtin(BuiltinTexture::Black),
            Value::String(s) if s == "flat_normal" => {
                TextureRef::Builtin(BuiltinTexture::FlatNormal)
            }
            _ => TextureRef::Named(
                raw.get("texture")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("white, black, flat_normal or {\"texture\": name}"))?
                    .to_string(),
            ),
        }),
        ParamType::VirtualTexture => ParameterValue::VirtualTexture(
            raw.as_str()
                .or_else(|| raw.get("virtual_texture").and_then(Value::as_str))
                .ok_or_else(|| bad("a name or {\"virtual_texture\": name}"))?
                .to_string(),
        ),
        ParamType::Sampler => {
            let mut sampler = SamplerValue::default();
            let object = raw
                .as_object()
                .ok_or_else(|| bad("{filter, address, anisotropy}"))?;
            match object.get("filter").and_then(Value::as_str) {
                Some("nearest") => sampler.filter = SamplerFilter::Nearest,
                Some("linear") | None => {}
                Some(_) => return Err(bad("filter nearest or linear")),
            }
            match object.get("address").and_then(Value::as_str) {
                Some("clamp") => sampler.address = SamplerAddress::Clamp,
                Some("mirror") => sampler.address = SamplerAddress::Mirror,
                Some("repeat") | None => {}
                Some(_) => return Err(bad("address repeat, clamp or mirror")),
            }
            if let Some(a) = object.get("anisotropy") {
                sampler.anisotropy =
                    a.as_u64()
                        .filter(|a| (1..=16).contains(a))
                        .ok_or_else(|| bad("anisotropy 1 to 16"))? as u8;
            }
            ParameterValue::Sampler(sampler)
        }
    };
    if value
        .components()
        .is_some_and(|c| c.iter().any(|v| !v.is_finite()))
    {
        return Err(bad("finite numbers"));
    }
    Ok(value)
}

impl AgentSurface for MaterialSurface {
    fn namespace(&self) -> &'static str {
        "mat"
    }

    fn summary(&self) -> &'static str {
        "The project's materials and instances: parameters, graph compiles with errors by node and pin, and permutation counts against the budgets."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let name = json!({ "type": "string", "minLength": 1 });
        vec![
            ToolDesc::new(
                "mat_list",
                "List materials and instances",
                "The standard materials and the material and instance files in content/materials/: each material's domain, parameter count and static switches, each instance's parent, material and overrides, and files that do not load.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"dir": {"type": "string"}, "errors": {"type": "array"}, "instances": {"type": "array"}, "materials": {"type": "array", "items": {"type": "object", "properties": {"domain": {"type": "string"}, "name": {"type": "string"}, "parameters": {"type": "integer"}, "source": {"type": "string"}, "static_switches": {"type": "array", "items": {"type": "string"}}, "two_sided": {"type": "boolean"}}}}}, "required": ["dir", "errors", "instances", "materials"]})),
            ToolDesc::new(
                "mat_get",
                "Read a material or instance",
                "A material's parameters with their types and defaults and its static switches, or an instance's chain down to its material, every parameter's resolved value and whether the instance overrides it, its switches and two_sided.",
                Permission::AssetRead,
            )
            .example("A material's parameters", serde_json::json!({"name": "crate"}))
            .input(json!({
                "type": "object",
                "properties": { "name": name },
                "required": ["name"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mat_set_parameter",
                "Set an instance parameter",
                "Sets one parameter of an instance file in content/materials/ after checking it against the material's declaration, and saves the file. Numbers for float, arrays for vectors and colours (alpha optional), white, black, flat_normal or {\"texture\": name} for textures, {filter, address, anisotropy} for samplers.",
                Permission::AssetWrite,
            )
            .example("Tint an instance", serde_json::json!({"instance": "crate_red", "name": "base_color", "value": [0.8, 0.1, 0.1, 1.0]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "instance": name,
                    "name": name,
                    "value": {}
                },
                "required": ["instance", "name", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mat_create_instance",
                "Create a material instance",
                "Writes content/materials/<name>.ron: an instance of a material or another instance, with parameter overrides, static switches and two_sided. Fails if the chain is longer than four, a switch is unknown or a value does not fit.",
                Permission::AssetWrite,
            )
            .example("A red variant", serde_json::json!({"name": "crate_red", "parent": "crate"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "name": name,
                    "parent": name,
                    "overrides": { "type": "object" },
                    "static_switches": { "type": "object", "additionalProperties": { "type": "boolean" } },
                    "two_sided": { "type": "boolean" }
                },
                "required": ["name", "parent"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mat_compile",
                "Compile a material graph",
                "Compiles a material by name, a graph as JSON (MaterialGraph), or a material or graph as RON, in every static-switch permutation or the one `switches` picks, with the project's includes and cost limits. Returns each permutation's hash, line count, cost and diagnostics by node and pin, or by include and line.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"domain": {"type": "string"}, "limits": {"type": "object", "properties": {"alu": {"type": "integer"}, "texture_samples": {"type": "integer"}}}, "material": {"type": "string"}, "ok": {"type": "boolean"}, "permutations": {"type": "array", "items": {"type": "object", "properties": {"cost": {"type": "object", "properties": {"alu": {"type": "integer"}, "texture_samples": {"type": "integer"}}}, "diagnostics": {"type": "array"}, "hash": {"type": "string"}, "lines": {"type": "integer"}, "ok": {"type": "boolean"}, "switches": {"type": "object"}}}}, "worst_cost": {"type": "object", "properties": {"alu": {"type": "integer"}, "texture_samples": {"type": "integer"}}}}, "required": ["domain", "limits", "material", "ok", "permutations", "worst_cost"]}))
            .example("The standard opaque material", json!({ "material": "standard.opaque" }))
            .input(json!({
                "type": "object",
                "properties": {
                    "material": name,
                    "graph": { "type": "object" },
                    "graph_ron": { "type": "string" },
                    "switches": { "type": "object", "additionalProperties": { "type": "boolean" } }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "mat_permutation_report",
                "Report permutation counts",
                "Each material's permutations (static-switch combinations times the two vertex paths) against mat.max_permutations, the pipelines the PSO cook writes for it in the cull states its instances use, and the Surface domain's total against mat.surface_permutation_budget.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"error": {}, "errors": {"type": "array"}, "materials": {"type": "array", "items": {"type": "object", "properties": {"count": {"type": "integer"}, "cull_states": {"type": "array", "items": {"type": "string"}}, "domain": {"type": "string"}, "material": {"type": "string"}, "over_budget": {"type": "boolean"}, "pipelines": {"type": "integer"}, "static_switches": {"type": "array", "items": {"type": "string"}}}}}, "max_permutations": {"type": "integer"}, "pipelines": {"type": "integer"}, "surface": {"type": "integer"}, "surface_budget": {"type": "integer"}}, "required": ["error", "errors", "materials", "max_permutations", "pipelines", "surface", "surface_budget"]})),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "mat_list" => self.list(),
            "mat_get" => self.get(args.required_str("name")?)?,
            "mat_set_parameter" => self.set_parameter(args)?,
            "mat_create_instance" => self.create_instance(args)?,
            "mat_compile" => self.compile(args)?,
            "mat_permutation_report" => self.permutation_report(),
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MaterialDomain, NodeOp, StaticSwitchDecl, STANDARD_OPAQUE};
    use euc_agent_surface::{Grants, Registry};

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_mat_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join(MATERIALS_DIR);
        fs::create_dir_all(&dir).unwrap();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        graph.parameters.push(ParameterDecl::float("wet", 0.0));
        graph.static_switches.push(StaticSwitchDecl {
            name: "rain".into(),
            default: false,
        });
        let wet = graph.add(NodeOp::Parameter { name: "wet".into() });
        graph.connect_output(wet, "out", "roughness");
        let material = Material::new("puddle", graph);
        fs::write(dir.join("puddle.ron"), material.to_ron().unwrap()).unwrap();
        let instance = MaterialInstance::new("brick", STANDARD_OPAQUE)
            .with("roughness_factor", ParameterValue::Float(0.8));
        fs::write(dir.join("brick.ron"), instance.to_ron().unwrap()).unwrap();
        // A child listed before its parent still loads.
        let child = MaterialInstance::new("a_brick_red", "brick").with(
            "base_color_factor",
            ParameterValue::Vec4([1.0, 0.0, 0.0, 1.0]),
        );
        fs::write(dir.join("a_brick_red.ron"), child.to_ron().unwrap()).unwrap();
        fs::write(dir.join("junk.ron"), "(nonsense").unwrap();
        root
    }

    fn registry(root: &Path, grants: Grants) -> Registry {
        let mut registry = Registry::new(grants);
        registry.register(MaterialSurface::new(root)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn list_and_get_read_the_project_files() {
        let root = project("list");
        let mut reg = registry(&root, Grants::read_only());
        let list = call(&mut reg, "mat_list", json!({})).unwrap();
        let names: Vec<&str> = list["materials"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"puddle") && names.contains(&STANDARD_OPAQUE));
        assert_eq!(list["instances"].as_array().unwrap().len(), 2);
        assert_eq!(list["errors"].as_array().unwrap().len(), 1, "{list}");
        let red = call(&mut reg, "mat_get", json!({ "name": "a_brick_red" })).unwrap();
        assert_eq!(
            red["chain"],
            json!(["a_brick_red", "brick", STANDARD_OPAQUE])
        );
        let params = red["parameters"].as_array().unwrap();
        let param = |n: &str| params.iter().find(|p| p["name"] == n).unwrap().clone();
        assert_eq!(
            param("roughness_factor")["value"].as_f64(),
            Some(0.8_f32 as f64)
        );
        assert_eq!(param("roughness_factor")["overridden"], false);
        assert_eq!(param("base_color_factor")["overridden"], true);
        assert_eq!(param("normal_map")["value"], "flat_normal");
        let puddle = call(&mut reg, "mat_get", json!({ "name": "puddle" })).unwrap();
        assert_eq!(puddle["kind"], "material");
        assert_eq!(puddle["static_switches"][0]["name"], "rain");
        assert!(call(&mut reg, "mat_get", json!({ "name": "nope" })).is_err());
    }

    #[test]
    fn writes_save_instance_files_and_need_asset_write() {
        let root = project("write");
        let mut readers = registry(&root, Grants::read_only());
        let set = json!({ "instance": "brick", "name": "roughness_factor", "value": 0.25 });
        assert!(call(&mut readers, "mat_set_parameter", set.clone()).is_err());
        let mut reg = registry(&root, Grants::all());
        let out = call(&mut reg, "mat_set_parameter", set).unwrap();
        assert_eq!(out["saved"], "content/materials/brick.ron");
        let saved = MaterialInstance::from_ron(
            &fs::read_to_string(root.join(MATERIALS_DIR).join("brick.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            saved.overrides["roughness_factor"],
            ParameterValue::Float(0.25)
        );
        // The wrong shape, an unknown parameter and a material are refused.
        for bad in [
            json!({ "instance": "brick", "name": "roughness_factor", "value": [1, 2] }),
            json!({ "instance": "brick", "name": "shine", "value": 1 }),
            json!({ "instance": STANDARD_OPAQUE, "name": "roughness_factor", "value": 1 }),
        ] {
            assert!(call(&mut reg, "mat_set_parameter", bad).is_err());
        }
        let made = call(
            &mut reg,
            "mat_create_instance",
            json!({
                "name": "glass_tint",
                "parent": "brick",
                "overrides": { "base_color_factor": [0.2, 0.4, 0.6] },
                "two_sided": true
            }),
        )
        .unwrap();
        assert_eq!(made["material"], STANDARD_OPAQUE);
        let tint = call(&mut reg, "mat_get", json!({ "name": "glass_tint" })).unwrap();
        assert_eq!(tint["two_sided"], true);
        assert!(call(
            &mut reg,
            "mat_create_instance",
            json!({ "name": "glass_tint", "parent": "brick" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "mat_create_instance",
            json!({ "name": "../escape", "parent": "brick" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "mat_create_instance",
            json!({ "name": "switched", "parent": "brick", "static_switches": { "snow": true } })
        )
        .is_err());
        assert!(!root.join(MATERIALS_DIR).join("switched.ron").exists());
    }

    #[test]
    fn compile_reports_errors_by_node_and_pin() {
        let root = project("compile");
        let mut reg = registry(&root, Grants::read_only());
        let good = call(&mut reg, "mat_compile", json!({ "material": "puddle" })).unwrap();
        assert_eq!(good["ok"], true);
        assert_eq!(good["permutations"].as_array().unwrap().len(), 2);
        let one = call(
            &mut reg,
            "mat_compile",
            json!({ "material": "puddle", "switches": { "rain": true } }),
        )
        .unwrap();
        assert_eq!(one["permutations"][0]["switches"]["rain"], true);
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        let constant = graph.add(NodeOp::Constant { value: vec![0.5] });
        let normalize = graph.add(NodeOp::Normalize);
        graph.connect(constant, "out", normalize, "x");
        graph.connect_output(normalize, "out", "roughness");
        let bad = call(
            &mut reg,
            "mat_compile",
            json!({ "graph": serde_json::to_value(&graph).unwrap() }),
        )
        .unwrap();
        assert_eq!(bad["ok"], false);
        let diagnostic = &bad["permutations"][0]["diagnostics"][0];
        assert_eq!(diagnostic["node"], normalize.0);
        assert_eq!(diagnostic["pin"], "x");
        let ron = call(
            &mut reg,
            "mat_compile",
            json!({ "graph_ron": graph.to_ron().unwrap() }),
        )
        .unwrap();
        assert_eq!(ron["ok"], false);
        assert!(call(&mut reg, "mat_compile", json!({})).is_err());
    }

    #[test]
    fn the_report_counts_every_material() {
        let root = project("report");
        let mut reg = registry(&root, Grants::read_only());
        let report = call(&mut reg, "mat_permutation_report", json!({})).unwrap();
        let rows = report["materials"].as_array().unwrap();
        let puddle = rows.iter().find(|r| r["material"] == "puddle").unwrap();
        assert_eq!(puddle["count"], 4);
        assert_eq!(puddle["over_budget"], false);
        assert_eq!(report["max_permutations"], 16);
        assert_eq!(report["surface_budget"], 4096);
        assert!(report["pipelines"].as_u64().unwrap() > 0, "{report}");
        assert!(report["error"].is_null());
    }
}
