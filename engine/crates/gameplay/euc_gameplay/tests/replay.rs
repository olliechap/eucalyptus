//! Replay: the same scripts give bit-identical traces on every run and every worker count.

use euc_ecs::Entity;
use euc_gameplay::harness::{wp, Course, Script, Trace, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

type Lane = fn(&Course) -> euc_math::WorldPos;

/// One script per lane: vault, climb until hanging, ladder up and over, gap jump, slide.
fn scripts() -> Vec<(Lane, Script)> {
    vec![
        (
            |c| c.vault,
            Script::new()
                .hold(138, fwd())
                .hold(1, fwd().with_jump())
                .hold(161, fwd()),
        ),
        (|c| c.tall_wall, Script::new().hold(300, fwd())),
        (|c| c.ladder, Script::new().hold(300, fwd())),
        (
            |c| c.gap,
            Script::new()
                .hold(95, fwd().with_sprint())
                .hold(1, fwd().with_sprint().with_jump())
                .hold(204, fwd().with_sprint()),
        ),
        (
            |_| wp(-15.0, 0.0, 0.0),
            Script::new()
                .hold(40, fwd().with_sprint())
                .hold(80, fwd().with_crouch())
                .hold(60, fwd().back())
                .hold(120, MoveIntent::idle_at(FACE_PLUS_X)),
        ),
    ]
}

/// Runs every lane's pawn in one world at once and returns each pawn's trace hash.
fn run_all(workers: usize) -> Vec<u64> {
    let params = MovementParams {
        stamina_max: 2.0,
        ..MovementParams::default()
    };
    let scripts = scripts();
    let (mut h, course) =
        TraversalHarness::on_course(workers, params.clone(), scripts[0].0).unwrap();
    let mut pawns: Vec<(Entity, Entity)> = vec![(h.controller, h.pawn)];
    for (i, (lane, _)) in scripts.iter().enumerate().skip(1) {
        pawns.push(
            h.add_player(i as u64 + 1, params.clone(), lane(&course), FACE_PLUS_X)
                .unwrap(),
        );
    }
    let flat: Vec<Vec<MoveIntent>> = scripts
        .iter()
        .map(|(_, s)| {
            s.steps
                .iter()
                .flat_map(|(n, i)| std::iter::repeat_n(*i, *n as usize))
                .collect()
        })
        .collect();
    let mut traces = vec![Trace::default(); pawns.len()];
    for t in 0..300 {
        for ((controller, _), intents) in pawns.iter().zip(&flat) {
            h.set_input(*controller, intents[t]);
        }
        h.world.run_schedule();
        h.tick += 1;
        for ((_, pawn), trace) in pawns.iter().zip(traces.iter_mut()) {
            trace.samples.push(h.sample(*pawn));
        }
    }
    // The scripts reach their features: vault, hang, ladder exit, gap, slide.
    let modes = |i: usize, m: MovementMode| traces[i].samples.iter().any(|s| s.mode == m);
    assert!(modes(0, MovementMode::Mantling));
    assert!(traces[1].samples.iter().any(|s| s.hanging));
    assert!(modes(2, MovementMode::Ladder) && modes(2, MovementMode::Mantling));
    assert!(traces[3].last().unwrap().position.0.x > 12.0);
    assert!(modes(4, MovementMode::Sliding));
    traces.iter().map(Trace::hash).collect()
}

#[test]
fn replay_is_bit_identical_across_runs_and_worker_counts() {
    let reference = run_all(0);
    for workers in [0, 1, 2, 4] {
        for run in 0..2 {
            assert_eq!(run_all(workers), reference, "workers {workers}, run {run}");
        }
    }
}
