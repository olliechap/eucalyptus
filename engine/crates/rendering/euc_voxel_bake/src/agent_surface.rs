//! The `voxel_*` tools (VOX-10): inspect a bake file or a baked field, preview a baked field as
//! an image, bake a bake file through the cook's step runner, and try an edit list on a baked
//! field to see the chunks it would dirty.
//!
//! Paths are relative to the project root and cannot leave it; a bake file's images are content
//! paths under `content` (the `content` argument, `content` by default), as the cook reads them.
//! `voxel_bake` fills the project's derived-data cache, so the next cook of the bake file is a
//! cache hit, and writes no project file: the cook's source generator writes the baked file and
//! records its provenance. `voxel_edit` changes nothing on disk.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::{encode_png, Cooker};
use euc_voxel::{
    decode_edits, quad_count, BakedVoxels, ChunkCoord, EditOp, EditShape, VoxelEdit, EDITS_MAGIC,
};
use serde_json::{json, Map, Value};

use crate::{VoxelBakeSpec, VoxelBaker, BAKED_EXTENSION, BAKE_EXTENSION};

/// The largest file a tool reads: 256 MiB, past any baked field the atlas side allows.
pub const MAX_VOXEL_FILE_BYTES: u64 = 256 << 20;
/// The most edits `voxel_edit` takes, as a JSON list or as an `MVED` list in hex.
pub const MAX_JSON_EDITS: usize = 1024;
/// The largest image `voxel_preview` returns: 4 MiB of RGBA texels (1024 by 1024), the asset
/// preview's PNG cap. A larger view is refused before it is built; preview one `chunk`, or a
/// coarser `level`, instead.
pub const MAX_PREVIEW_BYTES: u64 = 4 << 20;
/// The most chunks a `voxel_edit` result lists by coordinate.
const MAX_LISTED_CHUNKS: usize = 256;

/// Voxel tools over the project at `root`.
pub struct VoxelSurface {
    root: PathBuf,
    preview_bytes: u64,
}

