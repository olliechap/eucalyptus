//! The process's memory frame and budget profile (MEM-13). Its own test binary, since the
//! frame owner and the budgets are process-wide.

use euc_client::{frame, Client, ClientDesc, Game};
use euc_memory::{MemTag, MemorySystem};

struct Idle;

impl Game for Idle {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        Ok(true)
    }
}

fn desc() -> ClientDesc {
    let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft").two_d();
    desc.width = 64;
    desc.height = 36;
    desc.silent = true;
    desc
}

#[test]
fn the_first_client_to_end_a_frame_owns_the_memory_frame() {
    // A game's profile file replaces the built-in profile `auto` picks.
    let picked = euc_memory::auto_profile(false, euc_memory::physical_memory_bytes());
    let mut first = desc();
    first.budget_profiles = vec![(
        picked.to_string(),
        format!(r#"BudgetProfile(base: "{picked}", tags: {{"Ai": (soft_mb: 1, hard_mb: 7)}})"#),
    )];
    let mut a = Client::headless_for_test(first).unwrap();
    let ai = MemorySystem::report()
        .tags
        .into_iter()
        .find(|t| t.tag == MemTag::Ai)
        .expect("the profile budgets Ai");
    assert_eq!(ai.hard_bytes, 7 << 20);
    assert!(MemorySystem::report().platform_limit_bytes > 0);

    let mut b = Client::headless_for_test(desc()).unwrap();
    let start = MemorySystem::frame();
    frame(&mut a, &mut Idle).unwrap();
    frame(&mut b, &mut Idle).unwrap();
    assert!(a.owns_memory_frame() && !b.owns_memory_frame());
    assert_eq!(MemorySystem::frame(), start + 1, "two clients, one frame");
    // The owner closes; the other takes over at its next frame.
    drop(a);
    frame(&mut b, &mut Idle).unwrap();
    assert!(b.owns_memory_frame());
    assert_eq!(MemorySystem::frame(), start + 2);
}
