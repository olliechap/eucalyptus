//! Tracy's C++ client with the `tracy` feature
//! (reviews/wthr09-dlclose-ruling-2026-12-19.md).

#[test]
fn tracy_starts_on_the_first_profiler_and_not_at_load() {
    assert!(!tracy_client::Client::is_running(), "Tracy started at load");
    let profiler = euc_diagnostics::TracyProfiler::new();
    assert!(profiler.client_running());
    profiler.job("euc.test.tracy", || {});
    assert!(profiler.tracy_capture().contains("euc.test.tracy"));
}
