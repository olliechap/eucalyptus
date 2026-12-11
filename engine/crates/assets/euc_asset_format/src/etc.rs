//! ETC2 and EAC block decoders, and the shared-exponent RGB9E5 texel (APIPE-50), as the
//! Khronos Data Format Specification defines them (sections "ETC2 Compressed Texture Image
//! Formats" and "Shared Exponent Formats"). The cook's `web-client-etc2` target writes them
//! for adapters without BC; these decoders serve `Content::texture`, the renderer's CPU
//! fallback and the encoder's tests. A block is 8 bytes, its 64 bits read big-endian; texels
//! are numbered column by column (texel `x * 4 + y`), as the format does.

/// The individual and differential modes' intensity modifiers, by table codeword: the
/// small and large step. Texel index 0 adds the small, 1 the large, 2 subtracts the small,
/// 3 the large.
pub const ETC_MODIFIERS: [[i32; 2]; 8] = [
    [2, 8],
    [5, 17],
    [9, 29],
    [13, 42],
    [18, 60],
    [24, 80],
    [33, 106],
    [47, 183],
];

/// The T and H modes' distances, by distance index.
pub const ETC_DISTANCES: [i32; 8] = [3, 6, 11, 16, 23, 32, 41, 64];

/// EAC's modifier tables, by table index; a texel's 3-bit index picks the entry.
pub const EAC_MODIFIERS: [[i32; 8]; 16] = [
    [-3, -6, -9, -15, 2, 5, 8, 14],
    [-3, -7, -10, -13, 2, 6, 9, 12],
    [-2, -5, -8, -13, 1, 4, 7, 12],
    [-2, -4, -6, -13, 1, 3, 5, 12],
    [-3, -6, -8, -12, 2, 5, 7, 11],
    [-3, -7, -9, -11, 2, 6, 8, 10],
    [-4, -7, -8, -11, 3, 6, 7, 10],
    [-3, -5, -8, -11, 2, 4, 7, 10],
    [-2, -6, -8, -10, 1, 5, 7, 9],
    [-2, -5, -8, -10, 1, 4, 7, 9],
    [-2, -4, -8, -10, 1, 3, 7, 9],
    [-2, -5, -7, -10, 1, 4, 6, 9],
    [-3, -4, -7, -10, 2, 3, 6, 9],
    [-1, -2, -3, -10, 0, 1, 2, 9],
    [-4, -6, -8, -9, 3, 5, 7, 8],
    [-3, -5, -7, -9, 2, 4, 6, 8],
];

fn bits(block: u64, high: u32, count: u32) -> u32 {
    ((block >> (high + 1 - count)) & ((1 << count) - 1)) as u32
}

fn extend4(v: u32) -> i32 {
    (v << 4 | v) as i32
}

fn extend5(v: u32) -> i32 {
    (v << 3 | v >> 2) as i32
}

fn clamp8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// A 3-bit two's-complement field.
fn signed3(v: u32) -> i32 {
    ((v as i32) << 29) >> 29
}

/// The texel at index `i` (column-major) as `(x, y)`.
fn texel_xy(i: usize) -> (usize, usize) {
    (i / 4, i % 4)
}

