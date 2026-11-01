//! Per-view draw runs (VFX-07): which emitters draw together and in what order.
//!
//! Each view orders its visible emitters back to front by the centre of their bounds and
//! merges neighbours that draw with the same pipeline, group 2 and group 3 into one run. The
//! GPU gather keys every particle by its run ([`sort_key`]), so after the bitonic sort each
//! run's particles are contiguous and far to near, and each run is one indirect draw. Past
//! [`MAX_DRAW_RUNS`] runs the order collapses to one run per draw, so cost stays bounded.

use euc_materials::ParticleInputs;
use euc_math::Vec3;
use euc_rhi::{BindGroup, PipelineHandle};
use euc_vfx_graph::VfxRenderer;

/// Most runs one view draws.
pub const MAX_DRAW_RUNS: usize = 1024;

/// The job slot of an emitter this view does not draw.
pub const NO_SLOT: u32 = u32::MAX;

/// Bits of [`sort_key`] below the run slot: the distance's top bits.
pub(crate) const KEY_SLOT_SHIFT: u32 = 22;
/// The distance bits' mask in [`sort_key`].
pub(crate) const KEY_DISTANCE_MASK: u32 = 0x3F_FFFF;

/// What one run binds: the material pipeline, its group 3, and which group 2 it expects; and
/// how it draws: its renderer, and for a ribbon the effect it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawKey {
    pub pipeline: PipelineHandle,
    pub group: BindGroup,
    pub inputs: ParticleInputs,
    pub renderer: VfxRenderer,
    /// A ribbon's job record plus one, so each running ribbon is a run of its own (its
    /// segments join neighbouring entries); 0 for every other renderer.
    pub chain: u32,
    /// The run paints an occluding effect's smoke target (VFX-11), so it never merges with a
    /// run that draws into the scene.
    pub occluding: bool,
}

/// One drawn emitter job of this frame. `K` is what a run binds, [`DrawKey`] outside tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunInput<K = DrawKey> {
    /// The emitter's counter record: the tie-break, never hash order.
    pub record: u32,
    /// Its bounds' centre relative to the scene origin.
    pub centre: Vec3,
    pub key: K,
    /// Whether its bounds meet this view's frustum.
    pub visible: bool,
}

/// A view's runs: each job's run slot (or [`NO_SLOT`]) and each run's draw, far to near.
#[derive(Clone, Debug, PartialEq)]
pub struct RunPlan<K = DrawKey> {
    pub job_slots: Vec<u32>,
    pub runs: Vec<K>,
    /// The runs were over the limit and collapsed to one per draw.
    pub collapsed: bool,
    /// Jobs not drawn because their draw was past the limit after collapsing.
    pub dropped: u32,
}

/// The view's runs for `jobs` seen from `camera` (relative to the scene origin), at most
/// `max_runs`.
pub fn plan_runs<K: Copy + PartialEq>(
    jobs: &[RunInput<K>],
    camera: Vec3,
    max_runs: usize,
) -> RunPlan<K> {
    let mut job_slots = vec![NO_SLOT; jobs.len()];
    let mut order: Vec<(usize, f32)> = jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| j.visible)
        .map(|(i, j)| (i, (j.centre - camera).length()))
        .collect();
    // Farthest first; ties by record.
    order.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(jobs[a.0].record.cmp(&jobs[b.0].record))
    });
    let mut runs: Vec<K> = Vec::new();
    for &(i, _) in &order {
        if runs.last() != Some(&jobs[i].key) {
            runs.push(jobs[i].key);
        }
        job_slots[i] = runs.len() as u32 - 1;
    }
    if runs.len() <= max_runs {
        return RunPlan {
            job_slots,
            runs,
            collapsed: false,
            dropped: 0,
        };
    }
    // One run per distinct draw, ordered by its farthest job.
    let mut keys: Vec<K> = Vec::new();
    let mut dropped = 0;
    for &(i, _) in &order {
        let key = jobs[i].key;
        let slot = match keys.iter().position(|k| *k == key) {
            Some(slot) => slot,
            None => {
                keys.push(key);
                keys.len() - 1
            }
        };
        if slot < max_runs {
            job_slots[i] = slot as u32;
        } else {
            job_slots[i] = NO_SLOT;
            dropped += 1;
        }
    }
    keys.truncate(max_runs);
    RunPlan {
        job_slots,
        runs: keys,
        collapsed: true,
        dropped,
    }
}

