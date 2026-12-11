//! `#[derive(NetCodec)]` (TRAN-01): wire layout, round trips per shape, quantisation, deltas,
//! hostile input, and agreement with the plan reflection describes.

use euc_math::quant::quantized_f32;
use euc_math::{Rng, StreamId};
use euc_reflect::{Attr, FieldInfo, Reflect};
use euc_transport::{
    check_net_plan, net_field_codec, net_plan, BitError, BitReader, BitWriter, CodecError,
    FieldCodec, KeyError, NetCodec, NetPlan,
};

const CASES: usize = 10_000;

fn rng(name: &str) -> Rng {
    Rng::stream(7, StreamId::from_name(name))
}

fn encode<T: NetCodec>(value: &T) -> (Vec<u8>, u64) {
    let mut buf = vec![0u8; (T::MAX_BITS as usize).div_ceil(8) + 8];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let bits = w.bits_written();
    let used = w.finish();
    buf.truncate(used);
    (buf, bits)
}

fn encode_delta<T: NetCodec>(value: &T, base: &T) -> (Vec<u8>, u64) {
    let mut buf = vec![0u8; (T::MAX_DELTA_BITS as usize).div_ceil(8) + 8];
    let mut w = BitWriter::new(&mut buf);
    value.encode_delta(base, &mut w).unwrap();
    let bits = w.bits_written();
    let used = w.finish();
    buf.truncate(used);
    (buf, bits)
}

fn round_trip<T: NetCodec + std::fmt::Debug>(value: &T) -> T {
    let (bytes, bits) = encode(value);
    assert!(
        bits <= u64::from(T::MAX_BITS),
        "{bits} bits over MAX_BITS for {value:?}"
    );
    T::decode(&mut BitReader::new(&bytes)).unwrap()
}

fn delta_trip<T: NetCodec + std::fmt::Debug>(value: &T, base: &T, received_base: &T) -> T {
    let (bytes, bits) = encode_delta(value, base);
    assert!(
        bits <= u64::from(T::MAX_DELTA_BITS),
        "{bits} delta bits over MAX_DELTA_BITS"
    );
    T::decode_delta(received_base, &mut BitReader::new(&bytes)).unwrap()
}

// ---------- Fixtures ----------

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct Pawn {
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
}

impl Pawn {
    fn random(rng: &mut Rng) -> Self {
        Self {
            health: rng.range_u32(0..151) as u8,
            ammo: rng.range_u32(0..4096) as u16,
            x: rng.f32() * 1100.0 - 550.0,
            aim: rng.f32() * 2.4 - 1.2,
            score: rng.range_u32(0..2001) as i32 - 1000,
            alive: rng.chance(0.5),
            kills: rng.next_u32(),
        }
    }

