//! `xtask wasm-test` (BUILD-33): the tests that run only in a browser build, run on
//! `wasm32-unknown-unknown` in node by the pinned `wasm-bindgen-test-runner`. Those tests are
//! `#[wasm_bindgen_test]` functions, since the runner runs nothing else. The step fails when a
//! test fails, and when a test this file names did not run, so a test that loses its attribute
//! (and so silently stops running) fails it too.

use std::path::Path;
use std::process::{Command, Stdio};

/// The browser build's target.
pub const TARGET: &str = "wasm32-unknown-unknown";

/// The crates whose library tests run on wasm32.
pub const CRATES: &[&str] = &[
    "euc_kernel",
    "euc_memory",
    "euc_rhi",
    "euc_audio_codec",
    "euc_transport",
    "euc_online",
    "euc_platform",
    "euc_env_water",
];

/// Crates whose library tests run on wasm32 lean, each in a run of its own with these features
/// and no default ones: euc_client's defaults link TLS, which a browser build does not
/// (KERN-19), and its browser connector is in `net` (KERN-45).
pub const LEAN_CRATES: &[(&str, &str)] = &[("euc_client", "net")];

/// Tests that must run and pass on wasm32: KERN-32's, MEM-18's, MEM-07's, RHI-34's, AUD-20's (and
/// AUD-22's), TRAN-34's, ONLN-26's, KERN-45's, PLAT-36's, PLAT-38's, PLAT-39's, ENV-33's and ENV-41's.
/// Others may
/// run beside them. Node has no WebCodecs, so AUD-20's checks the refusal there; its decode test
/// runs here too and checks the decode only in a browser that has WebCodecs.
pub const REQUIRED: &[&str] = &[
    "tests::a_browser_pool_has_no_workers",
    "tests::a_build_without_threads_starts_no_workers",
    "latency::tests::a_browser_never_paces",
    "cells::tests::a_web_cell_takes_a_capped_block_at_its_first_allocation_and_is_charged_for_it",
    "r#virtual::tests::whole_block_first_allocations_past_a_page_are_aligned",
    "r#virtual::tests::whole_block_a_refused_block_is_refunded_and_retried",
    "r#virtual::tests::whole_block_a_range_never_committed_frees_nothing",
    "r#virtual::tests::a_whole_block_range_decommits_nothing",
    "profile::tests::auto_picks_web_in_a_browser",
    "profile::tests::builtin_hard_budgets_fit_the_limit_less_headroom",
    "profile::tests::every_builtin_profile_validates",
    "profile::tests::linear_memory_is_known_only_on_wasm32",
    "profile::tests::the_web_profile_fits_a_tab",
    "web_tests::a_page_without_webcodecs_refuses_opus",
    "web_tests::webcodecs_decodes_the_cooked_packets_as_libopus_does",
    "web_tests::a_reset_whose_new_decoder_fails_reports_that_failure_after",
    "web_tests::a_page_without_web_transport_refuses_the_session",
    "web_tests::datagrams_travel_through_the_session",
    "web_tests::a_refused_or_ended_session_is_closed",
    "web_tests::the_wall_clock_reads_the_pages_time",
    "fetch::tests::a_page_without_fetch_refuses_the_transport",
    "fetch::tests::a_call_posts_grpc_web_and_reads_its_reply",
    "fetch::tests::statuses_come_from_the_head_the_http_status_or_the_trailers",
    "fetch::tests::a_reply_past_the_cap_is_refused_and_its_fetch_aborted",
    "fetch::tests::a_failed_fetch_is_a_transport_error",
    "fetch::tests::cancel_and_drop_abort_the_fetches",
    "fetch::tests::late_calls_are_reaped_and_the_queue_is_capped",
    "fetch::tests::a_client_signs_in_and_reads_its_profile_over_fetch",
    "net_web::tests::the_gateway_parser_takes_https_and_hex_and_refuses_the_rest",
    "net_web::tests::a_release_build_drops_the_hashes_and_warns",
    "net_web::tests::the_connector_is_ready_once_the_session_opens",
    "net_web::tests::a_session_that_closes_first_fails_naming_the_gateway",
    "net_web::tests::a_session_that_never_opens_fails_at_the_deadline",
    "net_web::tests::no_failure_text_holds_a_token",
    "entropy::tests::try_entropy_seed_works_on_this_platform",
    "entropy::tests::two_seeds_differ",
    "page::web_tests::hidden_and_shown_raise_page_events",
    "page::web_tests::the_context_menu_is_cancelled_over_the_canvas",
    "page::web_tests::fullscreen_locks_landscape_and_leaving_unlocks",
    "page::web_tests::a_refused_lock_is_caught_and_not_asked_every_frame",
    "page::web_tests::a_page_without_the_api_is_skipped",
    "page::web_tests::a_refused_pointer_lock_is_heard_with_and_without_a_promise",
    "vibrate::web_tests::the_page_is_asked_to_vibrate_with_the_pattern",
    "vibrate::web_tests::a_browser_without_vibration_is_skipped",
    "rocks::tests::the_same_bits_everywhere",
    "cascade::tests::the_seas_bits_are_the_same_everywhere",
];

/// What the step needs that this machine lacks, or `None`: node, the wasm32 target and the
/// `wasm-bindgen-test-runner` of the pinned wasm-bindgen.
pub fn missing(engine: &Path) -> Option<String> {
    let mut missing = Vec::new();
    let node = Command::new("node")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !node.is_ok_and(|s| s.success()) {
        missing.push("no node on PATH (the test runner runs the tests in it)".to_string());
    }
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(engine)
        .output()
        .ok()
        .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    if !sysroot.is_some_and(|root| root.join("lib/rustlib").join(TARGET).is_dir()) {
        missing.push(format!("no {TARGET} target (rustup target add {TARGET})"));
    }
    let pinned = std::fs::read_to_string(engine.join("Cargo.lock"))
        .ok()
        .and_then(|lock| crate::web::wasm_bindgen_version(&lock))
        .unwrap_or_default();
    let installed = Command::new("wasm-bindgen-test-runner")
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    if let Err(err) = check_runner(&pinned, installed.as_deref()) {
        missing.push(err);
    }
    (!missing.is_empty()).then(|| missing.join("; "))
}

