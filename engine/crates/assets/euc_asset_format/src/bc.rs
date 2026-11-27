//! Block decoders for the formats the cook writes (BC7 and BC6H unsigned in every mode, BC4
//! and so BC5), and the palettes and bit reader the cook's encoders share with them.

use crate::FormatError;

#[doc(hidden)]
pub const BC7_WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

#[doc(hidden)]
pub fn bc7_palette(a: [u8; 4], b: [u8; 4]) -> [[u8; 4]; 16] {
    std::array::from_fn(|k| {
        let w = BC7_WEIGHTS4[k];
        std::array::from_fn(|c| {
            (((64 - w) * u32::from(a[c]) + w * u32::from(b[c]) + 32) >> 6) as u8
        })
    })
}

#[doc(hidden)]
pub struct BitReader {
    pub value: u128,
    pub at: u32,
}

impl BitReader {
    pub fn get(&mut self, n: u32) -> u32 {
        let v = ((self.value >> self.at) & ((1u128 << n) - 1)) as u32;
        self.at += n;
        v
    }
}

// --- BC7 (APIPE-14: every mode) ---
//
// A BC7 block is the mode (mode `m` is `m` zero bits and a one), the partition, rotation and
// index selector where the mode has them, the endpoints (red of every endpoint of every subset,
// then green, blue and alpha), the p-bits (one an endpoint, or one a subset where shared), the
// primary indices and, in modes 4 and 5, the secondary ones. Each subset's anchor texel stores
// one index bit fewer: its top bit is 0. Modes 0 to 3 have no alpha, which decodes as 255.
// Rotation swaps alpha with red, green or blue after decoding. The Khronos Data Format
// Specification's BC7 section and D3D11's "BC7 Format" give the same tables.

/// One BC7 mode's fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bc7Mode {
    /// Subsets (1 to 3).
    pub subsets: u8,
    pub partition_bits: u8,
    pub rotation_bits: u8,
    /// The index selector bit (mode 4): which index set colour reads.
    pub selector_bits: u8,
    /// Bits a colour channel of an endpoint, before its p-bit.
    pub color_bits: u8,
    /// Bits an alpha channel of an endpoint, before its p-bit; 0 where alpha is 255.
    pub alpha_bits: u8,
    /// One p-bit an endpoint.
    pub endpoint_pbits: bool,
    /// One p-bit a subset, shared by its two endpoints.
    pub shared_pbits: bool,
    /// Bits of a primary index.
    pub index_bits: u8,
    /// Bits of a secondary index (modes 4 and 5); 0 where there is none.
    pub index2_bits: u8,
}

/// One argument a field, in the order of the format's mode table.
#[allow(clippy::too_many_arguments)]
const fn bc7_mode(
    subsets: u8,
    partition_bits: u8,
    rotation_bits: u8,
    selector_bits: u8,
    color_bits: u8,
    alpha_bits: u8,
    endpoint_pbits: bool,
    shared_pbits: bool,
    index_bits: u8,
    index2_bits: u8,
) -> Bc7Mode {
    Bc7Mode {
        subsets,
        partition_bits,
        rotation_bits,
        selector_bits,
        color_bits,
        alpha_bits,
        endpoint_pbits,
        shared_pbits,
        index_bits,
        index2_bits,
    }
}

/// The eight BC7 modes.
pub const BC7_MODES: [Bc7Mode; 8] = [
    bc7_mode(3, 4, 0, 0, 4, 0, true, false, 3, 0),
    bc7_mode(2, 6, 0, 0, 6, 0, false, true, 3, 0),
    bc7_mode(3, 6, 0, 0, 5, 0, false, false, 2, 0),
    bc7_mode(2, 6, 0, 0, 7, 0, true, false, 2, 0),
    bc7_mode(1, 0, 2, 1, 5, 6, false, false, 2, 3),
    bc7_mode(1, 0, 2, 0, 7, 8, false, false, 2, 2),
    bc7_mode(1, 0, 0, 0, 7, 7, true, false, 4, 0),
    bc7_mode(2, 6, 0, 0, 5, 5, true, false, 2, 0),
];

/// The weights of 2-bit indices.
pub const BC7_WEIGHTS2: [u32; 4] = [0, 21, 43, 64];
/// The weights of 3-bit indices.
pub const BC7_WEIGHTS3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

/// The weights of `bits`-bit indices (2, 3 or 4).
pub fn bc7_weights(bits: u8) -> &'static [u32] {
    match bits {
        2 => &BC7_WEIGHTS2,
        3 => &BC7_WEIGHTS3,
        _ => &BC7_WEIGHTS4,
    }
}

/// `((64 - w) * a + w * b + 32) >> 6`, BC7's interpolation of one 8-bit channel.
pub fn bc7_interpolate(a: u8, b: u8, w: u32) -> u8 {
    (((64 - w) * u32::from(a) + w * u32::from(b) + 32) >> 6) as u8
}

/// The 64 two-subset partitions: bit `i` set puts texel `i` in subset 1. The first 32 are
/// BC6H's ([`BC6H_PARTITIONS`]).
pub const BC7_PARTITIONS2: [u16; 64] = [
    0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80, //
    0xc800, 0xffec, 0xfe80, 0xe800, 0xffe8, 0xff00, 0xfff0, 0xf000, //
    0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce, //
    0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c, //
    0xaaaa, 0xf0f0, 0x5a5a, 0x33cc, 0x3c3c, 0x55aa, 0x9696, 0xa55a, //
    0x73ce, 0x13c8, 0x324c, 0x3bdc, 0x6996, 0xc33c, 0x9966, 0x0660, //
    0x0272, 0x04e4, 0x4e40, 0x2720, 0xc936, 0x936c, 0x39c6, 0x639c, //
    0x9336, 0x9cc6, 0x817e, 0xe718, 0xccf0, 0x0fcc, 0x7744, 0xee22, //
];