/// The gather's key: `((MAX_DRAW_RUNS − 1 − slot) << 22) | ((distance.max(1e-6).to_bits() >> 9)
/// & 0x3F_FFFF)`. Descending keys draw run 0 first and, within a run, the farthest particle
/// first.
pub fn sort_key(slot: u32, distance: f32) -> u32 {
    let run = (MAX_DRAW_RUNS as u32 - 1 - slot) << KEY_SLOT_SHIFT;
    run | ((distance.max(1e-6).to_bits() >> 9) & KEY_DISTANCE_MASK)
}

/// A ribbon particle's key: the run, then its age in spawns, `(next − serial) & 0x3F_FFFF`,
/// where `next` is the spawn number after the last step's, so a ribbon's entries run oldest to
/// newest. Wrapping counters keep the order while fewer than 2^22 particles live.
pub fn ribbon_key(slot: u32, serial: u32, next: u32) -> u32 {
    let run = (MAX_DRAW_RUNS as u32 - 1 - slot) << KEY_SLOT_SHIFT;
    run | (next.wrapping_sub(serial) & KEY_DISTANCE_MASK)
}

/// The job slot bit that marks a ribbon's job: its gather keys by spawn number.
pub const RIBBON_SLOT: u32 = 1 << 31;

#[cfg(test)]
mod tests {
    use super::*;

    /// A draw, by number: the plan only compares keys.
    fn key(n: u32) -> u32 {
        n
    }

    fn job(record: u32, distance: f32, key: u32) -> RunInput<u32> {
        RunInput {
            record,
            centre: Vec3::new(0.0, 0.0, -distance),
            key,
            visible: true,
        }
    }

    #[test]
    fn run_order_is_far_to_near_and_merges_equal_draws() {
        let (a, b) = (key(1), key(2));
        let jobs = [
            job(0, 9.0, a),
            job(1, 7.0, a),
            job(2, 7.0, b),
            job(3, 4.0, b),
            job(4, 2.0, a),
        ];
        let plan = plan_runs(&jobs, Vec3::ZERO, MAX_DRAW_RUNS);
        assert_eq!(plan.runs, vec![a, b, a]);
        assert_eq!(plan.job_slots, vec![0, 0, 1, 1, 2]);
        assert!(!plan.collapsed);
        // The 7–7 tie goes by record, whatever the input order.
        let swapped = [jobs[0], jobs[2], jobs[1], jobs[3], jobs[4]];
        let plan = plan_runs(&swapped, Vec3::ZERO, MAX_DRAW_RUNS);
        assert_eq!(plan.runs, vec![a, b, a]);
        assert_eq!(plan.job_slots, vec![0, 1, 0, 1, 2]);
        // An invisible job is not drawn.
        let mut hidden = jobs;
        hidden[2].visible = false;
        let plan = plan_runs(&hidden, Vec3::ZERO, MAX_DRAW_RUNS);
        assert_eq!(plan.job_slots[2], NO_SLOT);
        assert_eq!(plan.runs, vec![a, b, a]);
        // Equal draws split by another never merge.
        let jobs = [job(0, 3.0, a), job(1, 2.0, b), job(2, 1.0, a)];
        let plan = plan_runs(&jobs, Vec3::ZERO, MAX_DRAW_RUNS);
        assert_eq!(plan.runs, vec![a, b, a]);
    }

