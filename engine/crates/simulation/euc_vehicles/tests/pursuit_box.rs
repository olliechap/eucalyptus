//! Pursuit: several chasers hold a vehicle between them, and one spins it (VEH-29).

#[path = "support/chase.rs"]
mod chase;
mod support;

use std::collections::BTreeMap;

use chase::*;
use euc_math::Vec3;
use euc_physics::{CollisionEvent, PhysicsWorld};
use euc_vehicles::{
    box_slots, capabilities, examples, pursue, AssistMask, Body, BoxSlot, Chaser, DamageEffects,
    Neighbour, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry, TyreModelKind,
    VehicleDesc, VehicleInput,
};
use support::DT;

/// The quarry's hands: up to 0.3 of the lock, held for 0.4 to 1.6 s.
struct Hands {
    seed: u64,
    steer: f32,
    left_s: f32,
}

impl Hands {
    fn new(seed: u64) -> Self {
        Self {
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03,
            steer: 0.0,
            left_s: 0.0,
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    fn steer(&mut self) -> f32 {
        self.left_s -= DT;
        if self.left_s <= 0.0 {
            self.steer = 0.6 * self.random() - 0.3;
            self.left_s = 0.4 + 1.2 * self.random();
        }
        self.steer
    }
}

/// Runs every seed on its own thread, four at a time.
fn seeds<T: Send>(count: u64, run: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let mut found = Vec::new();
    for first in (0..count).step_by(4) {
        std::thread::scope(|scope| {
            let run = &run;
            let of = |seed| scope.spawn(move || run(seed));
            let threads: Vec<_> = (first..count.min(first + 4)).map(of).collect();
            found.extend(threads.into_iter().map(|t| t.join().unwrap()));
        });
    }
    found
}

fn sideslip(body: &Body) -> f32 {
    let local = body.motion.rotation.inverse().rotate(body.motion.linear);
    local.x.atan2(-local.z).abs().to_degrees()
}

const BRUSH: TyreModelKind = TyreModelKind::Brush;
/// Nearer than this two touch.
const TOUCHES_M: f32 = 0.03;
const MAGIC: TyreModelKind = TyreModelKind::MagicFormula;

/// How fast two come together across the second's own nose.
fn closing(a: &Body, b: &Body) -> f32 {
    let off = b.motion.position.relative_to(a.motion.position);
    let across = b.motion.rotation.rotate(Vec3::X);
    let by = (a.motion.linear - b.motion.linear).dot(across);
    by * off.dot(across).signum()
}

/// What touches the quarry, and how fast it came. Apart for half a second, it is a new push.
struct Touches<T> {
    apart_s: f32,
    came: Vec<T>,
}

impl<T> Touches<T> {
    fn new() -> Self {
        Self {
            apart_s: 1.0,
            came: Vec::new(),
        }
    }

    /// `before` is how fast it came before the step after which the two are `gap` apart.
    fn sees(&mut self, gap: f32, before: T) {
        if gap > TOUCHES_M {
            self.apart_s += DT;
            return;
        }
        if self.apart_s > 0.5 {
            self.came.push(before);
        }
        self.apart_s = 0.0;
    }
}

/// How much of it is the first's own doing: how fast it comes across the course that the second had
/// 0.6 s before, `course`, which is as long as a driver looks ahead.
fn own_part(a: &Body, b: &Body, course: Vec3) -> f32 {
    let way = course * (1.0 / course.length().max(0.1));
    let across = Vec3::new(-way.z, 0.0, way.x);
    let off = b.motion.position.relative_to(a.motion.position);
    (a.motion.linear - course).dot(across) * off.dot(across).signum()
}

fn most(all: impl IntoIterator<Item = f32>) -> f32 {
    all.into_iter().fold(0.0, f32::max)
}

/// After how long an example car at `speed`, chased from 15 m behind, slides across or stands, and the
/// touches. Its hands are the seed's, up to `hands_to` of the lock, or still without one.
fn stops(
    seed: Option<u64>,
    chaser: &VehicleDesc,
    speed: f32,
    assists: Option<AssistMask>,
    alone: bool,
    tyres: TyreModelKind,
    hands_to: f32,
) -> (f32, Vec<(f32, f32)>) {
    let car = examples::car().unwrap();
    let both = ((chaser, speed), (&car, speed));
    let mut chase = Chase::new(both.0, both.1, 15.0, tyres, 1e6);
    chase.widens();
    chase.goal = PursuitGoal::Stop;
    let mut hands = seed.map(Hands::new);
    let mut touches = Touches::new();
    let mut courses = Vec::new();
    for tick in 0..1200 {
        let steer = hands.as_mut().map_or(0.0, Hands::steer) * (hands_to / 0.3);
        let input = VehicleInput {
            assists_override: assists,
            ..holds(&chase, speed, steer)
        };
        if alone {
            // The chaser is after itself, and so stands.
            chase.ghost = Some(chase.body(0));
        }
        let (own, quarry) = (chase.body(0), chase.body(1));
        courses.push(quarry.motion.linear);
        let course = courses[(tick + 1usize).saturating_sub(37)];
        let before = (closing(&own, &quarry), own_part(&own, &quarry, course));
        chase.step(input);
        let body = chase.body(1);
        touches.sees(apart(&chase.body(0), &body), before);
        if body.motion.linear.length() < 3.0 || sideslip(&body) > 60.0 {
            return (tick as f32 * DT, touches.came);
        }
    }
    (f32::INFINITY, touches.came)
}

/// How many runs of [`stops`] each quarry gets. The limits on them are in `reviews/veh33-ruling.md`: they find a chase that got worse and
/// are not what is asked of it, which the build spec has, with what is missed of it.
const STOPS: u64 = 60;

/// What came of the runs of one quarry.
struct Stopped {
    done: usize,
    /// Runs in which a push came at more than a chaser may ask, and a bit.
    hard: usize,
    fastest: f32,
    /// The most of a push that was the chaser's own part.
    own: f32,
}

impl Stopped {
    fn of(run: impl Fn(u64) -> (f32, Vec<(f32, f32)>) + Sync) -> Stopped {
        let found = seeds(STOPS, run);
        let ram = PursuitTuning::default().most_ram_mps + 1.0;
        let came = || found.iter().flat_map(|(_, came)| came);
        let is_hard = |came: &[(f32, f32)]| came.iter().any(|(by, _)| *by > ram);
        Stopped {
            done: found.iter().filter(|(took, _)| *took < 20.0).count(),
            hard: found.iter().filter(|(_, came)| is_hard(came)).count(),
            fastest: most(came().map(|(by, _)| *by)),
            own: most(came().map(|(_, own)| *own)),
        }
    }
}

#[test]
fn spins_a_car_that_steers_at_random() {
    let car = examples::car().unwrap();
    let off = AssistMask {
        esc: false,
        countersteer: false,
        ..AssistMask::ALL
    };
    // With the hands of the others, at 25 m/s and without assists the quarry spins by itself: reported.
    let none = Some(AssistMask::default());
    // Without the two that keep it straight it does so once in some 900 times too.
    let mut wrong = Vec::new();
    for (what, speed, assists, to, least, most_alone) in [
        ("assists on", 15.0, None, 0.3, 51, 0),
        ("esc and countersteer off", 15.0, Some(off), 0.3, 50, 1),
        ("assists off, calm hands", 25.0, none, 0.08, 55, 0),
        ("assists off", 25.0, none, 0.3, 0, STOPS as usize),
        ("assists on", 25.0, None, 0.3, 0, STOPS as usize),
    ] {
        let run =
            |alone| Stopped::of(|seed| stops(Some(seed), &car, speed, assists, alone, BRUSH, to));
        let (chased, alone) = (run(false), run(true).done);
        let Stopped {
            done,
            hard,
            fastest,
            own,
        } = chased;
        println!(
            "{speed} m/s, {what}: {done} of {STOPS}, alone {alone}, came at {fastest:.1} m/s, own part \
             {own:.1}, too hard in {hard}"
        );
        let touches = speed > 20.0 || fastest > 1.0 && fastest < 9.0 && hard <= 3;
        if done < least || alone > most_alone || !touches {
            wrong.push((what, speed));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// One that holds straight, reported, and others that push.
#[test]
fn spins_a_car_with_others() {
    for (name, desc, tyres, least) in [
        ("car", examples::car(), BRUSH, 50),
        ("suv", examples::suv(), BRUSH, 50),
        ("sports car", examples::sports_car(), BRUSH, 50),
        ("truck", examples::truck(), BRUSH, 23),
        ("other tyres", examples::car(), MAGIC, 50),
    ] {
        let desc = desc.unwrap();
        let (straight, _) = stops(None, &desc, 15.0, None, false, tyres, 0.3);
        let Stopped {
            done, fastest, own, ..
        } = Stopped::of(|seed| stops(Some(seed), &desc, 15.0, None, false, tyres, 0.3));
        println!(
            "{name}: straight on {straight:.1} s, {done} of {STOPS}, came at {fastest:.1} m/s, own part \
             {own:.1}"
        );
        // Faster ones are the quarry's doing.
        assert!(done >= least && own <= PursuitTuning::default().most_ram_mps + 1.0);
    }
}

/// How chasers box a quarry in that has its foot down.
struct Boxes<'a> {
    chaser: &'a VehicleDesc,
    quarry: &'a VehicleDesc,
    /// To its right and behind it.
    from: &'a [(f32, f32)],
    speed: f32,
    /// The way and half its width, if there is one.
    way: Option<(&'a Track, f32)>,
    /// The quarry is driven along the way, not with its foot down.
    drives: bool,
    /// What a single chaser does in place of boxing it in.
    goal: Option<PursuitGoal>,
    ram: f32,
    runs_s: f32,
    tyres: TyreModelKind,
}

struct Boxed {
    /// When it first went slower than 1 m/s, and whether it did for 5 s more.
    stands_s: f32,
    held: bool,
    /// How fast each push came, and how much of that was the chaser's own part.
    touches: Vec<(f32, f32)>,
    /// How fast two chasers met.
    mates: Vec<f32>,
    /// The furthest that any corner of a chaser came from the middle of the way: until the quarry
    /// stood, and in all.
    off: [f32; 2],
}

/// Next to the places round it.
const BESIDE: [(f32, f32); 4] = [(0.0, 5.5), (0.0, -5.5), (-3.0, 0.0), (3.0, 0.0)];
/// All 15 to 25 m behind.
const BEHIND: [(f32, f32); 4] = [(0.0, 15.0), (-3.0, 18.0), (3.0, 18.0), (0.0, 24.0)];

impl Boxes<'_> {
    fn run(&self, seed: Option<u64>) -> Boxed {
        let (tyres, speed) = (self.tyres, self.speed);
        let ((_, behind), rest) = self.from.split_first().unwrap();
        let both = ((self.chaser, speed), (self.quarry, speed));
        let mut chase = Chase::new(both.0, both.1, *behind, tyres, 1e6);
        chase.widens();
        if let Some((track, half)) = self.way {
            chase.corridor = track.way(half);
        }
        chase.tuning.most_ram_mps = self.ram;
        let mut cars = vec![0];
        cars.extend(
            rest.iter()
                .map(|(x, z)| chase.joins(self.chaser, *x, *z, speed)),
        );
        let able = capabilities(&chase.cars[0].1, &DamageEffects::default(), 1.0);
        let mut states = vec![PursuitState::default(); cars.len()];
        let mut slots = vec![None; cars.len()];
        let mut touches: Vec<_> = cars.iter().map(|_| Touches::new()).collect();
        // By pairs, the lower number first.
        let mut meets: Vec<_> = (0..cars.len() * cars.len())
            .map(|_| Touches::new())
            .collect();
        let mut hands = seed.map(Hands::new);
        let quarry_able = capabilities(&chase.cars[1].1, &DamageEffects::default(), 1.0);
        let mut quarry_state = PursuitState::default();
        let mut courses = Vec::new();
        let mut found = Boxed {
            stands_s: f32::INFINITY,
            held: false,
            touches: Vec::new(),
            mates: Vec::new(),
            off: [0.0; 2],
        };
        for tick in 0..(self.runs_s / DT) as usize {
            let now = tick as f32 * DT;
            let quarry = chase.body(1);
            chase.known = Some(quarry);
            courses.push(quarry.motion.linear);
            let course = courses[(tick + 1).saturating_sub(37)];
            let bodies: Vec<Body> = cars.iter().map(|car| chase.body(*car)).collect();
            box_slots(&quarry, &bodies, &mut slots);
            for (k, car) in cars.iter().enumerate() {
                let others: Vec<Neighbour> = (0..cars.len())
                    .filter(|other| *other != k)
                    .map(|other| Neighbour {
                        body: bodies[other],
                        slot: slots[other],
                    })
                    .collect();
                let boxes = slots[k].map_or(PursuitGoal::Follow, PursuitGoal::Box);
                let goal = self.goal.unwrap_or(boxes);
                let input = chase.driver_for(*car, able, goal, &others, &mut states[k]);
                *chase.world.get_mut(chase.cars[*car].0).unwrap() = input;
            }
            let input = match self.way.filter(|_| self.drives) {
                Some((track, _)) => {
                    let telemetry = chase.telemetry(1);
                    let along = 30.0 + speed * now;
                    let goes_on = Pursuit {
                        chaser: Chaser {
                            desc: chase.cars[1].1.desc(),
                            able: quarry_able,
                            motion: quarry.motion,
                            gear: telemetry.gear,
                            shifting: telemetry.shifting,
                        },
                        quarry: Quarry {
                            body: track.body(along, 0.0, speed, quarry.half_extents_m),
                            seen_s_ago: 0.0,
                        },
                        goal: PursuitGoal::Follow,
                        corridor: &chase.corridor,
                        neighbours: &[],
                        tuning: &PursuitTuning::default(),
                    };
                    pursue(&goes_on, &mut quarry_state, DT)
                }
                None => VehicleInput {
                    throttle: 1.0,
                    steer: hands.as_mut().map_or(0.0, Hands::steer),
                    ..VehicleInput::default()
                },
            };
            *chase.world.get_mut(chase.cars[1].0).unwrap() = input;
            chase.world.run_schedule();
            let after = chase.body(1);
            let now_at: Vec<Body> = cars.iter().map(|car| chase.body(*car)).collect();
            for (k, body) in now_at.iter().enumerate() {
                let came = (
                    closing(&bodies[k], &quarry),
                    own_part(&bodies[k], &quarry, course),
                );
                touches[k].sees(apart(body, &after), came);
                for other in 0..k {
                    let by = bodies[k].motion.linear - bodies[other].motion.linear;
                    let gap = apart(body, &now_at[other]);
                    meets[k * cars.len() + other].sees(gap, by.length());
                }
                if let Some((track, _)) = self.way {
                    let off = track.off(body);
                    found.off[1] = found.off[1].max(off);
                    if found.stands_s == f32::INFINITY {
                        found.off[0] = found.off[0].max(off);
                    }
                }
            }
            let goes = after.motion.linear.length();
            if goes < 1.0 && found.stands_s == f32::INFINITY {
                (found.stands_s, found.held) = (now, true);
            }
            if now < found.stands_s + 5.0 {
                found.held &= goes < 1.0;
            } else if !self.drives {
                break;
            }
        }
        found.touches = touches.into_iter().flat_map(|t| t.came).collect();
        found.mates = meets.into_iter().flat_map(|t| t.came).collect();
        found
    }
}

/// The usual box: four cars round a hatchback on open ground.
fn boxes<'a>(
    (chaser, quarry): (&'a VehicleDesc, &'a VehicleDesc),
    from: &'a [(f32, f32)],
    runs_s: f32,
) -> Boxes<'a> {
    Boxes {
        chaser,
        quarry,
        from,
        speed: 15.0,
        way: None,
        drives: false,
        goal: None,
        ram: 4.0,
        runs_s,
        tyres: BRUSH,
    }
}

/// Many runs of one box.
struct Held {
    runs: u64,
    /// How many stand within the time and are held.
    done: usize,
    touches: Vec<(f32, f32)>,
    mates: Vec<f32>,
}

impl Held {
    fn new(boxes: &Boxes<'_>, within_s: f32, runs: u64) -> Self {
        let found = seeds(runs, |seed| boxes.run(Some(seed)));
        let done = |found: &&Boxed| found.stands_s < within_s && found.held;
        Self {
            runs,
            done: found.iter().filter(done).count(),
            touches: found.iter().flat_map(|f| f.touches.clone()).collect(),
            mates: found.into_iter().flat_map(|f| f.mates).collect(),
        }
    }

    /// How many pushes came at over so much.
    fn over(&self, mps: f32) -> usize {
        self.touches.iter().filter(|(by, _)| *by > mps).count()
    }

    fn fastest(&self) -> f32 {
        most(self.touches.iter().map(|(by, _)| *by))
    }

    fn own_part(&self) -> f32 {
        most(self.touches.iter().map(|(_, own)| *own))
    }

    fn mates_over(&self, mps: f32) -> usize {
        self.mates.iter().filter(|by| **by > mps).count()
    }

    fn says(&self, what: &str) {
        println!(
            "{what}: {} of {}; {} of {} pushes over 5 m/s, at most {:.1}, own part {:.1}; mates {} \
             of {} over 5 m/s, at most {:.1}",
            self.done,
            self.runs,
            self.over(5.0),
            self.touches.len(),
            self.fastest(),
            self.own_part(),
            self.mates_over(5.0),
            self.mates.len(),
            most(self.mates.iter().copied()),
        );
    }
}

#[test]
fn holds_a_car_that_steers_at_random() {
    let car = examples::car().unwrap();
    let hatchback = examples::hatchback().unwrap();
    // What the chaser does itself. The rest is the quarry's, which swerves into some of them.
    let most_own = PursuitTuning::default().most_ram_mps + 1.0;
    let beside = Held::new(&boxes((&car, &hatchback), &BESIDE, 20.0), 15.0, 20);
    beside.says("from beside");
    assert!(beside.done >= 18);
    assert!(beside.own_part() <= most_own);
    assert!(beside.over(5.0) == 0 && beside.mates_over(5.0) == 0);

    // More than four in five are held, on either physics step, and one run in a hundred has a hard
    // push. These limits find a chase that got worse; they are not the bounds, which the build spec
    // has (VEH-29). Shares, not the fastest: that grows with the number of runs.
    // reviews/veh32-ruling.md
    let behind = Held::new(&boxes((&car, &hatchback), &BEHIND, 35.0), 30.0, 100);
    behind.says("from behind");
    let (pushes, mates) = (behind.touches.len(), behind.mates.len());
    let own = behind.touches.iter().filter(|(_, own)| *own > most_own);
    let own = own.count();
    let fast = behind.touches.iter().filter(|(by, _)| *by >= 9.0).count();
    let mates_fast = behind.mates.iter().filter(|by| **by >= 9.0).count();
    println!(
        "{fast} pushes at 9 m/s or over, own part over {most_own} in {own}, {mates_fast} mates at 9 \
         or over"
    );
    assert!(behind.done >= 73);
    assert!(behind.over(5.0) * 12 <= pushes && behind.mates_over(5.0) * 10 <= mates);
    assert!(fast <= 3 && own <= 3 && mates_fast <= 3);
}

/// An equal car, and three cars: reported.
#[test]
fn holds_others() {
    let car = examples::car().unwrap();
    let hatchback = examples::hatchback().unwrap();
    for (what, quarry, from, count, tyres) in [
        ("an equal car, from beside", &car, BESIDE, 4, BRUSH),
        ("an equal car, from behind", &car, BEHIND, 4, BRUSH),
        ("three cars, from beside", &hatchback, BESIDE, 3, BRUSH),
        ("three cars, from behind", &hatchback, BEHIND, 3, BRUSH),
        ("other tyres, from beside", &hatchback, BESIDE, 4, MAGIC),
        ("other tyres, from behind", &hatchback, BEHIND, 4, MAGIC),
    ] {
        let boxes = Boxes {
            tyres,
            ..boxes((&car, quarry), &from[..count], 35.0)
        };
        Held::new(&boxes, 30.0, 20).says(what);
    }
}

/// Behind one that goes straight on it comes up until the two all but touch.
#[test]
fn comes_up_close_behind() {
    let car = examples::car().unwrap();
    let mut chase = Chase::new((&car, 15.0), (&car, 15.0), 15.0, BRUSH, 1e6);
    chase.goal = PursuitGoal::Box(BoxSlot::Behind);
    for _ in 0..900 {
        chase.step(holds(&chase, 15.0, 0.0));
    }
    println!("ends {:.2} m behind", chase.gap());
    assert!(chase.gap() < 1.0);
}

/// On a way too narrow for the sides these fall in behind, and none touches a wall.
#[test]
fn falls_in_behind_on_a_narrow_way() {
    let car = examples::car().unwrap();
    let hatchback = examples::hatchback().unwrap();
    let straight = Track::new(&[(1200.0, 0.0)]);
    let from = BEHIND.map(|(_, z)| (0.0, 2.0 * z - 15.0));
    for half in [2.5f32, 3.2] {
        let boxes = Boxes {
            way: Some((&straight, half)),
            ..boxes((&car, &hatchback), &from, 20.0)
        };
        let found = boxes.run(None);
        let off = found.off[1];
        println!(
            "way {half}: {off:.2} m from the middle, {:?}",
            found.touches
        );
        assert!(off < half);
    }
}

/// In bends of 40 to 160 m, on ways 8 to 14 m wide, round a car that is driven along them.
#[test]
fn stays_on_its_way_in_bends() {
    let car = examples::car().unwrap();
    let mut all = Vec::new();
    for half in [4.0f32, 5.0, 7.0] {
        for radius in [40.0f32, 80.0, 160.0] {
            for speed in [8.0f32, 12.0, 15.0] {
                all.extend([-1.0f32, 1.0].map(|side| (half, radius, speed, side)));
            }
        }
    }
    let from = [15.0, 22.0, 29.0, 36.0].map(|z| (0.0, z));
    let run = |count: usize, goal, faster: f32| {
        seeds(all.len() as u64, |k| {
            let (half, radius, speed, side) = all[k as usize];
            let bends = [(60.0, 0.0), (radius * 1.5, side / radius), (700.0, 0.0)];
            let track = Track::new(&bends);
            let boxes = Boxes {
                speed: speed + faster,
                way: Some((&track, half)),
                drives: true,
                goal,
                ..boxes((&car, &car), &from[..count], 25.0)
            };
            let found = boxes.run(None);
            // Past the edge.
            (found.off.map(|off| off - half), found.held)
        })
    };
    let out = |found: &[([f32; 2], bool)], k: usize| {
        let off = found
            .iter()
            .map(|(off, _)| off[k])
            .filter(|off| *off > 0.05);
        (off.clone().count(), most(off))
    };
    let stops = run(1, Some(PursuitGoal::Stop), 0.0);
    println!(
        "stop: leaves its way {:?} before the quarry stands, {:?} in all",
        out(&stops, 0),
        out(&stops, 1)
    );
    assert_eq!(out(&stops, 0).0, 0);
    let boxes: Vec<_> = [0.0, 0.06, 0.12]
        .into_iter()
        .flat_map(|faster| run(4, None, faster))
        .collect();
    let (left, far) = out(&boxes, 1);
    let held = boxes.iter().filter(|(_, held)| *held).count();
    let far_off = boxes.iter().filter(|(off, _)| off[1] > 1.0).count();
    println!(
        "box: {left} of 162 leave their way, {far_off} by over 1 m, at most {far:.2} m, {held} held"
    );
    // Three in a hundred leave their way at most and four in five hold, on either physics step. The
    // bounds are in the build spec (VEH-29); these limits find a chase that got worse.
    // reviews/veh32-ruling.md
    assert!(left <= 12 && far_off <= 3 && held >= 118);
}

/// A two-wheeler keeps alongside and never touches. Nor does a car that is told not to.
#[test]
fn keeps_alongside_without_a_touch() {
    let car = examples::car().unwrap();
    let bike = examples::motorbike().unwrap();
    let mut bad = Vec::new();
    for (name, desc, ram, behind) in [
        ("motorbike", &bike, 4.0, 15.0),
        ("motorbike in front", &bike, 4.0, -15.0),
        ("car", &car, 0.0, 15.0),
        ("car in front", &car, 0.0, -15.0),
    ] {
        for goal in [
            PursuitGoal::Stop,
            PursuitGoal::Box(BoxSlot::Left),
            PursuitGoal::Box(BoxSlot::Right),
            PursuitGoal::Box(BoxSlot::Ahead),
            PursuitGoal::Box(BoxSlot::Behind),
        ] {
            let mut chase = Chase::new((desc, 15.0), (&car, 15.0), behind, BRUSH, 1e6);
            chase.widens();
            chase.goal = goal;
            chase.tuning.most_ram_mps = ram;
            for tick in 0..1800 {
                let input = holds(&chase, 15.0, slalom(tick, 15.0));
                chase.step(input);
                assert!(!lying(&chase), "{name} {goal:?} lies");
            }
            let to = chase.at(0) - chase.at(1);
            println!(
                "{name} {goal:?}: nearest {:.2}, ends at {:.1}, {:.1}",
                chase.nearest, to.x, -to.z
            );
            // A car that may not touch it goes ahead of it, or follows it.
            let in_place = match goal {
                PursuitGoal::Box(BoxSlot::Ahead) if ram == 0.0 => -to.z > -3.0,
                PursuitGoal::Box(BoxSlot::Behind) if ram == 0.0 => to.z > 8.0,
                _ => to.z.abs() < 4.0 && chase.gap() < 3.0,
            };
            if chase.nearest <= TOUCHES_M || !in_place {
                bad.push((name, goal, chase.nearest, to));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn shares_out_the_places() {
    let track = Track::new(&[(900.0, 0.0)]);
    let at = |x: f32, ahead: f32| track.body(ahead, x, 10.0, [0.9, 0.7, 2.1]);
    let quarry = at(0.0, 0.0);
    // Each has the nearest, the fifth none, and it does not matter in what order they are.
    let near = [
        at(0.0, -6.0),
        at(3.0, 0.0),
        at(0.0, 30.0),
        at(-3.0, 0.0),
        at(0.0, 6.0),
    ];
    let mut out = [None; 6];
    out[5] = Some(BoxSlot::Ahead);
    box_slots(&quarry, &near, &mut out);
    use BoxSlot::*;
    assert_eq!(
        out,
        [
            Some(Behind),
            Some(Right),
            None,
            Some(Left),
            Some(Ahead),
            None
        ]
    );
    // They keep them until another share-out saves more than 2 m.
    let mut two = [None; 2];
    box_slots(&quarry, &[at(-1.0, -10.0), at(1.0, -9.0)], &mut two);
    let had = two;
    assert!(had.contains(&Some(Ahead)) && had.contains(&Some(Left)));
    let swapped = |by: f32| {
        let mut out = [Some(Ahead), Some(Left)];
        box_slots(&quarry, &[at(-1.8, 0.0), at(-1.8 + by, 0.0)], &mut out);
        out == [Some(Left), Some(Ahead)]
    };
    assert!(!swapped(0.5) && swapped(12.0));
    // Too few have those ahead and beside it; one that is nowhere has none.
    let mut three = [Some(Behind); 3];
    box_slots(
        &quarry,
        &[at(0.0, 3.0), at(4.0, 0.0), at(-4.0, 0.0)],
        &mut three,
    );
    assert_eq!(three, [Some(Ahead), Some(Right), Some(Left)]);
    let mut nowhere = at(0.0, 0.0);
    nowhere.motion.position.0.x = f64::NAN;
    let mut out = [Some(Left); 2];
    box_slots(&quarry, &[nowhere, at(0.0, 5.0)], &mut out);
    assert_eq!(out, [None, Some(Ahead)]);
    box_slots(&nowhere, &[quarry], &mut out);
    assert_eq!(out, [None, None]);
    box_slots(&quarry, &[], &mut []);
}

/// How often it goes how in 160 runs of one kind of vehicle.
struct Round {
    bad: usize,
    strays: usize,
    rams: usize,
    pushed: usize,
    turned: usize,
    away: usize,
    late: usize,
}

/// The quarry turns round in a way that four hold it on, and they are given it in the other order.
#[test]
fn come_round_with_the_quarry() {
    let found = come_round(&examples::car().unwrap());
    // As for `STOPS`. reviews/veh32-ruling.md, reviews/veh34-ruling.md
    assert!(found.bad <= 11 && found.strays <= 3 && found.rams <= 6 && found.pushed <= 40);
    assert!(found.turned >= 67 && found.away <= 26 && found.late <= 3);
}

/// The limits are what one run in a few hundred of a chase as good as today's misses by chance.
/// reviews/veh35-ruling.md
#[test]
fn suvs_come_round_with_the_quarry() {
    let found = come_round(&examples::suv().unwrap());
    assert!(found.bad <= 10 && found.strays <= 3 && found.rams <= 5 && found.pushed <= 43);
    assert!(found.turned >= 75 && found.away <= 50 && found.late <= 8);
}

/// A motorbike that was pushed over the edge comes round from there: it cannot back.
#[test]
fn motorbikes_come_round_with_the_quarry() {
    let found = come_round(&examples::motorbike().unwrap());
    assert!(found.bad <= 19 && found.strays <= 8 && found.rams <= 8 && found.pushed <= 44);
    assert!(found.turned >= 28 && found.away <= 66 && found.late <= 11);
}

fn come_round(car: &VehicleDesc) -> Round {
    let mut cases = Vec::new();
    for half in [5.0f32, 7.0] {
        for speed in [8.0f32, 12.0] {
            for turns_s in [2.0f32, 6.0] {
                // What happens hangs on when it turns.
                for later in 0..10 {
                    let turns_s = turns_s + 0.25 * later as f32;
                    cases.extend([-1.0f32, 1.0].map(|side| (half, speed, turns_s, side)));
                }
            }
        }
    }
    let found = seeds(cases.len() as u64, |k| {
        let (half, speed, turns_s, side) = cases[k as usize];
        // Further back than the quarry gets on its way home.
        let track = Track::from_behind(400.0, &[(900.0, 0.0)]);
        let mut chase = Chase::new((car, speed), (car, speed), 15.0, BRUSH, 1e6);
        chase.widens();
        let mut cars = vec![0];
        cars.extend([22.0, 29.0, 36.0].map(|z| chase.joins(car, 0.0, z, speed)));
        let way = track.way(half);
        let mut back = way.clone();
        back.reverse();
        chase.corridor = way.clone();
        let mut states = [PursuitState::default(); 4];
        let mut slots = [None; 4];
        let mut meets: Vec<_> = (0..16).map(|_| Touches::new()).collect();
        // The quarry goes after a ghost, back the way it came.
        let (mut flees, mut turned) = (PursuitState::default(), false);
        // How far off the way one gets, and how much of it by itself: not as another pushes it.
        let (mut off, mut own) = (0.0f32, 0.0f32);
        let (mut pushed, mut free_s) = ([0.0f32; 4], [1.0f32; 4]);
        // Which bodies touch, by what physics says: a leaning motorbike does 0.3 m from `apart`'s box.
        // One that drives off as it leans on another counts as pushed: the limits on those that are
        // pushed off and that go badly are there for it.
        let mut contacts = BTreeMap::new();
        // Which of them were round, and when the last was.
        let (mut round, mut round_s) = ([false; 4], None);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let quarry = chase.body(1);
            chase.known = Some(quarry);
            let nose = quarry.motion.rotation.rotate(-Vec3::Z).z;
            if nose.abs() > 0.3 {
                chase.corridor = if nose > 0.0 { &back } else { &way }.clone();
            }
            let bodies: Vec<_> = cars.iter().map(|car| chase.body(*car)).collect();
            box_slots(&quarry, &bodies, &mut slots);
            for k in 0..4 {
                let others = (0..4).filter(|other| *other != k);
                let others: Vec<_> = others
                    .map(|k| Neighbour {
                        body: bodies[k],
                        slot: slots[k],
                    })
                    .collect();
                let goal = slots[k].map_or(PursuitGoal::Follow, PursuitGoal::Box);
                let input = chase.driver_for(cars[k], chase.able, goal, &others, &mut states[k]);
                *chase.world.get_mut(chase.cars[cars[k]].0).unwrap() = input;
            }
            turned |= nose > 0.9;
            let input = if now < turns_s {
                holds(&chase, speed, 0.0)
            } else if !turned {
                holds(&chase, 6.0, side)
            } else {
                let telemetry = chase.telemetry(1);
                let mut ghost = quarry;
                ghost.motion.position = ghost.motion.position.offset(Vec3::Z * 20.0);
                ghost.motion.position.0.x = 0.0;
                ghost.motion.linear = Vec3::Z * speed;
                let flight = Pursuit {
                    chaser: Chaser {
                        desc: chase.cars[1].1.desc(),
                        able: chase.able,
                        motion: quarry.motion,
                        gear: telemetry.gear,
                        shifting: telemetry.shifting,
                    },
                    quarry: Quarry {
                        body: ghost,
                        seen_s_ago: 0.0,
                    },
                    goal: PursuitGoal::Follow,
                    corridor: &[],
                    neighbours: &[],
                    tuning: &chase.tuning,
                };
                pursue(&flight, &mut flees, DT)
            };
            *chase.world.get_mut(chase.cars[1].0).unwrap() = input;
            chase.world.run_schedule();
            let physics = chase.world.resource::<PhysicsWorld>().unwrap();
            for event in physics.events() {
                let (a, b, by) = match event {
                    CollisionEvent::ContactBegin { a, b } => (a, b, 1),
                    CollisionEvent::ContactEnd { a, b } => (a, b, -1),
                    _ => continue,
                };
                for pair in [(a, b), (b, a)] {
                    *contacts
                        .entry((pair.0.to_bits(), pair.1.to_bits()))
                        .or_insert(0) += by;
                }
            }
            let at: Vec<_> = cars.iter().map(|car| chase.body(*car)).collect();
            for k in 0..4 {
                round[k] |= at[k].motion.rotation.rotate(-Vec3::Z).z > 0.95;
                let beyond = track.off(&at[k]) - half;
                let touched = (0..chase.cars.len()).any(|other| {
                    let pair = [cars[k], other].map(|car| chase.cars[car].0.to_bits());
                    contacts.get(&(pair[0], pair[1])).is_some_and(|n| *n > 0)
                });
                free_s[k] = if touched { 0.0 } else { free_s[k] + DT };
                if free_s[k] < 1.0 {
                    pushed[k] = pushed[k].max(beyond);
                }
                (off, own) = (off.max(beyond), own.max(beyond - pushed[k]));
                for other in 0..k {
                    let came = (bodies[k].motion.linear - bodies[other].motion.linear).length();
                    meets[k * 4 + other].sees(apart(&at[k], &at[other]), came);
                }
            }
            if round == [true; 4] {
                round_s = round_s.or(Some(now));
            }
        }
        let quarry = chase.body(1);
        let near = cars.iter().map(|car| apart(&chase.body(*car), &quarry));
        let near = near.fold(f32::INFINITY, f32::min);
        (
            (off, own),
            most(meets.into_iter().flat_map(|touches| touches.came)),
            near,
            quarry.motion.linear.length(),
            round_s,
            turned,
        )
    });
    let (mut bad, mut strays, mut rams, mut pushed) = (0, 0, 0, 0);
    let (mut away, mut late, mut turned) = (0, 0, 0);
    for ((half, speed, turns_s, side), ((off, own), mates, near, goes, round, turns)) in
        cases.iter().zip(&found)
    {
        if *off > 1.0 || *mates > 5.0 {
            println!(
                "way {half} at {speed}, turns {side} after {turns_s} s: {off:.2} m past the edge, \
                 {own:.2} by itself, mates {mates:.1} m/s, ends {near:.1} m from one that goes \
                 {goes:.1}, all round after {round:.1?}"
            );
        }
        bad += usize::from(*own > 1.0 || *mates > 9.0 || *off > 6.5);
        strays += usize::from(*own > 1.0);
        rams += usize::from(*mates > 9.0);
        pushed += usize::from(*off > 1.0);
        turned += usize::from(*turns);
        // It got away from them, and they went after it.
        if *goes > 3.0 {
            away += 1;
            late += usize::from(round.is_none());
        }
    }
    println!(
        "of {}: {bad} go badly, {strays} leave the way by themselves, {rams} meet at over 9 m/s, \
         {pushed} are pushed off, it turns round in {turned} and gets away in {away}, and in {late} of those not all are \
         round",
        cases.len()
    );
    Round {
        bad,
        strays,
        rams,
        pushed,
        turned,
        away,
        late,
    }
}
