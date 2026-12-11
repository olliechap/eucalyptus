use super::*;

fn rep<'a>(keys: &[(&'a str, Option<&'a str>)]) -> Result<ReplicatedSpec<'a>, AttrError> {
    parse_replicated(keys.iter().copied())
}

type Args<'a> = Vec<(&'a str, Option<&'a str>)>;

fn rpc<'a>(args: &[(&'a str, Option<&'a str>)]) -> Result<RpcSpec, AttrError> {
    parse_rpc(args.iter().copied())
}

fn message(e: Result<impl std::fmt::Debug, AttrError>) -> String {
    e.unwrap_err().to_string()
}

#[test]
fn no_keys_give_the_defaults() {
    assert_eq!(rep(&[]).unwrap(), ReplicatedSpec::DEFAULT);
    let d = ReplicatedSpec::DEFAULT;
    assert_eq!(d.stream, Stream::Snapshot);
    assert_eq!(d.condition, Condition::All);
    assert_eq!(d.priority.to_bits(), 1.0f32.to_bits());
    assert_eq!(d.max_hz, None);
    assert_eq!(d.profile, None);
    assert!(!d.owner_exact);
}

#[test]
fn owner_exact_is_a_bare_flag() {
    assert!(rep(&[("owner_exact", None)]).unwrap().owner_exact);
    assert_eq!(
        rep(&[("owner_exact", Some("true"))]),
        Err(AttrError::FlagWithValue { key: "owner_exact" })
    );
    assert_eq!(
        rep(&[("owner_exact", None), ("owner_exact", None)]),
        Err(AttrError::DuplicateKey {
            attr: Attr::Replicated,
            key: "owner_exact"
        })
    );
    assert_eq!(
        token_kind_error("owner_exact").to_string(),
        "`owner_exact` takes no value; write `owner_exact` alone"
    );
}

#[test]
fn every_key_reads_its_values() {
    let spec = rep(&[
        ("stream", Some("event")),
        ("condition", Some("OwnerOnly")),
        ("priority", Some("2.5")),
        ("max_hz", Some("60")),
        ("profile", Some("pawn_2")),
    ])
    .unwrap();
    assert_eq!(
        spec,
        ReplicatedSpec {
            stream: Stream::Event,
            condition: Condition::OwnerOnly,
            priority: 2.5,
            max_hz: Some(60),
            profile: Some("pawn_2"),
            owner_exact: false,
        }
    );
    for (text, condition) in [
        ("All", Condition::All),
        ("OwnerOnly", Condition::OwnerOnly),
        ("SkipOwner", Condition::SkipOwner),
        ("TeamOnly", Condition::TeamOnly),
    ] {
        assert_eq!(
            rep(&[("condition", Some(text))]).unwrap().condition,
            condition
        );
    }
    assert_eq!(
        rep(&[("stream", Some("snapshot"))]).unwrap().stream,
        Stream::Snapshot
    );
}

#[test]
fn the_profile_borrows_the_input() {
    let text = String::from("inventory");
    let spec = parse_replicated([("profile", Some(text.as_str()))]).unwrap();
    assert!(std::ptr::eq(spec.profile.unwrap(), text.as_str()));
}

