use super::*;
use syn::parse_quote;

fn texts(attr: Attribute) -> Result<Vec<(String, Option<String>)>> {
    let syn::Meta::List(list) = attr.meta else {
        panic!("not a list")
    };
    let cx = Ctx {
        ns: "replicated",
        place: "type `T`",
    };
    Ok((|input: ParseStream| parse_args(input, &cx))
        .parse2(list.tokens)?
        .into_iter()
        .map(|a| (a.key, a.value))
        .collect())
}

/// The derive's canonical text equals what `euc_reflect_macros/src/foreign.rs` stores (its
/// `replicated_keys_follow_the_marker_in_source_order` and `values_are_canonical_text`).
#[test]
fn canonical_text_matches_reflection() {
    let got = texts(parse_quote!(
        #[replicated(stream = snapshot, condition = OwnerOnly, priority = 1.0, max_hz = 60,
            profile = "pawn", a = 0 ..= 200, b = 200u16, c = 1_000, d = 0x10,
            e = -1.0f32..=1.0, f = ..=10, g = 5.., h = a::b, i = true, j = 1e3, k = -3,
            l = "x y", m, n = r#type, o = r#mod::r#fn, p = 7usize, q = 2.5f64)]
    ))
    .unwrap();
    let expected = [
        ("stream", Some("snapshot")),
        ("condition", Some("OwnerOnly")),
        ("priority", Some("1.0")),
        ("max_hz", Some("60")),
        ("profile", Some("pawn")),
        ("a", Some("0..=200")),
        ("b", Some("200")),
        ("c", Some("1000")),
        ("d", Some("16")),
        ("e", Some("-1.0..=1.0")),
        ("f", Some("..=10")),
        ("g", Some("5..")),
        ("h", Some("a::b")),
        ("i", Some("true")),
        ("j", Some("1e3")),
        ("k", Some("-3")),
        ("l", Some("x y")),
        ("m", None),
        ("n", Some("type")),
        ("o", Some("mod::fn")),
        ("p", Some("7")),
        ("q", Some("2.5")),
    ];
    let expected: Vec<(String, Option<String>)> = expected
        .iter()
        .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
        .collect();
    assert_eq!(got, expected);
}

fn derive_error(input: DeriveInput) -> String {
    match expand_replicated(&input) {
        Ok(out) => panic!("expected an error, got {out}"),
        Err(e) => e.to_string(),
    }
}

