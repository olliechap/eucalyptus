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
        #[replicated(owner_exact)]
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
    // The step is named when the type lacks `owner_exact`.
    let e = err(parse_quote! {
        #[predicted]
        struct S {
            #[net(range = 0.0..=1.0, bits = 1)]
            #[predict(tolerance = 1.0)]
            x: f32,
        }
    });
    assert!(e.contains("codec step 1)"), "{e}");
}

#[test]
fn a_quantised_field_needs_owner_exact() {
    let e = err(parse_quote! {
        #[predicted]
        #[replicated(stream = snapshot, priority = 2.0)]
        struct S {
            #[net(range = -64.0..=64.0, precision = 0.01)]
            #[predict(tolerance = 0.01)]
            v: f32,
        }
    });
    assert!(e.contains("`S` needs `#[replicated(owner_exact)]`"), "{e}");
    // `owner_exact` as a value or a longer word is not the key.
    let e = err(parse_quote! {
        #[predicted]
        #[replicated(profile = "owner_exact", owner_exactly)]
        struct S {
            #[net(range = -64.0..=64.0, precision = 0.01)]
            #[predict(tolerance = 0.01)]
            v: f32,
        }
    });
    assert!(e.contains("needs `#[replicated(owner_exact)]`"), "{e}");
}

#[test]
fn an_owner_exact_tolerance_may_go_below_the_step() {
    // The owner compares exact values (REPL-25), so the codec step no longer bounds it.
    let got = out(parse_quote! {
        #[predicted]
        #[replicated(condition = All, owner_exact)]
        struct S {
            #[net(range = -64.0..=64.0, precision = 0.01)]
            #[predict(tolerance = 0.001)]
            v: f32,
        }
    });
    assert!(got.contains("0.001f32"), "{got}");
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
    let field: syn::Field = parse_quote!(#[net(range = 0.0..=1.0, precision = 0.01)] x: f32);
    for predict in [
        quote!(#[predict(tolerance = 0)]),
        quote!(#[predict(tolerance = -0.1)]),
        quote!(#[predict(tolerance = "0.1")]),
        quote!(#[predict(tolerance = big)]),
        quote!(#[predict(tolerance)]),
    ] {
        let input: DeriveInput = parse_quote! { #[predicted] struct S { #predict #field } };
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
            parse_quote! {
                #[predicted]
                struct S(#[reflect(skip)] #[predict(tolerance = 1.0)] f32);
            },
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

// ---------- #[derive(Interpolated)] (NETC-17) ----------

fn ierr(input: DeriveInput) -> String {
    match crate::interp::expand(&input) {
        Ok(out) => panic!("expanded: {out}"),
        Err(e) => e.to_string(),
    }
}

fn iout(input: DeriveInput) -> String {
    crate::interp::expand(&input).unwrap().to_string()
}

#[test]
fn each_field_takes_the_rule_of_its_type_or_its_attribute() {
    let got = iout(parse_quote! {
        #[interpolated(pose)]
        struct S {
            #[interpolate(hermite = vx)]
            x: f32,
            vx: f32,
            at: euc_math::WorldPos,
            turn: Quat,
            #[interpolate(angle)]
            yaw: f32,
            #[interpolate(phase = 65536)]
            phase: u16,
            on: bool,
            #[interpolate(step)]
            mode: Mode,
            #[reflect(skip)]
            scratch: Scratch,
        }
    });
    let n = quote!(::euc_netcode);
    let want = quote! {
        impl #n::Interpolated for S {
            #[allow(
                unused_variables,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_lossless,
                clippy::clone_on_copy
            )]
            fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
                Self {
                    x: #n::hermite(a.x, a.vx, b.x, b.vx, t, dt_s),
                    vx: <_ as #n::Blend>::blend(&a.vx, &b.vx, t),
                    at: <_ as #n::Blend>::blend(&a.at, &b.at, t),
                    turn: <_ as #n::Blend>::blend(&a.turn, &b.turn, t),
                    yaw: #n::lerp_angle(a.yaw, b.yaw, t),
                    phase: #n::lerp_phase(a.phase as u64, b.phase as u64, 65536u64, t) as _,
                    on: ::core::clone::Clone::clone(&a.on),
                    mode: ::core::clone::Clone::clone(&a.mode),
                    scratch: ::core::clone::Clone::clone(&a.scratch),
                }
            }
            #[allow(unused_variables, clippy::clone_on_copy)]
            fn extrapolate(last: &Self, dt_s: f32) -> Self {
                Self {
                    x: last.x + last.vx * dt_s,
                    vx: ::core::clone::Clone::clone(&last.vx),
                    at: ::core::clone::Clone::clone(&last.at),
                    turn: ::core::clone::Clone::clone(&last.turn),
                    yaw: ::core::clone::Clone::clone(&last.yaw),
                    phase: ::core::clone::Clone::clone(&last.phase),
                    on: ::core::clone::Clone::clone(&last.on),
                    mode: ::core::clone::Clone::clone(&last.mode),
                    scratch: ::core::clone::Clone::clone(&last.scratch),
                }
            }
            fn pose(
                &self,
            ) -> ::core::option::Option<(#n::__private::WorldPos, #n::__private::Quat)> {
                ::core::option::Option::Some(
                    <Self as #n::InterpolatedPose>::interpolated_pose(self),
                )
            }
        }
    };
    assert_eq!(got, want.to_string());
}

#[test]
fn an_unknown_field_type_needs_a_rule() {
    let e = ierr(parse_quote! {
        struct S {
            height: Metres,
        }
    });
    assert!(e.contains("field `height` is a `Metres`"), "{e}");
    // An enum steps whole; a field rule inside one is refused.
    let e = ierr(parse_quote! {
        enum S {
            A,
            B(#[interpolate(linear)] f32),
        }
    });
    assert!(e.contains("an enum steps as a whole"), "{e}");
    // A generic or tuple type is not recognised either.
    let e = ierr(parse_quote! {
        struct S(Vec<f32>);
    });
    assert!(e.contains("field `0`"), "{e}");
}

#[test]
fn hermite_names_an_f32_velocity_of_the_type() {
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(hermite = vx)]
            x: f32,
        }
    });
    assert!(e.contains("no velocity field `vx`"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(hermite = moving)]
            x: f32,
            moving: bool,
        }
    });
    assert!(e.contains("`moving` is not an `f32`"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(hermite = vx)]
            x: f64,
            vx: f32,
        }
    });
    assert!(e.contains("`hermite` blends an `f32`"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(hermite = 3)]
            x: f32,
        }
    });
    assert!(e.contains("hermite = <velocity field>"), "{e}");
}