/// The runner's `--version` output against the pinned wasm-bindgen: they must match exactly.
pub fn check_runner(pinned: &str, installed: Option<&str>) -> Result<(), String> {
    let install = format!("cargo install wasm-bindgen-cli --version {pinned} --locked");
    match installed.and_then(|out| out.split_whitespace().nth(1)) {
        Some(found) if found == pinned => Ok(()),
        Some(found) => Err(format!(
            "wasm-bindgen-test-runner {found} is installed but the engine pins wasm-bindgen {pinned}; run {install}"
        )),
        None => Err(format!(
            "no wasm-bindgen-test-runner on PATH (the engine pins wasm-bindgen {pinned}); run {install}"
        )),
    }
}

/// Checks the test run's output: every [`REQUIRED`] test passed, none failed, and no test
/// binary ran nothing. `Err` names what is wrong.
pub fn check_output(output: &str, required: &[&str]) -> Result<usize, String> {
    let mut problems = Vec::new();
    if output.contains("no tests to run") {
        problems.push(
            "a test binary ran no tests: its wasm-only tests lack #[wasm_bindgen_test]".to_string(),
        );
    }
    let mut passed = 0;
    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("test ") else {
            continue;
        };
        let Some((name, verdict)) = rest.split_once(" ... ") else {
            continue;
        };
        match verdict.trim() {
            "ok" => passed += 1,
            "ignored" => {}
            other => problems.push(format!("{name}: {other}")),
        }
    }
    for name in required {
        if !output.contains(&format!("test {name} ... ok")) {
            problems.push(format!("{name} did not run and pass"));
        }
    }
    if problems.is_empty() {
        Ok(passed)
    } else {
        Err(problems.join("; "))
    }
}

/// Runs the wasm-only tests and checks them; `Err` says why the step fails.
pub fn run(engine: &Path) -> Result<usize, String> {
    if let Some(why) = missing(engine) {
        return Err(why);
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let test = |args: &[&str]| {
        Command::new(&cargo)
            .args(["test", "--no-fail-fast", "--target", TARGET, "--lib"])
            .args(args)
            .env(
                "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER",
                "wasm-bindgen-test-runner",
            )
            .current_dir(engine)
            .stderr(Stdio::inherit())
            .output()
            .map_err(|err| format!("could not start cargo: {err}"))
    };
    let mut args = Vec::new();
    for name in CRATES {
        args.extend(["-p", name]);
    }
    let mut runs = vec![test(&args)?];
    for (name, features) in LEAN_CRATES {
        runs.push(test(&[
            "-p",
            name,
            "--no-default-features",
            "--features",
            features,
        ])?);
    }
    let mut stdout = String::new();
    let mut failed = None;
    for output in &runs {
        stdout.push_str(&String::from_utf8_lossy(&output.stdout));
        if !output.status.success() && failed.is_none() {
            failed = Some(output.status);
        }
    }
    print!("{stdout}");
    let checked = check_output(&stdout, REQUIRED);
    if let Some(status) = failed {
        return Err(match checked {
            Err(why) => why,
            Ok(_) => format!("cargo test exited with {status}"),
        });
    }
    checked
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSED: &str = "running 2 tests\n\
                          test tests::a ... ok\n\
                          test tests::b ... ok\n\n\
                          test result: ok. 2 passed; 0 failed; 0 ignored; 0 filtered out\n";

    #[test]
    fn a_passing_run_counts_its_tests() {
        assert_eq!(check_output(PASSED, &["tests::a", "tests::b"]), Ok(2));
    }

    /// The fixture: a failing wasm-only test fails the step and is named.
    #[test]
    fn a_failing_test_fails_the_step() {
        let failed = "running 2 tests\ntest tests::a ... ok\ntest tests::b ... FAIL\n\n\
                      test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 filtered out\n";
        let err = check_output(failed, &["tests::a"]).unwrap_err();
        assert!(err.contains("tests::b: FAIL"), "{err}");
        let err = check_output(failed, &["tests::b"]).unwrap_err();
        assert!(err.contains("tests::b did not run and pass"), "{err}");
    }

    /// A test that loses `#[wasm_bindgen_test]` stops running: the runner says so, and the
    /// named test is missing.
    #[test]
    fn a_test_that_did_not_run_fails_the_step() {
        let none = "no tests to run!\n";
        let err = check_output(none, &["tests::a"]).unwrap_err();
        assert!(err.contains("ran no tests"), "{err}");
        assert!(err.contains("tests::a did not run and pass"), "{err}");
        let err = check_output(PASSED, &["tests::c"]).unwrap_err();
        assert!(err.contains("tests::c did not run and pass"), "{err}");
    }

    #[test]
    fn the_runner_must_match_the_pinned_wasm_bindgen() {
        assert!(check_runner("0.2.130", Some("wasm-bindgen-test-runner 0.2.130\n")).is_ok());
        let err = check_runner("0.2.130", Some("wasm-bindgen-test-runner 0.2.100\n")).unwrap_err();
        assert!(
            err.contains("0.2.100") && err.contains("--version 0.2.130"),
            "{err}"
        );
        let err = check_runner("0.2.130", None).unwrap_err();
        assert!(err.contains("no wasm-bindgen-test-runner"), "{err}");
    }
}
