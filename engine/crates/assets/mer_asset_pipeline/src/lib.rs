//! Import PNG, WAV, RON, and glTF meshes.
//!
//! `SourceLoader::load_mesh` is what a plugin calls to turn `meshes/box.gltf` into a mesh.
//! A later call in the same process sees the file if it changed on disk.
//! FBX, EXR, BC7/BC5, and animation compression are not imported here.
//! OpenUSD is not a dependency. Its licence is not chosen.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use mer_asset_db::{AssetDb, AssetId};
use mer_io::{IoError, Vfs};
use serde::de::DeserializeOwned;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Interleaved PCM in the range -1.0..=1.0.
#[derive(Clone, Debug, PartialEq)]
pub struct PcmWav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

#[derive(Debug, Error)]
pub enum AssetError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("png: {0}")]
    Png(String),
    #[error("wav: {0}")]
    Wav(String),
    #[error("ron: {0}")]
    Ron(String),
    #[error("gltf: {0}")]
    Gltf(String),
    #[error("atlas: {0}")]
    Atlas(String),
}

pub fn decode_png(bytes: &[u8]) -> Result<ImageRgba, AssetError> {
    let image = image::load_from_memory(bytes).map_err(|err| AssetError::Png(err.to_string()))?;
    let rgba = image.to_rgba8();
    Ok(ImageRgba {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// Encodes RGBA8 pixels as a PNG, for previews and captures.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, AssetError> {
    use image::ImageEncoder;
    let expected = (width as u64) * (height as u64) * 4;
    if rgba.len() as u64 != expected {
        return Err(AssetError::Png(format!(
            "{width}x{height} needs {expected} bytes of RGBA, got {}",
            rgba.len()
        )));
    }
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|err| AssetError::Png(err.to_string()))?;
    Ok(bytes)
}

pub fn decode_wav(bytes: &[u8]) -> Result<PcmWav, AssetError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AssetError::Wav("missing RIFF/WAVE header".into()));
    }
    let mut offset = 12usize;
    let mut format = None;
    let mut data = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - start >= 16 {
            format = Some(Fmt {
                audio_format: u16::from_le_bytes(bytes[start..start + 2].try_into().unwrap()),
                channels: u16::from_le_bytes(bytes[start + 2..start + 4].try_into().unwrap()),
                sample_rate: u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap()),
                bits: u16::from_le_bytes(bytes[start + 14..start + 16].try_into().unwrap()),
            });
        } else if id == b"data" {
            data = Some(bytes[start..end].to_vec());
        }
        offset = end + (size & 1);
    }
    let fmt = format.ok_or_else(|| AssetError::Wav("missing fmt chunk".into()))?;
    let data = data.ok_or_else(|| AssetError::Wav("missing data chunk".into()))?;
    if fmt.channels == 0 || fmt.sample_rate == 0 {
        return Err(AssetError::Wav("empty format".into()));
    }
    let samples = match (fmt.audio_format, fmt.bits) {
        (1, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| i16::from_le_bytes(*chunk) as f32 / 32768.0)
            .collect(),
        (3, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect(),
        (format, bits) => {
            return Err(AssetError::Wav(format!(
                "unsupported format {format} at {bits} bits"
            )));
        }
    };
    Ok(PcmWav {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        samples,
    })
}

pub fn decode_ron<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AssetError> {
    let text = std::str::from_utf8(bytes).map_err(|err| AssetError::Ron(err.to_string()))?;
    ron::from_str(text).map_err(|err| AssetError::Ron(err.to_string()))
}

struct Fmt {
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

/// Loads source files through a [`Vfs`] and records their [`AssetId`].
pub struct SourceLoader {
    pub db: AssetDb,
    pub cache: DerivedCache,
}

impl SourceLoader {
    pub fn new() -> Self {
        Self {
            db: AssetDb::new(),
            cache: DerivedCache::new(),
        }
    }

    pub fn load_png(&mut self, vfs: &Vfs, path: &str) -> Result<(AssetId, ImageRgba), AssetError> {
        let bytes = vfs.read(path)?;
        let image = decode_png(&bytes)?;
        Ok((self.db.assign_path(path), image))
    }

