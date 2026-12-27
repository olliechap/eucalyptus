//! GAME-77: the replay viewer over a recorded drive. The gate is that a seek shows what playing up
//! to there showed.

mod scene;

use std::collections::BTreeMap;

use euc_ecs::{Entity, World};
use euc_gameplay::camera::{
    ActiveView, CameraParams, CameraPose, CameraView, FreeCameraInput, FreeCameraParams,
    FreeCameraRange, ViewArbiter, ViewCandidate, ViewKind,
};
use euc_gameplay::{camera_follow_pose, CameraPresentation, Mountable};
use euc_gameplay_replay::{ReplayLook, ReplayViewError, ReplayViewer, LANDING_TICKS};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{drawn_transform, Collider, WorldTransform};
use euc_replication::{NetEntity, ReplicatedState};
use scene::cars::*;
use scene::common::DT;
use scene::rides::seated;
use scene::*;

fn apart(a: WorldPos, b: WorldPos) -> f32 {
    a.relative_to(b).length()
}

fn turned(a: Quat, b: Quat) -> f32 {
    (a.rotate(-Vec3::Z) - b.rotate(-Vec3::Z)).length()
}

/// What is drawn at a tick: the pawns and cars by their ids, and what the camera frames.
#[derive(Clone, Debug)]
struct Shown {
    state: ReplicatedState,
    drawn: BTreeMap<NetEntity, WorldTransform>,
    seat: Option<(NetEntity, u8)>,
    pose: CameraPose,
}

fn shown(watch: &Watching) -> Shown {
    let state = watch.state();
    let ids: Vec<NetEntity> = {
        let mut ids = watch.world(|w| watch.viewer.targets(w));
        ids.extend(watch.cars());
        ids
    };
    let entities: Vec<(NetEntity, Entity)> = ids
        .iter()
        .map(|id| (*id, watch.entity(*id).unwrap()))
        .collect();
    let on = watch.entity(watch.viewer.followed().unwrap()).unwrap();
    watch.world(|w| {
        let drawn = entities
            .iter()
            .filter_map(|(id, e)| Some((*id, drawn_transform(w, *e)?)))
            .collect();
        let seat = seated(w, on).map(|(mount, seat)| {
            let (id, _) = entities.iter().find(|(_, e)| *e == mount).unwrap();
            (*id, seat)
        });
        let looks = w.get::<CameraView>(watch.viewer.camera()).unwrap().rotation;
        let ahead = looks.rotate(-Vec3::Z);
        let yaw = (-ahead.x).atan2(-ahead.z);
        Shown {
            state,
            drawn,
            seat,
            pose: camera_follow_pose(w, watch.viewer.camera(), Some((yaw, 0.0))).unwrap(),
        }
    })
}

/// Nothing eases for this many ticks after somebody gets in or out.
const EASED: u64 = 30;

