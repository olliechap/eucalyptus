//! Per-view draw runs (VFX-07): which emitters draw together and in what order.
//!
//! Since VFX-26 the order between emitters is the renderer's translucency queue's, shared with
//! glass: each view submits one item per visible emitter ([`plan_groups`]), the queue merges
//! neighbours with the same draw where nothing else falls between, and the view's runs are the
//! queue's spans ([`runs_from_spans`]). [`plan_runs`] still orders a view's own emitters (the
//! groups, and the smoke paint's runs).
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
    /// The pipeline lights each pixel (VFX-17).
    pub per_pixel: bool,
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

/// One translucency-queue item of a view (VFX-26): the emitter jobs it draws, its draw, and the
/// centre its depth is measured at. One emitter normally; past the run limit, every emitter
/// with one draw, at the farthest one's centre.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawGroup<K = DrawKey> {
    pub key: K,
    /// Job records, farthest first.
    pub records: Vec<u32>,
    /// The farthest job's bounds' centre, relative to the scene origin.
    pub centre: Vec3,
}

/// A view's queue items over its own jobs.
#[derive(Clone, Debug, PartialEq)]
pub struct QueueGroups<K = DrawKey> {
    /// Far to near, as [`plan_runs`] orders them.
    pub groups: Vec<DrawGroup<K>>,
    /// The view's own runs were over the limit, so each group is one draw's emitters.
    pub collapsed: bool,
    /// Jobs left out past the limit after collapsing.
    pub dropped: u32,
}

/// The view's queue items: one per visible job, far to near (distance, then record); when the
/// view's own runs pass `max_runs` ([`plan_runs`]'s collapse), one per draw instead, so the
/// queue never holds more groups than runs fit.
pub fn plan_groups<K: Copy + PartialEq>(
    jobs: &[RunInput<K>],
    camera: Vec3,
    max_runs: usize,
) -> QueueGroups<K> {
    let plan = plan_runs(jobs, camera, max_runs);
    let mut order: Vec<(usize, f32)> = jobs
        .iter()
        .enumerate()
        .filter(|(i, _)| plan.job_slots[*i] != NO_SLOT)
        .map(|(i, j)| (i, (j.centre - camera).length()))
        .collect();
    order.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(jobs[a.0].record.cmp(&jobs[b.0].record))
    });
    let groups = if plan.collapsed {
        let mut groups: Vec<DrawGroup<K>> = plan
            .runs
            .iter()
            .map(|&key| DrawGroup {
                key,
                records: Vec::new(),
                centre: Vec3::ZERO,
            })
            .collect();
        for &(i, _) in &order {
            let group = &mut groups[plan.job_slots[i] as usize];
            if group.records.is_empty() {
                group.centre = jobs[i].centre;
            }
            group.records.push(jobs[i].record);
        }
        groups
    } else {
        order
            .iter()
            .map(|&(i, _)| DrawGroup {
                key: jobs[i].key,
                records: vec![jobs[i].record],
                centre: jobs[i].centre,
            })
            .collect()
    };
    QueueGroups {
        groups,
        collapsed: plan.collapsed,
        dropped: plan.dropped,
    }
}

/// A view's runs from the queue's spans of its groups (payloads are group indices).
#[derive(Clone, Debug, PartialEq)]
pub struct SpanRuns<K = DrawKey> {
    /// One run per span, in draw order.
    pub runs: Vec<K>,
    /// Each group's run slot, or [`NO_SLOT`] when not drawn.
    pub group_slots: Vec<u32>,
    /// Groups in spans past `max_runs`, which are not drawn.
    pub dropped: u32,
}

