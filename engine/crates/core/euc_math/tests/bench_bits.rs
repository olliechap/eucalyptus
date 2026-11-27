//! `bench_bitunpack*`: decoding with `BitReader` (MATH-13). The spec has no budget row for
//! decoding; these benches report the reader's speed before and after a change. Run them by hand
//! optimised: `cargo test --release -p euc_math --test bench_bits -- --ignored --nocapture`.
//!
//! - `bench_bitunpack`: 1,000,000 ranged 10-bit values, the read side of transport's
//!   `bench_bitpack`.
//! - `bench_bitunpack_mixed`: 1,000,000 reads of seeded widths from 0 to 64 bits, with a
//!   varint every eighth read, as a replication snapshot mixes them.

use euc_math::{BitReader, BitWriter, Rng, StreamId};

const VALUES: usize = 1_000_000;

fn ranged() -> (Vec<u8>, u64) {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_bitunpack"));
    let mut buf = vec![0u8; VALUES * 10 / 8 + 8];
    let mut w = BitWriter::new(&mut buf);
    let mut sum = 0u64;
    for _ in 0..VALUES {
        let v = rng.range_u32(0..1024);
        sum += u64::from(v);
        w.write_ranged_u32(v, 0, 1023).unwrap();
    }
    let used = w.finish();
    buf.truncate(used);
    (buf, sum)
}

/// One read of the mixed stream: a fixed width, or a varint when `None`.
fn mixed() -> (Vec<u8>, Vec<Option<u32>>, u64) {
    let mut rng = Rng::stream(2, StreamId::from_name("bench_bitunpack_mixed"));
    let mut buf = vec![0u8; VALUES * 9 + 8];
    let mut w = BitWriter::new(&mut buf);
    let mut plan = Vec::with_capacity(VALUES);
    let mut sum = 0u64;
    for i in 0..VALUES {
        if i % 8 == 7 {
            let v = rng.next_u64() >> rng.range_u32(0..64);
            w.write_varuint(v).unwrap();
            sum = sum.wrapping_add(v);
            plan.push(None);
        } else {
            let bits = rng.range_u32(0..65);
            let v = if bits == 0 {
                0
            } else {
                rng.next_u64() >> (64 - bits)
            };
            w.write_bits(v, bits).unwrap();
            sum = sum.wrapping_add(v);
            plan.push(Some(bits));
        }
    }
    let used = w.finish();
    buf.truncate(used);
    (buf, plan, sum)
}

#[inline(never)]
fn read_ranged(buf: &[u8]) -> u64 {
    let mut r = BitReader::new(buf);
    let mut sum = 0u64;
    for _ in 0..VALUES {
        sum += u64::from(r.read_ranged_u32(0, 1023).unwrap());
    }
    sum
}

#[inline(never)]
fn read_mixed(buf: &[u8], plan: &[Option<u32>]) -> u64 {
    let mut r = BitReader::new(buf);
    let mut sum = 0u64;
    for &step in plan {
        let v = match step {
            Some(bits) => r.read_bits(bits).unwrap(),
            None => r.read_varuint().unwrap(),
        };
        sum = sum.wrapping_add(v);
    }
    sum
}

#[test]
fn the_bench_streams_read_back() {
    let (buf, sum) = ranged();
    assert_eq!(buf.len(), VALUES * 10 / 8);
    assert_eq!(read_ranged(&buf), sum);
    let (buf, plan, sum) = mixed();
    assert_eq!(read_mixed(&buf, &plan), sum);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_bitunpack() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (buf, sum) = ranged();
    euc_verify_harness::bench::measure("euc_math::bench_bitunpack", || {
        assert_eq!(read_ranged(std::hint::black_box(&buf)), sum);
    });
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_bitunpack_mixed() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (buf, plan, sum) = mixed();
    euc_verify_harness::bench::measure("euc_math::bench_bitunpack_mixed", || {
        assert_eq!(
            read_mixed(std::hint::black_box(&buf), std::hint::black_box(&plan)),
            sum
        );
    });
}