/// The gate. Before, in, between and at keyframes, forwards and backwards, playing and paused, with
/// the driver or the passenger followed.
#[test]
fn a_seek_shows_what_playing_to_there_showed() {
    let mut watch = Watching::new();
    let (first, last) = (watch.viewer.first_tick(), watch.viewer.last_tick());
    assert_eq!(last - first + 1, END);
    for who in 0..2 {
        watch.go(first);
        let id = watch.world(|w| watch.viewer.targets(w))[who];
        watch
            .play
            .world
            .lock()
            .map(|mut w| watch.viewer.follow(&mut w, id).unwrap())
            .unwrap();
        let mut played: BTreeMap<u64, Shown> = BTreeMap::new();
        while !watch.viewer.ended() {
            // Drawn at the tick itself.
            watch.viewer.step(1);
            watch.frame();
            played.insert(watch.viewer.tick(), shown(&watch));
        }
        let seats: Vec<u64> = played
            .iter()
            .filter(|(_, s)| s.seat.is_some())
            .map(|(t, _)| *t)
            .collect();
        let (got_in, got_out) = (seats[0], seats[seats.len() - 1]);
        println!("player {who}: in a seat from {got_in} to {got_out} of {first} to {last}");
        assert!(seats.len() > 200, "{}", seats.len());
        let k = u64::from(CHUNK);
        let ats = [
            first + 3 * k - 1,
            first + 1,
            first + 3 * k,
            first + 2 * k + 27,
            first + k + 1,
            last,
            got_out - 1,
            first + PUT + 2,
            got_in + EASED,
            first + LATE + 1,
        ];
        assert!(got_out + EASED < first + PUT, "the drive is over by then");
        for paused in [true, false] {
            for tick in ats {
                if paused {
                    watch.viewer.pause();
                } else {
                    watch.viewer.resume();
                }
                watch.go(tick);
                let what = format!("player {who}, tick {tick}, paused {paused}");
                assert_eq!(watch.ran, LANDING_TICKS, "{what}");
                assert!(watch.viewer.landed() && watch.viewer.tick() == tick);
                let (now, was) = (shown(&watch), &played[&tick]);
                assert!(
                    now.state == was.state,
                    "{what}: {:?}",
                    now.state.first_difference(&was.state)
                );
                assert_eq!(now.seat, was.seat, "{what}");
                let eases = [got_in, got_out]
                    .iter()
                    .any(|at| (*at..*at + EASED).contains(&tick) || tick == got_out);
                assert!(!eases, "{what}: pick another tick");
                assert_eq!(now.drawn.len(), was.drawn.len(), "{what}");
                for (id, pose) in &now.drawn {
                    let before = &was.drawn[id];
                    let off = apart(pose.position, before.position);
                    assert!(off < 1e-3, "{what}: {id:?} is {off} m off");
                    assert!(turned(pose.rotation, before.rotation) < 1e-3, "{what}");
                }
                let off = apart(now.pose.shoulder, was.pose.shoulder);
                assert!(off < 0.01, "{what}: the camera's point is {off} m off");
            }
        }
    }
}

/// One tick is not enough to land: a rider's body and seat come after its vehicle's.
#[test]
fn a_seek_takes_two_ticks() {
    let mut watch = Watching::new();
    watch.frame();
    let mid = watch.viewer.first_tick() + 200;
    watch.play.player.lock().unwrap().seek(mid);
    watch.play.player.lock().unwrap().pause();
    let who = watch.viewer.followed().unwrap();
    watch.play.app.step_ticks(1);
    let on = watch.entity(who).unwrap();
    let rides = |watch: &Watching| watch.world(|w| seated(w, on).is_some());
    let one = rides(&watch);
    watch.play.app.step_ticks(1);
    assert!(!one && rides(&watch), "one tick {one}");
}

/// What the file says the server had, on foot, in the car, and put somewhere else.
#[test]
fn it_is_where_the_server_was() {
    let mut watch = Watching::new();
    watch.frame();
    let first = watch.viewer.first_tick();
    let targets = watch.world(|w| watch.viewer.targets(w));
    let car = watch.cars()[0];
    let mut worst = 0.0f32;
    while !watch.viewer.ended() {
        watch.viewer.step(1);
        watch.frame();
        let at = (watch.viewer.tick() - first) as usize;
        let places = &recorded().places[at];
        for (id, want) in [
            (targets[0], places[0]),
            (targets[1], places[1]),
            (car, places[2]),
        ] {
            let e = watch.entity(id).unwrap();
            let is = watch.world(|w| drawn_transform(w, e).unwrap().position);
            // A pawn eases into its seat on screen.
            let eases = at < 60;
            if !eases {
                worst = worst.max(apart(is, want));
            }
        }
    }
    println!("at most {worst} m from the server's");
    assert!(worst < 0.05, "{worst}");
}

