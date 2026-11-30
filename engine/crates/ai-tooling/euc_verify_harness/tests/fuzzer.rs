//! VER-07: the fuzzer's own behaviour, on toy targets. The allocation probe here is a counter the
//! targets set themselves, so the bound is tested without a counting allocator.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use euc_verify_harness::fuzz::{
    case_rng, mutate, round_trip, AllocBound, AllocProbe, Config, FailureKind, Fuzzer, Target,
};

/// Tests here share the probe's counter, so they run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
static LARGEST: AtomicU64 = AtomicU64::new(0);

const PROBE: AllocProbe = AllocProbe {
    reset: || LARGEST.store(0, Ordering::SeqCst),
    largest: || LARGEST.load(Ordering::SeqCst),
};

fn smoke(cases: u64) -> Config {
    Config {
        cases: Some(cases),
        ..Config::default()
    }
}

fn seeds() -> Vec<Vec<u8>> {
    vec![b"MAGIC\x01\x02\x03\x04".to_vec(), vec![0; 32]]
}

#[test]
fn inputs_are_the_same_for_a_seed_and_differ_across_seeds() {
    let target = Target::new("t", seeds(), |_| {});
    let a: Vec<Vec<u8>> = (0..64).map(|case| target.input(1, case)).collect();
    let b: Vec<Vec<u8>> = (0..64).map(|case| target.input(1, case)).collect();
    let c: Vec<Vec<u8>> = (0..64).map(|case| target.input(2, case)).collect();
    assert_eq!(a, b);
    assert_ne!(a[2..], c[2..]);
    // Another target name under the same seed gets other inputs too.
    let other = Target::new("u", seeds(), |_| {});
    let d: Vec<Vec<u8>> = (0..64).map(|case| other.input(1, case)).collect();
    assert_ne!(a[2..], d[2..]);
    // The mutator itself is a function of its stream.
    let s = seeds();
    assert_eq!(
        mutate(&mut case_rng(9, "x", 3), &s, 1024),
        mutate(&mut case_rng(9, "x", 3), &s, 1024)
    );
}

#[test]
fn the_seeds_run_first_unchanged() {
    let target = Target::new("t", seeds(), |_| {});
    assert_eq!(target.input(5, 0), seeds()[0]);
    assert_eq!(target.input(5, 1), seeds()[1]);
    // More seeds than cases: every seed still runs.
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    let many: Vec<Vec<u8>> = (0..10u8).map(|i| vec![i]).collect();
    let report = Fuzzer::new(None)
        .target(Target::new("many", many, |_| {
            SEEN.fetch_add(1, Ordering::SeqCst);
        }))
        .run_with(&smoke(3));
    assert_eq!(report.runs[0].cases, 10);
    assert!(
        !report.runs[0].failed,
        "a target whose inputs pass has not failed"
    );
    assert_eq!(SEEN.load(Ordering::SeqCst), 10);
}

#[test]
fn a_panicking_target_fails_with_a_reproducer_that_replays() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Panics on any input whose first byte is 0xFF: the seeds pass, a mutation finds it.
    let fragile = |bytes: &[u8]| {
        if bytes.first() == Some(&0xFF) {
            panic!("first byte 0xFF");
        }
    };
    let report = Fuzzer::new(None)
        .target(Target::new("fragile", seeds(), fragile))
        .run_with(&smoke(20_000));
    assert_eq!(report.failures.len(), 1, "{report}");
    let failure = &report.failures[0];
    assert!(matches!(&failure.kind, FailureKind::Panic(m) if m.contains("first byte 0xFF")));
    let case = failure.case.expect("a numbered case");
    assert!(case >= 2, "the seeds pass");
    assert!(report.runs[0].failed);
    assert_eq!(
        report.runs[0].cases,
        case + 1,
        "the run stops at its failure"
    );
    let file = failure.reproducer.clone().expect("a reproducer");
    assert_eq!(
        file.file_name().unwrap().to_str().unwrap(),
        format!("seed-{:x}-case-{case}.bin", failure.seed)
    );
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(bytes[0], 0xFF);
    // The same seed and case make the same input.
    assert_eq!(
        Target::new("fragile", seeds(), |_| {}).input(failure.seed, case),
        bytes
    );
    let line = failure.to_string();
    assert!(line.starts_with("fuzz failure: target=fragile "), "{line}");
    assert!(line.contains("kind=panic"), "{line}");
    assert!(line.contains("EUC_FUZZ_REPLAY="), "{line}");

    // Replaying the file runs it alone and fails the same way.
    let replay = Config {
        replay: Some(file.clone()),
        ..Config::default()
    };
    let again = Fuzzer::new(None)
        .target(Target::new("fragile", seeds(), fragile))
        .run_with(&replay);
    assert_eq!(again.runs[0].cases, 1);
    assert!(
        again.runs[0].failed,
        "a failed replay marks its target failed"
    );
    assert_eq!(again.failures.len(), 1);
    assert_eq!(again.failures[0].case, None);
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn an_allocation_past_the_bound_fails_and_one_inside_it_passes() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bound = AllocBound {
        floor: 1000,
        per_byte: 2,
    };
    // Claims the input length times 2: inside the bound for every input.
    let fits = Fuzzer::new(Some(PROBE))
        .target(
            Target::new("fits", seeds(), |bytes| {
                LARGEST.fetch_max(2 * bytes.len() as u64, Ordering::SeqCst);
            })
            .alloc_bound(bound),
        )
        .run_with(&smoke(200));
    assert!(fits.failures.is_empty(), "{fits}");
    // Claims a count read from the input, as an unchecked decoder would.
    let greedy = Fuzzer::new(Some(PROBE))
        .target(
            Target::new("greedy", seeds(), |bytes| {
                let claimed = bytes.get(5).copied().unwrap_or(0) as u64 * 1000;
                LARGEST.fetch_max(claimed, Ordering::SeqCst);
            })
            .alloc_bound(bound),
        )
        .run_with(&smoke(20_000));
    assert_eq!(greedy.failures.len(), 1, "{greedy}");
    match greedy.failures[0].kind {
        FailureKind::Alloc { bytes, bound } => assert!(bytes > bound && bound == 1000),
        ref other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(
        greedy.failures[0]
            .reproducer
            .as_ref()
            .unwrap()
            .parent()
            .unwrap(),
    );
}

