//! Virtual textures (REND-04, REND-40; moved here by APIPE-43): the layout of a texture cut into
//! pages, and the cooked file, `MVTX` version 2 (version 1 was RGBA8 only). The asset pipeline
//! cooks it (`euc_asset_pipeline::cook_virtual_texture`) and the renderer's VT runtime streams it
//! (`euc_renderer_vt`, which re-exports this module at its old paths).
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

use crate::etc::{eac11_decode_block, eac11_to_u8, eac_decode_block, etc2_rgb_decode_block};
use crate::{bc4_decode_block, bc6h_decode_block, bc7_decode_block};

/// What is wrong with a virtual texture's layout or cooked bytes. `euc_renderer_vt` turns it
/// into its `VtError` of the same name and message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VtFormatError {
    #[error("virtual texture layout: {0}")]
    Layout(String),
    #[error("cooked virtual texture: {0}")]
    Format(String),
}

/// Texels of border around every page, taken from its neighbours, so bilinear filtering inside
/// a page never reads another page's slot.
pub const VT_BORDER: u32 = 4;

/// The most mips a virtual texture has: feedback packs the mip in 4 bits.
pub const VT_MAX_MIPS: u8 = 15;

/// The most pages a mip has along a side: feedback packs each page coordinate in 14 bits.
pub const VT_MAX_PAGES_PER_SIDE: u32 = 1 << 14;

/// The size and paging of a virtual texture. Width and height are powers of two and the larger
/// is at least a page. Mip `m` is `max(1, side >> m)` texels a side; its pages are that size
/// divided by the page size, rounded up. The top mip is the first that fits in one page along
/// both sides, so mip `m` has `max(1, pages(0) >> m)` pages a side, which is the indirection
/// texture's own mip chain.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct VtLayout {
    pub width: u32,
    pub height: u32,
    pub page_texels: u32,
    pub border: u32,
}

impl VtLayout {
    pub fn new(
        width: u32,
        height: u32,
        page_texels: u32,
        border: u32,
    ) -> Result<Self, VtFormatError> {
        let bad = |why: String| Err(VtFormatError::Layout(why));
        if !width.is_power_of_two() || !height.is_power_of_two() {
            return bad(format!(
                "{width}x{height} is not a power of two on both sides"
            ));
        }
        if !page_texels.is_power_of_two() || !(16..=1024).contains(&page_texels) {
            return bad(format!(
                "a page of {page_texels} texels (a power of two from 16 to 1024)"
            ));
        }
        if border == 0 || border * 2 >= page_texels {
            return bad(format!("a border of {border} texels on {page_texels}"));
        }
        if width.max(height) < page_texels {
            return bad(format!(
                "{width}x{height} is smaller than one page of {page_texels}"
            ));
        }
        let layout = Self {
            width,
            height,
            page_texels,
            border,
        };
        let (px, py) = layout.pages(0);
        if px > VT_MAX_PAGES_PER_SIDE || py > VT_MAX_PAGES_PER_SIDE {
            return bad(format!(
                "{px}x{py} pages; at most {VT_MAX_PAGES_PER_SIDE} a side"
            ));
        }
        if layout.mips_unchecked() > u32::from(VT_MAX_MIPS) {
            return bad(format!(
                "{} mips; at most {VT_MAX_MIPS}",
                layout.mips_unchecked()
            ));
        }
        Ok(layout)
    }

    fn mips_unchecked(&self) -> u32 {
        let side = self.width.max(self.height) / self.page_texels;
        side.trailing_zeros() + 1
    }

    /// Mips from 0 to the top mip.
    pub fn mips(&self) -> u8 {
        self.mips_unchecked() as u8
    }

    pub fn top_mip(&self) -> u8 {
        self.mips() - 1
    }

    /// Texels of mip `mip`.
    pub fn mip_size(&self, mip: u8) -> (u32, u32) {
        ((self.width >> mip).max(1), (self.height >> mip).max(1))
    }

    /// Pages of mip `mip` along each side.
    pub fn pages(&self, mip: u8) -> (u32, u32) {
        let (w, h) = self.mip_size(mip);
        (w.div_ceil(self.page_texels), h.div_ceil(self.page_texels))
    }

