//! Derived `NetCodec`s allocate nothing (TRAN-01): encode, decode and both delta directions of
//! every fixture shape, under a counting allocator that counts only this thread's allocations
//! (`CountingAllocator::measure`, TRAN-30). One test in its own binary with `harness = false`
//! (`common::alone`).

mod common;

use euc_memory::CountingAllocator;
use euc_transport::{BitReader, BitWriter, NetCodec};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Pawn {
    #[net(range = 0..=150)]
    health: u8,
    #[net(bits = 12)]
    ammo: u16,
    #[net(range = -512.0..=512.0, precision = 0.01)]
    x: f32,
    #[net(range = -1000..=1000)]
    score: i32,
    alive: bool,
    small: i16,
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
enum Act {
    Idle,
    Walk(#[net(range = 0.0..=8.0, precision = 0.01)] f32),
    Shoot {
        #[net(range = 0..=7)]
        slot: u8,
        target: u32,
    },
}

#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Squad {
    lead: Pawn,
    act: Act,
}

fn exercise<T: NetCodec>(value: &T, base: &T, buf: &mut [u8]) {
    let mut w = BitWriter::new(buf);
    value.encode(&mut w).unwrap();
    value.encode_delta(base, &mut w).unwrap();
    let used = w.finish();
    let mut r = BitReader::new(&buf[..used]);
    assert!(T::decode(&mut r).is_ok());
    assert!(T::decode_delta(base, &mut r).is_ok());
}

fn main() {
    common::alone::run(
        "derived_codecs_allocate_nothing",
        derived_codecs_allocate_nothing,
    );
}

fn derived_codecs_allocate_nothing() {
    let pawn = Pawn {
        health: 90,
        ammo: 300,
        x: 12.5,
        score: -7,
        alive: true,
        small: -300,
    };
    let other = Pawn {
        health: 10,
        x: -400.0,
        ..pawn.clone()
    };
    let squads = [
        Squad {
            lead: pawn.clone(),
            act: Act::Walk(2.5),
        },
        Squad {
            lead: other.clone(),
            act: Act::Shoot {
                slot: 3,
                target: 99,
            },
        },
    ];
    let acts = [Act::Idle, Act::Walk(1.0), Act::Shoot { slot: 1, target: 2 }];
    let mut buf = [0u8; 256];
    GLOBAL.reset_largest();
    let ((), made) = GLOBAL.measure(|| {
        for _ in 0..100 {
            exercise(&pawn, &other, &mut buf);
            exercise(&squads[0], &squads[1], &mut buf);
            for a in &acts {
                for b in &acts {
                    exercise(a, b, &mut buf);
                }
            }
        }
    });
    assert_eq!(
        made,
        0,
        "derived codecs allocated (the largest allocation in the process meanwhile: {} bytes)",
        GLOBAL.largest_allocation()
    );
}
