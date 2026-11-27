//! Running an allocation-counting test alone, in a binary of its own with `harness = false`, so
//! libtest does no bookkeeping around it. The test counts only its own thread's allocations
//! (`CountingAllocator::measure`, TRAN-30), so the threads around it need no guard on any OS.

/// Runs one counting test as the binary's only work, printing its name and result.
pub fn run(name: &str, test: fn()) {
    println!("running 1 test (harness = false)");
    test();
    println!("test {name} ... ok");
}
