//! Bodies that touch nothing, or only each other: what they have of momentum and energy they keep.

use super::*;

/// A lone body, spun, over ten seconds: how much of its energy it ends with, and how far its momentum turned.
fn spun(half: Vec3, spin: Vec3) -> [f64; 2] {
    let mut w = World::new();
    w.settings.gravity = Vec3::ZERO;
    let c = w.cube(Vec3::ZERO, half);
    w.bodies[c].angular = spin;
    let (energy, momentum) = (w.energy(), w.momentum()[1]);
    let mut most = [0.0f64; 2];
    for _ in 0..600 {
        w.step();
        let off = (w.energy() / energy - 1.0).abs();
        let turned = (w.momentum()[1] - momentum).length() / momentum.length();
        most = [most[0].max(off), most[1].max(f64::from(turned))];
    }
    most
}

#[test]
fn spinning_bodies_keep_their_energy_and_momentum() {
    for (name, half, spin) in [
        ("a top", vec3(0.5, 0.05, 0.5), vec3(0.5, 30.0, 0.0)),
        (
            "a long body about its middle axis",
            vec3(0.2, 0.5, 1.0),
            vec3(0.01, 10.0, 0.0),
        ),
        ("the same, fast", vec3(0.2, 0.5, 1.0), vec3(0.01, 50.0, 0.0)),
        ("a rod", vec3(0.02, 0.02, 1.0), vec3(1.0, 2.0, 20.0)),
    ] {
        let [energy, momentum] = spun(half, spin);
        println!("{name}: energy off by {energy:.2e}, momentum turned {momentum:.2e}");
        assert!(energy < 0.01, "{name}");
        assert!(momentum < 0.05, "{name}");
    }
}

#[test]
fn bodies_that_meet_keep_their_momentum() {
    let mut rng = Rng::stream(3, StreamId(0));
    for case in 0..20 {
        let mut w = World::new();
        w.settings.gravity = Vec3::ZERO;
        w.restitution = (case % 3) as f32 * 0.5;
        for i in 0..12 {
            let half = [0; 3].map(|_| between(&mut rng, 0.2, 0.6));
            let place = vec3((i % 3) as f32, (i / 3 % 2) as f32, (i / 6) as f32) * 2.2;
            let c = w.cube(place, vec3(half[0], half[1], half[2]));
            let toward = vec3(2.2, 1.1, 1.1) - place;
            w.bodies[c].linear = toward * between(&mut rng, 0.5, 2.0);
            w.bodies[c].angular = direction(&mut rng) * 2.0;
        }
        let (before, energy) = (w.momentum(), w.energy());
        let size = w
            .bodies
            .iter()
            .map(|b| b.linear.length() / b.inverse_mass.x)
            .sum::<f32>();
        for _ in 0..180 {
            w.step();
        }
        let after = w.momentum();
        let off = [0, 1].map(|i| (after[i] - before[i]).length() / size);
        println!(
            "{case}: momentum off by {off:?}, {:.3} of the energy left",
            w.energy() / energy
        );
        assert!(off[0] < 1e-4 && off[1] < 0.01, "{off:?}");
        assert!(w.energy() < energy * 1.001);
    }
}

/// The bits are the same twice, and are the golden ones.
#[test]
fn the_same_heap_gives_the_same_bits() {
    let run = || {
        let mut w = World::new();
        w.ground(vec3(0.0, -0.5, 0.0), vec3(50.0, 0.5, 50.0), Quat::IDENTITY);
        for i in 0..12 {
            let c = w.cube(
                vec3((i % 2) as f32 * 0.6, 0.6 + i as f32, 0.1),
                vec3(0.5, 0.3, 0.4),
            );
            w.bodies[c].angular = vec3(1.0, 2.0, i as f32 * 0.3);
        }
        w.settle(200);
        let mut hash = blake3::Hasher::new();
        for b in &w.bodies {
            let q = b.rotation;
            for v in [b.centre, b.linear, b.angular, vec3(q.x, q.y, q.z)] {
                for x in [v.x, v.y, v.z] {
                    hash.update(&x.to_le_bytes());
                }
            }
        }
        hash.finalize().to_hex()[..32].to_string()
    };
    let hash = run();
    assert_eq!(hash, run());
    assert_eq!(hash, "6061d668165c7038f69a8b327a150ac6");
}
