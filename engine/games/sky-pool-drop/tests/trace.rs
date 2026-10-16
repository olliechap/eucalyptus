//! Prints a bot round's trace. Run with `--ignored --nocapture` while tuning the bot.

use mer_gameplay::MemorySaveStorage;
use sky_pool_drop::bot::Bot;
use sky_pool_drop::progress::Progress;
use sky_pool_drop::round::{Phase, Round};
use sky_pool_drop::session::{Session, SessionDesc, Start};

#[test]
#[ignore]
fn trace_round() {
    let round = match std::env::var("SPD_ROUND").as_deref() {
        Ok("2") => Round::TierTwo,
        Ok("3") => Round::TierThree,
        Ok("4") => Round::NightRun,
        _ => Round::TierOne,
    };
    let start = if std::env::var("SPD_START").as_deref() == Ok("cp") {
        Start::Checkpoint
    } else {
        Start::Hoist
    };
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::new(),
    )
    .unwrap();
    s.world.insert_resource(Progress {
        unlocked: [true; 4],
        ..Progress::default()
    });
    s.start_round(round, start).unwrap();
    let mut bot = Bot::new(round, start);
    for i in 0..60 * 150 {
        let input = bot.act(&s);
        s.step(input);
        for e in &s.events {
            if !matches!(
                e,
                sky_pool_drop::session::GameEvent::Footstep(_)
                    | sky_pool_drop::session::GameEvent::LadderRung
            ) {
                println!("{:>6} {:?}", s.tick, e);
            }
        }
        if i % 30 == 0 || matches!(s.phase, Phase::Falling) && i % 6 == 0 {
            let m = s.movement().unwrap();
            let f = s.feet().0;
            println!(
                "{:>6} {:<12} leg {:>2} {:?} ({:.2},{:.2},{:.2}) v({:.2},{:.2},{:.2}) st {:.0} beam {:?} wind ({:.1},{:.1}) stick ({:.2},{:.2}) c{} tilt {:.0}",
                s.tick, s.phase.name(), bot.leg, m.mode, f.x, f.y, f.z,
                m.velocity.x, m.velocity.y, m.velocity.z, m.stamina, s.beam,
                s.troy_wind.x, s.troy_wind.z, input.stick.x, input.stick.y, input.crouch as u8,
                s.fall.map_or(0.0, |f| f.tilt_deg)
            );
        }
        if s.phase == Phase::Over {
            break;
        }
    }
    println!("faults {:?}", s.faults);
    println!("results {:?}", s.results);
}
