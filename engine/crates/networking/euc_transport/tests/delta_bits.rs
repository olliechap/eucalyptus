//! Bitwise deltas (TRAN-22): `encode_delta_bits` writes, from two encodings, exactly what
//! decoding both and calling `encode_delta` writes, or fails where that fails, for every pair of
//! bit strings; which types have one; and the bound under which a quantised float qualifies.

use euc_math::quant::{dequantize_f32, quantize_f32};
use euc_math::{Rng, StreamId};
use euc_reflect::Reflect;
use euc_transport::{BitError, BitReader, BitWriter, FieldCodec, NetCodec};

const CASES: usize = 10_000;

fn rng(name: &str) -> Rng {
    Rng::stream(22, StreamId::from_name(name))
}

/// What a path wrote, and the bits it left unread in each encoding.
type Outcome = Result<(Vec<u8>, u64, u64, u64), BitError>;

fn finish(w: BitWriter<'_>, base: &BitReader<'_>, target: &BitReader<'_>) -> (u64, u64, u64) {
    (
        w.bits_written(),
        base.bits_remaining(),
        target.bits_remaining(),
    )
}

/// The delta by value: decode the base, decode the target, `encode_delta`.
fn by_value<T: NetCodec>(base: &[u8], target: &[u8]) -> Outcome {
    let mut buf = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
    let (mut rb, mut rt) = (BitReader::new(base), BitReader::new(target));
    let mut w = BitWriter::new(&mut buf);
    let b = T::decode(&mut rb)?;
    let t = T::decode(&mut rt)?;
    t.encode_delta(&b, &mut w)?;
    let (bits, left_b, left_t) = finish(w, &rb, &rt);
    buf.truncate((bits as usize).div_ceil(8));
    Ok((buf, bits, left_b, left_t))
}

/// The delta from the two encodings' bits.
fn by_bits<T: NetCodec>(base: &[u8], target: &[u8]) -> Outcome {
    let mut buf = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
    let (mut rb, mut rt) = (BitReader::new(base), BitReader::new(target));
    let mut w = BitWriter::new(&mut buf);
    T::encode_delta_bits(&mut rb, &mut rt, &mut w)?;
    let (bits, left_b, left_t) = finish(w, &rb, &rt);
    buf.truncate((bits as usize).div_ceil(8));
    Ok((buf, bits, left_b, left_t))
}

fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.next_u32() as u8).collect()
}

/// Random bytes that decode as a `T`: an encoding of a uniformly random value.
fn random_encoding<T: NetCodec>(rng: &mut Rng) -> Vec<u8> {
    let len = (T::MAX_BITS as usize).div_ceil(8);
    loop {
        let bytes = random_bytes(rng, len);
        if T::decode(&mut BitReader::new(&bytes)).is_ok() {
            return bytes;
        }
    }
}

/// Both paths over one pair; returns whether the pair decoded.
fn same<T: NetCodec + std::fmt::Debug>(name: &str, base: &[u8], target: &[u8]) -> bool {
    let (value, bits) = (by_value::<T>(base, target), by_bits::<T>(base, target));
    assert_eq!(
        value, bits,
        "{name}: by value, then from bits, for base {base:02x?} and target {target:02x?}"
    );
    value.is_ok()
}

/// The equivalence, for a type with a bitwise delta: over pairs of values (unrelated, equal,
/// and differing in one bit, so in one field), over random bit strings of `MAX_BITS`, valid or
/// not, and over encodings cut short.
fn agree<T: NetCodec + std::fmt::Debug>(name: &str) {
    assert!(
        T::DELTA_BITS,
        "{name} has no bitwise delta: {}",
        T::DELTA_BITS_WHY
    );
    let mut rng = rng(name);
    let len = (T::MAX_BITS as usize).div_ceil(8);
    let (mut decoded, mut refused) = (0usize, 0usize);
    for case in 0..CASES {
        // Values.
        let base = random_encoding::<T>(&mut rng);
        let target = random_encoding::<T>(&mut rng);
        assert!(same::<T>(name, &base, &target));
        assert!(same::<T>(name, &base, &base));
        if T::MAX_BITS > 0 {
            let mut one = base.clone();
            let bit = rng.range_u32(0..T::MAX_BITS) as usize;
            one[bit / 8] ^= 1 << (bit % 8);
            same::<T>(name, &base, &one);
            same::<T>(name, &one, &base);
        }
        // Any bit strings.
        let (a, b) = (random_bytes(&mut rng, len), random_bytes(&mut rng, len));
        if same::<T>(name, &a, &b) {
            decoded += 1;
        } else {
            refused += 1;
        }
        // A valid encoding against any bit string, each way round.
        same::<T>(name, &base, &b);
        same::<T>(name, &a, &target);
        // Cut short.
        if len > 0 && case % 16 == 0 {
            let cut = rng.range_u32(0..len as u32) as usize;
            same::<T>(name, &base[..cut], &target);
            same::<T>(name, &base, &target[..cut]);
        }
    }
    assert!(decoded > 0, "{name}: no random pair decoded");
    let _ = refused;
}