#[test]
fn a_fixup_runs_before_every_input() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // The fixup writes a one-byte checksum last; the target refuses anything else, as a decoder
    // with a checksum would, so every input reaches it with a good one.
    let sum = |bytes: &[u8]| bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    let report = Fuzzer::new(None)
        .target(
            Target::new("sealed", seeds(), move |bytes| {
                let (last, body) = bytes.split_last().expect("the fixup leaves a byte");
                assert_eq!(*last, sum(body), "unsealed input");
            })
            .fixup(move |bytes| {
                if bytes.is_empty() {
                    bytes.push(0);
                }
                let n = bytes.len() - 1;
                bytes[n] = sum(&bytes[..n]);
            }),
        )
        .run_with(&smoke(2000));
    assert!(report.failures.is_empty(), "{report}");
}

#[test]
fn a_round_trip_that_writes_different_bytes_fails() {
    // A faithful codec: length-prefixed bytes.
    let decode = |b: &[u8]| -> Result<Vec<u8>, String> {
        let (&n, rest) = b.split_first().ok_or("empty")?;
        rest.get(..n as usize)
            .map(<[u8]>::to_vec)
            .ok_or("short".into())
    };
    let encode = |v: &Vec<u8>| {
        let mut out = vec![v.len() as u8];
        out.extend_from_slice(v);
        out
    };
    round_trip(&[3, 1, 2, 3, 9, 9], decode, encode);
    round_trip(&[], decode, encode);
    // A writer that adds a byte each time it writes.
    let growing = |v: &Vec<u8>| {
        let mut out = vec![(v.len() + 1) as u8];
        out.extend_from_slice(v);
        out.push(0);
        out
    };
    let caught = std::panic::catch_unwind(|| round_trip(&[2, 7, 7], decode, growing));
    let message = caught.unwrap_err();
    let text = message.downcast_ref::<String>().unwrap();
    // [2, 7, 7] decodes to [7, 7]; written as [3, 7, 7, 0], which decodes to [7, 7, 0] and is
    // written as [4, 7, 7, 0, 0]: the first byte differs.
    assert_eq!(
        text,
        "round trip: writing a decoded value twice gave different bytes (4 then 5 bytes, first \
         difference at byte 0)"
    );
    // A writer whose second write differs later: the first difference is where it is.
    // [7, 7] is written [2, 9, 9], which decodes to [9, 9] and is written [2, 9, 11].
    let tagged = |v: &Vec<u8>| vec![2, 9, v.len() as u8 + v[0]];
    let caught = std::panic::catch_unwind(|| round_trip(&[2, 7, 7], decode, tagged));
    let text = caught
        .unwrap_err()
        .downcast_ref::<String>()
        .cloned()
        .unwrap();
    assert!(
        text.ends_with("(3 then 3 bytes, first difference at byte 2)"),
        "{text}"
    );
    // A writer whose bytes do not decode.
    let broken = |_: &Vec<u8>| vec![9];
    let caught = std::panic::catch_unwind(|| round_trip(&[1, 7], decode, broken));
    let text = caught
        .unwrap_err()
        .downcast_ref::<String>()
        .cloned()
        .unwrap();
    assert_eq!(
        text,
        "round trip: the 1 bytes written from a decoded value do not decode: \"short\""
    );
}

#[test]
fn a_target_keeps_its_name_and_length_limit() {
    let target = Target::new("short", seeds(), |_| {}).max_len(5);
    assert_eq!(target.name(), "short");
    assert!((2..500).all(|case| target.input(3, case).len() <= 5));
    assert!((2..500).any(|case| target.input(3, case).len() == 5));
}

#[test]
fn a_target_filter_runs_only_matching_targets() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let config = Config {
        filter: Some("mesh".into()),
        ..smoke(5)
    };
    let report = Fuzzer::new(None)
        .target(Target::new("mesh_v2", seeds(), |_| {}))
        .target(Target::new("texture", seeds(), |_| panic!("not run")))
        .target(Target::new("skinned_mesh", seeds(), |_| {}))
        .run_with(&config);
    let names: Vec<&str> = report.runs.iter().map(|r| r.target.as_str()).collect();
    assert_eq!(names, ["mesh_v2", "skinned_mesh"]);
    assert!(report.failures.is_empty());
}

#[test]
fn a_time_budget_runs_until_it_is_spent() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // One second, no count: the target runs many inputs and stops by itself.
    let config = Config {
        cases: None,
        seconds: Some(1),
        ..Config::default()
    };
    let report = Fuzzer::new(None)
        .target(Target::new("timed", seeds(), |_| {}))
        .run_with(&config);
    assert!(report.runs[0].cases > 2, "{report}");
    assert!((1000..5000).contains(&report.runs[0].millis), "{report}");
}
