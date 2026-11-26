//! Tile data as maps store it: CSV, base64, and base64 compressed with zlib, gzip or zstd.
//! Every decode knows how many bytes it should give and refuses more, so a small file cannot
//! ask for a large allocation.

/// Decodes base64 (the standard alphabet, padding optional, whitespace ignored).
pub(crate) fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut padding = 0usize;
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err(format!("{:?} is not base64", char::from(b))),
        };
        if padding > 0 {
            return Err("base64 data after its padding".into());
        }
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits >= 6 || padding > 2 {
        return Err("base64 data of a length no bytes give".into());
    }
    Ok(out)
}

/// How tile data bytes are compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compression {
    None,
    Zlib,
    Gzip,
    Zstd,
}

impl Compression {
    pub fn parse(name: Option<&str>) -> Result<Self, String> {
        match name.unwrap_or("") {
            "" => Ok(Self::None),
            "zlib" => Ok(Self::Zlib),
            "gzip" => Ok(Self::Gzip),
            "zstd" => Ok(Self::Zstd),
            other => Err(format!("compression {other:?} is not one Tiled writes")),
        }
    }
}

/// Decompresses `bytes` into exactly `expected` bytes.
pub(crate) fn decompress(
    bytes: Vec<u8>,
    compression: Compression,
    expected: usize,
) -> Result<Vec<u8>, String> {
    let out = match compression {
        Compression::None => bytes,
        Compression::Zlib => {
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes, expected)
                .map_err(|e| format!("zlib data: {:?}", e.status))?
        }
        Compression::Gzip => gunzip(&bytes, expected)?,
        Compression::Zstd => {
            let size = euc_compress::zstd_frame_content_size(&bytes)
                .map_err(|e| format!("zstd data: {e}"))?;
            if size != expected as u64 {
                return Err(format!("zstd data holds {size} bytes, not {expected}"));
            }
            let mut out = vec![0; expected];
            euc_compress::BlockDecoder::new()
                .and_then(|mut d| d.decompress_zstd(&bytes, &mut out, None))
                .map_err(|e| format!("zstd data: {e}"))?;
            out
        }
    };
    if out.len() != expected {
        return Err(format!(
            "tile data holds {} bytes, not the {expected} its layer needs",
            out.len()
        ));
    }
    Ok(out)
}

/// A gzip member (RFC 1952): the header, raw deflate, then the CRC-32 and length.
fn gunzip(bytes: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let bad = |m: &str| Err(format!("gzip data: {m}"));
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        return bad("not a gzip member");
    }
    let flags = bytes[3];
    if flags & 0xe0 != 0 {
        return bad("reserved flags set");
    }
    let mut at = 10usize;
    if flags & 4 != 0 {
        let extra = bytes.get(at..at + 2).ok_or("gzip data: truncated")?;
        at += 2 + usize::from(u16::from_le_bytes([extra[0], extra[1]]));
    }
    for flag in [8u8, 16] {
        if flags & flag != 0 {
            let end = bytes
                .get(at..)
                .and_then(|rest| rest.iter().position(|&b| b == 0))
                .ok_or("gzip data: unterminated name or comment")?;
            at += end + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    if at + 8 > bytes.len() {
        return bad("truncated");
    }
    let body = &bytes[at..bytes.len() - 8];
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, limit)
        .map_err(|e| format!("gzip data: {:?}", e.status))?;
    let tail = &bytes[bytes.len() - 8..];
    let crc = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
    let size = u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]);
    if crc32(&out) != crc || size != out.len() as u32 {
        return bad("checksum or length does not match");
    }
    Ok(out)
}

/// CRC-32 (IEEE), bit by bit: tile data is small and this runs once per layer.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Little-endian u32s, as Tiled stores gids in binary data.
pub(crate) fn gids_le(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

/// Comma-separated gids; `expected` of them.
pub(crate) fn csv(text: &str, expected: usize) -> Result<Vec<u32>, String> {
    let mut out = Vec::with_capacity(expected.min(1 << 20));
    for field in text.split(',') {
        let field = field.trim();
        if field.is_empty() && out.len() == expected {
            continue; // a trailing comma
        }
        if out.len() == expected {
            return Err(format!("CSV data holds more than {expected} cells"));
        }
        out.push(
            field
                .parse::<u32>()
                .map_err(|_| format!("{field:?} in CSV data is not a tile"))?,
        );
    }
    if out.len() != expected {
        return Err(format!(
            "CSV data holds {} cells, not {expected}",
            out.len()
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_with_and_without_padding() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64(" aGVs\nbG8h ").unwrap(), b"hello!");
        assert!(base64("a").is_err());
        assert!(base64("aG=Vs").is_err());
        assert!(base64("a*").is_err());
    }

    #[test]
    fn crc32_matches_the_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn csv_counts_cells() {
        assert_eq!(csv("1,2,\n3,", 3).unwrap(), [1, 2, 3]);
        assert!(csv("1,2", 3).is_err());
        assert!(csv("1,2,3,4", 3).is_err());
        assert!(csv("1,x,3", 3).is_err());
    }
}