    pub fn load_wav(&mut self, vfs: &Vfs, path: &str) -> Result<(AssetId, PcmWav), AssetError> {
        let bytes = vfs.read(path)?;
        let wav = decode_wav(&bytes)?;
        Ok((self.db.assign_path(path), wav))
    }

    pub fn load_ron<T: DeserializeOwned>(
        &mut self,
        vfs: &Vfs,
        path: &str,
    ) -> Result<(AssetId, T), AssetError> {
        let bytes = vfs.read(path)?;
        let value = decode_ron(&bytes)?;
        Ok((self.db.assign_path(path), value))
    }

    /// Reads a glTF JSON document from `path` and returns its first mesh.
    ///
    /// Buffer URIs may be base64 `data:` URIs or paths relative to the glTF file.
    /// The source bytes are stored in [`DerivedCache`] under [`mer_asset_db::ContentHash`].
    /// A plugin mounts the engine content directory and calls this with `meshes/box.gltf`.
    /// Each call reads the current bytes. When that file changes on disk, the next
    /// call returns the new vertex count. The process does not restart.
    pub fn load_mesh(
        &mut self,
        vfs: &Vfs,
        path: &str,
    ) -> Result<(AssetId, ImportedMesh), AssetError> {
        let bytes = vfs.read(path)?;
        if bytes.starts_with(b"glTF") {
            return Err(AssetError::Gltf(
                "glb is outside this importer; use a .gltf JSON document".into(),
            ));
        }
        let (mesh, external_bytes, dependencies) = {
            let json =
                std::str::from_utf8(&bytes).map_err(|err| AssetError::Gltf(err.to_string()))?;
            let uris = external_buffer_uris(json)?;
            let mut external_bytes = Vec::new();
            let mut by_uri = std::collections::BTreeMap::new();
            let mut dependencies = Vec::new();
            for uri in &uris {
                let relative = join_gltf_uri(path, uri)?;
                let file = vfs.read(&relative)?;
                by_uri.insert(uri.clone(), file.clone());
                external_bytes.push(file);
                dependencies.push(relative);
            }
            let mesh = import_gltf_with(json, &[], |uri| {
                by_uri
                    .get(uri)
                    .cloned()
                    .ok_or_else(|| AssetError::Gltf(format!("missing buffer {uri}")))
            })?;
            (mesh, external_bytes, dependencies)
        };
        let id = self.db.assign_path(path);
        if !dependencies.is_empty() {
            let deps = dependencies
                .iter()
                .map(|dep| self.db.assign_path(dep))
                .collect();
            self.db.set_dependencies(id, deps);
        }
        let mut hashed = bytes;
        for extra in external_bytes {
            hashed.extend(extra);
        }
        self.cache
            .put(mer_asset_db::ContentHash::of(&hashed), mesh.to_bytes());
        Ok((id, mesh))
    }
}

/// `engine/content`, where `meshes/box.gltf` lives.
pub fn engine_content_dir() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../content");
    path.canonicalize().unwrap_or(path)
}

/// The source files this pipeline reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetKind {
    Image,
    Audio,
    Mesh,
    Data,
}

impl AssetKind {
    pub const ALL: [AssetKind; 4] = [
        AssetKind::Mesh,
        AssetKind::Image,
        AssetKind::Audio,
        AssetKind::Data,
    ];

    /// The kind for a file extension: `.png`, `.wav`, `.gltf` or `.ron`.
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" => Some(AssetKind::Image),
            "wav" => Some(AssetKind::Audio),
            "gltf" => Some(AssetKind::Mesh),
            "ron" => Some(AssetKind::Data),
            _ => None,
        }
    }

    /// The wire name: `mesh`.
    pub fn as_str(self) -> &'static str {
        match self {
            AssetKind::Image => "image",
            AssetKind::Audio => "audio",
            AssetKind::Mesh => "mesh",
            AssetKind::Data => "data",
        }
    }
}

/// Folders that never hold source assets.
const SKIPPED_DIRS: [&str; 3] = ["target", "node_modules", "build"];
/// A search stops after this many entries, so a huge tree cannot stall it.
const MAX_WALK: usize = 50_000;

