//! Half-float conversion.

/// IEEE 754 binary16 from f32, rounding to nearest even.
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0xff {
        // Inf or NaN.
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    if unbiased >= -14 {
        let half_exp = ((unbiased + 15) as u32) << 10;
        let half_mant = mant >> 13;
        let rest = mant & 0x1fff;
        let mut out = half_exp | half_mant;
        if rest > 0x1000 || (rest == 0x1000 && (half_mant & 1) == 1) {
            out += 1;
        }
        return sign | out as u16;
    }
    if unbiased < -25 {
        return sign;
    }
    // Subnormal.
    let mant = mant | 0x0080_0000;
    let shift = (-14 - unbiased + 13) as u32;
    let half_mant = mant >> shift;
    let rest = mant & ((1 << shift) - 1);
    let halfway = 1 << (shift - 1);
    let mut out = half_mant;
    if rest > halfway || (rest == halfway && (half_mant & 1) == 1) {
        out += 1;
    }
    sign | out as u16
}

/// f32 from IEEE 754 binary16.
pub fn f16_to_f32(half: u16) -> f32 {
    let sign = u32::from(half & 0x8000) << 16;
    let exp = u32::from((half >> 10) & 0x1f);
    let mant = u32::from(half & 0x3ff);
    let bits = match exp {
        0 if mant == 0 => sign,
        0 => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut m = mant;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
        0x1f => sign | 0x7f80_0000 | (mant << 13),
        _ => sign | ((exp + 127 - 15) << 23) | (mant << 13),
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_round_trip() {
        for value in [
            0.0f32, -0.0, 1.0, -2.5, 0.333, 65504.0, 6.1e-5, 1e-7, 3.0e-8,
        ] {
            let back = f16_to_f32(f32_to_f16(value));
            assert!(
                (back - value).abs() <= value.abs() * 1e-3 + 6e-8,
                "{value} -> {back}"
            );
        }
        assert!(f16_to_f32(f32_to_f16(1e6)).is_infinite());
        assert!(f16_to_f32(f32_to_f16(f32::NAN)).is_nan());
        for half in 0..=u16::MAX {
            let value = f16_to_f32(half);
            if !value.is_nan() {
                assert_eq!(f32_to_f16(value), half, "{half:#x}");
            }
        }
    }
}
