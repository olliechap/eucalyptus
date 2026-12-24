//! The town runs its phases natively too (VER-75), so a page that fails points at the browser.

use euc_client::{frame, start_game, Client};
use web_phone::{desc, Town, PHASES};

#[test]
fn every_phase_is_timed_and_kept_shadows_save_draws() {
    let mut desc = desc();
    (desc.width, desc.height) = (192, 108);
    let client = Client::headless(desc).unwrap();
    let (mut client, mut town) =
        start_game(client, |client| Ok(Town::new(client)?.lasting(0.2))).unwrap();
    for _ in 0..4000 {
        assert!(frame(&mut client, &mut town).unwrap());
        if town.results().len() == PHASES.len() {
            break;
        }
    }
    let results = town.results();
    assert_eq!(results.len(), PHASES.len());
    let number = |line: &str, key: &str| -> f64 {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        value[key].as_f64().unwrap()
    };
    for (line, phase) in results.iter().zip(PHASES) {
        println!("{line}");
        assert!(line.contains(&format!("\"{}\"", phase.name)), "{line}");
        assert!(number(line, "fps") > 0.0 && number(line, "frames") >= 3.0);
        // A browser runs every indirect draw a pass asks for as a call of its own, empty or not:
        // asking for all a list had room for was 73,728 a frame (REND-61).
        let draws = number(line, "indirect_draws");
        assert!((1.0..500.0).contains(&draws), "{draws} indirect draws");
    }
    // A phone's lighting leaves out the code the town does not use (LGT-61).
    assert_eq!(number(&results[0], "lean"), 1.0);
    let draws = |i: usize| number(&results[i], "shadow_draws");
    // The first phase starts before the houses have stood still long enough; the last does not.
    assert!(draws(4) < draws(1), "{} against {}", draws(4), draws(1));
    assert_eq!(client.renderer.device().validation_error_count(), 0);
}