/// Every asset file under `dir`, sorted. Skips hidden folders and build output.
pub fn find_assets(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(dir, &mut found, &mut 0);
    found.retain(|path| AssetKind::of(path).is_some());
    found.sort();
    found
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>, seen: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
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

impl Default for SourceLoader {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub rects: Vec<AtlasRect>,
}

/// Places each image on its own row. Padding is added on the left and top of each image.
pub fn pack_atlas(images: &[ImageRgba], padding: u32) -> Result<Atlas, AssetError> {
    if images.is_empty() {
        return Err(AssetError::Atlas("no images".into()));
    }
    let width = images.iter().map(|image| image.width).max().unwrap_or(0) + padding;
    let mut height = padding;
    let mut rects = Vec::new();
    for image in images {
        rects.push(AtlasRect {
            x: padding,
            y: height,
            w: image.width,
            h: image.height,
        });
        height += image.height + padding;
    }
    let mut rgba = vec![0u8; (width * height) as usize * 4];
    for (image, rect) in images.iter().zip(&rects) {
        for row in 0..image.height {
            let src = (row * image.width * 4) as usize;
            let dst = ((rect.y + row) * width + rect.x) as usize * 4;
            let end = src + (image.width as usize * 4);
            if end <= image.rgba.len() && dst + (image.width as usize * 4) <= rgba.len() {
                rgba[dst..dst + (image.width as usize * 4)].copy_from_slice(&image.rgba[src..end]);
            }
        }
    }
    Ok(Atlas {
        width,
        height,
        rgba,
        rects,
    })
}

#[derive(Clone, Debug)]
pub struct FileWatch {
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl FileWatch {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            files: paths.into_iter().map(|path| (path, None)).collect(),
        }
    }

    /// The first poll records bytes and reports nothing. Later polls report paths whose bytes changed.
    pub fn poll(&mut self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for (path, previous) in &mut self.files {
            let next = std::fs::read(path.as_path()).ok();
            if previous.is_some() && next != *previous {
                changed.push(path.clone());
            }
            *previous = next;
        }
        changed
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedMesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl ImportedMesh {
    pub fn triangle_count(&self) -> usize {
        if self.indices.len() >= 3 {
            self.indices.len() / 3
        } else {
            self.positions.len() / 3
        }
    }

    /// Little-endian `MSH1` blob stored in the derived cache.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::from(b"MSH1");
        write_u32(&mut out, self.name.len() as u32);
        out.extend(self.name.as_bytes());
        write_u32(&mut out, self.positions.len() as u32);
        for position in &self.positions {
            for axis in position {
                out.extend(axis.to_le_bytes());
            }
        }
        write_u32(&mut out, self.indices.len() as u32);
        for index in &self.indices {
            write_u32(&mut out, *index);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AssetError> {
        if bytes.len() < 8 || &bytes[..4] != b"MSH1" {
            return Err(AssetError::Gltf("bad mesh blob".into()));
        }
        let mut cursor = 4usize;
        let name_len = read_u32(bytes, &mut cursor)? as usize;
        let name_bytes = take(bytes, &mut cursor, name_len)?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|err| AssetError::Gltf(err.to_string()))?
            .to_string();
        let position_count = read_u32(bytes, &mut cursor)? as usize;
        let mut positions = Vec::with_capacity(position_count.min(bytes.len() / 12));
        for _ in 0..position_count {
            let raw = take(bytes, &mut cursor, 12)?;
            positions.push([
                f32::from_le_bytes(raw[0..4].try_into().expect("4")),
                f32::from_le_bytes(raw[4..8].try_into().expect("4")),
                f32::from_le_bytes(raw[8..12].try_into().expect("4")),
            ]);
        }
        let index_count = read_u32(bytes, &mut cursor)? as usize;
        let mut indices = Vec::with_capacity(index_count.min(bytes.len() / 4));
        for _ in 0..index_count {
            indices.push(read_u32(bytes, &mut cursor)?);
        }
        Ok(Self {
            name,
            positions,
            indices,
        })
    }
}

/// Reads a glTF JSON document. `bin` is buffer 0 when that buffer has no URI.
/// External URIs are rejected here; [`SourceLoader::load_mesh`] resolves them.
pub fn import_gltf(json: &str, bin: &[u8]) -> Result<ImportedMesh, AssetError> {
    import_gltf_with(json, bin, |uri| {
        Err(AssetError::Gltf(format!(
            "external buffer {uri} needs load_mesh"
        )))
    })
}

fn import_gltf_with(
    json: &str,
    fallback_bin: &[u8],
    mut read_external: impl FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<ImportedMesh, AssetError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| AssetError::Gltf(err.to_string()))?;
    let buffers = gather_buffers(&value, fallback_bin, &mut read_external)?;
    let name = value["meshes"][0]["name"]
        .as_str()
        .unwrap_or("mesh")
        .to_string();
    let primitive = &value["meshes"][0]["primitives"][0];
    let position_index = primitive["attributes"]["POSITION"]
        .as_u64()
        .ok_or_else(|| AssetError::Gltf("missing POSITION".into()))?
        as usize;
    let positions = read_vec3(&value, &buffers, position_index)?;
    let indices = match primitive["indices"].as_u64() {
        Some(index) => read_indices(&value, &buffers, index as usize)?,
        None => Vec::new(),
    };
    if indices
        .iter()
        .any(|index| *index as usize >= positions.len())
    {
        return Err(AssetError::Gltf("index past the last position".into()));
    }
    Ok(ImportedMesh {
        name,
        positions,
        indices,
    })
}

fn external_buffer_uris(json: &str) -> Result<Vec<String>, AssetError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| AssetError::Gltf(err.to_string()))?;
    let mut uris = Vec::new();
    let Some(buffers) = value["buffers"].as_array() else {
        return Ok(uris);
    };
    for buffer in buffers {
        let Some(uri) = buffer["uri"].as_str() else {
            continue;
        };
        if uri.starts_with("data:") {
            continue;
        }
        uris.push(percent_decode(uri)?);
    }
    Ok(uris)
}

