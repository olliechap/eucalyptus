//! `audio_*`: a headless audio engine agents load banks into, post events on, read and record.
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
    capture, AudioConfig, AudioEngine, ParamId, SoundBank, SoundEventId, MAX_CAPTURE_FRAMES,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::decode_wav;
use serde_json::{json, Value};

/// Where captures go, relative to the project root.
pub const AUDIO_CAPTURE_DIR: &str = ".eucalyptus/captures/audio";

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

    fn mix(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let ms = args.u64("ms").unwrap_or(100).min(60_000);
        let engine = self.engine()?;
        let frames = (ms * u64::from(engine.config().sample_rate) / 1000) as usize;
        let out = engine.mix(frames);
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
        "A headless audio engine: load the project's sound banks, post events, list buses and voices, read voice stats, and record the mix to WAV."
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
                "audio_mix",
                "Advance the mix",
                "Renders some milliseconds of the mix and drops it, so voices advance and end. Returns the peak and the stats after.",
                Permission::WorldWrite,
            )
            .input(ms(100)),
            ToolDesc::new(
                "audio_stats",
                "Read voice stats",
                "Real and virtual voices against their limits, instances, frames rendered, media memory, and refused, stolen and dropped voices.",
                Permission::WorldRead,
            )
            .input(none),
            ToolDesc::new(
                "audio_capture",
                "Record the mix",
                "Renders the next milliseconds of the mix on the calling thread, off the real-time path, and writes it as 16-bit WAV under .eucalyptus/captures/audio/. Returns the file, the peak and the RMS level.",
                Permission::Capture,
            )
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
    use euc_asset_pipeline::{decode_wav, PcmWav};

    const BANK: &str = r#"(
        version: 1,
        name: "ui",
        events: [(name: "click", root: Sample(media: "tick", volume_db: 0.0, pitch_semitones: 0.0, looping: true), bus: "ui")],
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
        assert_eq!(loaded["events"], json!(["click"]));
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
            "audio_mix",
            "audio_capture",
        ] {
            let args = match tool {
                "audio_load_bank" => json!({ "bank": "content/sounds/bank.ron" }),
                "audio_post" => json!({ "event": "click" }),
                _ => json!({}),
            };
            assert!(call(&mut reg, tool, args).is_err(), "{tool}");
        }
        let _ = fs::remove_dir_all(&root);
    }
}
