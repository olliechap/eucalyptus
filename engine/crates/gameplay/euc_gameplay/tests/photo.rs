//! Photo mode (GAME-75): it opens at the drawn view and closes with one cut each, flies while no
//! tick runs, changes nothing simulated, and says why it does not open.

use euc_animation::AnimLodViewer;
use euc_ecs::Entity;
use euc_gameplay::camera::{
    ActiveView, BlendCurve, CameraMode, CameraRig, CameraView, FreeCameraInput, FreeCameraParams,
    FreeCameraRange, ViewArbiter, ViewBlend, ViewBlends, ViewCandidate, ViewKind,
};
use euc_gameplay::harness::TraversalHarness;
use euc_gameplay::*;
use euc_math::{Vec3, WorldPos};
use euc_physics::{publish_tick_alpha, Collider, PhysicsWorld, ShapeRef, WorldTransform};

const DT: f32 = 1.0 / 60.0;

fn walk() -> MoveIntent {
    MoveIntent {
        move_axis: euc_math::Vec2::new(0.0, 1.0),
        ..MoveIntent::default()
    }
}

/// A walking pawn, the photo camera, and then the camera that follows the pawn.
struct Scene {
    h: TraversalHarness,
    photo: Entity,
    rig: Entity,
}

impl Scene {
    fn new() -> Self {
        Self::seen(CameraRig::default())
    }

    fn seen(rig: CameraRig) -> Self {
        let (mut h, _) =
            TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
        let photo = add_photo_camera(&mut h.world);
        assert_eq!(add_photo_camera(&mut h.world), photo, "one for a world");
        let target = Some(h.pawn);
        let e = h.world.spawn();
        h.world.insert(e, CameraRig { target, ..rig }).unwrap();
        let candidate = ViewCandidate::new(ViewKind::Gameplay);
        h.world.insert(e, candidate).unwrap();
        h.world.insert_resource(ViewArbiter::default());
        let mut scene = Self { h, photo, rig: e };
        scene.walk(20);
        scene
    }

    fn walk(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.h.step(walk());
        }
    }

    fn active(&self) -> ActiveView {
        *self.h.world.resource::<ActiveView>().unwrap()
    }

    fn range(&self) -> FreeCameraRange {
        FreeCameraRange::Sphere {
            centre: self.h.position(),
            radius_m: 10.0,
        }
    }

    fn open(&mut self) -> Result<(), PhotoError> {
        let range = self.range();
        open_photo_mode(&mut self.h.world, range, FreeCameraParams::default())
    }

    fn fly(&mut self, frames: u32) {
        let input = FreeCameraInput {
            up: 1.0,
            right: 0.3,
            turn_right: 0.01,
            ..FreeCameraInput::default()
        };
        for _ in 0..frames {
            update_photo_mode(&mut self.h.world, &input, DT);
        }
    }

    fn view_of(&self, e: Entity) -> CameraView {
        *self.h.world.get::<CameraView>(e).unwrap()
    }
}

#[test]
fn it_opens_where_the_view_was_flies_with_no_tick_and_closes() {
    let mut s = Scene::new();
    let before = s.active();
    assert_eq!(before.source, s.rig);
    s.open().unwrap();
    let opened = s.active();
    assert_eq!(opened.source, s.photo);
    assert_eq!(opened.view.position, before.view.position);
    let turned = opened.view.rotation.rotate(Vec3::Z) - before.view.rotation.rotate(Vec3::Z);
    assert!(turned.length() < 1e-4);
    assert_eq!(opened.cuts, before.cuts.wrapping_add(1), "one cut");
    assert_eq!(s.open(), Err(PhotoError::Open));

    s.fly(30);
    let flown = s.active();
    assert!(flown.view.position.0.y > before.view.position.0.y + 1.0);
    assert_eq!((flown.source, flown.cuts), (s.photo, opened.cuts));
    let open = s.h.world.resource::<PhotoMode>().unwrap();
    assert_eq!((open.entity, open.camera.view()), (s.photo, flown.view));

    assert!(close_photo_mode(&mut s.h.world));
    let closed = s.active();
    assert_eq!((closed.source, closed.view), (s.rig, before.view));
    assert_eq!(closed.cuts, flown.cuts.wrapping_add(1), "one cut");
    assert!(s.h.world.resource::<PhotoMode>().is_none());
    assert!(!close_photo_mode(&mut s.h.world));
    // Closed, a frame's update does nothing.
    s.fly(3);
    assert_eq!(s.active(), closed);
    s.walk(1);
    assert_eq!((s.active().source, s.active().cuts), (s.rig, closed.cuts));
}