/// One ETC2 RGB8 block as 16 RGBA8 texels in row-major order (`y * 4 + x`), alpha 255.
pub fn etc2_rgb_decode_block(bytes: &[u8; 8]) -> [[u8; 4]; 16] {
    let block = u64::from_be_bytes(*bytes);
    let index = |i: usize| -> usize {
        let msb = (block >> (16 + i)) & 1;
        let lsb = (block >> i) & 1;
        (msb << 1 | lsb) as usize
    };
    let mut out = [[0, 0, 0, 255]; 16];
    let mut put = |i: usize, rgb: [u8; 3]| {
        let (x, y) = texel_xy(i);
        out[y * 4 + x] = [rgb[0], rgb[1], rgb[2], 255];
    };
    let diff = bits(block, 33, 1) == 1;
    if !diff {
        let base = [
            [
                extend4(bits(block, 63, 4)),
                extend4(bits(block, 55, 4)),
                extend4(bits(block, 47, 4)),
            ],
            [
                extend4(bits(block, 59, 4)),
                extend4(bits(block, 51, 4)),
                extend4(bits(block, 43, 4)),
            ],
        ];
        return subblocks(block, base, index, out);
    }
    let r = bits(block, 63, 5) as i32 + signed3(bits(block, 58, 3));
    let g = bits(block, 55, 5) as i32 + signed3(bits(block, 50, 3));
    let b = bits(block, 47, 5) as i32 + signed3(bits(block, 42, 3));
    if !(0..32).contains(&r) {
        // T mode.
        let c0 = [
            extend4(bits(block, 60, 2) << 2 | bits(block, 57, 2)),
            extend4(bits(block, 55, 4)),
            extend4(bits(block, 51, 4)),
        ];
        let c1 = [
            extend4(bits(block, 47, 4)),
            extend4(bits(block, 43, 4)),
            extend4(bits(block, 39, 4)),
        ];
        let d = ETC_DISTANCES[(bits(block, 35, 2) << 1 | bits(block, 32, 1)) as usize];
        let paint = t_paint(c0, c1, d);
        for i in 0..16 {
            put(i, paint[index(i)]);
        }
        return out;
    }
    if !(0..32).contains(&g) {
        // H mode.
        let c0 = [
            extend4(bits(block, 62, 4)),
            extend4(bits(block, 58, 3) << 1 | bits(block, 52, 1)),
            extend4(bits(block, 51, 1) << 3 | bits(block, 49, 3)),
        ];
        let c1 = [
            extend4(bits(block, 46, 4)),
            extend4(bits(block, 42, 4)),
            extend4(bits(block, 38, 4)),
        ];
        let order = u32::from(h_order(c0) >= h_order(c1));
        let d = ETC_DISTANCES[(bits(block, 34, 1) << 2 | bits(block, 32, 1) << 1 | order) as usize];
        let paint = h_paint(c0, c1, d);
        for i in 0..16 {
            put(i, paint[index(i)]);
        }
        return out;
    }
    if !(0..32).contains(&b) {
        // Planar mode.
        let ext6 = |v: u32| (v << 2 | v >> 4) as i32;
        let ext7 = |v: u32| (v << 1 | v >> 6) as i32;
        let o = [
            ext6(bits(block, 62, 6)),
            ext7(bits(block, 56, 1) << 6 | bits(block, 54, 6)),
            ext6(bits(block, 48, 1) << 5 | bits(block, 44, 2) << 3 | bits(block, 41, 3)),
        ];
        let h = [
            ext6(bits(block, 38, 5) << 1 | bits(block, 32, 1)),
            ext7(bits(block, 31, 7)),
            ext6(bits(block, 24, 6)),
        ];
        let v = [
            ext6(bits(block, 18, 6)),
            ext7(bits(block, 12, 7)),
            ext6(bits(block, 5, 6)),
        ];
        return planar_texels(o, h, v);
    }
    let base = [
        [
            extend5(bits(block, 63, 5)),
            extend5(bits(block, 55, 5)),
            extend5(bits(block, 47, 5)),
        ],
        [extend5(r as u32), extend5(g as u32), extend5(b as u32)],
    ];
    subblocks(block, base, index, out)
}

/// The individual and differential modes: each half takes its base colour and its table.
fn subblocks(
    block: u64,
    base: [[i32; 3]; 2],
    index: impl Fn(usize) -> usize,
    mut out: [[u8; 4]; 16],
) -> [[u8; 4]; 16] {
    let flip = bits(block, 32, 1) == 1;
    let tables = [bits(block, 39, 3) as usize, bits(block, 36, 3) as usize];
    for i in 0..16 {
        let (x, y) = texel_xy(i);
        let half = usize::from(if flip { y >= 2 } else { x >= 2 });
        let [small, large] = ETC_MODIFIERS[tables[half]];
        let m = [small, large, -small, -large][index(i)];
        let c = base[half];
        out[y * 4 + x] = [clamp8(c[0] + m), clamp8(c[1] + m), clamp8(c[2] + m), 255];
    }
    out
}

