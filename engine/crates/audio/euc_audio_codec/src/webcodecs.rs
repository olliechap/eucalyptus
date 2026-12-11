//! The browser's WebCodecs `AudioDecoder` as a [`PacketDecoder`] (AUD-20): libopus needs a C
//! toolchain and libc that `wasm32-unknown-unknown` lacks, so a browser build decodes the cooked
//! Opus packets with the decoder the browser ships. It is reached through `js_sys` calls by name,
//! not bindings, so no unstable `web-sys` API is needed.
//!
//! The decoder answers on later turns of the page's event loop: its output callback copies each
//! `AudioData` into an inbox the stream drains in [`PacketDecoder::collect`]. The JS objects live
//! in a per-thread table, so [`WebCodecs`] itself is `Send`; it must be used on the thread that
//! made it (the page's main thread while a browser build has no worker threads, KERN-33).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{Float32Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::async_opus::PacketDecoder;
use crate::{bad, CodecError, FRAME_SAMPLES, OPUS_RATE};

/// Microseconds a packet lasts, the step of the chunks' timestamps.
const PACKET_US: f64 = 20_000.0;

/// What the decoder's callbacks have handed back.
#[derive(Default)]
struct Inbox {
    ready: VecDeque<(u64, Vec<f32>)>,
    error: Option<String>,
}

/// A decoder's JS side, kept on the thread that made it.
struct Entry {
    decoder: JsValue,
    _output: Closure<dyn FnMut(JsValue)>,
    _error: Closure<dyn FnMut(JsValue)>,
}

thread_local! {
    static DECODERS: RefCell<BTreeMap<u64, Entry>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Whether this page has WebCodecs' `AudioDecoder`.
pub fn available() -> bool {
    Reflect::has(&js_sys::global(), &JsValue::from_str("AudioDecoder")).unwrap_or(false)
}

fn js_error(what: &str, err: &JsValue) -> CodecError {
    let why = err
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| err.as_string())
        .unwrap_or_else(|| format!("{err:?}"));
    bad(format!("WebCodecs {what}: {why}"))
}

fn get(target: &JsValue, key: &str) -> Result<JsValue, CodecError> {
    Reflect::get(target, &JsValue::from_str(key)).map_err(|e| js_error(key, &e))
}

fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), CodecError> {
    Reflect::set(target, &JsValue::from_str(key), value)
        .map(|_| ())
        .map_err(|e| js_error(key, &e))
}

fn call(target: &JsValue, method: &str, args: &[&JsValue]) -> Result<JsValue, CodecError> {
    let function: Function = get(target, method)?
        .dyn_into()
        .map_err(|_| bad(format!("WebCodecs: {method} is not a function")))?;
    let array = js_sys::Array::new();
    for arg in args {
        array.push(arg);
    }
    Reflect::apply(&function, target, &array).map_err(|e| js_error(method, &e))
}

/// One `AudioData` as interleaved samples, plane by plane as `f32-planar`, which every
/// decoder's output converts to.
fn interleave(data: &JsValue, channels: usize) -> Result<(u64, Vec<f32>), CodecError> {
    let frames = get(data, "numberOfFrames")?.as_f64().unwrap_or(0.0) as usize;
    let have = get(data, "numberOfChannels")?.as_f64().unwrap_or(0.0) as usize;
    let timestamp = get(data, "timestamp")?.as_f64().unwrap_or(-1.0);
    if frames != FRAME_SAMPLES || have != channels || timestamp < 0.0 {
        return Err(bad(format!(
            "WebCodecs returned {frames} frames of {have} channels at {timestamp} us, not one \
             {FRAME_SAMPLES}-frame packet of {channels}"
        )));
    }
    let mut out = vec![0.0; frames * channels];
    let mut plane = vec![0.0; frames];
    let dest = Float32Array::new_with_length(frames as u32);
    for c in 0..channels {
        let options = Object::new();
        set(&options, "planeIndex", &JsValue::from(c as u32))?;
        set(&options, "format", &JsValue::from_str("f32-planar"))?;
        call(data, "copyTo", &[&dest, &options])?;
        dest.copy_to(&mut plane);
        for (f, s) in plane.iter().enumerate() {
            out[f * channels + c] = *s;
        }
    }
    Ok(((timestamp / PACKET_US).round() as u64, out))
}

/// WebCodecs' `AudioDecoder` configured for one stream's Opus.
pub struct WebCodecs {
    id: u64,
    channels: usize,
    inbox: Arc<Mutex<Inbox>>,
    /// Why a [`PacketDecoder::reset`] could not build its new decoder (AUD-22): the old one is
    /// closed, and every later call reports this, not a stale id.
    failed: Option<String>,
}

