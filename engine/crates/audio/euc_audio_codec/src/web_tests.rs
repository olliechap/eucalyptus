//! Browser tests (AUD-20), run on wasm32 by `xtask wasm-test` in node, which has no WebCodecs,
//! and by hand in Chrome, which has it: each test checks the side its page is on.

use std::sync::Arc;

use wasm_bindgen::JsValue;
use wasm_bindgen_test::{console_log, wasm_bindgen_test};

use crate::{no_opus_reason, opus_decodes, OpusStream, NO_WEBCODECS, WEB_OPUS};

const MEDIA: &[u8] = include_bytes!("../tests/fixtures/webcodecs.eam");
const LIBOPUS: &[u8] = include_bytes!("../tests/fixtures/webcodecs-libopus.f32");

fn libopus() -> Vec<f32> {
    LIBOPUS
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// A page without WebCodecs' `AudioDecoder` refuses Opus, saying why, as a build without the
/// decoder does; nothing is decoded as silence.
#[wasm_bindgen_test]
fn a_page_without_webcodecs_refuses_opus() {
    const { assert!(WEB_OPUS) };
    if crate::webcodecs::available() {
        console_log!("this page has WebCodecs: the refusal is checked where it has not (node)");
        return;
    }
    assert!(!opus_decodes());
    assert_eq!(no_opus_reason(), NO_WEBCODECS);
    let err = OpusStream::open(Arc::from(MEDIA)).unwrap_err();
    assert_eq!(err.0, NO_WEBCODECS);
}

/// One turn of the page's event loop, in which WebCodecs' outputs arrive.
async fn next_turn() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let set_timeout = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("setTimeout"))
            .expect("setTimeout");
        let set_timeout: js_sys::Function = set_timeout.into();
        set_timeout
            .call2(&JsValue::NULL, &resolve, &JsValue::from(0))
            .expect("setTimeout runs");
    });
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .expect("resolves");
}

/// Reads `frames` from `stream`, a turn of the event loop between reads, as a game's frames
/// give WebCodecs time to answer. Returns the samples and the reads that found nothing yet.
async fn read(stream: &mut OpusStream, frames: usize) -> (Vec<f32>, usize) {
    let channels = stream.info().channels;
    let mut out = vec![0.0; frames * channels];
    let (mut at, mut empty) = (0, 0);
    while at < out.len() {
        let n = stream.decode(&mut out[at..]).expect("decodes");
        if n == 0 {
            assert!(stream.waiting(), "ended early");
            empty += 1;
            assert!(empty < 10_000, "WebCodecs never answered");
            next_turn().await;
        }
        at += n * channels;
    }
    (out, empty)
}

/// The floor a browser's decode must hold against libopus. Chrome 158 measured 141.6 dB; a
/// shifted frame or a wrong pre-skip on part of the stream falls far below it.
const FLOOR_DB: f64 = 120.0;

fn snr_db(reference: &[f32], test: &[f32]) -> f64 {
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    for (r, t) in reference.iter().zip(test) {
        signal += f64::from(*r).powi(2);
        noise += f64::from(r - t).powi(2);
    }
    10.0 * (signal / noise.max(1e-30)).log10()
}

/// WebCodecs decodes the cooked packets to what libopus decodes them to, pre-skip and seeks
/// included, its samples arriving on later turns of the event loop.
#[wasm_bindgen_test]
async fn webcodecs_decodes_the_cooked_packets_as_libopus_does() {
    if !crate::webcodecs::available() {
        console_log!("no WebCodecs on this page (node): the decode is checked in Chrome");
        return;
    }
    assert!(opus_decodes());
    let reference = libopus();
    let mut stream = OpusStream::open(Arc::from(MEDIA)).expect("opens");
    let frames = stream.info().frames as usize;
    assert_eq!(frames * 2, reference.len());
    let (pcm, empty) = read(&mut stream, frames).await;
    let worst = pcm
        .iter()
        .zip(&reference)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    let snr = snr_db(&reference, &pcm);
    console_log!(
        "WebCodecs against libopus: {frames} frames, {snr:.1} dB, worst sample {worst:e}, {empty} reads waited"
    );
    assert!(empty > 0, "WebCodecs answered at once");
    assert!(snr >= FLOOR_DB, "{snr:.1} dB");
    assert_eq!(stream.decode(&mut [0.0; 64]).unwrap(), 0);
    assert!(!stream.waiting(), "the end reads as the end");
    for target in [0usize, 1, 961, 5_000] {
        stream.seek(target as u64).unwrap();
        let (seeked, _) = read(&mut stream, 4_000).await;
        let snr = snr_db(&reference[target * 2..(target + 4_000) * 2], &seeked);
        console_log!("seek to {target}: {snr:.1} dB");
        assert!(snr >= FLOOR_DB, "seek to {target}: {snr:.1} dB");
    }
}