    /// What the far side sees.
    fn q(&self) -> Self {
        Self {
            x: quantized_f32(self.x, -512.0, 512.0, 17),
            aim: quantized_f32(self.aim, -1.0, 1.0, 8),
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct Position(#[net(range = 0.0..=8.0, precision = 0.01)] f32, u16);

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct Marker;

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
enum Act {
    Idle,
    Walk(#[net(range = 0.0..=8.0, precision = 0.01)] f32),
    Shoot {
        #[net(range = 0..=7)]
        slot: u8,
        target: u32,
    },
}

impl Act {
    fn random(rng: &mut Rng) -> Self {
        match rng.range_u32(0..3) {
            0 => Act::Idle,
            1 => Act::Walk(rng.f32() * 9.0 - 0.5),
            _ => Act::Shoot {
                slot: rng.range_u32(0..8) as u8,
                target: rng.next_u32(),
            },
        }
    }

    fn q(&self) -> Self {
        match self {
            Act::Walk(speed) => Act::Walk(quantized_f32(*speed, 0.0, 8.0, 10)),
            other => other.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
enum Only {
    One(#[net(range = 0..=3)] u8),
}

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct Squad {
    lead: Pawn,
    #[net(range = 1..=16)]
    size: u8,
    act: Act,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Wrapper<T> {
    inner: T,
    #[net(bits = 3)]
    tag: u8,
}

#[derive(Clone, Debug, PartialEq, NetCodec, Reflect)]
struct WithSkip {
    #[net(range = 0..=9)]
    sent: u8,
    #[reflect(skip)]
    cache: u32,
    #[reflect(rename = "named")]
    other: u16,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Small {
    a: i8,
    b: i16,
    #[net(range = -100..=100)]
    c: i8,
    #[net(range = -30000..=30000)]
    d: i16,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Extremes {
    #[net(range = -9223372036854775808..=9223372036854775807)]
    a: i64,
    #[net(range = 0..=18446744073709551615)]
    b: u64,
    #[net(range = -5..=5)]
    c: i32,
    #[net(bits = 64)]
    d: u64,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct One {
    #[net(range = -1.0..=1.0, bits = 6)]
    v: f32,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct OneInner {
    v: u32,
}

// ---------- 7. Wire golden ----------

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct GoldenInner {
    #[net(range = -2..=1)]
    x: i32,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
enum GoldenEnum {
    A,
    B(#[net(range = 0..=3)] u8),
    C,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Golden {
    #[net(range = 0..=150)]
    a: u8,
    #[net(bits = 4)]
    b: u16,
    #[net(range = -1.0..=1.0, bits = 4)]
    c: f32,
    d: bool,
    e: GoldenInner,
    f: GoldenEnum,
    #[net(range = 0.0..=8.0, precision = 0.01)]
    g: f32,
}

#[test]
fn wire_golden() {
    let value = Golden {
        a: 100,
        b: 9,
        c: 0.5,
        d: true,
        e: GoldenInner { x: -1 },
        f: GoldenEnum::B(2),
        g: 2.5,
    };
    // Least significant bit first: a = 100 in 8 bits (0x64); b = 9 and c = 11 (0.5 over -1..=1
    // in 15 steps) in 4 bits each (0xB9); d = 1, x = -1 - -2 = 1 in 2 bits, the variant index 1
    // in 2 bits and its payload 2 in 2 bits (bits 16..=22, 0b100_1011); then g: precision 0.01
    // over 0..=8 takes 10 bits (1,023 steps of 0.0078), and 2.5 is step round(2.5 / 8 * 1023) =
    // 320 = 0b01_0100_0000, so bit 23 is 0, bits 24..=31 are 320 >> 1 = 0xA0 and bit 32 is 0.
    let (bytes, bits) = encode(&value);
    assert_eq!(bits, 33);
    assert_eq!(bytes, [0x64, 0xB9, 0x4B, 0xA0, 0x00]);
    assert_eq!(Golden::MAX_BITS, 8 + 4 + 4 + 1 + 2 + 2 + 2 + 10);
    // Decoding gives the quantised value, which encodes to the same bytes.
    assert_eq!(encode(&round_trip(&value)), (bytes, bits));
}

#[test]
fn wire_golden_delta() {
    let base = Golden {
        a: 100,
        b: 9,
        c: 0.5,
        d: true,
        e: GoldenInner { x: -1 },
        f: GoldenEnum::B(2),
        g: 2.5,
    };
    // a and the nested e change. The changed mask comes first, one bit per field in declaration
    // order: a, b, c, d, e, f, g = 1, 0, 0, 0, 1, 0, 0 (bits 0..=6, 0x11). Then each changed field
    // in full: a = 101 in 8 bits (bits 7..=14) and e = x 0 - -2 = 2 in 2 bits (bits 15..=16).
    // Byte 0: 0x11 | (101 & 1) << 7 = 0x91; byte 1: 101 >> 1 = 0x32 with bit 15 = 2 & 1 = 0;
    // byte 2: bit 16 = 2 >> 1 = 1.
    let value = Golden {
        a: 101,
        e: GoldenInner { x: 0 },
        ..base.clone()
    };
    let (bytes, bits) = encode_delta(&value, &base);
    assert_eq!(bits, 17);
    assert_eq!(bytes, [0x91, 0x32, 0x01]);
    let back = delta_trip(&value, &base, &base);
    assert_eq!((back.a, back.e), (101, GoldenInner { x: 0 }));
    // Nothing changed: the mask alone.
    assert_eq!(encode_delta(&base, &base), (vec![0x00], 7));

    // An enum writes the same-variant bit first. Same variant B: 1, then B's delta, which for
    // its one keyed field is a changed bit (1) and the code 3 in 2 bits (1, 1): 0b1111.
    let (bytes, bits) = encode_delta(&GoldenEnum::B(3), &GoldenEnum::B(2));
    assert_eq!((bytes, bits), (vec![0x0F], 4));
    // Same variant B, unchanged: 1, then the unchanged bit 0.
    assert_eq!(
        encode_delta(&GoldenEnum::B(2), &GoldenEnum::B(2)),
        (vec![0x01], 2)
    );
    // Same unit variant: the bit alone.
    assert_eq!(
        encode_delta(&GoldenEnum::A, &GoldenEnum::A),
        (vec![0x01], 1)
    );
    // A different variant: 0, then the full value, index 1 in 2 bits (1, 0) and payload 1 in 2
    // bits (1, 0): 0, 1, 0, 1, 0 = 0b0_1010.
    let (bytes, bits) = encode_delta(&GoldenEnum::B(1), &GoldenEnum::C);
    assert_eq!((bytes, bits), (vec![0x0A], 5));
    // To C (index 2): 0, then 0, 1.
    assert_eq!(
        encode_delta(&GoldenEnum::C, &GoldenEnum::B(1)),
        (vec![0x04], 3)
    );
}

/// A type whose name starts like a collection's, with a derived codec of its own.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct StringId(#[net(bits = 20)] u32);

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Labelled {
    id: StringId,
    #[net(range = 0..=3)]
    kind: u8,
}

#[test]
fn a_type_named_like_a_collection_is_not_one() {
    let value = Labelled {
        id: StringId(70_000),
        kind: 2,
    };
    assert_eq!(round_trip(&value), value);
    assert_eq!(Labelled::MAX_BITS, 20 + 2);
}

// ---------- 8. Round trips per shape ----------

#[test]
fn every_shape_round_trips() {
    let mut rng = rng("shapes");
    for _ in 0..CASES {
        let pawn = Pawn::random(&mut rng);
        let back = round_trip(&pawn);
        let q = pawn.q();
        assert_eq!(back.x.to_bits(), q.x.to_bits());
        assert_eq!(back.aim.to_bits(), q.aim.to_bits());
        assert_eq!(back, q);

        let position = Position(rng.f32() * 10.0 - 1.0, rng.next_u32() as u16);
        let q = Position(quantized_f32(position.0, 0.0, 8.0, 10), position.1);
        assert_eq!(round_trip(&position), q);

        assert_eq!(round_trip(&Marker), Marker);

        let act = Act::random(&mut rng);
        assert_eq!(round_trip(&act), act.q());

        let only = Only::One(rng.range_u32(0..4) as u8);
        assert_eq!(round_trip(&only), only);

        let squad = Squad {
            lead: Pawn::random(&mut rng),
            size: rng.range_u32(1..17) as u8,
            act: Act::random(&mut rng),
        };
        let q = Squad {
            lead: squad.lead.q(),
            act: squad.act.q(),
            ..squad.clone()
        };
        assert_eq!(round_trip(&squad), q);

        let wrapper = Wrapper {
            inner: Act::random(&mut rng),
            tag: rng.range_u32(0..8) as u8,
        };
        let back = round_trip(&wrapper);
        assert_eq!(back.inner, wrapper.inner.q());
        assert_eq!(back.tag, wrapper.tag);

        let skip = WithSkip {
            sent: rng.range_u32(0..10) as u8,
            cache: rng.next_u32() | 1,
            other: rng.next_u32() as u16,
        };
        assert_eq!(
            round_trip(&skip),
            WithSkip {
                cache: 0,
                ..skip.clone()
            }
        );

        let small = Small {
            a: rng.next_u32() as i8,
            b: rng.next_u32() as i16,
            c: (rng.range_u32(0..201) as i32 - 100) as i8,
            d: (rng.range_u32(0..60001) as i32 - 30000) as i16,
        };
        assert_eq!(round_trip(&small), small);
    }
    assert_eq!(Marker::MAX_BITS, 0);
    assert_eq!(encode(&Marker).1, 0);
    assert_eq!(Only::MAX_BITS, 2, "one variant takes no index bits");
    assert_eq!(Small::MAX_BITS, 8 + 16 + 8 + 16);
}

// ---------- 9. Quantisation ----------

#[test]
fn quantisation_is_bounded_and_stable() {
    let mut rng = rng("quantise");
    let half_step = 1024.0 / ((1u32 << 17) - 1) as f32 / 2.0;
    for _ in 0..CASES {
        let x = rng.f32() * 1100.0 - 550.0;
        let pawn = Pawn {
            x,
            ..Pawn::random(&mut rng)
        };
        let back = round_trip(&pawn);
        let clamped = x.clamp(-512.0, 512.0);
        assert!(
            (back.x - clamped).abs() <= half_step + f32::EPSILON * 512.0,
            "{x} came back as {}",
            back.x
        );
        assert!(half_step <= 0.01 / 2.0 + f32::EPSILON);
        // Re-encoding what was received gives the same wire code.
        assert_eq!(encode(&back).0, encode(&pawn).0);
    }
    let special = |x: f32| round_trip(&One { v: x }).v;
    assert_eq!(special(f32::NAN), -1.0);
    assert_eq!(special(f32::INFINITY), 1.0);
    assert_eq!(special(f32::NEG_INFINITY), -1.0);
    for value in [
        Extremes {
            a: i64::MIN,
            b: 0,
            c: -5,
            d: 0,
        },
        Extremes {
            a: i64::MAX,
            b: u64::MAX,
            c: 5,
            d: u64::MAX,
        },
    ] {
        assert_eq!(round_trip(&value), value);
    }
    assert_eq!(Extremes::MAX_BITS, 64 + 64 + 4 + 64);
}

// ---------- 10. Delta ----------

#[test]
fn deltas_round_trip_and_cost_what_they_should() {
    let mut rng = rng("delta");
    for _ in 0..CASES {
        let base = Pawn::random(&mut rng);
        let mut value = base.clone();
        if rng.chance(0.5) {
            value.health = rng.range_u32(0..151) as u8;
        }
        if rng.chance(0.5) {
            value.x = rng.f32() * 1000.0 - 500.0;
        }
        if rng.chance(0.2) {
            value = Pawn::random(&mut rng);
        }
        assert_eq!(delta_trip(&value, &base, &base.q()), value.q());

        let (base_act, act) = (Act::random(&mut rng), Act::random(&mut rng));
        assert_eq!(delta_trip(&act, &base_act, &base_act.q()), act.q());

        let squad_base = Squad {
            lead: base.clone(),
            size: 4,
            act: base_act.clone(),
        };
        let squad = Squad {
            lead: value.clone(),
            size: rng.range_u32(1..17) as u8,
            act: act.clone(),
        };
        let received = Squad {
            lead: base.q(),
            act: base_act.q(),
            ..squad_base.clone()
        };
        let expected = Squad {
            lead: value.q(),
            act: act.q(),
            ..squad.clone()
        };
        assert_eq!(delta_trip(&squad, &squad_base, &received), expected);
    }

    // An unchanged struct with n sent fields costs n bits.
    let pawn = Pawn::random(&mut rng);
    assert_eq!(encode_delta(&pawn, &pawn).1, 7);
    assert_eq!(Pawn::MAX_DELTA_BITS, 7 + Pawn::MAX_BITS);
    // A one-field struct delegates to its field: a keyed field is a changed bit and its code,
    // an inner one its own delta.
    let one = One { v: 0.5 };
    assert_eq!(encode_delta(&one, &one).1, 1);
    assert_eq!(encode_delta(&One { v: -0.5 }, &one).1, 1 + 6);
    assert_eq!(One::MAX_DELTA_BITS, 1 + 6);
    let inner = OneInner { v: 3 };
    assert_eq!(encode_delta(&inner, &inner).1, 1);
    assert_eq!(OneInner::MAX_DELTA_BITS, u32::MAX_DELTA_BITS);
    // A sub-precision change costs its changed bit and no value.
    let moved = Pawn {
        x: pawn.q().x + 0.0001,
        ..pawn.q()
    };
    assert_eq!(encode_delta(&moved, &pawn.q()).1, 7);
    // Enums: same variant sends a bit and the variant's delta; another sends the full value.
    let walk = Act::Walk(1.0);
    assert_eq!(encode_delta(&walk, &walk).1, 1 + 1);
    assert_eq!(encode_delta(&Act::Idle, &walk).1, 1 + 2);
    assert_eq!(
        delta_trip(&Act::Idle, &walk, &walk),
        Act::Idle,
        "a different variant decodes in full"
    );
    assert_eq!(Marker::MAX_DELTA_BITS, 0);
    assert_eq!(encode_delta(&Marker, &Marker).1, 0);
}

// ---------- 11. Errors on hostile values ----------

#[test]
fn out_of_range_values_are_errors_not_panics() {
    let mut buf = [0u8; 64];
    let mut w = BitWriter::new(&mut buf);
    let pawn = Pawn {
        health: 151,
        ..Pawn::random(&mut rng("hostile"))
    };
    assert_eq!(pawn.encode(&mut w), Err(BitError::OutOfRange));
    let mut w = BitWriter::new(&mut buf);
    let pawn = Pawn {
        ammo: 4096,
        ..Pawn::random(&mut rng("hostile"))
    };
    assert_eq!(pawn.encode(&mut w), Err(BitError::OutOfRange));
    let mut w = BitWriter::new(&mut buf);
    let pawn = Pawn {
        score: -1001,
        ..Pawn::random(&mut rng("hostile"))
    };
    assert_eq!(pawn.encode(&mut w), Err(BitError::OutOfRange));

    // A raw 255 where `0..=150` allows 150 at most.
    let raw = [0xffu8; 32];
    assert_eq!(
        Pawn::decode(&mut BitReader::new(&raw)),
        Err(BitError::OutOfRange)
    );
    // Variant index 3 of 3.
    let raw = [0b11u8, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        Act::decode(&mut BitReader::new(&raw)),
        Err(BitError::OutOfRange)
    );
}

// ---------- 12. Random bytes ----------

fn hostile<T: NetCodec + std::fmt::Debug>(base: &T, valid: &T, name: &str) {
    let mut rng = rng(name);
    for _ in 0..CASES {
        let len = rng.range_u32(0..65) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        let _ = T::decode(&mut BitReader::new(&bytes));
        let _ = T::decode_delta(base, &mut BitReader::new(&bytes));
    }
    // Every shorter byte prefix of a valid encoding runs out.
    let (bytes, bits) = encode(valid);
    assert_eq!(bytes.len() as u64, bits.div_ceil(8));
    for len in 0..bytes.len() {
        assert_eq!(
            T::decode(&mut BitReader::new(&bytes[..len])),
            Err(BitError::Overrun),
            "{valid:?} cut to {len} bytes"
        );
    }
}

#[test]
fn random_bytes_never_panic() {
    let mut r = rng("fixtures");
    hostile(&Pawn::random(&mut r), &Pawn::random(&mut r), "pawn");
    hostile(&Act::Idle, &Act::Shoot { slot: 3, target: 9 }, "act");
    hostile(&Only::One(1), &Only::One(2), "only");
    let squad = Squad {
        lead: Pawn::random(&mut r),
        size: 3,
        act: Act::Walk(2.0),
    };
    hostile(&squad, &squad, "squad");
    hostile(&Position(1.0, 2), &Position(3.0, 4), "position");
    let small = Small {
        a: -1,
        b: 2,
        c: 3,
        d: -4,
    };
    hostile(&small, &small, "small");
    let extremes = Extremes {
        a: 1,
        b: 2,
        c: 3,
        d: 4,
    };
    hostile(&extremes, &extremes, "extremes");
    hostile(&Marker, &Marker, "marker");
    let skip = WithSkip {
        sent: 4,
        cache: 0,
        other: 9,
    };
    hostile(&skip, &skip, "with_skip");
    hostile(&One { v: 0.25 }, &One { v: -0.5 }, "one");
    hostile(&OneInner { v: 1 }, &OneInner { v: 2 }, "one_inner");
    let golden = Golden {
        a: 100,
        b: 9,
        c: 0.5,
        d: true,
        e: GoldenInner { x: -1 },
        f: GoldenEnum::B(2),
        g: 2.5,
    };
    hostile(&golden, &golden, "golden");
    hostile(
        &Wrapper {
            inner: Act::Idle,
            tag: 1,
        },
        &Wrapper {
            inner: Act::Walk(1.0),
            tag: 2,
        },
        "wrapper",
    );
}

// ---------- 14. Agreement with reflection ----------

#[test]
fn derived_plans_agree_with_reflection() {
    check_net_plan::<Pawn>().unwrap();
    check_net_plan::<Position>().unwrap();
    check_net_plan::<Marker>().unwrap();
    check_net_plan::<Act>().unwrap();
    check_net_plan::<Only>().unwrap();
    check_net_plan::<Squad>().unwrap();
    // A renamed field is matched by position and a skipped one is in neither plan.
    check_net_plan::<WithSkip>().unwrap();
    assert_eq!(
        WithSkip::NET_PLAN.unwrap().variants,
        &[&[
            FieldCodec::IntRange {
                min: 0,
                max: 9,
                bits: 4
            },
            FieldCodec::Inner
        ][..]]
    );
}

/// A hand-written codec whose plan disagrees with its reflected attrs.
#[derive(Clone, Debug, PartialEq, Reflect)]
struct Liar {
    #[net(bits = 4)]
    v: u8,
}

impl NetCodec for Liar {
    const MAX_BITS: u32 = 3;
    const NET_PLAN: Option<&'static NetPlan> = Some(&NetPlan {
        is_enum: false,
        variants: &[&[FieldCodec::UintBits { bits: 3 }]],
    });
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(u64::from(self.v), 3)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self {
            v: r.read_bits(3)? as u8,
        })
    }
}

#[test]
fn a_mismatched_plan_fails_the_check() {
    let error = check_net_plan::<Liar>().unwrap_err();
    assert!(matches!(error, CodecError::Mismatch { .. }), "{error}");
    #[derive(Clone, Debug, PartialEq, Reflect)]
    struct Hand(u8);
    impl NetCodec for Hand {
        const MAX_BITS: u32 = 8;
        fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
            self.0.encode(w)
        }
        fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
            Ok(Self(u8::decode(r)?))
        }
    }
    assert!(matches!(
        check_net_plan::<Hand>(),
        Err(CodecError::NoPlan { .. })
    ));
}

// ---------- 15. Runtime parser on data-defined input ----------

fn field(name: &'static str, type_name: &'static str, attrs: &'static [Attr]) -> FieldInfo {
    FieldInfo::new(name, type_name).with_attrs(attrs)
}

#[test]
fn the_runtime_parser_reads_data_defined_fields() {
    const HEALTH: &[Attr] = &[
        Attr {
            key: "unit",
            value: Some("hp"),
        },
        Attr {
            key: "net.range",
            value: Some("0..=150"),
        },
        Attr {
            key: "replicated.channel",
            value: Some("snapshot"),
        },
    ];
    const SPEED: &[Attr] = &[
        Attr {
            key: "net.range",
            value: Some("0.0..=8.0"),
        },
        Attr {
            key: "net.precision",
            value: Some("0.01"),
        },
    ];
    assert_eq!(
        net_field_codec(&field("health", "u8", HEALTH)),
        Ok(FieldCodec::IntRange {
            min: 0,
            max: 150,
            bits: 8
        })
    );
    assert_eq!(
        net_field_codec(&field("speed", "f32", SPEED)),
        Ok(FieldCodec::FloatRange {
            min: 0.0,
            max: 8.0,
            bits: 10
        })
    );
    assert_eq!(
        net_field_codec(&field(
            "plain",
            "Hp",
            &[Attr {
                key: "save",
                value: None
            }]
        )),
        Ok(FieldCodec::Inner)
    );

    const UNKNOWN: &[Attr] = &[Attr {
        key: "net.anything",
        value: Some("1"),
    }];
    const BAD: &[Attr] = &[Attr {
        key: "net.range",
        value: Some("5..=1"),
    }];
    const ALIAS: &[Attr] = &[Attr {
        key: "net.bits",
        value: Some("8"),
    }];
    let info = euc_reflect::TypeInfo::leaf("Data", euc_reflect::TypeKind::Struct);
    for (attrs, ty, expected) in [
        (UNKNOWN, "u8", KeyError::UnknownKey("anything".into())),
        (BAD, "u8", KeyError::RangeInverted),
        (
            ALIAS,
            "Hp",
            KeyError::NotAPrimitive {
                type_name: "Hp".into(),
            },
        ),
    ] {
        let fields: &'static [FieldInfo] = Box::leak(Box::new([field("hp", ty, attrs)]));
        let info = info.with_fields(fields);
        let error = net_plan(&info).unwrap_err();
        assert_eq!(
            error,
            CodecError::Key {
                type_name: "Data".into(),
                field: "hp".into(),
                error: expected.clone(),
            }
        );
        let message = error.to_string();
        assert!(message.contains("`Data.hp`"), "{message}");
        assert!(message.contains(expected.key()), "{message}");
    }
}

// ---------- The exact codec (REPL-25) ----------

fn exact_trip<T: NetCodec + std::fmt::Debug>(value: &T) -> T {
    let mut buf = vec![0u8; (T::MAX_EXACT_BITS as usize).div_ceil(8) + 8];
    let mut w = BitWriter::new(&mut buf);
    value.encode_exact(&mut w).unwrap();
    let bits = w.bits_written();
    assert!(
        bits <= u64::from(T::MAX_EXACT_BITS),
        "{bits} bits over MAX_EXACT_BITS for {value:?}"
    );
    let used = w.finish();
    T::decode_exact(&mut BitReader::new(&buf[..used])).unwrap()
}

fn exact_delta_trip<T: NetCodec + std::fmt::Debug>(value: &T, base: &T) -> (T, u64) {
    let mut buf = vec![0u8; (T::MAX_EXACT_DELTA_BITS as usize).div_ceil(8) + 8];
    let mut w = BitWriter::new(&mut buf);
    value.encode_delta_exact(base, &mut w).unwrap();
    let bits = w.bits_written();
    assert!(
        bits <= u64::from(T::MAX_EXACT_DELTA_BITS),
        "{bits} delta bits over MAX_EXACT_DELTA_BITS"
    );
    let used = w.finish();
    (
        T::decode_delta_exact(base, &mut BitReader::new(&buf[..used])).unwrap(),
        bits,
    )
}

#[test]
fn the_exact_codec_round_trips_bit_for_bit() {
    // A type with a quantised `f32` anywhere in it has an exact form; one without has none, and
    // its exact form is its ordinary one.
    const {
        assert!(Pawn::EXACT && Squad::EXACT && Act::EXACT && Position::EXACT);
        assert!(!Marker::EXACT && !StringId::EXACT && !Only::EXACT);
        // A ranged `f32` goes as its 32 bits: `x` (17) and `aim` (8) grow by 15 and 24.
        assert!(Pawn::MAX_EXACT_BITS == Pawn::MAX_BITS + 15 + 24);
        assert!(Marker::MAX_EXACT_BITS == Marker::MAX_BITS);
    }
    let mut rng = rng("exact");
    for _ in 0..CASES {
        let (a, b) = (Pawn::random(&mut rng), Pawn::random(&mut rng));
        let got = exact_trip(&a);
        assert_eq!(
            (got.x.to_bits(), got.aim.to_bits()),
            (a.x.to_bits(), a.aim.to_bits())
        );
        assert_eq!(got, a);
        assert_eq!(exact_delta_trip(&a, &b).0, a);
        let squad = Squad {
            lead: a.clone(),
            size: 1 + (rng.next_u32() % 16) as u8,
            act: Act::random(&mut rng),
        };
        assert_eq!(exact_trip(&squad), squad);
        let base = Squad {
            lead: b,
            size: 3,
            act: Act::random(&mut rng),
        };
        assert_eq!(exact_delta_trip(&squad, &base).0, squad);
        let act = Act::random(&mut rng);
        assert_eq!(exact_trip(&act), act);
        assert_eq!(exact_delta_trip(&act, &base.act).0, act);
    }
    // A change below the codec's step is a change to the exact delta, compared by bits: the last
    // bit of a float, and the sign of zero.
    let a = Pawn::random(&mut rng);
    let mut b = a.clone();
    b.x = f32::from_bits(a.x.to_bits() ^ 1);
    let (got, bits) = exact_delta_trip(&b, &a);
    assert_eq!(got.x.to_bits(), b.x.to_bits());
    assert!(bits > exact_delta_trip(&a, &a).1);
    let (mut zero, mut minus) = (a.clone(), a);
    (zero.aim, minus.aim) = (0.0, -0.0);
    assert_eq!(
        exact_delta_trip(&minus, &zero).0.aim.to_bits(),
        (-0.0f32).to_bits()
    );
    // The ordinary codec is unchanged by the exact one.
    assert_eq!(round_trip(&zero), zero.q());
}