impl VoxelSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            preview_bytes: MAX_PREVIEW_BYTES,
        }
    }

    /// Lowers the preview cap below [`MAX_PREVIEW_BYTES`] (never raises it): for an agent with a
    /// small context, and for tests of the cap.
    pub fn with_preview_budget(mut self, bytes: u64) -> Self {
        self.preview_bytes = bytes.min(MAX_PREVIEW_BYTES);
        self
    }

    /// `relative` under the root, refusing `..`, absolute paths and links out of the root.
    fn resolve(&self, relative: &str, pointer: &str) -> Result<PathBuf, ToolError> {
        let lexical_ok = Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if relative.is_empty() || !lexical_ok {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(relative);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Bake files end in `.voxbake.ron`; a cook writes the baked field (`.voxbaked`) beside its bake file.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        Ok(real)
    }

    /// `relative`'s bytes, through [`Self::resolve`] and [`read_regular`]: inside the root, a
    /// regular file, and at most [`MAX_VOXEL_FILE_BYTES`].
    fn read(&self, relative: &str, pointer: &str) -> Result<Vec<u8>, ToolError> {
        let real = self.resolve(relative, pointer)?;
        read_regular(&real, relative).map_err(|refusal| match refusal {
            Refusal::NotRegular => ToolError::invalid(pointer, "the path is not a regular file"),
            Refusal::Failed(message) => ToolError::failed(message),
        })
    }

    /// Whether `relative` is a regular file inside the root, by its real path: a link out of the
    /// root, a FIFO or a device is not.
    fn is_regular_file(&self, relative: &str) -> bool {
        self.resolve(relative, "/path")
            .is_ok_and(|real| fs::symlink_metadata(real).is_ok_and(|m| m.file_type().is_file()))
    }

    fn spec(&self, path: &str) -> Result<VoxelBakeSpec, ToolError> {
        let bytes = self.read(path, "/path")?;
        let text = String::from_utf8(bytes)
            .map_err(|_| ToolError::invalid("/path", "the bake file is not UTF-8"))?;
        VoxelBakeSpec::from_ron(&text).map_err(|e| ToolError::failed(format!("{path}: {e}")))
    }

    fn baked(&self, path: &str) -> Result<BakedVoxels, ToolError> {
        if !is_baked(path) {
            return Err(ToolError::invalid(
                "/path",
                format!("a baked field ends in `.{BAKED_EXTENSION}`"),
            ));
        }
        let bytes = self.read(path, "/path")?;
        BakedVoxels::decode(&bytes).map_err(|e| ToolError::failed(format!("{path}: {e}")))
    }

    fn content(&self, args: Args<'_>) -> Result<PathBuf, ToolError> {
        let content = self.resolve(args.str("content").unwrap_or("content"), "/content")?;
        if !content.is_dir() {
            return Err(ToolError::invalid("/content", "not a folder"));
        }
        Ok(content)
    }

    fn inspect(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("path")?;
        if is_bake_file(path) {
            let spec = self.spec(path)?;
            let baked_path = spec.baked_path(path);
            let baked = self.is_regular_file(&baked_path);
            return Ok(json!({
                "path": path,
                "kind": "bake_file",
                "spec": spec_json(&spec),
                "inputs": spec.inputs(),
                "baked_path": baked_path,
                "baked": baked,
            }));
        }
        let field = self.baked(path)?;
        let mut out = json!({ "path": path, "kind": "baked_field" });
        if let (Value::Object(head), Value::Object(rest)) = (&mut out, baked_json(&field)) {
            head.extend(rest);
        }
        Ok(out)
    }

    fn preview(&self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let path = args.required_str("path")?;
        let field = self.baked(path)?;
        let view = args.str("view").unwrap_or("colour");
        let level = args.u64("level").unwrap_or(0);
        if level > u64::from(field.lod_levels) {
            return Err(ToolError::invalid(
                "/level",
                format!("this field has levels 0 to {}", field.lod_levels),
            ));
        }
        let chunk = match args.get("chunk") {
            Some(value) => Some(chunk_arg(value, "/chunk")?),
            None => None,
        };
        let w = field.field.width();
        let h = field.field.height();
        let mut rect = [0, 0, w, h];
        if let Some(c) = chunk {
            let size = field.chunk_size;
            let (x, y) = (c.x.saturating_mul(size), c.y.saturating_mul(size));
            if x >= w || y >= h {
                let counts = [w.div_ceil(size), h.div_ceil(size)];
                return Err(ToolError::invalid(
                    "/chunk",
                    format!("this field has {} by {} chunks", counts[0], counts[1]),
                ));
            }
            rect = [x, y, size.min(w - x), size.min(h - y)];
        }
        // The atlas rectangle (colour) or field rectangle (height) the image shows.
        let source = match view {
            "colour" if level == 0 => {
                let [fx, fy, _, _] = field.atlas.rects[0];
                let [x, y, rw, rh] = rect;
                [fx + x, fy + y, rw, rh]
            }
            "colour" => {
                if chunk.is_some() {
                    return Err(ToolError::invalid(
                        "/chunk",
                        "a coarse level is previewed whole; leave out `chunk`, or use level 0",
                    ));
                }
                field.atlas.rects[level as usize]
            }
            "height" => {
                if level != 0 {
                    return Err(ToolError::invalid(
                        "/level",
                        "the height view shows the field's own columns: use level 0",
                    ));
                }
                rect
            }
            _ => return Err(ToolError::invalid("/view", "use `colour` or `height`")),
        };
        let [_, _, width, height] = source;
        // Refused before the texels are gathered, so a whole large field is never built.
        let raw = u64::from(width) * u64::from(height) * 4;
        if raw > self.preview_bytes {
            return Err(self.too_large(width, height));
        }
        let rgba = match view {
            "height" => height_rgba(&field, source),
            _ => field.atlas.texels(source),
        };
        let png = encode_png(width, height, &rgba).map_err(|e| ToolError::failed(e.to_string()))?;
        if png.len() as u64 > self.preview_bytes {
            return Err(self.too_large(width, height));
        }
        Ok(ToolOutput::new(json!({
            "path": path,
            "view": view,
            "level": level,
            "chunk": chunk.map(|c| [c.x, c.y]),
            "width": width,
            "height": height,
        }))
        .with_image(Image::png(png)))
    }

    fn too_large(&self, width: u32, height: u32) -> ToolError {
        ToolError::failed(format!(
            "a {width} by {height} preview is larger than {} bytes; preview one `chunk` [x, y], or a coarser `level`",
            self.preview_bytes
        ))
    }

    fn bake(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("path")?;
        if !is_bake_file(path) {
            return Err(ToolError::invalid(
                "/path",
                format!("a bake file ends in `.{BAKE_EXTENSION}`"),
            ));
        }
        let spec = self.spec(path)?;
        let content = self.content(args)?;
        let cooker =
            Cooker::new(&self.root, &content).map_err(|e| ToolError::failed(e.to_string()))?;
        let runner = cooker.step_runner();
        let read = |p: &str| -> Result<Vec<u8>, String> {
            let relative = Path::new(p);
            let inside = relative
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
            if !inside {
                return Err(format!("{p}: a content path without `..`"));
            }
            let full = content.join(relative);
            let real = full.canonicalize().map_err(|e| format!("{p}: {e}"))?;
            if !real.starts_with(&content) {
                return Err(format!("{p}: the path leaves the content folder"));
            }
            read_regular(&real, p).map_err(|refusal| match refusal {
                Refusal::NotRegular => format!("{p}: not a regular file"),
                Refusal::Failed(message) => message,
            })
        };
        let baked = VoxelBaker::new(&runner)
            .bake(&spec, &read)
            .map_err(|e| ToolError::failed(format!("{path}: {e}")))?;
        let field = BakedVoxels::decode(&baked.bytes)
            .map_err(|e| ToolError::failed(format!("{path}: the baked bytes: {e}")))?;
        let baked_path = spec.baked_path(path);
        // Through the checked read: a link out of the root, a FIFO, a device or an oversized
        // file reads as missing, so nothing outside the project is compared or blocked on.
        let on_disk = self.read(&baked_path, "/path").ok();
        Ok(json!({
            "path": path,
            "baked_path": baked_path,
            "bytes": baked.bytes.len(),
            "key": baked.key.to_hex(),
            "cache_hit": baked.cache_hit,
            "warnings": baked.warnings,
            "baked_on_disk": match on_disk {
                None => "missing",
                Some(bytes) if bytes.len() == baked.bytes.len() && bytes == baked.bytes => "same",
                Some(_) => "stale",
            },
            "field": baked_json(&field),
        }))
    }

    fn edit(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("path")?;
        let edits = edits_arg(args)?;
        let field = self.baked(path)?;
        let mut chunks = field
            .chunks()
            .map_err(|e| ToolError::failed(format!("{path}: {e}")))?;
        let receipt = chunks.apply_all(&edits);
        let dirty: Vec<ChunkCoord> = chunks.chunks().filter(|c| chunks.is_dirty(*c)).collect();
        let listed: Vec<[u32; 2]> = dirty
            .iter()
            .take(MAX_LISTED_CHUNKS)
            .map(|c| [c.x, c.y])
            .collect();
        Ok(json!({
            "path": path,
            "edits": edits.len(),
            "changed_pixels": receipt.changed,
            "dirtied": dirty.len(),
            "chunks": listed,
            "chunks_truncated": dirty.len() > MAX_LISTED_CHUNKS,
            "written": false,
        }))
    }
}

