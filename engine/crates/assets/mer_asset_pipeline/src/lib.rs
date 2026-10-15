//! Phase 1 slice of `mer_asset_pipeline`: load PNG, WAV, and RON directly.
//!
//! Cook, atlas packing, and hot reload are still to do. OpenUSD is not a dependency.

#![forbid(unsafe_code)]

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
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0)
            .collect(),
        (3, 32) => data
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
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
}

impl SourceLoader {
    pub fn new() -> Self {
        Self { db: AssetDb::new() }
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
    files: Vec<(std::path::PathBuf, Option<Vec<u8>>)>,
}

impl FileWatch {
    pub fn new(paths: Vec<std::path::PathBuf>) -> Self {
        Self {
            files: paths.into_iter().map(|path| (path, None)).collect(),
        }
    }

    /// The first poll records bytes and reports nothing. Later polls report paths whose bytes changed.
    pub fn poll(&mut self) -> Vec<std::path::PathBuf> {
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

#[derive(Clone, Debug)]
pub struct ImportedMesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
}

/// Reads a glTF JSON document and little-endian `VEC3` `FLOAT` positions from `bin`.
/// FBX, EXR, and block compression are not imported here.
pub fn import_gltf(json: &str, bin: &[u8]) -> Result<ImportedMesh, AssetError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| AssetError::Gltf(err.to_string()))?;
    let name = value["meshes"][0]["name"]
        .as_str()
        .unwrap_or("mesh")
        .to_string();
    let accessor = value["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .ok_or_else(|| AssetError::Gltf("missing POSITION".into()))? as usize;
    let accessors = value["accessors"]
        .as_array()
        .ok_or_else(|| AssetError::Gltf("no accessors".into()))?;
    let accessor = accessors
        .get(accessor)
        .ok_or_else(|| AssetError::Gltf("accessor".into()))?;
    if accessor["type"].as_str() != Some("VEC3") {
        return Err(AssetError::Gltf("POSITION is not VEC3".into()));
    }
    let count = accessor["count"].as_u64().unwrap_or(0) as usize;
    let view = accessor["bufferView"].as_u64().unwrap_or(0) as usize;
    let views = value["bufferViews"]
        .as_array()
        .ok_or_else(|| AssetError::Gltf("no views".into()))?;
    let offset = views
        .get(view)
        .and_then(|view| view["byteOffset"].as_u64())
        .unwrap_or(0) as usize;
    let mut positions = Vec::with_capacity(count);
    for index in 0..count {
        let at = offset + index * 12;
        let bytes = bin
            .get(at..at + 12)
            .ok_or_else(|| AssetError::Gltf("buffer short".into()))?;
        let x = f32::from_le_bytes(bytes[0..4].try_into().expect("4"));
        let y = f32::from_le_bytes(bytes[4..8].try_into().expect("4"));
        let z = f32::from_le_bytes(bytes[8..12].try_into().expect("4"));
        positions.push([x, y, z]);
    }
    Ok(ImportedMesh { name, positions })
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
    }
}