// ---------- Fixtures ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, NetCodec)]
enum Mode {
    #[default]
    Walk,
    Run,
    Crouch,
    Slide,
    Fall,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, NetCodec)]
enum Solo {
    #[default]
    Only,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, NetCodec, Reflect)]
enum Pair {
    #[default]
    Right,
    Left,
}

/// Every kind of qualifying field.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Mixed {
    #[net(range = 0..=150)]
    health: u8,
    #[net(bits = 12)]
    ammo: u16,
    #[net(range = -512.0..=512.0, precision = 0.01)]
    x: f32,
    #[net(range = -1.0..=1.0, bits = 8)]
    aim: f32,
    #[net(range = -1000..=1000)]
    score: i32,
    alive: bool,
    kills: u32,
    mode: Mode,
    lean: i8,
    slope: i16,
    stamp: u64,
    slot: u8,
    wide: u16,
    solo: Solo,
}

/// One keyed field: one flag, then the field.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneKeyed {
    #[net(range = 0..=5)]
    a: u8,
}

/// One keyed float.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneFloat {
    #[net(range = -4.0..=4.0, bits = 16)]
    a: f32,
}

/// One unkeyed field: the field's own delta.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneInner(u16);

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneBool {
    on: bool,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneEnum {
    mode: Mode,
}

/// One unkeyed field that is itself a struct with a bitwise delta.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Wrapper {
    inner: Mixed,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Empty {}

/// A skipped field is not sent on either path.
#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct Skipped {
    a: u8,
    #[reflect(skip)]
    local: f32,
    side: Pair,
}

/// The shape of the gameplay pawn: ranged floats, an enum and flags.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct PawnLike {
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    x: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    y: f32,
    #[net(range = -4.0..=3.999_877_929_687_5, bits = 16)]
    yaw: f32,
    mode: Mode,
    grounded: bool,
}

// The opt-in compiles for types that have one.
euc_transport::assert_delta_bits!(Mixed, PawnLike, Wrapper);

