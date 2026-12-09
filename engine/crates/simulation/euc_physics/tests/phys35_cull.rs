//! PHYS-35: the mover's reach cull leaves out only parts that cannot change a move. On the cost
//! scenes (dense mesh and height-field floors, row M's far floors, the 2 m trimesh, the wall, the
//! 90° corner, stairs and the crowd of 16, at 0 and 1,000 m, and the wall at 1,088 m), every
//! pawn-tick ends at the same feet, bit for bit, grounded alike, with the cull on and under
//! `phys35`, and on the dense floors the cull takes the part-queries a pawn-tick from over a
//! hundred to a few tens.

#[path = "support/phys25_scenes.rs"]
mod phys25_scenes;

use phys25_scenes::{run, scenes};

#[test]
fn the_reach_cull_changes_no_move() {
    let picked = [
        "dense",
        "height field",
        "row M",
        "2 m trimesh",
        "wall",
        "90° corner",
        "stairs",
        "crowd of 16",
    ];
    let mut checked = 0;
    for sc in scenes() {
        if sc.name.contains("all axes") || !picked.iter().any(|p| sc.name.contains(p)) {
            continue;
        }
        let was = euc_physics::faults::set_reach_cull_off(true);
        let before = run(&sc, 1, || 0);
        euc_physics::faults::set_reach_cull_off(false);
        let after = run(&sc, 1, || 0);
        euc_physics::faults::set_reach_cull_off(was);
        assert_eq!(before.len(), after.len());
        for (k, (b, a)) in before.iter().zip(&after).enumerate() {
            assert!(
                b.at.map(f64::to_bits) == a.at.map(f64::to_bits) && b.grounded == a.grounded,
                "{} at {} m, pawn-tick {k}: {:?} under phys35, {:?} with the cull",
                sc.name,
                sc.off,
                b.at,
                a.at
            );
        }
        let per = |t: &[phys25_scenes::Tick]| {
            t.iter().map(|k| k.c.queries).sum::<u64>() as f64 / t.len() as f64
        };
        let culled = after.iter().map(|k| k.c.reach_culled).sum::<u64>();
        if sc.name.starts_with("dense") || sc.name.starts_with("height field") {
            assert!(
                per(&before) > 100.0 && per(&after) < 40.0 && culled > 0,
                "{} at {} m: {:.1} → {:.1} part-queries a pawn-tick",
                sc.name,
                sc.off,
                per(&before),
                per(&after)
            );
        }
        checked += 1;
    }
    // Nine at each of 0 and 1,000 m, the wall at 1,088 m and row M's two.
    assert_eq!(checked, 2 * 9 + 3, "scenes checked");
}
