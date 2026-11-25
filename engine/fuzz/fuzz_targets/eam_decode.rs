//! Fuzzes the `EAM1` audio media readers (APIPE-34, item 8): `media_format`, the whole decode
//! (`decode_media`) and the Opus stream, which the mixer reads a buffer at a time. Seeds:
//! `seeds/eam_decode/` (PCM16, IMA ADPCM and Opus media).

#![no_main]

use std::sync::Arc;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if euc_audio_codec::media_format(bytes).is_err() {
        return;
    }
    let _ = euc_audio_codec::decode_media(bytes);
    if let Ok(mut stream) = euc_audio_codec::OpusStream::open(Arc::from(bytes)) {
        // Odd buffer sizes, so reads cross packet edges, and a bounded number of them.
        let mut out = [0.0f32; 1_001];
        for _ in 0..256 {
            match stream.decode(&mut out) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        let _ = stream.seek(0);
        let _ = stream.decode(&mut out);
    }
});
