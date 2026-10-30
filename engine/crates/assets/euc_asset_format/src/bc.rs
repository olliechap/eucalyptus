//! Block decoders for the formats the cook writes (BC7 mode 6, BC6H unsigned mode 11, BC4 and
//! so BC5), and the palettes and bit reader the cook's encoders share with them.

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

/// A 10-bit endpoint widened to the 16-bit interpolation range.
#[doc(hidden)]
pub fn bc6h_unquantize(q: u32) -> u32 {
    match q {
        0 => 0,
        1023 => 0xffff,
        _ => ((q << 16) + 0x8000) >> 10,
    }
}

/// The half bit patterns of the 16 palette entries between two quantised endpoints.
#[doc(hidden)]
pub fn bc6h_palette(a: [u32; 3], b: [u32; 3]) -> [[u16; 3]; 16] {
    std::array::from_fn(|k| {
        let w = BC7_WEIGHTS4[k];
        std::array::from_fn(|c| {
            let (a, b) = (bc6h_unquantize(a[c]), bc6h_unquantize(b[c]));
            let v = ((64 - w) * a + w * b + 32) >> 6;
            ((v * 31) >> 6) as u16
        })
    })
}

/// Decodes one BC6H unsigned block written in mode 11 to half-float bit patterns (RGB). The
/// cook writes no other mode; another is refused.
pub fn bc6h_decode_block(block: &[u8; 16]) -> Result<[[u16; 3]; 16], FormatError> {
    let mut bits = BitReader {
        value: u128::from_le_bytes(*block),
        at: 0,
    };
    let mode = bits.get(5);
    if mode != 0b00011 {
        return Err(FormatError::Texture(format!(
            "BC6H mode bits {mode:05b}: only mode 11 (00011) is decoded here"
        )));
    }
    let a: [u32; 3] = std::array::from_fn(|_| bits.get(10));
    let b: [u32; 3] = std::array::from_fn(|_| bits.get(10));
    let palette = bc6h_palette(a, b);
    Ok(std::array::from_fn(|i| {
        palette[bits.get(if i == 0 { 3 } else { 4 }) as usize]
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
