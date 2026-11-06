use super::*;
use syn::parse_quote;

fn err(input: DeriveInput) -> String {
    match expand(&input) {
        Ok(out) => panic!("expanded: {out}"),
        Err(e) => e.to_string(),
    }
}

fn out(input: DeriveInput) -> String {
    expand(&input).unwrap().to_string()
}

#[test]
fn tolerant_fields_compare_within_and_the_rest_exactly() {
    let got = out(parse_quote! {
        #[predicted]
        struct S {
            #[net(range = -512.0..=512.0, precision = 0.001)]
            #[predict(tolerance = 0.002)]
            x: f32,
            mode: u8,
            #[reflect(skip)]
            scratch: u32,
        }
    });
    let want = quote! {
        impl ::euc_netcode::PredictedComponent for S {
            #[allow(clippy::float_cmp, clippy::nonminimal_bool)]
            fn matches(predicted: &Self, server: &Self) -> bool {
                true && (predicted.x - server.x).abs() <= 0.002f32 && predicted.mode == server.mode
            }
        }
    };
    assert_eq!(got, want.to_string());
}

#[test]
fn pose_delegates_to_predicted_pose() {
    let got = out(parse_quote! {
        #[predicted(pose)]
        struct S(u8);
    });
    assert!(got.contains("PredictedPose > :: pose_error"), "{got}");
    assert!(got.contains("PredictedPose > :: pose_body"), "{got}");
}

#[test]
fn an_enum_compares_whole() {
    let got = out(parse_quote! {
        #[predicted]
        enum Mode { Walk, Fly(u8) }
    });
    assert!(got.contains("predicted == server"), "{got}");
}

#[test]
fn the_step_is_the_wire_step() {
    // 1024 m at 0.001 needs 20 bits: a step of 1024 / (2^20 - 1).
    let codec = FieldCodec::FloatRange {
        min: -512.0,
        max: 512.0,
        bits: 20,
    };
    let s = step(&codec).unwrap();
    assert!((s - 1024.0 / 1_048_575.0).abs() < 1e-15);
    assert!(s <= 0.001);
    assert_eq!(step(&FieldCodec::Inner), None);
    assert_eq!(step(&FieldCodec::UintBits { bits: 4 }), None);
    // A tolerance equal to the step is allowed; just below it is not.
    let at = out(parse_quote! {
        #[predicted]
        struct S {
            #[net(range = 0.0..=1.0, bits = 1)]
            #[predict(tolerance = 1.0)]
            x: f32,
        }
    });
    assert!(at.contains("1f32"), "{at}");
    let e = err(parse_quote! {
        #[predicted]
        struct S {
            #[net(range = 0.0..=1.0, bits = 1)]
            #[predict(tolerance = 0.999)]
            x: f32,
        }
    });
    assert!(e.contains("below its codec step 1"), "{e}");
}

#[test]
fn a_tolerance_below_the_step_is_refused() {
    let e = err(parse_quote! {
        #[predicted]
        struct S {
            #[net(range = -64.0..=64.0, precision = 0.01)]
            #[predict(tolerance = 0.001)]
            v: f32,
        }
    });
    assert!(e.contains("field `v`: tolerance 0.001"), "{e}");
    assert!(e.contains("below its codec step"), "{e}");
}

#[test]
fn a_tolerance_needs_a_codec_step() {
    for input in [
        parse_quote! { #[predicted] struct S { #[predict(tolerance = 0.1)] x: f32 } },
        parse_quote! {
            #[predicted]
            struct S { #[net(range = 0..=200)] #[predict(tolerance = 1)] hp: u8 }
        },
    ] {
        let e = err(input);
        assert!(e.contains("has no codec step"), "{e}");
    }
}

#[test]
fn a_quantised_field_needs_a_tolerance() {
    let e = err(parse_quote! {
        #[predicted]
        struct S { #[net(range = 0.0..=1.0, precision = 0.01)] x: f32 }
    });
    assert!(e.contains("give it `#[predict(tolerance = ..)]`"), "{e}");
}

#[test]
fn bad_tolerances_are_refused() {
    for input in [
        parse_quote! { #[predicted] struct S { #[net(range = 0.0..=1.0, precision = 0.01)] #[predict(tolerance = 0)] x: f32 } },
        parse_quote! { #[predicted] struct S { #[net(range = 0.0..=1.0, precision = 0.01)] #[predict(tolerance = -0.1)] x: f32 } },
        parse_quote! { #[predicted] struct S { #[net(range = 0.0..=1.0, precision = 0.01)] #[predict(tolerance = "0.1")] x: f32 } },
        parse_quote! { #[predicted] struct S { #[net(range = 0.0..=1.0, precision = 0.01)] #[predict(tolerance = big)] x: f32 } },
        parse_quote! { #[predicted] struct S { #[net(range = 0.0..=1.0, precision = 0.01)] #[predict(tolerance)] x: f32 } },
    ] {
        let e = err(input);
        assert!(e.contains("takes a number above 0"), "{e}");
    }
}

#[test]
fn attribute_mistakes_are_named() {
    let cases: [(DeriveInput, &str); 8] = [
        (parse_quote! { struct S(u8); }, "has no `#[predicted]`"),
        (
            parse_quote! { #[predicted] #[predicted] struct S(u8); },
            "more than one `#[predicted]`",
        ),
        (
            parse_quote! { #[predicted(rewind)] struct S(u8); },
            "no key `rewind`",
        ),
        (
            parse_quote! { #[predicted(pose = true)] struct S(u8); },
            "`pose` takes no value",
        ),
        (
            parse_quote! { #[predicted] #[predict(tolerance = 1.0)] struct S(u8); },
            "goes on a field",
        ),
        (
            parse_quote! { #[predicted] struct S(#[predict] f32); },
            "needs a key",
        ),
        (
            parse_quote! { #[predicted] struct S(#[predict(slack = 1.0)] f32); },
            "no key `slack`",
        ),
        (
            parse_quote! { #[predicted] struct S(#[reflect(skip)] #[predict(tolerance = 1.0)] f32); },
            "is `skip`",
        ),
    ];
    for (input, want) in cases {
        let e = err(input);
        assert!(e.contains(want), "want {want:?}, got {e}");
    }
}

#[test]
fn enums_take_no_tolerance_or_quantised_field() {
    let e = err(parse_quote! {
        #[predicted]
        enum E { A(#[predict(tolerance = 1.0)] f32) }
    });
    assert!(e.contains("takes no `#[predict]`"), "{e}");
    let e = err(parse_quote! {
        #[predicted]
        enum E { A(#[net(range = 0.0..=1.0, precision = 0.01)] f32) }
    });
    assert!(e.contains("would always roll back"), "{e}");
}

/// A `#[net]` the key table refuses gives no step here (`derive(NetCodec)` reports it), so the
/// derive adds no second error.
#[test]
fn a_bad_net_attribute_is_left_to_net_codec() {
    out(parse_quote! {
        #[predicted]
        struct S { #[net(range = 1.0..=0.0, precision = 0.1)] #[predict(tolerance = 0.5)] x: f32 }
    });
}
