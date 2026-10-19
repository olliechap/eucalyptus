//! Music, sound effects and cries: the disassembly's sound scripts (`audio/music`,
//! `audio/sfx`) turned into `euc_audio` chip songs, with the wave tables and drum kits they
//! play, each species' cry, and the song each map plays.
//!
//! Everything is read from the source's tables: the song and effect constants
//! (`constants/music_constants.asm`), the headers that give each its channels
//! (`audio/headers`), the macro commands of `macros/scripts/audio.asm`, the wave tables, the
//! noise instruments the drums play, `data/pokemon/cries.asm` and `data/maps/songs.asm`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use euc_audio::{ChipChannel, ChipEvent, ChipSong, ChipTrack, TEMPO_ONE_FRAME};

use super::asm::{consts, label_bodies, number, parse, Line};
use super::{Out, Report, Source};
use crate::pack::{paths, MapIndex, MusicIndex};

/// The noise instruments a song's drums can play.
const DRUMS: u32 = 19;

/// One assembly file of sound scripts.
struct File {
    lines: Vec<Line>,
}

/// Every sound script file, and where each label is.
struct Scripts {
    files: Vec<File>,
    /// Global label to file.
    owner: HashMap<String, usize>,
}

impl Scripts {
    fn read(src: &Source) -> Self {
        let mut files = Vec::new();
        let mut owner = HashMap::new();
        let mut paths: Vec<PathBuf> = src.asm_files("audio/music");
        paths.extend(src.asm_files("audio/sfx"));
        for path in paths {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let lines = parse(&text);
            for l in &lines {
                if let Some(label) = &l.label {
                    owner.insert(label.clone(), files.len());
                }
            }
            files.push(File { lines });
        }
        Self { files, owner }
    }
}

/// The channel a script's channel number (1-8) plays on.
fn channel_of(n: i64) -> ChipChannel {
    match (n - 1).rem_euclid(4) {
        0 => ChipChannel::Pulse1,
        1 => ChipChannel::Pulse2,
        2 => ChipChannel::Wave,
        _ => ChipChannel::Noise,
    }
}

fn pitch_of(name: &str) -> Option<u8> {
    const NAMES: [&str; 12] = [
        "C_", "C#", "D_", "D#", "E_", "F_", "F#", "G_", "G#", "A_", "A#", "B_",
    ];
    NAMES.iter().position(|n| *n == name).map(|p| p as u8)
}

/// The files a set of labels needs, compiled into one program, and the event index of every
/// label in it (`Global` and `Global.local`).
struct Program {
    events: Vec<ChipEvent>,
    labels: HashMap<String, u32>,
}