fn gather_buffers(
    value: &serde_json::Value,
    fallback_bin: &[u8],
    read_external: &mut impl FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<Vec<Vec<u8>>, AssetError> {
    let Some(buffers) = value["buffers"].as_array() else {
        return Ok(vec![fallback_bin.to_vec()]);
    };
    let mut out = Vec::with_capacity(buffers.len());
    for buffer in buffers {
        let expected = buffer["byteLength"].as_u64().unwrap_or(0) as usize;
        let bytes = match buffer["uri"].as_str() {
            Some(uri) if uri.starts_with("data:") => decode_data_uri(uri)?,
            Some(uri) => read_external(&percent_decode(uri)?)?,
            None => fallback_bin.to_vec(),
        };
        if expected > 0 && bytes.len() < expected {
            return Err(AssetError::Gltf("buffer shorter than byteLength".into()));
        }
        out.push(bytes);
    }
    Ok(out)
}

fn join_gltf_uri(gltf_path: &str, uri: &str) -> Result<String, AssetError> {
    if uri.contains(':') || uri.starts_with('/') || uri.starts_with('\\') {
        return Err(AssetError::Gltf(format!("buffer uri {uri}")));
    }
    let dir = gltf_path
        .rsplit_once(['/', '\\'])
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let mut parts = Vec::new();
    if !dir.is_empty() {
        parts.extend(dir.split(['/', '\\']).filter(|part| !part.is_empty()));
    }
    for part in uri.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(AssetError::Gltf(format!("buffer escapes: {uri}")));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

fn read_vec3(
    value: &serde_json::Value,
    buffers: &[Vec<u8>],
    accessor_index: usize,
) -> Result<Vec<[f32; 3]>, AssetError> {
    let accessor = accessor(value, accessor_index)?;
    if accessor["type"].as_str() != Some("VEC3") {
        return Err(AssetError::Gltf("POSITION is not VEC3".into()));
    }
    let component = accessor["componentType"].as_u64().unwrap_or(5126);
    if component != 5126 {
        return Err(AssetError::Gltf("POSITION is not FLOAT".into()));
    }
    let (bytes, offset, count, stride) = view_span(value, buffers, accessor, 12)?;
    let mut positions = Vec::with_capacity(count.min(bytes.len() / 12));
    for index in 0..count {
        let raw = element(bytes, offset, index, stride, 12)?;
        positions.push([
            f32::from_le_bytes(raw[0..4].try_into().expect("4")),
            f32::from_le_bytes(raw[4..8].try_into().expect("4")),
            f32::from_le_bytes(raw[8..12].try_into().expect("4")),
        ]);
    }
    Ok(positions)
}

fn read_indices(
    value: &serde_json::Value,
    buffers: &[Vec<u8>],
    accessor_index: usize,
) -> Result<Vec<u32>, AssetError> {
    let accessor = accessor(value, accessor_index)?;
    if accessor["type"].as_str() != Some("SCALAR") {
        return Err(AssetError::Gltf("indices are not SCALAR".into()));
    }
    let component = accessor["componentType"].as_u64().unwrap_or(0);
    let width = match component {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => {
            return Err(AssetError::Gltf(
                "indices are not UNSIGNED_BYTE, UNSIGNED_SHORT, or UNSIGNED_INT".into(),
            ))
        }
    };
    let (bytes, offset, count, stride) = view_span(value, buffers, accessor, width)?;
    let mut indices = Vec::with_capacity(count.min(bytes.len() / width));
    for index in 0..count {
        let raw = element(bytes, offset, index, stride, width)?;
        let value = match width {
            1 => u32::from(raw[0]),
            2 => u32::from(u16::from_le_bytes(raw.try_into().expect("2"))),
            _ => u32::from_le_bytes(raw.try_into().expect("4")),
        };
        indices.push(value);
    }
    Ok(indices)
}

/// Bytes of element `index` in an accessor, with overflow-checked offsets.
fn element(
    bytes: &[u8],
    offset: usize,
    index: usize,
    stride: usize,
    width: usize,
) -> Result<&[u8], AssetError> {
    index
        .checked_mul(stride)
        .and_then(|at| at.checked_add(offset))
        .and_then(|at| Some(at..at.checked_add(width)?))
        .and_then(|range| bytes.get(range))
        .ok_or_else(|| AssetError::Gltf("buffer short".into()))
}

fn accessor(value: &serde_json::Value, index: usize) -> Result<&serde_json::Value, AssetError> {
    value["accessors"]
        .as_array()
        .ok_or_else(|| AssetError::Gltf("no accessors".into()))?
        .get(index)
        .ok_or_else(|| AssetError::Gltf("accessor".into()))
}

fn view_span<'a>(
    value: &serde_json::Value,
    buffers: &'a [Vec<u8>],
    accessor: &serde_json::Value,
    element: usize,
) -> Result<(&'a [u8], usize, usize, usize), AssetError> {
    let count = accessor["count"].as_u64().unwrap_or(0) as usize;
    let view_index = accessor["bufferView"].as_u64().unwrap_or(0) as usize;
    let views = value["bufferViews"]
        .as_array()
        .ok_or_else(|| AssetError::Gltf("no views".into()))?;
    let view = views
        .get(view_index)
        .ok_or_else(|| AssetError::Gltf("buffer view".into()))?;
    let buffer_index = view["buffer"].as_u64().unwrap_or(0) as usize;
    let buffer = buffers
        .get(buffer_index)
        .ok_or_else(|| AssetError::Gltf("buffer".into()))?;
    let view_offset = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let accessor_offset = accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = view["byteStride"]
        .as_u64()
        .map(|stride| stride as usize)
        .unwrap_or(element);
    if stride < element {
        return Err(AssetError::Gltf(
            "byteStride shorter than the element".into(),
        ));
    }
    let offset = view_offset
        .checked_add(accessor_offset)
        .ok_or_else(|| AssetError::Gltf("byteOffset overflows".into()))?;
    Ok((buffer.as_slice(), offset, count, stride))
}

fn decode_data_uri(uri: &str) -> Result<Vec<u8>, AssetError> {
    let rest = uri
        .strip_prefix("data:")
        .ok_or_else(|| AssetError::Gltf("buffer data uri".into()))?;
    let (meta, data) = rest
        .split_once(',')
        .ok_or_else(|| AssetError::Gltf("buffer data uri".into()))?;
    if !meta.split(';').any(|part| part == "base64") {
        return Err(AssetError::Gltf("buffer data uri is not base64".into()));
    }
    decode_base64(data)
}

fn decode_base64(input: &str) -> Result<Vec<u8>, AssetError> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'=' {
            break;
        }
        let b0 = value(bytes[index]).ok_or_else(|| AssetError::Gltf("base64".into()))?;
        let b1 = value(
            *bytes
                .get(index + 1)
                .ok_or_else(|| AssetError::Gltf("base64".into()))?,
        )
        .ok_or_else(|| AssetError::Gltf("base64".into()))?;
        out.push((b0 << 2) | (b1 >> 4));
        if bytes.get(index + 2).copied().unwrap_or(b'=') == b'=' {
            break;
        }
        let b2 = value(bytes[index + 2]).ok_or_else(|| AssetError::Gltf("base64".into()))?;
        out.push((b1 << 4) | (b2 >> 2));
        if bytes.get(index + 3).copied().unwrap_or(b'=') == b'=' {
            break;
        }
        let b3 = value(bytes[index + 3]).ok_or_else(|| AssetError::Gltf("base64".into()))?;
        out.push((b2 << 6) | b3);
        index += 4;
    }
    Ok(out)
}

