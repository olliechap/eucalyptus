//! The cooked virtual texture, `MVTX` version 1.
//!
//! ```text
//! header   40 bytes, little-endian:
//!   magic "MVTX", version u16, format u8, address u8, page_texels u16, border u8, mips u8,
//!   width u32, height u32, page_count u32, fallback [u8; 4], total_bytes u64, reserved u32 (0)
//! index    page_count × (offset u64, len u32): mip 0 first, rows in order
//! pages    each (page_texels + 2 × border)² RGBA8 texels, rows in order
//! ```
//!
//! Offsets are from the start of the file. A reader fetches the header, learns the index's
//! length from it ([`VtIndex::prefix_len`]), fetches the index, and then any page by its range.

use crate::layout::VtLayout;
use crate::VtError;

pub const VT_MAGIC: [u8; 4] = *b"MVTX";
pub const VT_VERSION: u16 = 1;
const INDEX_ENTRY_BYTES: u64 = 12;

/// How a page's texels are stored, and so the atlas they go into.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum VtPageFormat {
    /// Linear RGBA8: data, masks.
    Rgba8Unorm,
    /// sRGB colour, decoded to linear by the sampler.
    Rgba8Srgb,
}

impl VtPageFormat {
    fn code(self) -> u8 {
        match self {
            VtPageFormat::Rgba8Unorm => 0,
            VtPageFormat::Rgba8Srgb => 1,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(VtPageFormat::Rgba8Unorm),
            1 => Some(VtPageFormat::Rgba8Srgb),
            _ => None,
        }
    }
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
    /// The top mip's mean, in the page format: what a sample returns before any page is
    /// resident.
    pub fallback: [u8; 4],
    /// The length of the whole file.
    pub total_bytes: u64,
}

impl VtHeader {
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

    /// Reads the 40-byte header. Never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, VtError> {
        let bad = |why: &str| Err(VtError::Format(why.to_string()));
        let Some(h) = bytes.get(..VtIndex::HEADER_BYTES) else {
            return bad("shorter than the 40-byte header");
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
        if u32_at(36) != 0 {
            return bad("the reserved word is not 0");
        }
        let total_bytes = u64::from_le_bytes(h[28..36].try_into().expect("8 bytes"));
        let header = Self {
            layout,
            format,
            address,
            fallback: [h[24], h[25], h[26], h[27]],
            total_bytes,
        };
        let pages = u64::from(layout.page_count()) * layout.page_bytes() as u64;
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
    pub const HEADER_BYTES: usize = 40;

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
        let page = header.layout.page_bytes() as u64;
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
