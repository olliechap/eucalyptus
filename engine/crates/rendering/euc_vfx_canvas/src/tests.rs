use super::*;

/// Canvas pixels to a metre in these tests.
const PPM: f32 = 16.0;

fn spark() -> CanvasParticleDesc {
    CanvasParticleDesc {
        frames: vec![[0, 0, 4, 4], [4, 0, 4, 4], [8, 0, 2, 2]],
        life: [0.5, 1.5],
        speed: [2.5, 7.5],
        angle: -std::f32::consts::FRAC_PI_2,
        spread: 0.6,
        gravity: [0.0, 4.0],
        drag: 0.8,
        spin: [-3.0, 3.0],
        tint: vec![[1.0, 0.9, 0.5, 1.0], [1.0, 0.3, 0.1, 0.0]],
        blend: CanvasBlend::Additive,
    }
}

/// A description with no randomness: a fixed life, speed, angle and spin.
fn steady(angle: f32, gravity: [f32; 2]) -> CanvasParticleDesc {
    CanvasParticleDesc {
        life: [10.0, 10.0],
        speed: [3.0, 3.0],
        angle,
        spread: 0.0,
        gravity,
        drag: 0.0,
        spin: [0.0, 0.0],
        ..spark()
    }
}

fn kind(desc: CanvasParticleDesc) -> CanvasParticleKind {
    CanvasParticleKind {
        desc,
        texture: CanvasTexture(7),
    }
}

fn frame() -> CanvasFrame {
    CanvasFrame::new(320, 180)
}

fn run(seed: u64) -> Vec<CanvasFrame> {
    let mut particles = CanvasParticles::new(seed, 256);
    let k = particles.add_kind(kind(spark()));
    let mut emitter = CanvasEmitter::new(k, 30.0, [10.0, 7.5]);
    (0..120)
        .map(|i| {
            if i % 20 == 0 {
                particles.burst(k, [6.0, 6.0], 8, None);
            }
            emitter.step(&mut particles, 1.0 / 60.0);
            particles.step(1.0 / 60.0);
            let mut out = frame();
            particles.push_quads(&mut out, [0.0, 0.0], PPM);
            out
        })
        .collect()
}

#[test]
fn same_seed_same_particles() {
    let (a, b) = (run(11), run(11));
    assert_eq!(a, b);
    assert!(a.iter().any(|f| f.quads.len() > 10));
    assert_ne!(a, run(12));
}

#[test]
fn stepping_in_halves_matches_whole_steps_closely() {
    let mut whole = CanvasParticles::new(3, 64);
    let mut halves = CanvasParticles::new(3, 64);
    let desc = CanvasParticleDesc {
        life: [2.0, 2.0],
        ..spark()
    };
    for particles in [&mut whole, &mut halves] {
        let k = particles.add_kind(kind(desc.clone()));
        particles.burst(k, [3.0, 3.0], 16, None);
    }
    for _ in 0..60 {
        whole.step(1.0 / 60.0);
        halves.step(1.0 / 120.0);
        halves.step(1.0 / 120.0);
    }
    assert_eq!(whole.len(), 16);
    let mut worst = 0.0f32;
    for (a, b) in whole.live.iter().zip(&halves.live) {
        let d = [a.position[0] - b.position[0], a.position[1] - b.position[1]];
        worst = worst.max((d[0] * d[0] + d[1] * d[1]).sqrt() * PPM);
    }
    // The integrator's tolerance: semi-implicit Euler's error falls with the step.
    assert!(worst < 0.5, "{worst} px apart after a second");
}

#[test]
fn spawns_do_not_shift_when_one_is_dropped() {
    let mut small = CanvasParticles::new(5, 3);
    let mut large = CanvasParticles::new(5, 64);
    for particles in [&mut small, &mut large] {
        let k = particles.add_kind(kind(spark()));
        particles.burst(k, [0.0, 0.0], 3, None);
        // Number 3 is dropped by the small system only.
        particles.burst(k, [0.0, 0.0], 1, None);
    }
    assert_eq!((small.len(), small.dropped()), (3, 1));
    assert_eq!((large.len(), large.dropped()), (4, 0));
    assert_eq!(small.live[..], large.live[..3]);
    // Retire everything, then spawn number 4: the same in both.
    for particles in [&mut small, &mut large] {
        particles.step(2.0);
        assert!(particles.is_empty());
        particles.burst(ParticleKindId(0), [0.0, 0.0], 1, None);
    }
    assert_eq!(small.live, large.live);
}

#[test]
fn gravity_is_y_down_and_angle_zero_moves_right() {
    let mut particles = CanvasParticles::new(1, 8);
    let right = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    let falling = particles.add_kind(kind(CanvasParticleDesc {
        speed: [0.0, 0.0],
        ..steady(0.0, [0.0, 9.8])
    }));
    particles.burst(right, [1.0, 1.0], 1, None);
    particles.burst(falling, [1.0, 1.0], 1, None);
    // An emitter's facing overrides the kind's: a quarter turn is straight down the screen.
    particles.burst(right, [1.0, 1.0], 1, Some(std::f32::consts::FRAC_PI_2));
    particles.step(0.1);
    let [moved, fell, down] = [0, 1, 2].map(|i| particles.live[i].position);
    assert!(
        moved[0] > 1.29 && (moved[1] - 1.0).abs() < 1e-5,
        "{moved:?}"
    );
    assert!(fell[1] > 1.0 && fell[0] == 1.0, "{fell:?}");
    assert!(down[1] > 1.29 && (down[0] - 1.0).abs() < 1e-5, "{down:?}");
}

