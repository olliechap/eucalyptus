//! The cooked virtual texture, `MVTX` version 2 (REND-40; version 1 was RGBA8 only).
//!
//! ```text
//! header   44 bytes, little-endian:
//!   magic "MVTX", version u16, format u8, address u8, page_texels u16, border u8, mips u8,
//!   width u32, height u32, page_count u32, fallback [u8; 8], total_bytes u64, reserved u32 (0)
//! index    page_count × (offset u64, len u32): mip 0 first, rows in order
//! pages    each (page_texels + 2 × border)² texels in the page format, rows in order (block
//!          formats: rows of 4 × 4 blocks)
//! ```
//!
//! Offsets are from the start of the file. A reader fetches the header, learns the index's
//! length from it ([`VtIndex::prefix_len`]), fetches the index, and then any page by its range.

use euc_asset_format::{bc4_decode_block, bc6h_decode_block, bc7_decode_block};

use crate::layout::VtLayout;
use crate::VtError;

pub const VT_MAGIC: [u8; 4] = *b"MVTX";
pub const VT_VERSION: u16 = 2;
const INDEX_ENTRY_BYTES: u64 = 12;

/// How a page's texels are stored, and so the atlas they go into.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum VtPageFormat {
    /// Linear RGBA8: data, masks.
    Rgba8Unorm,
    /// sRGB colour, decoded to linear by the sampler.
    Rgba8Srgb,
    /// Linear RGBA16F (REND-40): HDR, and what a device without BC holds BC6H pages as.
    Rgba16Float,
    /// BC7, linear: data and masks at a byte a texel (REND-40).
    Bc7Unorm,
    /// BC7, sRGB colour.
    Bc7Srgb,
    /// BC5: two channels (a normal map's X and Y); samples as red, green, 0, 1.
    Bc5Unorm,
    /// BC6H, unsigned float: HDR at a byte a texel, no alpha (samples as 1).
    Bc6hUfloat,
}

impl VtPageFormat {
    /// Every format, in code order.
    pub const ALL: [VtPageFormat; 7] = [
        VtPageFormat::Rgba8Unorm,
        VtPageFormat::Rgba8Srgb,
        VtPageFormat::Rgba16Float,
        VtPageFormat::Bc7Unorm,
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
    ];

    fn code(self) -> u8 {
        match self {
            VtPageFormat::Rgba8Unorm => 0,
            VtPageFormat::Rgba8Srgb => 1,
            VtPageFormat::Rgba16Float => 2,
            VtPageFormat::Bc7Unorm => 3,
            VtPageFormat::Bc7Srgb => 4,
            VtPageFormat::Bc5Unorm => 5,
            VtPageFormat::Bc6hUfloat => 6,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        Self::ALL.get(usize::from(code)).copied()
    }

    /// True for the 4 × 4 block formats.
    pub fn is_block(self) -> bool {
        matches!(
            self,
            VtPageFormat::Bc7Unorm
                | VtPageFormat::Bc7Srgb
                | VtPageFormat::Bc5Unorm
                | VtPageFormat::Bc6hUfloat
        )
    }

    /// True for the HDR formats, whose fallback is four halves.
    pub fn is_hdr(self) -> bool {
        matches!(self, VtPageFormat::Rgba16Float | VtPageFormat::Bc6hUfloat)
    }

    /// True when colour is sRGB-encoded and the sampler decodes it to linear.
    pub fn is_srgb(self) -> bool {
        matches!(self, VtPageFormat::Rgba8Srgb | VtPageFormat::Bc7Srgb)
    }

    /// The format a device without BC holds this format's pages as: [`decode_page`]'s output.
    /// An uncompressed format is its own.
    pub fn uncompressed(self) -> VtPageFormat {
        match self {
            VtPageFormat::Bc7Unorm | VtPageFormat::Bc5Unorm => VtPageFormat::Rgba8Unorm,
            VtPageFormat::Bc7Srgb => VtPageFormat::Rgba8Srgb,
            VtPageFormat::Bc6hUfloat => VtPageFormat::Rgba16Float,
            other => other,
        }
    }

    /// Bytes a texel of an uncompressed format takes (block formats: of their uncompressed
    /// format).
    pub fn texel_bytes(self) -> usize {
        match self.uncompressed() {
            VtPageFormat::Rgba16Float => 8,
            _ => 4,
        }
    }

    /// Bytes of a `width` × `height` image: 16 a 4 × 4 block for the block formats (sides
    /// rounded up to whole blocks).
    pub fn image_bytes(self, width: u32, height: u32) -> u64 {
        if self.is_block() {
            u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4)) * 16
        } else {
            u64::from(width) * u64::from(height) * self.texel_bytes() as u64
        }
    }

    /// Bytes of a page `slot_texels` a side, border included.
    pub fn page_bytes(self, slot_texels: u32) -> usize {
        self.image_bytes(slot_texels, slot_texels) as usize
    }
}

