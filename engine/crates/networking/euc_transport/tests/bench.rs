//! Benchmarks the perf gate reads (`cargo test --release -p euc_transport -- --ignored bench_`).

use euc_math::{Rng, StreamId};
use euc_transport::{BitReader, BitWriter, NetCodec};

/// Eight ranged 10-bit values: 125,000 of these are 1,000,000 values.
#[derive(Clone, Debug, PartialEq, NetCodec)]
struct Packed {
    #[net(range = 0..=1023)]
    a: u16,
    #[net(range = 0..=1023)]
    b: u16,
    #[net(range = 0..=1023)]
    c: u16,
    #[net(range = 0..=1023)]
    d: u16,
    #[net(range = 0..=1023)]
    e: u16,
    #[net(range = 0..=1023)]
    f: u16,
    #[net(range = 0..=1023)]
    g: u16,
    #[net(range = 0..=1023)]
    h: u16,
}

const VALUES: usize = 125_000;

#[test]
#[ignore = "a benchmark"]
fn bench_bitpack() {
    let mut rng = Rng::stream(1, StreamId::from_name("bench_bitpack"));
    let mut v = || rng.range_u32(0..1024) as u16;
    let values: Vec<Packed> = (0..VALUES)
        .map(|_| Packed {
            a: v(),
            b: v(),
            c: v(),
            d: v(),
            e: v(),
            f: v(),
            g: v(),
            h: v(),
        })
        .collect();
    let mut buf = vec![0u8; VALUES * 10 + 16];
    let mut bits = 0;
    euc_verify_harness::bench::measure(concat!(env!("CARGO_PKG_NAME"), "::bench_bitpack"), || {
        let mut w = BitWriter::new(&mut buf);
        for value in &values {
            value.encode(&mut w).unwrap();
        }
        bits = w.bits_written();
        w.finish()
    });
    assert_eq!(bits, 10_000_000);
    let mut r = BitReader::new(&buf);
    for value in values.iter().take(1000) {
        assert_eq!(&Packed::decode(&mut r).unwrap(), value);
    }
}
