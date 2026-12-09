# PHYS-27, PHYS-35: the gate at 425dd9ef (main d82d9b5)

4-vCPU Ubuntu 24.04 cloud container, lavapipe, cargo-deny 0.20.2, no wasm-bindgen-cli.

1. Full `cargo run -p xtask -- ci`: lockfile, format, clippy, `test` and every feature-variant test step passed (the one failure, `helper_that_fails`, is the deliberate one); stopped by the session's 2-hour command limit inside `web storage`.
2. `cargo run -p xtask -- ci --affected --base origin/main --allow-missing chromium`: every step through `clippy browser crates wasm32` passed (web storage, determinism, miri, layer, server, det math, test-hooks, proto, settings, build plan, provenance, rustdoc, fuzz clippy, budgets); browser smoke skipped (no wasm-bindgen); stopped at `wasm tests` for want of `wasm-bindgen-test-runner`.
3. `cargo deny check advisories licenses sources bans`: ok.

Step list of run 2:
```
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
== test-hooks check
== proto check
== settings check
== build plan check
== provenance check
== rustdoc
== fuzz clippy
== budgets check
== browser smoke
== clippy browser crates wasm32
== wasm tests
ci: wasm tests failed
exit 1
```
