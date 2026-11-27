//! Block decoders for the formats the cook writes (BC7 mode 6, BC6H unsigned in every mode, BC4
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

/// Decodes a BC7 block. Only mode 6 (what [`bc7_encode_block`] writes) is supported.
pub fn bc7_decode_block(block: &[u8; 16]) -> Result<[[u8; 4]; 16], FormatError> {
    let mode = block[0].trailing_zeros();
    if mode != 6 {
        return Err(FormatError::Texture(format!(
            "BC7 mode {mode} blocks are not decoded; only mode 6 is"
        )));
    }
    let mut bits = BitReader {
        value: u128::from_le_bytes(*block),
        at: 7,
    };
    let mut q = [[0u8; 4]; 2];
    let (q0, q1) = q.split_at_mut(1);
    for (e0, e1) in q0[0].iter_mut().zip(q1[0].iter_mut()) {
        *e0 = bits.get(7) as u8;
        *e1 = bits.get(7) as u8;
    }
    let p = [bits.get(1) as u8, bits.get(1) as u8];
    let a = q[0].map(|v| (v << 1) | p[0]);
    let b = q[1].map(|v| (v << 1) | p[1]);
    let palette = bc7_palette(a, b);
    Ok(std::array::from_fn(|i| {
        palette[bits.get(if i == 0 { 3 } else { 4 }) as usize]
    }))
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