    #[test]
    fn runs_collapse_by_draw_past_the_limit() {
        let (a, b) = (key(1), key(2));
        let jobs: Vec<RunInput<u32>> = (0..6)
            .map(|i| job(i, 10.0 - i as f32, if i % 2 == 0 { a } else { b }))
            .collect();
        let plan = plan_runs(&jobs, Vec3::ZERO, 3);
        assert!(plan.collapsed);
        assert_eq!(plan.runs, vec![a, b]);
        assert_eq!(plan.job_slots, vec![0, 1, 0, 1, 0, 1]);
        assert_eq!(plan.dropped, 0);

        let jobs: Vec<RunInput<u32>> = (0..5)
            .map(|i| job(i, 10.0 - i as f32, key(i + 1)))
            .collect();
        let plan = plan_runs(&jobs, Vec3::ZERO, 3);
        assert!(plan.collapsed);
        assert_eq!(plan.runs, vec![key(1), key(2), key(3)]);
        assert_eq!(plan.job_slots, vec![0, 1, 2, NO_SLOT, NO_SLOT]);
        assert_eq!(plan.dropped, 2);
    }

    #[test]
    fn sort_key_orders_runs_then_distance() {
        let distances: Vec<f32> = (0..=70)
            .map(|i| 1e-3 * 10f32.powf(i as f32 / 10.0))
            .collect();
        for (s, t) in [(0u32, 1u32), (5, 6), (0, 1023), (1022, 1023)] {
            let min_s = distances.iter().map(|d| sort_key(s, *d)).min().unwrap();
            let max_t = distances.iter().map(|d| sort_key(t, *d)).max().unwrap();
            assert!(min_s > max_t, "slot {s} over {t}");
        }
        for slot in [0, 7, 1023] {
            let keys: Vec<u32> = distances.iter().rev().map(|d| sort_key(slot, *d)).collect();
            assert!(keys.windows(2).all(|w| w[0] >= w[1]), "slot {slot}");
        }
        assert!(MAX_DRAW_RUNS as u32 - 1 < 1 << (32 - KEY_SLOT_SHIFT));
        // The gather's WGSL uses the same shift and mask.
        let gather = crate::feature::GATHER_WGSL;
        assert!(gather.contains(&format!("<< {KEY_SLOT_SHIFT}u")), "shift");
        assert!(gather.contains("0x3fffffu"), "mask");
        assert_eq!(KEY_DISTANCE_MASK, 0x3fffff);
        assert!(
            gather.contains(&format!("{}u - slot", MAX_DRAW_RUNS - 1)),
            "runs"
        );
    }

    #[test]
    fn ribbon_keys_order_a_run_oldest_first() {
        // Within a run, a lower spawn number sorts first (descending keys draw first).
        let keys: Vec<u32> = (0..100).map(|serial| ribbon_key(3, serial, 100)).collect();
        assert!(keys.windows(2).all(|w| w[0] > w[1]));
        // Across the counter wrapping: the GPU holds serials mod 2^24, and next runs on.
        let wrap = 1u64 << 24;
        let next = (wrap + 3) as u32;
        let keys: Vec<u32> = (wrap - 3..wrap + 3)
            .map(|serial| ribbon_key(3, (serial % wrap) as u32, next))
            .collect();
        assert!(keys.windows(2).all(|w| w[0] > w[1]), "{keys:?}");
        let keys: Vec<u32> = ((1 << 22) - 3..(1 << 22) + 3)
            .map(|serial| ribbon_key(3, serial, (1 << 22) + 3))
            .collect();
        assert!(keys.windows(2).all(|w| w[0] > w[1]), "{keys:?}");
        // Runs stay apart whatever the spawn number.
        assert!(ribbon_key(2, 0, KEY_DISTANCE_MASK) > ribbon_key(3, 0, 0));
        assert!(ribbon_key(2, 0, 0) > sort_key(3, 1e6));
        let gather = crate::feature::GATHER_WGSL;
        assert!(gather.contains("(job.c.z + job.b.z - u32(p.p2.z)) & 0x3fffffu"));
        assert_eq!(RIBBON_SLOT, 0x8000_0000);
        assert!(gather.contains("RIBBON_SLOT: u32 = 0x80000000u"));
    }
}
