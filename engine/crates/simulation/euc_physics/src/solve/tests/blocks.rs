//! Contacts and bodies are solved four at a time: what shares a block changes nothing, and what no block can hold still
//! stands.

use super::*;

/// Heaps of three to seven bodies of every form, thrown together, each on its own ground. `heaps` are those that are there.
fn heaps(heaps: std::ops::Range<usize>) -> World {
    let mut w = World::new();
    for heap in heaps {
        let mut rng = Rng::stream(heap as u64, StreamId(7));
        let middle = vec3(heap as f32 * 8.0, 0.0, 0.0);
        w.ground(middle - Vec3::Y * 0.5, vec3(3.0, 0.5, 3.0), Quat::IDENTITY);
        for i in 0..3 + heap % 5 {
            let place = middle + vec3(0.2 * (i % 2) as f32, 0.5 + 0.7 * i as f32, 0.1);
            let b = match (heap + i) % 5 {
                0 => w.round(place, Form::Ball(0.3)),
                1 => w.round(place, Form::Capsule(0.2, 0.2)),
                2 => w.round(place, Form::Cylinder(0.25, 0.3)),
                _ => w.cube(place, vec3(0.3, 0.25, 0.35)),
            };
            w.bodies[b].linear = direction(&mut rng) * 2.0;
            w.bodies[b].angular = direction(&mut rng) * 9.0;
        }
    }
    w
}

fn bits(w: &World) -> Vec<[u32; 13]> {
    let of = |b: &Body| {
        let (c, q, v, s) = (b.centre, b.rotation, b.linear, b.angular);
        let all = [
            c.x, c.y, c.z, q.x, q.y, q.z, q.w, v.x, v.y, v.z, s.x, s.y, s.z,
        ];
        all.map(f32::to_bits)
    };
    w.bodies.iter().map(of).collect()
}

#[test]
fn a_heap_does_not_know_what_is_solved_with_it() {
    const HEAPS: usize = 11;
    let run = |mut w: World| {
        for _ in 0..90 {
            w.step();
        }
        bits(&w)
    };
    let alone: Vec<_> = (0..HEAPS).flat_map(|i| run(heaps(i..i + 1))).collect();
    assert_eq!(run(heaps(0..HEAPS)), alone);
    let halves = [0..4, 4..HEAPS].map(|some| run(heaps(some)));
    assert_eq!(halves.concat(), alone);
}

/// A tray that more things lie on than there are colours.
#[test]
fn a_tray_of_a_hundred_things_lies_still() {
    let mut w = World::new();
    w.ground(vec3(0.0, -0.5, 0.0), vec3(9.0, 0.5, 9.0), Quat::IDENTITY);
    let tray = w.cube(vec3(0.0, 0.1, 0.0), vec3(3.0, 0.1, 3.0));
    let things: Vec<_> = (0..100)
        .map(|i| {
            let place = vec3((i % 10) as f32 - 4.5, 0.0, (i / 10) as f32 - 4.5) * 0.55;
            w.cube(place + Vec3::Y * 0.35, vec3(0.2, 0.15, 0.2))
        })
        .collect();
    let still = w.settle(120);
    assert!(still[tray] > 60, "{}", still[tray]);
    for b in things {
        let off = w.bodies[b].centre.y - 0.35;
        assert!(still[b] > 60 && off.abs() < 2e-3, "{b}: {off}");
    }
}