/// The 64 three-subset partitions: bits `2i` and `2i + 1` hold texel `i`'s subset.
pub const BC7_PARTITIONS3: [u32; 64] = [
    0xaa685050, 0x6a5a5040, 0x5a5a4200, 0x5450a0a8, 0xa5a50000, 0xa0a05050, //
    0x5555a0a0, 0x5a5a5050, 0xaa550000, 0xaa555500, 0xaaaa5500, 0x90909090, //
    0x94949494, 0xa4a4a4a4, 0xa9a59450, 0x2a0a4250, 0xa5945040, 0x0a425054, //
    0xa5a5a500, 0x55a0a0a0, 0xa8a85454, 0x6a6a4040, 0xa4a45000, 0x1a1a0500, //
    0x0050a4a4, 0xaaa59090, 0x14696914, 0x69691400, 0xa08585a0, 0xaa821414, //
    0x50a4a450, 0x6a5a0200, 0xa9a58000, 0x5090a0a8, 0xa8a09050, 0x24242424, //
    0x00aa5500, 0x24924924, 0x24499224, 0x50a50a50, 0x500aa550, 0xaaaa4444, //
    0x66660000, 0xa5a0a5a0, 0x50a050a0, 0x69286928, 0x44aaaa44, 0x66666600, //
    0xaa444444, 0x54a854a8, 0x95809580, 0x96969600, 0xa85454a8, 0x80959580, //
    0xaa141414, 0x96960000, 0xaaaa1414, 0xa05050a0, 0xa0a5a5a0, 0x96000000, //
    0x40804080, 0xa9a8a9a8, 0xaaaaaa44, 0x2a4a5254, //
];

/// Subset 1's anchor texel in each two-subset partition. The first 32 are BC6H's.
pub const BC7_ANCHORS2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, //
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2, //
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, //
    6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15, //
];

/// Subsets 1 and 2's anchor texels in each three-subset partition.
pub const BC7_ANCHORS3: [[u8; 2]; 64] = [
    [3, 15],
    [3, 8],
    [15, 8],
    [15, 3],
    [8, 15],
    [3, 15],
    [15, 3],
    [15, 8], //
    [8, 15],
    [8, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [5, 15],
    [3, 15],
    [3, 8], //
    [3, 15],
    [3, 8],
    [8, 15],
    [15, 3],
    [3, 15],
    [3, 8],
    [6, 15],
    [10, 8], //
    [5, 3],
    [8, 15],
    [8, 6],
    [6, 10],
    [8, 15],
    [5, 15],
    [15, 10],
    [15, 8], //
    [8, 15],
    [15, 3],
    [3, 15],
    [5, 10],
    [6, 10],
    [10, 8],
    [8, 9],
    [15, 10], //
    [15, 6],
    [3, 15],
    [15, 8],
    [5, 15],
    [15, 3],
    [15, 6],
    [15, 6],
    [15, 8], //
    [3, 15],
    [15, 3],
    [5, 15],
    [5, 15],
    [5, 15],
    [8, 15],
    [5, 15],
    [10, 15], //
    [5, 15],
    [10, 15],
    [8, 15],
    [13, 15],
    [15, 3],
    [12, 15],
    [3, 15],
    [3, 8], //
];

/// The subset of `texel` in `partition` of a mode with `subsets` subsets.
pub fn bc7_subset(subsets: u8, partition: u8, texel: usize) -> usize {
    match subsets {
        2 => usize::from((BC7_PARTITIONS2[usize::from(partition & 63)] >> texel) & 1),
        3 => ((BC7_PARTITIONS3[usize::from(partition & 63)] >> (2 * texel)) & 3) as usize,
        _ => 0,
    }
}

/// The anchor texel of `subset` in `partition`.
pub fn bc7_anchor(subsets: u8, partition: u8, subset: usize) -> usize {
    match (subsets, subset) {
        (_, 0) => 0,
        (2, _) => usize::from(BC7_ANCHORS2[usize::from(partition & 63)]),
        (_, s) => usize::from(BC7_ANCHORS3[usize::from(partition & 63)][(s - 1).min(1)]),
    }
}

/// Whether `texel` is an anchor (stores one index bit fewer) in a mode with `subsets` subsets.
fn bc7_is_anchor(subsets: u8, partition: u8, texel: usize) -> bool {
    (0..usize::from(subsets)).any(|s| bc7_anchor(subsets, partition, s) == texel)
}

/// An endpoint channel of `bits` bits (p-bit included) widened to 8 bits.
pub fn bc7_unquantize(v: u8, bits: u8) -> u8 {
    if bits >= 8 {
        return v;
    }
    let v = u32::from(v) << (8 - bits);
    (v | v >> bits) as u8
}

/// One BC7 block's fields, as stored. Endpoint channels hold their stored bits without the
/// p-bit; channels and subsets a mode does not have are 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bc7Block {
    pub mode: u8,
    pub partition: u8,
    /// 0 none; 1, 2 or 3 swap alpha with red, green or blue after decoding (modes 4 and 5).
    pub rotation: u8,
    /// Mode 4: 0 colour reads the 2-bit primary indices and alpha the 3-bit secondary; 1 the
    /// other way round.
    pub selector: u8,
    /// `[subset][endpoint][channel]`, RGBA.
    pub endpoints: [[[u8; 4]; 2]; 3],
    /// `[subset][endpoint]`; with shared p-bits both endpoints hold the subset's.
    pub pbits: [[u8; 2]; 3],
    pub indices: [u8; 16],
    pub indices2: [u8; 16],
}

