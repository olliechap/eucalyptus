//! The residency region rule (ONLN-13): `euc_online::valid_residency_region` mirrors
//! `euc_telemetry::valid_region`, which owns the format. This runs both on the same inputs, so
//! editing one rule without the other fails here.

#[test]
fn residency_region_rule_matches_telemetry() {
    let check = |s: &str| {
        assert_eq!(
            euc_online::valid_residency_region(s),
            euc_telemetry::valid_region(s),
            "the two rules disagree on {s:?}"
        );
    };
    for s in [
        "eu",
        "us-east-1",
        "a",
        "0123456789abcdef",
        "a-",
        "",
        "-eu",
        "EU",
        "eu west",
        "eu/../x",
        "0123456789abcdefg",
        "é",
        "eu_west",
        "eu.west",
        "1",
        "--",
        "a--b",
    ] {
        check(s);
    }
    // Every string of length 0 to 3 over a small alphabet of good and bad characters.
    let alphabet = ["a", "z", "0", "9", "-", "A", "_", ".", " ", "é"];
    let mut strings = vec![String::new()];
    for _ in 0..3 {
        let next: Vec<String> = strings
            .iter()
            .flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}")))
            .collect();
        for s in &next {
            check(s);
        }
        strings = next;
    }
    // The length boundaries.
    for len in [15, 16, 17] {
        check(&"a".repeat(len));
        check(&format!("{}-", "a".repeat(len - 1)));
    }
    assert_eq!(
        euc_online::MAX_RESIDENCY_REGION_LEN,
        euc_telemetry::MAX_REGION_LEN
    );
}
