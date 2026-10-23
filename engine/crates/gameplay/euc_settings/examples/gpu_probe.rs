//! Runs the settings probe's canned timed pass on this machine's best GPU and prints what
//! SET-02 needs to calibrate the bands in `timed_tier`: the GPU, its driver, and the pass's
//! 1080p time over several runs, with the tier each run gives today.
//!
//! `cargo run --release -p euc_settings --example gpu_probe`

use std::time::Duration;

use euc_rhi::{run_timed_pass, Device, TimedPassDesc};
use euc_settings::timed_tier;

const RUNS: usize = 5;

fn main() {
    let device = match Device::headless() {
        Ok(device) => device,
        Err(err) => {
            eprintln!("no GPU to probe: {err}");
            std::process::exit(1);
        }
    };
    let info = device.info();
    println!("gpu: {}", info.name);
    println!(
        "vendor: {:?} ({:#06x}), device {:#06x}, {:?}, {:?}",
        info.vendor, info.vendor_id, info.device_id, info.device_type, info.backend
    );
    println!("driver: {}", info.driver_version);
    // The game's probe runs the default desc once; a longer budget here steadies the median.
    let desc = TimedPassDesc {
        passes: 32,
        budget: Duration::from_secs(2),
        ..TimedPassDesc::default()
    };
    let mut frames = Vec::new();
    for run in 1..=RUNS {
        match run_timed_pass(&device, &desc) {
            Ok(pass) => {
                println!(
                    "run {run}: {} passes, median {:.3} ms, fastest {:.3} ms at {}x{}, 1080p {} us, {:?}, tier {:?}",
                    pass.passes,
                    pass.median_ms,
                    pass.fastest_ms,
                    pass.width,
                    pass.height,
                    pass.frame_us(),
                    pass.clock,
                    timed_tier(pass.frame_us())
                );
                frames.push(pass.frame_us());
            }
            Err(err) => {
                eprintln!("run {run}: the pass failed: {err}");
                std::process::exit(1);
            }
        }
    }
    frames.sort_unstable();
    let median = frames[frames.len() / 2];
    println!(
        "summary: 1080p median {median} us over {RUNS} runs (min {}, max {}), tier {:?}",
        frames[0],
        frames[frames.len() - 1],
        timed_tier(median)
    );
}