impl Bc7Block {
    /// The mode's fields.
    pub fn layout(&self) -> &'static Bc7Mode {
        &BC7_MODES[usize::from(self.mode & 7)]
    }

    /// Writes the block's bits. Fields wider than the mode stores are cut to its widths.
    pub fn pack(&self) -> [u8; 16] {
        let m = self.layout();
        let (mut value, mut at) = (0u128, 0u32);
        let mut put = |v: u32, n: u8| {
            let n = u32::from(n);
            if n > 0 {
                value |= u128::from(v & ((1 << n) - 1)) << at;
                at += n;
            }
        };
        put(1 << self.mode, self.mode + 1);
        put(u32::from(self.partition), m.partition_bits);
        put(u32::from(self.rotation), m.rotation_bits);
        put(u32::from(self.selector), m.selector_bits);
        let ns = usize::from(m.subsets);
        for c in 0..4 {
            let bits = if c < 3 { m.color_bits } else { m.alpha_bits };
            for s in 0..ns {
                for e in 0..2 {
                    put(u32::from(self.endpoints[s][e][c]), bits);
                }
            }
        }
        for s in 0..ns {
            if m.endpoint_pbits {
                put(u32::from(self.pbits[s][0]), 1);
                put(u32::from(self.pbits[s][1]), 1);
            } else if m.shared_pbits {
                put(u32::from(self.pbits[s][0]), 1);
            }
        }
        for (i, index) in self.indices.iter().enumerate() {
            let anchor = bc7_is_anchor(m.subsets, self.partition, i);
            put(u32::from(*index), m.index_bits - u8::from(anchor));
        }
        if m.index2_bits > 0 {
            for (i, index) in self.indices2.iter().enumerate() {
                put(u32::from(*index), m.index2_bits - u8::from(i == 0));
            }
        }
        value.to_le_bytes()
    }

    /// Reads a block's fields; `None` for the reserved mode 8 (a first byte of 0).
    pub fn unpack(block: &[u8; 16]) -> Option<Self> {
        if block[0] == 0 {
            return None;
        }
        let mode = block[0].trailing_zeros() as u8;
        let m = &BC7_MODES[usize::from(mode)];
        let mut bits = BitReader {
            value: u128::from_le_bytes(*block),
            at: u32::from(mode) + 1,
        };
        let mut get = |n: u8| bits.get(u32::from(n)) as u8;
        let mut out = Bc7Block {
            mode,
            ..Bc7Block::default()
        };
        out.partition = get(m.partition_bits);
        out.rotation = get(m.rotation_bits);
        out.selector = get(m.selector_bits);
        let ns = usize::from(m.subsets);
        for c in 0..4 {
            let n = if c < 3 { m.color_bits } else { m.alpha_bits };
            for s in 0..ns {
                for e in 0..2 {
                    out.endpoints[s][e][c] = get(n);
                }
            }
        }
        for s in 0..ns {
            if m.endpoint_pbits {
                out.pbits[s] = [get(1), get(1)];
            } else if m.shared_pbits {
                let p = get(1);
                out.pbits[s] = [p, p];
            }
        }
        for i in 0..16 {
            let anchor = bc7_is_anchor(m.subsets, out.partition, i);
            out.indices[i] = get(m.index_bits - u8::from(anchor));
        }
        if m.index2_bits > 0 {
            for i in 0..16 {
                out.indices2[i] = get(m.index2_bits - u8::from(i == 0));
            }
        }
        Some(out)
    }

    /// Endpoint `e` of `subset` widened to 8 bits a channel, alpha 255 where the mode has none.
    pub fn endpoint(&self, subset: usize, e: usize) -> [u8; 4] {
        let m = self.layout();
        let pbit = m.endpoint_pbits || m.shared_pbits;
        std::array::from_fn(|c| {
            let bits = if c < 3 { m.color_bits } else { m.alpha_bits };
            if bits == 0 {
                return 255;
            }
            let v = self.endpoints[subset][e][c];
            if pbit {
                bc7_unquantize(v << 1 | self.pbits[subset][e], bits + 1)
            } else {
                bc7_unquantize(v, bits)
            }
        })
    }

    /// The block's 16 texels, row-major RGBA8.
    pub fn decode(&self) -> [[u8; 4]; 16] {
        let m = self.layout();
        let ends: [[[u8; 4]; 2]; 3] =
            std::array::from_fn(|s| [self.endpoint(s, 0), self.endpoint(s, 1)]);
        std::array::from_fn(|i| {
            let s = bc7_subset(m.subsets, self.partition, i);
            let [a, b] = ends[s];
            let primary = bc7_weights(m.index_bits)[usize::from(self.indices[i])];
            let (wc, wa) = if m.index2_bits == 0 {
                (primary, primary)
            } else {
                let secondary = bc7_weights(m.index2_bits)[usize::from(self.indices2[i])];
                if self.selector == 0 {
                    (primary, secondary)
                } else {
                    (secondary, primary)
                }
            };
            let mut t: [u8; 4] =
                std::array::from_fn(|c| bc7_interpolate(a[c], b[c], if c < 3 { wc } else { wa }));
            if self.rotation > 0 {
                t.swap(3, usize::from(self.rotation - 1));
            }
            t
        })
    }
}

/// Decodes a BC7 block in any mode. The reserved mode 8 decodes to zeros in every channel, as
/// the format specifies and GPUs do.
pub fn bc7_decode_block(block: &[u8; 16]) -> Result<[[u8; 4]; 16], FormatError> {
    Ok(Bc7Block::unpack(block).map_or([[0; 4]; 16], |b| b.decode()))
}

// --- BC6H unsigned (LGT-33: every mode) ---
//
// A BC6H block is a mode code (2 bits for modes 1 and 2, else 5), the endpoints with their bits
// scattered as each mode's table below says, for the two-region modes (1 to 10) a 5-bit
// partition, then the indices: 3 bits a texel in two regions (from bit 82), 4 in one (from bit
// 65), one bit fewer for each region's anchor texel. Endpoints are named w and x (region 0) and
// y and z (region 1). In the transformed modes w is stored at the base precision and x, y and z
// as signed deltas from it; the sum wraps to the base precision. The Khronos Data Format
// Specification's BC6H section and D3D's "BC6H Format" give the same tables.

