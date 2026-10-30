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
    // The first frame, 4x4, centred, snapped in world space:
    // floor(1.3 * 16) - floor(0.25 * 16) - 2 and floor(1.9 * 16) - 2.
    assert_eq!((quad.src, quad.dst), ([0, 0, 4, 4], [14, 28]));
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

#[test]
fn quads_snap_with_the_camera_when_it_slides_by_part_of_a_pixel() {
    use euc_gameplay_topdown::world_to_px;
    use euc_math::Vec2;
    let mut particles = CanvasParticles::new(10, 8);
    // An odd frame, so half its size rounds down.
    let k = particles.add_kind(kind(CanvasParticleDesc {
        frames: vec![[0, 0, 5, 3]],
        speed: [0.0, 0.0],
        ..steady(0.0, [0.0, 0.0])
    }));
    let at = [[3.0, -1.37], [-1.37, 12.345], [12.345, 3.0]];
    for p in at {
        particles.burst(k, p, 1, None);
    }
    // The camera slides across two pixels on both axes, a sixty-fourth of a pixel at a time, so
    // its fraction of a pixel takes every value the floor rule and rounding disagree on.
    for step in 0..=128 {
        let slide = step as f32 / (64.0 * PPM);
        let origin = [-0.9 + slide, 0.4 + slide * 0.5];
        let mut out = frame();
        particles.push_quads(&mut out, origin, PPM);
        let camera = world_to_px(Vec2::new(origin[0], origin[1]), PPM);
        for (quad, p) in out.quads.iter().zip(at) {
            let tile = world_to_px(Vec2::new(p[0], p[1]), PPM);
            let want = [tile[0] - camera[0] - 2, tile[1] - camera[1] - 1];
            assert_eq!(quad.dst, want, "particle {p:?}, origin {origin:?}");
        }
    }
}

#[test]
fn a_huge_burst_into_a_full_set_is_counted_at_once() {
    let mut particles = CanvasParticles::new(11, 4);
    let k = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    particles.burst(k, [0.0, 0.0], u32::MAX, None);
    assert_eq!(particles.len(), 4);
    assert_eq!(particles.dropped(), u64::from(u32::MAX) - 4);
    // The next spawn is still numbered after every dropped one.
    let mut fresh = CanvasParticles::new(11, 1);
    fresh.add_kind(kind(steady(0.0, [0.0, 0.0])));
    fresh.spawned = u64::from(u32::MAX);
    particles.live.clear();
    particles.burst(k, [0.0, 0.0], 1, None);
    fresh.burst(k, [0.0, 0.0], 1, None);
    assert_eq!(particles.live, fresh.live);
}

#[test]
fn an_emitter_ignores_a_broken_rate_or_step() {
    let mut particles = CanvasParticles::new(12, 64);
    let k = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    let mut emitter = CanvasEmitter::new(k, 2.0, [0.0, 0.0]);
    for dt in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
        emitter.step(&mut particles, dt);
    }
    emitter.rate = f32::INFINITY;
    emitter.step(&mut particles, 1.0);
    emitter.rate = f32::NAN;
    emitter.step(&mut particles, 1.0);
    assert!(particles.is_empty());
    // It carries on as if nothing had happened.
    emitter.rate = 2.0;
    emitter.step(&mut particles, 0.75);
    assert_eq!(particles.len(), 1);
    emitter.step(&mut particles, 0.25);
    assert_eq!(particles.len(), 2);
}

#[test]
fn broken_positions_and_scales_draw_nothing() {
    let mut particles = CanvasParticles::new(13, 8);
    let good = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    let broken = particles.add_kind(kind(CanvasParticleDesc {
        speed: [f32::NAN, f32::NAN],
        ..steady(0.0, [0.0, 0.0])
    }));
    particles.burst(good, [1.0, 1.0], 1, None);
    particles.burst(broken, [1.0, 1.0], 1, None);
    particles.step(0.1);
    let mut out = frame();
    particles.push_quads(&mut out, [0.0, 0.0], PPM);
    assert_eq!(out.quads.len(), 1);
    for ppm in [0.0, -16.0, f32::NAN, f32::INFINITY] {
        let mut out = frame();
        particles.push_quads(&mut out, [0.0, 0.0], ppm);
        assert!(out.quads.is_empty(), "{ppm}");
    }
    let mut out = frame();
    particles.push_quads(&mut out, [f32::NAN, 0.0], PPM);
    assert!(out.quads.is_empty(), "a NaN origin");
}

#[test]
fn drag_slows_by_its_exponential() {
    let mut particles = CanvasParticles::new(14, 1);
    let k = particles.add_kind(kind(CanvasParticleDesc {
        drag: 0.7,
        ..steady(0.0, [0.0, 0.0])
    }));
    particles.burst(k, [0.0, 0.0], 1, None);
    for _ in 0..60 {
        particles.step(1.0 / 60.0);
    }
    let v = particles.live[0].velocity;
    let want = 3.0 * (-0.7f32).exp();
    assert!(
        (v[0] - want).abs() < 1e-3 && v[1].abs() < 1e-6,
        "{v:?} against {want}"
    );
}

#[test]
fn headings_spread_either_side_and_streams_are_separate() {
    let mut particles = CanvasParticles::new(15, 256);
    let desc = CanvasParticleDesc {
        speed: [1.0, 2.0],
        life: [1.0, 2.0],
        angle: 0.5,
        spread: 0.4,
        ..spark()
    };
    let k = particles.add_kind(kind(desc));
    particles.burst(k, [0.0, 0.0], 200, None);
    let (mut low, mut high, mut same) = (false, false, 0);
    for p in &particles.live {
        let heading = p.velocity[1].atan2(p.velocity[0]);
        assert!((heading - 0.5).abs() <= 0.4 + 1e-5, "{heading}");
        low |= heading < 0.4;
        high |= heading > 0.6;
        let speed = (p.velocity[0].powi(2) + p.velocity[1].powi(2)).sqrt();
        // Life and speed come from their own streams: the same fraction only by chance.
        if ((speed - 1.0) - (p.life - 1.0)).abs() < 1e-6 {
            same += 1;
        }
    }
    assert!(low && high);
    assert!(
        same < 3,
        "{same} of 200 share their life and speed fractions"
    );
}

#[test]
fn retiring_keeps_the_survivors_in_spawn_order() {
    let mut particles = CanvasParticles::new(16, 8);
    let short = particles.add_kind(kind(CanvasParticleDesc {
        life: [0.1, 0.1],
        ..steady(0.0, [0.0, 0.0])
    }));
    let long = particles.add_kind(kind(steady(0.0, [0.0, 0.0])));
    for (i, k) in [long, short, long, short, long, long]
        .into_iter()
        .enumerate()
    {
        particles.burst(k, [i as f32, 0.0], 1, None);
    }
    particles.step(0.2);
    let xs: Vec<f32> = particles
        .live
        .iter()
        .map(|p| p.position[0].round())
        .collect();
    assert_eq!(xs, [1.0, 3.0, 5.0, 6.0]);
}