#[test]
fn it_flies_the_same_when_cameras_move_each_frame() {
    let mut s = Scene::new();
    s.h.world.insert_resource(CameraPresentation::Frame);
    let frame = |s: &mut Scene, ran: u32| {
        publish_tick_alpha(&mut s.h.world, 0.5, ran, ran);
        present_cameras(&mut s.h.world, DT, None);
    };
    s.walk(1);
    frame(&mut s, 1);
    let cuts = s.active().cuts;
    s.open().unwrap();
    for _ in 0..30 {
        s.fly(1);
        frame(&mut s, 0);
        assert_eq!(s.active().source, s.photo);
        assert_eq!(s.active().view, s.view_of(s.photo));
    }
    assert_eq!(s.active().cuts, cuts.wrapping_add(1));
    close_photo_mode(&mut s.h.world);
    frame(&mut s, 0);
    assert_eq!(
        (s.active().source, s.active().cuts),
        (s.rig, cuts.wrapping_add(2))
    );
}

#[test]
fn a_world_that_ticks_on_keeps_the_photo_view() {
    let mut s = Scene::new();
    s.open().unwrap();
    s.fly(10);
    let view = s.active();
    s.walk(5);
    assert_eq!(s.active(), view);
}

#[test]
fn a_photo_changes_nothing_simulated() {
    let run = |photo: bool| {
        let mut s = Scene::new();
        if photo {
            s.open().unwrap();
            s.fly(50);
            assert!(close_photo_mode(&mut s.h.world));
        }
        let hash = s.h.world.state_hash().unwrap();
        s.walk(60);
        let later = s.h.world.spawn();
        let moved = *s.h.world.get::<WorldTransform>(s.h.pawn).unwrap();
        (hash, s.h.world.state_hash().unwrap(), later, moved)
    };
    assert_eq!(run(false), run(true));
}

/// A game's own blend table, or a camera's own blend, never leaves a paused view between two.
#[test]
fn it_cuts_in_and_out_whatever_the_game_s_blends_are() {
    let mut s = Scene::new();
    s.h.world.insert_resource(ViewArbiter::new(ViewBlends {
        default: ViewBlend::new(1.0, BlendCurve::Linear),
        rules: Vec::new(),
    }));
    let rig = s.h.world.get_mut::<ViewCandidate>(s.rig).unwrap();
    rig.blend_in = Some(ViewBlend::new(2.0, BlendCurve::Linear));
    s.walk(2);
    let before = s.active();
    s.open().unwrap();
    s.fly(30);
    let flown = s.active();
    assert_eq!((flown.view, flown.blend), (s.view_of(s.photo), None));
    assert_eq!(flown.cuts, before.cuts.wrapping_add(1));
    close_photo_mode(&mut s.h.world);
    assert_eq!((s.active().view, s.active().blend), (before.view, None));
    assert_eq!(s.active().cuts, before.cuts.wrapping_add(2));
    s.walk(1);
    assert_eq!((s.active().source, s.active().blend), (s.rig, None));
}

#[test]
fn a_blend_that_ran_is_over_when_it_closes() {
    let mut s = Scene::new();
    s.h.world.insert_resource(ViewArbiter::new(ViewBlends {
        default: ViewBlend::new(1.0, BlendCurve::Linear),
        ..ViewBlends::default()
    }));
    s.walk(2);
    let cine = s.h.world.spawn();
    let view = CameraView::looking_at(
        s.h.position().offset(Vec3::new(0.0, 5.0, 3.0)),
        s.h.position(),
        40.0,
    );
    s.h.world.insert(cine, view).unwrap();
    s.h.world
        .insert(cine, ViewCandidate::new(ViewKind::Cinematic))
        .unwrap();
    s.walk(20);
    let mixed = s.active();
    assert!(mixed.blend.is_some());
    s.open().unwrap();
    // It starts from the mix that was drawn.
    assert_eq!(s.active().view.position, mixed.view.position);
    close_photo_mode(&mut s.h.world);
    let closed = s.active();
    assert_eq!(
        (closed.source, closed.view, closed.blend),
        (cine, view, None)
    );
}

#[test]
fn characters_keep_their_detail_round_the_player() {
    let mut s = Scene::new();
    // The photo camera is the older entity of the two.
    assert!(s.photo.to_bits() < s.rig.to_bits());
    let near = |s: &Scene| {
        let viewer = s.h.world.resource::<AnimLodViewer>().unwrap().0;
        assert_eq!(viewer, s.view_of(s.rig).position);
    };
    near(&s);
    s.open().unwrap();
    s.fly(60);
    s.walk(1);
    near(&s);
    close_photo_mode(&mut s.h.world);
    s.walk(1);
    near(&s);
}

