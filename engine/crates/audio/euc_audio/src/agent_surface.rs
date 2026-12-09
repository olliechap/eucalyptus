//! `audio_*`: a headless audio engine agents load banks into, post events on, stop, set
//! parameters on, read, record and compare against golden WAVs.
//!
//! It lives here behind the `tools` feature (AUD-11); `euc_engine_mcp` registers it.
//!
//! The engine is the server's own, renders only when asked (`audio_mix`, `audio_capture`) and
//! never opens a device. Banks load from the project as the game client loads them: a bank's
//! events play `<media>.wav` from the bank's folder. Captures are written to
//! `.eucalyptus/captures/audio/`.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::{
    capture, compare_pcm, AudioConfig, AudioEngine, EventInstance, ParamId, Pcm, SoundBank,
    SoundEventId, MAX_CAPTURE_FRAMES,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::{decode_wav, PcmWav};
use serde_json::{json, Value};

/// Where captures go, relative to the project root.
pub const AUDIO_CAPTURE_DIR: &str = ".eucalyptus/captures/audio";

/// Largest WAV `audio_golden_compare` reads: a little over two minutes of 48 kHz stereo 16-bit.
const MAX_COMPARE_BYTES: u64 = 24 << 20;

/// Audio tools over a headless engine for the project at `root`.
pub struct AudioSurface {
    root: PathBuf,
    engine: Option<AudioEngine>,
    banks: Vec<String>,
    captures: u32,
}