/// A cooked page of `format`, `slot_texels` a side, as texels of `format.uncompressed()`: the
/// transcode a device without BC runs as a page lands (REND-40), with `euc_asset_format`'s
/// decoders, which match the GPU's bit for bit. BC5 decodes to red, green, 0, 255, as the GPU
/// samples it; BC6H to halves with alpha 1. A block in a reserved mode decodes to zeros (black,
/// alpha 1 for BC6H), as GPUs decode it. An uncompressed page comes back as it is. Refuses a
/// page of the wrong length or a side that is not whole blocks; never panics.
pub fn decode_page(
    format: VtPageFormat,
    slot_texels: u32,
    bytes: &[u8],
) -> Result<Vec<u8>, VtError> {
    let expected = format.page_bytes(slot_texels);
    if bytes.len() != expected {
        return Err(VtError::Format(format!(
            "a {format:?} page of {} bytes; pages {slot_texels} a side are {expected}",
            bytes.len()
        )));
    }
    if !format.is_block() {
        return Ok(bytes.to_vec());
    }
    if !slot_texels.is_multiple_of(4) {
        return Err(VtError::Format(format!(
            "a {format:?} page {slot_texels} texels a side is not whole blocks"
        )));
    }
    let side = slot_texels as usize;
    let blocks = side / 4;
    let texel = format.texel_bytes();
    let mut out = vec![0u8; side * side * texel];
    for (b, block) in bytes.as_chunks::<16>().0.iter().enumerate() {
        let (bx, by) = (b % blocks * 4, b / blocks * 4);
        let mut put = |i: usize, value: &[u8]| {
            let (x, y) = (bx + i % 4, by + i / 4);
            let at = (y * side + x) * texel;
            out[at..at + texel].copy_from_slice(value);
        };
        match format {
            VtPageFormat::Bc7Unorm | VtPageFormat::Bc7Srgb => {
                let texels = bc7_decode_block(block).unwrap_or([[0; 4]; 16]);
                for (i, t) in texels.iter().enumerate() {
                    put(i, t);
                }
            }
            VtPageFormat::Bc5Unorm => {
                let r = bc4_decode_block(block[..8].try_into().expect("8 bytes"));
                let g = bc4_decode_block(block[8..].try_into().expect("8 bytes"));
                for i in 0..16 {
                    put(i, &[r[i], g[i], 0, 255]);
                }
            }
            VtPageFormat::Bc6hUfloat => {
                let one = 0x3c00u16.to_le_bytes();
                let texels = bc6h_decode_block(block).unwrap_or([[0; 3]; 16]);
                for (i, t) in texels.iter().enumerate() {
                    let [r, g, b] = t.map(u16::to_le_bytes);
                    put(i, &[r[0], r[1], g[0], g[1], b[0], b[1], one[0], one[1]]);
                }
            }
            _ => unreachable!("only block formats reach here"),
        }
    }
    Ok(out)
}

/// What lies past a texture's edge: its edge texels, or its other side.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum VtAddress {
    #[default]
    Clamp,
    Wrap,
}

impl VtAddress {
    fn code(self) -> u8 {
        match self {
            VtAddress::Clamp => 0,
            VtAddress::Wrap => 1,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(VtAddress::Clamp),
            1 => Some(VtAddress::Wrap),
            _ => None,
        }
    }

    /// A texel coordinate past `0..size` brought back inside.
    pub fn apply(self, coord: i64, size: u32) -> u32 {
        let size = i64::from(size);
        match self {
            VtAddress::Clamp => coord.clamp(0, size - 1) as u32,
            VtAddress::Wrap => coord.rem_euclid(size) as u32,
        }
    }
}

/// A cooked virtual texture's header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VtHeader {
    pub layout: VtLayout,
    pub format: VtPageFormat,
    pub address: VtAddress,
    /// The top mip's mean: what a sample returns before any page is resident. Four bytes and
    /// four zeros for 8-bit formats (BC7 as RGBA8, BC5 as red, green, 0, 255); four halves,
    /// little-endian, for RGBA16F and BC6H.
    pub fallback: [u8; 8],
    /// The length of the whole file.
    pub total_bytes: u64,
}

