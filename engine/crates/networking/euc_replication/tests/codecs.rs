//! The oracle compares encoded bytes, which is comparing quantised values only if every
//! fixture re-encodes a decoded value to the same bytes (REPL-03).

mod common;

use common::*;
use euc_transport::{BitReader, BitWriter, NetCodec};

fn encoded<T: NetCodec>(value: &T) -> Vec<u8> {
    let mut buf = vec![0u8; (T::MAX_BITS as usize).div_ceil(8) + 1];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let n = w.finish();
    buf.truncate(n);
    buf
}

fn reencodes<T: NetCodec + std::fmt::Debug>(mut make: impl FnMut(&mut Rng) -> T) {
    let mut rng = Rng(0x5eed);
    for _ in 0..10_000 {
        let value = make(&mut rng);
        let first = encoded(&value);
        let decoded = T::decode(&mut BitReader::new(&first)).unwrap();
        assert_eq!(encoded(&decoded), first, "{value:?} -> {decoded:?}");
    }
}

#[test]
fn quantised_codecs_reencode_identically() {
    reencodes(|r| Position {
        x: r.unit() * 600.0,
        y: (r.next_u64() as f32 / u64::MAX as f32) * 1024.0 - 512.0,
    });
    reencodes(|r| Ammo {
        rounds: r.below(1000) as u16,
    });
    reencodes(|r| Pose {
        lean: r.unit() * 1.2,
    });
    reencodes(|r| Label(r.next_u64() as u32));
    reencodes(|r| Secret {
        code: r.next_u64() as u32,
    });
    reencodes(|r| Emote {
        id: r.below(16) as u8,
    });
    reencodes(|r| Plan(r.next_u64() as u8));
    reencodes(|r| Bulk0::filled(r.next_u64() as i64));
}