impl AudioSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            engine: None,
            banks: Vec::new(),
            captures: 0,
        }
    }

    fn engine(&mut self) -> Result<&mut AudioEngine, ToolError> {
        if self.engine.is_none() {
            let engine = AudioEngine::new(AudioConfig::default())
                .map_err(|e| ToolError::failed(e.to_string()))?;
            self.engine = Some(engine);
        }
        Ok(self.engine.as_mut().expect("engine made above"))
    }

    /// A project-relative file's bytes; paths cannot leave the root.
    fn read(&self, relative: &str, pointer: &str) -> Result<Vec<u8>, ToolError> {
        self.read_limited(relative, pointer, None)
    }

    /// [`Self::read`], refusing a file over `max` bytes before reading it.
    fn read_limited(
        &self,
        relative: &str,
        pointer: &str,
        max: Option<u64>,
    ) -> Result<Vec<u8>, ToolError> {
        let path = Path::new(relative);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(path);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Call asset_list to see the project's files.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        if let Some(max) = max
            && fs::metadata(&real).is_ok_and(|meta| meta.len() > max)
        {
            return Err(ToolError::invalid(
                pointer,
                format!("the file is over {} MiB", max >> 20),
            ));
        }
        fs::read(&full).map_err(|e| ToolError::failed(format!("{relative}: {e}")))
    }

    fn load_bank(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("bank")?.to_string();
        let text = String::from_utf8(self.read(&path, "/bank")?)
            .map_err(|_| ToolError::invalid("/bank", "the bank is not UTF-8 text"))?;
        let bank =
            SoundBank::from_ron(&text).map_err(|e| ToolError::invalid("/bank", e.to_string()))?;
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let mut media = Vec::new();
        for name in bank.media() {
            let file = match folder {
                "" => format!("{name}.wav"),
                folder => format!("{folder}/{name}.wav"),
            };
            let wav = decode_wav(&self.read(&file, "/bank")?)
                .map_err(|e| ToolError::failed(format!("{file}: {e}")))?;
            media.push((name, wav));
        }
        let engine = self.engine()?;
        for (name, wav) in &media {
            engine
                .load_media(
                    name,
                    &wav.samples,
                    usize::from(wav.channels),
                    wav.sample_rate,
                )
                .map_err(|e| ToolError::failed(format!("{name}: {e}")))?;
        }
        engine
            .load_bank(&bank)
            .map_err(|e| ToolError::failed(e.to_string()))?;
        self.banks.push(path.clone());
        Ok(json!({
            "bank": path,
            "events": bank.events.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
            "media": media.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
        }))
    }

    fn list(&mut self) -> Result<Value, ToolError> {
        let banks = self.banks.clone();
        let engine = self.engine()?;
        let buses: Vec<Value> = engine
            .buses()
            .iter()
            .map(|b| {
                json!({
                    "id": b.id.0,
                    "name": engine.bus_name(b.id),
                    "parent": b.parent.map(|p| p.0),
                    "volume_db": b.volume_db,
                })
            })
            .collect();
        let voices: Vec<Value> = engine
            .voices()
            .iter()
            .map(|v| {
                json!({
                    "instance": v.instance.0,
                    "event": v.event,
                    "media": v.media,
                    "bus": engine.bus_name(v.bus),
                    "real": v.real,
                    "priority": format!("{:?}", v.priority),
                    "gain": v.gain,
                    "looping": v.looping,
                })
            })
            .collect();
        Ok(json!({
            "banks": banks,
            "events": engine.event_names(),
            "buses": buses,
            "voices": voices,
        }))
    }

    fn post(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let name = args.required_str("event")?.to_string();
        let mut params = Vec::new();
        if let Some(Value::Object(map)) = args.0.get("params") {
            for (key, value) in map {
                let Some(v) = value.as_f64().filter(|v| v.is_finite()) else {
                    return Err(ToolError::invalid(
                        format!("/params/{key}"),
                        "a parameter value is a finite number",
                    ));
                };
                params.push((ParamId::from_name(key), v as f32));
            }
        }
        let engine = self.engine()?;
        let id = SoundEventId::from_name(&name);
        if !engine.has_event(id) {
            return Err(ToolError::not_found(
                format!("event `{name}`"),
                "Load its bank with audio_load_bank, and call audio_list to see the events.",
            ));
        }
        match engine.try_post(id, None, &params, None) {
            Ok(instance) => {
                Ok(json!({ "event": name, "instance": instance.0, "played": !instance.is_none() }))
            }
            Err(e) => Ok(json!({ "event": name, "played": false, "reason": e.to_string() })),
        }
    }

    /// An instance argument that names a playing instance.
    fn playing(&mut self, args: Args<'_>) -> Result<Option<EventInstance>, ToolError> {
        let Some(id) = args.u64("instance") else {
            return Ok(None);
        };
        let instance = EventInstance(id);
        if instance.is_none() || !self.engine()?.is_playing(instance) {
            return Err(ToolError::not_found(
                format!("instance {id}"),
                "It has ended or never played. Call audio_list to see the voices playing.",
            ));
        }
        Ok(Some(instance))
    }

    fn stop(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let instance = self
            .playing(args)?
            .ok_or_else(|| ToolError::invalid("/instance", "expected an integer"))?;
        let fade_ms = fade(args, "fade_ms")?;
        self.engine()?.stop(instance, fade_ms);
        Ok(json!({ "instance": instance.0, "fade_ms": fade_ms, "stopping": true }))
    }

    fn set_param(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let param = args.required_str("param")?.to_string();
        let value = args
            .f64("value")
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .ok_or_else(|| ToolError::invalid("/value", "a parameter value is a finite number"))?;
        let interp_ms = fade(args, "interp_ms")?;
        let instance = self.playing(args)?;
        let engine = self.engine()?;
        let id = ParamId::from_name(&param);
        match instance {
            Some(instance) => engine.set_param(instance, id, value, interp_ms),
            None => engine.set_global_param_over(id, value, interp_ms),
        }
        Ok(json!({
            "param": param,
            "value": value,
            "interp_ms": interp_ms,
            "instance": instance.map(|i| i.0),
            "scope": if instance.is_some() { "instance" } else { "global" },
        }))
    }

    fn golden_compare(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let wav_path = args.required_str("wav")?;
        let golden_path = args.required_str("golden")?;
        let tolerance_db = args.f64("tolerance_db");
        let wav = self.read_wav(wav_path, "/wav")?;
        let golden = self.read_wav(golden_path, "/golden")?;
        fn pcm(w: &PcmWav) -> Pcm<'_> {
            Pcm {
                samples: &w.samples,
                channels: usize::from(w.channels),
                sample_rate: w.sample_rate,
            }
        }
        let diff = compare_pcm(pcm(&wav), pcm(&golden));
        let peak_db = diff.peak_error_db();
        let within = tolerance_db
            .map(|tol| diff.same_format && peak_db.is_none_or(|db| f64::from(db) <= tol));
        let format = |w: &PcmWav| {
            json!({
                "sample_rate": w.sample_rate,
                "channels": w.channels,
                "frames": w.samples.len() / usize::from(w.channels.max(1)),
            })
        };
        Ok(json!({
            "match": diff.identical,
            "within_tolerance": within,
            "same_format": diff.same_format,
            "wav": format(&wav),
            "golden": format(&golden),
            "frames_compared": diff.frames_compared,
            "differing_samples": diff.differing_samples,
            "first_difference_frame": diff.first_difference_frame,
            "first_difference_ms": diff.first_difference_frame.map(|f| {
                f as u64 * 1000 / u64::from(golden.sample_rate.max(1))
            }),
            "peak_db_error": peak_db,
            "rms_db_error": diff.rms_error_db(),
        }))
    }

    fn read_wav(&self, relative: &str, pointer: &str) -> Result<PcmWav, ToolError> {
        decode_wav(&self.read_limited(relative, pointer, Some(MAX_COMPARE_BYTES))?)
            .map_err(|e| ToolError::invalid(pointer, format!("{relative}: {e}")))
    }

    fn mix(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let ms = args.u64("ms").unwrap_or(100).min(60_000);
        let engine = self.engine()?;
        let frames = (ms * u64::from(engine.config().sample_rate) / 1000) as usize;
        let out = engine.mix(frames);
        // Take in what the render reported (voices that ended), so the stats and a following
        // audio_list or audio_stop see the mix as it now stands.
        engine.update();
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        Ok(json!({ "ms": ms, "frames": frames, "peak": peak, "stats": stats_json(engine) }))
    }

    fn stats(&mut self) -> Result<Value, ToolError> {
        Ok(stats_json(self.engine()?))
    }

    fn capture(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let ms = args.u64("ms").unwrap_or(1000);
        let engine = self.engine()?;
        let frames = (ms * u64::from(engine.config().sample_rate) / 1000) as usize;
        if frames > MAX_CAPTURE_FRAMES {
            return Err(ToolError::invalid("/ms", "a capture is at most 60 seconds"));
        }
        let captured = capture(engine, frames).map_err(|e| ToolError::failed(e.to_string()))?;
        let rms = if captured.samples.is_empty() {
            0.0
        } else {
            (captured.samples.iter().map(|s| s * s).sum::<f32>() / captured.samples.len() as f32)
                .sqrt()
        };
        self.captures += 1;
        let dir = self.root.join(AUDIO_CAPTURE_DIR);
        fs::create_dir_all(&dir).map_err(|e| ToolError::failed(e.to_string()))?;
        let name = format!("capture-{}-{}.wav", std::process::id(), self.captures);
        fs::write(dir.join(&name), &captured.wav).map_err(|e| ToolError::failed(e.to_string()))?;
        Ok(json!({
            "path": format!("{AUDIO_CAPTURE_DIR}/{name}"),
            "ms": ms,
            "frames": frames,
            "channels": captured.channels,
            "sample_rate": captured.sample_rate,
            "bytes": captured.wav.len(),
            "peak": captured.peak,
            "rms": rms,
        }))
    }
}

