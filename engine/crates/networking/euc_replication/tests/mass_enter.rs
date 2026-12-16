//! REPL-31: a send's enters past `MASS_ENTER_SHARE` (half of one send's budget) are paced
//! through the catch-up path, as a join's are, instead of going on `events` in debt; the
//! client's own and `EnterPromptly` entities, and the first of the others, always go on
//! `events`, and steady play paces nothing.

mod common;

use common::*;
use euc_ecs::Entity;
use euc_replication::EnterPromptly;

/// A connected session past its join, with nothing replicated yet.
fn joined() -> Session {
    let mut s = Session::new(1);
    s.connect_all();
    s.run(30);
    assert!(s.clients[0].core.catching_up().is_none());
    s
}

/// Spawns `n` replicated entities on the server in one tick.
fn spawn_many(s: &mut Session, n: usize, from: u32) -> Vec<Entity> {
    (0..n)
        .map(|i| {
            let e = s.spawn();
            insert_bulk(&mut s.server.world, e, 2, i as i64);
            s.server.world.insert(e, Label(from + i as u32)).unwrap();
            e
        })
        .collect()
}

/// `Spawn`s client 0's connection was sent on `events` so far.
fn events_sent(s: &Session) -> u64 {
    let conn = s.server_conn(0).unwrap();
    let c = s.server.endpoint.connection(conn).unwrap();
    c.stats().per_channel[s.channels.events.0 as usize].messages_sent
}

/// Steps until client 0 holds what the server does, or `limit` ticks.
fn until_converged(s: &mut Session, limit: u64) -> u64 {
    for t in 0..limit {
        s.step();
        if s.check_complete().is_ok() {
            return t;
        }
    }
    panic!("not converged in {limit} ticks: {:?}", s.check_complete());
}

#[test]
fn a_mass_enter_is_paced_and_converges() {
    let mut s = joined();
    let before = events_sent(&s);
    spawn_many(&mut s, 600, 0);
    s.step();
    let first = s.last_send.clone();
    let on_events = events_sent(&s) - before;
    println!(
        "mass enter of 600: {on_events} on events, {} paced, {} held",
        first.mass_enter_paced, first.mass_enter_held
    );
    assert!(
        first.mass_enter_paced > 0,
        "past the share, enters are paced: {first:?}"
    );
    assert!(
        (1..600).contains(&on_events),
        "the first send put {on_events} `Spawn`s on events"
    );
    assert_eq!(
        on_events + u64::from(first.mass_enter_paced) + u64::from(first.mass_enter_held),
        600,
        "every enter went on events or was paced"
    );
    let mut batches = first.join_batches;
    for _ in 0..600 {
        s.step();
        batches += s.last_send.join_batches;
        assert!(
            s.clients[0].core.catching_up().is_none(),
            "a mass enter is not a join to the client"
        );
        if s.check_complete().is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
    assert_eq!(s.clients[0].core.map().len(), 600);
    assert!(batches > 0, "the paced ones went as batches");
    s.run(10);
    let status = s
        .server
        .core
        .join_status(s.server_conn(0).unwrap())
        .unwrap();
    assert_eq!(status.rounds, 1, "{status:?}");
    assert_eq!((status.queued, status.in_flight), (0, 0), "{status:?}");
    assert_eq!(status.overdrafts, 0, "{status:?}");
    assert!(
        status.least_budget_bits.is_none_or(|b| b >= 0),
        "the batches stay within the budget: {status:?}"
    );
}

#[test]
fn a_second_mass_enter_opens_another_round() {
    let mut s = joined();
    spawn_many(&mut s, 400, 0);
    until_converged(&mut s, 600);
    s.run(10);
    spawn_many(&mut s, 400, 400);
    s.step();
    assert!(s.last_send.mass_enter_paced > 0);
    until_converged(&mut s, 600);
    assert_eq!(s.clients[0].core.map().len(), 800);
    s.run(10);
    let status = s
        .server
        .core
        .join_status(s.server_conn(0).unwrap())
        .unwrap();
    assert_eq!(status.rounds, 2, "{status:?}");
}

#[test]
fn a_few_enters_go_on_events_with_no_ack_round_trip() {
    let mut s = joined();
    let before = events_sent(&s);
    let es = spawn_many(&mut s, 3, 0);
    s.step();
    assert_eq!(s.last_send.mass_enter_paced, 0);
    assert_eq!(s.last_send.mass_enter_held, 0);
    assert_eq!(s.last_send.join_batches, 0);
    assert_eq!(events_sent(&s) - before, 3, "three `Spawn`s on events");
    // On the loopback link they arrive in the same step.
    for e in es {
        assert!(s.proxy(0, e).is_some(), "entered at once");
    }
}

#[test]
fn owned_and_prompt_enters_are_never_paced() {
    let mut s = joined();
    let es = spawn_many(&mut s, 600, 0);
    // The last ones by NetEntity, so no ordering puts them first by accident.
    let owned = es[599];
    let prompt = [es[598], es[597]];
    s.own(owned, 0);
    for e in prompt {
        s.server.world.insert(e, EnterPromptly).unwrap();
    }
    s.step();
    assert!(s.last_send.mass_enter_paced > 0);
    assert!(
        s.proxy(0, owned).is_some(),
        "the client's own entity entered at once"
    );
    for e in prompt {
        assert!(s.proxy(0, e).is_some(), "a prompt entity entered at once");
    }
    until_converged(&mut s, 600);
}

#[test]
fn steady_play_paces_nothing() {
    let mut s = joined();
    let mut next = 0;
    for _ in 0..120 {
        spawn_many(&mut s, 2, next);
        next += 2;
        s.step();
        assert_eq!(s.last_send.mass_enter_paced, 0, "tick {}", s.tick);
        assert_eq!(s.last_send.mass_enter_held, 0, "tick {}", s.tick);
    }
    until_converged(&mut s, 60);
    let status = s
        .server
        .core
        .join_status(s.server_conn(0).unwrap())
        .unwrap();
    assert_eq!(status.rounds, 0);
}
