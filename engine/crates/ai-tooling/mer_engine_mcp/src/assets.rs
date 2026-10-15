//! `asset_*`: find, inspect and look at the project's assets.

use std::fs;
use std::path::{Component, Path, PathBuf};

use mer_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use mer_asset_db::AssetId;
use mer_asset_pipeline::{decode_png, decode_wav, encode_png, mesh_bounds, SourceLoader};
use mer_io::{DirMount, Vfs};
use mer_math::Vec3;
use mer_renderer::{draw_mesh, MeshCamera, MeshLight};
use serde_json::{json, Value};

/// Folders that never hold project assets.
const SKIPPED_DIRS: [&str; 3] = ["target", "node_modules", "build"];
/// A walk stops after this many entries, so a huge tree cannot stall a call.
const MAX_WALK: usize = 50_000;
/// RON files larger than this are summarised instead of returned whole.
const MAX_RON_VALUE: usize = 16 * 1024;
/// PNG files larger than this are not passed through as previews.
const MAX_PREVIEW_PNG: u64 = 4 * 1024 * 1024;

/// Asset tools over the files under the project root. Paths are relative to the root and
/// cannot leave it.
pub struct AssetSurface {
    root: PathBuf,
    vfs: Vfs,
    loader: SourceLoader,
}

impl AssetSurface {
    pub fn new(root: &Path) -> Self {
        let vfs = Vfs::new();
        vfs.mount(Box::new(DirMount::new(root)), 0);
        Self {
            root: root.to_path_buf(),
            vfs,
            loader: SourceLoader::new(),
        }
    }

    /// Resolves a project-relative path and refuses anything outside the root.
    fn resolve(&self, relative: &str) -> Result<PathBuf, ToolError> {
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
        let mut found = Vec::new();
        walk(&base, &mut found, &mut 0);
        let mut items: Vec<(String, &'static str, u64)> = found
            .into_iter()
            .filter_map(|path| {
                let kind_here = kind_of(&path)?;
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
        let kind = kind_of(&full).ok_or_else(|| {
            ToolError::invalid("/path", "not an asset; supported: .png, .wav, .gltf, .ron")
        })?;
        let bytes = fs::read(&full).map_err(|err| ToolError::failed(err.to_string()))?;
        let id = format!("{:032x}", AssetId::from_path(path).0);
        let mut out = match kind {
            "image" => {
                let image = decode_png(&bytes).map_err(fail)?;
                json!({ "format": "png", "width": image.width, "height": image.height })
            }
            "audio" => {
                let wav = decode_wav(&bytes).map_err(fail)?;
                let channels = u64::from(wav.channels.max(1));
                let frames = wav.samples.len() as u64 / channels;
                let seconds = frames as f64 / f64::from(wav.sample_rate.max(1));
                json!({
                    "format": "wav",
                    "channels": wav.channels,
                    "sample_rate": wav.sample_rate,
                    "frames": frames,
                    "seconds": (seconds * 1000.0).round() / 1000.0
                })
            }
            "mesh" => {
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
            _ => {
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
        out["kind"] = json!(kind);
        out["bytes"] = json!(bytes.len());
        out["id"] = json!(id);
        Ok(out)
    }

    fn preview(&mut self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let path = args.required_str("path")?;
        let full = self.resolve(path)?;
        match kind_of(&full) {
            Some("image") => {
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
            Some("mesh") => {
                let size = args.u64("size").unwrap_or(384) as u32;
                let yaw = args.f64("yaw").unwrap_or(0.0) as f32;
                let pitch = args.f64("pitch").unwrap_or(0.0) as f32;
                let (_, mesh) = self.loader.load_mesh(&self.vfs, path).map_err(fail)?;
                let positions = fit_unit_box(&mesh.positions);
                let frame = draw_mesh(
                    &positions,
                    &mesh.indices,
                    MeshCamera::orbit(yaw.to_radians(), pitch.to_radians()),
                    MeshLight::in_front_of_unit_box(),
                    size,
                    size,
                );
                let png = encode_png(frame.width, frame.height, &frame.rgba).map_err(fail)?;
                Ok(ToolOutput::new(json!({
                    "path": path,
                    "width": frame.width,
                    "height": frame.height,
                    "renderer": "CPU preview: one point light, no materials"
                }))
                .with_image(Image::png(png)))
            }
            _ => Err(ToolError::invalid(
                "/path",
                "previews need a .png image or a .gltf mesh",
            )),
        }
    }

    fn relative(&self, path: &Path) -> String {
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
        "Find, inspect and preview the project's assets: PNG images, WAV audio, glTF meshes and RON data."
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
            .input(path.clone()),
            ToolDesc::new(
                "asset_preview",
                "Preview an asset",
                "Returns a PNG you can look at: a glTF mesh drawn by the CPU preview renderer, or a PNG image as it is. Turn the mesh camera with yaw and pitch in degrees.",
                Permission::Capture,
            )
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
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "asset_list" => self.list(args).map(ToolOutput::new),
            "asset_inspect" => self
                .inspect(args.required_str("path")?)
                .map(ToolOutput::new),
            "asset_preview" => self.preview(args),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

fn fail(err: impl std::fmt::Display) -> ToolError {
    ToolError::failed(err.to_string())
}

/// The asset kind for a file extension, or `None` for files that are not assets.
pub fn kind_of(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image"),
        "wav" => Some("audio"),
        "gltf" => Some("mesh"),
        "ron" => Some("data"),
        _ => None,
    }
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>, seen: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        *seen += 1;
        if *seen > MAX_WALK {
            return;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_ref()) {
                walk(&entry.path(), found, seen);
            }
        } else if file_type.is_file() {
            found.push(entry.path());
        }
    }
}

/// Scales and moves `positions` into the 0..1 box the preview camera looks at.
fn fit_unit_box(positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let Some((min, max)) = mesh_bounds(positions) else {
        return Vec::new();
    };
    let min = Vec3::new(min[0], min[1], min[2]);
    let max = Vec3::new(max[0], max[1], max[2]);
    let extent = max - min;
    let largest = extent.x.max(extent.y).max(extent.z).max(f32::EPSILON);
    let center = (min + max) * 0.5;
    positions
        .iter()
        .map(|p| {
            let local = (Vec3::new(p[0], p[1], p[2]) - center) * (1.0 / largest);
            [local.x + 0.5, local.y + 0.5, local.z + 0.5]
        })
        .collect()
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
    fn previews_a_mesh_as_png() {
        let mut surface = surface();
        let out = call(
            &mut surface,
            "asset_preview",
            json!({ "path": "engine/content/meshes/box.gltf", "size": 96, "yaw": 30 }),
        )
        .unwrap();
        assert_eq!(out.value["width"], 96);
        let png = &out.images[0];
        assert_eq!(png.mime, "image/png");
        let image = decode_png(&png.bytes).unwrap();
        assert_eq!((image.width, image.height), (96, 96));
        let lit = image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| **pixel != mer_renderer::MESH_CLEAR)
            .count();
        assert!(lit > 96 * 96 / 10, "the box covers part of the frame");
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
        let root = std::env::temp_dir().join(format!("mer_assets_{}", std::process::id()));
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