/// Compiles the files holding `entry` labels, and any file their jumps lead into.
fn compile(scripts: &Scripts, entry: &[String], warnings: &mut Vec<String>) -> Program {
    let mut order: Vec<usize> = Vec::new();
    let mut queue: Vec<String> = entry.to_vec();
    let mut seen_files = HashSet::new();
    while let Some(label) = queue.pop() {
        let global = label.split('.').next().unwrap_or("").to_string();
        let Some(&file) = scripts.owner.get(&global) else {
            continue;
        };
        if !seen_files.insert(file) {
            continue;
        }
        order.push(file);
        for l in &scripts.files[file].lines {
            if matches!(l.op.as_str(), "sound_loop" | "sound_call") {
                let target = l.args.last().cloned().unwrap_or_default();
                if !target.starts_with('.') {
                    queue.push(target);
                }
            }
        }
    }
    // First pass: where each label lands.
    let mut labels = HashMap::new();
    let mut count = 0u32;
    for &file in &order {
        let mut global = String::new();
        for l in &scripts.files[file].lines {
            if let Some(label) = &l.label {
                global = label.clone();
                labels.insert(global.clone(), count);
            }
            if let Some(local) = &l.local {
                labels.insert(format!("{global}{local}"), count);
            }
            if emits(&l.op) {
                count += 1;
            }
        }
    }
    let mut events = Vec::new();
    for &file in &order {
        let mut global = String::new();
        for l in &scripts.files[file].lines {
            if let Some(label) = &l.label {
                global = label.clone();
            }
            if !emits(&l.op) {
                if !l.op.is_empty() && !matches!(l.op.as_str(), "execute_music") {
                    warnings.push(format!("sound script {global}: `{}` is not read", l.op));
                }
                continue;
            }
            let target = |arg: &str| -> u32 {
                let key = if arg.starts_with('.') {
                    format!("{global}{arg}")
                } else {
                    arg.to_string()
                };
                labels.get(&key).copied().unwrap_or(0)
            };
            let n = |i: usize| number(l.arg(i)).unwrap_or(0);
            let event = match l.op.as_str() {
                "tempo" => ChipEvent::Tempo(n(0).clamp(0, 0xffff) as u16),
                "volume" => ChipEvent::Volume {
                    left: n(0) as u8,
                    right: n(1) as u8,
                },
                "duty_cycle" => ChipEvent::Duty(n(0) as u8),
                "duty_cycle_pattern" => {
                    ChipEvent::DutyPattern([n(0) as u8, n(1) as u8, n(2) as u8, n(3) as u8])
                }
                "note_type" if l.args.len() == 1 => ChipEvent::Speed(n(0) as u8),
                "note_type" => ChipEvent::NoteType {
                    speed: n(0) as u8,
                    volume: n(1) as u8,
                    fade: n(2) as i8,
                },
                "drum_speed" => ChipEvent::Speed(n(0) as u8),
                "octave" => ChipEvent::Octave(n(0) as u8),
                "note" => match pitch_of(l.arg(0)) {
                    Some(pitch) => ChipEvent::Note {
                        pitch,
                        length: n(1) as u8,
                    },
                    None => {
                        warnings.push(format!("sound script {global}: note {}", l.arg(0)));
                        ChipEvent::Rest { length: n(1) as u8 }
                    }
                },
                "rest" => ChipEvent::Rest { length: n(0) as u8 },
                "drum_note" | "drum_note_short" => ChipEvent::DrumNote {
                    drum: (n(0) - 1).max(0) as u8,
                    length: n(1) as u8,
                },
                "vibrato" => ChipEvent::Vibrato {
                    delay: n(0) as u8,
                    depth: n(1) as u8,
                    rate: n(2) as u8,
                },
                "pitch_slide" => ChipEvent::PitchSlide {
                    length: n(0).clamp(1, 256) as u16,
                    octave: n(1) as u8,
                    pitch: pitch_of(l.arg(2)).unwrap_or(0),
                },
                "toggle_perfect_pitch" => ChipEvent::TogglePerfectPitch,
                "stereo_panning" => ChipEvent::Panning {
                    left: n(0) as u8,
                    right: n(1) as u8,
                },
                "pitch_sweep" => ChipEvent::Sweep {
                    period: n(0) as u8 & 7,
                    // The sign is kept apart from the size: 8 is "down by nothing".
                    shift: if n(1) >= 8 {
                        -(n(1) as i8 - 8)
                    } else {
                        n(1) as i8
                    },
                },
                "square_note" => ChipEvent::SquareNote {
                    length: n(0) as u8 + 1,
                    volume: n(1) as u8,
                    fade: n(2) as i8,
                    frequency: n(3) as u16,
                },
                "noise_note" => ChipEvent::NoiseNote {
                    length: n(0) as u8 + 1,
                    volume: n(1) as u8,
                    fade: n(2) as i8,
                    poly: n(3) as u8,
                },
                "sound_loop" => ChipEvent::Loop {
                    count: n(0) as u8,
                    target: target(l.arg(1)),
                },
                "sound_call" => ChipEvent::Call(target(l.arg(0))),
                _ => ChipEvent::Ret,
            };
            events.push(event);
        }
    }
    Program { events, labels }
}

