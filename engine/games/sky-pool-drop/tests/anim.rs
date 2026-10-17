//! Troy on his animation graph, through bot rounds: every movement mode change fires its
//! transition, his feet meet the deck, the beam and the moving hoist floor, and no crossfade
//! pops or shows the rest pose.
//!
//! One tour plays every round from the hoist, a drop with a tuck and a spread, a stop on a
//! beam and a miss onto the slab, with the graph bound to the stand-in model as the client
//! binds it. Each test reads the tour's ticks.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use mer_animation::{placement_of, AnimGraph, ParamValue, Pose, Skeleton, EVALUATE};
use mer_asset_pipeline::SceneIr;
use mer_gameplay::{MemorySaveStorage, MovementMode};
use mer_math::{Quat, Transform, Vec2, Vec3, WorldPos};
use mer_physics::{PhysicsWorld, QueryFilter, Ray};
use sky_pool_drop::bot::Bot;
use sky_pool_drop::client::anim::troy_graph as bind_troy;
use sky_pool_drop::round::{Phase, Round};
use sky_pool_drop::scene::pos;
use sky_pool_drop::session::{GameEvent, Session, SessionDesc, Start, ROUND_ANIM};
use sky_pool_drop::troy::SpdInput;
use sky_pool_drop::troy_anim::{troy_graph, MACHINE, TROY_RIG};

/// Two minutes a round.
const MAX_TICKS: u64 = 60 * 120;
/// Ticks a state may lag the mode change: the round's parameters reach the graph next tick.
const LAG: usize = 3;
/// Ticks after a change before the feet are held to the surface: the beam stance eases in.
const SETTLE: usize = 12;
/// Every state of the machine; the tour visits each.
const STATES: [&str; 15] = [
    "ground",
    "crouch",
    "beam",
    "beam_crouch",
    "ladder",
    "hang",
    "top",
    "ride",
    "jump",
    "fall",
    "tuck",
    "spread",
    "water",
    "slab",
    "celebrate",
];
/// Joints that carry the pose. In the rest pose, arms out, all of them are at rest.
const BODY: [&str; 21] = [
    "pelvis",
    "spine_01",
    "spine_02",
    "spine_03",
    "neck_01",
    "Head",
    "clavicle_l",
    "clavicle_r",
    "upperarm_l",
    "upperarm_r",
    "lowerarm_l",
    "lowerarm_r",
    "hand_l",
    "hand_r",
    "thigh_l",
    "thigh_r",
    "calf_l",
    "calf_r",
    "foot_l",
    "foot_r",
    "ball_l",
];

/// What the tour saw on one tick.
#[derive(Clone, Debug)]
struct Tick {
    run: &'static str,
    /// Ticks since the run started.
    t: u64,
    phase: Phase,
    /// The machine state the movement mode and the round call for.
    want: &'static str,
    /// The machine's state.
    got: String,
    /// The incoming state's crossfade weight; 1 when none runs.
    fade: f32,
    /// The eased speed the blend spaces read, metres per second.
    pace: f32,
    /// Joint positions in model space.
    model: Vec<Vec3>,
    /// Body joints within 2 degrees of their rest rotation.
    at_rest: usize,
    /// Each ball of the foot's height over the ground under it, where there is ground within
    /// 0.3 m under it.
    over_ground: [Option<f32>; 2],
    /// On a beam: for each foot, its ball's height over the top and the furthest its ankle or
    /// ball is from the centre line; and the top's half width.
    on_beam: Option<([(f32, f32); 2], f32)>,
    /// Standing still where the run stopped him.
    still: bool,
}

struct Tour {
    ticks: Vec<Tick>,
    plan: Vec<&'static str>,
}

/// Troy's model as the game's content loads it from the crate's folder.
fn troy_scene() -> SceneIr {
    sky_pool_drop::client::dev_content()
        .scene(TROY_RIG)
        .unwrap()
}

