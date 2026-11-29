//! VER-39: the fuzzer's quiet panic hook keeps the panics of fuzz inputs to itself and hands
//! every other panic to the hook it replaced. Alone in its binary, so its hook is the first.

use std::sync::atomic::{AtomicU32, Ordering};

use euc_verify_harness::fuzz::{Config, FailureKind, Fuzzer, Target};

static OURS: AtomicU32 = AtomicU32::new(0);

#[test]
fn panics_outside_an_input_reach_the_previous_hook() {
    std::panic::set_hook(Box::new(|_| {
        OURS.fetch_add(1, Ordering::SeqCst);
    }));
    let config = Config {
        cases: Some(1),
        ..Config::default()
    };
    let report = Fuzzer::new(None)
        .target(Target::new("p", [vec![0u8]], |_| {
            panic!("an input's panic")
        }))
        .run_with(&config);
    // The input's panic was recorded with its place, and not shown to our hook.
    match &report.failures[0].kind {
        FailureKind::Panic(message) => {
            assert!(
                message.starts_with("an input's panic at ") && message.contains("panic_hook.rs:"),
                "{message}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(OURS.load(Ordering::SeqCst), 0);
    // A panic on another thread, after the fuzzer's hook went in, reaches ours.
    assert!(std::thread::spawn(|| panic!("not an input"))
        .join()
        .is_err());
    assert_eq!(OURS.load(Ordering::SeqCst), 1);
    // And so does one on this thread once its input has ended.
    assert!(std::panic::catch_unwind(|| panic!("after the input")).is_err());
    assert_eq!(OURS.load(Ordering::SeqCst), 2);
}
