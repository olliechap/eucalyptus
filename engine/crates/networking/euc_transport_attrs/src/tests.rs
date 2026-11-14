use super::*;

fn codec(keys: &[(&str, Option<&str>)], ty: &str) -> Result<FieldCodec, KeyError> {
    field_codec(keys.iter().copied(), ty)
}

/// A field's `net` keys, as reflection stores them.
type Keys<'a> = Vec<(&'a str, Option<&'a str>)>;

fn range(text: &str) -> (&str, Option<&str>) {
    ("range", Some(text))
}

#[test]
fn accepted_forms_resolve_to_their_codecs() {
    let int = |min, max, bits| FieldCodec::IntRange { min, max, bits };
    let cases: Vec<(Keys, &str, FieldCodec)> = vec![
        (vec![range("0..=150")], "u8", int(0, 150, 8)),
        (vec![range("0..=255")], "u8", int(0, 255, 8)),
        (vec![range("0..=256")], "u16", int(0, 256, 9)),
        (vec![range("-512..=511")], "i16", int(-512, 511, 10)),
        (
            vec![range("0..=18446744073709551615")],
            "u64",
            int(0, u64::MAX as i128, 64),
        ),
        (
            vec![range("-9223372036854775808..=9223372036854775807")],
            "i64",
            int(i64::MIN as i128, i64::MAX as i128, 64),
        ),
        (
            vec![("bits", Some("17"))],
            "u32",
            FieldCodec::UintBits { bits: 17 },
        ),
        (
            vec![("bits", Some("64"))],
            "u64",
            FieldCodec::UintBits { bits: 64 },
        ),
        (
            vec![range("-512.0..=512.0"), ("precision", Some("0.01"))],
            "f32",
            FieldCodec::FloatRange {
                min: -512.0,
                max: 512.0,
                bits: 17,
            },
        ),
        (
            vec![range("-1.0..=1.0"), ("precision", Some("0.001"))],
            "f32",
            FieldCodec::FloatRange {
                min: -1.0,
                max: 1.0,
                bits: 11,
            },
        ),
        (
            vec![range("-1.0..=1.0"), ("bits", Some("12"))],
            "f32",
            FieldCodec::FloatRange {
                min: -1.0,
                max: 1.0,
                bits: 12,
            },
        ),
        // Integer ends on an `f32`.
        (
            vec![range("0..=10"), ("precision", Some("1"))],
            "f32",
            FieldCodec::FloatRange {
                min: 0.0,
                max: 10.0,
                bits: 4,
            },
        ),
        (vec![], "Hp", FieldCodec::Inner),
        (vec![], "bool", FieldCodec::Inner),
    ];
    for (keys, ty, expected) in cases {
        assert_eq!(codec(&keys, ty), Ok(expected), "{keys:?} on {ty}");
    }
}

#[test]
fn precision_boundaries_need_no_libm() {
    let bits = |p: &str| match codec(&[range("0.0..=1023.0"), ("precision", Some(p))], "f32") {
        Ok(FieldCodec::FloatRange { bits, .. }) => bits,
        other => panic!("{other:?}"),
    };
    assert_eq!(bits("1.0"), 10);
    // One f64 step below 1.0.
    assert_eq!(
        "0.9999999999999999".parse::<f64>().unwrap(),
        1.0f64.next_down()
    );
    assert_eq!(bits("0.9999999999999999"), 11);
    assert_eq!(bits_for_precision(0.0, 1.0, 1.0), Some(1));
    assert_eq!(bits_for_precision(0.0, 1.0, 1e-12), None);
}