fn animated() -> (Session, Arc<Skeleton>) {
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::default(),
    )
    .unwrap();
    let graph = troy_graph().unwrap();
    let (rig, bound) = bind_troy(&troy_scene(), &graph).unwrap();
    s.animate(bound).unwrap();
    (s, rig.skeleton)
}

/// The state Troy's movement and the round call for, from the session alone.
fn expected(s: &Session) -> &'static str {
    match s.phase {
        Phase::Landed { .. } => "water",
        Phase::Slabbed { .. } => "slab",
        Phase::Over => "celebrate",
        Phase::InCage | Phase::Riding => "ride",
        Phase::Falling => match s.fall {
            Some(f) if f.tuck => "tuck",
            Some(f) if f.spread => "spread",
            _ => "fall",
        },
        Phase::Climbing | Phase::CameraBeat | Phase::Walking => {
            let m = s.movement().unwrap();
            if m.hanging {
                return "hang";
            }
            match m.mode {
                MovementMode::Ladder | MovementMode::Climbing => "ladder",
                MovementMode::Mantling => "top",
                MovementMode::Falling | MovementMode::External => "air",
                _ => match (s.beam.is_some(), m.crouched) {
                    (true, true) => "beam_crouch",
                    (true, false) => "beam",
                    (false, true) => "crouch",
                    (false, false) => "ground",
                },
            }
        }
    }
}

/// The height of the solid ground under `at`, looking from 0.6 m over it to 0.9 m under it.
fn ground_at(s: &Session, at: WorldPos) -> Option<f64> {
    let physics = s.world.resource::<PhysicsWorld>()?;
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(s.troy) {
        filter = filter.exclude_body(body);
    }
    let down = Ray::new(
        at.offset(Vec3::new(0.0, 0.6, 0.0)),
        Vec3::new(0.0, -1.0, 0.0),
        1.5,
    );
    physics
        .query()
        .raycast(&down, &filter)
        .map(|h| h.position.0.y)
}

struct Recorder {
    skeleton: Arc<Skeleton>,
    balls: [u16; 2],
    ankles: [u16; 2],
    body: Vec<u16>,
    rest: Vec<Quat>,
    ticks: Vec<Tick>,
}

impl Recorder {
    fn new(skeleton: Arc<Skeleton>) -> Self {
        let find = |n: &str| skeleton.find(n).unwrap_or_else(|| panic!("no joint {n}"));
        Self {
            balls: [find("ball_l"), find("ball_r")],
            ankles: [find("foot_l"), find("foot_r")],
            body: BODY.iter().map(|n| find(n)).collect(),
            rest: Pose::rest(&skeleton).rotation,
            skeleton,
            ticks: Vec::new(),
        }
    }

    fn record(&mut self, s: &Session, run: &'static str, t: u64, still: bool) {
        let skel = &self.skeleton;
        let pose = s.troy_pose().expect("Troy has a pose");
        let anim = s.troy_anim().expect("Troy has a graph");
        let mut model = vec![Transform::default(); skel.len()];
        pose.model_transforms(skel, &mut model);
        let placement = placement_of(&s.world, s.troy);
        let world = |j: u16| placement.to_world(model[j as usize].translation);
        let at_rest = self
            .body
            .iter()
            .filter(|&&j| {
                let (a, b) = (pose.rotation[j as usize], self.rest[j as usize]);
                let dot = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
                    .abs()
                    .min(1.0);
                2.0 * dot.acos() < 2f32.to_radians()
            })
            .count();
        let over_ground = self.balls.map(|b| {
            let p = world(b);
            ground_at(s, p)
                .map(|g| (p.0.y - g) as f32)
                .filter(|h| *h < 0.3)
        });
        let on_beam = s.beam.and_then(|i| s.scene.pieces[i].beam_top()).map(|b| {
            let feet = [0, 1].map(|i| {
                let (ball, ankle) = (world(self.balls[i]), world(self.ankles[i]));
                let height = (ball.0.y - b.from.0.y) as f32;
                let across = b.offset(ball).abs().max(b.offset(ankle).abs());
                (height, across)
            });
            (feet, b.half_width)
        });
        self.ticks.push(Tick {
            run,
            t,
            phase: s.phase,
            want: expected(s),
            got: anim.state_name(MACHINE).unwrap_or("").to_string(),
            fade: anim.crossfade_weight(0),
            pace: match anim.param("pace") {
                Some(ParamValue::Float(v)) => v,
                _ => f32::NAN,
            },
            model: model.iter().map(|m| m.translation).collect(),
            at_rest,
            over_ground,
            on_beam,
            still,
        });
    }
}

