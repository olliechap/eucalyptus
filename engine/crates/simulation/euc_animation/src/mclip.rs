//! The cooked clip format, `.mclip`, and the clip cook that writes it.
//!
//! A `.mclip` is a fixed 32-byte header, then the compressed payload, then the stripped root
//! track, then the clip's notifies. Every number is little-endian:
//!
//! | Bytes | Field |
//! |---|---|
//! | 4 | magic `MCLP` |
//! | 2 | version (1) |
//! | 8 | `skeleton_hash`: [`Skeleton::hash`] the clip was cooked for |
//! | 4 | `duration_s` |
//! | 4 | `rate`: frames per second |
//! | 2 | `flags`: [`MCLIP_RANGE_QUANTISED`], [`MCLIP_ROOT_TRACK`], [`MCLIP_NOTIFIES`] |
//! | 4 | `root_track_bytes` |
//! | 4 | `acl_bytes`: bytes of the payload |
//!
//! The payload is the pipeline's range-quantised `MANI` clip ([`CompressedClip`]) of every
//! track: joints and morph weights. ACL variable bit rate needs a person's decision on a C++
//! binding first; until then [`MCLIP_RANGE_QUANTISED`] is always set, and a reader refuses a
//! payload without it. The root track is a second `MANI` clip of the tracks on the skeleton's
//! root-motion joint, so gameplay can read root motion without decoding the pose. The notify
//! section is a `u32` count, then per notify its time (`f32` seconds), its kind (`u8`: 0
//! footstep, 1 action finished, 2 cue) and its value (`u32`: the foot joint, the tag, or the
//! cue id). Nothing may follow it.

use euc_asset_pipeline::ir::AnimationIr;
use euc_asset_pipeline::{compress_clip, AnimSettings, CompressedClip};

use crate::clip::{AnimNotify, AnimTag, ClipNotify, MAX_CLIP_SECONDS};
use crate::graph::{resolve_notifies, NotifyDecl, NotifyKind};
use crate::{AnimClip, AnimError, Retarget, Skeleton};

pub const MCLIP_MAGIC: [u8; 4] = *b"MCLP";
/// The version this build writes and reads; character rendering's cook checks it.
pub const MCLIP_VERSION: u16 = 1;
pub const MCLIP_HEADER_BYTES: usize = 32;
/// The payload is the pipeline's range-quantised `MANI` codec.
pub const MCLIP_RANGE_QUANTISED: u16 = 1;
/// A stripped root track follows the payload.
pub const MCLIP_ROOT_TRACK: u16 = 1 << 1;
/// The notify section holds at least one notify.
pub const MCLIP_NOTIFIES: u16 = 1 << 2;
const KNOWN_FLAGS: u16 = MCLIP_RANGE_QUANTISED | MCLIP_ROOT_TRACK | MCLIP_NOTIFIES;
const NOTIFY_BYTES: usize = 9;
/// The pipeline's fastest resampling rate, frames per second.
const MAX_RATE: f32 = 1000.0;

/// The fixed header of a `.mclip`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MclipHeader {
    pub version: u16,
    pub skeleton_hash: u64,
    pub duration_s: f32,
    pub rate: f32,
    pub flags: u16,
    pub root_track_bytes: u32,
    pub acl_bytes: u32,
}

