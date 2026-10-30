//! The cooked sprite sheet format, `MSPR` (APIPE-17): [`SpriteSheetIr`] and its clips. The
//! sprite sheet importer (`euc_asset_pipeline`) writes it, and the renderer's `SpriteSheet` and
//! any simulation code that plays clips read it.

use crate::wire::{Reader, Writer};
use crate::FormatError;

/// A sprite sheet the engine owns: frames of one size on a grid, `directions` rows per clip,
/// clips stacked down the texture (REND-22's layout).
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheetIr {
    /// sRGB RGBA8, straight alpha, `texture_size` texels.
    pub rgba: Vec<u8>,
    pub texture_size: [u32; 2],
    pub frame: [u32; 2],
    /// 1, 2, 4, 8 or 16.
    pub directions: u32,
    /// REND-22's `DirectionOrder` fields: row 0's angle (radians from +x toward +y) and whether
    /// rows turn clockwise on screen.
    pub first: f32,
    pub clockwise: bool,
    pub anchor: [i32; 2],
    pub clips: Vec<ClipIr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipIr {
    pub name: String,
    /// Milliseconds each frame shows.
    pub durations_ms: Vec<u32>,
    pub mode: ClipMode,
    /// How many times it plays; `None` loops forever.
    pub repeat: Option<u32>,
    pub events: Vec<ClipEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipMode {
    Forward,
    Reverse,
    PingPong,
    PingPongReverse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipEvent {
    pub name: String,
    /// The frame (within the clip) the event lands on.
    pub frame: u32,
}

impl ClipIr {
    /// The frames in play order over one period of the loop, and how many steps the whole
    /// clip plays (`None` forever).
    fn steps(&self) -> (Vec<u32>, Option<u64>) {
        let n = self.durations_ms.len() as u32;
        if n == 0 {
            return (Vec::new(), Some(0));
        }
        let up: Vec<u32> = (0..n).collect();
        let down: Vec<u32> = (0..n).rev().collect();
        // A ping-pong turns without showing its end frames twice.
        let bounce = |a: &[u32], b: &[u32]| -> Vec<u32> {
            let mut out = a.to_vec();
            if n > 1 {
                out.extend_from_slice(&b[1..b.len() - 1]);
            }
            out
        };
        let period = match self.mode {
            ClipMode::Forward => up,
            ClipMode::Reverse => down,
            ClipMode::PingPong => bounce(&up, &down),
            ClipMode::PingPongReverse => bounce(&down, &up),
        };
        let total = self.repeat.map(|r| {
            let r = u64::from(r.max(1));
            match self.mode {
                ClipMode::Forward | ClipMode::Reverse => r.saturating_mul(u64::from(n)),
                ClipMode::PingPong | ClipMode::PingPongReverse => {
                    u64::from(n).saturating_add((r - 1).saturating_mul(u64::from(n - 1)))
                }
            }
        });
        (period, total)
    }

    fn duration(&self, frame: u32) -> u64 {
        u64::from(self.durations_ms.get(frame as usize).copied().unwrap_or(0))
    }

    /// The frame shown `elapsed_ms` after the clip starts. Integer arithmetic only. A clip
    /// that has finished its repeats holds its last frame.
    pub fn frame_at(&self, elapsed_ms: u64) -> u32 {
        let (period, total) = self.steps();
        let Some(&first) = period.first() else {
            return 0;
        };
        let cycle: u64 = period.iter().map(|&f| self.duration(f)).sum();
        if let Some(total) = total {
            let whole = total / period.len() as u64;
            let rest = (total % period.len() as u64) as usize;
            // Saturating: a clip this long never ends in practice.
            let length = whole.saturating_mul(cycle).saturating_add(
                period[..rest]
                    .iter()
                    .map(|&f| self.duration(f))
                    .sum::<u64>(),
            );
            if elapsed_ms >= length {
                let last = (total.max(1) - 1) % period.len() as u64;
                return period[last as usize];
            }
        }
        if cycle == 0 {
            return first;
        }
        let mut t = elapsed_ms % cycle;
        for &frame in &period {
            let d = self.duration(frame);
            if t < d {
                return frame;
            }
            t -= d;
        }
        first
    }

    /// Events whose frame starts in `(from_ms, to_ms]`, in order, across loops. The range is
    /// open at `from_ms`, so frame 0's events at time 0 come only from a call with a `from_ms`
    /// before the clip started; a caller that starts a clip fires those itself.
    pub fn events_between(&self, from_ms: u64, to_ms: u64) -> Vec<&ClipEvent> {
        let mut out = Vec::new();
        let (period, total) = self.steps();
        if period.is_empty() || self.events.is_empty() || to_ms <= from_ms {
            return out;
        }
        let cycle: u64 = period.iter().map(|&f| self.duration(f)).sum();
        // Start at the loop that holds `from_ms`; a loop with no length has one start, at 0.
        let loops = from_ms.checked_div(cycle).unwrap_or(0);
        let mut step: u64 = loops.saturating_mul(period.len() as u64);
        let mut start: u64 = loops.saturating_mul(cycle);
        loop {
            if total.is_some_and(|total| step >= total) || start > to_ms {
                break;
            }
            let frame = period[(step % period.len() as u64) as usize];
            if start > from_ms {
                out.extend(self.events.iter().filter(|e| e.frame == frame));
            }
            let d = self.duration(frame);
            if cycle == 0 && step + 1 >= period.len() as u64 {
                break;
            }
            start = start.saturating_add(d);
            step = step.saturating_add(1);
            if start == u64::MAX {
                break;
            }
        }
        out
    }
}

impl SpriteSheetIr {
    /// The cooked form: `MSPR` version 1, the fields in a fixed little-endian layout (floats as
    /// their bits), then the RGBA bytes as they are. The package compresses its blocks, so the
    /// record does not.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(b"MSPR", 1);
        w.u32(self.texture_size[0]);
        w.u32(self.texture_size[1]);
        w.u32(self.frame[0]);
        w.u32(self.frame[1]);
        w.u32(self.directions);
        w.u32(self.first.to_bits());
        w.bool(self.clockwise);
        w.u32(self.anchor[0] as u32);
        w.u32(self.anchor[1] as u32);
        w.len(self.clips.len());
        for clip in &self.clips {
            w.str(&clip.name);
            w.len(clip.durations_ms.len());
            for &d in &clip.durations_ms {
                w.u32(d);
            }
            w.u8(match clip.mode {
                ClipMode::Forward => 0,
                ClipMode::Reverse => 1,
                ClipMode::PingPong => 2,
                ClipMode::PingPongReverse => 3,
            });
            w.u32(clip.repeat.map_or(0, |r| r.max(1)));
            w.len(clip.events.len());
            for event in &clip.events {
                w.str(&event.name);
                w.u32(event.frame);
            }
        }
        w.blob(&self.rgba);
        w.finish()
    }

    /// Reads [`SpriteSheetIr::encode`]'s bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        let (mut r, _) = Reader::with_magic(bytes, b"MSPR", 1, "sprite sheet")?;
        let texture_size = [r.u32()?, r.u32()?];
        let frame = [r.u32()?, r.u32()?];
        let directions = r.u32()?;
        let first = f32::from_bits(r.u32()?);
        let clockwise = r.bool()?;
        let anchor = [r.u32()? as i32, r.u32()? as i32];
        let n = r.len(17)?;
        let mut clips = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.str()?;
            let frames = r.len(4)?;
            let mut durations_ms = Vec::with_capacity(frames);
            for _ in 0..frames {
                durations_ms.push(r.u32()?);
            }
            let mode = match r.u8()? {
                0 => ClipMode::Forward,
                1 => ClipMode::Reverse,
                2 => ClipMode::PingPong,
                3 => ClipMode::PingPongReverse,
                _ => return Err(r.err("bad clip mode")),
            };
            let repeat = Some(r.u32()?).filter(|&r| r > 0);
            let count = r.len(8)?;
            let mut events = Vec::with_capacity(count);
            for _ in 0..count {
                events.push(ClipEvent {
                    name: r.str()?,
                    frame: r.u32()?,
                });
            }
            clips.push(ClipIr {
                name,
                durations_ms,
                mode,
                repeat,
                events,
            });
        }
        let rgba = r.blob()?;
        r.end()?;
        let need = u64::from(texture_size[0])
            .checked_mul(u64::from(texture_size[1]))
            .and_then(|n| n.checked_mul(4));
        if need != Some(rgba.len() as u64) {
            return Err(FormatError::Format(format!(
                "sprite sheet: a {}x{} texture does not match its {} bytes",
                texture_size[0],
                texture_size[1],
                rgba.len()
            )));
        }
        Ok(Self {
            rgba,
            texture_size,
            frame,
            directions,
            first,
            clockwise,
            anchor,
            clips,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(events: Vec<&ClipEvent>) -> Vec<String> {
        events.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn frame_at_and_events_between() {
        let clip = |mode, repeat| ClipIr {
            name: "c".into(),
            durations_ms: vec![10, 20, 30],
            mode,
            repeat,
            events: vec![
                ClipEvent {
                    name: "two".into(),
                    frame: 2,
                },
                ClipEvent {
                    name: "zero".into(),
                    frame: 0,
                },
            ],
        };
        let frames =
            |c: &ClipIr, times: &[u64]| times.iter().map(|&t| c.frame_at(t)).collect::<Vec<_>>();
        let forward = clip(ClipMode::Forward, None);
        assert_eq!(
            frames(&forward, &[0, 9, 10, 29, 30, 59, 60, 70]),
            [0, 0, 1, 1, 2, 2, 0, 1]
        );
        let reverse = clip(ClipMode::Reverse, None);
        assert_eq!(frames(&reverse, &[0, 29, 30, 50, 60]), [2, 2, 1, 0, 2]);
        // Ping-pong turns without repeating its end frames: 0 1 2 1 0 1 2 …
        let pingpong = clip(ClipMode::PingPong, None);
        assert_eq!(
            frames(&pingpong, &[0, 10, 30, 60, 80, 90]),
            [0, 1, 2, 1, 0, 1]
        );
        let back = clip(ClipMode::PingPongReverse, None);
        assert_eq!(frames(&back, &[0, 30, 50, 60, 80]), [2, 1, 0, 1, 2]);
        // Repeats: forward twice then holds; ping-pong `repeat: 2` plays 0 1 2 1 0 and holds.
        let twice = clip(ClipMode::Forward, Some(2));
        assert_eq!(frames(&twice, &[59, 60, 119, 120, 1000]), [2, 0, 2, 2, 2]);
        let bounce = clip(ClipMode::PingPong, Some(2));
        assert_eq!(frames(&bounce, &[60, 80, 89, 90, 1000]), [1, 0, 0, 0, 0]);
        // Events land when their frame starts, across loops, and not past the repeats.
        assert_eq!(names(forward.events_between(0, 60)), ["two", "zero"]);
        assert_eq!(names(forward.events_between(30, 60)), ["zero"]);
        assert_eq!(
            names(forward.events_between(25, 150)),
            ["two", "zero", "two", "zero", "two"]
        );
        assert_eq!(names(twice.events_between(0, 1000)), ["two", "zero", "two"]);
        assert_eq!(names(bounce.events_between(0, 1000)), ["two", "zero"]);
        assert!(forward.events_between(60, 60).is_empty());
    }

    #[test]
    fn sheet_records_round_trip_and_hostile_bytes_error() {
        let sheet = SpriteSheetIr {
            rgba: (0..8).collect(),
            texture_size: [2, 1],
            frame: [1, 1],
            directions: 1,
            first: 0.5,
            clockwise: true,
            anchor: [-1, 2],
            clips: vec![ClipIr {
                name: "idle".into(),
                durations_ms: vec![100, 200],
                mode: ClipMode::PingPong,
                repeat: Some(3),
                events: vec![ClipEvent {
                    name: "step".into(),
                    frame: 1,
                }],
            }],
        };
        let bytes = sheet.encode();
        assert_eq!(&bytes[..4], b"MSPR");
        assert_eq!(SpriteSheetIr::decode(&bytes).unwrap(), sheet);
        assert!(SpriteSheetIr::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut wrong = sheet.clone();
        wrong.texture_size = [3, 1];
        let err = SpriteSheetIr::decode(&wrong.encode()).unwrap_err();
        assert!(
            err.to_string().contains("does not match its 8 bytes"),
            "{err}"
        );
    }
}