/// How a run changes the bot's input this tick, and whether it holds him still.
type Drive<'a> = Box<dyn FnMut(&Session, u64, SpdInput) -> (SpdInput, bool) + 'a>;
/// Whether a run ends here.
type Stop<'a> = Box<dyn FnMut(&Session, u64) -> bool + 'a>;

/// Plays `round` from `start` with `bot` until `stop` says so, two minutes pass, or the round
/// has been over for two thirds of a second (the cheer).
fn play(
    s: &mut Session,
    rec: &mut Recorder,
    run: &'static str,
    (round, start, mut bot): (Round, Start, Bot),
    mut drive: Drive,
    mut stop: Stop,
) {
    s.start_round(round, start).unwrap();
    let from = s.tick;
    let mut over = 0;
    while s.tick - from < MAX_TICKS && over < 40 {
        let t = s.tick - from;
        let wanted = bot.act(s);
        let (input, still) = drive(s, t, wanted);
        s.step(input);
        rec.record(s, run, t + 1, still);
        if s.phase == Phase::Over {
            over += 1;
        } else if stop(s, t + 1) {
            break;
        }
    }
}

/// The bot's input with the stick and buttons let go.
fn stand(input: SpdInput) -> SpdInput {
    SpdInput {
        stick: Vec2::new(0.0, 0.0),
        jump: false,
        crouch: false,
        sprint: false,
        interact: false,
        ..input
    }
}

fn as_is<'a>() -> Drive<'a> {
    Box::new(|_, _, input| (input, false))
}

fn never<'a>() -> Stop<'a> {
    Box::new(|_, _| false)
}