impl MclipHeader {
    /// Reads and checks the header: magic, version, known flags, a duration up to
    /// [`MAX_CLIP_SECONDS`] and a rate up to 1000 frames per second.
    pub fn read(bytes: &[u8]) -> Result<Self, AnimError> {
        if bytes.len() < MCLIP_HEADER_BYTES {
            return bad("shorter than its header");
        }
        if bytes[..4] != MCLIP_MAGIC {
            return bad("not a .mclip (no MCLP magic)");
        }
        let mut r = Bytes { bytes, at: 4 };
        let header = Self {
            version: r.u16()?,
            skeleton_hash: r.u64()?,
            duration_s: r.f32()?,
            rate: r.f32()?,
            flags: r.u16()?,
            root_track_bytes: r.u32()?,
            acl_bytes: r.u32()?,
        };
        if header.version != MCLIP_VERSION {
            return bad(&format!(
                "version {} (this build reads {MCLIP_VERSION})",
                header.version
            ));
        }
        if header.flags & !KNOWN_FLAGS != 0 {
            return bad(&format!("unknown flags {:#06x}", header.flags));
        }
        if header.flags & MCLIP_RANGE_QUANTISED == 0 {
            return bad("its payload is not range-quantised, the only codec this build reads");
        }
        if !(header.duration_s.is_finite()
            && header.duration_s >= 0.0
            && header.duration_s <= MAX_CLIP_SECONDS)
        {
            return bad(&format!("duration {} s", header.duration_s));
        }
        if !(header.rate.is_finite() && header.rate > 0.0 && header.rate <= MAX_RATE) {
            return bad(&format!("rate {}", header.rate));
        }
        if (header.flags & MCLIP_ROOT_TRACK == 0) != (header.root_track_bytes == 0) {
            return bad("its root track flag and size disagree");
        }
        Ok(header)
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&MCLIP_MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.skeleton_hash.to_le_bytes());
        out.extend_from_slice(&self.duration_s.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.root_track_bytes.to_le_bytes());
        out.extend_from_slice(&self.acl_bytes.to_le_bytes());
    }
}

/// A `.mclip` read apart: its header, payload, root track and notifies.
#[derive(Clone, Debug, PartialEq)]
pub struct Mclip {
    pub header: MclipHeader,
    pub payload: CompressedClip,
    /// The root-motion joint's tracks, when the clip moves it.
    pub root_track: Option<CompressedClip>,
    /// Sorted by time.
    pub notifies: Vec<ClipNotify>,
}

impl Mclip {
    /// Reads a `.mclip`. Bad bytes give an error, never a panic.
    pub fn parse(bytes: &[u8]) -> Result<Self, AnimError> {
        let header = MclipHeader::read(bytes)?;
        let mut r = Bytes {
            bytes,
            at: MCLIP_HEADER_BYTES,
        };
        let payload = decode_mani(r.take(header.acl_bytes as usize)?)?;
        let root_track = match header.root_track_bytes {
            0 => None,
            n => Some(decode_mani(r.take(n as usize)?)?),
        };
        let count = r.u32()? as usize;
        if count > (bytes.len() - r.at) / NOTIFY_BYTES {
            return bad("its notify count runs past the end");
        }
        if (count > 0) != (header.flags & MCLIP_NOTIFIES != 0) {
            return bad("its notify flag and count disagree");
        }
        let mut notifies = Vec::with_capacity(count);
        for _ in 0..count {
            let time_s = r.f32()?;
            let kind = r.u8()?;
            let value = r.u32()?;
            if !(time_s.is_finite() && (0.0..=header.duration_s).contains(&time_s)) {
                return bad(&format!("a notify at {time_s} s"));
            }
            let notify = match kind {
                0 if value <= u16::MAX as u32 => AnimNotify::Footstep { bone: value as u16 },
                1 => AnimNotify::ActionFinished {
                    tag: AnimTag(value),
                },
                2 => AnimNotify::Generic { id: value },
                _ => return bad(&format!("a notify of kind {kind} with value {value}")),
            };
            notifies.push(ClipNotify { time_s, notify });
        }
        if notifies.windows(2).any(|w| w[1].time_s < w[0].time_s) {
            return bad("its notifies are out of order");
        }
        if r.at != bytes.len() {
            return bad("bytes follow its notifies");
        }
        let frames = (header.duration_s * header.rate).ceil() as u32 + 1;
        let same = |c: &CompressedClip| {
            c.duration == header.duration_s
                && c.sample_rate == header.rate
                && c.frame_count == frames
        };
        if !same(&payload) || root_track.as_ref().is_some_and(|c| !same(c)) {
            return bad("its payload's duration or rate is not the header's");
        }
        Ok(Self {
            header,
            payload,
            root_track,
            notifies,
        })
    }
}

