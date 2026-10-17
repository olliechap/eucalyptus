//! The camera keeps Troy framed where the crane crowds it.

use mer_gameplay::MemorySaveStorage;
use mer_math::DVec3;
use sky_pool_drop::bot::Bot;
use sky_pool_drop::round::{Phase, Round};
use sky_pool_drop::session::{Session, SessionDesc, Start};

/// The follow camera's distance from Troy's pivot, in metres.
fn boom(s: &Session) -> Option<f64> {
    let feet = s.feet().0;
    let pivot = DVec3::new(feet.x, feet.y + 1.6, feet.z);
    let c = s.camera_view()?.position.0;
    Some(((c.x - pivot.x).powi(2) + (c.y - pivot.y).powi(2) + (c.z - pivot.z).powi(2)).sqrt())
}

/// From the top of the tier one and tier two ladders the walk heads east, with the mast's
/// lattice behind Troy. The camera passes through the lattice, so it never pops in against the
/// mast's outline and into Troy's back.
#[test]
fn the_camera_holds_its_distance_from_the_top_of_the_ladder_onto_the_tie_in() {
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::default(),
    )
    .unwrap();
    for round in [Round::TierOne, Round::TierTwo] {
        s.start_round(round, Start::Hoist).unwrap();
        let mut bot = Bot::new(round, Start::Hoist);
        let mut closest = f64::MAX;
        let mut walked = 0;
        let mut jumped = false;
        for _ in 0..60 * 120 {
            let input = bot.act(&s);
            s.step(input);
            jumped |= s.phase == Phase::Falling;
            // From the checkpoint to the far end of the tie-in, with the mast behind Troy.
            let on_tie_in = s.feet().0.x < 12.0;
            if s.checkpoint_reached && s.phase == Phase::Walking && !jumped && on_tie_in {
                walked += 1;
                closest = closest.min(boom(&s).unwrap());
            }
            if s.phase == Phase::Over {
                break;
            }
        }
        // The round lands, so the next one unlocks.
        assert_eq!(s.phase, Phase::Over, "{round:?} did not finish");
        assert!(
            walked > 60,
            "{round:?}: the bot never walked from the checkpoint"
        );
        assert!(
            closest > 3.0,
            "{round:?}: the camera came within {closest:.2} m"
        );
    }
}