fn percent_decode(uri: &str) -> Result<String, AssetError> {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .ok()
                .and_then(|text| u8::from_str_radix(text, 16).ok());
            if let Some(byte) = hex {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).map_err(|err| AssetError::Gltf(err.to_string()))
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, AssetError> {
    let raw = take(bytes, cursor, 4)?;
    Ok(u32::from_le_bytes(raw.try_into().expect("4")))
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], AssetError> {
    let end = cursor.saturating_add(len);
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| AssetError::Gltf("mesh blob short".into()))?;
    *cursor = end;
    Ok(slice)
}

/// Drops later positions that sit within `epsilon` of an earlier one.
pub fn weld_positions(positions: &[[f32; 3]], epsilon: f32) -> Vec<[f32; 3]> {
    let mut kept = Vec::new();
    for position in positions {
        let duplicate = kept.iter().any(|earlier: &[f32; 3]| {
            (earlier[0] - position[0]).abs() <= epsilon
                && (earlier[1] - position[1]).abs() <= epsilon
                && (earlier[2] - position[2]).abs() <= epsilon
        });
        if !duplicate {
            kept.push(*position);
        }
    }
    kept
}

pub fn mesh_bounds(positions: &[[f32; 3]]) -> Option<([f32; 3], [f32; 3])> {
    let mut positions = positions.iter();
    let first = *positions.next()?;
    let mut min = first;
    let mut max = first;
    for position in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    Some((min, max))
}