/// A 10-bit endpoint widened to the 16-bit interpolation range (mode 11's precision).
#[doc(hidden)]
pub fn bc6h_unquantize(q: u32) -> u32 {
    bc6h_unquantize_bits(q, 10)
}

/// An unsigned endpoint of `bits` bits widened to the 16-bit interpolation range.
#[doc(hidden)]
pub fn bc6h_unquantize_bits(q: u32, bits: u32) -> u32 {
    if bits >= 15 {
        q
    } else if q == 0 {
        0
    } else if q == (1 << bits) - 1 {
        0xffff
    } else {
        ((q << 16) + 0x8000) >> bits
    }
}

/// The weights of 3-bit indices (two-region modes).
#[doc(hidden)]
pub const BC6H_WEIGHTS3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

/// The 32 two-region partitions (BC7's first 32): bit `i` set puts texel `i` in region 1.
#[doc(hidden)]
pub const BC6H_PARTITIONS: [u16; 32] = [
    0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80, //
    0xc800, 0xffec, 0xfe80, 0xe800, 0xffe8, 0xff00, 0xfff0, 0xf000, //
    0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce, //
    0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c,
];

/// Region 1's anchor texel for each partition (region 0's is texel 0).
#[doc(hidden)]
pub const BC6H_ANCHORS: [u8; 32] = [
    15, 15, 15, 15, 15, 15, 15, 15, //
    15, 15, 15, 15, 15, 15, 15, 15, //
    15, 2, 8, 2, 2, 8, 8, 15, //
    2, 8, 2, 2, 8, 8, 2, 2,
];

/// One BC6H mode: its code, regions, precisions and endpoint bit layout.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Bc6hMode {
    /// The mode code and how many bits it takes (2 or 5).
    pub code: u32,
    pub code_bits: u32,
    /// 1 or 2.
    pub regions: usize,
    /// w's precision, which is also every endpoint's after the deltas are added.
    pub base_bits: u32,
    /// The stored precision of x, y and z per channel (deltas when `transformed`).
    pub delta_bits: [u32; 3],
    pub transformed: bool,
    /// The endpoint bits after the mode code, in block order: runs of (field, first bit,
    /// count), a field being `endpoint * 3 + channel` with endpoints w, x, y, z.
    pub layout: &'static [(u8, u8, u8)],
}

const RW: u8 = 0;
const GW: u8 = 1;
const BW: u8 = 2;
const RX: u8 = 3;
const GX: u8 = 4;
const BX: u8 = 5;
const RY: u8 = 6;
const GY: u8 = 7;
const BY: u8 = 8;
const RZ: u8 = 9;
const GZ: u8 = 10;
const BZ: u8 = 11;

