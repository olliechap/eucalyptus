//! Bodies held together.

use super::*;

/// A joint by where each body has it, in the body's own frame. The first body may be fixed.
struct Tie {
    joint: Joint,
    places: [Vec3; 2],
    frames: [Quat; 2],
}

const BALL: [bool; 6] = [true, true, true, false, false, false];
const HINGE: [bool; 6] = [true, true, true, false, true, true];
const WELD: [bool; 6] = [true; 6];
const SLIDE: [bool; 6] = [false, true, true, true, true, true];

struct Tied {
    world: World,
    ties: Vec<Tie>,
}

impl Tied {
    fn new() -> Tied {
        Tied {
            world: World::new(),
            ties: Vec::new(),
        }
    }

    /// Ties two bodies at `place`, with frames along the axes, as they are now.
    fn tie(&mut self, bodies: [usize; 2], place: Vec3, locked: [bool; 6]) -> &mut Joint {
        let two = bodies.map(|b| self.world.bodies[b]);
        self.ties.push(Tie {
            joint: Joint {
                bodies: bodies.map(|b| b as u32),
                locked,
                ..Joint::default()
            },
            places: two.map(|b| b.rotation.inverse().rotate(place - b.centre)),
            frames: two.map(|b| b.rotation.inverse()),
        });
        &mut self.ties.last_mut().unwrap().joint
    }

    fn step(&mut self) {
        let w = &mut self.world;
        w.joints.clear();
        for tie in &self.ties {
            let two = tie.joint.bodies.map(|b| w.bodies[b as usize]);
            w.joints.push(Joint {
                arms: [0, 1].map(|i| two[i].rotation.rotate(tie.places[i])),
                frames: [0, 1].map(|i| two[i].rotation * tie.frames[i]),
                ..tie.joint
            });
        }
        w.step();
        for (tie, joint) in self.ties.iter_mut().zip(&w.joints) {
            (tie.joint.held, tie.joint.total) = (joint.held, joint.total);
        }
    }

    /// From where the first body has the joint to where the second does.
    fn apart(&self, tie: usize) -> Vec3 {
        let t = &self.ties[tie];
        let at = |i: usize| {
            let b = &self.world.bodies[t.joint.bodies[i] as usize];
            b.centre + b.rotation.rotate(t.places[i])
        };
        at(1) - at(0)
    }

    fn turn(&self, tie: usize) -> Quat {
        let t = &self.ties[tie];
        let [a, b] =
            [0, 1].map(|i| self.world.bodies[t.joint.bodies[i] as usize].rotation * t.frames[i]);
        a.inverse() * b
    }
}

/// `links` boxes in a line from the origin along `way`, tied end to end, with a load at the end.
fn chain(links: usize, way: Vec3, load: f32, locked: [bool; 6]) -> (Tied, f32) {
    let mut t = Tied::new();
    let length = 0.2;
    let half = vec3(0.02, 0.02, 0.02) + vec3(way.x.abs(), way.y.abs(), way.z.abs()) * 0.05;
    let mut last = t
        .world
        .ground(vec3(0.0, 5.0, 0.0), vec3(0.01, 0.01, 0.01), Quat::IDENTITY);
    for i in 0..links {
        let at = way * (length * (i as f32 + 0.5));
        let link = t.world.cube(at, half);
        t.tie([last, link], way * (length * i as f32), locked);
        last = link;
    }
    let mass = 8.0 * half.x * half.y * half.z * 1000.0;
    if load > 0.0 {
        let side = (mass * load / 8000.0).cbrt();
        let end = way * (length * links as f32);
        let ball = t.world.cube(end + way * side, vec3(side, side, side));
        t.tie([last, ball], end, locked);
    }
    (t, length * links as f32)
}

/// A chain of 20 with 100 times a link's weight on it stretches by less than 1%, hung straight or let swing. Only where it
/// is let go level, and the load goes over the top at the other side and folds it, is it more for a moment.
#[test]
fn a_chain_carries_a_load() {
    let ways = [
        ("straight", vec3(0.0, -1.0, 0.0), 0.01),
        ("swinging", vec3(0.8, -0.6, 0.0), 0.01),
        ("folded", vec3(1.0, 0.0, 0.0), 0.05),
    ];
    for (name, way, bar) in ways {
        let (mut t, length) = chain(20, way, 100.0, BALL);
        // The links do not touch each other.
        t.world.ahead = -100.0;
        let mut most = 0.0f32;
        for _ in 0..900 {
            t.step();
            let apart: f32 = (0..t.ties.len()).map(|i| t.apart(i).length()).sum();
            most = most.max(apart / length);
        }
        println!("{name}: {most}");
        assert!(most < bar, "{name}: {most}");
    }
}