#[test]
fn every_error_names_its_key() {
    use KeyError as E;
    let cases: Vec<(Keys, &str, KeyError, &str)> = vec![
        (
            vec![("anything", Some("1"))],
            "u8",
            E::UnknownKey("anything".into()),
            "unknown `net` key",
        ),
        (
            vec![("delta", None)],
            "u8",
            E::ReservedDelta,
            "reserved for replication's integer delta",
        ),
        (
            vec![("bits", Some("10.0"))],
            "u16",
            E::WrongValueKind {
                key: "bits",
                expected: "a whole number such as `10`",
            },
            "`bits` takes a whole number",
        ),
        (
            vec![range("5")],
            "u16",
            E::WrongValueKind {
                key: "range",
                expected: "a range such as `0..=200`",
            },
            "`range` takes a range",
        ),
        (
            vec![range("0..=")],
            "u16",
            E::NotClosedRange { suggest: None },
            "both ends",
        ),
        (
            vec![range("..=5")],
            "u16",
            E::NotClosedRange { suggest: None },
            "both ends",
        ),
        (
            vec![range("0..200")],
            "u16",
            E::NotClosedRange {
                suggest: Some("0..=199".into()),
            },
            "write `0..=199`",
        ),
        (
            vec![range("5..=1")],
            "u16",
            E::RangeInverted,
            "starts above its end",
        ),
        (
            vec![range("3..=3")],
            "u16",
            E::RangeSingleValue,
            "holds one value",
        ),
        (
            vec![range("0..=300")],
            "u8",
            E::RangeOutsideType {
                kind: ScalarKind::U8,
            },
            "outside what `u8` holds",
        ),
        (
            vec![range("-1..=5")],
            "u32",
            E::RangeOutsideType {
                kind: ScalarKind::U32,
            },
            "outside what `u32` holds",
        ),
        (
            vec![range("0.0..=1.0")],
            "u16",
            E::FloatRangeOnInt,
            "integer ends",
        ),
        (
            vec![("bits", Some("0"))],
            "u8",
            E::BitsOutOfWidth { bits: 0, max: 8 },
            "outside 1..=8",
        ),
        (
            vec![("bits", Some("9"))],
            "u8",
            E::BitsOutOfWidth { bits: 9, max: 8 },
            "outside 1..=8",
        ),
        (
            vec![("bits", Some("8"))],
            "i32",
            E::BitsOnSigned,
            "unsigned integers",
        ),
        (
            vec![range("0..=10"), ("bits", Some("4"))],
            "u16",
            E::BitsWithRange,
            "not both",
        ),
        (
            vec![range("0..=10"), ("precision", Some("0.1"))],
            "u16",
            E::PrecisionOnInt,
            "for `f32` fields",
        ),
        (
            vec![("precision", Some("0.1"))],
            "f32",
            E::PrecisionWithoutRange,
            "needs a `range`",
        ),
        (
            vec![
                range("0.0..=1.0"),
                ("precision", Some("0.1")),
                ("bits", Some("8")),
            ],
            "f32",
            E::PrecisionWithBits,
            "not both",
        ),
        (
            vec![range("0.0..=1.0")],
            "f32",
            E::FloatNeedsRangeAndWidth,
            "with `precision` or with `bits`",
        ),
        (
            vec![("bits", Some("8"))],
            "f32",
            E::FloatNeedsRangeAndWidth,
            "with `precision` or with `bits`",
        ),
        (
            vec![range("0.0..=1.0"), ("precision", Some("0.0"))],
            "f32",
            E::PrecisionNotPositive,
            "above 0",
        ),
        (
            vec![range("0.0..=1.0"), ("precision", Some("-0.1"))],
            "f32",
            E::PrecisionNotPositive,
            "above 0",
        ),
        (
            vec![range("0.0..=100000.0"), ("precision", Some("0.00000001"))],
            "f32",
            E::FloatTooWide { bits: None },
            "more than 32 bits",
        ),
        (
            vec![range("0.0..=1.0"), ("bits", Some("33"))],
            "f32",
            E::FloatTooWide { bits: Some(33) },
            "over 32",
        ),
        (
            vec![("bits", Some("8"))],
            "Hp",
            E::NotAPrimitive {
                type_name: "Hp".into(),
            },
            "not `Hp`",
        ),
        (
            vec![("bits", Some("1"))],
            "bool",
            E::NotAPrimitive {
                type_name: "bool".into(),
            },
            "not `bool`",
        ),
        (
            vec![("bits", Some("8")), ("bits", Some("9"))],
            "u8",
            E::DuplicateKey("bits".into()),
            "appears twice",
        ),
    ];
    for (keys, ty, expected, message) in cases {
        let got = codec(&keys, ty).unwrap_err();
        assert_eq!(got, expected, "{keys:?} on {ty}");
        assert!(got.to_string().contains(message), "{got}");
        assert!(!got.key().is_empty());
    }
    assert_eq!(E::ReservedDelta.key(), "delta");
    assert_eq!(E::BitsOnSigned.key(), "bits");
    assert_eq!(E::PrecisionWithoutRange.key(), "precision");
    assert!(E::RangeInverted.blames_value());
    assert!(!E::UnknownKey("x".into()).blames_value());
}