/// The fourteen modes, in the format's numbering (index 0 is mode 1).
#[doc(hidden)]
#[rustfmt::skip]
pub const BC6H_MODES: [Bc6hMode; 14] = [
    Bc6hMode {
        code: 0b00,
        code_bits: 2,
        regions: 2,
        base_bits: 10,
        delta_bits: [5, 5, 5],
        transformed: true,
        layout: &[
            (GY, 4, 1), (BY, 4, 1), (BZ, 4, 1), (RW, 0, 10), (GW, 0, 10), (BW, 0, 10),
            (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4),
            (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1), (RZ, 0, 5),
            (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b01,
        code_bits: 2,
        regions: 2,
        base_bits: 7,
        delta_bits: [6, 6, 6],
        transformed: true,
        layout: &[
            (GY, 5, 1), (GZ, 4, 1), (GZ, 5, 1), (RW, 0, 7), (BZ, 0, 1), (BZ, 1, 1),
            (BY, 4, 1), (GW, 0, 7), (BY, 5, 1), (BZ, 2, 1), (GY, 4, 1), (BW, 0, 7),
            (BZ, 3, 1), (BZ, 5, 1), (BZ, 4, 1), (RX, 0, 6), (GY, 0, 4), (GX, 0, 6),
            (GZ, 0, 4), (BX, 0, 6), (BY, 0, 4), (RY, 0, 6), (RZ, 0, 6),
        ],
    },
    Bc6hMode {
        code: 0b00010,
        code_bits: 5,
        regions: 2,
        base_bits: 11,
        delta_bits: [5, 4, 4],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 5), (RW, 10, 1), (GY, 0, 4),
            (GX, 0, 4), (GW, 10, 1), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 4), (BW, 10, 1),
            (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b00110,
        code_bits: 5,
        regions: 2,
        base_bits: 11,
        delta_bits: [4, 5, 4],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 10, 1), (GZ, 4, 1),
            (GY, 0, 4), (GX, 0, 5), (GW, 10, 1), (GZ, 0, 4), (BX, 0, 4), (BW, 10, 1),
            (BZ, 1, 1), (BY, 0, 4), (RY, 0, 4), (BZ, 0, 1), (BZ, 2, 1), (RZ, 0, 4),
            (GY, 4, 1), (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b01010,
        code_bits: 5,
        regions: 2,
        base_bits: 11,
        delta_bits: [4, 4, 5],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 10, 1), (BY, 4, 1),
            (GY, 0, 4), (GX, 0, 4), (GW, 10, 1), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5),
            (BW, 10, 1), (BY, 0, 4), (RY, 0, 4), (BZ, 1, 1), (BZ, 2, 1), (RZ, 0, 4),
            (BZ, 4, 1), (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b01110,
        code_bits: 5,
        regions: 2,
        base_bits: 9,
        delta_bits: [5, 5, 5],
        transformed: true,
        layout: &[
            (RW, 0, 9), (BY, 4, 1), (GW, 0, 9), (GY, 4, 1), (BW, 0, 9), (BZ, 4, 1),
            (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4), (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4),
            (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5), (BZ, 2, 1), (RZ, 0, 5),
            (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b10010,
        code_bits: 5,
        regions: 2,
        base_bits: 8,
        delta_bits: [6, 5, 5],
        transformed: true,
        layout: &[
            (RW, 0, 8), (GZ, 4, 1), (BY, 4, 1), (GW, 0, 8), (BZ, 2, 1), (GY, 4, 1),
            (BW, 0, 8), (BZ, 3, 1), (BZ, 4, 1), (RX, 0, 6), (GY, 0, 4), (GX, 0, 5),
            (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 6),
            (RZ, 0, 6),
        ],
    },
    Bc6hMode {
        code: 0b10110,
        code_bits: 5,
        regions: 2,
        base_bits: 8,
        delta_bits: [5, 6, 5],
        transformed: true,
        layout: &[
            (RW, 0, 8), (BZ, 0, 1), (BY, 4, 1), (GW, 0, 8), (GY, 5, 1), (GY, 4, 1),
            (BW, 0, 8), (GZ, 5, 1), (BZ, 4, 1), (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4),
            (GX, 0, 6), (GZ, 0, 4), (BX, 0, 5), (BZ, 1, 1), (BY, 0, 4), (RY, 0, 5),
            (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b11010,
        code_bits: 5,
        regions: 2,
        base_bits: 8,
        delta_bits: [5, 5, 6],
        transformed: true,
        layout: &[
            (RW, 0, 8), (BZ, 1, 1), (BY, 4, 1), (GW, 0, 8), (BY, 5, 1), (GY, 4, 1),
            (BW, 0, 8), (BZ, 5, 1), (BZ, 4, 1), (RX, 0, 5), (GZ, 4, 1), (GY, 0, 4),
            (GX, 0, 5), (BZ, 0, 1), (GZ, 0, 4), (BX, 0, 6), (BY, 0, 4), (RY, 0, 5),
            (BZ, 2, 1), (RZ, 0, 5), (BZ, 3, 1),
        ],
    },
    Bc6hMode {
        code: 0b11110,
        code_bits: 5,
        regions: 2,
        base_bits: 6,
        delta_bits: [6, 6, 6],
        transformed: false,
        layout: &[
            (RW, 0, 6), (GZ, 4, 1), (BZ, 0, 1), (BZ, 1, 1), (BY, 4, 1), (GW, 0, 6),
            (GY, 5, 1), (BY, 5, 1), (BZ, 2, 1), (GY, 4, 1), (BW, 0, 6), (GZ, 5, 1),
            (BZ, 3, 1), (BZ, 5, 1), (BZ, 4, 1), (RX, 0, 6), (GY, 0, 4), (GX, 0, 6),
            (GZ, 0, 4), (BX, 0, 6), (BY, 0, 4), (RY, 0, 6), (RZ, 0, 6),
        ],
    },
    Bc6hMode {
        code: 0b00011,
        code_bits: 5,
        regions: 1,
        base_bits: 10,
        delta_bits: [10, 10, 10],
        transformed: false,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 10), (GX, 0, 10), (BX, 0, 10),
        ],
    },
    Bc6hMode {
        code: 0b00111,
        code_bits: 5,
        regions: 1,
        base_bits: 11,
        delta_bits: [9, 9, 9],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 9), (RW, 10, 1), (GX, 0, 9),
            (GW, 10, 1), (BX, 0, 9), (BW, 10, 1),
        ],
    },
    // Modes 13 and 14 store w's top bits highest first ("rw[10:11]" in the tables).
    Bc6hMode {
        code: 0b01011,
        code_bits: 5,
        regions: 1,
        base_bits: 12,
        delta_bits: [8, 8, 8],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 8), (RW, 11, 1), (RW, 10, 1),
            (GX, 0, 8), (GW, 11, 1), (GW, 10, 1), (BX, 0, 8), (BW, 11, 1), (BW, 10, 1),
        ],
    },
    Bc6hMode {
        code: 0b01111,
        code_bits: 5,
        regions: 1,
        base_bits: 16,
        delta_bits: [4, 4, 4],
        transformed: true,
        layout: &[
            (RW, 0, 10), (GW, 0, 10), (BW, 0, 10), (RX, 0, 4), (RW, 15, 1), (RW, 14, 1),
            (RW, 13, 1), (RW, 12, 1), (RW, 11, 1), (RW, 10, 1), (GX, 0, 4), (GW, 15, 1),
            (GW, 14, 1), (GW, 13, 1), (GW, 12, 1), (GW, 11, 1), (GW, 10, 1), (BX, 0, 4),
            (BW, 15, 1), (BW, 14, 1), (BW, 13, 1), (BW, 12, 1), (BW, 11, 1), (BW, 10, 1),
        ],
    },
];

/// The mode (index into [`BC6H_MODES`]) a block's first bits name, or `None` for the four
/// reserved codes.
#[doc(hidden)]
pub fn bc6h_mode_of(block: &[u8; 16]) -> Option<usize> {
    match block[0] & 0b11 {
        0b00 => return Some(0),
        0b01 => return Some(1),
        _ => {}
    }
    let code = u32::from(block[0] & 0x1f);
    BC6H_MODES
        .iter()
        .position(|m| m.code_bits == 5 && m.code == code)
}

/// Whether region 1 holds texel `i` in `partition`.
#[doc(hidden)]
pub fn bc6h_region(partition: u32, i: usize) -> usize {
    usize::from(BC6H_PARTITIONS[partition as usize] >> i & 1 == 1)
}

/// Whether texel `i` is an anchor (its index has one bit fewer).
fn bc6h_is_anchor(mode: &Bc6hMode, partition: u32, i: usize) -> bool {
    i == 0 || (mode.regions == 2 && i == usize::from(BC6H_ANCHORS[partition as usize]))
}