/// Nothing at all moves while it is paused, and a step moves one tick.
#[test]
fn a_pause_holds_everything_and_a_step_moves_one_tick() {
    let mut watch = Watching::new();
    watch.frames(200);
    let hash = |watch: &Watching| watch.world(|w| w.snapshot_ron());
    watch.viewer.pause();
    watch.frame();
    // The camera's own view settles behind it, and is of the drawing.
    let places = |watch: &Watching| shown(watch).drawn;
    let (held, tick) = (places(&watch), watch.viewer.tick());
    watch.frames(40);
    let settled = (hash(&watch), watch.active());
    for _ in 0..60 {
        watch.frame_of(0.021);
        assert_eq!(watch.ran, 0);
    }
    assert!(settled == (hash(&watch), watch.active()));
    assert!(places(&watch) == held && watch.viewer.tick() == tick);
    // It still turns.
    watch.input.turn_right = 0.05;
    watch.frames(5);
    watch.input = FreeCameraInput::default();
    watch.frames(40);
    assert!(turned(watch.active().view.rotation, settled.1.view.rotation) > 0.2);

    watch.viewer.step(1);
    watch.frame();
    assert_eq!((watch.viewer.tick(), watch.ran), (tick + 1, 1));
    assert!(places(&watch) != held);
    watch.viewer.step(-1);
    watch.frame();
    assert_eq!((watch.viewer.tick(), watch.ran), (tick, LANDING_TICKS));
    for (id, pose) in &places(&watch) {
        assert!(apart(pose.position, held[id].position) < 1e-3);
    }
    // Several in a frame add up, and stop at the ends.
    watch.viewer.step(5);
    watch.viewer.step(-7);
    watch.frame();
    assert_eq!(watch.viewer.tick(), tick - 2);
    let (first, last) = (watch.viewer.first_tick(), watch.viewer.last_tick());
    for (go, by, want) in [
        (last - 1, 9, last),
        (last, 1, last),
        (first + 1, -9, first),
        (first, -1, first),
    ] {
        watch.go(go);
        watch.viewer.step(by);
        watch.frame();
        assert_eq!(watch.viewer.tick(), want);
        assert!(watch.viewer.is_paused() && watch.viewer.error().is_none());
    }
}

/// The time line: seconds, the end, and playing again.
#[test]
fn the_time_line_runs_from_the_first_tick_to_the_last() {
    let mut watch = Watching::new();
    let (first, last) = (watch.viewer.first_tick(), watch.viewer.last_tick());
    assert_eq!(watch.viewer.time_s(), 0.0);
    assert!((watch.viewer.length_s() - (END - 1) as f64 / 60.0).abs() < 1e-9);
    watch.viewer.seek_s(5.0);
    assert_eq!(watch.viewer.tick(), first + 300, "it says where it goes");
    watch.frame();
    assert_eq!(watch.viewer.time_s(), 5.0);
    // Half speed and four times: the clock's ticks, as `TimeFlow` gives them.
    for (dt, ticks) in [(DT * 0.5, 15), (DT * 4.0, 120)] {
        let from = watch.viewer.tick();
        for _ in 0..30 {
            watch.frame_of(dt);
        }
        let went = watch.viewer.tick() - from;
        assert!(went.abs_diff(ticks) <= 1, "{went}, not {ticks}");
    }
    for (s, want) in [
        (f64::NAN, first),
        (-3.0, first),
        (1e300, last),
        (f64::INFINITY, last),
    ] {
        watch.viewer.seek_s(s);
        assert_eq!(watch.viewer.tick(), want);
    }
    watch.viewer.seek(last - 5);
    watch.frame();
    for _ in 0..20 {
        watch.frame_of(DT * 3.0);
    }
    assert!(watch.viewer.ended() && !watch.viewer.is_paused());
    assert_eq!((watch.viewer.tick(), watch.ran), (last, 0));
    let still = shown(&watch).drawn;
    watch.frames(10);
    assert!(shown(&watch).drawn == still);
    watch.viewer.resume();
    watch.frame();
    assert_eq!(watch.viewer.tick(), first);
    watch.frames(10);
    assert_eq!(watch.viewer.tick(), first + 10);
}