/// Why [`read_regular`] read nothing.
enum Refusal {
    /// A FIFO, device, socket or folder: reading it could block, or never end.
    NotRegular,
    /// The file could not be opened or read, or is larger than [`MAX_VOXEL_FILE_BYTES`].
    Failed(String),
}

/// The bytes of `real`, a canonical path (no links left in it), if it is a regular file of at
/// most [`MAX_VOXEL_FILE_BYTES`]. The type and size are checked on the opened handle, so the
/// check and the read are of the same file even if the path is swapped between them (VOX-15).
/// On unix the open neither follows a link (`O_NOFOLLOW`) nor waits for a FIFO's writer
/// (`O_NONBLOCK`), so a FIFO is opened without blocking and refused by the handle check.
fn read_regular(real: &Path, label: &str) -> Result<Vec<u8>, Refusal> {
    let failed = |e: std::io::Error| Refusal::Failed(format!("{label}: {e}"));
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(real) {
        Ok(file) => file,
        // A link where the canonical path had none: it was swapped after the path resolved.
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(Refusal::NotRegular),
        Err(e) => return Err(failed(e)),
    };
    let meta = file.metadata().map_err(failed)?;
    if !meta.file_type().is_file() {
        return Err(Refusal::NotRegular);
    }
    if meta.len() > MAX_VOXEL_FILE_BYTES {
        return Err(Refusal::Failed(format!(
            "{label} is larger than {MAX_VOXEL_FILE_BYTES} bytes"
        )));
    }
    let mut bytes = Vec::new();
    // Still bounded: the file may grow after the check.
    file.take(MAX_VOXEL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_VOXEL_FILE_BYTES {
        return Err(Refusal::Failed(format!(
            "{label} is larger than {MAX_VOXEL_FILE_BYTES} bytes"
        )));
    }
    Ok(bytes)
}

fn is_bake_file(path: &str) -> bool {
    path.ends_with(&format!(".{BAKE_EXTENSION}"))
}

fn is_baked(path: &str) -> bool {
    path.ends_with(&format!(".{BAKED_EXTENSION}"))
}

fn spec_json(spec: &VoxelBakeSpec) -> Value {
    serde_json::to_value(spec).unwrap_or(Value::Null)
}

/// A baked field's sizes: the field, its chunks, its levels with their quads, vertices and
/// errors, and its atlas.
fn baked_json(field: &BakedVoxels) -> Value {
    let w = field.field.width();
    let h = field.field.height();
    let size = field.chunk_size;
    let mut columns = 0u64;
    let mut tallest = 0u16;
    for y in 0..h {
        for x in 0..w {
            if let Some(height) = field.field.get(i64::from(x), i64::from(y)) {
                columns += 1;
                tallest = tallest.max(height);
            }
        }
    }
    let levels: Vec<Value> = (0..=field.lod_levels as usize)
        .map(|level| {
            let (mut quads, mut vertices, mut chunks, mut error) = (0usize, 0usize, 0usize, 0f32);
            for c in &field.chunks {
                if let Some(mesh) = c.meshes.get(level) {
                    quads += quad_count(mesh);
                    vertices += mesh.positions.len();
                    chunks += 1;
                    error = error.max(c.errors.get(level).copied().unwrap_or(0.0));
                }
            }
            json!({
                "level": level,
                "chunks": chunks,
                "quads": quads,
                "vertices": vertices,
                "max_error_m": error,
            })
        })
        .collect();
    let images: Vec<Value> = field
        .atlas
        .rects
        .iter()
        .map(|r| json!({ "x": r[0], "y": r[1], "width": r[2], "height": r[3] }))
        .collect();
    json!({
        "width": w,
        "height": h,
        "columns": columns,
        "holes": u64::from(w) * u64::from(h) - columns,
        "tallest_steps": tallest,
        "params": {
            "voxel_size": field.params.voxel_size,
            "step": field.params.step,
            "bottom": field.params.bottom,
            "merge_faces": field.params.merge_faces,
        },
        "chunk_size": size,
        "chunks": [w.div_ceil(size), h.div_ceil(size)],
        "lod_levels": field.lod_levels,
        "levels": levels,
        "atlas": { "width": field.atlas.width, "height": field.atlas.height, "images": images },
    })
}

/// The columns of `rect` as grey by height (the tallest in the field white), holes clear.
fn height_rgba(field: &BakedVoxels, rect: [u32; 4]) -> Vec<u8> {
    let (w, h) = (field.field.width(), field.field.height());
    let mut tallest = 1u16;
    for y in 0..h {
        for x in 0..w {
            if let Some(height) = field.field.get(i64::from(x), i64::from(y)) {
                tallest = tallest.max(height);
            }
        }
    }
    let [rx, ry, rw, rh] = rect;
    let mut out = Vec::with_capacity(rw as usize * rh as usize * 4);
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            match field.field.get(i64::from(x), i64::from(y)) {
                Some(height) => {
                    let grey = (u32::from(height) * 255 / u32::from(tallest)) as u8;
                    out.extend_from_slice(&[grey, grey, grey, 255]);
                }
                None => out.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    out
}

fn chunk_arg(value: &Value, pointer: &str) -> Result<ChunkCoord, ToolError> {
    let pair = value
        .as_array()
        .filter(|a| a.len() == 2)
        .and_then(|a| Some([a[0].as_u64()?, a[1].as_u64()?]))
        .ok_or_else(|| ToolError::invalid(pointer, "expected [x, y], two whole numbers"))?;
    let x = u32::try_from(pair[0]).map_err(|_| ToolError::invalid(pointer, "x is too large"))?;
    let y = u32::try_from(pair[1]).map_err(|_| ToolError::invalid(pointer, "y is too large"))?;
    Ok(ChunkCoord::new(x, y))
}

/// The edits of `voxel_edit`: `mved`, an `MVED` list in hex, or `edits`, a JSON list.
fn edits_arg(args: Args<'_>) -> Result<Vec<VoxelEdit>, ToolError> {
    match (args.str("mved"), args.get("edits")) {
        (Some(_), Some(_)) => Err(ToolError::invalid(
            "/mved",
            "give `mved` or `edits`, not both",
        )),
        (Some(hex), None) => {
            let bytes = unhex(hex).ok_or_else(|| {
                ToolError::invalid("/mved", "expected an even number of hex digits")
            })?;
            let edits =
                decode_edits(&bytes).map_err(|e| ToolError::invalid("/mved", e.to_string()))?;
            if edits.is_empty() || edits.len() > MAX_JSON_EDITS {
                return Err(ToolError::invalid(
                    "/mved",
                    format!("{} edits; expected 1 to {MAX_JSON_EDITS}", edits.len()),
                ));
            }
            Ok(edits)
        }
        (None, Some(value)) => {
            let list = value
                .as_array()
                .ok_or_else(|| ToolError::invalid("/edits", "expected a list of edits"))?;
            if list.is_empty() || list.len() > MAX_JSON_EDITS {
                return Err(ToolError::invalid(
                    "/edits",
                    format!("expected 1 to {MAX_JSON_EDITS} edits"),
                ));
            }
            list.iter()
                .enumerate()
                .map(|(i, e)| edit_json(e, &format!("/edits/{i}")))
                .collect()
        }
        (None, None) => Err(ToolError::invalid(
            "/edits",
            format!(
                "give `edits`, a JSON list, or `mved`, an {} edit list in hex",
                String::from_utf8_lossy(&EDITS_MAGIC)
            ),
        )),
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    pointer: &str,
) -> Result<&'a Value, ToolError> {
    object
        .get(key)
        .ok_or_else(|| ToolError::invalid(pointer, format!("missing `{key}`")))
}

fn u32_of(value: &Value, pointer: &str) -> Result<u32, ToolError> {
    value
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ToolError::invalid(pointer, "expected a whole number up to 4294967295"))
}

fn u32s<const N: usize>(value: &Value, pointer: &str) -> Result<[u32; N], ToolError> {
    let list = value
        .as_array()
        .filter(|a| a.len() == N)
        .ok_or_else(|| ToolError::invalid(pointer, format!("expected {N} whole numbers")))?;
    let mut out = [0; N];
    for (i, v) in list.iter().enumerate() {
        out[i] = u32_of(v, &format!("{pointer}/{i}"))?;
    }
    Ok(out)
}

fn rgba(value: &Value, pointer: &str) -> Result<[u8; 4], ToolError> {
    let wide = u32s::<4>(value, pointer)?;
    let mut out = [0; 4];
    for (i, v) in wide.iter().enumerate() {
        out[i] = u8::try_from(*v)
            .map_err(|_| ToolError::invalid(format!("{pointer}/{i}"), "expected 0 to 255"))?;
    }
    Ok(out)
}

/// One edit as JSON: `{"pixel": [x, y]}`, `{"rect": [x, y, w, h]}` or `{"disc": [x, y],
/// "radius": r}` for the shape, and one of `"set": height or null`, `"raise": steps`,
/// `"paint": [r, g, b, a]` or `"blend": [r, g, b, a]` for the op.
fn edit_json(value: &Value, pointer: &str) -> Result<VoxelEdit, ToolError> {
    let object = value
        .as_object()
        .ok_or_else(|| ToolError::invalid(pointer, "expected an object"))?;
    let at = |key: &str| format!("{pointer}/{key}");
    let shapes: Vec<&str> = ["pixel", "rect", "disc"]
        .into_iter()
        .filter(|k| object.contains_key(*k))
        .collect();
    let shape = match shapes.as_slice() {
        ["pixel"] => {
            let [x, y] = u32s::<2>(field(object, "pixel", pointer)?, &at("pixel"))?;
            EditShape::Pixel { x, y }
        }
        ["rect"] => EditShape::Rect {
            rect: u32s::<4>(field(object, "rect", pointer)?, &at("rect"))?,
        },
        ["disc"] => EditShape::Disc {
            centre: u32s::<2>(field(object, "disc", pointer)?, &at("disc"))?,
            radius: u32_of(field(object, "radius", pointer)?, &at("radius"))?,
        },
        _ => {
            return Err(ToolError::invalid(
                pointer,
                "name one shape: `pixel`, `rect` or `disc`",
            ))
        }
    };
    let ops: Vec<&str> = ["set", "raise", "paint", "blend"]
        .into_iter()
        .filter(|k| object.contains_key(*k))
        .collect();
    let op = match ops.as_slice() {
        ["set"] => {
            let v = field(object, "set", pointer)?;
            if v.is_null() {
                EditOp::Set(None)
            } else {
                let h = v
                    .as_u64()
                    .and_then(|h| u16::try_from(h).ok())
                    .ok_or_else(|| {
                        ToolError::invalid(at("set"), "expected 0 to 65535, or null for a hole")
                    })?;
                EditOp::Set(Some(h))
            }
        }
        ["raise"] => {
            let v = field(object, "raise", pointer)?
                .as_i64()
                .and_then(|v| i16::try_from(v).ok())
                .ok_or_else(|| ToolError::invalid(at("raise"), "expected -32768 to 32767"))?;
            EditOp::Raise(v)
        }
        ["paint"] => EditOp::Paint(rgba(field(object, "paint", pointer)?, &at("paint"))?),
        ["blend"] => EditOp::Blend(rgba(field(object, "blend", pointer)?, &at("blend"))?),
        _ => {
            return Err(ToolError::invalid(
                pointer,
                "name one op: `set`, `raise`, `paint` or `blend`",
            ))
        }
    };
    Ok(VoxelEdit { shape, op })
}

fn path_schema(what: &str) -> Value {
    json!({ "type": "string", "description": what })
}

impl AgentSurface for VoxelSurface {
    fn namespace(&self) -> &'static str {
        "voxel"
    }

    fn summary(&self) -> &'static str {
        "Voxel fields: inspect bake files and baked fields, preview a baked field, bake through the cook, try edits."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let content = json!({ "type": "string", "description": "The content folder the bake's images are under, relative to the project root. Default `content`." });
        vec![
            ToolDesc::new(
                "voxel_inspect",
                "Inspect a voxel bake file or baked field",
                "For a bake file (`.voxbake.ron`): its settings with defaults filled in, the images it reads, and whether its baked field is beside it. For a baked field (`.voxbaked`): its size, columns and holes, voxel size and step, chunk size and count, each LOD level's chunks, quads, vertices and largest error, and its atlas's images. Paths are relative to the project root.",
                Permission::AssetRead,
            )
            .example("A bake file", json!({ "path": "content/maps/island.voxbake.ron" }))
            .example("A baked field", json!({ "path": "content/maps/island.voxbaked" }))
            .input(json!({
                "type": "object",
                "properties": { "path": path_schema("A `.voxbake.ron` or `.voxbaked` file, relative to the project root.") },
                "required": ["path"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "voxel_preview",
                "Preview a baked voxel field",
                "A PNG of a baked field (`.voxbaked`), seen from above. `view` `colour` (default) is the field's texels at level 0, or a coarse LOD level's averaged image at `level` 1 or more (whole field only); `height` is each column's height as grey (the tallest white) with holes clear. `chunk` [x, y] crops level 0 to one chunk. A view larger than 4 MiB of texels (1024 by 1024) is refused: preview a chunk or a coarser level.",
                Permission::Capture,
            )
            .example("The whole field", json!({ "path": "content/maps/island.voxbaked" }))
            .example("One chunk's heights", json!({ "path": "content/maps/island.voxbaked", "view": "height", "chunk": [1, 0] }))
            .input(json!({
                "type": "object",
                "properties": {
                    "path": path_schema("A `.voxbaked` file, relative to the project root."),
                    "view": { "type": "string", "enum": ["colour", "height"] },
                    "level": { "type": "integer", "minimum": 0 },
                    "chunk": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "minItems": 2, "maxItems": 2 }
                },
                "required": ["path"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "voxel_bake",
                "Bake a voxel bake file through the cook",
                "Bakes a `.voxbake.ron` on the cook's step runner (the `euc.voxel.bake` step), into the project's derived-data cache, and reports the baked field as voxel_inspect does, the step's key, whether it was a cache hit, and whether the baked file beside the bake file is missing, the same or stale. It writes no project file: the next cook writes the baked file, from the cache, with its provenance.",
                Permission::AssetWrite,
            )
            .example("Bake one file", json!({ "path": "content/maps/island.voxbake.ron" }))
            .input(json!({
                "type": "object",
                "properties": {
                    "path": path_schema("A `.voxbake.ron` file, relative to the project root."),
                    "content": content
                },
                "required": ["path"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "voxel_edit",
                "Try an edit list on a baked voxel field",
                "Applies edits to a baked field (`.voxbaked`) in memory and reports the pixels they changed and the chunks they dirtied (the chunks a game would rebuild). Nothing is written. Give `edits`, a JSON list where each edit names one shape (`pixel` [x, y], `rect` [x, y, w, h], or `disc` [x, y] with `radius`) and one op (`set` a height or null for a hole, `raise` by signed steps, `paint` or `blend` [r, g, b, a]), or `mved`, an MVED edit list as hex, as a game's `encode_edits` writes it. Either list holds 1 to 1024 edits.",
                Permission::AssetRead,
            )
            .example(
                "Raise a rectangle",
                json!({ "path": "content/maps/island.voxbaked", "edits": [{ "rect": [0, 0, 8, 8], "raise": 2 }] }),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "path": path_schema("A `.voxbaked` file, relative to the project root."),
                    "edits": { "type": "array", "minItems": 1, "maxItems": MAX_JSON_EDITS, "items": { "type": "object" } },
                    "mved": { "type": "string", "description": "An MVED edit list as hex, of at most 1024 edits." }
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
            "voxel_inspect" => self.inspect(args).map(ToolOutput::new),
            "voxel_preview" => self.preview(args),
            "voxel_bake" => self.bake(args).map(ToolOutput::new),
            "voxel_edit" => self.edit(args).map(ToolOutput::new),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("euc_voxel_bake_read")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// VOX-15: the checks are of the opened handle. A FIFO opens without blocking and is
    /// refused; a folder and a link at the path are refused; a regular file reads.
    #[test]
    fn the_handle_check_refuses_what_is_not_a_regular_file() {
        let dir = scratch("handle");
        let file = dir.join("a.voxbaked");
        fs::write(&file, b"bytes").unwrap();
        assert!(matches!(read_regular(&file, "a"), Ok(b) if b == b"bytes"));

        let fifo = dir.join("f.voxbaked");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(matches!(read_regular(&fifo, "f"), Err(Refusal::NotRegular)));

        let folder = dir.join("d.voxbaked");
        fs::create_dir(&folder).unwrap();
        assert!(matches!(
            read_regular(&folder, "d"),
            Err(Refusal::NotRegular)
        ));

        // As if the path were swapped for a link after it resolved.
        let link = dir.join("l.voxbaked");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(matches!(read_regular(&link, "l"), Err(Refusal::NotRegular)));
        let _ = fs::remove_dir_all(&dir);
    }
}