#[derive(Clone, Debug, Default)]
pub struct DerivedCache {
    entries: std::collections::BTreeMap<mer_asset_db::ContentHash, Vec<u8>>,
}

impl DerivedCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, hash: mer_asset_db::ContentHash, bytes: Vec<u8>) {
        self.entries.insert(hash, bytes);
    }

    pub fn get(&self, hash: mer_asset_db::ContentHash) -> Option<&[u8]> {
        self.entries.get(&hash).map(Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_engine_assets_by_kind() {
        assert_eq!(AssetKind::of(Path::new("a/B.GLTF")), Some(AssetKind::Mesh));
        assert_eq!(AssetKind::of(Path::new("notes.md")), None);
        let content = engine_content_dir();
        let found = find_assets(&content);
        assert!(found.iter().any(|path| path.ends_with("meshes/box.gltf")));
        assert!(found.iter().all(|path| AssetKind::of(path).is_some()));
        assert!(found.windows(2).all(|pair| pair[0] <= pair[1]), "sorted");
    }

    #[test]
    fn png_encode_round_trips() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 128];
        let png = encode_png(2, 1, &rgba).unwrap();
        let image = decode_png(&png).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.rgba, rgba);
        assert!(
            encode_png(3, 1, &rgba).is_err(),
            "size must match the pixels"
        );
    }
    use mer_io::MemoryMount;
    use serde::Deserialize;

    fn png_1x1() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 255]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn wav_one_sample() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend(36u32.to_le_bytes());
        bytes.extend(b"WAVE");
        bytes.extend(b"fmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(44100u32.to_le_bytes());
        bytes.extend((44100u32 * 2).to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(16384i16.to_le_bytes());
        bytes
    }

    #[test]
    fn loads_png_wav_and_ron_from_the_vfs() {
        let vfs = Vfs::new();
        let mount = MemoryMount::new("boot");
        mount.insert("dot.png", png_1x1());
        mount.insert("blip.wav", wav_one_sample());
        mount.insert("cfg.ron", b"(n: 4)");
        vfs.mount(Box::new(mount), 1);

        let mut loader = SourceLoader::new();
        let (png_id, image) = loader.load_png(&vfs, "dot.png").unwrap();
        assert_eq!(image.width, 1);
        assert_eq!(image.rgba, [9, 8, 7, 255]);
        assert_eq!(loader.db.lookup_path("dot.png"), Some(png_id));

        let (_, wav) = loader.load_wav(&vfs, "blip.wav").unwrap();
        assert_eq!(wav.sample_rate, 44100);
        assert_eq!(wav.channels, 1);
        assert!((wav.samples[0] - 0.5).abs() < 0.01);

        #[derive(Deserialize, PartialEq, Debug)]
        struct Cfg {
            n: i32,
        }
        let (_, cfg) = loader.load_ron::<Cfg>(&vfs, "cfg.ron").unwrap();
        assert_eq!(cfg, Cfg { n: 4 });
    }

    #[test]
    fn hostile_meshes_error_without_panicking() {
        let bin: Vec<u8> = [0f32; 3].iter().flat_map(|v| v.to_le_bytes()).collect();
        // A count far past the buffer, and an offset that overflows.
        let huge = r#"{"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"count":4000000000,"type":"VEC3"}],"bufferViews":[{"byteOffset":0}]}"#;
        assert!(import_gltf(huge, &bin).is_err());
        let overflow = r#"{"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"count":1,"type":"VEC3","byteOffset":18446744073709551615}],"bufferViews":[{"byteOffset":1}]}"#;
        assert!(import_gltf(overflow, &bin).is_err());
        // An index that points past the only position.
        let mut with_index = bin.clone();
        with_index.extend([0u8, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0]);
        let bad_index = r#"{"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"accessors":[{"bufferView":0,"count":1,"type":"VEC3"},{"bufferView":1,"count":3,"type":"SCALAR","componentType":5125}],"bufferViews":[{"byteOffset":0},{"byteOffset":12}]}"#;
        assert!(import_gltf(bad_index, &with_index).is_err());
        // A mesh blob that claims four billion positions.
        let mut blob = b"MSH1".to_vec();
        blob.extend(0u32.to_le_bytes());
        blob.extend(u32::MAX.to_le_bytes());
        assert!(ImportedMesh::from_bytes(&blob).is_err());
    }

    #[test]
    fn atlas_watch_gltf_and_cache() {
        let image = ImageRgba {
            width: 1,
            height: 1,
            rgba: vec![9, 8, 7, 255],
        };
        let atlas = pack_atlas(&[image.clone(), image], 1).unwrap();
        assert_eq!(atlas.rects.len(), 2);
        assert_eq!(atlas.rects[1].y, atlas.rects[0].y + 2);
        let dir = std::env::temp_dir().join(format!("mer-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.txt");
        std::fs::write(&path, b"one").unwrap();
        let mut watch = FileWatch::new(vec![path.clone()]);
        assert!(watch.poll().is_empty());
        std::fs::write(&path, b"two").unwrap();
        assert_eq!(watch.poll(), vec![path]);
        let _ = std::fs::remove_dir_all(&dir);
        let json = r#"{"meshes":[{"name":"box","primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"count":1,"type":"VEC3"}],"bufferViews":[{"byteOffset":0}]}"#;
        let mut bin = Vec::new();
        bin.extend(1f32.to_le_bytes());
        bin.extend(2f32.to_le_bytes());
        bin.extend(3f32.to_le_bytes());
        let mesh = import_gltf(json, &bin).unwrap();
        assert_eq!(mesh.name, "box");
        assert_eq!(mesh.positions, vec![[1.0, 2.0, 3.0]]);
        let welded = weld_positions(
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0001], [1.0, 0.0, 0.0]],
            0.001,
        );
        assert_eq!(welded.len(), 2);
        let (min, max) = mesh_bounds(&mesh.positions).unwrap();
        assert_eq!(min, [1.0, 2.0, 3.0]);
        assert_eq!(max, min);
        let mut cache = DerivedCache::new();
        let hash = mer_asset_db::ContentHash::of(b"box");
        cache.put(hash, b"cooked".to_vec());
        assert_eq!(cache.get(hash), Some(b"cooked".as_slice()));
        assert!(mesh.indices.is_empty());
    }

    #[test]
    fn plugin_loads_box_gltf_into_a_mesh() {
        let vfs = Vfs::new();
        vfs.mount(Box::new(mer_io::DirMount::new(engine_content_dir())), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(loader.db.lookup_path("meshes/box.gltf"), Some(id));
        assert_eq!(mesh.name, "box");
        assert_eq!(mesh.positions.len(), 8);
        assert_eq!(mesh.indices.len(), 36);
        assert_eq!(mesh.triangle_count(), 12);
        let (min, max) = mesh_bounds(&mesh.positions).unwrap();
        assert_eq!(min, [0.0, 0.0, 0.0]);
        assert_eq!(max, [1.0, 1.0, 1.0]);
        let source = std::fs::read(engine_content_dir().join("meshes/box.gltf")).unwrap();
        let cached = ImportedMesh::from_bytes(
            loader
                .cache
                .get(mer_asset_db::ContentHash::of(&source))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cached, mesh);
        assert!(loader.db.validate().is_empty());

        let mount = MemoryMount::new("ext");
        let mut bin = Vec::new();
        bin.extend(1f32.to_le_bytes());
        bin.extend(0f32.to_le_bytes());
        bin.extend(0f32.to_le_bytes());
        let json = r#"{"buffers":[{"uri":"box.bin","byteLength":12}],"bufferViews":[{"buffer":0,"byteLength":12}],"accessors":[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3"}],"meshes":[{"name":"ext","primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        mount.insert("meshes/ext.gltf", json.as_bytes());
        mount.insert("meshes/box.bin", bin);
        let ext = Vfs::new();
        ext.mount(Box::new(mount), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&ext, "meshes/ext.gltf").unwrap();
        assert_eq!(mesh.positions, vec![[1.0, 0.0, 0.0]]);
        assert_eq!(
            loader.db.dependencies(id),
            [loader.db.lookup_path("meshes/box.bin").unwrap()]
        );
        assert!(loader.db.validate().is_empty());

        let bad = r#"{"buffers":[{"uri":"../secret.bin","byteLength":1}],"bufferViews":[{"buffer":0}],"accessors":[{"bufferView":0,"count":1,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let mount = MemoryMount::new("bad");
        mount.insert("meshes/bad.gltf", bad.as_bytes());
        let vfs = Vfs::new();
        vfs.mount(Box::new(mount), 1);
        let err = SourceLoader::new()
            .load_mesh(&vfs, "meshes/bad.gltf")
            .unwrap_err();
        assert!(err.to_string().contains("escapes"), "{err}");
    }

    #[test]
    fn changed_box_gltf_reloads_in_the_same_process() {
        let dir = std::env::temp_dir().join(format!("mer-box-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let meshes = dir.join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        let path = meshes.join("box.gltf");
        std::fs::copy(engine_content_dir().join("meshes/box.gltf"), &path).unwrap();

        let vfs = Vfs::new();
        vfs.mount(Box::new(mer_io::DirMount::new(&dir)), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(mesh.positions.len(), 8);

        let mut watch = FileWatch::new(vec![path.clone()]);
        assert!(watch.poll().is_empty());
        let replacement = r#"{"buffers":[{"uri":"data:application/octet-stream;base64,AACAPwAAAEAAAEBAAACAQAAAoEAAAMBAAADgQAAAAEEAABBB","byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"name":"box","primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        std::fs::write(&path, replacement).unwrap();
        assert_eq!(watch.poll(), vec![path]);

        let (again, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(again, id);
        assert_eq!(mesh.positions.len(), 3);
        assert_eq!(
            mesh.positions,
            vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]]
        );
        let cached = ImportedMesh::from_bytes(
            loader
                .cache
                .get(mer_asset_db::ContentHash::of(replacement.as_bytes()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cached.positions.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