/// T mode's four paint colours.
pub fn t_paint(c0: [i32; 3], c1: [i32; 3], d: i32) -> [[u8; 3]; 4] {
    [
        c0.map(clamp8),
        c1.map(|c| clamp8(c + d)),
        c1.map(clamp8),
        c1.map(|c| clamp8(c - d)),
    ]
}

/// H mode's four paint colours.
pub fn h_paint(c0: [i32; 3], c1: [i32; 3], d: i32) -> [[u8; 3]; 4] {
    [
        c0.map(|c| clamp8(c + d)),
        c0.map(|c| clamp8(c - d)),
        c1.map(|c| clamp8(c + d)),
        c1.map(|c| clamp8(c - d)),
    ]
}

/// H mode's ordering value: the two base colours compared as 24-bit numbers decide the
/// distance index's low bit.
pub fn h_order(c: [i32; 3]) -> i32 {
    c[0] << 16 | c[1] << 8 | c[2]
}

/// Planar mode's texels, row-major, from its extended origin, horizontal and vertical colours.
pub fn planar_texels(o: [i32; 3], h: [i32; 3], v: [i32; 3]) -> [[u8; 4]; 16] {
    std::array::from_fn(|i| {
        let (x, y) = ((i % 4) as i32, (i / 4) as i32);
        let c = |k: usize| clamp8((x * (h[k] - o[k]) + y * (v[k] - o[k]) + 4 * o[k] + 2) >> 2);
        [c(0), c(1), c(2), 255]
    })
}

/// One EAC block of 8-bit values (ETC2 RGBA8's alpha), row-major.
pub fn eac_decode_block(bytes: &[u8; 8]) -> [u8; 16] {
    let block = u64::from_be_bytes(*bytes);
    let base = bits(block, 63, 8) as i32;
    let mult = bits(block, 55, 4) as i32;
    let table = &EAC_MODIFIERS[bits(block, 51, 4) as usize];
    let mut out = [0u8; 16];
    for i in 0..16 {
        let (x, y) = texel_xy(i);
        let index = bits(block, 47 - 3 * i as u32, 3) as usize;
        out[y * 4 + x] = clamp8(base + table[index] * mult);
    }
    out
}

/// One EAC block of unsigned 11-bit values (EAC R11, a half of RG11), row-major, 0 to 2047.
pub fn eac11_decode_block(bytes: &[u8; 8]) -> [u16; 16] {
    let block = u64::from_be_bytes(*bytes);
    let base = bits(block, 63, 8) as i32;
    let mult = bits(block, 55, 4) as i32;
    let table = &EAC_MODIFIERS[bits(block, 51, 4) as usize];
    let mut out = [0u16; 16];
    for i in 0..16 {
        let (x, y) = texel_xy(i);
        let index = bits(block, 47 - 3 * i as u32, 3) as usize;
        let step = if mult == 0 {
            table[index]
        } else {
            table[index] * mult * 8
        };
        out[y * 4 + x] = (base * 8 + 4 + step).clamp(0, 2047) as u16;
    }
    out
}

/// An 11-bit EAC value as 8 bits, as a GPU's unorm read and an 8-bit store round it.
pub fn eac11_to_u8(v: u16) -> u8 {
    ((u32::from(v) * 255 * 2 + 2047) / (2047 * 2)) as u8
}

/// One RGB9E5 texel (`rgb9e5ufloat`) as three floats: each 9-bit mantissa times 2 to the
/// shared exponent minus 24. Exact.
pub fn rgb9e5_decode(texel: u32) -> [f32; 3] {
    let e = (texel >> 27) as i32 - 24;
    let scale = pow2(e);
    [0, 9, 18].map(|shift| ((texel >> shift) & 0x1ff) as f32 * scale)
}

/// The largest value RGB9E5 holds: (2^9 - 1) / 2^9 * 2^16 = 65408, the largest half.
pub const RGB9E5_MAX: f32 = 65408.0;

/// 2^e for -149 <= e <= 127, built from its bits: exact, with no library call.
fn pow2(e: i32) -> f32 {
    if e >= -126 {
        f32::from_bits(((e + 127) as u32) << 23)
    } else {
        f32::from_bits(1 << (e + 149))
    }
}

