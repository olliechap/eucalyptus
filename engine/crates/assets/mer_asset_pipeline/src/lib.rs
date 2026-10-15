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
}