/// A millisecond argument that defaults to 0 and fits the engine's `u16` fades and ramps.
fn fade(args: Args<'_>, key: &str) -> Result<u16, ToolError> {
    let ms = args.u64(key).unwrap_or(0);
    u16::try_from(ms).map_err(|_| ToolError::invalid(format!("/{key}"), "at most 65535 ms"))
}

fn stats_json(engine: &AudioEngine) -> Value {
    let s = engine.stats();
    json!({
        "real_voices": s.real_voices,
        "virtual_voices": s.virtual_voices,
        "instances": s.instances,
        "max_real_voices": s.max_real_voices,
        "max_virtual_voices": s.max_virtual_voices,
        "frames_rendered": s.frames_rendered,
        "media_bytes": s.media_bytes,
        "posts_refused": s.posts_refused,
        "voices_stolen": s.voices_stolen,
        "voices_dropped": s.voices_dropped,
    })
}

impl AgentSurface for AudioSurface {
    fn namespace(&self) -> &'static str {
        "audio"
    }

    fn summary(&self) -> &'static str {
        "A headless audio engine: load the project's sound banks, post and stop events, set parameters, list buses and voices, read voice stats, record the mix to WAV and compare a recording against a golden WAV."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let none = json!({ "type": "object", "properties": {}, "additionalProperties": false });
        let ms = |default: u64| {
            json!({
                "type": "object",
                "properties": { "ms": { "type": "integer", "minimum": 1, "maximum": 60000, "default": default } },
                "additionalProperties": false
            })
        };
        vec![
            ToolDesc::new(
                "audio_load_bank",
                "Load a sound bank",
                "Loads a sound bank (RON) from the project into the headless engine, with the <media>.wav files its events play from the bank's folder.",
                Permission::WorldWrite,
            )
            .example("A sound bank", serde_json::json!({"bank": "content/sounds/bank.ron"}))
            .input(json!({
                "type": "object",
                "properties": { "bank": { "type": "string", "minLength": 1, "description": "Relative to the project root, such as `content/sounds/bank.ron`." } },
                "required": ["bank"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "audio_list",
                "List buses and voices",
                "Lists the loaded banks and events, the bus tree with volumes, and every voice playing or virtual, with its event, media, bus and priority.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"banks": {"type": "array"}, "buses": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "integer"}, "name": {"type": "string"}, "parent": {"type": ["null", "integer"]}, "volume_db": {"type": "number"}}}}, "events": {"type": "array"}, "voices": {"type": "array"}}, "required": ["banks", "buses", "events", "voices"]}))
            .input(none.clone()),
            ToolDesc::new(
                "audio_post",
                "Post an event",
                "Posts a loaded event in 2D, with optional parameter values. Says whether it played, or why its limits refused it.",
                Permission::WorldWrite,
            )
            .example("Play an event", serde_json::json!({"event": "ui_click"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "event": { "type": "string", "minLength": 1 },
                    "params": { "type": "object", "additionalProperties": { "type": "number" } }
                },
                "required": ["event"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "audio_stop",
                "Stop an instance",
                "Stops a playing event instance (from audio_post or audio_list), fading over fade_ms (0 stops at once). Call audio_mix to let the fade run.",
                Permission::WorldWrite,
            )
            .example("Stop with a short fade", serde_json::json!({"instance": 1, "fade_ms": 50}))
            .input(json!({
                "type": "object",
                "properties": {
                    "instance": { "type": "integer", "minimum": 1 },
                    "fade_ms": { "type": "integer", "minimum": 0, "maximum": 65535, "default": 0 }
                },
                "required": ["instance"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "audio_set_param",
                "Set a parameter",
                "Sets a parameter on one playing instance, or globally (read by every event and bus bound to it) when instance is left out, reaching value over interp_ms.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"instance": {}, "interp_ms": {"type": "integer"}, "param": {"type": "string"}, "scope": {"type": "string"}, "value": {"type": "number"}}, "required": ["instance", "interp_ms", "param", "scope", "value"]}))
            .example("A global parameter", serde_json::json!({"param": "height", "value": 30.0}))
            .example("Ramp an instance's parameter", serde_json::json!({"instance": 1, "param": "rpm", "value": 4000.0, "interp_ms": 200}))
            .input(json!({
                "type": "object",
                "properties": {
                    "param": { "type": "string", "minLength": 1 },
                    "value": { "type": "number" },
                    "instance": { "type": "integer", "minimum": 1, "description": "Leave out to set the global parameter." },
                    "interp_ms": { "type": "integer", "minimum": 0, "maximum": 65535, "default": 0 }
                },
                "required": ["param", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "audio_golden_compare",
                "Compare a WAV with its golden",
                "Compares two WAV files in the project sample by sample, such as an audio_capture recording against a checked-in golden. match is a bit-compare, meaningful on one platform; give tolerance_db (such as -60) to also accept a peak error at or below it. Returns the first differing frame and the peak and RMS errors in dB.",
                Permission::AssetRead,
            )
            .example("A capture against its golden", serde_json::json!({"wav": ".eucalyptus/captures/audio/capture-1-1.wav", "golden": "content/sounds/goldens/click.wav"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "wav": { "type": "string", "minLength": 1, "description": "Relative to the project root." },
                    "golden": { "type": "string", "minLength": 1, "description": "Relative to the project root." },
                    "tolerance_db": { "type": "number", "maximum": 0, "description": "Largest peak error accepted, in dB of full scale." }
                },
                "required": ["wav", "golden"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "audio_mix",
                "Advance the mix",
                "Renders some milliseconds of the mix and drops it, so voices advance and end. Returns the peak and the stats after.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"frames": {"type": "integer"}, "ms": {"type": "integer"}, "peak": {"type": "number"}, "stats": {"type": "object", "properties": {"frames_rendered": {"type": "integer"}, "instances": {"type": "integer"}, "max_real_voices": {"type": "integer"}, "max_virtual_voices": {"type": "integer"}, "media_bytes": {"type": "integer"}, "posts_refused": {"type": "integer"}, "real_voices": {"type": "integer"}, "virtual_voices": {"type": "integer"}, "voices_dropped": {"type": "integer"}, "voices_stolen": {"type": "integer"}}}}, "required": ["frames", "ms", "peak", "stats"]}))
            .input(ms(100)),
            ToolDesc::new(
                "audio_stats",
                "Read voice stats",
                "Real and virtual voices against their limits, instances, frames rendered, media memory, and refused, stolen and dropped voices.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"frames_rendered": {"type": "integer"}, "instances": {"type": "integer"}, "max_real_voices": {"type": "integer"}, "max_virtual_voices": {"type": "integer"}, "media_bytes": {"type": "integer"}, "posts_refused": {"type": "integer"}, "real_voices": {"type": "integer"}, "virtual_voices": {"type": "integer"}, "voices_dropped": {"type": "integer"}, "voices_stolen": {"type": "integer"}}, "required": ["frames_rendered", "instances", "max_real_voices", "max_virtual_voices", "media_bytes", "posts_refused", "real_voices", "virtual_voices", "voices_dropped", "voices_stolen"]}))
            .input(none),
            ToolDesc::new(
                "audio_capture",
                "Record the mix",
                "Renders the next milliseconds of the mix on the calling thread, off the real-time path, and writes it as 16-bit WAV under .eucalyptus/captures/audio/. Returns the file, the peak and the RMS level.",
                Permission::Capture,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bytes": {"type": "integer"}, "channels": {"type": "integer"}, "frames": {"type": "integer"}, "ms": {"type": "integer"}, "path": {"type": "string"}, "peak": {"type": "number"}, "rms": {"type": "number"}, "sample_rate": {"type": "integer"}}, "required": ["bytes", "channels", "frames", "ms", "path", "peak", "rms", "sample_rate"]}))
            .input(ms(1000)),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "audio_load_bank" => self.load_bank(args),
            "audio_list" => self.list(),
            "audio_post" => self.post(args),
            "audio_stop" => self.stop(args),
            "audio_set_param" => self.set_param(args),
            "audio_golden_compare" => self.golden_compare(args),
            "audio_mix" => self.mix(args),
            "audio_stats" => self.stats(),
            "audio_capture" => self.capture(args),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
        .map(ToolOutput::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    const BANK: &str = r#"(
        version: 1,
        name: "ui",
        events: [
            (name: "click", root: Sample(media: "tick", volume_db: 0.0, pitch_semitones: 0.0, looping: true), bus: "ui"),
            (name: "hum", root: Sample(media: "tick", volume_db: 0.0, pitch_semitones: 0.0, looping: true), bus: "ui",
             bindings: [(param: "gain", target: VolumeDb, curve: [(0.0, 0.0), (1.0, -60.0)])]),
        ],
    )"#;

    fn wav() -> Vec<u8> {
        let samples: Vec<f32> = (0..4800).map(|i| 0.5 * (i as f32 * 0.06).sin()).collect();
        crate::encode_wav16(&samples, 1, 48_000)
    }

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("euc_audio_mcp_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("content/sounds")).unwrap();
        fs::write(root.join("content/sounds/bank.ron"), BANK).unwrap();
        fs::write(root.join("content/sounds/tick.wav"), wav()).unwrap();
        root
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn load_post_list_and_capture() {
        let root = project("flow");
        let mut reg = Registry::new(Grants::all());
        reg.register(AudioSurface::new(&root)).unwrap();
        let loaded = call(
            &mut reg,
            "audio_load_bank",
            json!({ "bank": "content/sounds/bank.ron" }),
        )
        .unwrap();
        assert_eq!(loaded["events"], json!(["click", "hum"]));
        assert_eq!(loaded["media"], json!(["tick"]));
        let posted = call(&mut reg, "audio_post", json!({ "event": "click" })).unwrap();
        assert_eq!(posted["played"], true, "{posted}");
        call(&mut reg, "audio_mix", json!({ "ms": 20 })).unwrap();
        let list = call(&mut reg, "audio_list", json!({})).unwrap();
        let voices = list["voices"].as_array().unwrap();
        assert_eq!(voices.len(), 1, "{list}");
        assert_eq!(voices[0]["event"], "click");
        assert_eq!(voices[0]["bus"], "ui");
        assert!(list["buses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"] == "master"));
        let stats = call(&mut reg, "audio_stats", json!({})).unwrap();
        assert_eq!(stats["real_voices"], 1);
        let shot = call(&mut reg, "audio_capture", json!({ "ms": 50 })).unwrap();
        assert!(shot["peak"].as_f64().unwrap() > 0.1, "{shot}");
        let file = root.join(shot["path"].as_str().unwrap());
        let PcmWav {
            sample_rate,
            channels,
            samples,
        } = decode_wav(&fs::read(file).unwrap()).unwrap();
        assert_eq!(
            (sample_rate, usize::from(channels)),
            (48_000, shot["channels"].as_u64().unwrap() as usize)
        );
        assert_eq!(samples.len(), 2400 * usize::from(channels));
        assert!(call(&mut reg, "audio_post", json!({ "event": "nope" })).is_err());
        assert!(call(
            &mut reg,
            "audio_load_bank",
            json!({ "bank": "../bank.ron" })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn readers_cannot_post_or_capture() {
        let root = project("grants");
        let mut reg = Registry::new(Grants::only([Permission::WorldRead]));
        reg.register(AudioSurface::new(&root)).unwrap();
        assert!(call(&mut reg, "audio_stats", json!({})).is_ok());
        for tool in [
            "audio_load_bank",
            "audio_post",
            "audio_stop",
            "audio_set_param",
            "audio_mix",
            "audio_capture",
            "audio_golden_compare",
        ] {
            let args = match tool {
                "audio_load_bank" => json!({ "bank": "content/sounds/bank.ron" }),
                "audio_post" => json!({ "event": "click" }),
                "audio_stop" => json!({ "instance": 1 }),
                "audio_set_param" => json!({ "param": "gain", "value": 1.0 }),
                "audio_golden_compare" => {
                    json!({ "wav": "content/sounds/tick.wav", "golden": "content/sounds/tick.wav" })
                }
                _ => json!({}),
            };
            let err = call(&mut reg, tool, args).unwrap_err();
            assert_eq!(err.code(), "permission_denied", "{tool}: {err:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    fn peak(reg: &mut Registry, ms: u64) -> f64 {
        call(reg, "audio_mix", json!({ "ms": ms })).unwrap()["peak"]
            .as_f64()
            .unwrap()
    }

    #[test]
    fn stop_and_set_param() {
        let root = project("params");
        let mut reg = Registry::new(Grants::all());
        reg.register(AudioSurface::new(&root)).unwrap();
        call(
            &mut reg,
            "audio_load_bank",
            json!({ "bank": "content/sounds/bank.ron" }),
        )
        .unwrap();
        let hum = call(&mut reg, "audio_post", json!({ "event": "hum" })).unwrap();
        let hum = hum["instance"].as_u64().unwrap();
        let loud = peak(&mut reg, 40);
        assert!(loud > 0.1, "{loud}");

        // An instance parameter bound to volume: -60 dB at once.
        let set = call(
            &mut reg,
            "audio_set_param",
            json!({ "instance": hum, "param": "gain", "value": 1.0 }),
        )
        .unwrap();
        assert_eq!(set["scope"], "instance");
        peak(&mut reg, 20);
        let quiet = peak(&mut reg, 40);
        assert!(quiet < loud * 0.01, "{quiet} against {loud}");

        // Back to 0 over 100 ms: halfway there is louder than quiet, below loud.
        call(
            &mut reg,
            "audio_set_param",
            json!({ "instance": hum, "param": "gain", "value": 0.0, "interp_ms": 200 }),
        )
        .unwrap();
        peak(&mut reg, 300);
        assert!(peak(&mut reg, 40) > loud * 0.9);

        // A global parameter reaches an instance that has not set its own.
        let click = call(&mut reg, "audio_post", json!({ "event": "hum" })).unwrap();
        let click = click["instance"].as_u64().unwrap();
        call(&mut reg, "audio_stop", json!({ "instance": hum })).unwrap();
        peak(&mut reg, 20);
        let one = peak(&mut reg, 40);
        let set = call(
            &mut reg,
            "audio_set_param",
            json!({ "param": "gain", "value": 1.0 }),
        )
        .unwrap();
        assert_eq!(set["scope"], "global");
        peak(&mut reg, 20);
        assert!(peak(&mut reg, 40) < one * 0.01);

        // Stopping with a fade ends the instance once the fade has run.
        let stopped = call(
            &mut reg,
            "audio_stop",
            json!({ "instance": click, "fade_ms": 30 }),
        )
        .unwrap();
        assert_eq!(stopped["stopping"], true);
        peak(&mut reg, 100);
        let list = call(&mut reg, "audio_list", json!({})).unwrap();
        assert_eq!(list["voices"], json!([]), "{list}");

        // An ended instance, a value out of range and an unknown instance are refused.
        for args in [
            json!({ "instance": click }),
            json!({ "instance": 999 }),
            json!({ "instance": hum, "fade_ms": 70000 }),
        ] {
            assert!(
                call(&mut reg, "audio_stop", args.clone()).is_err(),
                "{args}"
            );
        }
        assert!(call(
            &mut reg,
            "audio_set_param",
            json!({ "instance": click, "param": "gain", "value": 0.5 })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn golden_compare_matches_a_capture() {
        let root = project("golden");
        let mut reg = Registry::new(Grants::all());
        reg.register(AudioSurface::new(&root)).unwrap();
        call(
            &mut reg,
            "audio_load_bank",
            json!({ "bank": "content/sounds/bank.ron" }),
        )
        .unwrap();
        call(&mut reg, "audio_post", json!({ "event": "click" })).unwrap();
        let shot = call(&mut reg, "audio_capture", json!({ "ms": 50 })).unwrap();
        let path = shot["path"].as_str().unwrap().to_string();

        // The golden: the same capture, checked in beside the bank.
        let golden = "content/sounds/click_golden.wav";
        fs::copy(root.join(&path), root.join(golden)).unwrap();
        let same = call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": path, "golden": golden }),
        )
        .unwrap();
        assert_eq!(same["match"], true, "{same}");
        assert_eq!(same["peak_db_error"], Value::Null);
        assert_eq!(same["within_tolerance"], Value::Null);

        // A golden 1/64 of full scale off in one sample: no match, -36 dB peak error.
        let mut wav = decode_wav(&fs::read(root.join(golden)).unwrap()).unwrap();
        let at = 100 * usize::from(wav.channels);
        wav.samples[at] += 512.0 / 32767.0;
        let changed = "content/sounds/click_changed.wav";
        fs::write(
            root.join(changed),
            crate::encode_wav16(&wav.samples, usize::from(wav.channels), wav.sample_rate),
        )
        .unwrap();
        let diff = call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": path, "golden": changed, "tolerance_db": -30.0 }),
        )
        .unwrap();
        assert_eq!(diff["match"], false, "{diff}");
        assert_eq!(diff["same_format"], true);
        assert_eq!(diff["differing_samples"], 1);
        assert_eq!(diff["first_difference_frame"], 100);
        assert_eq!(diff["first_difference_ms"], 2);
        let db = diff["peak_db_error"].as_f64().unwrap();
        assert!((db + 36.1).abs() < 0.2, "{db}");
        assert_eq!(diff["within_tolerance"], true);
        let strict = call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": path, "golden": changed, "tolerance_db": -60.0 }),
        )
        .unwrap();
        assert_eq!(strict["within_tolerance"], false);

        // A different length never matches, and nothing outside the project is read.
        let other = call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": "content/sounds/tick.wav", "golden": golden, "tolerance_db": 0.0 }),
        )
        .unwrap();
        assert_eq!(
            (
                &other["match"],
                &other["same_format"],
                &other["within_tolerance"]
            ),
            (&json!(false), &json!(false), &json!(false))
        );
        assert!(call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": "../x.wav", "golden": golden })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "audio_golden_compare",
            json!({ "wav": "content/sounds/bank.ron", "golden": golden })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