/// A clip authored on another skeleton, baked for the cook's skeleton at cook time
/// ([`ClipCookOptions::retarget`], ANIM-17).
#[derive(Clone, Copy, Debug)]
pub struct RetargetBake<'a> {
    /// The skeleton the imported clip was authored on, with its humanoid map
    /// ([`Skeleton::apply_rig`], from its `.mskel`).
    pub source: &'a Skeleton,
    /// Frames per second the bake samples the source at (0 to 1000).
    pub rate_hz: f32,
}

/// How [`cook_clip_with`] cooks a clip. The default cooks the clip for the skeleton it was
/// authored on, as [`cook_clip`] does.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClipCookOptions<'a> {
    /// Bake the clip from `source` onto the cook's skeleton through [`Retarget::new`] and
    /// [`AnimClip::retarget`], so the runtime only samples clips made for its own skeleton.
    pub retarget: Option<RetargetBake<'a>>,
}

/// Cooks an imported clip for `skeleton` into `.mclip` bytes: the clip processor. `notifies`
/// are the clip source's markers, resolved against the skeleton (a footstep names its foot
/// joint) and clamped into the clip. Clips over [`MAX_CLIP_SECONDS`] are refused. The same
/// inputs always give the same bytes.
pub fn cook_clip(
    ir: &AnimationIr,
    skeleton: &Skeleton,
    settings: &AnimSettings,
    notifies: &[NotifyDecl],
) -> Result<Vec<u8>, AnimError> {
    cook_clip_with(ir, skeleton, settings, notifies, ClipCookOptions::default())
}

/// [`cook_clip`] with options. With [`ClipCookOptions::retarget`], `ir` is a clip on the
/// bake's `source` skeleton: it is retargeted onto `skeleton` and cooked as a clip of
/// `skeleton`, whose header then names `skeleton`. A footstep names its foot joint on the
/// source; it lands on the joint of `skeleton` that fills the same humanoid slot (or one of the
/// same name). The bake is deterministic, so the same inputs always give the same bytes.
pub fn cook_clip_with(
    ir: &AnimationIr,
    skeleton: &Skeleton,
    settings: &AnimSettings,
    notifies: &[NotifyDecl],
    options: ClipCookOptions<'_>,
) -> Result<Vec<u8>, AnimError> {
    let Some(bake) = options.retarget else {
        return cook_ir(ir, skeleton, settings, notifies);
    };
    let source = AnimClip::from_ir(ir, bake.source)?;
    let retarget = Retarget::new(bake.source, skeleton)?;
    let baked = source
        .retarget(&retarget, bake.source, skeleton, bake.rate_hz)?
        .to_ir(skeleton)?;
    let notifies = notifies
        .iter()
        .map(|n| retarget_notify(n, bake.source, skeleton, &retarget, &ir.name))
        .collect::<Result<Vec<_>, _>>()?;
    cook_ir(&baked, skeleton, settings, &notifies)
}

/// A footstep's joint on the source, named as the target joint its retarget fills.
fn retarget_notify(
    n: &NotifyDecl,
    from: &Skeleton,
    to: &Skeleton,
    retarget: &Retarget,
    clip: &str,
) -> Result<NotifyDecl, AnimError> {
    let NotifyKind::Footstep(bone) = &n.kind else {
        return Ok(n.clone());
    };
    let mapped = from.find(bone).and_then(|src| {
        retarget
            .sources
            .iter()
            .position(|s| *s == Some(src))
            .and_then(|j| to.names.get(j))
    });
    match mapped {
        Some(name) => Ok(NotifyDecl {
            time: n.time,
            kind: NotifyKind::Footstep(name.clone()),
        }),
        None if to.find(bone).is_some() => Ok(n.clone()),
        None => Err(AnimError::Clip(format!(
            "{clip}: the footstep on {bone} has no joint on {} (map it to a humanoid slot)",
            to.name
        ))),
    }
}

