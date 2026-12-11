xtask ci on branch head b47db4b6, Linux x86_64 cloud container (4 cores), --allow-missing deny, main's wasm32 ktx2_level_bytes one-liner applied locally only
ci: a Vulkan driver is installed (/usr/share/vulkan/icd.d/asahi_icd.json), so GPU tests must find an adapter: EUC_REQUIRE_GPU=1
ci: debug: CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
== lockfile
== format
== clippy
== clippy 2d client
== clippy 2d client wasm32
== clippy client gameplay-vfx
== clippy no opus
== clippy online dev auth
== clippy telemetry net
== clippy telemetry debuginfo
== clippy ui materials
== clippy gameplay world saves
== build the session child
== test
== test with debug info
== clippy memory without leak sampling
== test transport without tools
== test 2d client
== test client gameplay-vfx
== test no mesh cook
== test no mesh cook with opus
== test mesh cook without opus
== test without default features
== test online dev auth
== test telemetry net
== test telemetry debuginfo
== test ui materials
== test gameplay world saves
== web storage
== determinism
== miri
== layer check
== server check
== det math check
== code pin check
ci: code pin check failed
== code pin check
crates/networking/euc_anticheat/src/assist.rs:188: `AimAssistAuditor.targets_of` can hold a plugin's code or data (dyn) and has no row
crates/networking/euc_anticheat/src/assist.rs:247: `AimAssistAuditor::new` can hold a plugin's code or data (dyn) and has no row
code pin check failed: every place a plugin's code or data can be held is classified in ci/code-pins/allow.ron (SCRIPT-32; euc_kernel::code_pin)
ci: code pin check failed

Steps after the code pin check, run one by one:
check-test-hooks ok; check-feature-tests ok; proto --check ok; check-settings ok; check-plan ok; check-provenance ok; budgets-sync --check ok; rustdoc ok
Not run: fuzz clippy, browser smoke, clippy browser crates wasm32, wasm tests, cargo deny (not installed).

After merging main at 313d0995 (which holds the aim-assist code-pin rows), on 4c7ab745:
check-code-pins ok (738 holders classified); check-test-hooks, check-feature-tests, proto --check, check-settings, check-plan, check-provenance and budgets-sync --check ok.
main changed euc_physics (regions, snapshots, world): euc_physics fmt and clippy (test-faults, all targets, -D warnings) clean, and its full suite in release with test-faults passes.
