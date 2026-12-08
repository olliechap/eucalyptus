//! KERN-37: the server loop owns the process's memory frame. Alone in its binary, since the
//! frame is one per process.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_kernel::{App, AppDesc, AppMode, ManualLoopClock};
use euc_memory::{MemTag, MemoryBudget, MemorySystem, PressureLevel};

fn after(n: u64) -> impl FnMut() -> bool {
    let ran = Arc::new(AtomicU64::new(0));
    move || ran.fetch_add(1, Ordering::Relaxed) >= n
}

#[test]
fn a_server_run_ends_one_memory_frame_a_tick_and_a_refusal_decays_by_the_hold() {
    let mut app = App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let tag = MemTag::Ai;
    MemorySystem::init(vec![MemoryBudget {
        tag,
        soft_bytes: 0,
        hard_bytes: 100,
    }]);
    MemorySystem::set_refusal_hold_frames(3);
    MemorySystem::try_reserve(tag, 60).unwrap();
    assert!(MemorySystem::try_reserve(tag, 50).is_err());
    assert_eq!(MemorySystem::pressure(), PressureLevel::Hard);

    let start = MemorySystem::frame();
    let levels = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&levels);
    let mut clock = ManualLoopClock::new(0);
    let summary = app
        .run_server(&mut clock, after(5), move |_| {
            seen.lock().unwrap().push(MemorySystem::pressure());
        })
        .unwrap();
    assert_eq!(summary.ticks, 5);
    assert_eq!(MemorySystem::frame(), start + 5, "one memory frame a tick");
    // Hard for the hold's three frames, then over.
    assert_eq!(
        *levels.lock().unwrap(),
        [
            PressureLevel::Hard,
            PressureLevel::Hard,
            PressureLevel::Hard,
            PressureLevel::Ok,
            PressureLevel::Ok
        ]
    );
    // The run released the frame, so another owner can take it.
    let owner = MemorySystem::claim_frame();
    assert!(owner.is_some(), "the run let the frame go");
    drop(owner);

    // While someone else owns the frame, a run goes without and ends none.
    let other = MemorySystem::claim_frame().unwrap();
    let before = MemorySystem::frame();
    app.run_server(&mut clock, after(3), |_| {}).unwrap();
    assert_eq!(MemorySystem::frame(), before);
    drop(other);
    MemorySystem::release(tag, 60);
    MemorySystem::init(Vec::new());
}
