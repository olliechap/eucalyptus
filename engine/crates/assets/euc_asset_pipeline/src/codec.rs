//! Little-endian binary encoding for IR and cooked formats, and half-float conversion.
//!
//! Every read is bounds-checked, and no length read from a file allocates more than the bytes
//! that remain, so a hostile blob errors instead of exhausting memory.

use crate::AssetError;

/// Appends little-endian values.
#[derive(Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_magic(magic: &[u8; 4], version: u16) -> Self {
        let mut w = Self::new();
        w.bytes.extend(magic);
        w.u16(version);
        w
    }

    pub fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes.extend(v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes.extend(v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.bytes.extend(v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.bytes.extend(v.to_le_bytes());
    }
    pub fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    pub fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    pub fn str(&mut self, s: &str) {
        self.len(s.len());
        self.bytes.extend(s.as_bytes());
    }
    pub fn blob(&mut self, b: &[u8]) {
        self.len(b.len());
        self.bytes.extend(b);
    }
    pub fn put<T: Wire>(&mut self, v: &T) {
        v.put(self);
    }
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Reads what [`Writer`] wrote.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], what: &'static str) -> Self {
        Self { bytes, at: 0, what }
    }

    /// Checks the magic and returns the version, refusing versions newer than `max`.
    pub fn with_magic(
        bytes: &'a [u8],
        magic: &[u8; 4],
        max: u16,
        what: &'static str,
    ) -> Result<(Self, u16), AssetError> {
        let mut r = Self::new(bytes, what);
        if r.take(4)? != magic {
            return Err(r.err("bad magic"));
        }
        let version = r.u16()?;
        if version == 0 || version > max {
            return Err(r.err(&format!("version {version}; this build reads up to {max}")));
        }
        Ok((r, version))
    }

    pub fn err(&self, why: &str) -> AssetError {
        AssetError::Format(format!("{}: {why} at byte {}", self.what, self.at))
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], AssetError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| self.err("truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, AssetError> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16, AssetError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }
    pub fn u32(&mut self) -> Result<u32, AssetError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    pub fn u64(&mut self) -> Result<u64, AssetError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
    pub fn f32(&mut self) -> Result<f32, AssetError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    pub fn bool(&mut self) -> Result<bool, AssetError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(self.err("bad bool")),
        }
    }
    /// A length whose items take at least `min_item` bytes each; checked against what is left.
    pub fn len(&mut self, min_item: usize) -> Result<usize, AssetError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_item.max(1)) > self.remaining() {
            return Err(self.err("length past the end"));
        }
        Ok(n)
    }
    pub fn str(&mut self) -> Result<String, AssetError> {
        let n = self.len(1)?;
        let bytes = self.take(n)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| self.err("bad UTF-8"))
    }
    pub fn blob(&mut self) -> Result<Vec<u8>, AssetError> {
        let n = self.len(1)?;
        Ok(self.take(n)?.to_vec())
    }
    pub fn get<T: Wire>(&mut self) -> Result<T, AssetError> {
        T::get(self)
    }
    /// Errors unless every byte was read.
    pub fn end(&self) -> Result<(), AssetError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(self.err("trailing bytes"))
        }
    }
}

/// A value with a binary form.
pub trait Wire: Sized {
    /// The fewest bytes one value takes, for allocation checks.
    const MIN: usize = 1;
    fn put(&self, w: &mut Writer);
    fn get(r: &mut Reader<'_>) -> Result<Self, AssetError>;
}

macro_rules! wire_num {
    ($($t:ty => $put:ident, $get:ident, $n:expr;)*) => {$(
        impl Wire for $t {
            const MIN: usize = $n;
            fn put(&self, w: &mut Writer) { w.$put(*self) }
            fn get(r: &mut Reader<'_>) -> Result<Self, AssetError> { r.$get() }
        }
    )*};
}

wire_num! {
    u8 => u8, u8, 1;
    u16 => u16, u16, 2;
    u32 => u32, u32, 4;
    u64 => u64, u64, 8;
    f32 => f32, f32, 4;
    bool => bool, bool, 1;
}

impl Wire for String {
    const MIN: usize = 4;
    fn put(&self, w: &mut Writer) {
        w.str(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, AssetError> {
        r.str()
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, w: &mut Writer) {
        match self {
            Some(v) => {
                w.u8(1);
                v.put(w);
            }
            None => w.u8(0),
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, AssetError> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(T::get(r)?)),
            _ => Err(r.err("bad option")),
        }
    }
}

impl<T: Wire> Wire for Vec<T> {
    const MIN: usize = 4;
    fn put(&self, w: &mut Writer) {
        w.len(self.len());
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, AssetError> {
        let n = r.len(T::MIN)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(T::get(r)?);
        }
        Ok(out)
    }
}

impl<T: Wire + Copy + Default, const N: usize> Wire for [T; N] {
    const MIN: usize = N * T::MIN;
    fn put(&self, w: &mut Writer) {
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, AssetError> {
        let mut out = [T::default(); N];
        for v in &mut out {
            *v = T::get(r)?;
        }
        Ok(out)
    }
}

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
    fn values_round_trip_and_hostile_lengths_error() {
        let mut w = Writer::with_magic(b"TEST", 1);
        w.put(&vec![1u32, 2, 3]);
        w.put(&Some("hi".to_string()));
        w.put(&[1.5f32, 2.5]);
        let bytes = w.finish();
        let (mut r, version) = Reader::with_magic(&bytes, b"TEST", 1, "test").unwrap();
        assert_eq!(version, 1);
        assert_eq!(r.get::<Vec<u32>>().unwrap(), [1, 2, 3]);
        assert_eq!(r.get::<Option<String>>().unwrap().as_deref(), Some("hi"));
        assert_eq!(r.get::<[f32; 2]>().unwrap(), [1.5, 2.5]);
        r.end().unwrap();
        assert!(Reader::with_magic(&bytes, b"TEST", 0, "test").is_err());
        let mut hostile = Writer::new();
        hostile.u32(u32::MAX);
        let bytes = hostile.finish();
        assert!(Reader::new(&bytes, "x").get::<Vec<u64>>().is_err());
    }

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