    /// Pages in every mip.
    pub fn page_count(&self) -> u32 {
        (0..self.mips())
            .map(|m| {
                let (x, y) = self.pages(m);
                x * y
            })
            .sum()
    }

    /// The position of a page in the cooked index: mip 0 first, rows in order.
    pub fn page_index(&self, mip: u8, x: u32, y: u32) -> Option<u32> {
        if mip >= self.mips() {
            return None;
        }
        let (px, py) = self.pages(mip);
        if x >= px || y >= py {
            return None;
        }
        let before: u32 = (0..mip)
            .map(|m| {
                let (a, b) = self.pages(m);
                a * b
            })
            .sum();
        Some(before + y * px + x)
    }

    /// Texels a page takes in the atlas: the page and its border on both sides.
    pub fn slot_texels(&self) -> u32 {
        self.page_texels + 2 * self.border
    }

    /// Bytes of one RGBA8 page with its border.
    pub fn page_bytes(&self) -> usize {
        let side = self.slot_texels() as usize;
        side * side * 4
    }
}

/// Linear light of each sRGB code, scaled to 0..=65535 and rounded. Fixed here rather than
/// computed, so no platform's `powf` changes a cooked byte.
#[rustfmt::skip]
pub const SRGB_TO_LINEAR16: [u16; 256] = [
    0, 20, 40, 60, 80, 99, 119, 139, 159, 179, 199, 219, 241, 264, 288, 313,
    340, 367, 396, 427, 458, 491, 526, 562, 599, 637, 677, 718, 761, 805, 851, 898,
    947, 997, 1048, 1101, 1156, 1212, 1270, 1330, 1391, 1453, 1517, 1583, 1651, 1720, 1790, 1863,
    1937, 2013, 2090, 2170, 2250, 2333, 2418, 2504, 2592, 2681, 2773, 2866, 2961, 3058, 3157, 3258,
    3360, 3464, 3570, 3678, 3788, 3900, 4014, 4129, 4247, 4366, 4488, 4611, 4736, 4864, 4993, 5124,
    5257, 5392, 5530, 5669, 5810, 5953, 6099, 6246, 6395, 6547, 6700, 6856, 7014, 7174, 7335, 7500,
    7666, 7834, 8004, 8177, 8352, 8528, 8708, 8889, 9072, 9258, 9445, 9635, 9828, 10022, 10219, 10417,
    10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090, 12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909,
    14146, 14387, 14629, 14874, 15122, 15371, 15623, 15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281, 20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721,
    23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325, 25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094,
    28452, 28813, 29176, 29542, 29911, 30282, 30656, 31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429, 37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891,
    41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534, 45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359,
    48850, 49344, 49841, 50341, 50844, 51349, 51858, 52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955, 61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

/// Linear light of an sRGB code, from 0 to 1: the table the sampler's CPU twin decodes with.
pub fn srgb_to_linear(code: u8) -> f32 {
    f32::from(SRGB_TO_LINEAR16[usize::from(code)]) / 65535.0
}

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
    /// ETC2 RGBA8 (EAC alpha, then ETC2 colour), linear: `web-client-etc2`'s data and masks
    /// at a byte a texel (APIPE-50c). Values from here on are append only; an older reader
    /// refuses them as an unknown format.
    Etc2Rgba8Unorm,
    /// ETC2 RGBA8, sRGB colour (APIPE-50c).
    Etc2Rgba8Srgb,
    /// EAC RG11: a normal map's X and Y at a byte a texel; samples as red, green, 0, 1
    /// (APIPE-50c).
    EacRg11Unorm,
    /// RGB9E5 (`rgb9e5ufloat`): HDR at four bytes a texel, a shared exponent, no alpha (samples
    /// as 1). Core in WebGPU, so never transcoded (APIPE-50c).
    Rgb9e5Ufloat,
}