/// Packs three floats as one RGB9E5 texel by the shared-exponent rules of the Vulkan and
/// OpenGL specifications: each channel clamped to 0..[`RGB9E5_MAX`] (NaN to 0), the exponent
/// from the largest, each mantissa rounded half up. Only exact steps and correctly rounded
/// ones: the same bits on every host.
pub fn rgb9e5_encode(rgb: [f32; 3]) -> u32 {
    let c = rgb.map(|v| if v > 0.0 { v.min(RGB9E5_MAX) } else { 0.0 });
    let max = c[0].max(c[1]).max(c[2]);
    // floor(log2(max)) for a normal float is its exponent; anything below 2^-16 takes -16.
    let floor_log2 = if max >= pow2(-16) {
        ((max.to_bits() >> 23) & 0xff) as i32 - 127
    } else {
        -16
    };
    let mut exp = floor_log2.max(-16) + 1 + 15;
    let quantum = |exp: i32| pow2(exp - 15 - 9);
    // `v / q` is exact (q is a power of two) and so is `x - floor(x)`, so these round half up
    // in real arithmetic, as the rule says; adding 0.5 first could round in f32.
    let round = |x: f32| {
        let whole = x.floor();
        if x - whole >= 0.5 {
            whole + 1.0
        } else {
            whole
        }
    };
    let maxs = round(max / quantum(exp));
    if maxs >= 512.0 {
        exp += 1;
    }
    let q = quantum(exp);
    let m = c.map(|v| (round(v / q) as u32).min(511));
    (exp as u32) << 27 | m[2] << 18 | m[1] << 9 | m[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PR #1015 review C3: a value just under a half step rounds down, as floor(x + 1/2) does
    /// in real arithmetic; `(x + 0.5).floor()` in f32 gave 1 here.
    #[test]
    fn rgb9e5_rounds_a_value_just_under_half_a_step_down() {
        let texel = rgb9e5_encode([1.0, f32::from_bits(0x3aff_ffff), 0.0]);
        assert_eq!(texel >> 9 & 511, 0, "{texel:#x}");
        assert_eq!(texel & 511, 256);
    }

    fn block(fields: &[(u32, u32, u64)]) -> [u8; 8] {
        let mut b = 0u64;
        for &(high, count, value) in fields {
            b |= (value & ((1 << count) - 1)) << (high + 1 - count);
        }
        b.to_be_bytes()
    }

    #[test]
    fn an_individual_block_reads_its_halves_and_tables() {
        // Left half (x 0-1) base 0x88 grey, table 0; right half 0x44, table 7; flip off.
        // Texel (0, 0) index 0 (+2); texel (3, 3) index 3 (-183).
        let b = block(&[
            (63, 4, 8),
            (59, 4, 4),
            (55, 4, 8),
            (51, 4, 4),
            (47, 4, 8),
            (43, 4, 4),
            (39, 3, 0),
            (36, 3, 7),
            (31, 16, 1 << 15),
            (15, 16, 1 << 15),
        ]);
        let t = etc2_rgb_decode_block(&b);
        assert_eq!(t[0], [0x8a, 0x8a, 0x8a, 255]);
        assert_eq!(t[15], [0, 0, 0, 255]);
        // Texel (2, 0), index 0 in the right half: 0x44 + 47.
        assert_eq!(t[2], [0x44 + 47, 0x44 + 47, 0x44 + 47, 255]);
    }

    #[test]
    fn a_differential_block_adds_its_offset() {
        // Base 5-bit 16 (0x84), delta -1 (15 = 0x7b); flip on, so the bottom half is the second.
        let b = block(&[
            (63, 5, 16),
            (58, 3, 0b111),
            (55, 5, 16),
            (50, 3, 0b111),
            (47, 5, 16),
            (42, 3, 0b111),
            (33, 1, 1),
            (32, 1, 1),
        ]);
        let t = etc2_rgb_decode_block(&b);
        assert_eq!(t[0][0], clamp8(0x84 + 2));
        assert_eq!(t[15][0], clamp8(0x7b + 2));
    }

    #[test]
    fn planar_reproduces_a_flat_colour() {
        // O, H and V all the same: every texel is that colour.
        let o = [40u32, 80, 20];
        let b = block(&[
            (62, 6, o[0] as u64),
            (56, 1, (o[1] >> 6) as u64),
            (54, 6, (o[1] & 63) as u64),
            (48, 1, (o[2] >> 5) as u64),
            (44, 2, ((o[2] >> 3) & 3) as u64),
            (41, 3, (o[2] & 7) as u64),
            (38, 5, (o[0] >> 1) as u64),
            (32, 1, (o[0] & 1) as u64),
            (31, 7, o[1] as u64),
            (24, 6, o[2] as u64),
            (18, 6, o[0] as u64),
            (12, 7, o[1] as u64),
            (5, 6, o[2] as u64),
            (33, 1, 1),
            // B overflows: 5-bit field 31 with delta +3, and R and G stay in range.
            (47, 1, 1),
            (46, 2, 3),
            (42, 1, 0),
        ]);
        // Check the overflow bits did make planar, then the colour.
        let blk = u64::from_be_bytes(b);
        let bb = bits(blk, 47, 5) as i32 + signed3(bits(blk, 42, 3));
        assert!(!(0..32).contains(&bb), "{bb}");
        let t = etc2_rgb_decode_block(&b);
        let want = [
            (40 << 2 | 40 >> 4) as u8,
            (80 << 1 | 80 >> 6) as u8,
            (20 << 2 | 20 >> 4) as u8,
        ];
        for texel in t {
            assert_eq!(texel[..3], want);
        }
    }

    #[test]
    fn eac_values_are_base_plus_scaled_modifiers() {
        // Base 128, multiplier 3, table 13. Texel 0 (0, 0) has index 4 (0), texel 1 (0, 1)
        // index 3 (-10); the rest index 0 (-1).
        let b = block(&[
            (63, 8, 128),
            (55, 4, 3),
            (51, 4, 13),
            (47, 3, 4),
            (44, 3, 3),
        ]);
        let a = eac_decode_block(&b);
        assert_eq!(a[0], 128);
        assert_eq!(a[4], 98);
        assert_eq!(a[1], 125);
    }

    #[test]
    fn eac11_scales_by_eight_and_clamps() {
        let b = block(&[(63, 8, 255), (55, 4, 15), (51, 4, 0), (47, 3, 7)]);
        let v = eac11_decode_block(&b);
        assert_eq!(v[0], 2047, "255 * 8 + 4 + 14 * 15 * 8 clamps");
        let zero = block(&[(63, 8, 0), (55, 4, 0), (51, 4, 13), (47, 3, 4)]);
        assert_eq!(
            eac11_decode_block(&zero)[0],
            4,
            "multiplier 0 adds the modifier once"
        );
        assert_eq!(eac11_to_u8(2047), 255);
        assert_eq!(eac11_to_u8(0), 0);
        assert_eq!(eac11_to_u8(1024), 128);
    }

    #[test]
    fn rgb9e5_round_trips_its_own_values_and_clamps() {
        for rgb in [
            [0.0, 0.0, 0.0],
            [1.0, 0.5, 0.25],
            [RGB9E5_MAX, 0.0, 1.0],
            [3.0, 1e-3, 7.5],
        ] {
            let packed = rgb9e5_encode(rgb);
            let back = rgb9e5_decode(packed);
            assert_eq!(rgb9e5_encode(back), packed, "{rgb:?} -> {back:?}");
        }
        assert_eq!(
            rgb9e5_decode(rgb9e5_encode([1.0, 0.5, 0.25])),
            [1.0, 0.5, 0.25]
        );
        assert_eq!(
            rgb9e5_decode(rgb9e5_encode([1e9, -1.0, f32::NAN])),
            [RGB9E5_MAX, 0.0, 0.0]
        );
        // A mantissa that rounds up to 512 moves to the next exponent.
        let packed = rgb9e5_encode([511.75, 0.0, 0.0]);
        assert_eq!(rgb9e5_decode(packed)[0], 512.0);
        // Tiny values share the smallest exponent.
        assert_eq!(
            rgb9e5_decode(rgb9e5_encode([1e-9, 0.0, 0.0])),
            [0.0, 0.0, 0.0]
        );
    }
}