/// Welded links stand out from a wall like a beam.
#[test]
fn a_welded_beam_stands_out() {
    for load in [0.0, 5.0] {
        let (mut t, _) = chain(10, vec3(1.0, 0.0, 0.0), load, WELD);
        let mut low = 0.0f32;
        for _ in 0..600 {
            t.step();
            low = low.min(t.world.bodies[10].centre.y);
        }
        let speed = t.world.bodies[10].linear.length();
        println!("load {load}: hangs {low}, {speed} m/s");
        assert!(low > -0.02 * 2.0, "{low}");
        assert!(speed < 1e-2, "{speed}");
    }
}

/// Bodies tied in every way and turning fast keep their momentum, and gain no energy.
#[test]
fn tied_bodies_keep_their_momentum() {
    let mut rng = Rng::stream(31, StreamId(0));
    for (name, locked) in [
        ("ball", BALL),
        ("hinge", HINGE),
        ("weld", WELD),
        ("slide", SLIDE),
    ] {
        let mut t = Tied::new();
        t.world.settings.gravity = Vec3::ZERO;
        let mut at = vec3(3.0, 2.0, 1.0);
        for i in 0..6 {
            let half = [0; 3].map(|_| between(&mut rng, 0.05, 0.3));
            // Too far apart to touch.
            at += vec3(1.0, 0.2, 0.0);
            let b = t.world.cube(at, vec3(half[0], half[1], half[2]));
            t.world.bodies[b].linear = direction(&mut rng) * 1.0;
            t.world.bodies[b].angular = direction(&mut rng) * 5.0;
            if i > 0 {
                let place = at - vec3(0.5, 0.1, 0.0);
                let joint = t.tie([b - 1, b], place, locked);
                if name == "slide" {
                    joint.stops[0] = Some([-0.2, 0.2]);
                }
            }
        }
        // What they lose at first is what the joints stop.
        t.step();
        let (start, energy) = (t.world.momentum(), t.world.energy());
        let (mut most, mut apart) = (energy, 0.0f32);
        for _ in 0..300 {
            t.step();
            most = most.max(t.world.energy());
            for i in 0..t.ties.len() {
                let mut d = t.apart(i);
                if name == "slide" {
                    d = t.world.bodies[t.ties[i].joint.bodies[0] as usize]
                        .rotation
                        .inverse()
                        .rotate(d);
                    d.x = (d.x.abs() - 0.2).max(0.0);
                }
                apart = apart.max(d.length());
            }
        }
        let end = t.world.momentum();
        let sizes = start.map(|m| m.length());
        let off = [0, 1].map(|i| (end[i] - start[i]).length() / sizes[i]);
        println!("{name}: momentum off by {off:?}, energy {energy} at most {most} last {}, apart {apart}", t.world.energy());
        assert!(off[0] < 1e-3 && off[1] < 5e-3, "{name}: {off:?}");
        assert!(most < energy * 1.02, "{name}: {most} from {energy}");
        assert!(apart < 0.02, "{name}: {apart}");
    }
}