fn cook_ir(
    ir: &AnimationIr,
    skeleton: &Skeleton,
    settings: &AnimSettings,
    notifies: &[NotifyDecl],
) -> Result<Vec<u8>, AnimError> {
    // Mapping it first checks the duration and every channel against the skeleton.
    AnimClip::from_ir(ir, skeleton)?;
    let notifies = resolve_notifies(skeleton, notifies, ir.duration, &ir.name)?;
    let payload = compress_clip(ir, settings).map_err(|e| AnimError::Clip(e.to_string()))?;
    let root_node = skeleton
        .nodes
        .get(skeleton.root_motion_joint as usize)
        .copied();
    let root_tracks: Vec<_> = payload
        .tracks
        .iter()
        .filter(|t| Some(t.node) == root_node)
        .cloned()
        .collect();
    let payload_bytes = payload.encode();
    let root_bytes = if root_tracks.is_empty() {
        Vec::new()
    } else {
        CompressedClip {
            tracks: root_tracks,
            ..payload.clone()
        }
        .encode()
    };
    let too_big = |what: &str| AnimError::Clip(format!("{}: its {what} is over 4 GiB", ir.name));
    let mut flags = MCLIP_RANGE_QUANTISED;
    if !root_bytes.is_empty() {
        flags |= MCLIP_ROOT_TRACK;
    }
    if !notifies.is_empty() {
        flags |= MCLIP_NOTIFIES;
    }
    let header = MclipHeader {
        version: MCLIP_VERSION,
        skeleton_hash: skeleton.hash,
        duration_s: payload.duration,
        rate: payload.sample_rate,
        flags,
        root_track_bytes: u32::try_from(root_bytes.len()).map_err(|_| too_big("root track"))?,
        acl_bytes: u32::try_from(payload_bytes.len()).map_err(|_| too_big("payload"))?,
    };
    let mut out = Vec::with_capacity(
        MCLIP_HEADER_BYTES + payload_bytes.len() + root_bytes.len() + 4 + notifies.len() * 9,
    );
    header.write(&mut out);
    out.extend_from_slice(&payload_bytes);
    out.extend_from_slice(&root_bytes);
    out.extend_from_slice(&(notifies.len() as u32).to_le_bytes());
    for n in &notifies {
        let (kind, value) = match n.notify {
            AnimNotify::Footstep { bone } => (0u8, bone as u32),
            AnimNotify::ActionFinished { tag } => (1, tag.0),
            AnimNotify::Generic { id } => (2, id),
        };
        out.extend_from_slice(&n.time_s.to_le_bytes());
        out.push(kind);
        out.extend_from_slice(&value.to_le_bytes());
    }
    Ok(out)
}

impl AnimClip {
    /// Reads a cooked `.mclip` for `skeleton`, with its notifies. A clip cooked for another
    /// skeleton is refused, and so is a footstep on a joint the skeleton does not have.
    pub fn from_mclip(bytes: &[u8], skeleton: &Skeleton) -> Result<Self, AnimError> {
        let mclip = Mclip::parse(bytes)?;
        if mclip.header.skeleton_hash != skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: mclip.header.skeleton_hash,
                pose: skeleton.hash,
            });
        }
        for n in &mclip.notifies {
            if let AnimNotify::Footstep { bone } = n.notify
                && bone as usize >= skeleton.len()
            {
                return Err(AnimError::Clip(format!(
                    "{}: a footstep on joint {bone}, which the skeleton does not have",
                    mclip.payload.name
                )));
            }
        }
        let mut clip = Self::from_compressed(&mclip.payload, skeleton)?;
        clip.notifies = mclip.notifies;
        Ok(clip)
    }
}

fn decode_mani(bytes: &[u8]) -> Result<CompressedClip, AnimError> {
    CompressedClip::decode(bytes).map_err(|e| AnimError::Clip(format!(".mclip payload: {e}")))
}

fn bad<T>(why: &str) -> Result<T, AnimError> {
    Err(AnimError::Clip(format!(".mclip: {why}")))
}

/// A little-endian cursor that fails instead of reading past the end.
struct Bytes<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AnimError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| AnimError::Clip(".mclip: ends early".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], AnimError> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    fn u8(&mut self) -> Result<u8, AnimError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, AnimError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, AnimError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, AnimError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, AnimError> {
        Ok(f32::from_le_bytes(self.array()?))
    }
}