#[test]
fn rules_are_checked_against_the_field() {
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(angle)]
            yaw: f64,
        }
    });
    assert!(e.contains("`angle` blends an `f32`"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(phase = 360)]
            phase: f32,
        }
    });
    assert!(e.contains("`phase` blends an integer"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(phase = 1)]
            phase: u16,
        }
    });
    assert!(e.contains("at least 2"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(linear, step)]
            x: f32,
        }
    });
    assert!(e.contains("more than one interpolation rule"), "{e}");
    let e = ierr(parse_quote! {
        struct S {
            #[interpolate(smooth)]
            x: f32,
        }
    });
    assert!(e.contains("no rule `smooth`"), "{e}");
    let e = ierr(parse_quote! {
        #[interpolated(pose = drawn)]
        struct S {
            x: f32,
        }
    });
    assert!(e.contains("`pose` takes no value"), "{e}");
    let e = ierr(parse_quote! {
        #[interpolate(step)]
        struct S {
            x: f32,
        }
    });
    assert!(e.contains("goes on a field"), "{e}");
}

#[test]
fn a_predicted_component_on_the_event_stream_is_refused() {
    let e = err(parse_quote! {
        #[replicated(priority = 1.0, stream = event)]
        #[predicted]
        struct Badge(u8);
    });
    assert_eq!(
        e,
        "`Badge` derives `PredictedComponent` but is on the event stream; a predicted component \
         must be on the snapshot stream (NETC-31): write `#[replicated(stream = snapshot)]`, or \
         leave `stream` out"
    );
}

#[test]
fn the_snapshot_stream_and_the_default_are_accepted() {
    out(parse_quote! {
        #[replicated(stream = snapshot)]
        #[predicted]
        struct A(u8);
    });
    out(parse_quote! {
        #[replicated(priority = 2.0)]
        #[predicted]
        struct B(u8);
    });
    out(parse_quote! {
        #[replicated]
        #[predicted]
        struct C(u8);
    });
}