fn tour() -> &'static Tour {
    static TOUR: OnceLock<Tour> = OnceLock::new();
    TOUR.get_or_init(|| {
        let (mut s, skeleton) = animated();
        let mut rec = Recorder::new(skeleton);
        // Every round from the hoist: the ride, the ladders, the hangs, the tops, the decks,
        // the beams (crouched in the wind), the jumps, the falls and the water.
        for round in [Round::TierOne, Round::TierTwo, Round::TierThree] {
            let bot = Bot::new(round, Start::Hoist);
            play(
                &mut s,
                &mut rec,
                "hoist",
                (round, Start::Hoist, bot),
                as_is(),
                never(),
            );
        }
        let plan = s.world.last_plan().iter().flatten().copied().collect();
        // From the checkpoint: crouched on the deck, then still, then the drop with Jump held
        // (a tuck) and then Crouch (a spread).
        let mut fall_ticks = 0u64;
        let bot = Bot::new(Round::TierOne, Start::Checkpoint);
        play(
            &mut s,
            &mut rec,
            "drop",
            (Round::TierOne, Start::Checkpoint, bot),
            Box::new(move |s, t, input| match (t, s.phase) {
                (0..45, _) => (
                    SpdInput {
                        crouch: true,
                        ..stand(input)
                    },
                    false,
                ),
                (45..105, _) => (stand(input), t >= 75),
                (_, Phase::Falling) => {
                    fall_ticks += 1;
                    let mut input = input;
                    input.jump = (15..45).contains(&fall_ticks);
                    input.crouch = (55..95).contains(&fall_ticks);
                    (input, false)
                }
                _ => (input, false),
            }),
            never(),
        );
        // Stopped three metres out on tier one's beam, holding his place against the wind
        // with the bot's stick across the beam.
        let mut stopped_at = None;
        let bot = Bot::new(Round::TierOne, Start::Checkpoint);
        play(
            &mut s,
            &mut rec,
            "beam",
            (Round::TierOne, Start::Checkpoint, bot),
            Box::new(move |s, t, input| {
                let beam = s.beam.and_then(|i| s.scene.pieces[i].beam_top());
                if beam.is_some_and(|b| b.station(s.feet()) > 3.0) && stopped_at.is_none() {
                    stopped_at = Some(t);
                }
                match (stopped_at, beam) {
                    (Some(at), Some(b)) => {
                        let across = b.across();
                        let held = across * input.world_stick().dot(across);
                        let (sn, cs) = input.look_yaw.sin_cos();
                        let (forward, right) = (Vec3::new(-sn, 0.0, -cs), Vec3::new(cs, 0.0, -sn));
                        let stick = Vec2::new(held.dot(right), held.dot(forward));
                        (
                            SpdInput {
                                stick,
                                ..stand(input)
                            },
                            t >= at + 30,
                        )
                    }
                    _ => (input, false),
                }
            }),
            Box::new(move |_, t| stopped_at.is_some_and(|at| t > at + 90)),
        );
        // A miss onto the slab, and the respawn.
        let mut respawned = None;
        let bot = Bot::new(Round::TierOne, Start::Checkpoint).aiming_at(pos([23.0, 127.7, 0.0]));
        play(
            &mut s,
            &mut rec,
            "miss",
            (Round::TierOne, Start::Checkpoint, bot),
            as_is(),
            Box::new(move |s, t| {
                let back = s
                    .events
                    .iter()
                    .any(|e| matches!(e, GameEvent::Respawned { .. }));
                if back && respawned.is_none() {
                    respawned = Some(t);
                }
                respawned.is_some_and(|at| t > at + 30)
            }),
        );
        Tour {
            ticks: rec.ticks,
            plan,
        }
    })
}

/// The tour cut where the state the session calls for changes.
fn segments(ticks: &[Tick]) -> Vec<&[Tick]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=ticks.len() {
        let split = i == ticks.len()
            || ticks[i].want != ticks[start].want
            || ticks[i].run != ticks[start].run
            || ticks[i].t != ticks[i - 1].t + 1;
        if split {
            out.push(&ticks[start..i]);
            start = i;
        }
    }
    out
}

fn place(t: &Tick) -> String {
    format!("{} t{} {:?}", t.run, t.t, t.phase)
}

#[test]
fn the_round_writes_its_parameters_between_the_gameplay_ones_and_evaluation() {
    let plan = &tour().plan;
    let at = |name: &str| {
        plan.iter()
            .position(|s| *s == name)
            .unwrap_or_else(|| panic!("{name} did not run: {plan:?}"))
    };
    assert!(at("physics.step") < at(mer_gameplay::anim::ANIM_PARAMS));
    assert!(at(mer_gameplay::anim::ANIM_PARAMS) < at(ROUND_ANIM));
    assert!(at(ROUND_ANIM) < at(EVALUATE));
}

#[test]
fn every_mode_change_fires_its_transition() {
    let tour = tour();
    let mut checked = BTreeSet::new();
    for seg in segments(&tour.ticks) {
        let want = seg[0].want;
        if want == "air" {
            // A short drop off an edge stays on his feet; a jump, or a drop of more than a
            // few tenths of a second, takes off or falls inside 0.2 s.
            if seg.len() > 18 {
                for t in &seg[12..] {
                    assert!(
                        t.got == "jump" || t.got == "fall",
                        "{}: in the air but {}",
                        place(t),
                        t.got
                    );
                    checked.insert(t.got.clone());
                }
            }
            continue;
        }
        if seg.len() <= LAG + 1 {
            continue;
        }
        for t in &seg[LAG..] {
            assert_eq!(t.got, want, "{}: {want} did not fire", place(t));
        }
        checked.insert(want.to_string());
    }
    for state in STATES {
        assert!(checked.contains(state), "the tour never checked {state}");
    }
}

