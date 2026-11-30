//! The wire's two hand-written codecs: an edit list and a catch-up page, each a 10-bit length
//! and its bytes (VOX-08d).

use euc_transport::{BitReader, BitWriter, NetCodec};
use euc_voxel_data::{encode_edits, EditOp, EditShape, VoxelEdit};
use euc_voxel_net::{NetEdits, NetPage, MAX_EDITS_PER_REQUEST, MAX_EDIT_BYTES, MAX_PAGE_BYTES};

fn encode<T: NetCodec>(value: &T) -> Result<Vec<u8>, euc_transport::BitError> {
    let mut buf = vec![0u8; 2_048];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w)?;
    let n = w.finish();
    buf.truncate(n);
    Ok(buf)
}

fn decode<T: NetCodec>(bytes: &[u8]) -> Result<T, euc_transport::BitError> {
    let mut r = BitReader::new(bytes);
    T::decode(&mut r)
}

/// The edit list's `i`th edit, cycling through every shape and op.
fn edit(i: u32) -> VoxelEdit {
    let op = match i % 4 {
        0 => EditOp::Set(if i.is_multiple_of(8) {
            None
        } else {
            Some(i as u16)
        }),
        1 => EditOp::Raise(i as i16 - 20),
        2 => EditOp::Paint([i as u8, 1, 2, 3]),
        _ => EditOp::Blend([3, 2, 1, i as u8]),
    };
    let shape = match i % 3 {
        0 => EditShape::Pixel { x: i, y: u32::MAX },
        1 => EditShape::Rect {
            rect: [i, 2, u32::MAX, 4],
        },
        _ => EditShape::Disc {
            centre: [i, 9],
            radius: u32::MAX - i,
        },
    };
    VoxelEdit { shape, op }
}

#[test]
fn net_edits_round_trip_at_every_length() {
    for n in 0..=MAX_EDITS_PER_REQUEST {
        let edits = NetEdits((0..n).map(edit).collect());
        let bytes = encode(&edits).unwrap();
        let list = encode_edits(&edits.0).len();
        assert!(list <= MAX_EDIT_BYTES, "{n} edits");
        assert_eq!(bytes.len(), (10 + 8 * list).div_ceil(8), "{n} edits");
        assert_eq!(decode::<NetEdits>(&bytes).unwrap(), edits, "{n} edits");
    }
}

#[test]
fn net_edits_refuse_a_length_past_the_cap() {
    // A list over the cap does not encode.
    let largest = VoxelEdit {
        shape: EditShape::Rect { rect: [0; 4] },
        op: EditOp::Paint([0; 4]),
    };
    let over = NetEdits(vec![largest; MAX_EDITS_PER_REQUEST as usize + 1]);
    assert!(encode_edits(&over.0).len() > MAX_EDIT_BYTES);
    assert!(encode(&over).is_err());
    // A length past the cap does not decode, before any byte is read.
    for len in [MAX_EDIT_BYTES as u64 + 1, 1_023] {
        let mut buf = vec![0u8; 2_048];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(len, 10).unwrap();
        let n = w.finish();
        assert!(decode::<NetEdits>(&buf[..n.max(1_200)]).is_err(), "{len}");
    }
    // A length the bytes cannot hold, and bytes that are not an edit list.
    let mut buf = vec![0u8; 16];
    let mut w = BitWriter::new(&mut buf);
    w.write_bits(5, 10).unwrap();
    for b in *b"MVED\x01" {
        w.write_bits(u64::from(b), 8).unwrap();
    }
    let n = w.finish();
    assert!(decode::<NetEdits>(&buf[..n]).is_err());
    assert!(decode::<NetEdits>(&[]).is_err());
}

#[test]
fn pages_round_trip() {
    for len in [0usize, 1, 7, 480, MAX_PAGE_BYTES] {
        let page = NetPage((0..len).map(|i| (i * 31 % 256) as u8).collect());
        let bytes = encode(&page).unwrap();
        assert_eq!(bytes.len(), (10 + 8 * len).div_ceil(8));
        assert_eq!(decode::<NetPage>(&bytes).unwrap(), page);
    }
    assert!(encode(&NetPage(vec![0; MAX_PAGE_BYTES + 1])).is_err());
    let mut buf = vec![0u8; 1_200];
    let mut w = BitWriter::new(&mut buf);
    w.write_bits(MAX_PAGE_BYTES as u64 + 1, 10).unwrap();
    w.finish();
    assert!(decode::<NetPage>(&buf).is_err());
}

#[test]
fn seeded_byte_strings_never_panic_either_decoder() {
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    };
    let valid = encode(&NetEdits((0..12).map(edit).collect())).unwrap();
    let (mut edits, mut pages) = (0, 0);
    for i in 0..10_000 {
        let bytes: Vec<u8> = if i % 2 == 0 {
            let len = (next() % 1_100) as usize;
            (0..len).map(|_| next() as u8).collect()
        } else {
            // A valid list with a few bits flipped: deeper into the decoder.
            let mut b = valid.clone();
            for _ in 0..1 + next() % 4 {
                let k = (next() as usize) % (b.len() * 8);
                b[k / 8] ^= 1 << (k % 8);
            }
            b
        };
        edits += usize::from(decode::<NetEdits>(&bytes).is_ok());
        pages += usize::from(decode::<NetPage>(&bytes).is_ok());
    }
    println!("{edits} edit lists and {pages} pages of 10,000 decoded");
}
