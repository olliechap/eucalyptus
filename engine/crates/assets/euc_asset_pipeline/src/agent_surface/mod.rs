//! `asset_*`: find, inspect and look at the project's assets, cook them, and read the cache
//! and the validation rules (APIPE-13), built with the `tools` feature. The host
//! (`euc_engine_mcp`) only registers it, and gives it the mesh renderer for previews
//! ([`AssetSurface::with_mesh_preview`]): the renderer sits above this crate.

use std::fs;
use std::path::{Component, Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_db::{AssetDb, AssetId, DbSettings, Trigger};
use euc_io::{DirMount, Vfs};
use serde_json::{json, Value};

use crate::{
    decode_png, decode_sound, encode_png, find_assets, mesh_bounds, AssetFormat, AssetKind,
    CookMode, CookTarget, Cooker, DerivedDataCache, PipelineSettings, SourceLoader, DDC_DIR,
};

mod asset_db;

/// RON files larger than this are summarised instead of returned whole.
const MAX_RON_VALUE: usize = 16 * 1024;
/// PNG files larger than this are not passed through as previews.
const MAX_PREVIEW_PNG: u64 = 4 * 1024 * 1024;

/// A mesh preview: an RGBA8 frame of `width` × `height` pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Draws a triangle mesh (`positions` as loaded, `indices` into them) seen from an orbit of
/// `yaw` and `pitch` radians into a `size` × `size` frame.
pub type MeshPreview =
    fn(positions: &[[f32; 3]], indices: &[u32], yaw: f32, pitch: f32, size: u32) -> PreviewFrame;

/// Asset tools over the files under the project root. Paths are relative to the root and
/// cannot leave it.
pub struct AssetSurface {
    root: PathBuf,
    vfs: Vfs,
    loader: SourceLoader,
    mesh_preview: Option<(MeshPreview, &'static str)>,
}

impl AssetSurface {
    pub fn new(root: &Path) -> Self {
        let vfs = Vfs::new();
        vfs.mount(Box::new(DirMount::new(root)), 0);
        Self {
            root: root.to_path_buf(),
            vfs,
            loader: SourceLoader::new(),
            mesh_preview: None,
        }
    }

    /// Lets `asset_preview` draw meshes with `draw`, described to callers as `renderer`.
    /// Without it, mesh previews fail and image previews still work.
    pub fn with_mesh_preview(mut self, draw: MeshPreview, renderer: &'static str) -> Self {
        self.mesh_preview = Some((draw, renderer));
        self
    }

    /// Resolves a project-relative path and refuses anything outside the root.
    pub(crate) fn resolve(&self, relative: &str) -> Result<PathBuf, ToolError> {
        let path = Path::new(relative);
        let lexical_ok = path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !lexical_ok {
            return Err(ToolError::invalid(
                "/path",
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(path);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Call asset_list to see the assets.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                "/path",
                "the path leaves the project root",
            ));
        }
        Ok(full)
    }

    fn list(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let dir = args.str("dir").unwrap_or("");
        let kind = args.str("kind");
        let limit = args.u64("limit").unwrap_or(100) as usize;
        let offset = args.u64("offset").unwrap_or(0) as usize;
        let base = if dir.is_empty() {
            self.root.clone()
        } else {
            self.resolve(dir)?
        };
        if !base.is_dir() {
            return Err(ToolError::invalid("/dir", "not a folder"));
        }
        let mut items: Vec<(String, &'static str, u64)> = find_assets(&base)
            .into_iter()
            .filter_map(|path| {
                let kind_here = AssetKind::of(&path)?.as_str();
                if kind.is_some_and(|wanted| wanted != kind_here) {
                    return None;
                }
                let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                Some((self.relative(&path), kind_here, bytes))
            })
            .collect();
        items.sort();
        let total = items.len();
        let page: Vec<Value> = items
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(path, kind, bytes)| json!({ "path": path, "kind": kind, "bytes": bytes }))
            .collect();
        let mut out = json!({ "total": total, "assets": page });
        if offset + limit < total {
            out["next_offset"] = json!(offset + limit);
        }
        Ok(out)
    }

    fn inspect(&mut self, path: &str) -> Result<Value, ToolError> {
        let full = self.resolve(path)?;
        let kind = AssetKind::of(&full).ok_or_else(|| {
            ToolError::invalid(
                "/path",
                "not an asset; supported: .png, .wav, .flac, .ogg, .mp3, .gltf, .ron",
            )
        })?;
        let bytes = fs::read(&full).map_err(|err| ToolError::failed(err.to_string()))?;
        let id = format!("{:032x}", AssetId::from_path(path).0);
        let mut out = match kind {
            AssetKind::Image => {
                let image = decode_png(&bytes).map_err(fail)?;
                json!({ "format": "png", "width": image.width, "height": image.height })
            }
            AssetKind::Audio => {
                let format = AssetFormat::of(&full).unwrap_or(AssetFormat::Wav);
                let wav = decode_sound(format, &bytes).map_err(fail)?;
                let channels = u64::from(wav.channels.max(1));
                let frames = wav.samples.len() as u64 / channels;
                let seconds = frames as f64 / f64::from(wav.sample_rate.max(1));
                json!({
                    "format": format.extension(),
                    "channels": wav.channels,
                    "sample_rate": wav.sample_rate,
                    "frames": frames,
                    "seconds": (seconds * 1000.0).round() / 1000.0
                })
            }
            AssetKind::Mesh => {
                let (_, mesh) = self.loader.load_mesh(&self.vfs, path).map_err(fail)?;
                let bounds = mesh_bounds(&mesh.positions)
                    .map(|(min, max)| json!({ "min": min, "max": max }));
                json!({
                    "format": "gltf",
                    "name": mesh.name,
                    "vertices": mesh.positions.len(),
                    "triangles": mesh.triangle_count(),
                    "bounds": bounds
                })
            }
            AssetKind::Data if AssetFormat::of(&full) == Some(AssetFormat::SpriteSheet) => {
                let valid = serde_json::from_slice::<Value>(&bytes).is_ok();
                json!({ "format": "sheet.json", "valid": valid })
            }
            AssetKind::Data => {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| ToolError::failed("RON files must be UTF-8"))?;
                match ron::from_str::<ron::Value>(text) {
                    Ok(value) if bytes.len() <= MAX_RON_VALUE => {
                        let value = serde_json::to_value(&value).unwrap_or(Value::Null);
                        json!({ "format": "ron", "valid": true, "value": value })
                    }
                    Ok(_) => {
                        json!({ "format": "ron", "valid": true, "value": "too large to return; read the file" })
                    }
                    Err(err) => {
                        json!({ "format": "ron", "valid": false, "error": err.to_string() })
                    }
                }
            }
        };
        out["path"] = json!(path);
        out["kind"] = json!(kind.as_str());
        out["bytes"] = json!(bytes.len());
        out["id"] = json!(id);
        Ok(out)
    }

    fn preview(&mut self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let path = args.required_str("path")?;
        let full = self.resolve(path)?;
        match AssetKind::of(&full) {
            Some(AssetKind::Image) => {
                let size = fs::metadata(&full).map(|meta| meta.len()).unwrap_or(0);
                if size > MAX_PREVIEW_PNG {
                    return Err(ToolError::failed(
                        "the image is larger than 4 MiB; use asset_inspect for its size",
                    ));
                }
                let bytes = fs::read(&full).map_err(|err| ToolError::failed(err.to_string()))?;
                let image = decode_png(&bytes).map_err(fail)?;
                Ok(ToolOutput::new(json!({
                    "path": path, "width": image.width, "height": image.height
                }))
                .with_image(Image::png(bytes)))
            }
            Some(AssetKind::Mesh) => {
                let size = args.u64("size").unwrap_or(384) as u32;
                let yaw = args.f64("yaw").unwrap_or(0.0) as f32;
                let pitch = args.f64("pitch").unwrap_or(0.0) as f32;
                let Some((draw, renderer)) = self.mesh_preview else {
                    return Err(ToolError::failed(
                        "this server has no mesh renderer; asset_inspect gives the mesh's bounds",
                    ));
                };
                let (_, mesh) = self.loader.load_mesh(&self.vfs, path).map_err(fail)?;
                let frame = draw(
                    &mesh.positions,
                    &mesh.indices,
                    yaw.to_radians(),
                    pitch.to_radians(),
                    size,
                );
                let png = encode_png(frame.width, frame.height, &frame.rgba).map_err(fail)?;
                Ok(ToolOutput::new(json!({
                    "path": path,
                    "width": frame.width,
                    "height": frame.height,
                    "renderer": renderer
                }))
                .with_image(Image::png(png)))
            }
            _ => Err(ToolError::invalid(
                "/path",
                "previews need a .png image or a .gltf mesh",
            )),
        }
    }

    /// The content folder a cook or check reads: `content` under the root by default.
    pub(crate) fn content(&self, args: Args<'_>) -> Result<PathBuf, ToolError> {
        let content = self.resolve(args.str("content").unwrap_or("content"))?;
        if !content.is_dir() {
            return Err(ToolError::invalid("/content", "not a folder"));
        }
        Ok(content)
    }

    fn cook(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let content = self.content(args)?;
        let target_name = args.str("target").unwrap_or("pc-client");
        let Some(target) = CookTarget::preset(target_name) else {
            return Err(ToolError::invalid(
                "/target",
                format!("use one of {}", CookTarget::PRESETS.join(", ")),
            ));
        };
        let mode = match args.str("mode").unwrap_or("development") {
            "development" => CookMode::Development,
            "playtest" => CookMode::Playtest,
            "release" => CookMode::Release,
            _ => {
                return Err(ToolError::invalid(
                    "/mode",
                    "use development, playtest or release",
                ))
            }
        };
        let cooker = Cooker::new(&self.root, &content).map_err(fail)?;
        let mut db = AssetDb::open(&content, DbSettings::default()).map_err(fail)?;
        let report = cooker.cook(&mut db, &target, mode, None).map_err(fail)?;
        let memory = cooker.memory_stats();
        let verified: Vec<Value> = report
            .sources
            .iter()
            .filter_map(|s| s.verified.map(|ok| json!({ "path": s.path, "same": ok })))
            .collect();
        Ok(json!({
            "target": report.target,
            "mode": mode.as_str(),
            "sources": report.sources.len(),
            "artifacts": report.artifacts().count(),
            "errors": report.errors(),
            "lines": report.lines(),
            "ddc": ddc_json(&report.ddc),
            "memory": {
                "cap_bytes": cooker.memory_cap(),
                "peak_bytes": memory.peak,
                "waits": memory.waits,
            },
            "verified": verified,
            "package": report.package.as_deref().map(|p| self.relative(p)),
        }))
    }

    fn cache_stats(&self) -> Result<Value, ToolError> {
        let dir = self.root.join(DDC_DIR);
        let settings = PipelineSettings::load(&self.root).map_err(fail)?;
        let max_bytes = settings.ddc_max_bytes();
        let shared = (!settings.ddc_shared_url.is_empty()).then(|| {
            // Never a password someone wrote into the address (APIPE-44).
            json!({
                "url": crate::ddc::redact_address(&settings.ddc_shared_url),
                "write": settings.ddc_shared_write,
            })
        });
        if !dir.is_dir() {
            // Opening the cache would create it; an absent cache is empty.
            return Ok(json!({
                "path": DDC_DIR,
                "exists": false,
                "entries": 0,
                "bytes": 0,
                "max_bytes": max_bytes,
                "shared": shared,
            }));
        }
        let ddc = DerivedDataCache::open(&dir, max_bytes).map_err(fail)?;
        let stats = ddc.stats();
        Ok(json!({
            "path": DDC_DIR,
            "exists": true,
            "entries": stats.entries,
            "bytes": stats.bytes,
            "max_bytes": ddc.max_bytes(),
            "shared": shared,
        }))
    }

    fn validate(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let content = self.content(args)?;
        let trigger = match args.str("trigger").unwrap_or("pre_cook") {
            "on_save" => Trigger::OnSave,
            "on_import" => Trigger::OnImport,
            "pre_cook" => Trigger::PreCook,
            "pre_ship" => Trigger::PreShip,
            _ => {
                return Err(ToolError::invalid(
                    "/trigger",
                    "use on_save, on_import, pre_cook or pre_ship",
                ))
            }
        };
        // A read tool: the read-only open writes neither a `.meta` nor the index cache.
        let db = AssetDb::open_read_only(&content, DbSettings::default()).map_err(fail)?;
        let report = db.check(trigger, None);
        let results: Vec<Value> = report
            .results
            .iter()
            .map(|r| {
                json!({
                    "asset": db.display_path(r.asset),
                    "rule": r.rule,
                    "severity": r.severity.as_str(),
                    "message": r.message,
                })
            })
            .collect();
        // What the open could not index: unreadable, orphaned or newer sidecars and
        // duplicate ids (APIPE-28).
        Ok(json!({
            "assets": db.records().count(),
            "blocks": report.blocks(),
            "results": results,
            "problems": db.problems(),
        }))
    }

    pub(crate) fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

impl AgentSurface for AssetSurface {
    fn namespace(&self) -> &'static str {
        "asset"
    }

    fn summary(&self) -> &'static str {
        "Find, inspect and preview the project's assets (PNG images, WAV audio, glTF meshes and RON data), cook them, and check them against the validation rules."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let path = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "minLength": 1, "description": "Relative to the project root, such as `engine/content/meshes/box.gltf`." }
            },
            "required": ["path"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "asset_list",
                "List assets",
                "Lists asset files (PNG, WAV, glTF, RON) under a folder, with kind and size. Skips hidden folders and build output.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"assets": {"type": "array"}, "total": {"type": "integer"}}, "required": ["assets", "total"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "dir": { "type": "string", "description": "Folder relative to the project root. Default: the whole project." },
                    "kind": { "enum": ["image", "audio", "mesh", "data"] },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 },
                    "offset": { "type": "integer", "minimum": 0, "default": 0 }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "asset_inspect",
                "Inspect an asset",
                "Decodes one asset and returns its facts: image size, audio format and length, mesh vertex and triangle counts with bounds, or RON data as JSON.",
                Permission::AssetRead,
            )
            .example("The engine's box mesh", serde_json::json!({"path": "engine/content/meshes/box.gltf"}))
            .input(path.clone()),
            ToolDesc::new(
                "asset_preview",
                "Preview an asset",
                "Returns a PNG you can look at: a glTF mesh drawn by the CPU preview renderer, or a PNG image as it is. Turn the mesh camera with yaw and pitch in degrees.",
                Permission::Capture,
            )
            .example("Preview the box mesh", serde_json::json!({"path": "engine/content/meshes/box.gltf"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "path": path["properties"]["path"],
                    "yaw": { "type": "number", "minimum": -360, "maximum": 360, "default": 0 },
                    "pitch": { "type": "number", "minimum": -60, "maximum": 60, "default": 0 },
                    "size": { "type": "integer", "minimum": 64, "maximum": 1024, "default": 384 }
                },
                "required": ["path"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "asset_cook",
                "Cook content",
                "Cooks a content folder for a target through the derived-data cache, under cook.max_memory_gb, re-cooking the cook.verify_sample_pct share uncached to check it is deterministic. Playtest and release cooks write a package. Returns the report lines, errors, cache counters and memory use.",
                Permission::AssetWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string", "default": "content", "description": "Content folder relative to the project root." },
                    "target": { "enum": CookTarget::PRESETS, "default": "pc-client" },
                    "mode": { "enum": ["development", "playtest", "release"], "default": "development" }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "asset_cache_stats",
                "Read the cook cache",
                "Returns the project's derived-data cache: its entry count and size against cook.ddc_local_max_gb. Does not create the cache.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bytes": {"type": "integer"}, "entries": {"type": "integer"}, "exists": {"type": "boolean"}, "max_bytes": {"type": "integer"}, "path": {"type": "string"}, "shared": {}}, "required": ["bytes", "entries", "exists", "max_bytes", "path", "shared"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "asset_validate",
                "Validate content",
                "Runs the validation rules for a trigger over the registered assets of a content folder (those with a .meta) and returns each result with its severity, and whether any blocks a cook.",
                Permission::AssetRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string", "default": "content", "description": "Content folder relative to the project root." },
                    "trigger": { "enum": ["on_save", "on_import", "pre_cook", "pre_ship"], "default": "pre_cook" }
                },
                "additionalProperties": false
            })),
        ]
        .into_iter()
        .chain(asset_db::tools())
        .collect()
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "asset_list" => self.list(args).map(ToolOutput::new),
            "asset_inspect" => self
                .inspect(args.required_str("path")?)
                .map(ToolOutput::new),
            "asset_preview" => self.preview(args),
            "asset_cook" => self.cook(args).map(ToolOutput::new),
            "asset_cache_stats" => self.cache_stats().map(ToolOutput::new),
            "asset_validate" => self.validate(args).map(ToolOutput::new),
            _ => match self.call_db(tool, args, ctx) {
                Some(result) => result.map(ToolOutput::new),
                None => Err(ToolError::failed(format!("`{tool}` has no handler"))),
            },
        }
    }
}