impl VtHeader {
    /// Bytes of one page with its border, in the page format.
    pub fn page_bytes(&self) -> usize {
        self.format.page_bytes(self.layout.slot_texels())
    }

    /// Bytes of the header and the index together.
    pub fn prefix_len(&self) -> u64 {
        VtIndex::HEADER_BYTES as u64 + u64::from(self.layout.page_count()) * INDEX_ENTRY_BYTES
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        let l = &self.layout;
        out.extend_from_slice(&VT_MAGIC);
        out.extend_from_slice(&VT_VERSION.to_le_bytes());
        out.push(self.format.code());
        out.push(self.address.code());
        out.extend_from_slice(&(l.page_texels as u16).to_le_bytes());
        out.push(l.border as u8);
        out.push(l.mips());
        out.extend_from_slice(&l.width.to_le_bytes());
        out.extend_from_slice(&l.height.to_le_bytes());
        out.extend_from_slice(&l.page_count().to_le_bytes());
        out.extend_from_slice(&self.fallback);
        out.extend_from_slice(&self.total_bytes.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }

    /// Reads the 44-byte header. Never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, VtError> {
        let bad = |why: &str| Err(VtError::Format(why.to_string()));
        let Some(h) = bytes.get(..VtIndex::HEADER_BYTES) else {
            return bad("shorter than the 44-byte header");
        };
        if h[0..4] != VT_MAGIC {
            return bad("not an MVTX file");
        }
        let u16_at = |at: usize| u16::from_le_bytes([h[at], h[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let version = u16_at(4);
        if version != VT_VERSION {
            return Err(VtError::Format(format!(
                "version {version}; this build reads {VT_VERSION}"
            )));
        }
        let Some(format) = VtPageFormat::from_code(h[6]) else {
            return bad("unknown page format");
        };
        let Some(address) = VtAddress::from_code(h[7]) else {
            return bad("unknown address mode");
        };
        let layout = VtLayout::new(
            u32_at(12),
            u32_at(16),
            u32::from(u16_at(8)),
            u32::from(h[10]),
        )
        .map_err(|e| VtError::Format(e.to_string()))?;
        if layout.mips() != h[11] {
            return bad("the mip count does not match the size");
        }
        if layout.page_count() != u32_at(20) {
            return bad("the page count does not match the size");
        }
        if u32_at(40) != 0 {
            return bad("the reserved word is not 0");
        }
        let fallback: [u8; 8] = h[24..32].try_into().expect("8 bytes");
        if !format.is_hdr() && fallback[4..] != [0; 4] {
            return bad("an 8-bit fallback with bytes past its four");
        }
        let total_bytes = u64::from_le_bytes(h[32..40].try_into().expect("8 bytes"));
        let header = Self {
            layout,
            format,
            address,
            fallback,
            total_bytes,
        };
        let pages = u64::from(layout.page_count()) * header.page_bytes() as u64;
        if total_bytes != header.prefix_len() + pages {
            return bad("the total length does not match the pages");
        }
        Ok(header)
    }
}

/// A cooked virtual texture's header and page index: enough to read any page by its range.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VtIndex {
    pub header: VtHeader,
    ranges: Vec<(u64, u32)>,
}

impl VtIndex {
    pub const HEADER_BYTES: usize = 44;

    /// The length of the header and index, from the header alone.
    pub fn prefix_len(header: &[u8]) -> Result<u64, VtError> {
        VtHeader::decode(header).map(|h| h.prefix_len())
    }

    /// Reads the header and index from the start of the file (bytes past the index are
    /// ignored). Refuses every range that is not a whole page inside the file, or that
    /// overlaps the index. Never panics.
    pub fn decode(prefix: &[u8]) -> Result<Self, VtError> {
        let header = VtHeader::decode(prefix)?;
        let len = header.prefix_len();
        let Some(index) = usize::try_from(len)
            .ok()
            .and_then(|len| prefix.get(Self::HEADER_BYTES..len))
        else {
            return Err(VtError::Format("the index is cut short".into()));
        };
        let page = header.page_bytes() as u64;
        let mut ranges = Vec::with_capacity(index.len() / INDEX_ENTRY_BYTES as usize);
        for entry in index.as_chunks::<{ INDEX_ENTRY_BYTES as usize }>().0 {
            let offset = u64::from_le_bytes(entry[0..8].try_into().expect("8 bytes"));
            let size = u32::from_le_bytes(entry[8..12].try_into().expect("4 bytes"));
            if u64::from(size) != page {
                return Err(VtError::Format(format!(
                    "a page of {size} bytes; pages are {page}"
                )));
            }
            if offset < len
                || offset
                    .checked_add(page)
                    .is_none_or(|end| end > header.total_bytes)
            {
                return Err(VtError::Format(format!(
                    "a page at {offset} outside the file's pages"
                )));
            }
            ranges.push((offset, size));
        }
        Ok(Self { header, ranges })
    }

    /// Where a page is in the file: its offset and length.
    pub fn page_range(&self, mip: u8, x: u32, y: u32) -> Option<(u64, u32)> {
        let at = self.header.layout.page_index(mip, x, y)?;
        self.ranges.get(at as usize).copied()
    }

    /// The header and index as bytes: what [`VtIndex::decode`] reads.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.header.prefix_len() as usize);
        self.header.encode(&mut out);
        for (offset, len) in &self.ranges {
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        out
    }

    pub(crate) fn from_parts(header: VtHeader, ranges: Vec<(u64, u32)>) -> Self {
        Self { header, ranges }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: VtPageFormat) -> VtHeader {
        let layout = VtLayout::new(256, 128, 64, 4).unwrap();
        let mut fallback = [1, 2, 3, 4, 0, 0, 0, 0];
        if format.is_hdr() {
            fallback = [0x00, 0x3c, 0x00, 0x40, 0x00, 0x00, 0x00, 0x3c];
        }
        let mut h = VtHeader {
            layout,
            format,
            address: VtAddress::Wrap,
            fallback,
            total_bytes: 0,
        };
        h.total_bytes = h.prefix_len() + u64::from(layout.page_count()) * h.page_bytes() as u64;
        h
    }

    #[test]
    fn every_format_round_trips_in_the_header() {
        for format in VtPageFormat::ALL {
            let h = header(format);
            let mut bytes = Vec::new();
            h.encode(&mut bytes);
            assert_eq!(bytes.len(), VtIndex::HEADER_BYTES);
            assert_eq!(VtHeader::decode(&bytes).unwrap(), h, "{format:?}");
            assert_eq!(VtPageFormat::from_code(format.code()), Some(format));
        }
        assert_eq!(VtPageFormat::from_code(7), None);
    }

    #[test]
    fn block_pages_are_a_quarter() {
        for slot in [24, 72, 136, 264] {
            let rgba = VtPageFormat::Rgba8Unorm.page_bytes(slot);
            for format in VtPageFormat::ALL {
                let bytes = format.page_bytes(slot);
                match format {
                    f if f.is_block() => assert_eq!(bytes * 4, rgba),
                    VtPageFormat::Rgba16Float => assert_eq!(bytes, rgba * 2),
                    _ => assert_eq!(bytes, rgba),
                }
            }
        }
        assert_eq!(VtPageFormat::Bc7Srgb.page_bytes(136), 18_496);
        assert_eq!(
            VtPageFormat::Bc7Srgb.uncompressed(),
            VtPageFormat::Rgba8Srgb
        );
        assert_eq!(
            VtPageFormat::Bc5Unorm.uncompressed(),
            VtPageFormat::Rgba8Unorm
        );
        assert_eq!(
            VtPageFormat::Bc6hUfloat.uncompressed(),
            VtPageFormat::Rgba16Float
        );
        // A page of the wrong length, or not whole blocks, is refused.
        assert!(decode_page(VtPageFormat::Bc7Unorm, 24, &[0; 100]).is_err());
        assert!(decode_page(VtPageFormat::Bc7Unorm, 13, &[0; 256]).is_err());
        let zeros = decode_page(VtPageFormat::Bc6hUfloat, 24, &[0xff; 576]).unwrap();
        assert_eq!(zeros.len(), 24 * 24 * 8);
    }

    #[test]
    fn version_one_is_refused() {
        let h = header(VtPageFormat::Rgba8Srgb);
        let mut bytes = Vec::new();
        h.encode(&mut bytes);
        bytes[4] = 1;
        let e = VtHeader::decode(&bytes).unwrap_err();
        assert!(e.to_string().contains("version 1"), "{e}");
    }
}
