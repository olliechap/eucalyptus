//! Bit-level writing and reading for network packets, recordings and other compact formats.
//!
//! [`BitWriter`] accumulates bits in a 64-bit scratch word and flushes 32-bit little-endian words
//! into a caller-owned buffer; [`BitReader`] mirrors it. Bits are packed least significant first,
//! so a value written with `n` bits reads back with `n` bits on every platform. Neither type
//! allocates, and neither panics on a full buffer or truncated input: both return
//! [`BitError::Overrun`].

use crate::quant::{dequantize_f32, quantize_f32, QuantizedQuat, QuatBits};

/// Why a bit write or read failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitError {
    /// The buffer is full (writing) or has no more bits (reading).
    Overrun,
    /// A value is outside its declared range or bit width.
    OutOfRange,
}

impl std::fmt::Display for BitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BitError::Overrun => f.write_str("buffer overrun"),
            BitError::OutOfRange => f.write_str("value out of declared range"),
        }
    }
}

impl std::error::Error for BitError {}

/// Bits needed to hold every integer in `0..=span`.
pub const fn bits_for(span: u64) -> u32 {
    64 - span.leading_zeros()
}

#[inline]
fn mask(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

/// Zig-zag maps signed to unsigned so small magnitudes stay small: 0, -1, 1, -2 ... become
/// 0, 1, 2, 3 ...
pub const fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// The inverse of [`zigzag`].
pub const fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

/// Writes bits into a caller-owned buffer.
pub struct BitWriter<'a> {
    buf: &'a mut [u8],
    scratch: u64,
    scratch_bits: u32,
    /// Bytes already flushed from the scratch word.
    flushed: usize,
    bits: u64,
}

impl<'a> BitWriter<'a> {
    /// A writer over `buf`. Its capacity is `buf.len() * 8` bits.
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self {
            buf,
            scratch: 0,
            scratch_bits: 0,
            flushed: 0,
            bits: 0,
        }
    }

    #[inline]
    fn capacity_bits(&self) -> u64 {
        self.buf.len() as u64 * 8
    }

    /// Writes the low `bits` bits of `value` (0 to 64). Higher bits must be zero.
    #[inline]
    pub fn write_bits(&mut self, value: u64, bits: u32) -> Result<(), BitError> {
        if bits > 64 || (bits < 64 && value >> bits != 0) {
            return Err(BitError::OutOfRange);
        }
        if self.bits + u64::from(bits) > self.capacity_bits() {
            return Err(BitError::Overrun);
        }
        if bits > 32 {
            self.push(value & 0xffff_ffff, 32);
            self.push(value >> 32, bits - 32);
        } else {
            self.push(value, bits);
        }
        Ok(())
    }

    #[inline]
    fn push(&mut self, value: u64, bits: u32) {
        if bits == 0 {
            return;
        }
        self.scratch |= value << self.scratch_bits;
        self.scratch_bits += bits;
        self.bits += u64::from(bits);
        if self.scratch_bits >= 32 {
            // The capacity check above guarantees these four bytes exist.
            let word = (self.scratch as u32).to_le_bytes();
            if let Some(dst) = self.buf.get_mut(self.flushed..self.flushed + 4) {
                dst.copy_from_slice(&word);
            }
            self.flushed += 4;
            self.scratch >>= 32;
            self.scratch_bits -= 32;
        }
    }

    #[inline]
    pub fn write_bool(&mut self, v: bool) -> Result<(), BitError> {
        self.write_bits(u64::from(v), 1)
    }

    /// Writes `v` in `min..=max` with the fewest bits that hold the range.
    #[inline]
    pub fn write_ranged_u32(&mut self, v: u32, min: u32, max: u32) -> Result<(), BitError> {
        if min > max || v < min || v > max {
            return Err(BitError::OutOfRange);
        }
        self.write_bits(u64::from(v - min), bits_for(u64::from(max - min)))
    }

    /// Writes an unsigned varint in 7-bit groups, each followed by a continue bit.
    #[inline]
    pub fn write_varuint(&mut self, mut v: u64) -> Result<(), BitError> {
        loop {
            let group = v & 0x7f;
            v >>= 7;
            self.write_bits(group, 7)?;
            self.write_bool(v != 0)?;
            if v == 0 {
                return Ok(());
            }
        }
    }

    /// Writes a signed varint: zig-zag, then 7-bit groups.
    #[inline]
    pub fn write_varint(&mut self, v: i64) -> Result<(), BitError> {
        self.write_varuint(zigzag(v))
    }

    /// Writes `v` clamped to `[min, max]`, quantised to `bits` bits (round to nearest).
    #[inline]
    pub fn write_quantized_f32(
        &mut self,
        v: f32,
        min: f32,
        max: f32,
        bits: u32,
    ) -> Result<(), BitError> {
        if bits == 0 || bits > 32 {
            return Err(BitError::OutOfRange);
        }
        self.write_bits(u64::from(quantize_f32(v, min, max, bits)), bits)
    }

    /// Writes a smallest-three quaternion with its width's bit count.
    pub fn write_quat(&mut self, q: QuantizedQuat) -> Result<(), BitError> {
        self.write_bits(q.bits, q.width.total_bits())
    }

    /// Pads with zero bits to the next byte boundary.
    pub fn align_to_byte(&mut self) -> Result<(), BitError> {
        let pad = ((8 - (self.bits % 8)) % 8) as u32;
        self.write_bits(0, pad)
    }

    /// Writes whole bytes; aligns to a byte first.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), BitError> {
        self.align_to_byte()?;
        if self.bits + bytes.len() as u64 * 8 > self.capacity_bits() {
            return Err(BitError::Overrun);
        }
        for &b in bytes {
            self.push(u64::from(b), 8);
        }
        Ok(())
    }

    #[inline]
    pub fn bits_written(&self) -> u64 {
        self.bits
    }

    /// Bytes the bits written so far occupy, rounded up.
    pub fn bytes_used(&self) -> usize {
        self.bits.div_ceil(8) as usize
    }

    /// Flushes the scratch word and returns the bytes used.
    pub fn finish(mut self) -> usize {
        let used = self.bytes_used();
        let mut at = self.flushed;
        while self.scratch_bits > 0 {
            if let Some(b) = self.buf.get_mut(at) {
                *b = self.scratch as u8;
            }
            at += 1;
            self.scratch >>= 8;
            self.scratch_bits = self.scratch_bits.saturating_sub(8);
        }
        used
    }
}