/// Packs a block: `fields` are the endpoints as stored (w at the base precision; x, y and z as
/// the mode stores them: deltas in two's complement, or absolute), each masked to its width;
/// `indices` are 3 bits a texel in two regions and 4 in one, and each anchor's top bit must
/// be 0.
#[doc(hidden)]
pub fn bc6h_pack_block(
    mode: usize,
    fields: &[[u32; 3]; 4],
    partition: u32,
    indices: &[u8; 16],
) -> [u8; 16] {
    let m = &BC6H_MODES[mode];
    let mut value = u128::from(m.code);
    let mut at = m.code_bits;
    for &(field, lo, len) in m.layout {
        let v = fields[usize::from(field / 3)][usize::from(field % 3)];
        let bits = (v >> lo) & ((1 << len) - 1);
        value |= u128::from(bits) << at;
        at += u32::from(len);
    }
    let index_bits = if m.regions == 2 {
        value |= u128::from(partition & 31) << at;
        at += 5;
        3
    } else {
        4
    };
    debug_assert_eq!(at, if m.regions == 2 { 82 } else { 65 });
    for (i, k) in indices.iter().enumerate() {
        let n = index_bits - u32::from(bc6h_is_anchor(m, partition, i));
        value |= u128::from(u32::from(*k) & ((1 << n) - 1)) << at;
        at += n;
    }
    value.to_le_bytes()
}

/// The half bit patterns of the 16 palette entries between two quantised 10-bit endpoints
/// (mode 11).
#[doc(hidden)]
pub fn bc6h_palette(a: [u32; 3], b: [u32; 3]) -> [[u16; 3]; 16] {
    std::array::from_fn(|k| {
        bc6h_interpolate(
            a.map(bc6h_unquantize),
            b.map(bc6h_unquantize),
            BC7_WEIGHTS4[k],
        )
    })
}

/// One palette entry between two unquantised endpoints, as half bit patterns.
#[doc(hidden)]
pub fn bc6h_interpolate(a: [u32; 3], b: [u32; 3], w: u32) -> [u16; 3] {
    std::array::from_fn(|c| {
        let v = ((64 - w) * a[c] + w * b[c] + 32) >> 6;
        ((v * 31) >> 6) as u16
    })
}

fn sign_extend(v: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((v << shift) as i32) >> shift
}

/// Decodes one BC6H unsigned block, of any mode, to half-float bit patterns (RGB), as the
/// format specifies. The four reserved mode codes are refused: no encoder writes them.
pub fn bc6h_decode_block(block: &[u8; 16]) -> Result<[[u16; 3]; 16], FormatError> {
    let Some(mode) = bc6h_mode_of(block) else {
        return Err(FormatError::Texture(format!(
            "BC6H mode bits {:05b} are reserved",
            block[0] & 0x1f
        )));
    };
    let m = &BC6H_MODES[mode];
    let mut bits = BitReader {
        value: u128::from_le_bytes(*block),
        at: m.code_bits,
    };
    let mut e = [[0u32; 3]; 4];
    for &(field, lo, len) in m.layout {
        e[usize::from(field / 3)][usize::from(field % 3)] |= bits.get(u32::from(len)) << lo;
    }
    let (partition, index_bits) = if m.regions == 2 {
        (bits.get(5), 3)
    } else {
        (0, 4)
    };
    let endpoints = 2 * m.regions;
    if m.transformed {
        let mask = (1u32 << m.base_bits) - 1;
        let w = e[0];
        for p in e.iter_mut().take(endpoints).skip(1) {
            for ((v, base), bits) in p.iter_mut().zip(w).zip(m.delta_bits) {
                *v = (base as i32).wrapping_add(sign_extend(*v, bits)) as u32 & mask;
            }
        }
    }
    let unq = e.map(|p| p.map(|v| bc6h_unquantize_bits(v, m.base_bits)));
    let weights: &[u32] = if m.regions == 2 {
        &BC6H_WEIGHTS3
    } else {
        &BC7_WEIGHTS4
    };
    Ok(std::array::from_fn(|i| {
        let n = index_bits - u32::from(bc6h_is_anchor(m, partition, i));
        let k = bits.get(n) as usize;
        let r = if m.regions == 2 {
            bc6h_region(partition, i)
        } else {
            0
        };
        bc6h_interpolate(unq[2 * r], unq[2 * r + 1], weights[k])
    }))
}

#[doc(hidden)]
pub fn bc4_palette(r0: u8, r1: u8) -> [u8; 8] {
    let (a, b) = (u32::from(r0), u32::from(r1));
    let mut p = [r0, r1, 0, 0, 0, 0, 0, 0];
    if r0 > r1 {
        for (k, slot) in p.iter_mut().enumerate().skip(2) {
            let k = k as u32;
            *slot = (((8 - k) * a + (k - 1) * b + 3) / 7) as u8;
        }
    } else {
        for (k, slot) in p.iter_mut().enumerate().take(6).skip(2) {
            let k = k as u32;
            *slot = (((6 - k) * a + (k - 1) * b + 2) / 5) as u8;
        }
        p[6] = 0;
        p[7] = 255;
    }
    p
}