/// Whether a line becomes an event.
fn emits(op: &str) -> bool {
    matches!(
        op,
        "tempo"
            | "volume"
            | "duty_cycle"
            | "duty_cycle_pattern"
            | "note_type"
            | "drum_speed"
            | "octave"
            | "note"
            | "rest"
            | "drum_note"
            | "drum_note_short"
            | "vibrato"
            | "pitch_slide"
            | "toggle_perfect_pitch"
            | "stereo_panning"
            | "pitch_sweep"
            | "square_note"
            | "noise_note"
            | "sound_loop"
            | "sound_call"
            | "sound_ret"
    )
}

/// A header: its bank (the header file's number) and channels.
struct Header {
    bank: u32,
    channels: Vec<(i64, String)>,
}

fn headers(src: &Source) -> Result<HashMap<String, Header>, String> {
    let mut out = HashMap::new();
    for file in src.asm_files("audio/headers") {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let bank = stem
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(1);
        let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        for (label, body) in label_bodies(&parse(&text)) {
            let channels: Vec<(i64, String)> = body
                .iter()
                .filter(|l| l.op == "channel")
                .map(|l| (number(l.arg(0)).unwrap_or(1), l.arg(1).to_string()))
                .collect();
            if !channels.is_empty() {
                out.insert(label, Header { bank, channels });
            }
        }
    }
    Ok(out)
}

/// The wave tables per bank: the table's nine pointers resolved, with the fifth wave (which
/// the original reads from other data) from the notes beside it for that bank.
fn waves(src: &Source) -> Result<BTreeMap<u32, Vec<[u8; 32]>>, String> {
    let text = src.read("audio/wave_samples.asm")?;
    let mut tables: HashMap<String, [u8; 32]> = HashMap::new();
    let mut pointers: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut fifth: BTreeMap<u32, [u8; 32]> = BTreeMap::new();
    let mut bank_note: Option<u32> = None;
    let nibbles = |args: &str| -> Option<[u8; 32]> {
        let v: Vec<u8> = args
            .split(',')
            .filter_map(|a| number(a).map(|n| n as u8 & 15))
            .collect();
        v.try_into().ok()
    };
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(comment) = line.strip_prefix(';') {
            let comment = comment.trim();
            if let Some(rest) = comment.strip_prefix("in audio ") {
                bank_note = rest
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse()
                    .ok();
            } else if let (Some(bank), Some(args)) = (bank_note, comment.strip_prefix("dn")) {
                if let Some(t) = nibbles(args) {
                    fifth.insert(bank, t);
                }
                bank_note = None;
            }
            continue;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        if let Some(label) = code.strip_prefix('.') {
            current = Some(format!(".{}", label.trim_end_matches(':')));
        } else if let Some(target) = code.strip_prefix("dw") {
            pointers.push(target.trim().to_string());
        } else if let Some(args) = code.strip_prefix("dn") {
            if let (Some(name), Some(t)) = (current.take(), nibbles(args)) {
                tables.insert(name, t);
            }
        }
    }
    let mut out = BTreeMap::new();
    for bank in 1..=3 {
        let list = pointers
            .iter()
            .map(|p| match tables.get(p) {
                Some(t) => *t,
                None => fifth.get(&bank).copied().unwrap_or([8; 32]),
            })
            .collect();
        out.insert(bank, list);
    }
    Ok(out)
}

/// A song from a header: one program, a track per channel.
fn song(
    name: &str,
    header: &Header,
    scripts: &Scripts,
    warnings: &mut Vec<String>,
) -> Option<ChipSong> {
    let entry: Vec<String> = header.channels.iter().map(|(_, l)| l.clone()).collect();
    let program = compile(scripts, &entry, warnings);
    let mut song = ChipSong::new(name);
    for (n, label) in &header.channels {
        let Some(&start) = program.labels.get(label) else {
            warnings.push(format!("sound {name}: no script {label}"));
            continue;
        };
        song.tracks.push(ChipTrack {
            channel: channel_of(*n),
            start,
            tempo: None,
        });
    }
    song.events = program.events;
    if song.tracks.is_empty() || song.events.is_empty() {
        return None;
    }
    // The original plays channels in their order.
    song.tracks.sort_by_key(|t| t.channel);
    Some(song)
}

