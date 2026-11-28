//! Little-endian binary encoding for IR and cooked formats.
//!
//! Every read is bounds-checked, and no length read from a file allocates more than the bytes
//! that remain, so a hostile blob errors instead of exhausting memory.

use crate::FormatError;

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
    ) -> Result<(Self, u16), FormatError> {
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

    pub fn err(&self, why: &str) -> FormatError {
        FormatError::Format(format!("{}: {why} at byte {}", self.what, self.at))
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| self.err("truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16, FormatError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }
    pub fn u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    pub fn u64(&mut self) -> Result<u64, FormatError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
    pub fn f32(&mut self) -> Result<f32, FormatError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    pub fn bool(&mut self) -> Result<bool, FormatError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(self.err("bad bool")),
        }
    }
    /// A length whose items take at least `min_item` bytes each; checked against what is left.
    pub fn len(&mut self, min_item: usize) -> Result<usize, FormatError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_item.max(1)) > self.remaining() {
            return Err(self.err("length past the end"));
        }
        Ok(n)
    }
    /// How many `T`s to reserve for a checked length `n`: no more than the bytes left would
    /// hold as `T`s, so a length of small encoded items never reserves more memory than the
    /// input has bytes. A vector that needs more grows as its items decode (TERR-30).
    pub fn capacity<T>(&self, n: usize) -> usize {
        n.min(self.remaining() / size_of::<T>().max(1))
    }
    pub fn str(&mut self) -> Result<String, FormatError> {
        let n = self.len(1)?;
        let bytes = self.take(n)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| self.err("bad UTF-8"))
    }
    pub fn blob(&mut self) -> Result<Vec<u8>, FormatError> {
        let n = self.len(1)?;
        Ok(self.take(n)?.to_vec())
    }
    pub fn get<T: Wire>(&mut self) -> Result<T, FormatError> {
        T::get(self)
    }
    /// Errors unless every byte was read.
    pub fn end(&self) -> Result<(), FormatError> {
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
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError>;
}

macro_rules! wire_num {
    ($($t:ty => $put:ident, $get:ident, $n:expr;)*) => {$(
        impl Wire for $t {
            const MIN: usize = $n;
            fn put(&self, w: &mut Writer) { w.$put(*self) }
            fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> { r.$get() }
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
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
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
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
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
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let n = r.len(T::MIN)?;
        // `MIN` is a floor that is often far below a value's size in memory (1 byte for a
        // struct by default), so the reservation is capped (TERR-30).
        let mut out = Vec::with_capacity(r.capacity::<T>(n));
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
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let mut out = [T::default(); N];
        for v in &mut out {
            *v = T::get(r)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value that takes one byte on the wire and 256 in memory, with the default `MIN`.
    #[derive(Debug)]
    struct Big([u64; 32]);

    impl Wire for Big {
        fn put(&self, w: &mut Writer) {
            w.u8(self.0[0] as u8);
        }
        fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
            let mut v = [0; 32];
            v[0] = u64::from(r.u8()?);
            Ok(Big(v))
        }
    }

    /// TERR-30: a length that claims one large value per byte left reserves no more than the
    /// bytes left would hold, and the values still decode, growing the vector as they do.
    #[test]
    fn a_length_of_small_encodings_reserves_no_more_than_the_input_holds() {
        let left = 1 << 20;
        let mut bytes = (left as u32).to_le_bytes().to_vec();
        bytes.resize(4 + left, 7);
        let r = Reader::new(&bytes[4..], "test");
        assert_eq!(r.capacity::<Big>(left), left / size_of::<Big>());
        assert!(r.capacity::<Big>(left) * size_of::<Big>() <= left);
        assert_eq!(r.capacity::<u8>(10), 10);
        let mut r = Reader::new(&bytes, "test");
        let values: Vec<Big> = r.get().unwrap();
        assert_eq!(values.len(), left);
        assert!(values.iter().all(|b| b.0[0] == 7));
        r.end().unwrap();
    }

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
}