/// Playing, the camera cuts where the server put the one it follows somewhere else, and nowhere
/// else; the car that was put is not drawn on its way.
#[test]
fn it_cuts_for_a_seek_and_for_a_jump_in_the_file_only() {
    let mut watch = Watching::new();
    watch.frame();
    let first = watch.viewer.first_tick();
    let car = watch.cars()[0];
    let mut seen = Some(watch.active().cuts);
    let mut cuts = Vec::new();
    let mut on_its_way = 0;
    while !watch.viewer.ended() {
        // Four frames a tick, to see between them.
        watch.frame_of(DT / 4.0);
        if watch.active().cut_since(&mut seen) {
            cuts.push(watch.viewer.tick() - first);
        }
        let e = watch.entity(car).unwrap();
        let at60 = at(60.0, RIDE_M, 60.0);
        let is = watch.world(|w| drawn_transform(w, e).unwrap().position);
        let went = watch.viewer.tick() - first;
        if went + 2 >= PUT && went < PUT + 4 {
            let there = apart(is, at60) < 1.0;
            let before = apart(is, recorded().places[PUT as usize - 5][2]) < 1.0;
            on_its_way += u32::from(!there && !before);
        }
    }
    println!("cuts at {cuts:?}");
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert!(cuts[0].abs_diff(PUT) <= 2, "{cuts:?}");
    assert_eq!(on_its_way, 0);
    for tick in [first + 100, first + 101, first + 300] {
        watch.go(tick);
        assert!(watch.active().cut_since(&mut seen));
        watch.frame();
        assert!(!watch.active().cut_since(&mut seen));
    }
}

/// It follows the same one over a seek, whoever else is there; one that has not come yet is waited
/// for with the view as it was.
#[test]
fn it_follows_an_id_and_waits_for_one_that_is_not_there() {
    let mut watch = Watching::new();
    watch.frame();
    let first = watch.viewer.first_tick();
    let targets = watch.world(|w| watch.viewer.targets(w));
    assert_eq!(targets.len(), 2);
    assert_eq!(watch.viewer.followed(), Some(targets[0]));
    let press = |watch: &mut Watching, next: bool| {
        let mut w = watch.play.world.lock().unwrap();
        let viewer = &mut watch.viewer;
        if next {
            viewer.follow_next(&mut w).unwrap();
        } else {
            viewer.follow_previous(&mut w).unwrap();
        }
        viewer.followed().unwrap()
    };
    assert_eq!(press(&mut watch, true), targets[1]);
    assert_eq!(press(&mut watch, true), targets[0]);
    assert_eq!(press(&mut watch, false), targets[1]);
    watch.go(first + 250);
    assert_eq!(watch.viewer.followed(), Some(targets[1]));

    watch.go(first + LATE + 20);
    let late = watch.cars()[1];
    let mut w = watch.play.world.lock().unwrap();
    watch.viewer.follow(&mut w, late).unwrap();
    drop(w);
    watch.frames(60);
    let near = |watch: &Watching| apart(watch.active().view.position, at(20.0, 1.5, 20.0));
    assert!(near(&watch) < 8.0, "{}", near(&watch));
    // Back to before it came.
    watch.viewer.pause();
    watch.go(first + LATE - 40);
    assert!(watch.entity(late).is_none());
    let held = watch.active().view;
    watch.frames(20);
    assert_eq!(watch.active().view, held);
    // From an id that is not there, to its neighbour.
    watch.viewer.resume();
    watch.frames(80);
    assert!(watch.entity(late).is_some() && near(&watch) < 8.0);
    assert_eq!(press(&mut watch, false), targets[1]);
}