impl VtPageFormat {
    /// Every format, in code order.
    pub const ALL: [VtPageFormat; 11] = [
        VtPageFormat::Rgba8Unorm,
        VtPageFormat::Rgba8Srgb,
        VtPageFormat::Rgba16Float,
        VtPageFormat::Bc7Unorm,
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
        VtPageFormat::Etc2Rgba8Unorm,
        VtPageFormat::Etc2Rgba8Srgb,
        VtPageFormat::EacRg11Unorm,
        VtPageFormat::Rgb9e5Ufloat,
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
            VtPageFormat::Etc2Rgba8Unorm => 7,
            VtPageFormat::Etc2Rgba8Srgb => 8,
            VtPageFormat::EacRg11Unorm => 9,
            VtPageFormat::Rgb9e5Ufloat => 10,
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
                | VtPageFormat::Etc2Rgba8Unorm
                | VtPageFormat::Etc2Rgba8Srgb
                | VtPageFormat::EacRg11Unorm
        )
    }

    /// True for the ETC2 family (ETC2 and EAC), which a device needs
    /// `texture-compression-etc2` for; the other block formats need BC.
    pub fn is_etc2(self) -> bool {
        matches!(
            self,
            VtPageFormat::Etc2Rgba8Unorm | VtPageFormat::Etc2Rgba8Srgb | VtPageFormat::EacRg11Unorm
        )
    }

    /// True for the HDR formats, whose fallback is four halves.
    pub fn is_hdr(self) -> bool {
        matches!(
            self,
            VtPageFormat::Rgba16Float | VtPageFormat::Bc6hUfloat | VtPageFormat::Rgb9e5Ufloat
        )
    }

    /// True when colour is sRGB-encoded and the sampler decodes it to linear.
    pub fn is_srgb(self) -> bool {
        matches!(
            self,
            VtPageFormat::Rgba8Srgb | VtPageFormat::Bc7Srgb | VtPageFormat::Etc2Rgba8Srgb
        )
    }

    /// The format a device without this block format's family holds its pages as:
    /// [`decode_page`]'s output. An uncompressed format, RGB9E5 included, is its own.
    pub fn uncompressed(self) -> VtPageFormat {
        match self {
            VtPageFormat::Bc7Unorm
            | VtPageFormat::Bc5Unorm
            | VtPageFormat::Etc2Rgba8Unorm
            | VtPageFormat::EacRg11Unorm => VtPageFormat::Rgba8Unorm,
            VtPageFormat::Bc7Srgb | VtPageFormat::Etc2Rgba8Srgb => VtPageFormat::Rgba8Srgb,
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
/// transcode a device without BC (or without ETC2, for the ETC2 family; APIPE-50c) runs as a
/// page lands (REND-40), with `euc_asset_format`'s decoders, which match the GPU's bit for bit
/// (EAC RG11 rounded to eight bits). BC5 and EAC RG11 decode to red, green, 0, 255, as the GPU
/// samples them; BC6H to halves with alpha 1. A block in a reserved mode decodes to zeros (black,
/// alpha 1 for BC6H), as GPUs decode it. An uncompressed page comes back as it is. Refuses a
/// page of the wrong length or a side that is not whole blocks; never panics.
pub fn decode_page(
    format: VtPageFormat,
    slot_texels: u32,
    bytes: &[u8],
) -> Result<Vec<u8>, VtFormatError> {
    let expected = format.page_bytes(slot_texels);
    if bytes.len() != expected {
        return Err(VtFormatError::Format(format!(
            "a {format:?} page of {} bytes; pages {slot_texels} a side are {expected}",
            bytes.len()
        )));
    }
    if !format.is_block() {
        return Ok(bytes.to_vec());
    }
    if !slot_texels.is_multiple_of(4) {
        return Err(VtFormatError::Format(format!(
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
            VtPageFormat::Etc2Rgba8Unorm | VtPageFormat::Etc2Rgba8Srgb => {
                let alpha = eac_decode_block(block[..8].try_into().expect("8 bytes"));
                let colour = etc2_rgb_decode_block(block[8..].try_into().expect("8 bytes"));
                for i in 0..16 {
                    let [r, g, b, _] = colour[i];
                    put(i, &[r, g, b, alpha[i]]);
                }
            }
            VtPageFormat::EacRg11Unorm => {
                let r = eac11_decode_block(block[..8].try_into().expect("8 bytes"));
                let g = eac11_decode_block(block[8..].try_into().expect("8 bytes"));
                for i in 0..16 {
                    put(i, &[eac11_to_u8(r[i]), eac11_to_u8(g[i]), 0, 255]);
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

    pub fn encode(&self, out: &mut Vec<u8>) {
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
    pub fn decode(bytes: &[u8]) -> Result<Self, VtFormatError> {
        let bad = |why: &str| Err(VtFormatError::Format(why.to_string()));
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
            return Err(VtFormatError::Format(format!(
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
        .map_err(|e| VtFormatError::Format(e.to_string()))?;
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
    pub fn prefix_len(header: &[u8]) -> Result<u64, VtFormatError> {
        VtHeader::decode(header).map(|h| h.prefix_len())
    }

    /// Reads the header and index from the start of the file (bytes past the index are
    /// ignored). Refuses every range that is not a whole page inside the file, or that
    /// overlaps the index. Never panics.
    pub fn decode(prefix: &[u8]) -> Result<Self, VtFormatError> {
        let header = VtHeader::decode(prefix)?;
        let len = header.prefix_len();
        let Some(index) = usize::try_from(len)
            .ok()
            .and_then(|len| prefix.get(Self::HEADER_BYTES..len))
        else {
            return Err(VtFormatError::Format("the index is cut short".into()));
        };
        let page = header.page_bytes() as u64;
        let mut ranges = Vec::with_capacity(index.len() / INDEX_ENTRY_BYTES as usize);
        for entry in index.as_chunks::<{ INDEX_ENTRY_BYTES as usize }>().0 {
            let offset = u64::from_le_bytes(entry[0..8].try_into().expect("8 bytes"));
            let size = u32::from_le_bytes(entry[8..12].try_into().expect("4 bytes"));
            if u64::from(size) != page {
                return Err(VtFormatError::Format(format!(
                    "a page of {size} bytes; pages are {page}"
                )));
            }
            if offset < len
                || offset
                    .checked_add(page)
                    .is_none_or(|end| end > header.total_bytes)
            {
                return Err(VtFormatError::Format(format!(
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

    pub fn from_parts(header: VtHeader, ranges: Vec<(u64, u32)>) -> Self {
        Self { header, ranges }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn mips_and_pages_follow_the_larger_side() {
        let square = VtLayout::new(1024, 1024, 128, 4).unwrap();
        assert_eq!(square.mips(), 4);
        assert_eq!(square.pages(0), (8, 8));
        assert_eq!(square.pages(3), (1, 1));
        assert_eq!(square.page_count(), 64 + 16 + 4 + 1);
        assert_eq!(square.slot_texels(), 136);

        let wide = VtLayout::new(1024, 128, 128, 4).unwrap();
        assert_eq!(wide.mips(), 4);
        assert_eq!(wide.pages(0), (8, 1));
        assert_eq!(wide.pages(1), (4, 1));
        assert_eq!(wide.mip_size(3), (128, 16));
        assert_eq!(wide.page_count(), 8 + 4 + 2 + 1);
        assert_eq!(wide.page_index(2, 1, 0), Some(13));
        assert_eq!(wide.page_index(2, 2, 0), None);
        assert_eq!(wide.page_index(4, 0, 0), None);

        let one = VtLayout::new(128, 128, 128, 4).unwrap();
        assert_eq!(one.mips(), 1);
        assert_eq!(one.page_count(), 1);
    }

    #[test]
    fn layouts_that_do_not_hold_are_refused() {
        assert!(VtLayout::new(1000, 1024, 128, 4).is_err());
        assert!(VtLayout::new(64, 64, 128, 4).is_err());
        assert!(VtLayout::new(1024, 1024, 100, 4).is_err());
        assert!(VtLayout::new(1024, 1024, 128, 0).is_err());
        assert!(VtLayout::new(1024, 1024, 16, 8).is_err());
        // 2^22 texels at 128 is 2^15 pages a side, past the 14 bits feedback keeps.
        assert!(VtLayout::new(1 << 22, 1 << 22, 128, 4).is_err());
        assert!(VtLayout::new(1 << 21, 1 << 21, 128, 4).is_ok());
    }
}

#[cfg(test)]
mod format_tests {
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
        assert_eq!(VtPageFormat::from_code(11), None);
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