/// Each span is one run, keyed by its first group's draw (the queue only merges equal
/// batches, and a view's batch is its draw). Spans past `max_runs` are dropped and counted.
pub fn runs_from_spans<K: Copy>(
    groups: &[DrawGroup<K>],
    spans: &[Vec<u32>],
    max_runs: usize,
) -> SpanRuns<K> {
    let mut out = SpanRuns {
        runs: Vec::new(),
        group_slots: vec![NO_SLOT; groups.len()],
        dropped: 0,
    };
    for span in spans {
        let members: Vec<usize> = span
            .iter()
            .map(|&g| g as usize)
            .filter(|&g| g < groups.len())
            .collect();
        let Some(&first) = members.first() else {
            continue;
        };
        if out.runs.len() >= max_runs {
            out.dropped += members.len() as u32;
            continue;
        }
        let slot = out.runs.len() as u32;
        out.runs.push(groups[first].key);
        for g in members {
            out.group_slots[g] = slot;
        }
    }
    out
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
    fn groups_follow_the_run_order_and_collapse_with_it() {
        let (a, b) = (key(1), key(2));
        let jobs = [
            job(0, 9.0, a),
            job(1, 7.0, b),
            job(2, 7.0, a),
            job(3, 4.0, b),
        ];
        let plan = plan_groups(&jobs, Vec3::ZERO, MAX_DRAW_RUNS);
        assert!(!plan.collapsed);
        let records: Vec<Vec<u32>> = plan.groups.iter().map(|g| g.records.clone()).collect();
        assert_eq!(records, vec![vec![0], vec![1], vec![2], vec![3]]);
        let keys: Vec<u32> = plan.groups.iter().map(|g| g.key).collect();
        assert_eq!(keys, vec![a, b, a, b]);
        assert_eq!(plan.groups[0].centre, Vec3::new(0.0, 0.0, -9.0));
        // An invisible job is no group.
        let mut hidden = jobs;
        hidden[1].visible = false;
        assert_eq!(
            plan_groups(&hidden, Vec3::ZERO, MAX_DRAW_RUNS).groups.len(),
            3
        );
        // Past the limit: one group per draw, at its farthest job, as `plan_runs` collapses.
        let plan = plan_groups(&jobs, Vec3::ZERO, 3);
        assert!(plan.collapsed);
        let records: Vec<Vec<u32>> = plan.groups.iter().map(|g| g.records.clone()).collect();
        assert_eq!(records, vec![vec![0, 2], vec![1, 3]]);
        assert_eq!(plan.groups[1].centre, Vec3::new(0.0, 0.0, -7.0));
    }

    #[test]
    fn spans_are_runs_and_the_limit_drops() {
        let group = |key: u32, record: u32| DrawGroup {
            key,
            records: vec![record],
            centre: Vec3::ZERO,
        };
        let groups = [group(1, 10), group(1, 11), group(2, 12), group(1, 13)];
        // Glass between groups 0 and 1 split one draw into two spans.
        let spans = vec![vec![0], vec![1], vec![2], vec![3]];
        let runs = runs_from_spans(&groups, &spans, MAX_DRAW_RUNS);
        assert_eq!(runs.runs, vec![1, 1, 2, 1]);
        assert_eq!(runs.group_slots, vec![0, 1, 2, 3]);
        assert_eq!(runs.dropped, 0);
        // Merged spans share a slot.
        let runs = runs_from_spans(&groups, &[vec![0, 1], vec![2], vec![3]], MAX_DRAW_RUNS);
        assert_eq!(runs.runs, vec![1, 2, 1]);
        assert_eq!(runs.group_slots, vec![0, 0, 1, 2]);
        // Past the limit the rest are not drawn, and counted.
        let runs = runs_from_spans(&groups, &spans, 2);
        assert_eq!(runs.runs, vec![1, 1]);
        assert_eq!(runs.group_slots, vec![0, 1, NO_SLOT, NO_SLOT]);
        assert_eq!(runs.dropped, 2);
        // A payload that is no group is ignored.
        let runs = runs_from_spans(&groups, &[vec![9], vec![9, 2]], MAX_DRAW_RUNS);
        assert_eq!(runs.runs, vec![2]);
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