/// Reads bits written by [`BitWriter`].
pub struct BitReader<'a> {
    buf: &'a [u8],
    next_byte: usize,
    scratch: u64,
    scratch_bits: u32,
    remaining: u64,
}

impl<'a> BitReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            next_byte: 0,
            scratch: 0,
            scratch_bits: 0,
            remaining: buf.len() as u64 * 8,
        }
    }

    /// Tops the scratch word up to at least 57 bits, or to every bit left in the input.
    ///
    /// Away from the end it loads eight bytes as one little-endian word and keeps the whole
    /// bytes that fit (MATH-13); the bits of the next, partial byte land above `scratch_bits`
    /// too. They are the stream's own next bits, so the next refill ORs the same values over
    /// them, and `pull` never returns a bit at or above `scratch_bits`. Within eight bytes of
    /// the end it reads byte by byte, as the reader always did.
    #[inline]
    fn refill(&mut self) {
        if let Some(word) = self
            .buf
            .get(self.next_byte..)
            .and_then(<[u8]>::first_chunk::<8>)
        {
            let whole = (64 - self.scratch_bits) / 8;
            self.scratch |= u64::from_le_bytes(*word) << self.scratch_bits;
            self.scratch_bits += whole * 8;
            self.next_byte += whole as usize;
            return;
        }
        while self.scratch_bits <= 56 {
            let Some(&b) = self.buf.get(self.next_byte) else {
                return;
            };
            self.scratch |= u64::from(b) << self.scratch_bits;
            self.scratch_bits += 8;
            self.next_byte += 1;
        }
    }

    /// Takes `bits` (1 to 32) bits the caller has checked are left.
    #[inline]
    fn pull(&mut self, bits: u32) -> u64 {
        if bits == 0 {
            return 0;
        }
        if self.scratch_bits < bits {
            self.refill();
        }
        let v = self.scratch & mask(bits);
        self.scratch >>= bits;
        self.scratch_bits -= bits;
        self.remaining -= u64::from(bits);
        v
    }

    /// Reads `bits` bits (0 to 64).
    #[inline]
    pub fn read_bits(&mut self, bits: u32) -> Result<u64, BitError> {
        if bits > 64 {
            return Err(BitError::OutOfRange);
        }
        if u64::from(bits) > self.remaining {
            return Err(BitError::Overrun);
        }
        if bits > 32 {
            let lo = self.pull(32);
            let hi = self.pull(bits - 32);
            Ok(lo | (hi << 32))
        } else {
            Ok(self.pull(bits))
        }
    }

    #[inline]
    pub fn read_bool(&mut self) -> Result<bool, BitError> {
        Ok(self.read_bits(1)? != 0)
    }

    /// Reads a value written by [`BitWriter::write_ranged_u32`] with the same range.
    #[inline]
    pub fn read_ranged_u32(&mut self, min: u32, max: u32) -> Result<u32, BitError> {
        if min > max {
            return Err(BitError::OutOfRange);
        }
        let raw = self.read_bits(bits_for(u64::from(max - min)))?;
        let v = u64::from(min) + raw;
        if v > u64::from(max) {
            return Err(BitError::OutOfRange);
        }
        Ok(v as u32)
    }

    /// Reads an unsigned varint. More than ten groups is malformed.
    #[inline]
    pub fn read_varuint(&mut self) -> Result<u64, BitError> {
        let mut v = 0u64;
        for group in 0..10u32 {
            let bits = self.read_bits(7)?;
            let shift = group * 7;
            if shift == 63 && bits > 1 {
                return Err(BitError::OutOfRange);
            }
            v |= bits << shift;
            if !self.read_bool()? {
                return Ok(v);
            }
        }
        Err(BitError::OutOfRange)
    }

    #[inline]
    pub fn read_varint(&mut self) -> Result<i64, BitError> {
        Ok(unzigzag(self.read_varuint()?))
    }

    /// Reads a value written by [`BitWriter::write_quantized_f32`] with the same range and bits.
    #[inline]
    pub fn read_quantized_f32(&mut self, min: f32, max: f32, bits: u32) -> Result<f32, BitError> {
        if bits == 0 || bits > 32 {
            return Err(BitError::OutOfRange);
        }
        let q = self.read_bits(bits)? as u32;
        Ok(dequantize_f32(q, min, max, bits))
    }

    /// Reads a smallest-three quaternion of `width`.
    pub fn read_quat(&mut self, width: QuatBits) -> Result<QuantizedQuat, BitError> {
        Ok(QuantizedQuat {
            bits: self.read_bits(width.total_bits())?,
            width,
        })
    }

    /// Skips to the next byte boundary.
    pub fn align_to_byte(&mut self) -> Result<(), BitError> {
        let consumed = self.buf.len() as u64 * 8 - self.remaining;
        let pad = ((8 - (consumed % 8)) % 8) as u32;
        self.read_bits(pad).map(|_| ())
    }

    /// Reads `out.len()` whole bytes; aligns to a byte first.
    pub fn read_bytes(&mut self, out: &mut [u8]) -> Result<(), BitError> {
        self.align_to_byte()?;
        if out.len() as u64 * 8 > self.remaining {
            return Err(BitError::Overrun);
        }
        for b in out {
            *b = self.pull(8) as u8;
        }
        Ok(())
    }

    #[inline]
    pub fn bits_remaining(&self) -> u64 {
        self.remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, StreamId};

    #[test]
    fn random_streams_round_trip_bit_exactly() {
        let mut rng = Rng::stream(11, StreamId::from_name("bits"));
        for _ in 0..200 {
            let mut items = Vec::new();
            for _ in 0..rng.range_u32(1..64) {
                let bits = rng.range_u32(0..65);
                let value = if bits == 0 {
                    0
                } else {
                    rng.next_u64() & mask(bits)
                };
                items.push((value, bits));
            }
            let mut buf = [0u8; 600];
            let mut w = BitWriter::new(&mut buf);
            for &(v, b) in &items {
                w.write_bits(v, b).unwrap();
            }
            let total = w.bits_written();
            let used = w.finish();
            assert_eq!(used as u64, total.div_ceil(8));
            let mut r = BitReader::new(&buf[..used]);
            for &(v, b) in &items {
                assert_eq!(r.read_bits(b).unwrap(), v);
            }
            assert!(r.bits_remaining() < 8);
        }
    }

    #[test]
    fn helpers_round_trip_and_bounds_are_checked() {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        w.write_ranged_u32(150, 0, 150).unwrap();
        w.write_varint(-3).unwrap();
        w.write_varint(i64::MIN).unwrap();
        w.write_varuint(u64::MAX).unwrap();
        w.write_bool(true).unwrap();
        w.write_quantized_f32(0.25, -1.0, 1.0, 12).unwrap();
        w.write_bytes(b"hi").unwrap();
        assert_eq!(w.write_ranged_u32(151, 0, 150), Err(BitError::OutOfRange));
        assert_eq!(w.write_bits(4, 2), Err(BitError::OutOfRange));
        let used = w.finish();
        let mut r = BitReader::new(&buf[..used]);
        assert_eq!(r.read_ranged_u32(0, 150).unwrap(), 150);
        assert_eq!(r.read_varint().unwrap(), -3);
        assert_eq!(r.read_varint().unwrap(), i64::MIN);
        assert_eq!(r.read_varuint().unwrap(), u64::MAX);
        assert!(r.read_bool().unwrap());
        let f = r.read_quantized_f32(-1.0, 1.0, 12).unwrap();
        assert!((f - 0.25).abs() <= 2.0 / 4095.0);
        let mut hi = [0u8; 2];
        r.read_bytes(&mut hi).unwrap();
        assert_eq!(&hi, b"hi");
        assert_eq!(r.read_bits(8), Err(BitError::Overrun));
    }

    #[test]
    fn a_full_buffer_and_garbage_input_never_panic() {
        let mut buf = [0u8; 3];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(0x3f_ffff, 22).unwrap();
        assert_eq!(w.write_bits(0, 3), Err(BitError::Overrun));
        w.write_bits(1, 2).unwrap();
        assert_eq!(w.finish(), 3);
        let mut rng = Rng::stream(3, StreamId::from_name("garbage"));
        for _ in 0..500 {
            let len = rng.range_u32(0..24) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            let mut r = BitReader::new(&bytes);
            while r.read_varuint().is_ok() {}
            let mut r = BitReader::new(&bytes);
            let _ = r.read_ranged_u32(5, 9);
            let _ = r.read_quat(QuatBits::W47);
        }
    }

    /// The reader as it was before MATH-13, refilling one byte at a time: the reference the
    /// word refill must match bit for bit, results, errors and `bits_remaining` alike.
    mod byte_reader {
        use super::*;

        pub struct ByteReader<'a> {
            buf: &'a [u8],
            next_byte: usize,
            scratch: u64,
            scratch_bits: u32,
            remaining: u64,
        }

        impl<'a> ByteReader<'a> {
            pub fn new(buf: &'a [u8]) -> Self {
                Self {
                    buf,
                    next_byte: 0,
                    scratch: 0,
                    scratch_bits: 0,
                    remaining: buf.len() as u64 * 8,
                }
            }

            fn refill(&mut self) {
                while self.scratch_bits <= 56 {
                    let Some(&b) = self.buf.get(self.next_byte) else {
                        return;
                    };
                    self.scratch |= u64::from(b) << self.scratch_bits;
                    self.scratch_bits += 8;
                    self.next_byte += 1;
                }
            }

            fn pull(&mut self, bits: u32) -> u64 {
                if bits == 0 {
                    return 0;
                }
                self.refill();
                let v = self.scratch & mask(bits);
                self.scratch >>= bits;
                self.scratch_bits -= bits;
                self.remaining -= u64::from(bits);
                v
            }

            pub fn read_bits(&mut self, bits: u32) -> Result<u64, BitError> {
                if bits > 64 {
                    return Err(BitError::OutOfRange);
                }
                if u64::from(bits) > self.remaining {
                    return Err(BitError::Overrun);
                }
                if bits > 32 {
                    let lo = self.pull(32);
                    let hi = self.pull(bits - 32);
                    Ok(lo | (hi << 32))
                } else {
                    Ok(self.pull(bits))
                }
            }

            pub fn read_bool(&mut self) -> Result<bool, BitError> {
                Ok(self.read_bits(1)? != 0)
            }

            pub fn read_ranged_u32(&mut self, min: u32, max: u32) -> Result<u32, BitError> {
                if min > max {
                    return Err(BitError::OutOfRange);
                }
                let raw = self.read_bits(bits_for(u64::from(max - min)))?;
                let v = u64::from(min) + raw;
                if v > u64::from(max) {
                    return Err(BitError::OutOfRange);
                }
                Ok(v as u32)
            }

            pub fn read_varuint(&mut self) -> Result<u64, BitError> {
                let mut v = 0u64;
                for group in 0..10u32 {
                    let bits = self.read_bits(7)?;
                    let shift = group * 7;
                    if shift == 63 && bits > 1 {
                        return Err(BitError::OutOfRange);
                    }
                    v |= bits << shift;
                    if !self.read_bool()? {
                        return Ok(v);
                    }
                }
                Err(BitError::OutOfRange)
            }

            pub fn read_varint(&mut self) -> Result<i64, BitError> {
                Ok(unzigzag(self.read_varuint()?))
            }

            pub fn read_quantized_f32(
                &mut self,
                min: f32,
                max: f32,
                bits: u32,
            ) -> Result<f32, BitError> {
                if bits == 0 || bits > 32 {
                    return Err(BitError::OutOfRange);
                }
                let q = self.read_bits(bits)? as u32;
                Ok(dequantize_f32(q, min, max, bits))
            }

            pub fn read_quat(&mut self, width: QuatBits) -> Result<QuantizedQuat, BitError> {
                Ok(QuantizedQuat {
                    bits: self.read_bits(width.total_bits())?,
                    width,
                })
            }

            pub fn align_to_byte(&mut self) -> Result<(), BitError> {
                let consumed = self.buf.len() as u64 * 8 - self.remaining;
                let pad = ((8 - (consumed % 8)) % 8) as u32;
                self.read_bits(pad).map(|_| ())
            }

            pub fn read_bytes(&mut self, out: &mut [u8]) -> Result<(), BitError> {
                self.align_to_byte()?;
                if out.len() as u64 * 8 > self.remaining {
                    return Err(BitError::Overrun);
                }
                for b in out {
                    *b = self.pull(8) as u8;
                }
                Ok(())
            }

            pub fn bits_remaining(&self) -> u64 {
                self.remaining
            }
        }
    }

    use byte_reader::ByteReader;

    fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
        (0..len).map(|_| rng.next_u32() as u8).collect()
    }

    #[test]
    fn every_width_at_every_offset_matches_the_byte_reader() {
        // Every read width (0 to 64, and the out-of-range 65) after every prefix of 0 to 127
        // bits, over inputs of every length up to 24 bytes, so reads start and end inside the
        // word path, across its edge into the byte tail, inside the tail and past the end.
        let mut rng = Rng::stream(13, StreamId::from_name("bits_offsets"));
        for len in 0..=24usize {
            let bytes = random_bytes(&mut rng, len);
            for offset in 0..128u32 {
                for width in 0..=65u32 {
                    let mut new = BitReader::new(&bytes);
                    let mut old = ByteReader::new(&bytes);
                    // The prefix in reads of up to 64 bits, then the read under test, then
                    // reads of the same width until both readers fail.
                    let mut left = offset;
                    while left > 0 {
                        let step = left.min(64);
                        assert_eq!(new.read_bits(step), old.read_bits(step));
                        left -= step;
                    }
                    loop {
                        let got = new.read_bits(width);
                        assert_eq!(got, old.read_bits(width), "len {len} at {offset} w {width}");
                        assert_eq!(new.bits_remaining(), old.bits_remaining());
                        if got.is_err() || width == 0 {
                            break;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn random_read_sequences_match_the_byte_reader() {
        // Seeded sequences of every read on random input of 0 to 80 bytes (well-formed and
        // garbage alike), and on real writer output cut short at every length: each result,
        // each error and the bits left after every call agree.
        let mut rng = Rng::stream(17, StreamId::from_name("bits_sequences"));
        let mut inputs: Vec<Vec<u8>> = Vec::new();
        for _ in 0..3_000 {
            let len = rng.range_u32(0..81) as usize;
            inputs.push(random_bytes(&mut rng, len));
        }
        for _ in 0..40 {
            let mut buf = [0u8; 96];
            let mut w = BitWriter::new(&mut buf);
            for _ in 0..rng.range_u32(1..40) {
                match rng.range_u32(0..4) {
                    0 => w.write_varint(rng.next_u64() as i64 >> rng.range_u32(0..64)),
                    1 => w.write_bytes(&[rng.next_u32() as u8; 3]),
                    2 => w.write_ranged_u32(rng.range_u32(0..100), 0, 99),
                    _ => {
                        let bits = rng.range_u32(0..65);
                        w.write_bits(rng.next_u64() & mask(bits), bits)
                    }
                }
                .ok();
            }
            let used = w.finish();
            for cut in 0..=used {
                inputs.push(buf[..cut].to_vec());
            }
        }
        for bytes in &inputs {
            let seed = rng.next_u64();
            let mut new = BitReader::new(bytes);
            let mut old = ByteReader::new(bytes);
            let mut ops = Rng::stream(seed, StreamId::from_name("bits_ops"));
            for _ in 0..200 {
                let op = ops.range_u32(0..9);
                match op {
                    0 => {
                        let bits = ops.range_u32(0..67);
                        assert_eq!(new.read_bits(bits), old.read_bits(bits));
                    }
                    1 => assert_eq!(new.read_bool(), old.read_bool()),
                    2 => assert_eq!(new.read_varuint(), old.read_varuint()),
                    3 => assert_eq!(new.read_varint(), old.read_varint()),
                    4 => {
                        let (a, b) = (ops.next_u32() >> ops.range_u32(0..32), ops.next_u32());
                        assert_eq!(new.read_ranged_u32(a, b), old.read_ranged_u32(a, b));
                    }
                    5 => {
                        let bits = ops.range_u32(0..34);
                        let got = new.read_quantized_f32(-2.0, 3.0, bits).map(f32::to_bits);
                        let want = old.read_quantized_f32(-2.0, 3.0, bits).map(f32::to_bits);
                        assert_eq!(got, want);
                    }
                    6 => {
                        let width = [QuatBits::W29, QuatBits::W32, QuatBits::W47]
                            [ops.range_u32(0..3) as usize];
                        assert_eq!(new.read_quat(width), old.read_quat(width));
                    }
                    7 => assert_eq!(new.align_to_byte(), old.align_to_byte()),
                    _ => {
                        let n = ops.range_u32(0..12) as usize;
                        let (mut a, mut b) = ([0xa5u8; 12], [0xa5u8; 12]);
                        assert_eq!(new.read_bytes(&mut a[..n]), old.read_bytes(&mut b[..n]));
                        assert_eq!(a, b);
                    }
                }
                assert_eq!(new.bits_remaining(), old.bits_remaining(), "op {op}");
            }
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // A coarse speed check on wall time; not sim code.
    fn writing_a_million_ranged_values_is_quick() {
        let mut buf = vec![0u8; 1_000_000 * 10 / 8 + 8];
        let start = std::time::Instant::now();
        let mut w = BitWriter::new(&mut buf);
        for i in 0..1_000_000u32 {
            w.write_ranged_u32(i & 1023, 0, 1023).unwrap();
        }
        let used = w.finish();
        let elapsed = start.elapsed();
        assert_eq!(used, 1_250_000);
        // The spec's 1.5 ms target is for optimised builds; debug builds get a loose bound.
        assert!(elapsed.as_secs_f64() < 2.0, "{elapsed:?}");
    }
}