/// From behind it turns with the car; all round it does not.
#[test]
fn it_looks_from_behind_or_all_round() {
    let mut watch = Watching::new();
    let first = watch.viewer.first_tick();
    watch.go(first + 120);
    watch.frames(20);
    let on = watch.entity(watch.viewer.followed().unwrap()).unwrap();
    let ahead = |watch: &Watching| {
        let drawn = watch.world(|w| drawn_transform(w, on).unwrap());
        turned(watch.active().view.rotation, drawn.rotation)
    };
    assert!(ahead(&watch) < 0.15, "{}", ahead(&watch));
    let distance = |watch: &Watching| {
        let (mount, _) = watch.world(|w| seated(w, on)).unwrap();
        let car = watch.world(|w| {
            assert!(w.get::<Mountable>(mount).is_some());
            drawn_transform(w, mount).unwrap().position
        });
        apart(watch.active().view.position, car)
    };
    // The seat's camera, that keeps off the car.
    assert!(
        (4.0..12.0).contains(&distance(&watch)),
        "{}",
        distance(&watch)
    );
    let before = watch.active().view;
    let w = watch.play.world.lock().unwrap();
    watch.viewer.set_look(&w, ReplayLook::Around);
    drop(w);
    watch.frame();
    assert!(turned(watch.active().view.rotation, before.rotation) < 0.05);
    watch.input.turn_right = 0.1;
    watch.frames(16);
    watch.input = FreeCameraInput::default();
    watch.frames(20);
    let side = watch.active().view;
    assert!(turned(side.rotation, before.rotation) > 1.0);
    let w = watch.play.world.lock().unwrap();
    watch.viewer.set_look(&w, ReplayLook::Behind);
    drop(w);
    watch.frames(30);
    assert!(ahead(&watch) < 0.15, "{}", ahead(&watch));
}

fn sky() -> FreeCameraRange {
    FreeCameraRange::Sphere {
        centre: at(30.0, 0.0, 0.0),
        radius_m: 200.0,
    }
}

/// It flies while the file plays and while it does not, stops at the ground and not at a car, and
/// a seek leaves it where it is.
#[test]
fn it_flies_through_what_moves_and_not_through_the_ground() {
    let mut watch = Watching::new();
    let first = watch.viewer.first_tick();
    watch.go(first + 60);
    watch.frames(20);
    let start = watch.active().view;
    let fly = |watch: &mut Watching, range| {
        let mut w = watch.play.world.lock().unwrap();
        watch.viewer.fly(&mut w, range, FreeCameraParams::default())
    };
    let near = FreeCameraRange::Sphere {
        centre: at(-300.0, 0.0, 0.0),
        radius_m: 5.0,
    };
    let refused = fly(&mut watch, near);
    assert!(matches!(refused, Err(ReplayViewError::OutsideRange)));
    assert!(watch.viewer.followed().is_some());
    // Something solid that does not move, round the camera.
    let block = watch.world(|w| slab(w, start.position, Vec3::new(1.0, 1.0, 1.0)));
    watch.viewer.pause();
    watch.viewer.step(1);
    watch.frame();
    let mut w = watch.play.world.lock().unwrap();
    let at_block = w.get::<CameraView>(watch.viewer.camera()).unwrap().position;
    w.insert(block, WorldTransform::at(at_block)).unwrap();
    drop(w);
    watch.viewer.step(1);
    watch.play.app.step_ticks(1);
    let refused = fly(&mut watch, sky());
    assert!(
        matches!(refused, Err(ReplayViewError::InsideSolid)),
        "{refused:?}"
    );
    watch.world(|w| w.despawn(block).unwrap());
    watch.frames(3);
    watch.viewer.resume();
    watch.frames(3);

    let before = watch.active().view;
    fly(&mut watch, sky()).unwrap();
    assert_eq!(watch.viewer.followed(), None);
    watch.frame();
    let after = watch.active().view;
    assert!(apart(before.position, after.position) < 1e-3);
    assert!(turned(before.rotation, after.rotation) < 1e-3);
    // Down, for longer than it takes.
    watch.input.up = -1.0;
    for paused in [true, false] {
        if paused {
            watch.viewer.pause();
        } else {
            watch.viewer.resume();
        }
        watch.frames(60);
        assert_eq!(watch.ran == 0, paused);
    }
    let low = watch
        .active()
        .view
        .position
        .relative_to(at(0.0, 0.0, 0.0))
        .y;
    assert!((0.0..0.5).contains(&low), "{low}");
    // In the way of the car, which drives over it.
    watch.input = FreeCameraInput::default();
    let car = watch.cars()[0];
    let e = watch.entity(car).unwrap();
    assert!(watch.world(|w| w.get::<Collider>(e).is_some()));
    watch.viewer.pause();
    watch.go(first + 200);
    let here = watch.active().view.position;
    let e = watch.entity(car).unwrap();
    let into = watch.world(|w| w.get::<WorldTransform>(e).unwrap().position);
    // It stays over a seek; then to the middle of the car, and out on the other side.
    watch.go(first + 100);
    assert_eq!(watch.active().view.position, here);
    watch.go(first + 200);
    let mut reached = false;
    let mut passed = 0.0f32;
    for _ in 0..2_000 {
        let view = watch.active().view;
        let to = into.offset(Vec3::UP * 0.3).relative_to(view.position);
        let ahead = view.rotation.rotate(-Vec3::Z);
        let right = view.rotation.rotate(Vec3::X);
        if !reached {
            let way = to.normalize_or_zero();
            watch.input = FreeCameraInput {
                right: way.dot(right),
                forward: way.dot(ahead),
                up: 0.0,
                ..FreeCameraInput::default()
            };
        }
        watch.frame_of(DT);
        let off = apart(watch.active().view.position, into);
        reached |= off < 0.7;
        if reached {
            passed = passed.max(off);
        }
        if passed > 5.0 {
            break;
        }
    }
    assert!(reached && passed > 5.0, "{reached}, {passed} m");

    // Back to whom it followed, in one cut, and then to nothing of its own.
    let mut seen = Some(watch.active().cuts);
    let id = watch.world(|w| watch.viewer.targets(w))[1];
    let mut w = watch.play.world.lock().unwrap();
    watch.viewer.follow(&mut w, id).unwrap();
    drop(w);
    watch.input = FreeCameraInput::default();
    watch.frame();
    assert!(watch.active().cut_since(&mut seen));
    watch.frame();
    assert!(!watch.active().cut_since(&mut seen));
    assert_eq!(watch.viewer.followed(), Some(id));
}