pub(crate) fn fail(err: impl std::fmt::Display) -> ToolError {
    ToolError::failed(err.to_string())
}

fn ddc_json(stats: &crate::DdcStats) -> Value {
    json!({
        "hits": stats.hits,
        "misses": stats.misses,
        "puts": stats.puts,
        "hit_rate": stats.hit_rate(),
        "entries": stats.entries,
        "bytes": stats.bytes,
        "shared_hits": stats.shared_hits,
        "shared_misses": stats.shared_misses,
        "shared_puts": stats.shared_puts,
        "shared_errors": stats.shared_errors + stats.shared_corrupt,
        "bytes_down": stats.bytes_down,
        "bytes_up": stats.bytes_up,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> AssetSurface {
        AssetSurface::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."))
    }

    fn call(surface: &mut AssetSurface, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
        surface.call(tool, Args(&args), &CallContext::new("test"))
    }

    #[test]
    fn lists_and_inspects_the_engine_box() {
        let mut surface = surface();
        let listed = call(
            &mut surface,
            "asset_list",
            json!({ "dir": "engine/content", "kind": "mesh" }),
        )
        .unwrap()
        .value;
        assert_eq!(
            listed["assets"][0]["path"],
            "engine/content/meshes/box.gltf"
        );
        let mesh = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "engine/content/meshes/box.gltf" }),
        )
        .unwrap()
        .value;
        assert_eq!(mesh["kind"], "mesh");
        assert_eq!(mesh["triangles"], 12);
        assert_eq!(mesh["bounds"]["max"], json!([1.0, 1.0, 1.0]));
    }

    #[test]
    fn previews_a_mesh_with_the_hosts_renderer() {
        fn flat(
            positions: &[[f32; 3]],
            indices: &[u32],
            yaw: f32,
            _: f32,
            size: u32,
        ) -> PreviewFrame {
            assert!(!positions.is_empty() && indices.len().is_multiple_of(3));
            assert!((yaw - 30f32.to_radians()).abs() < 1e-6);
            PreviewFrame {
                width: size,
                height: size,
                rgba: vec![200; (size * size * 4) as usize],
            }
        }
        let args = json!({ "path": "engine/content/meshes/box.gltf", "size": 96, "yaw": 30 });
        // No renderer, no mesh preview.
        assert!(call(&mut surface(), "asset_preview", args.clone()).is_err());
        let mut surface = surface().with_mesh_preview(flat, "flat");
        let out = call(&mut surface, "asset_preview", args).unwrap();
        assert_eq!(out.value["width"], 96);
        assert_eq!(out.value["renderer"], "flat");
        let png = &out.images[0];
        assert_eq!(png.mime, "image/png");
        let image = decode_png(&png.bytes).unwrap();
        assert_eq!((image.width, image.height), (96, 96));
    }

    #[test]
    fn paths_stay_inside_the_project() {
        let mut surface = surface();
        for path in ["../secrets.ron", "/etc/passwd", "engine/../../x.png"] {
            let err = call(&mut surface, "asset_inspect", json!({ "path": path })).unwrap_err();
            assert!(
                matches!(err, ToolError::InvalidInput { .. }),
                "{path}: {err}"
            );
        }
        let missing = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "nope/missing.png" }),
        );
        assert!(matches!(missing, Err(ToolError::NotFound { .. })));
        let not_asset = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "README.md" }),
        );
        assert!(matches!(not_asset, Err(ToolError::InvalidInput { .. })));
    }

    #[test]
    fn decodes_png_wav_and_ron_from_a_scratch_project() {
        let root = std::env::temp_dir().join(format!("euc_assets_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("art")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(
            root.join("art/dot.png"),
            encode_png(1, 1, &[1, 2, 3, 255]).unwrap(),
        )
        .unwrap();
        fs::write(root.join("target/skip.png"), b"x").unwrap();
        fs::write(root.join("art/tune.ron"), "(name: \"tune\", bpm: 120)").unwrap();
        fs::write(
            root.join("art/beep.wav"),
            wav_bytes(8000, &[0, 1000, -1000, 0]),
        )
        .unwrap();
        let mut surface = AssetSurface::new(&root);
        let listed = call(&mut surface, "asset_list", json!({})).unwrap().value;
        assert_eq!(listed["total"], 3, "build output is skipped: {listed}");
        let image = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "art/dot.png" }),
        )
        .unwrap();
        assert_eq!(image.value["width"], 1);
        let data = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "art/tune.ron" }),
        )
        .unwrap();
        assert_eq!(data.value["value"]["bpm"], 120);
        let audio = call(
            &mut surface,
            "asset_inspect",
            json!({ "path": "art/beep.wav" }),
        )
        .unwrap();
        assert_eq!(audio.value["frames"], 4);
        assert_eq!(audio.value["sample_rate"], 8000);
        let preview = call(
            &mut surface,
            "asset_preview",
            json!({ "path": "art/dot.png" }),
        )
        .unwrap();
        assert_eq!(preview.images.len(), 1);
        let paged = call(&mut surface, "asset_list", json!({ "limit": 1 }))
            .unwrap()
            .value;
        assert_eq!(paged["next_offset"], 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cooks_validates_and_reads_the_cache_of_a_scratch_project() {
        use euc_agent_surface::{Grants, Registry};
        let root = std::env::temp_dir().join(format!("euc_asset_cook_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("content/textures")).unwrap();
        fs::write(
            root.join("content/textures/dot.png"),
            encode_png(2, 2, &[9u8; 16]).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("content/beep.wav"),
            wav_bytes(8000, &[0, 1000, -1000, 0]),
        )
        .unwrap();
        let registry = |grants| {
            let mut registry = Registry::new(grants);
            registry.register(AssetSurface::new(&root)).unwrap();
            registry
        };
        let run = |registry: &mut Registry, tool: &str, args: Value| {
            registry
                .call(tool, &args, &CallContext::new("test"))
                .map(|out| out.value)
        };
        let mut readers = registry(Grants::only([Permission::AssetRead]));
        // No cache yet, and reading it does not make one.
        let empty = run(&mut readers, "asset_cache_stats", json!({})).unwrap();
        assert_eq!(empty["exists"], false);
        assert!(!root.join(DDC_DIR).exists());
        // Cooking needs asset write.
        assert!(run(&mut readers, "asset_cook", json!({})).is_err());
        let mut writers = registry(Grants::only([
            Permission::AssetRead,
            Permission::AssetWrite,
        ]));
        let cooked = run(&mut writers, "asset_cook", json!({})).unwrap();
        assert_eq!(cooked["sources"], 2, "{cooked}");
        assert_eq!(cooked["errors"], json!([]));
        assert!(cooked["memory"]["peak_bytes"].as_u64().unwrap() > 0);
        assert!(cooked["ddc"]["puts"].as_u64().unwrap() > 0);
        let again = run(&mut writers, "asset_cook", json!({})).unwrap();
        assert_eq!(again["ddc"]["misses"], 0, "{again}");
        let stats = run(&mut readers, "asset_cache_stats", json!({})).unwrap();
        assert_eq!(stats["exists"], true);
        assert!(stats["entries"].as_u64().unwrap() > 0);
        // The cook registered both sources; the provenance rules see them before shipping.
        let checked = run(
            &mut readers,
            "asset_validate",
            json!({ "trigger": "pre_ship" }),
        )
        .unwrap();
        assert_eq!(checked["assets"], 2, "{checked}");
        assert!(checked["results"].as_array().is_some());
        for bad in [
            ("asset_cook", json!({ "target": "console" })),
            ("asset_cook", json!({ "content": "../elsewhere" })),
            ("asset_validate", json!({ "trigger": "sometimes" })),
        ] {
            assert!(run(&mut writers, bad.0, bad.1).is_err());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_changes_nothing_in_the_project() {
        use euc_agent_surface::{Grants, Registry};
        use euc_asset_db::{types, ImporterMeta, MetaFile, CACHE_PATH};
        let root = std::env::temp_dir().join(format!("euc_asset_ro_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let content = root.join("content");
        fs::create_dir_all(&content).unwrap();
        // Two sidecars that claim one id: a writing open gives the second a new id in its
        // `.meta`, and any writing open leaves an index cache.
        let meta = MetaFile::new(
            AssetId::new_v7(),
            types::TEXTURE,
            ImporterMeta {
                name: "png".into(),
                version: 1,
                ..Default::default()
            },
        );
        for name in ["one.png", "two.png"] {
            fs::write(
                content.join(name),
                encode_png(1, 1, &[1, 2, 3, 255]).unwrap(),
            )
            .unwrap();
            meta.write(&content.join(format!("{name}.meta"))).unwrap();
        }
        // A sidecar from a newer build: not indexed, and reported.
        fs::write(
            content.join("three.png"),
            encode_png(1, 1, &[1, 2, 3, 255]).unwrap(),
        )
        .unwrap();
        fs::write(
            content.join("three.png.meta"),
            "(format: 99, id: \"0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11\", type: \"euc.texture\", importer: (name: \"png\", version: 1))",
        )
        .unwrap();
        let before = tree(&root);
        let mut readers = Registry::new(Grants::only([Permission::AssetRead]));
        readers.register(AssetSurface::new(&root)).unwrap();
        let checked = readers
            .call("asset_validate", &json!({}), &CallContext::new("test"))
            .unwrap()
            .value;
        // It saw both files, and settled their clash in memory only: both sidecars are as
        // they were, and no index cache or `.eucalyptus` folder appeared.
        assert_eq!(checked["assets"], 2, "{checked}");
        let problems = checked["problems"].to_string();
        assert!(
            problems.contains("three.png.meta") && problems.contains("newer"),
            "{checked}"
        );
        // Not a file under the project root is new, gone or touched.
        assert_eq!(tree(&root), before);
        assert!(!content.join(CACHE_PATH).exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// Every file under `root` with its size and modified time.
    fn tree(root: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        let mut out = Vec::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let meta = entry.metadata().unwrap();
                if meta.is_dir() {
                    dirs.push(entry.path());
                }
                out.push((entry.path(), meta.len(), meta.modified().unwrap()));
            }
        }
        out.sort();
        out
    }

    fn wav_bytes(rate: u32, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }
}
