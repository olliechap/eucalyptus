//! Fuzzes memory's budget profile reader (`euc_diagnostics::parse_budget_profile`, MEM-13) and
//! validates whatever reads. Seeds: `seeds/memory_profile/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if let Ok(text) = std::str::from_utf8(bytes)
        && let Ok(profile) = euc_diagnostics::parse_budget_profile("fuzz", text)
    {
        let _ = profile.validate();
        let _ = profile.budgets.len();
    }
});