/// The view goes back as it was, paused or not, and the refusals change nothing.
#[test]
fn it_takes_the_view_and_gives_it_back() {
    let mut watch = Watching::new();
    watch.frames(5);
    watch.viewer.pause();
    watch.frame();
    let mut seen = Some(watch.active().cuts);
    let (own, camera) = (watch.own, watch.viewer.camera());
    assert_eq!(watch.active().source, camera);
    let Watching { play, viewer, .. } = watch;
    let mut w = play.world.lock().unwrap();
    viewer.close(&mut w);
    let active = *w.resource::<ActiveView>().unwrap();
    assert!(active.source == own && active.cut_since(&mut seen));
    assert_eq!(active.view, *w.get::<CameraView>(own).unwrap());
    assert!(!w.is_alive(camera));

    let refuse = |w: &mut World| {
        let gives = |w: &mut World| {
            let cameras = w.query::<&ViewCandidate>().iter(w).count();
            let arbiter = w.resource::<ViewArbiter>();
            (cameras, arbiter.map(|a| (a.active(), a.switch_cuts())))
        };
        let before = gives(w);
        let why = ReplayViewer::new(w, play.player.clone(), CameraParams::default()).unwrap_err();
        assert_eq!(gives(w), before, "{why}");
        why
    };
    let film = w.spawn();
    w.insert(film, ViewCandidate::new(ViewKind::Cinematic))
        .unwrap();
    assert!(matches!(refuse(&mut w), ReplayViewError::Outranked));
    w.despawn(film).unwrap();
    w.insert_resource(CameraPresentation::Tick);
    assert!(matches!(refuse(&mut w), ReplayViewError::NotPerFrame));
    w.insert_resource(CameraPresentation::Frame);
    let arbiter = w.remove_resource::<ViewArbiter>().unwrap();
    assert!(matches!(refuse(&mut w), ReplayViewError::NoArbiter));
    w.insert_resource(arbiter);
    // A world with another tick rate, and one with no physics.
    let mut other = World::new(euc_ecs::WorldDesc::default());
    ready(&mut other);
    assert!(matches!(refuse(&mut other), ReplayViewError::NoPhysics));
    let desc = euc_physics::PhysicsWorldDesc {
        tick_hz: 30,
        ..Default::default()
    };
    euc_physics::PhysicsPlugin::new(desc)
        .install(&mut other)
        .unwrap();
    let why = refuse(&mut other);
    assert!(
        matches!(
            why,
            ReplayViewError::TickRate {
                file: 60,
                world: 30
            }
        ),
        "{why}"
    );
    // Another file did not open.
    let junk = euc_replication::ReplaySource::Bytes(vec![1, 2, 3].into());
    assert!(play.player.lock().unwrap().open(junk).is_err());
    assert!(matches!(refuse(&mut w), ReplayViewError::NoFile));
}

