//! The server tick loop allocates nothing per tick (KERN-10): a run of 4,096 ticks allocates
//! exactly as much as a run of 16. Exactly one test in its own binary with `harness = false`
//! (`common::alone`, copied from `euc_transport`). It counts only this thread's allocations
//! (`CountingAllocator::measure`, TRAN-30): the server loop runs on it, with no job workers.

mod common;

use euc_kernel::{App, AppDesc, AppMode, FramePhase, ManualLoopClock};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    common::alone::run(
        "server_loop_allocates_nothing_per_tick",
        server_loop_allocates_nothing_per_tick,
    );
}

/// Allocations made by one `run_server` call of `ticks` ticks.
fn allocations_over(app: &mut App, clock: &mut ManualLoopClock, ticks: u64) -> u64 {
    let mut left = ticks;
    let mut stop = move || {
        let done = left == 0;
        left = left.saturating_sub(1);
        done
    };
    let (summary, allocations) =
        GLOBAL.measure(|| app.run_server(clock, &mut stop, |_| {}).unwrap());
    assert_eq!(summary.ticks, ticks);
    allocations
}

fn server_loop_allocates_nothing_per_tick() {
    let mut app = App::new(AppDesc {
        mode: AppMode::Server,
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let mut clock = ManualLoopClock::new(0);
    let time = clock.handle();
    for phase in [
        FramePhase::NetReceive,
        FramePhase::Tick,
        FramePhase::PostTick,
        FramePhase::NetSend,
        FramePhase::AgentSync,
    ] {
        let time = time.clone();
        app.frame_loop_mut()
            .add_phase_callback(phase, 0, "busy", move |_| time.advance(100_000));
    }
    // One tick first, so the per-tick callback log has its capacity before either count.
    allocations_over(&mut app, &mut clock, 1);
    let short = allocations_over(&mut app, &mut clock, 16);
    let long = allocations_over(&mut app, &mut clock, 4_096);
    assert_eq!(
        long, short,
        "4,096 ticks allocated {long} times, 16 ticks {short}: something allocates per tick"
    );
}
