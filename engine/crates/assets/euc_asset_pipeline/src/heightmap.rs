//! Heightmap files for terrain import (APIPE-11): a 16-bit greyscale PNG or a little-endian
//! `u16` RAW, read into plain samples. `euc_terrain_cook::heightmap_samples` turns them into
//! source heights; this crate depends on no world crate.

use crate::AssetError;

/// The largest heightmap side, as `euc_terrain_cook::MAX_HEIGHTMAP_SIDE`: 128 leaf cells of
/// 129 samples (`128 · 128 + 1`). The samples are about 0.5 GiB at this size.
pub const MAX_HEIGHTMAP_SIDE: u32 = 16_385;

/// A heightmap's samples, row by row, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heightmap {
    pub width: u32,
    pub height: u32,
    pub samples: Vec<u16>,
}

fn refuse(reason: impl std::fmt::Display) -> AssetError {
    AssetError::Format(format!("heightmap: {reason}"))
}

fn check_side(width: u64, height: u64) -> Result<(), AssetError> {
    let max = u64::from(MAX_HEIGHTMAP_SIDE);
    if width < 2 || height < 2 || width > max || height > max {
        return Err(refuse(format!(
            "{width}x{height} is not 2 to {MAX_HEIGHTMAP_SIDE} samples a side"
        )));
    }
    Ok(())
}

/// Reads a heightmap. A file that starts with PNG's signature is a PNG, which must be 16-bit
/// greyscale (8-bit makes terraces, so it is refused with a note to export 16-bit; colour,
/// alpha and palette PNGs are refused at any depth); it needs the `import` feature. Anything
/// else is RAW: little-endian `u16`, `raw_size` (width, height) samples, or with no size given
/// a square whose byte count is exactly `2 · n²`. Each side is 2 to [`MAX_HEIGHTMAP_SIDE`],
/// checked from the header or the byte count before anything is allocated.
pub fn decode_heightmap(
    bytes: &[u8],
    raw_size: Option<(u32, u32)>,
) -> Result<Heightmap, AssetError> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png16(bytes);
    }
    if !bytes.len().is_multiple_of(2) {
        return Err(refuse(format!(
            "a RAW of {} bytes is not whole 16-bit samples",
            bytes.len()
        )));
    }
    let count = bytes.len() as u64 / 2;
    let (width, height) = match raw_size {
        Some((w, h)) => {
            check_side(u64::from(w), u64::from(h))?;
            if u64::from(w) * u64::from(h) != count {
                return Err(refuse(format!(
                    "a {w}x{h} RAW is {} bytes, not {}",
                    u64::from(w) * u64::from(h) * 2,
                    bytes.len()
                )));
            }
            (w, h)
        }
        None => {
            let side = count.isqrt();
            if side * side != count {
                return Err(refuse(format!(
                    "a RAW of {} bytes is not square; give its width and height",
                    bytes.len()
                )));
            }
            check_side(side, side)?;
            (side as u32, side as u32)
        }
    };
    let samples = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect();
    Ok(Heightmap {
        width,
        height,
        samples,
    })
}

#[cfg(not(import))]
fn decode_png16(_bytes: &[u8]) -> Result<Heightmap, AssetError> {
    Err(crate::import_off("heightmap png"))
}