/// Where the file has the chunk that starts at `tick`.
fn chunk_at(file: &[u8], tick: u64) -> usize {
    let mut head = b"MRCK".to_vec();
    head.extend_from_slice(&tick.to_le_bytes());
    file.windows(head.len())
        .position(|w| w == head)
        .unwrap_or_else(|| panic!("no chunk at {tick}"))
}

/// A file that is damaged in the middle plays up to there, says so, and plays on after a seek.
#[test]
fn a_damaged_file_pauses_and_says_why() {
    let mut watch = Watching::new();
    let first = watch.viewer.first_tick();
    let (third, fourth) = (first + 2 * u64::from(CHUNK), first + 3 * u64::from(CHUNK));
    let mut file = recorded().file.clone();
    let (from, to) = (chunk_at(&file, third), chunk_at(&file, fourth));
    let middle = (from + to) / 2;
    for byte in &mut file[middle..middle + 40] {
        *byte ^= 0x5a;
    }
    watch = Watching::of(file);
    watch.frames(400);
    let stopped = watch.viewer.tick();
    println!("stopped at {}", stopped - first);
    // A block that holds the end of one tick and the start of the next loses both.
    assert!((third - 1..fourth).contains(&stopped));
    assert!(watch.viewer.is_paused() && watch.viewer.error().is_some());
    watch.go(fourth + 5);
    assert_eq!(watch.viewer.tick(), fourth + 5);
    assert!(watch.viewer.is_paused() && watch.viewer.error().is_none());
    watch.viewer.resume();
    watch.frames(20);
    assert_eq!(watch.viewer.tick(), fourth + 25);
    // Into the damage while it plays: paused in that frame, and out again.
    watch.go(fourth - 1);
    assert!(watch.viewer.is_paused() && watch.viewer.error().is_some());
    watch.go(first + 10);
    assert_eq!(watch.viewer.tick(), first + 10);
    assert!(watch.viewer.error().is_none());

    // At the very end, it still opens.
    let mut file = recorded().file.clone();
    let k = u64::from(CHUNK);
    let last = first + (END - 1) / k * k;
    let at = chunk_at(&file, last);
    for byte in &mut file[at + 40..at + 80] {
        *byte ^= 0x5a;
    }
    let mut watch = Watching::of(file);
    assert_eq!(watch.viewer.last_tick(), last);
    watch.go(last - 10);
    watch.frames(20);
    assert_eq!(watch.viewer.tick(), last - 1);
    assert!(watch.viewer.is_paused() && watch.viewer.error().is_some());
}

/// Characters are animated in full near the camera that is watched from, following and flying,
/// though the game's own is older.
#[test]
fn animation_detail_goes_by_the_replays_camera() {
    let mut watch = Watching::new();
    let viewer = |watch: &Watching| {
        watch.world(|w| {
            let at = w.resource::<euc_animation::AnimLodViewer>().unwrap().0;
            apart(at, w.resource::<ActiveView>().unwrap().view.position)
        })
    };
    watch.frames(20);
    assert!(watch.world(|w| w.resource::<euc_gameplay::CameraLodViewer>().is_some()));
    assert_eq!(viewer(&watch), 0.0);
    let mut w = watch.play.world.lock().unwrap();
    let flies = watch.viewer.fly(&mut w, sky(), FreeCameraParams::default());
    drop(w);
    flies.unwrap();
    watch.input.up = 1.0;
    watch.frames(30);
    assert_eq!(viewer(&watch), 0.0);
}