#[test]
fn particles_retire_at_end_of_life() {
    let mut particles = CanvasParticles::new(2, 8);
    let short = particles.add_kind(kind(CanvasParticleDesc {
        life: [0.25, 0.25],
        ..steady(0.0, [0.0, 0.0])
    }));
    let long = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    particles.burst(long, [0.0, 0.0], 1, None);
    particles.burst(short, [0.0, 0.0], 2, None);
    particles.burst(long, [5.0, 0.0], 1, None);
    particles.step(0.125);
    assert_eq!(particles.len(), 4);
    particles.step(0.125);
    // The short ones go; the rest keep their spawn order.
    assert_eq!(particles.len(), 2);
    assert_eq!(
        particles.live[0].position[0] + 5.0,
        particles.live[1].position[0]
    );
}

#[test]
fn full_capacity_drops_and_counts() {
    let mut particles = CanvasParticles::new(4, 5);
    let k = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    particles.burst(k, [0.0, 0.0], 3, None);
    let first = particles.live.clone();
    particles.burst(k, [1.0, 0.0], 4, None);
    assert_eq!((particles.len(), particles.dropped()), (5, 2));
    // It never evicts: the oldest are still there.
    assert_eq!(particles.live[..3], first[..]);
    assert_eq!(particles.live.capacity(), 5);
    particles.burst(k, [0.0, 0.0], 1, None);
    assert_eq!(particles.dropped(), 3);
    // An unknown kind spawns nothing and drops nothing.
    particles.burst(ParticleKindId(9), [0.0, 0.0], 1, None);
    assert_eq!((particles.len(), particles.dropped()), (5, 3));
}

#[test]
fn quads_snap_to_whole_pixels_and_carry_blend() {
    let mut particles = CanvasParticles::new(6, 8);
    let k = particles.add_kind(kind(CanvasParticleDesc {
        speed: [0.0, 0.0],
        life: [1.0, 1.0],
        ..steady(0.0, [0.0, 0.0])
    }));
    particles.burst(k, [1.3, 1.9], 1, None);
    let mut out = frame();
    particles.push_quads(&mut out, [0.25, 0.0], PPM);
    let quad = out.quads[0];
    // The first frame, 4x4, centred: round((1.3 - 0.25) * 16 - 2) and round(1.9 * 16 - 2).
    assert_eq!((quad.src, quad.dst), ([0, 0, 4, 4], [15, 28]));
    assert_eq!(quad.blend, CanvasBlend::Additive);
    assert_eq!(quad.tint, [1.0, 0.9, 0.5, 1.0]);
    // A particle at 1.5 m is centred on pixel 24 at 16 pixels a metre.
    particles.burst(k, [1.5, 1.5], 1, None);
    let mut out = frame();
    particles.push_quads(&mut out, [0.0, 0.0], PPM);
    assert_eq!(out.quads[1].dst, [22, 22]);
    particles.live.pop();
    // Another scale moves it in pixels, not in the world.
    let mut out = frame();
    particles.push_quads(&mut out, [0.0, 0.0], 8.0);
    assert_eq!(out.quads[0].dst, [8, 13]);
    // Half way through life: the second frame, and the tint half way between the keys.
    particles.step(0.5);
    let mut out = frame();
    particles.push_quads(&mut out, [0.0, 0.0], PPM);
    let quad = out.quads[0];
    assert_eq!(quad.src, [4, 0, 4, 4]);
    let expected = [1.0, 0.6, 0.3, 0.5];
    for (got, want) in quad.tint.iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{:?}", quad.tint);
    }
}

#[test]
fn spin_turns_quads_clockwise_about_their_centre() {
    let mut particles = CanvasParticles::new(8, 8);
    let k = particles.add_kind(kind(CanvasParticleDesc {
        speed: [0.0, 0.0],
        spin: [std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2],
        ..steady(0.0, [0.0, 0.0])
    }));
    particles.burst(k, [1.0, 1.0], 1, None);
    particles.step(1.0);
    let mut out = frame();
    particles.push_quads(&mut out, [0.0, 0.0], PPM);
    let quad = out.quads[0];
    let turned =
        CanvasQuad::new(quad.texture, quad.src, quad.dst).rotated(std::f32::consts::FRAC_PI_2);
    assert_eq!(quad.transform, turned.transform);
    assert_eq!(quad.pivot, [2.0, 2.0]);
}

#[test]
fn emitter_rate_carries_fractions() {
    let mut particles = CanvasParticles::new(9, 64);
    let k = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    let mut emitter = CanvasEmitter::new(k, 1.5, [0.0, 0.0]);
    let counts: Vec<usize> = (0..4)
        .map(|_| {
            emitter.step(&mut particles, 1.0);
            particles.len()
        })
        .collect();
    assert_eq!(counts, [1, 3, 4, 6]);
}

#[test]
fn desc_round_trips_through_ron() {
    let desc = spark();
    let text = euc_reflect::to_ron(&desc).unwrap();
    assert!(text.contains("Additive"), "{text}");
    assert_eq!(
        euc_reflect::from_ron::<CanvasParticleDesc>(&text).unwrap(),
        desc
    );
}