/// Writes the music, sound effects, cries and the music index.
pub(super) fn import(src: &Source, w: &mut Out, report: &mut Report) -> Result<(), String> {
    let scripts = Scripts::read(src);
    let headers = headers(src)?;
    let waves = waves(src)?;
    // Constant to header label, in constant order.
    let constants: Vec<(String, String)> = src
        .lines("constants/music_constants.asm")?
        .into_iter()
        .filter(|l| l.op == "music_const")
        .map(|l| (l.arg(0).to_string(), l.arg(1).to_string()))
        .collect();
    let mut warnings = Vec::new();
    // Drum kits per bank: the noise instruments' programs.
    let mut kits: BTreeMap<u32, Vec<Vec<ChipEvent>>> = BTreeMap::new();
    for bank in 1..=3u32 {
        let mut kit = Vec::new();
        for i in 1..=DRUMS {
            let label = format!("SFX_Noise_Instrument{i:02}_{bank}");
            let drum = headers
                .get(&label)
                .and_then(|h| song(&label, h, &scripts, &mut warnings))
                .map(|s| {
                    let start = s.tracks[0].start as usize;
                    let mut body: Vec<ChipEvent> = Vec::new();
                    for e in &s.events[start..] {
                        body.push(e.clone());
                        if *e == ChipEvent::Ret {
                            break;
                        }
                    }
                    body
                })
                .unwrap_or_else(|| vec![ChipEvent::Ret]);
            kit.push(drum);
        }
        kits.insert(bank, kit);
    }
    let mut index = MusicIndex::default();
    let mut written: HashMap<String, ChipSong> = HashMap::new();
    for (constant, label) in &constants {
        let (folder, name) = if let Some(n) = constant.strip_prefix("MUSIC_") {
            ("music", n.to_lowercase())
        } else if let Some(n) = constant.strip_prefix("SFX_") {
            ("sfx", n.to_lowercase())
        } else {
            continue;
        };
        if written.contains_key(&format!("{folder}/{name}")) {
            continue;
        }
        let Some(header) = headers.get(label) else {
            warnings.push(format!("sound {constant}: no header {label}"));
            continue;
        };
        let Some(mut s) = song(&name, header, &scripts, &mut warnings) else {
            warnings.push(format!("sound {constant}: nothing to play"));
            continue;
        };
        s.waves = waves.get(&header.bank).cloned().unwrap_or_default();
        if s.events
            .iter()
            .any(|e| matches!(e, ChipEvent::DrumNote { .. }))
        {
            s.drums = kits.get(&header.bank).cloned().unwrap_or_default();
        }
        if folder == "sfx" {
            // Sound effects keep their own time: a frame per unit, whatever the music does.
            for t in &mut s.tracks {
                t.tempo = Some(TEMPO_ONE_FRAME);
            }
            index.sfx.push(name.clone());
            w.ron(&paths::sfx(&name), &s)?;
        } else {
            index.songs.push(name.clone());
            w.ron(&paths::music(&name), &s)?;
        }
        written.insert(format!("{folder}/{name}"), s);
    }
    // Each species' cry: a base cry played higher or lower, faster or slower.
    let species: Vec<(String, i64)> = consts(&src.lines("constants/pokemon_constants.asm")?)
        .into_iter()
        .filter(|(n, v)| n != "NO_MON" && *v >= 1)
        .collect();
    let cries: Vec<Line> = src
        .lines("data/pokemon/cries.asm")?
        .into_iter()
        .filter(|l| l.op == "mon_cry")
        .collect();
    for (id, value) in &species {
        let Some(line) = cries.get((*value - 1) as usize) else {
            continue;
        };
        let base = line.arg(0).trim_start_matches("SFX_").to_lowercase();
        let Some(mut s) = written.get(&format!("sfx/{base}")).cloned() else {
            warnings.push(format!("cry for {id}: no {base}"));
            continue;
        };
        let pitch = number(line.arg(1)).unwrap_or(0) as u16 & 0xff;
        let length = number(line.arg(2)).unwrap_or(0x80) as u16 & 0xff;
        s.name = format!("cry_{}", id.to_lowercase());
        s.freq_offset = pitch;
        for t in &mut s.tracks {
            // The length tweak slows or speeds the tone channels; the noise keeps time.
            if t.channel != ChipChannel::Noise {
                t.tempo = Some(0x80 + length);
            }
        }
        w.ron(&paths::cry(id), &s)?;
        index.cries.push(id.clone());
    }
    // Each map's song, by map in list order.
    let map_index: MapIndex = {
        let text = fs::read_to_string(w.root.join(paths::MAP_INDEX))
            .map_err(|e| format!("{}: {e}", paths::MAP_INDEX))?;
        ron::from_str(&text).map_err(|e| format!("{}: {e}", paths::MAP_INDEX))?
    };
    let songs: Vec<Line> = src
        .lines("data/maps/songs.asm")?
        .into_iter()
        .filter(|l| l.op == "db" && l.arg(0).starts_with("MUSIC_"))
        .collect();
    for (id, line) in map_index.order.iter().zip(&songs) {
        let song = line.arg(0).trim_start_matches("MUSIC_").to_lowercase();
        if let Some(name) = map_index.names.get(id) {
            if written.contains_key(&format!("music/{song}")) {
                index.maps.insert(name.clone(), song);
            }
        }
    }
    w.ron(paths::MUSIC_INDEX, &index)?;
    warnings.sort();
    warnings.dedup();
    report.warnings.extend(warnings);
    report.sounds = index.songs.len() + index.sfx.len() + index.cries.len();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scripts(text: &str) -> Scripts {
        let lines = parse(text);
        let mut owner = HashMap::new();
        for l in &lines {
            if let Some(label) = &l.label {
                owner.insert(label.clone(), 0);
            }
        }
        Scripts {
            files: vec![File { lines }],
            owner,
        }
    }

    #[test]
    fn macros_become_events_with_jumps_resolved() {
        let s = scripts(
            "Song_Ch1::\n\ttempo 144\n\tnote_type 12, 10, -3\n.loop:\n\toctave 4\n\tnote C#, 2\n\
             \tsound_call Sub\n\tsound_loop 0, .loop\nSub:\n\trest 3\n\tpitch_sweep 5, -2\n\
             \tsquare_note 4, 15, 3, 1816\n\tsound_ret\n",
        );
        let mut warnings = Vec::new();
        let p = compile(&s, &["Song_Ch1".into()], &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(p.labels["Song_Ch1.loop"], 2);
        assert_eq!(
            p.events,
            vec![
                ChipEvent::Tempo(144),
                ChipEvent::NoteType {
                    speed: 12,
                    volume: 10,
                    fade: -3
                },
                ChipEvent::Octave(4),
                ChipEvent::Note {
                    pitch: 1,
                    length: 2
                },
                ChipEvent::Call(6),
                ChipEvent::Loop {
                    count: 0,
                    target: 2
                },
                ChipEvent::Rest { length: 3 },
                ChipEvent::Sweep {
                    period: 5,
                    shift: -2
                },
                ChipEvent::SquareNote {
                    length: 5,
                    volume: 15,
                    fade: 3,
                    frequency: 1816
                },
                ChipEvent::Ret,
            ]
        );
    }

    #[test]
    fn channel_numbers_map_to_the_chip() {
        assert_eq!(channel_of(1), ChipChannel::Pulse1);
        assert_eq!(channel_of(3), ChipChannel::Wave);
        assert_eq!(channel_of(5), ChipChannel::Pulse1);
        assert_eq!(channel_of(8), ChipChannel::Noise);
        assert_eq!(pitch_of("A#"), Some(10));
    }
}