fn rpc_error(args: TokenStream, item: TokenStream) -> String {
    match expand_rpc(args, item) {
        Ok(out) => panic!("expected an error, got {out}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn replicated_error_messages() {
    let cases: Vec<(DeriveInput, &str)> =
        vec![
        (
            parse_quote!(#[replicated(rate = 1)] struct S;),
            "type `S`: unknown `replicated` key `rate`; the keys are `stream`, `condition`, \
             `priority`, `max_hz`, `profile` and `owner_exact`",
        ),
        (
            parse_quote!(#[replicated(channel = snapshot)] struct S;),
            "type `S`: `channel` is not a `replicated` key; write `stream = snapshot` or \
             `stream = event`",
        ),
        (
            parse_quote!(#[replicated(max_hz = 1, max_hz = 2)] struct S;),
            "type `S`: `replicated` key `max_hz` appears twice",
        ),
        (
            parse_quote!(#[replicated(stream = events)] struct S;),
            "type `S`: `stream` takes `snapshot` or `event`, not `events`; write `event`",
        ),
        (
            parse_quote!(#[replicated(priority = 0)] struct S;),
            "type `S`: `priority` takes a number from 0.01 to 100, such as `1.5`, not `0`",
        ),
        (
            parse_quote!(#[replicated(priority = 1e39)] struct S;),
            "type `S`: `priority` takes a number from 0.01 to 100, such as `1.5`, not `1e39`",
        ),
        (
            parse_quote!(#[replicated(max_hz = 129)] struct S;),
            "type `S`: `max_hz` takes a whole number from 1 to 128, such as `60`, not `129`",
        ),
        (
            parse_quote!(#[replicated(profile = "Pawn")] struct S;),
            "type `S`: `profile` takes a string such as `\"pawn\"`: lowercase letters, digits \
             and `_`, starting with a letter, at most 32 bytes, not `Pawn`",
        ),
        (
            parse_quote!(#[replicated(profile = pawn)] struct S;),
            "type `S`: `profile` takes a string such as `\"pawn\"`: lowercase letters, digits \
             and `_`, starting with a letter, at most 32 bytes",
        ),
        (
            parse_quote!(#[replicated(priority = "1")] struct S;),
            "type `S`: `priority` takes a number from 0.01 to 100, such as `1.5`",
        ),
        (
            parse_quote!(#[replicated(max_hz = 1..=2)] struct S;),
            "type `S`: `max_hz` takes a whole number from 1 to 128, such as `60`",
        ),
        (
            parse_quote!(#[replicated(stream = true)] struct S;),
            "type `S`: `stream` takes `snapshot` or `event`",
        ),
        (
            parse_quote!(#[replicated(stream)] struct S;),
            "type `S`: `stream` needs a value: `snapshot` or `event`",
        ),
        (
            parse_quote!(#[replicated(condition = Custom(Hostile))] struct S;),
            "type `S`: `condition` takes `All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` (custom \
             conditions arrive with REPL-17)",
        ),
        (
            parse_quote!(#[replicated(condition = "x")] struct S;),
            "type `S`: `condition` takes `All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` (custom \
             conditions arrive with REPL-17)",
        ),
        (
            parse_quote!(#[replicated(condition = Other)] struct S;),
            "type `S`: `condition` takes `All`, `OwnerOnly`, `SkipOwner` or `TeamOnly` (custom \
             conditions arrive with REPL-17), not `Other`",
        ),
        (
            parse_quote!(struct Health;),
            "type `Health` derives `Replicated` but has no `#[replicated]`; add `#[replicated]` \
             for the defaults or `#[replicated(key = value, ..)]`, after the `#[derive(..)]`",
        ),
        (
            parse_quote!(#[replicated] #[replicated] struct S;),
            "type `S` has more than one `#[replicated]`; put every key in one",
        ),
        (
            parse_quote!(#[replicated()] struct S;),
            "type `S`: `#[replicated()]` is empty; write `#[replicated]` for no keys",
        ),
        (
            parse_quote!(#[replicated] union U { a: u32 }),
            "type `U`: `derive(Replicated)` is for a struct or enum, not a union",
        ),
        (
            parse_quote!(#[replicated] struct G<T>(T);),
            "type `G`: `derive(Replicated)` does not take generic parameters (type, lifetime or \
             const); write it on a type without them",
        ),
        (
            parse_quote!(#[replicated] struct L<'a>(&'a u8);),
            "type `L`: `derive(Replicated)` does not take generic parameters (type, lifetime or \
             const); write it on a type without them",
        ),
        (
            parse_quote!(#[replicated] struct C<const N: usize>;),
            "type `C`: `derive(Replicated)` does not take generic parameters (type, lifetime or \
             const); write it on a type without them",
        ),
    ];
    for (input, expected) in cases {
        let got = derive_error(input.clone());
        assert_eq!(got, expected, "{}", quote!(#input));
    }
}

#[test]
fn rpc_error_messages() {
    let item = quote!(
        struct R;
    );
    let cases: Vec<(TokenStream, &str)> = vec![
        (
            quote!(to_server),
            "RPC `R`: a `to_server` RPC needs `max_per_second = n`, the most it accepts per \
             second from one connection (1 to 1000)",
        ),
        (
            quote!(to_server, multicast, max_per_second = 1),
            "RPC `R`: `rpc` takes one direction, and `multicast` is a second; keep one of \
             `to_server`, `to_client` or `multicast`",
        ),
        (
            quote!(to_client, reliable, unreliable),
            "RPC `R`: `rpc` takes `reliable` or `unreliable`, not both; `unreliable` is the second",
        ),
        (
            quote!(to_server, max_per_second = 0),
            "RPC `R`: `max_per_second` takes a whole number from 1 to 1000, such as `4`, not `0`",
        ),
        (
            quote!(to_server, max_per_second = "4"),
            "RPC `R`: `max_per_second` takes a whole number from 1 to 1000, such as `4`",
        ),
        (
            quote!(),
            "RPC `R`: `rpc` needs one direction: `to_server`, `to_client` or `multicast`",
        ),
        (
            quote!(to_client, name = "x"),
            "RPC `R`: `name` is reserved for REPL-05; an RPC's name is its module path and type \
             name",
        ),
        (
            quote!(server),
            "RPC `R`: unknown `rpc` argument `server`; the arguments are `to_server`, \
             `to_client`, `multicast`, `reliable`, `unreliable` and `max_per_second`",
        ),
        (
            quote!(to_client = true),
            "RPC `R`: `to_client` takes no value; write `to_client` alone",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(rpc_error(args.clone(), item.clone()), expected, "{args}");
    }
    let function_errors = [
        (
            quote!(
                async fn reload() {}
            ),
            "function `reload`: `#[rpc]` does not take an `async` function",
        ),
        (
            quote!(
                fn reload<T>(t: T) {}
            ),
            "function `reload`: `#[rpc]` does not take generic parameters (type, lifetime or \
             const) or a `where` clause",
        ),
        (
            quote!(
                fn reload(&self) {}
            ),
            "function `reload`: `#[rpc]` does not take `self`; put it on a free function",
        ),
        (
            quote!(
                fn reload((a, b): (u8, u8)) {}
            ),
            "function `reload`: parameter `(a , b)` is a pattern; `#[rpc]` takes a plain name \
             for each parameter, which names its field",
        ),
        (
            quote!(
                fn reload(slot: impl Into<u8>) {}
            ),
            "function `reload`: parameter `slot` is `impl Trait`; `#[rpc]` needs a concrete \
             type for its field",
        ),
        (
            quote!(
                fn __() {}
            ),
            "function `__`: `#[rpc]` needs a function name with a letter, to name the message",
        ),
    ];
    for (item, expected) in function_errors {
        assert_eq!(
            rpc_error(quote!(to_client), item.clone()),
            expected,
            "{item}"
        );
    }
    // A function's key errors name the generated message.
    assert_eq!(
        rpc_error(
            quote!(to_server),
            quote!(
                fn request_reload() {}
            )
        ),
        "RPC `RequestReload`: a `to_server` RPC needs `max_per_second = n`, the most it accepts \
         per second from one connection (1 to 1000)"
    );
    assert_eq!(
        rpc_error(quote!(to_client), quote!(union U { a: u32 })),
        "type `U`: `#[rpc]` is for a struct or enum, not a union"
    );
    assert_eq!(
        rpc_error(
            quote!(to_client),
            quote!(
                struct G<T>(T);
            )
        ),
        "RPC `G`: `#[rpc]` does not take generic parameters (type, lifetime or const); write it \
         on a type without them"
    );
}

#[test]
fn desc_calls_follow_a_fixed_order_and_skip_absent_keys() {
    let a = expand_replicated(&parse_quote!(
        #[replicated(profile = "pawn", max_hz = 60, priority = 2, condition = OwnerOnly,
            stream = event)]
        struct S;
    ))
    .unwrap()
    .to_string();
    let b = expand_replicated(&parse_quote!(
        #[replicated(stream = event, condition = OwnerOnly, priority = 2.0f32, max_hz = 0x3c,
            profile = "pawn")]
        struct S;
    ))
    .unwrap()
    .to_string();
    assert_eq!(a, b);
    let order = [
        "with_stream",
        "with_condition",
        "with_priority",
        "with_max_hz",
        "with_profile",
    ];
    let at: Vec<usize> = order.iter().map(|m| a.find(m).unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{a}");
    assert!(
        a.contains(&format!("from_bits ({}u32)", 2.0f32.to_bits())),
        "{a}"
    );

    let bare = expand_replicated(&parse_quote!(
        #[replicated]
        struct S;
    ))
    .unwrap()
    .to_string();
    assert!(!bare.contains("with_"), "{bare}");
}

#[test]
fn the_function_form_keeps_the_function_and_generates_its_message() {
    let out = expand_rpc(
        quote!(to_server, reliable, max_per_second = 4),
        quote!(
            pub fn request_reload(#[net(range = 0..=3)] slot: u8, r#weapon: NetEntity) -> bool {
                slot < 2
            }
        ),
    )
    .unwrap()
    .to_string();
    // The function, without its parameters' `#[net]`.
    assert!(
        out.contains("pub fn request_reload (slot : u8 , r#weapon : NetEntity) -> bool"),
        "{out}"
    );
    // The message, its fields carrying the `#[net]`.
    assert!(out.contains("pub struct RequestReload"), "{out}");
    assert!(
        out.contains("# [net (range = 0 ..= 3)] pub slot : u8 , pub r#weapon : NetEntity ,"),
        "{out}"
    );
    assert!(
        out.contains(
            "pub fn call (self) -> bool { request_reload (self . slot , self . r#weapon) }"
        ),
        "{out}"
    );
    assert!(out.contains("\"RequestReload\""), "{out}");
    assert!(out.contains("RpcDirection :: ToServer"), "{out}");
    assert!(out.contains("MAX_PER_SECOND : u16 = 4u16"), "{out}");
    assert_eq!(pascal_case("a__b_c1"), "AB C1".replace(' ', ""));
}

#[test]
fn rpc_name_drops_the_raw_prefix_and_keeps_the_item() {
    let out = expand_rpc(
        quote!(multicast, unreliable),
        quote!(
            enum r#Ping {
                A,
            }
        ),
    )
    .unwrap()
    .to_string();
    assert!(out.contains("\"Ping\""), "{out}");
    assert!(out.contains("enum r#Ping"), "{out}");
    assert!(out.contains("RpcDirection :: Multicast"), "{out}");
    assert!(out.contains("RELIABLE : bool = false"), "{out}");
    assert!(out.contains("MAX_PER_SECOND : u16 = 0u16"), "{out}");
}