pub fn bc4_decode_block(block: &[u8; 8]) -> [u8; 16] {
    let palette = bc4_palette(block[0], block[1]);
    let mut raw = [0u8; 8];
    raw[..6].copy_from_slice(&block[2..]);
    let bits = u64::from_le_bytes(raw);
    std::array::from_fn(|i| palette[((bits >> (3 * i)) & 7) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(mut seed: u64) -> impl FnMut() -> u64 {
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        }
    }

    /// A random block of `mode` with every field in range.
    fn random_bc7(next: &mut impl FnMut() -> u64, mode: u8) -> Bc7Block {
        let m = BC7_MODES[usize::from(mode)];
        let mask = |n: u8| ((1u32 << n) - 1) as u64;
        let mut b = Bc7Block {
            mode,
            partition: (next() & mask(m.partition_bits)) as u8,
            rotation: (next() & mask(m.rotation_bits)) as u8,
            selector: (next() & mask(m.selector_bits)) as u8,
            ..Bc7Block::default()
        };
        for s in 0..usize::from(m.subsets) {
            for e in 0..2 {
                for c in 0..4 {
                    let n = if c < 3 { m.color_bits } else { m.alpha_bits };
                    b.endpoints[s][e][c] = (next() & mask(n)) as u8;
                }
                if m.endpoint_pbits || m.shared_pbits {
                    b.pbits[s][e] = (next() & 1) as u8;
                }
            }
            if m.shared_pbits {
                b.pbits[s][1] = b.pbits[s][0];
            }
        }
        for i in 0..16 {
            let anchor = bc7_is_anchor(m.subsets, b.partition, i);
            b.indices[i] = (next() & mask(m.index_bits - u8::from(anchor))) as u8;
            if m.index2_bits > 0 {
                b.indices2[i] = (next() & mask(m.index2_bits - u8::from(i == 0))) as u8;
            }
        }
        b
    }

    #[test]
    fn bc7_tables_hold() {
        for (n, m) in BC7_MODES.iter().enumerate() {
            let ns = u32::from(m.subsets);
            let endpoints = 2 * ns * (3 * u32::from(m.color_bits) + u32::from(m.alpha_bits));
            let pbits = if m.endpoint_pbits {
                2 * ns
            } else {
                u32::from(m.shared_pbits) * ns
            };
            let indices = 16 * u32::from(m.index_bits) - ns
                + if m.index2_bits > 0 {
                    16 * u32::from(m.index2_bits) - 1
                } else {
                    0
                };
            let total = n as u32
                + 1
                + u32::from(m.partition_bits + m.rotation_bits + m.selector_bits)
                + endpoints
                + pbits
                + indices;
            assert_eq!(total, 128, "mode {n}");
        }
        for p in 0..64u8 {
            for subsets in [2u8, 3] {
                assert_eq!(bc7_subset(subsets, p, 0), 0);
                for s in 0..usize::from(subsets) {
                    let anchor = bc7_anchor(subsets, p, s);
                    assert_eq!(bc7_subset(subsets, p, anchor), s, "partition {p}");
                    assert!((0..16).any(|i| bc7_subset(subsets, p, i) == s));
                }
            }
        }
        assert_eq!(BC7_PARTITIONS2[..32], BC6H_PARTITIONS);
        assert_eq!(BC7_ANCHORS2[..32], BC6H_ANCHORS);
        assert_eq!(
            (0..=255u8)
                .map(|v| bc7_unquantize(v, 8))
                .collect::<Vec<_>>(),
            (0..=255u8).collect::<Vec<_>>()
        );
        assert_eq!(bc7_unquantize(0b11111, 5), 255);
        assert_eq!(bc7_unquantize(0b10000, 5), 0b1000_0100);
    }

    #[test]
    fn bc7_blocks_round_trip() {
        let mut next = rng(0x05ee_dbc7);
        for mode in 0..8u8 {
            for _ in 0..500 {
                let b = random_bc7(&mut next, mode);
                let packed = b.pack();
                assert_eq!(Bc7Block::unpack(&packed), Some(b), "mode {mode}");
                assert_eq!(bc7_decode_block(&packed).unwrap(), b.decode());
            }
        }
        // The reserved mode decodes to zeros, alpha too.
        assert_eq!(bc7_decode_block(&[0; 16]).unwrap(), [[0; 4]; 16]);
        assert_eq!(Bc7Block::unpack(&[0; 16]), None);
        // Mode 6 decodes as the mode 6 decoder before APIPE-14 did: one palette between the
        // two endpoints, p-bits as each endpoint's low bit.
        for _ in 0..200 {
            let b = random_bc7(&mut next, 6);
            let a = b.endpoint(0, 0);
            let z = b.endpoint(0, 1);
            assert_eq!(a[0], b.endpoints[0][0][0] << 1 | b.pbits[0][0]);
            let palette = bc7_palette(a, z);
            let want: [[u8; 4]; 16] = std::array::from_fn(|i| palette[usize::from(b.indices[i])]);
            assert_eq!(b.decode(), want);
        }
        // Modes without alpha decode it as 255; rotation swaps it in.
        let mut opaque = random_bc7(&mut next, 1);
        opaque.endpoints = [[[0; 4]; 2]; 3];
        assert!(opaque.decode().iter().all(|t| t[3] == 255));
        let mut rotated = random_bc7(&mut next, 5);
        rotated.rotation = 0;
        let plain = rotated.decode();
        for r in 1..4u8 {
            rotated.rotation = r;
            for (p, q) in plain.iter().zip(rotated.decode()) {
                let mut p = *p;
                p.swap(3, usize::from(r - 1));
                assert_eq!(p, q);
            }
        }
    }

    #[test]
    fn bc6h_layouts_cover_every_bit() {
        for (n, m) in BC6H_MODES.iter().enumerate() {
            let mut seen = [0u32; 12];
            let mut total = m.code_bits;
            for &(field, lo, len) in m.layout {
                for bit in lo..lo + len {
                    let flag = 1 << bit;
                    assert_eq!(
                        seen[usize::from(field)] & flag,
                        0,
                        "mode {} field {field}",
                        n + 1
                    );
                    seen[usize::from(field)] |= flag;
                }
                total += u32::from(len);
            }
            assert_eq!(
                total,
                if m.regions == 2 { 77 } else { 65 },
                "mode {}",
                n + 1
            );
            let full = |bits: u32| ((1u64 << bits) - 1) as u32;
            for c in 0..3 {
                assert_eq!(seen[c], full(m.base_bits), "mode {} w", n + 1);
                for e in 1..2 * m.regions {
                    assert_eq!(seen[e * 3 + c], full(m.delta_bits[c]), "mode {}", n + 1);
                }
                for e in 2 * m.regions..4 {
                    assert_eq!(seen[e * 3 + c], 0, "mode {}", n + 1);
                }
            }
            // The mode is found from its own code.
            let block = bc6h_pack_block(n, &[[0; 3]; 4], 0, &[0; 16]);
            assert_eq!(bc6h_mode_of(&block), Some(n));
        }
    }

    #[test]
    fn bc6h_partitions_and_anchors_agree() {
        for p in 0..32u32 {
            let anchor = usize::from(BC6H_ANCHORS[p as usize]);
            assert_eq!(bc6h_region(p, 0), 0, "texel 0 anchors region 0");
            assert_eq!(bc6h_region(p, anchor), 1, "partition {p}");
            let ones = BC6H_PARTITIONS[p as usize].count_ones();
            assert!((1..16).contains(&ones), "partition {p} has two regions");
        }
        // The partitions are distinct.
        for (a, p) in BC6H_PARTITIONS.iter().enumerate() {
            assert!(!BC6H_PARTITIONS[a + 1..].contains(p), "partition {a}");
        }
    }

    #[test]
    fn bc6h_reserved_modes_are_refused() {
        for code in [0b10011u8, 0b10111, 0b11011, 0b11111] {
            let mut block = [0xa5u8; 16];
            block[0] = (block[0] & !0x1f) | code;
            assert_eq!(bc6h_mode_of(&block), None);
            assert!(bc6h_decode_block(&block).is_err(), "{code:05b}");
        }
    }

    #[test]
    fn bc6h_delta_endpoints_wrap_and_sign_extend() {
        // Mode 1: w at 10 bits, x a 5-bit delta. Red 1020 + 5 wraps to 1; green 0 - 1 wraps to
        // 1023; blue 512 + 0 stays. Texel 0 reads w (index 0), texel 1 reads x (index 7);
        // both are in region 0 of partition 0.
        let fields = [[1020, 0, 512], [5, 0x1f, 0], [0; 3], [0; 3]];
        let mut indices = [0u8; 16];
        indices[1] = 7;
        let texels = bc6h_decode_block(&bc6h_pack_block(0, &fields, 0, &indices)).unwrap();
        let finish = |q: u32| ((bc6h_unquantize_bits(q, 10) * 31) >> 6) as u16;
        assert_eq!(texels[0], [finish(1020), finish(0), finish(512)]);
        assert_eq!(texels[1], [finish(1), finish(1023), finish(512)]);
        assert_eq!(texels[1], [46, 0x7bff, 15887]);
        // Mode 14: 16-bit w, used as it is, and a 4-bit delta of -8.
        let fields = [[0xfff0, 0x1234, 7], [8, 0, 0], [0; 3], [0; 3]];
        let mut indices = [0u8; 16];
        indices[1] = 15;
        let texels = bc6h_decode_block(&bc6h_pack_block(13, &fields, 0, &indices)).unwrap();
        let finish = |v: u32| ((v * 31) >> 6) as u16;
        assert_eq!(texels[0], [finish(0xfff0), finish(0x1234), finish(7)]);
        assert_eq!(texels[1], [finish(0xffe8), finish(0x1234), finish(7)]);
    }

    /// Every mode packed from random fields, partitions and indices decodes to what the fields
    /// say, worked out here without the layout tables.
    #[test]
    fn bc6h_pack_and_decode_round_trip() {
        let mut next = rng(0x2545_f491_4f6c_dd1d);
        for (n, m) in BC6H_MODES.iter().enumerate() {
            for _ in 0..200 {
                let fields: [[u32; 3]; 4] = std::array::from_fn(|e| {
                    std::array::from_fn(|c| {
                        let bits = if e == 0 { m.base_bits } else { m.delta_bits[c] };
                        (next() as u32) & ((1u64 << bits) - 1) as u32
                    })
                });
                let partition = if m.regions == 2 {
                    next() as u32 & 31
                } else {
                    0
                };
                let top = if m.regions == 2 { 7 } else { 15 };
                let anchors = [0, usize::from(BC6H_ANCHORS[partition as usize])];
                let indices: [u8; 16] = std::array::from_fn(|i| {
                    let k = next() as u8 & top;
                    let anchor = i == anchors[0] || (m.regions == 2 && i == anchors[1]);
                    if anchor {
                        k & (top >> 1)
                    } else {
                        k
                    }
                });
                let block = bc6h_pack_block(n, &fields, partition, &indices);
                let texels = bc6h_decode_block(&block).unwrap();
                let mask = ((1u64 << m.base_bits) - 1) as i64;
                let ends: Vec<[u32; 3]> = (0..2 * m.regions)
                    .map(|e| {
                        std::array::from_fn(|c| {
                            let v = if e > 0 && m.transformed {
                                let d = m.delta_bits[c];
                                let raw = i64::from(fields[e][c]);
                                let delta = if raw >> (d - 1) == 1 {
                                    raw - (1 << d)
                                } else {
                                    raw
                                };
                                ((i64::from(fields[0][c]) + delta) & mask) as u32
                            } else {
                                fields[e][c]
                            };
                            bc6h_unquantize_bits(v, m.base_bits)
                        })
                    })
                    .collect();
                for (i, texel) in texels.iter().enumerate() {
                    let r = if m.regions == 2 {
                        bc6h_region(partition, i)
                    } else {
                        0
                    };
                    let w = if m.regions == 2 {
                        BC6H_WEIGHTS3[usize::from(indices[i])]
                    } else {
                        BC7_WEIGHTS4[usize::from(indices[i])]
                    };
                    let want: [u16; 3] = std::array::from_fn(|c| {
                        let v = ((64 - w) * ends[2 * r][c] + w * ends[2 * r + 1][c] + 32) >> 6;
                        ((v * 31) >> 6) as u16
                    });
                    assert_eq!(*texel, want, "mode {} texel {i}", n + 1);
                }
            }
        }
    }
}
