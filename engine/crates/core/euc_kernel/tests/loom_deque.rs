//! Loom models of the job pool's work-stealing deque (KERN-11a). Built only with `--cfg loom`:
//! `cargo run -p xtask -- loom`.
#![cfg(loom)]

use euc_kernel::pool_parts::{Deque, Steal, Token};
use loom::sync::Arc;
use loom::thread;

fn t(i: u32) -> Token {
    Token::new(i, 0)
}

/// Steals until the deque is empty, retrying a lost race.
fn steal_all(d: &Deque) -> Vec<u32> {
    let mut got = Vec::new();
    loop {
        match d.steal() {
            Steal::Taken(tok) => got.push(tok.index()),
            Steal::Retry => thread::yield_now(),
            Steal::Empty => return got,
        }
    }
}

/// The owner pushes 3 and pops while 2 thieves steal: every token is taken exactly once and
/// none is lost.
#[test]
fn owner_pushes_three_and_pops_while_two_thieves_steal() {
    let mut model = loom::model::Builder::new();
    // Three threads and dozens of atomic steps: bound preemptions so the model finishes. Every
    // interleaving with up to 3 preemptions is explored.
    model.preemption_bound = Some(3);
    model.check(|| {
        let d = Arc::new(Deque::with_capacity(4));
        let thieves: Vec<_> = (0..2)
            .map(|_| {
                let d = Arc::clone(&d);
                thread::spawn(move || {
                    let mut got = Vec::new();
                    if let Steal::Taken(tok) = d.steal() {
                        got.push(tok.index());
                    }
                    got
                })
            })
            .collect();
        let mut owned = Vec::new();
        for i in 0..3 {
            d.push(t(i)).unwrap();
        }
        while let Some(tok) = d.pop() {
            owned.push(tok.index());
        }
        let mut all = owned;
        for h in thieves {
            all.extend(h.join().unwrap());
        }
        // Whatever no one took is still in the deque.
        all.extend(steal_all(&d));
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2], "a token was lost or taken twice");
    });
}

/// One pop and one steal race for the last item: exactly one gets it.
#[test]
fn a_pop_and_a_steal_race_for_the_last_item() {
    loom::model(|| {
        let d = Arc::new(Deque::with_capacity(2));
        d.push(t(7)).unwrap();
        let thief = {
            let d = Arc::clone(&d);
            thread::spawn(move || loop {
                match d.steal() {
                    Steal::Taken(tok) => return Some(tok),
                    Steal::Retry => thread::yield_now(),
                    Steal::Empty => return None,
                }
            })
        };
        let popped = d.pop();
        let stolen = thief.join().unwrap();
        assert!(
            popped.is_some() != stolen.is_some(),
            "pop {popped:?} and steal {stolen:?} both or neither took the item"
        );
        assert_eq!(popped.or(stolen), Some(t(7)));
        assert_eq!(d.pop(), None);
        assert_eq!(d.steal(), Steal::Empty);
    });
}

/// A full deque's `push` returns its token, even while a thief is stealing; after the steal a
/// push fits again and nothing is lost.
#[test]
fn a_full_deque_returns_the_pushed_token() {
    loom::model(|| {
        let d = Arc::new(Deque::with_capacity(2));
        d.push(t(0)).unwrap();
        d.push(t(1)).unwrap();
        let thief = {
            let d = Arc::clone(&d);
            thread::spawn(move || steal_all(&d))
        };
        let mut owned = Vec::new();
        match d.push(t(2)) {
            Ok(()) => {}
            Err(back) => {
                assert_eq!(back, t(2));
                owned.push(2);
            }
        }
        while let Some(tok) = d.pop() {
            owned.push(tok.index());
        }
        let mut all = owned;
        all.extend(thief.join().unwrap());
        all.extend(steal_all(&d));
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2]);
    });
}