impl WebCodecs {
    pub fn new(channels: usize) -> Result<Self, CodecError> {
        if !available() {
            return Err(bad(crate::NO_WEBCODECS));
        }
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let output = {
            let inbox = Arc::clone(&inbox);
            Closure::<dyn FnMut(JsValue)>::new(move |data: JsValue| {
                let decoded = interleave(&data, channels);
                let _ = call(&data, "close", &[]);
                let mut inbox = inbox.lock().unwrap_or_else(PoisonError::into_inner);
                match decoded {
                    Ok(packet) => inbox.ready.push_back(packet),
                    Err(err) => {
                        inbox.error.get_or_insert(err.0);
                    }
                }
            })
        };
        let error = {
            let inbox = Arc::clone(&inbox);
            Closure::<dyn FnMut(JsValue)>::new(move |err: JsValue| {
                let err = js_error("decode", &err);
                let mut inbox = inbox.lock().unwrap_or_else(PoisonError::into_inner);
                inbox.error.get_or_insert(err.0);
            })
        };
        let init = Object::new();
        set(&init, "output", output.as_ref())?;
        set(&init, "error", error.as_ref())?;
        let class: Function = get(&js_sys::global(), "AudioDecoder")?
            .dyn_into()
            .map_err(|_| bad(crate::NO_WEBCODECS))?;
        let decoder = Reflect::construct(&class, &js_sys::Array::of1(&init))
            .map_err(|e| js_error("AudioDecoder", &e))?;
        let config = Object::new();
        set(&config, "codec", &JsValue::from_str("opus"))?;
        set(&config, "sampleRate", &JsValue::from(OPUS_RATE))?;
        set(&config, "numberOfChannels", &JsValue::from(channels as u32))?;
        call(&decoder, "configure", &[&config])?;
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        DECODERS.with(|d| {
            d.borrow_mut().insert(
                id,
                Entry {
                    decoder,
                    _output: output,
                    _error: error,
                },
            )
        });
        Ok(Self {
            id,
            channels,
            inbox,
            failed: None,
        })
    }

    /// The failure a reset left, which every later call reports.
    fn check(&self) -> Result<(), CodecError> {
        match &self.failed {
            Some(why) => Err(bad(why.clone())),
            None => Ok(()),
        }
    }

    fn decoder(&self) -> Result<JsValue, CodecError> {
        DECODERS
            .with(|d| d.borrow().get(&self.id).map(|e| e.decoder.clone()))
            .ok_or_else(|| bad("a WebCodecs decoder is used off the thread that made it"))
    }

    fn close(&self) {
        if let Some(entry) = DECODERS.with(|d| d.borrow_mut().remove(&self.id)) {
            let _ = call(&entry.decoder, "close", &[]);
        }
    }
}

impl Drop for WebCodecs {
    fn drop(&mut self) {
        self.close();
    }
}

impl PacketDecoder for WebCodecs {
    fn submit(&mut self, index: u64, packet: &[u8]) -> Result<(), CodecError> {
        self.check()?;
        let init = Object::new();
        set(&init, "type", &JsValue::from_str("key"))?;
        set(&init, "timestamp", &JsValue::from(index as f64 * PACKET_US))?;
        set(&init, "duration", &JsValue::from(PACKET_US))?;
        set(&init, "data", &Uint8Array::from(packet))?;
        let class: Function = get(&js_sys::global(), "EncodedAudioChunk")?
            .dyn_into()
            .map_err(|_| bad(crate::NO_WEBCODECS))?;
        let chunk = Reflect::construct(&class, &js_sys::Array::of1(&init))
            .map_err(|e| js_error("EncodedAudioChunk", &e))?;
        call(&self.decoder()?, "decode", &[&chunk])?;
        Ok(())
    }

    fn collect(&mut self, out: &mut VecDeque<(u64, Vec<f32>)>) -> Result<(), CodecError> {
        self.check()?;
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(err) = inbox.error.take() {
            return Err(bad(err));
        }
        out.extend(inbox.ready.drain(..));
        Ok(())
    }

    /// A fresh decoder: its predecessor's late outputs go to an inbox nothing reads. The new
    /// one is built before the old one closes (AUD-22); if building it fails, the old one is
    /// closed and this call and every later one report that failure.
    fn reset(&mut self) -> Result<(), CodecError> {
        self.check()?;
        match Self::new(self.channels) {
            Ok(fresh) => {
                // Dropping the old decoder closes it and frees its table entry.
                *self = fresh;
                Ok(())
            }
            Err(err) => {
                self.close();
                self.failed = Some(err.0.clone());
                Err(err)
            }
        }
    }
}