#[test]
fn feet_meet_the_deck_the_beam_and_the_hoist_floor() {
    let tour = tour();
    let band = -0.015..=0.04f32;
    let near = |h: f32| band.contains(&h);
    // Standing still on the deck and on the beam: both feet on the surface, and over the top.
    let on_deck: Vec<&Tick> = tour
        .ticks
        .iter()
        .filter(|t| t.still && t.run == "drop")
        .collect();
    assert!(on_deck.len() >= 25);
    for t in on_deck {
        assert_eq!(t.got, "ground", "{}", place(t));
        for h in t.over_ground {
            let h = h.expect("ground under both feet");
            assert!(near(h), "{}: a foot is {h:+.3} m off the deck", place(t));
        }
    }
    let on_beam: Vec<&Tick> = tour
        .ticks
        .iter()
        .filter(|t| t.still && t.run == "beam")
        .collect();
    assert!(on_beam.len() >= 25);
    for t in on_beam {
        assert_eq!(t.got, "beam", "{}", place(t));
        let (feet, half) = t.on_beam.expect("on the beam");
        for (h, across) in feet {
            assert!(near(h), "{}: a foot is {h:+.3} m off the top", place(t));
            assert!(across <= half, "{}: a foot is {across:.2} m out", place(t));
        }
    }
    // Walking and crouching on the beams in the wind: every foot over the top and none in
    // it, and the lower one on it.
    let walked: Vec<&Tick> = segments(&tour.ticks)
        .into_iter()
        .filter(|seg| matches!(seg[0].want, "beam" | "beam_crouch"))
        .flat_map(|seg| seg.iter().skip(SETTLE))
        .filter(|t| t.on_beam.is_some())
        .collect();
    assert!(walked.len() > 600, "{} ticks on beams", walked.len());
    let mut planted = 0;
    for t in &walked {
        let (feet, half) = t.on_beam.unwrap();
        for (h, across) in feet {
            assert!(across <= half, "{}: a foot is {across:.2} m out", place(t));
            assert!(
                h >= *band.start(),
                "{}: a foot is {h:+.3} m in the top",
                place(t)
            );
        }
        if near(feet[0].0.min(feet[1].0)) {
            planted += 1;
        }
    }
    assert!(
        planted * 100 >= walked.len() * 95,
        "a foot on the top {planted} of {} ticks",
        walked.len()
    );
    // On the decks: no foot in the deck, and at a walk, which has no flight, the lower one
    // on it. A run's stride leaves the ground.
    let deck: Vec<&Tick> = segments(&tour.ticks)
        .into_iter()
        .filter(|seg| matches!(seg[0].want, "ground" | "crouch"))
        .flat_map(|seg| seg.iter().skip(SETTLE))
        .collect();
    assert!(deck.len() > 600, "{} ticks on decks", deck.len());
    for t in &deck {
        for h in t.over_ground.iter().flatten() {
            assert!(
                *h >= *band.start(),
                "{}: a foot is {h:+.3} m in the deck",
                place(t)
            );
        }
    }
    let walking: Vec<&&Tick> = deck.iter().filter(|t| t.pace <= 1.5).collect();
    let planted = walking
        .iter()
        .filter(|t| t.over_ground.iter().flatten().any(|h| near(*h)))
        .count();
    assert!(
        walking.len() > 200,
        "{} ticks walking on decks",
        walking.len()
    );
    assert!(
        planted * 100 >= walking.len() * 95,
        "a foot on the deck {planted} of {} ticks at a walk",
        walking.len()
    );
    // Riding the hoist, which climbs at 12 m/s: both feet on its floor.
    let riding: Vec<&Tick> = tour
        .ticks
        .iter()
        .filter(|t| t.phase == Phase::Riding && t.got == "ride" && t.fade >= 1.0)
        .collect();
    assert!(riding.len() > 600, "{} ticks riding", riding.len());
    for t in riding {
        for h in t.over_ground {
            let h = h.expect("the cage floor under both feet");
            assert!(
                near(h),
                "{}: a foot is {h:+.3} m off the hoist floor",
                place(t)
            );
        }
    }
}