/// In first person the camera starts in the pawn's head, and flies out of it.
#[test]
fn from_first_person_it_flies_out_of_the_head() {
    for zones in [false, true] {
        let mut s = Scene::seen(CameraRig::first_person());
        if zones {
            let eye = s.active().view.position;
            for (zone, down) in [(HitZone::Head, 0.0), (HitZone::Body, 0.3)] {
                let e = s.h.world.spawn();
                let owner = s.h.pawn;
                let ball = hit_zone_collider(ShapeRef::sphere(0.25));
                let at = WorldTransform::at(eye.offset(Vec3::UP * -down));
                s.h.world.insert(e, at).unwrap();
                s.h.world.insert::<Collider>(e, ball).unwrap();
                s.h.world
                    .insert(e, HitZoneCollider { owner, zone })
                    .unwrap();
            }
            // One tick puts them in the scene; the pawn stands still for it.
            s.h.step(MoveIntent::default());
        }
        let start = s.active().view;
        assert_eq!(start.mode, CameraMode::FirstPerson);
        s.open().unwrap();
        assert_eq!(
            s.active().view.mode,
            CameraMode::ThirdPerson,
            "the body is drawn"
        );
        let back = FreeCameraInput {
            forward: -1.0,
            ..FreeCameraInput::default()
        };
        for _ in 0..15 {
            update_photo_mode(&mut s.h.world, &back, DT);
        }
        let moved = s
            .active()
            .view
            .position
            .relative_to(start.position)
            .length();
        assert!((moved - 1.0).abs() < 1e-2, "zones {zones}: {moved}");
    }
}

#[test]
fn it_says_why_it_does_not_open_and_changes_nothing() {
    let mut s = Scene::new();
    let before = s.active();
    let ok = FreeCameraParams::default();
    let range = s.range();
    let far = FreeCameraRange::Sphere {
        centre: WorldPos::ORIGIN.offset(Vec3::new(500.0, 0.0, 0.0)),
        radius_m: 5.0,
    };
    let w = &mut s.h.world;
    assert_eq!(open_photo_mode(w, far, ok), Err(PhotoError::OutsideRange));
    let slow = FreeCameraParams { speed: 0.0, ..ok };
    let refused = open_photo_mode(w, range, slow);
    assert!(matches!(refused, Err(PhotoError::Camera(_))));

    // A game's own camera above the photo camera keeps the view.
    let own = w.spawn();
    let over = ViewCandidate::new(ViewKind::Custom(1)).with_priority(900);
    w.insert(own, *w.get::<CameraView>(s.rig).unwrap()).unwrap();
    w.insert(own, over).unwrap();
    let hash = w.state_hash().unwrap();
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::Outranked));
    assert_eq!(w.state_hash().unwrap(), hash);
    let chosen = w.resource::<ViewArbiter>().unwrap().active().unwrap().0;
    assert_eq!(chosen, s.rig);
    w.despawn(own).unwrap();
    let hash = w.state_hash().unwrap();
    assert_eq!(*w.resource::<ActiveView>().unwrap(), before);
    assert!(!w.get::<ViewCandidate>(s.photo).unwrap().enabled);

    w.insert_resource(NetworkedAnimLod);
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::Networked));
    w.remove_resource::<NetworkedAnimLod>();
    let view = w.remove_resource::<ActiveView>().unwrap();
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::NoView));
    w.insert_resource(view);
    let arbiter = w.remove_resource::<ViewArbiter>().unwrap();
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::NoArbiter));
    w.insert_resource(arbiter);
    let physics = w.remove_resource::<PhysicsWorld>().unwrap();
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::NoPhysics));
    w.insert_resource(physics);
    let mut within = view;
    within.view.position = WorldPos::ORIGIN.offset(Vec3::new(0.0, -0.25, 0.0));
    w.insert_resource(within);
    let all = FreeCameraRange::Sphere {
        centre: WorldPos::ORIGIN,
        radius_m: 500.0,
    };
    assert_eq!(open_photo_mode(w, all, ok), Err(PhotoError::InsideSolid));
    w.insert_resource(view);
    assert_eq!(w.state_hash().unwrap(), hash);
    w.despawn(s.photo).unwrap();
    assert_eq!(open_photo_mode(w, range, ok), Err(PhotoError::NoCamera));
}