#[test]
fn canonical_text_parses_and_bad_text_is_refused() {
    let mut spec = FieldSpec::default();
    parse_key("range", Some("0..=200"), &mut spec).unwrap();
    assert_eq!(spec.range, Some((Number::Int(0), Number::Int(200))));
    let mut spec = FieldSpec::default();
    parse_key("range", Some("-1.0..=1.0"), &mut spec).unwrap();
    assert_eq!(
        spec.range,
        Some((Number::Float("-1.0"), Number::Float("1.0")))
    );
    let mut spec = FieldSpec::default();
    parse_key("precision", Some("1e3"), &mut spec).unwrap();
    assert_eq!(spec.precision, Some(Number::Float("1e3")));
    let mut spec = FieldSpec::default();
    parse_key("range", Some("-3..=18446744073709551615"), &mut spec).unwrap();
    assert_eq!(
        spec.range,
        Some((Number::Int(-3), Number::Int(u64::MAX as i128)))
    );
    for bad in [
        "0..=",
        "..5",
        "1..2..3",
        "",
        "--1..=2",
        "1..=--2",
        "a..=b",
        "999999999999999999999999999999999999999999..=1",
    ] {
        let mut spec = FieldSpec::default();
        assert!(parse_key("range", Some(bad), &mut spec).is_err(), "{bad}");
    }
    for bad in ["", "--1", "x", "1..=2", "inf", "NaN"] {
        let mut spec = FieldSpec::default();
        assert!(
            parse_key("precision", Some(bad), &mut spec).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn random_text_never_panics() {
    // A small xorshift: this crate has no dependencies, not even the engine's RNG.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let alphabet = b"0123456789-.=eE+_xuif ";
    for _ in 0..10_000 {
        let len = (next() % 24) as usize;
        let text: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize] as char)
            .collect();
        for key in ["range", "bits", "precision", "delta", "other"] {
            for ty in ["u8", "i64", "u64", "f32", "Hp"] {
                let _ = field_codec([(key, Some(text.as_str()))], ty);
            }
        }
    }
}

#[test]
fn only_bare_primitive_names_are_scalars() {
    for (name, kind) in [
        ("u8", ScalarKind::U8),
        ("u16", ScalarKind::U16),
        ("u32", ScalarKind::U32),
        ("u64", ScalarKind::U64),
        ("i8", ScalarKind::I8),
        ("i16", ScalarKind::I16),
        ("i32", ScalarKind::I32),
        ("i64", ScalarKind::I64),
        ("f32", ScalarKind::F32),
    ] {
        assert_eq!(ScalarKind::from_type_name(name), Some(kind));
        assert_eq!(kind.name(), name);
    }
    for name in [
        "core::primitive::u16",
        "Hp",
        "bool",
        "usize",
        "T",
        "f64",
        "",
    ] {
        assert_eq!(ScalarKind::from_type_name(name), None, "{name}");
    }
}

/// TRAN-22's bound: an eighth of a step, with the magnitude floored at 2^-126.
#[test]
fn the_float_delta_bound_has_its_margin_and_its_floor() {
    // Centred: 22 bits at most. One-sided: 21.
    assert!(float_delta_bits(-1024.0, 1024.0, 22));
    assert!(!float_delta_bits(-1024.0, 1024.0, 23));
    assert!(float_delta_bits(0.0, 1.0, 21));
    assert!(!float_delta_bits(0.0, 1.0, 22));
    assert!(float_delta_bits(-f32::MAX, f32::MAX, 22));
    assert!(!float_delta_bits(-f32::MAX, f32::MAX, 23));
    // The magnitude counts, not the width.
    assert!(float_delta_bits(1000.0, 1001.0, 11));
    assert!(!float_delta_bits(1000.0, 1001.0, 12));
    // A range of half a step's margin would pass 24 bits; an eighth does not.
    assert!(!float_delta_bits(-1.0, 1.0, 24));
    assert!(!float_delta_bits(-1.0, 1.0, 23));
    // Subnormal ranges: `M` alone would pass these.
    assert!(!float_delta_bits(0.0, 1e-40, 20));
    assert!(!float_delta_bits(-1e-40, 1e-40, 21));
    assert!(float_delta_bits(0.0, 1e-30, 20));
    // Not a range, or not a width.
    assert!(!float_delta_bits(1.0, 1.0, 8));
    assert!(!float_delta_bits(2.0, 1.0, 8));
    assert!(!float_delta_bits(0.0, 1.0, 0));
    assert!(!float_delta_bits(0.0, 1.0, 33));
    assert!(!float_delta_bits(f32::NAN, 1.0, 8));
    assert!(!float_delta_bits(0.0, f32::INFINITY, 8));
}