#[test]
fn ranges_are_inclusive_and_strict() {
    for ok in ["0.01", "100", "1", "1.0", "1e1", "10e-1", "100.0"] {
        assert!(rep(&[("priority", Some(ok))]).is_ok(), "{ok}");
    }
    for bad in [
        "0", "0.009", "100.01", "-1", "1e39", "inf", "NaN", "", "1..2", "+1", "x",
    ] {
        assert_eq!(
            rep(&[("priority", Some(bad))]),
            Err(AttrError::BadValue {
                key: "priority",
                text: bad.to_string()
            }),
            "{bad}"
        );
    }
    for (ok, v) in [("1", 1), ("128", 128), ("016", 16)] {
        assert_eq!(rep(&[("max_hz", Some(ok))]).unwrap().max_hz, Some(v));
    }
    for bad in [
        "0",
        "129",
        "1.0",
        "-1",
        "",
        "65537",
        "99999999999999999999999",
    ] {
        assert!(
            matches!(
                rep(&[("max_hz", Some(bad))]),
                Err(AttrError::BadValue { key: "max_hz", .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn spellings_of_one_number_give_one_priority() {
    // `1`, `1.0`, `1.0f32` and `1_0e-1` are `1`, `1.0`, `1.0` and `10e-1` as canonical text.
    let bits: Vec<u32> = ["1", "1.0", "10e-1", "0.1e1"]
        .iter()
        .map(|t| rep(&[("priority", Some(t))]).unwrap().priority.to_bits())
        .collect();
    assert!(bits.iter().all(|b| *b == 1.0f32.to_bits()), "{bits:?}");
}

#[test]
fn profiles_are_lowercase_identifiers_of_at_most_32_bytes() {
    let longest = "a".repeat(32);
    assert!(rep(&[("profile", Some(longest.as_str()))]).is_ok());
    let too_long = "a".repeat(33);
    for bad in [
        "", "Pawn", "1pawn", "_pawn", "pa-wn", "pa wn", "päwn", &too_long,
    ] {
        assert!(
            matches!(
                rep(&[("profile", Some(bad))]),
                Err(AttrError::BadValue { key: "profile", .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn unknown_duplicate_bare_and_channel_keys_are_refused() {
    assert_eq!(
        message(rep(&[("rate", Some("1"))])),
        "unknown `replicated` key `rate`; the keys are `stream`, `condition`, `priority`, \
         `max_hz`, `profile` and `owner_exact`"
    );
    assert_eq!(
        message(rep(&[("channel", Some("snapshot"))])),
        "`channel` is not a `replicated` key; write `stream = snapshot` or `stream = event`"
    );
    assert_eq!(
        message(rep(&[("max_hz", Some("1")), ("max_hz", Some("1"))])),
        "`replicated` key `max_hz` appears twice"
    );
    assert_eq!(
        message(rep(&[("stream", None)])),
        "`stream` needs a value: `snapshot` or `event`"
    );
    assert_eq!(
        message(rep(&[("stream", Some("events"))])),
        "`stream` takes `snapshot` or `event`, not `events`; write `event`"
    );
    assert_eq!(
        message(rep(&[("condition", Some("Hostile"))])),
        "`condition` takes `All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` (custom conditions \
         arrive with REPL-17), not `Hostile`"
    );
    // Values are case sensitive.
    assert!(rep(&[("condition", Some("all"))]).is_err());
    assert!(rep(&[("stream", Some("Snapshot"))]).is_err());
}

#[test]
fn every_key_is_named_by_its_table_entry() {
    for key in ReplicatedKey::ALL {
        assert_eq!(replicated_key(key.name()), Some(key));
        assert_eq!(token_kind_error(key.name()).key(), key.name());
    }
    assert_eq!(replicated_key("channel"), None);
    assert_eq!(token_kind_error("channel"), AttrError::Channel);
    assert_eq!(
        token_kind_error("profile").to_string(),
        "`profile` takes a string such as `\"pawn\"`: lowercase letters, digits and `_`, \
         starting with a letter, at most 32 bytes"
    );
    assert!(token_kind_error("profile").blames_value());
    assert!(!AttrError::Channel.blames_value());
}

#[test]
fn rpc_arguments() {
    assert_eq!(
        rpc(&[
            ("to_server", None),
            ("reliable", None),
            ("max_per_second", Some("4"))
        ])
        .unwrap(),
        RpcSpec {
            direction: Direction::ToServer,
            reliable: true,
            max_per_second: Some(4),
        }
    );
    assert_eq!(
        rpc(&[("multicast", None), ("unreliable", None)]).unwrap(),
        RpcSpec {
            direction: Direction::Multicast,
            reliable: false,
            max_per_second: None,
        }
    );
    assert_eq!(
        rpc(&[("to_client", None)]).unwrap(),
        RpcSpec {
            direction: Direction::ToClient,
            reliable: true,
            max_per_second: None,
        }
    );
    assert_eq!(
        rpc(&[("to_client", None), ("max_per_second", Some("1000"))])
            .unwrap()
            .max_per_second,
        Some(1000)
    );
}

#[test]
fn rpc_argument_errors() {
    let cases: Vec<(Args, &str)> =
        vec![
        (
            vec![("to_server", None)],
            "a `to_server` RPC needs `max_per_second = n`, the most it accepts per second from \
             one connection (1 to 1000)",
        ),
        (
            vec![("to_server", None), ("to_client", None)],
            "`rpc` takes one direction, and `to_client` is a second; keep one of `to_server`, \
             `to_client` or `multicast`",
        ),
        (
            vec![("to_client", None), ("reliable", None), ("unreliable", None)],
            "`rpc` takes `reliable` or `unreliable`, not both; `unreliable` is the second",
        ),
        (
            vec![("to_client", None), ("max_per_second", Some("0"))],
            "`max_per_second` takes a whole number from 1 to 1000, such as `4`, not `0`",
        ),
        (
            vec![("to_client", None), ("max_per_second", Some("1001"))],
            "`max_per_second` takes a whole number from 1 to 1000, such as `4`, not `1001`",
        ),
        (
            vec![("reliable", None)],
            "`rpc` needs one direction: `to_server`, `to_client` or `multicast`",
        ),
        (
            vec![("to_client", None), ("name", Some("x"))],
            "`name` is reserved for REPL-05; an RPC's name is its module path and type name",
        ),
        (
            vec![("server", None)],
            "unknown `rpc` argument `server`; the arguments are `to_server`, `to_client`, \
             `multicast`, `reliable`, `unreliable` and `max_per_second`",
        ),
        (
            vec![("to_client", Some("true"))],
            "`to_client` takes no value; write `to_client` alone",
        ),
        (
            vec![("to_client", None), ("to_client", None)],
            "`rpc` key `to_client` appears twice",
        ),
        (
            vec![("to_client", None), ("max_per_second", None)],
            "`max_per_second` needs a value: a whole number from 1 to 1000, such as `4`",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(message(rpc(&args)), expected, "{args:?}");
    }
    assert_eq!(
        AttrError::MaxPerSecondRequired.key(),
        "to_server",
        "the span goes on the direction"
    );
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
    let alphabet = b"0123456789-.=eE+_xuif aAzZ:\"";
    for _ in 0..10_000 {
        let len = (next() % 24) as usize;
        let text: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize] as char)
            .collect();
        let value = if next() % 8 == 0 {
            None
        } else {
            Some(text.as_str())
        };
        for key in [
            "stream",
            "condition",
            "priority",
            "max_hz",
            "profile",
            "channel",
            "other",
        ] {
            let _ = parse_replicated([(key, value)]);
            let _ = parse_replicated([(key, value), (key, value)]);
        }
        for arg in [
            "to_server",
            "to_client",
            "multicast",
            "reliable",
            "unreliable",
            "max_per_second",
            "name",
            text.as_str(),
        ] {
            let _ = parse_rpc([(arg, value)]);
            let _ = parse_rpc([("to_server", None), (arg, value)]);
        }
    }
}