/// How far the furthest-moving joint goes from one tick to the next, in the body's frame.
fn step(a: &Tick, b: &Tick) -> f32 {
    a.model
        .iter()
        .zip(&b.model)
        .map(|(p, q)| (*p - *q).length())
        .fold(0.0f32, f32::max)
}

/// Ticks in or at the end of a crossfade where a joint jumps: it moves more than twice as
/// far as on the ticks either side, and 2 cm more. A crossfade spreads a change over its
/// length; a cut, a stride snapping or a frame of the rest pose lands in one tick.
fn pops(ticks: &[Tick]) -> Vec<String> {
    let moved = |i: usize| -> Option<f32> {
        let (a, b) = (ticks.get(i.checked_sub(1)?)?, ticks.get(i)?);
        (a.run == b.run && b.t == a.t + 1).then(|| step(a, b))
    };
    let mut out = Vec::new();
    for i in 1..ticks.len() {
        let (a, b) = (&ticks[i - 1], &ticks[i]);
        if a.got == b.got && a.fade >= 1.0 && b.fade >= 1.0 {
            continue;
        }
        let (Some(d), Some(before), Some(after)) = (moved(i), moved(i - 1), moved(i + 1)) else {
            continue;
        };
        if d > 2.0 * before.max(after) + 0.02 {
            out.push(format!(
                "{}: {} to {} moved a joint {d:.3} m in a tick ({before:.3} before, {after:.3} after)",
                place(b),
                a.got,
                b.got
            ));
        }
    }
    out
}

#[test]
fn crossfades_never_pop_or_show_the_rest_pose() {
    let tour = tour();
    let fading = tour.ticks.iter().filter(|t| t.fade < 1.0).count();
    assert!(fading > 200, "{fading} ticks in crossfades");
    let found = pops(&tour.ticks);
    assert!(found.is_empty(), "{}", found.join("\n"));
    // The rest pose has its arms out; no tick shows it.
    for t in &tour.ticks {
        assert!(
            t.at_rest * 2 < BODY.len(),
            "{} {}: {} of {} body joints at rest",
            place(t),
            t.got,
            t.at_rest,
            BODY.len()
        );
    }
}

/// The pop check finds the cuts the same graph makes without its crossfades.
#[test]
fn the_pop_check_finds_a_cut() {
    let mut graph: AnimGraph = troy_graph().unwrap();
    for machine in &mut graph.machines {
        for t in &mut machine.transitions {
            t.duration = 0.0;
        }
    }
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::default(),
    )
    .unwrap();
    let (rig, bound) = bind_troy(&troy_scene(), &graph).unwrap();
    s.animate(bound).unwrap();
    let mut rec = Recorder::new(rig.skeleton);
    // The ride, the walk to the ladder and the climb.
    let mut ticks = 0;
    play(
        &mut s,
        &mut rec,
        "cut",
        (
            Round::TierOne,
            Start::Hoist,
            Bot::new(Round::TierOne, Start::Hoist),
        ),
        as_is(),
        Box::new(move |_, _| {
            ticks += 1;
            ticks > 900
        }),
    );
    // A cut runs no crossfade, so every change of state is looked at. The grab of the
    // ladder from a run is the one that jumps.
    let found = pops_at_changes(&rec.ticks);
    assert!(
        found.iter().any(|f| f.contains("ground to ladder")),
        "no cut found without crossfades: {found:?}"
    );
}

/// [`pops`] for a graph with no crossfades: every tick the state changes.
fn pops_at_changes(ticks: &[Tick]) -> Vec<String> {
    let marked: Vec<Tick> = ticks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut t = t.clone();
            if i > 0 && ticks[i - 1].got != t.got {
                t.fade = 0.0;
            }
            t
        })
        .collect();
    pops(&marked)
}