// Types with no bitwise delta.

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct RawFloat {
    a: f32,
    b: u8,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneRawFloat {
    a: f32,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Varint {
    a: i32,
    b: u8,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Varint64 {
    a: i64,
    b: bool,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Nested {
    a: OneKeyed,
    b: u8,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Vector {
    v: euc_math::Vec3,
    b: bool,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
enum Fielded {
    A,
    B(u8),
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct HoldsFielded {
    f: Fielded,
    b: bool,
}

/// Too many bits for its range: past the bound.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct WideFloat {
    #[net(range = -2048.0..=2048.0, bits = 23)]
    x: f32,
    b: bool,
}

/// A hand-written codec: it never has a bitwise delta unless its author writes one.
#[derive(Clone, Debug, PartialEq)]
struct Hand(u8);

// A field of a derived type below, so it says it holds no entity reference (REPL-38).
euc_transport::no_entity_refs!(Hand);

impl NetCodec for Hand {
    const MAX_BITS: u32 = 8;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(u64::from(self.0), 8)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Hand(r.read_bits(8)? as u8))
    }
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct HoldsHand {
    h: Hand,
    b: bool,
}

// ---------- Which types qualify ----------

fn has<T: NetCodec>() -> bool {
    T::DELTA_BITS
}

fn word<T: NetCodec>() -> bool {
    T::WORD.is_some()
}

#[test]
fn which_types_have_a_bitwise_delta() {
    assert!(has::<bool>() && word::<bool>());
    assert!(has::<u8>() && has::<u16>() && has::<u32>() && has::<u64>());
    assert!(word::<u8>() && word::<u16>() && word::<u32>() && word::<u64>());
    assert!(has::<i8>() && has::<i16>() && word::<i8>() && word::<i16>());
    assert!(has::<Mode>() && has::<Solo>() && has::<Pair>());
    assert!(word::<Mode>() && word::<Solo>() && word::<Pair>());
    assert!(has::<OneFloat>() && has::<OneBool>() && has::<OneEnum>() && has::<Empty>());
    assert!(has::<Mixed>() && has::<PawnLike>() && has::<OneKeyed>() && has::<OneInner>());
    assert!(has::<Wrapper>() && has::<Skipped>());
    // Never a word: `-0.0 == 0.0` and `NaN != NaN`, varints, vectors, structs, hand-written.
    assert!(!word::<f32>() && !has::<f32>());
    assert!(!word::<i32>() && !has::<i32>());
    assert!(!word::<i64>() && !has::<i64>());
    assert!(!word::<euc_math::Vec3>() && !has::<euc_math::Vec3>());
    assert!(!word::<Mixed>() && !word::<OneKeyed>() && !word::<OneInner>());
    assert!(!word::<Hand>() && !has::<Hand>());
    assert!(!word::<Fielded>() && !has::<Fielded>());
    assert!(!has::<RawFloat>() && !has::<OneRawFloat>());
    assert!(!has::<Varint>() && !has::<Varint64>());
    assert!(!has::<Nested>() && !has::<Vector>());
    assert!(!has::<HoldsFielded>() && !has::<HoldsHand>());
    assert!(!has::<WideFloat>());
}

#[test]
fn a_type_without_one_says_which_field_and_why() {
    assert_eq!(Mixed::DELTA_BITS_WHY, "");
    assert_eq!(Mode::DELTA_BITS_WHY, "");
    assert_eq!(<u8 as NetCodec>::DELTA_BITS_WHY, "");
    for (why, field) in [
        (
            RawFloat::DELTA_BITS_WHY,
            "`RawFloat` has no bitwise delta: field `a`: its type is not",
        ),
        (
            Varint::DELTA_BITS_WHY,
            "`Varint` has no bitwise delta: field `a`: its type is not",
        ),
        (
            Nested::DELTA_BITS_WHY,
            "`Nested` has no bitwise delta: field `a`: its type is not",
        ),
        (
            OneRawFloat::DELTA_BITS_WHY,
            "`OneRawFloat` has no bitwise delta: field `a`: its type has no bitwise delta",
        ),
        (
            WideFloat::DELTA_BITS_WHY,
            "`WideFloat` has no bitwise delta: field `x`: a quantised value of",
        ),
        (
            Fielded::DELTA_BITS_WHY,
            "`Fielded` has no bitwise delta: it is an enum with fields",
        ),
        (
            Hand::DELTA_BITS_WHY,
            "this type's `NetCodec` is not derived",
        ),
    ] {
        assert!(why.starts_with(field), "{why}");
    }
}

/// Without a bitwise delta the method refuses: an error, never a panic, nothing written.
#[test]
fn a_type_without_one_refuses() {
    fn refused<T: NetCodec>() {
        let bytes = vec![0u8; (T::MAX_BITS as usize).div_ceil(8) + 8];
        let mut out = vec![0u8; 64];
        let mut w = BitWriter::new(&mut out);
        let got = T::encode_delta_bits(
            &mut BitReader::new(&bytes),
            &mut BitReader::new(&bytes),
            &mut w,
        );
        assert_eq!(got, Err(BitError::OutOfRange));
        assert_eq!(w.bits_written(), 0);
    }
    refused::<Hand>();
    refused::<f32>();
    refused::<i32>();
    refused::<RawFloat>();
    refused::<OneRawFloat>();
    refused::<Nested>();
    refused::<Fielded>();
    refused::<HoldsHand>();
    refused::<WideFloat>();
}

// ---------- The equivalence ----------

#[test]
fn both_paths_write_the_same_bits_or_fail_alike() {
    agree::<bool>("bool");
    agree::<u8>("u8");
    agree::<u16>("u16");
    agree::<u32>("u32");
    agree::<u64>("u64");
    agree::<i8>("i8");
    agree::<i16>("i16");
    agree::<Mode>("Mode");
    agree::<Solo>("Solo");
    agree::<Pair>("Pair");
    agree::<Mixed>("Mixed");
    agree::<PawnLike>("PawnLike");
    agree::<OneKeyed>("OneKeyed");
    agree::<OneFloat>("OneFloat");
    agree::<OneInner>("OneInner");
    agree::<OneBool>("OneBool");
    agree::<OneEnum>("OneEnum");
    agree::<Wrapper>("Wrapper");
    agree::<Empty>("Empty");
    agree::<Skipped>("Skipped");
}

/// The checks `decode` makes are made before anything is written: a ranged integer past its
/// span or an enum index past its last variant, in the base or in the target, refuses the pair
/// with nothing written, although earlier fields differ.
fn refuses_before_writing<T: NetCodec + std::fmt::Debug>(name: &str) {
    let mut rng = rng(name);
    let len = (T::MAX_BITS as usize).div_ceil(8);
    let (mut bad_base, mut bad_target) = (0, 0);
    for _ in 0..CASES {
        let (base, target) = (random_bytes(&mut rng, len), random_bytes(&mut rng, len));
        let base_ok = T::decode(&mut BitReader::new(&base)).is_ok();
        let target_ok = T::decode(&mut BitReader::new(&target)).is_ok();
        if base_ok && target_ok {
            continue;
        }
        bad_base += usize::from(!base_ok);
        bad_target += usize::from(base_ok && !target_ok);
        let mut out = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
        let mut w = BitWriter::new(&mut out);
        let got = T::encode_delta_bits(
            &mut BitReader::new(&base),
            &mut BitReader::new(&target),
            &mut w,
        );
        assert_eq!(got, Err(BitError::OutOfRange), "{name}");
        assert_eq!(w.bits_written(), 0, "{name}: written before the refusal");
        assert_eq!(by_value::<T>(&base, &target), Err(BitError::OutOfRange));
    }
    assert!(
        bad_base > 0 && bad_target > 0,
        "{name}: no refused encoding drawn"
    );
}

#[test]
fn an_encoding_decode_refuses_is_refused_before_any_write() {
    // `OneKeyed`: 0..=5 in 3 bits. `Mode`: 5 variants in 3 bits. The others hold one of the
    // two after fields that always decode, so a path that wrote as it read would have written.
    refuses_before_writing::<OneKeyed>("OneKeyed");
    refuses_before_writing::<Mode>("Mode");
    refuses_before_writing::<OneEnum>("OneEnum");
    refuses_before_writing::<PawnLike>("PawnLike");
    refuses_before_writing::<Mixed>("Mixed");
    refuses_before_writing::<Wrapper>("Wrapper");
}

/// `-0.0` and `0.0` are equal values with different bits, and a NaN differs from itself: why
/// a raw `f32` field can never be compared as bits.
#[test]
fn a_raw_float_is_not_its_bits() {
    let (zero, minus) = (RawFloat { a: 0.0, b: 1 }, RawFloat { a: -0.0, b: 1 });
    assert_eq!(zero, minus);
    assert_ne!(zero.a.to_bits(), minus.a.to_bits());
    let nan = RawFloat { a: f32::NAN, b: 1 };
    assert_ne!(nan, nan.clone());
}

// ---------- The float bound ----------

/// A one-float type over a range, with what the derive made of it.
macro_rules! edge {
    ($name:ident, [$($net:tt)*], $ok:expr) => {
        #[derive(Clone, Debug, PartialEq, NetCodec)]
        struct $name {
            #[net($($net)*)]
            v: f32,
            pad: bool,
        }
        impl $name {
            /// Whether the bound should pass it.
            const EXPECT: bool = $ok;
        }
    };
}

// Centred power-of-two grids, as the gameplay components use.
edge!(Pos21, [range = -1024.0..=1023.9990234375, bits = 21], true);
edge!(Vel16, [range = -64.0..=63.998046875, bits = 16], true);
edge!(Yaw16, [range = -4.0..=3.999_877_929_687_5, bits = 16], true);
edge!(Vel18, [range = -512.0..=511.99609375, bits = 18], true);
// The widest a centred range can pass at, and one bit past it.
edge!(Centred22, [range = -1024.0..=1024.0, bits = 22], true);
edge!(Centred23, [range = -1024.0..=1024.0, bits = 23], false);
edge!(
    Max22,
    [range = -3.4028235e38..=3.4028235e38, bits = 22],
    true
);
edge!(
    Max23,
    [range = -3.4028235e38..=3.4028235e38, bits = 23],
    false
);
// Not centred on zero: the magnitude counts, not the width.
edge!(Off10, [range = 1000.0..=1001.0, bits = 10], true);
edge!(Off11, [range = 1000.0..=1001.0, bits = 11], true);
edge!(Off12, [range = 1000.0..=1001.0, bits = 12], false);
edge!(OneSided21, [range = 0.0..=1.0, bits = 21], true);
edge!(OneSided22, [range = 0.0..=1.0, bits = 22], false);
edge!(Negative20, [range = -300.0..=-100.0, bits = 20], true);
// A negative zero end.
edge!(MinusZero, [range = -0.0..=1.0, bits = 20], true);
// `precision` chooses the bits.
edge!(Prec, [range = -2048.0..=2048.0, precision = 0.01], true);
edge!(
    PrecFine,
    [range = -512.0..=512.0, precision = 0.0001],
    false
);
edge!(Unit8, [range = -1.0..=1.0, bits = 8], true);
edge!(Bit1, [range = 0.0..=1.0, bits = 1], true);
// Small but normal: the bound scales. Below 2^-126 an `f32`'s ulp stops shrinking, so a
// subnormal range's steps are finer than `f32` can hold.
edge!(Small20, [range = 0.0..=1e-30, bits = 20], true);
edge!(Subnormal20, [range = 0.0..=1e-40, bits = 20], false);
// At a few bits its steps are whole ulps again.
edge!(Subnormal4, [range = 0.0..=1e-40, bits = 4], true);
edge!(NearFloor, [range = 0.0..=2e-38, bits = 20], true);
edge!(NearFloor22, [range = 0.0..=2e-38, bits = 22], false);

/// The derive's verdict on every edge is the table's.
#[test]
fn the_bound_decides_each_edge() {
    macro_rules! check {
        ($($name:ident),*) => {$(
            assert_eq!(has::<$name>(), $name::EXPECT, stringify!($name));
        )*};
    }
    check!(
        Pos21,
        Vel16,
        Yaw16,
        Vel18,
        Centred22,
        Centred23,
        Max22,
        Max23,
        Off10,
        Off11,
        Off12,
        OneSided21,
        OneSided22,
        Negative20,
        MinusZero,
        Prec,
        PrecFine,
        Unit8,
        Bit1,
        Small20,
        Subnormal20,
        Subnormal4,
        NearFloor,
        NearFloor22
    );
}

fn float_of<T: NetCodec>() -> (f32, f32, u32) {
    match T::NET_PLAN.expect("derived").variants[0][0] {
        FieldCodec::FloatRange { min, max, bits } => (min, max, bits),
        other => panic!("not a ranged float: {other:?}"),
    }
}

/// Every quantised value survives `dequantize` then `quantize`: what makes "bits differ, copy
/// bits" the value path's test and write. Every `q`, at every passing entry.
fn every_q_round_trips<T: NetCodec>(name: &str) {
    assert!(has::<T>(), "{name}");
    let (min, max, bits) = float_of::<T>();
    let steps = (1u64 << bits) - 1;
    for q in 0..=steps {
        let q = q as u32;
        let back = quantize_f32(dequantize_f32(q, min, max, bits), min, max, bits);
        assert_eq!(back, q, "{name}: {min:?}..={max:?} at {bits} bits");
    }
}

#[test]
fn a_float_within_the_bound_round_trips_at_every_step() {
    every_q_round_trips::<Pos21>("Pos21");
    every_q_round_trips::<Vel16>("Vel16");
    every_q_round_trips::<Yaw16>("Yaw16");
    every_q_round_trips::<Vel18>("Vel18");
    every_q_round_trips::<Centred22>("Centred22");
    every_q_round_trips::<Max22>("Max22");
    every_q_round_trips::<Off10>("Off10");
    every_q_round_trips::<Off11>("Off11");
    every_q_round_trips::<OneSided21>("OneSided21");
    every_q_round_trips::<Negative20>("Negative20");
    every_q_round_trips::<MinusZero>("MinusZero");
    every_q_round_trips::<Prec>("Prec");
    every_q_round_trips::<Unit8>("Unit8");
    every_q_round_trips::<Bit1>("Bit1");
    every_q_round_trips::<Small20>("Small20");
    every_q_round_trips::<NearFloor>("NearFloor");
    every_q_round_trips::<Subnormal4>("Subnormal4");
}

/// The subnormal range the floor exists for does lose steps: without the floor the bound would
/// pass it and the bitwise path would be wrong.
#[test]
fn a_subnormal_range_loses_steps() {
    let (min, max, bits) = float_of::<Subnormal20>();
    let steps = (1u64 << bits) - 1;
    let lost = (0..=steps)
        .filter(|&q| {
            quantize_f32(dequantize_f32(q as u32, min, max, bits), min, max, bits) != q as u32
        })
        .count();
    assert!(
        lost > 0,
        "a subnormal range at 20 bits round-trips after all"
    );
}

/// Both paths agree for the edge types too, the passing ones.
#[test]
fn the_edge_types_agree_on_both_paths() {
    agree::<Pos21>("Pos21");
    agree::<Centred22>("Centred22");
    agree::<Max22>("Max22");
    agree::<Off11>("Off11");
    agree::<MinusZero>("MinusZero");
    agree::<Prec>("Prec");
    agree::<Small20>("Small20");
    agree::<NearFloor>("NearFloor");
}