#[cfg(import)]
fn decode_png16(bytes: &[u8]) -> Result<Heightmap, AssetError> {
    use image::{ColorType, ImageDecoder};
    use std::io::Cursor;
    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(refuse)?;
    let (width, height) = decoder.dimensions();
    check_side(u64::from(width), u64::from(height))?;
    match decoder.color_type() {
        ColorType::L16 => {}
        ColorType::L8 => {
            return Err(refuse(
                "an 8-bit PNG has 256 levels, which make terraces; export it as 16-bit greyscale",
            ))
        }
        other => {
            return Err(refuse(format!(
                "a {other:?} PNG; a heightmap is a 16-bit greyscale PNG"
            )))
        }
    }
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(refuse)?;
    let samples = match &mut image {
        image::DynamicImage::ImageLuma16(luma) => std::mem::take(luma).into_raw(),
        _ => return Err(refuse("the PNG did not decode as 16-bit greyscale")),
    };
    Ok(Heightmap {
        width,
        height,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(samples: &[u16]) -> Vec<u8> {
        samples.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn raw_reads_little_endian_with_or_without_a_size() {
        let samples: Vec<u16> = (0..6).map(|i| 0x0102 * i + 0x8001).collect();
        let map = decode_heightmap(&raw(&samples), Some((3, 2))).unwrap();
        assert_eq!((map.width, map.height), (3, 2));
        assert_eq!(map.samples, samples);
        assert_eq!(
            decode_heightmap(&[0x34, 0x12, 0, 0, 0, 0, 0xff, 0xff], None).unwrap(),
            Heightmap {
                width: 2,
                height: 2,
                samples: vec![0x1234, 0, 0, 0xffff],
            }
        );
    }

    #[test]
    fn bad_raws_are_refused() {
        let err = |bytes: &[u8], size| decode_heightmap(bytes, size).unwrap_err().to_string();
        assert!(err(&[0; 9], None).contains("not whole 16-bit samples"));
        assert!(err(&[0; 12], Some((3, 3))).contains("a 3x3 RAW is 18 bytes, not 12"));
        assert!(err(&[0; 12], None).contains("not square; give its width and height"));
        assert!(err(&[0; 12], Some((0, 6))).contains("0x6 is not 2 to 16385"));
        assert!(err(&[0; 2], None).contains("1x1 is not 2 to 16385"));
        assert!(err(&[], Some((16_386, 2))).contains("16386x2"));
    }

    #[cfg(not(import))]
    #[test]
    fn a_png_needs_the_importers() {
        let err = decode_heightmap(b"\x89PNG\r\n\x1a\n", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("`import` feature"), "{err}");
    }

    #[cfg(import)]
    fn png(width: u32, height: u32, color: image::ExtendedColorType, data: &[u8]) -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(data, width, height, color)
            .unwrap();
        bytes
    }

    #[cfg(import)]
    #[test]
    fn a_16_bit_grey_png_reads_exactly() {
        // `write_image` takes 16-bit samples in native order.
        let samples: Vec<u16> = (0..12).map(|i| i * 5000 + 17).collect();
        let data: Vec<u8> = samples.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let bytes = png(4, 3, image::ExtendedColorType::L16, &data);
        let map = decode_heightmap(&bytes, None).unwrap();
        assert_eq!((map.width, map.height), (4, 3));
        assert_eq!(map.samples, samples, "row by row, top row first");
        // A size given for a RAW does not apply to a PNG.
        assert_eq!(decode_heightmap(&bytes, Some((9, 9))).unwrap(), map);
    }

    #[cfg(import)]
    #[test]
    fn other_pngs_are_refused_with_their_reason() {
        use image::ExtendedColorType as C;
        let err = |bytes: Vec<u8>| decode_heightmap(&bytes, None).unwrap_err().to_string();
        let e = err(png(2, 2, C::L8, &[0; 4]));
        assert!(
            e.contains("8-bit PNG has 256 levels") && e.contains("16-bit"),
            "{e}"
        );
        let e = err(png(2, 2, C::Rgb16, &[0; 24]));
        assert!(e.contains("Rgb16 PNG"), "{e}");
        let e = err(png(2, 2, C::La16, &[0; 16]));
        assert!(e.contains("La16 PNG"), "{e}");
        let e = err(png(2, 2, C::Rgba8, &[0; 16]));
        assert!(e.contains("Rgba8 PNG"), "{e}");
        // A palette PNG, which `image` cannot write: an indexed 1x1 PNG by hand.
        let e = err(indexed_png());
        assert!(
            e.contains("PNG; a heightmap is a 16-bit greyscale PNG"),
            "{e}"
        );
    }

    /// A 2x2 PNG with colour type 3 (palette), built chunk by chunk.
    #[cfg(import)]
    fn indexed_png() -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 3, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"PLTE", &[0, 0, 0]);
        // Two rows of filter byte 0 and two index-0 pixels, stored (uncompressed) in zlib.
        let raw = [0u8, 0, 0, 0, 0, 0];
        let mut z = vec![
            0x78,
            0x01,
            0x01,
            raw.len() as u8,
            0,
            !(raw.len() as u8),
            0xff,
        ];
        z.extend_from_slice(&raw);
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw {
            a = (a + u32::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        z.extend_from_slice(&((b << 16) | a).to_be_bytes());
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[cfg(import)]
    #[test]
    fn an_oversized_png_header_is_refused_before_decoding() {
        // A real 2x2 16-bit PNG whose header claims 16386 wide: refused from the header.
        let mut bytes = png(2, 2, image::ExtendedColorType::L16, &[0; 8]);
        bytes[16..20].copy_from_slice(&16_386u32.to_be_bytes());
        // Fix the IHDR CRC so the decoder reads the header.
        let crc = {
            let mut crc = !0u32;
            for &b in &bytes[12..29] {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        };
        bytes[29..33].copy_from_slice(&crc.to_be_bytes());
        let e = decode_heightmap(&bytes, None).unwrap_err().to_string();
        assert!(e.contains("16386x2 is not 2 to 16385"), "{e}");
    }
}