/// A bar on a hinge stops at its limits from both sides, wherever they are, and nowhere else.
#[test]
fn a_hinge_turns_as_far_as_its_limits() {
    for (lo, hi) in [(-0.5, 0.5), (0.0, 2.0), (2.6, 3.6), (-3.0, 3.0), (0.3, 0.3)] {
        for spin in [-3.0f32, 3.0] {
            let mut t = Tied::new();
            t.world.settings.gravity = Vec3::ZERO;
            let post = t
                .world
                .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
            let bar = t.world.cube(vec3(0.0, 0.0, 1.0), vec3(0.05, 0.05, 0.5));
            t.tie([post, bar], Vec3::ZERO, HINGE).stops[3] = Some([lo, hi]);
            // It starts in the middle.
            let start = Quat::from_axis_angle(Vec3::X, (lo + hi) * 0.5);
            let b = &mut t.world.bodies[bar];
            (b.rotation, b.centre) = (start, start.rotate(b.centre));
            (b.angular, b.linear) = (Vec3::X * spin, (Vec3::X * spin).cross(b.centre));
            let mut range = [f32::MAX, f32::MIN];
            let mut lean = 0.0f32;
            for _ in 0..240 {
                t.step();
                let q = t.turn(0);
                let middle = (lo + hi) * 0.5;
                let from = start.inverse() * q;
                let from = 2.0 * from.x.atan2(from.w);
                let angle = middle
                    + (from + 9.0 * std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                range = [range[0].min(angle), range[1].max(angle)];
                lean = lean.max(q.y.hypot(q.z));
            }
            println!("{lo} to {hi} at {spin}: {range:?}, leans {lean}");
            assert!(range[0] > lo - 0.02 && range[1] < hi + 0.02, "{range:?}");
            let reached = if spin > 0.0 {
                hi - range[1]
            } else {
                range[0] - lo
            };
            assert!(reached < 0.02, "{reached}");
            assert!(lean < 1e-3, "{lean}");
        }
    }
}

/// A weight slides down a rail to its end and rests there, and one on a rope falls until that is taut.
#[test]
fn rails_and_ropes_end() {
    let mut t = Tied::new();
    let post = t
        .world
        .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
    let a = t.world.cube(vec3(0.0, 0.0, 0.0), vec3(0.1, 0.1, 0.1));
    let b = t.world.cube(vec3(5.0, 0.0, 0.0), vec3(0.1, 0.1, 0.1));
    // Down is along the frame's X.
    let down = Quat::from_axis_angle(Vec3::Z, -std::f32::consts::FRAC_PI_2);
    t.tie([post, a], vec3(0.1, 0.0, 0.0), SLIDE).stops[0] = Some([-1.0, 1.5]);
    t.ties[0].frames = [down; 2];
    t.tie([post, b], vec3(5.0, 0.1, 0.0), [false; 6]).rope = Some(0.7);
    let mut low = [0.0f32; 2];
    for _ in 0..240 {
        t.step();
        for (low, b) in low.iter_mut().zip([a, b]) {
            *low = low.min(t.world.bodies[b].centre.y);
        }
    }
    let [a, b] = [a, b].map(|b| t.world.bodies[b]);
    println!("lowest {low:?}, rests at {} and {}", a.centre.y, b.centre.y);
    println!(
        "pushed {:?} and {:?}",
        t.ties[0].joint.total, t.ties[1].joint.total
    );
    assert!((a.centre.y + 1.5).abs() < 2e-3 && (b.centre.y + 0.7).abs() < 2e-3);
    assert!(low[0] > -1.55 && low[1] > -0.75, "{low:?}");
    for tie in &t.ties {
        // The weight of 8 kg for a tick.
        let [push, _] = tie.joint.total;
        assert!(
            (push - vec3(0.0, 8.0 * 9.81 * DT, 0.0)).length() < 1e-2,
            "{push:?}"
        );
    }
}

/// Springs bring a ball joint to the turn they rest at together, however stiff they are.
#[test]
fn motors_turn_to_their_target() {
    for stiffness in [5.0f32, 100.0, 1e5] {
        let mut t = Tied::new();
        t.world.settings.gravity = Vec3::ZERO;
        let post = t
            .world
            .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        let bar = t.world.cube(vec3(0.0, 0.0, 0.4), vec3(0.05, 0.05, 0.4));
        let target = Quat::from_axis_angle(vec3(0.6, 0.0, 0.8), 2.0);
        let parts = [target.x, target.y, target.z];
        // About as damped as stops a swing.
        let inertia = 8.0 * 0.64 / 3.0;
        t.tie([post, bar], Vec3::ZERO, BALL).motors[3..].copy_from_slice(&parts.map(|p| {
            Some(Motor {
                target: 2.0 * p.asin(),
                speed: 0.0,
                most: f32::MAX,
                stiffness,
                damping: 2.0 * (stiffness * inertia).sqrt(),
            })
        }));
        for _ in 0..600 {
            t.step();
        }
        let off = t.turn(0).inverse() * target;
        let off = 2.0 * vec3(off.x, off.y, off.z).length();
        println!("{stiffness}: {off} off, {:?}", t.world.bodies[bar].angular);
        assert!(off < 0.01, "{stiffness}: {off}");
    }
}

/// Rings hang from one of their links, with and without a load: a loop has a joint that the others do not know of.
#[test]
fn a_ring_hangs_together() {
    const LINKS: usize = 12;
    for (name, locked, load, apart) in [
        ("chain", BALL, 0.0f32, 0.03),
        ("hoop", WELD, 0.0, 1e-4),
        ("chain", BALL, 5.0, 0.03),
        ("chain", BALL, 100.0, 0.03),
        ("hoop", WELD, 5.0, 1e-4),
        ("hoop", WELD, 100.0, 1e-4),
    ] {
        let mut t = Tied::new();
        let post = t
            .world
            .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        for i in 0..LINKS {
            let turn = std::f32::consts::TAU * i as f32 / LINKS as f32;
            let turn = Quat::from_axis_angle(Vec3::Z, turn);
            let link = t.world.cube(turn.rotate(Vec3::Y), vec3(0.15, 0.05, 0.05));
            t.world.bodies[link].rotation = turn;
        }
        for i in 0..LINKS {
            let two = [1 + i, 1 + (i + 1) % LINKS];
            let [a, b] = two.map(|b| t.world.bodies[b].centre);
            t.tie(two, (a + b) * 0.5, locked);
        }
        t.tie([post, 1], Vec3::Y, BALL);
        if load > 0.0 {
            // A link has 3 kg.
            let side = (3.0 * load / 8000.0).cbrt();
            let at = vec3(0.0, -1.1 - side, 0.0);
            let weight = t.world.cube(at, vec3(side, side, side));
            t.tie([1 + LINKS / 2, weight], Vec3::Y * -1.0, BALL);
        }
        let mut most = 0.0f32;
        for _ in 0..600 {
            t.step();
            most = (0..t.ties.len())
                .map(|i| t.apart(i).length())
                .fold(most, f32::max);
        }
        let low = &t.world.bodies[1 + LINKS / 2];
        println!(
            "{name} with {load}: {most} apart, the lowest at {} and {}",
            low.centre.y,
            low.linear.length()
        );
        assert!(most < apart, "{name}: {most}");
        assert!(low.linear.length() < 2.0);
    }
}

/// A frame of bars on hinges, which hold it more ways than it needs, and a load on top.
#[test]
fn a_linkage_holds_a_load() {
    for load in [1.0, 100.0f32] {
        let mut t = Tied::new();
        let post = t
            .world
            .ground(vec3(0.0, -9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        // A frame of four bars with a fifth across, a metre high and wide. The lower one has 4 kg.
        let bar = |t: &mut Tied, at: Vec3, turn: f32, half: f32| {
            let bar = t.world.cube(at, vec3(0.025, 0.02, half));
            t.world.bodies[bar].rotation = Quat::from_axis_angle(Vec3::X, turn);
            bar
        };
        let up = std::f32::consts::FRAC_PI_2;
        let low = bar(&mut t, vec3(0.0, 0.0, 0.0), 0.0, 1.0);
        let left = bar(&mut t, vec3(0.2, 0.5, -0.5), up, 0.5);
        let right = bar(&mut t, vec3(0.2, 0.5, 0.5), up, 0.5);
        let top = bar(&mut t, vec3(0.0, 1.0, 0.0), 0.0, 1.0);
        let across = bar(&mut t, vec3(-0.2, 0.5, 0.0), -0.5 * up, 0.5);
        for (two, y, z) in [
            ([low, left], 0.0, -0.5),
            ([low, right], 0.0, 0.5),
            ([left, top], 1.0, -0.5),
            ([right, top], 1.0, 0.5),
            ([low, across], 0.0, -0.5),
            ([across, top], 1.0, 0.5),
        ] {
            t.tie(two, vec3(0.0, y, z), HINGE);
        }
        t.tie([post, low], vec3(0.0, 0.0, -0.5), WELD);
        let side = (4.0 * load / 8000.0).cbrt();
        let at = vec3(0.0, 1.2 + side, 0.3);
        let weight = t.world.cube(at, vec3(side, side, side));
        t.tie([top, weight], vec3(0.0, 1.0, 0.3), WELD);
        let mut most = 0.0f32;
        for _ in 0..300 {
            t.step();
            most = (0..t.ties.len())
                .map(|i| t.apart(i).length())
                .fold(most, f32::max);
        }
        let end = &t.world.bodies[weight];
        let (moved, speed) = ((end.centre - at).length(), end.linear.length());
        println!("linkage with {load}: {most} apart, moved {moved}, {speed} m/s");
        assert!(most < 1e-3 && moved < 1e-3 && speed < 1e-3);
    }
}

/// A swing with two arms on hinges below a beam, by itself and with a load on its seat, swings no higher than it did.
#[test]
fn a_swing_keeps_together() {
    for load in [0.0f32, 1.0, 100.0] {
        let mut t = Tied::new();
        let post = t
            .world
            .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        let beam = t.world.cube(vec3(0.0, 0.0, 0.0), vec3(0.05, 0.05, 0.5));
        t.tie([post, beam], Vec3::ZERO, WELD);
        let seat = t.world.cube(vec3(0.0, -1.0, 0.0), vec3(0.05, 0.02, 0.5));
        for z in [-0.5, 0.5] {
            let arm = t.world.cube(vec3(0.1, -0.5, z), vec3(0.02, 0.5, 0.02));
            t.tie([beam, arm], vec3(0.0, 0.0, z), HINGE);
            t.tie([arm, seat], vec3(0.0, -1.0, z), HINGE);
            t.world.bodies[arm].linear = vec3(0.0, 0.0, 1.0);
        }
        t.world.bodies[seat].linear = vec3(0.0, 0.0, 2.0);
        if load > 0.0 {
            let side = (4.0 * load / 8000.0).cbrt();
            let at = vec3(0.0, -1.1 - side, 0.0);
            let weight = t.world.cube(at, vec3(side, side, side));
            t.tie([seat, weight], vec3(0.0, -1.0, 0.0), WELD);
            t.world.bodies[weight].linear = vec3(0.0, 0.0, 2.0);
        }
        let (mut most, mut high, mut late) = (0.0f32, f32::MIN, f32::MIN);
        for k in 0..600 {
            t.step();
            most = (0..t.ties.len())
                .map(|i| t.apart(i).length())
                .fold(most, f32::max);
            let y = t.world.bodies[seat].centre.y;
            let of = if k < 200 { &mut high } else { &mut late };
            *of = of.max(y);
        }
        println!("swing with {load}: {most} apart, up to {high}, later {late}");
        assert!(most < 1e-3);
        assert!(late < high + 1e-3);
    }
}

/// A net held at its corners with a load in its middle: more loops than are solved with the tree.
#[test]
fn a_net_carries_a_load() {
    for (across, load) in [(4, 1.0), (4, 100.0f32), (7, 100.0)] {
        let mut t = Tied::new();
        let place = |i: usize, j: usize| vec3(i as f32, 0.0, j as f32) * 0.5;
        let post = t
            .world
            .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        // Knots of 1 kg, a ball joint half way to each neighbour.
        let mut knots = Vec::new();
        for (i, j) in (0..across * across).map(|k| (k / across, k % across)) {
            knots.push(t.world.cube(place(i, j), vec3(0.05, 0.05, 0.05)));
        }
        for (i, j) in (0..across * across).map(|k| (k / across, k % across)) {
            let this = knots[i * across + j];
            for (i2, j2) in [(i + 1, j), (i, j + 1)] {
                if i2 < across && j2 < across {
                    let half = (place(i, j) + place(i2, j2)) * 0.5;
                    t.tie([this, knots[i2 * across + j2]], half, BALL);
                }
            }
            if [0, across - 1].contains(&i) && [0, across - 1].contains(&j) {
                t.tie([post, this], place(i, j), BALL);
            }
        }
        let middle = across / 2 * (across + 1);
        let side = (load / 8000.0).cbrt();
        let at = t.world.bodies[knots[middle]].centre;
        let weight = t
            .world
            .cube(at - Vec3::Y * (0.2 + side), vec3(side, side, side));
        t.tie([knots[middle], weight], at, BALL);
        let mut most = 0.0f32;
        for _ in 0..300 {
            t.step();
            most = (0..t.ties.len())
                .map(|i| t.apart(i).length())
                .fold(most, f32::max);
        }
        let speed = t.world.bodies[weight].linear.length();
        println!("net of {across} with {load}: {most} apart, {speed} m/s");
        assert!(most < 0.03 && speed < 0.03);
    }
}

/// A bar that leans on limits all round comes to rest.
#[test]
fn a_limb_rests_on_its_limits() {
    let mut rng = Rng::stream(5, StreamId(0));
    for case in 0..40 {
        let mut t = Tied::new();
        let post = t
            .world
            .ground(vec3(0.0, 9.0, 0.0), vec3(0.1, 0.1, 0.1), Quat::IDENTITY);
        let bar = t.world.cube(vec3(0.0, 0.0, 0.2), vec3(0.04, 0.04, 0.2));
        let joint = t.tie([post, bar], Vec3::ZERO, BALL);
        joint.stops[3..].fill(Some([-0.05, 0.05]));
        let turn = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, 3.0));
        t.ties[0].frames[0] = turn;
        let b = &mut t.world.bodies[bar];
        (b.rotation, b.centre) = (turn, turn.rotate(b.centre));
        b.angular = direction(&mut rng);
        let mut still = 0;
        for _ in 0..300 {
            t.step();
            let is_still = t.world.bodies[bar].angular.length() < 0.01;
            still = if is_still { still + 1 } else { 0 };
        }
        let q = t.turn(0);
        let far = [q.x, q.y, q.z].map(|x| 2.0 * x.abs());
        let far = far.into_iter().fold(0.0, f32::max);
        println!("{case}: still for {still}, {far} rad out");
        assert!(still > 200, "{case}: {still}");
        assert!(far < 0.051, "{case}: {far}");
    }
}
