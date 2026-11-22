//! The impact table (VFX-09): what a hit leaves behind, by what hit and what it hit.
//!
//! An [`ImpactTableSource`] is a RON asset of (impact kind, surface) entries, each naming an
//! effect, a decal set and a sound cue, with fallback chains for kinds and surfaces and an
//! optional default. [`ImpactTable::cook`] checks it against the surfaces the game's physics
//! materials use ([`physics_surfaces`]) and the impact kinds its gameplay sends, and refuses a
//! table that leaves any of them or any (kind, surface) pair without an answer, then resolves every pair once, so a lookup is two
//! binary searches and an index. The engine ships only the neutral [`EXAMPLE_IMPACT_TABLE`]; a
//! game's weapons, surfaces and effects are its own content.
//!
//! Lookups keep the surface and relax the kind first: for each surface in the surface's chain
//! (the surface, then its parent, and on), each kind in the kind's chain is tried in turn, so a
//! 9 mm hit on wet concrete with no entry of its own takes the generic bullet's wet concrete
//! entry before the 9 mm concrete one. The surface decides how an impact looks and sounds; the
//! kind mostly decides its size, which the energy curve also scales. A kind or surface the
//! table does not name gets the default at run time.
//!
//! [`Impacts`] binds a cooked table's names to loaded effects ([`VfxSystemId`]) and
//! [`DecalSet`]s, and [`Impacts::fire`] turns one [`ImpactEvent`] into an effect spawn, a pooled
//! decal and the sound cue, which it hands back: VFX does not play audio. [`ImpactPlugin`]
//! drains `ImpactEvent`s in the same schedule runs as `SpawnVfx`, so a hit sent in `Tick`
//! spawns in that frame's first step, and sends each cue on as an [`ImpactSound`] event.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_audio_types::SoundEventId;
use euc_ecs::{Entity, Event, ScheduleLabel, SystemDesc, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::{MaterialTable, PhysicsMaterialId, SurfaceType};
use serde::{Deserialize, Serialize};

use crate::attach::{SpawnVfx, VfxAttach};
use crate::decal::{arc_from_z, DecalPool, DecalSet};
use crate::feature::Vfx;
use crate::params::VfxParams;
use crate::world::{VfxImportance, VfxSeed, VfxSystemId};
use euc_vfx_graph::{ParamId, VfxParamValue};

/// The impact table format version [`ImpactTable::cook`] reads.
pub const IMPACT_TABLE_VERSION: u32 = 1;

/// A neutral table: two kinds and three surfaces, with no game's names or content. Effect
/// and decal names are placeholders a game binds or replaces.
pub const EXAMPLE_IMPACT_TABLE: &str = r#"(
    version: 1,
    name: "example",
    surfaces: { "default": 0, "hard": 1, "soft": 2 },
    kinds: ["small", "large"],
    kind_fallbacks: { "large": "small" },
    surface_fallbacks: { "hard": "default", "soft": "default" },
    entries: [
        (kind: "small", surface: "default", cue: (vfx: Some("impact.dust"), decals: Some("impact.mark"), sound: Some("impact.default"))),
        (kind: "small", surface: "hard", cue: (vfx: Some("impact.sparks"), decals: Some("impact.mark"), sound: Some("impact.hard"))),
        (kind: "small", surface: "soft", cue: (vfx: Some("impact.dust"), sound: Some("impact.soft"))),
        (kind: "large", surface: "default", cue: (vfx: Some("impact.dust"), decals: Some("impact.scorch"), sound: Some("impact.large"), energy_curve: [(100.0, 0.5), (2000.0, 1.5)])),
    ],
)"#;

/// What hit: a hashed name from the impact table ("bullet.small", "fragment").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ImpactKind(pub u32);

impl ImpactKind {
    /// FNV-1a 32 of the name. [`ImpactTable::cook`] refuses two names with one hash.
    pub const fn from_name(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash: u32 = 0x811c_9dc5;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u32;
            hash = hash.wrapping_mul(0x0100_0193);
            i += 1;
        }
        Self(hash)
    }
}

/// What an impact leaves, by name. Every part is optional.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImpactCue {
    /// The effect to spawn, by the name [`Impacts::bind`] resolves.
    pub vfx: Option<String>,
    /// The decal set to leave, by the name [`Impacts::bind`] resolves.
    pub decals: Option<String>,
    /// The sound event, hashed with [`SoundEventId::from_name`].
    pub sound: Option<String>,
    /// Scale by impact energy: (joules, scale) points in rising energy, linear between them
    /// and held past the ends. Empty is 1.
    pub energy_curve: Vec<(f32, f32)>,
}

/// One (kind, surface) entry of the source table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpactEntrySource {
    pub kind: String,
    pub surface: String,
    pub cue: ImpactCue,
}

/// The authored impact table (RON).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImpactTableSource {
    pub version: u32,
    pub name: String,
    /// Surface names and their physics [`SurfaceType`] ids.
    pub surfaces: BTreeMap<String, u16>,
    /// Impact kind names; events carry [`ImpactKind::from_name`] of one.
    pub kinds: Vec<String>,
    pub entries: Vec<ImpactEntrySource>,
    /// Kind to the kind tried after it.
    pub kind_fallbacks: BTreeMap<String, String>,
    /// Surface to the surface tried after it.
    pub surface_fallbacks: BTreeMap<String, String>,
    /// The cue for a pair no chain answers, and for kinds and surfaces the table does not name.
    pub default: Option<ImpactCue>,
}

impl ImpactTableSource {
    pub fn from_ron(text: &str) -> Result<Self, ImpactTableError> {
        ron::from_str(text).map_err(|e| ImpactTableError::Parse(e.to_string()))
    }
}

/// Something wrong with an impact table.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImpactTableIssue {
    UnsupportedVersion(u32),
    /// Two surface names share an id.
    DuplicateSurfaceId {
        id: u16,
        names: [String; 2],
    },
    DuplicateKind(String),
    /// Two kind names hash to one [`ImpactKind`].
    KindHashCollision([String; 2]),
    DuplicateEntry {
        kind: String,
        surface: String,
    },
    UnknownKind(String),
    UnknownSurface(String),
    FallbackCycle(String),
    /// An energy curve whose energies do not rise or whose values are not finite and at least 0.
    BadEnergyCurve {
        kind: String,
        surface: String,
    },
    /// A surface the physics materials use that the table does not name.
    MissingSurface(SurfaceType),
    /// An impact kind gameplay sends that the table does not name.
    MissingKind(ImpactKind),
    /// A pair that no entry, fallback or default answers.
    MissingEntry {
        kind: String,
        surface: String,
    },
    /// A name [`Impacts::bind`] could not resolve.
    UnboundEffect(String),
    UnboundDecals(String),
    /// More than [`MAX_IMPACT_TABLE_ENTRIES`] cues, effect names or decal names: their cooked
    /// indices are `u16`, and 65,535 is [`NONE`] (VFX-24).
    TooLarge {
        what: String,
        count: usize,
    },
}

/// The most cues, effect names or decal names one impact table holds.
pub const MAX_IMPACT_TABLE_ENTRIES: usize = 65_534;

impl std::fmt::Display for ImpactTableIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "version {v} is not {IMPACT_TABLE_VERSION}"),
            Self::DuplicateSurfaceId { id, names } => {
                write!(
                    f,
                    "surfaces {:?} and {:?} share id {id}",
                    names[0], names[1]
                )
            }
            Self::DuplicateKind(k) => write!(f, "kind {k:?} is listed twice"),
            Self::KindHashCollision(n) => {
                write!(f, "kinds {:?} and {:?} hash to one id", n[0], n[1])
            }
            Self::DuplicateEntry { kind, surface } => {
                write!(f, "({kind:?}, {surface:?}) has two entries")
            }
            Self::UnknownKind(k) => write!(f, "kind {k:?} is not in `kinds`"),
            Self::UnknownSurface(s) => write!(f, "surface {s:?} is not in `surfaces`"),
            Self::FallbackCycle(n) => write!(f, "the fallback chain from {n:?} loops"),
            Self::BadEnergyCurve { kind, surface } => {
                write!(f, "({kind:?}, {surface:?}) has a bad energy curve")
            }
            Self::MissingSurface(s) => {
                write!(f, "physics surface {} is not in the table", s.0)
            }
            Self::MissingKind(k) => write!(f, "impact kind {:#010x} is not in the table", k.0),
            Self::MissingEntry { kind, surface } => {
                write!(
                    f,
                    "nothing answers ({kind:?}, {surface:?}) and there is no default"
                )
            }
            Self::UnboundEffect(n) => write!(f, "no loaded effect is named {n:?}"),
            Self::UnboundDecals(n) => write!(f, "no decal set is named {n:?}"),
            Self::TooLarge { what, count } => write!(
                f,
                "{count} {what} is more than {MAX_IMPACT_TABLE_ENTRIES}"
            ),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ImpactTableError {
    #[error("impact table: {0}")]
    Parse(String),
    #[error("impact table: {}", .0.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<ImpactTableIssue>),
}

/// The surfaces a physics material table uses, in id order without repeats: what an impact
/// table must cover.
pub fn physics_surfaces(materials: &MaterialTable) -> Vec<SurfaceType> {
    let set: BTreeSet<SurfaceType> = (0..materials.len())
        .map(|i| materials.get(PhysicsMaterialId(i as u16)).surface)
        .collect();
    set.into_iter().collect()
}

/// A cue with its sound hashed and its names as indices into the table's name lists.
#[derive(Clone, Debug, PartialEq)]
struct CookedCue {
    vfx: Option<u16>,
    decals: Option<u16>,
    sound: Option<SoundEventId>,
    energy_curve: Vec<(f32, f32)>,
}

const NONE: u16 = u16::MAX;

/// A cooked impact table: every (kind, surface) pair resolved through its fallbacks.
#[derive(Clone, Debug, PartialEq)]
pub struct ImpactTable {
    name: String,
    /// Sorted, with each kind's name.
    kinds: Vec<(ImpactKind, String)>,
    /// Sorted, with each surface's name.
    surfaces: Vec<(SurfaceType, String)>,
    cues: Vec<CookedCue>,
    /// `kinds.len() × surfaces.len()` cue indices, kind-major; [`NONE`] never survives a cook.
    cells: Vec<u16>,
    default: Option<u16>,
    effect_names: Vec<String>,
    decal_names: Vec<String>,
}

/// What one impact leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactResult<'a> {
    pub vfx: Option<&'a str>,
    pub decals: Option<&'a str>,
    /// Returned to the caller, which plays it.
    pub sound: Option<SoundEventId>,
    /// From the energy curve; 1 without one.
    pub scale: f32,
}

impl ImpactResult<'_> {
    pub const NOTHING: ImpactResult<'static> = ImpactResult {
        vfx: None,
        decals: None,
        sound: None,
        scale: 1.0,
    };
}

impl ImpactTable {
    /// Parses and cooks a table, checking it covers `surfaces` and `kinds`.
    pub fn from_ron(
        text: &str,
        surfaces: &[SurfaceType],
        kinds: &[ImpactKind],
    ) -> Result<Self, ImpactTableError> {
        Self::cook(&ImpactTableSource::from_ron(text)?, surfaces, kinds)
    }

    /// Every issue with `source` against the physics `surfaces` and gameplay `kinds` it must
    /// cover; empty when it cooks.
    pub fn validate(
        source: &ImpactTableSource,
        surfaces: &[SurfaceType],
        kinds: &[ImpactKind],
    ) -> Vec<ImpactTableIssue> {
        match Self::cook(source, surfaces, kinds) {
            Ok(_) => Vec::new(),
            Err(ImpactTableError::Invalid(issues)) => issues,
            Err(ImpactTableError::Parse(_)) => unreachable!("cook does not parse"),
        }
    }

    /// Checks `source` and resolves every pair. Refuses a table with any issue, so a cooked
    /// table answers every kind and surface it names, every surface in `surfaces` (the
    /// physics materials') and every kind in `kinds` (what gameplay sends), even when it has
    /// a default. A caller that does not know its kinds yet passes `&[]`.
    pub fn cook(
        source: &ImpactTableSource,
        surfaces: &[SurfaceType],
        kinds_sent: &[ImpactKind],
    ) -> Result<Self, ImpactTableError> {
        let mut issues = BTreeSet::new();
        if source.version != IMPACT_TABLE_VERSION {
            issues.insert(ImpactTableIssue::UnsupportedVersion(source.version));
        }

        // Surfaces, by id.
        let mut by_id: BTreeMap<u16, &str> = BTreeMap::new();
        for (name, &id) in &source.surfaces {
            if let Some(other) = by_id.insert(id, name) {
                let mut names = [other.to_string(), name.clone()];
                names.sort();
                issues.insert(ImpactTableIssue::DuplicateSurfaceId { id, names });
            }
        }
        for s in surfaces {
            if !by_id.contains_key(&s.0) {
                issues.insert(ImpactTableIssue::MissingSurface(*s));
            }
        }

        // Kinds, by hash.
        let mut kinds: BTreeMap<ImpactKind, &str> = BTreeMap::new();
        let mut kind_names = BTreeSet::new();
        for name in &source.kinds {
            if !kind_names.insert(name.as_str()) {
                issues.insert(ImpactTableIssue::DuplicateKind(name.clone()));
                continue;
            }
            if let Some(other) = kinds.insert(ImpactKind::from_name(name), name) {
                let mut names = [other.to_string(), name.clone()];
                names.sort();
                issues.insert(ImpactTableIssue::KindHashCollision(names));
            }
        }
        for k in kinds_sent {
            if !kinds.contains_key(k) {
                issues.insert(ImpactTableIssue::MissingKind(*k));
            }
        }

        let known_kind = |k: &str, issues: &mut BTreeSet<_>| {
            let ok = kind_names.contains(k);
            if !ok {
                issues.insert(ImpactTableIssue::UnknownKind(k.to_string()));
            }
            ok
        };
        let known_surface = |s: &str, issues: &mut BTreeSet<_>| {
            let ok = source.surfaces.contains_key(s);
            if !ok {
                issues.insert(ImpactTableIssue::UnknownSurface(s.to_string()));
            }
            ok
        };

        // Fallbacks name known things and do not loop.
        for (from, to) in &source.kind_fallbacks {
            known_kind(from, &mut issues);
            known_kind(to, &mut issues);
        }
        for (from, to) in &source.surface_fallbacks {
            known_surface(from, &mut issues);
            known_surface(to, &mut issues);
        }
        for start in source.kind_fallbacks.keys() {
            if chain(start, &source.kind_fallbacks).is_none() {
                issues.insert(ImpactTableIssue::FallbackCycle(start.clone()));
            }
        }
        for start in source.surface_fallbacks.keys() {
            if chain(start, &source.surface_fallbacks).is_none() {
                issues.insert(ImpactTableIssue::FallbackCycle(start.clone()));
            }
        }

        // Entries, by pair, with their names interned.
        let mut effect_names: Vec<String> = Vec::new();
        let mut decal_names: Vec<String> = Vec::new();
        let mut cues: Vec<CookedCue> = Vec::new();
        let mut cook_cue = |cue: &ImpactCue| -> u16 {
            let intern = |names: &mut Vec<String>, name: &Option<String>| {
                name.as_ref()
                    .map(|n| match names.iter().position(|x| x == n) {
                        Some(i) => i as u16,
                        None => {
                            names.push(n.clone());
                            (names.len() - 1) as u16
                        }
                    })
            };
            cues.push(CookedCue {
                vfx: intern(&mut effect_names, &cue.vfx),
                decals: intern(&mut decal_names, &cue.decals),
                sound: cue.sound.as_deref().map(SoundEventId::from_name),
                energy_curve: cue.energy_curve.clone(),
            });
            (cues.len() - 1) as u16
        };
        let mut pairs: BTreeMap<(&str, &str), u16> = BTreeMap::new();
        for entry in &source.entries {
            let (kind, surface) = (entry.kind.as_str(), entry.surface.as_str());
            let k = known_kind(kind, &mut issues);
            let s = known_surface(surface, &mut issues);
            if !curve_ok(&entry.cue.energy_curve) {
                issues.insert(ImpactTableIssue::BadEnergyCurve {
                    kind: kind.to_string(),
                    surface: surface.to_string(),
                });
            }
            if pairs.contains_key(&(kind, surface)) {
                issues.insert(ImpactTableIssue::DuplicateEntry {
                    kind: kind.to_string(),
                    surface: surface.to_string(),
                });
                continue;
            }
            if k && s {
                let cue = cook_cue(&entry.cue);
                pairs.insert((kind, surface), cue);
            }
        }
        let default = source.default.as_ref().map(|cue| {
            if !curve_ok(&cue.energy_curve) {
                issues.insert(ImpactTableIssue::BadEnergyCurve {
                    kind: "default".into(),
                    surface: "default".into(),
                });
            }
            cook_cue(cue)
        });

        // Resolve every pair: surface chain outside, kind chain inside, then the default.
        let mut kinds_sorted: Vec<(ImpactKind, String)> =
            kinds.iter().map(|(k, n)| (*k, n.to_string())).collect();
        kinds_sorted.sort();
        let mut surfaces_sorted: Vec<(SurfaceType, String)> = by_id
            .iter()
            .map(|(id, n)| (SurfaceType(*id), n.to_string()))
            .collect();
        surfaces_sorted.sort();
        let mut cells = Vec::with_capacity(kinds_sorted.len() * surfaces_sorted.len());
        for (_, kind) in &kinds_sorted {
            let kind_chain = chain(kind, &source.kind_fallbacks).unwrap_or_default();
            for (_, surface) in &surfaces_sorted {
                let surface_chain = chain(surface, &source.surface_fallbacks).unwrap_or_default();
                let found = surface_chain.iter().find_map(|s| {
                    kind_chain
                        .iter()
                        .find_map(|k| pairs.get(&(k.as_str(), s.as_str())).copied())
                });
                match found.or(default) {
                    Some(cue) => cells.push(cue),
                    None => {
                        issues.insert(ImpactTableIssue::MissingEntry {
                            kind: kind.clone(),
                            surface: surface.clone(),
                        });
                        cells.push(NONE);
                    }
                }
            }
        }

        for (what, count) in [
            ("cues", cues.len()),
            ("effect names", effect_names.len()),
            ("decal names", decal_names.len()),
        ] {
            if count > MAX_IMPACT_TABLE_ENTRIES {
                issues.insert(ImpactTableIssue::TooLarge {
                    what: what.into(),
                    count,
                });
            }
        }
        if !issues.is_empty() {
            return Err(ImpactTableError::Invalid(issues.into_iter().collect()));
        }
        Ok(Self {
            name: source.name.clone(),
            kinds: kinds_sorted,
            surfaces: surfaces_sorted,
            cues,
            cells,
            default,
            effect_names,
            decal_names,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The kinds the table names, in id order.
    pub fn kinds(&self) -> impl Iterator<Item = (ImpactKind, &str)> {
        self.kinds.iter().map(|(k, n)| (*k, n.as_str()))
    }

    /// The surfaces the table names, in id order.
    pub fn surfaces(&self) -> impl Iterator<Item = (SurfaceType, &str)> {
        self.surfaces.iter().map(|(s, n)| (*s, n.as_str()))
    }

    /// Every effect name the table uses, for binding.
    pub fn effect_names(&self) -> &[String] {
        &self.effect_names
    }

    /// Every decal set name the table uses, for binding.
    pub fn decal_names(&self) -> &[String] {
        &self.decal_names
    }

    /// The cue index for a pair: its resolved cell, or the default for a kind or surface the
    /// table does not name.
    fn cue_index(&self, kind: ImpactKind, surface: SurfaceType) -> Option<u16> {
        let k = self.kinds.binary_search_by_key(&kind, |(k, _)| *k).ok();
        let s = self
            .surfaces
            .binary_search_by_key(&surface, |(s, _)| *s)
            .ok();
        match (k, s) {
            (Some(k), Some(s)) => Some(self.cells[k * self.surfaces.len() + s]),
            _ => self.default,
        }
    }

    /// What a `kind` hit on `surface` with `energy_j` leaves. One call per hit.
    pub fn lookup(
        &self,
        kind: ImpactKind,
        surface: SurfaceType,
        energy_j: f32,
    ) -> ImpactResult<'_> {
        let Some(cue) = self.cue_index(kind, surface) else {
            return ImpactResult::NOTHING;
        };
        let cue = &self.cues[cue as usize];
        ImpactResult {
            vfx: cue.vfx.map(|i| self.effect_names[i as usize].as_str()),
            decals: cue.decals.map(|i| self.decal_names[i as usize].as_str()),
            sound: cue.sound,
            scale: curve(&cue.energy_curve, energy_j),
        }
    }

    /// [`Self::lookup`] for each hit, appended to `out`: a shotgun's pellets, an explosion's
    /// fragments.
    pub fn lookup_batch<'a>(&'a self, hits: &[ImpactEvent], out: &mut Vec<ImpactResult<'a>>) {
        out.extend(
            hits.iter()
                .map(|hit| self.lookup(hit.kind, hit.surface, hit.energy_j)),
        );
    }
}

/// `start` and the names it falls back to, in order; `None` when the chain loops.
fn chain(start: &str, fallbacks: &BTreeMap<String, String>) -> Option<Vec<String>> {
    let mut out = vec![start.to_string()];
    let mut at = start;
    while let Some(next) = fallbacks.get(at) {
        if out.iter().any(|seen| seen == next) {
            return None;
        }
        out.push(next.clone());
        at = next;
    }
    Some(out)
}

fn curve_ok(points: &[(f32, f32)]) -> bool {
    points
        .iter()
        .all(|(e, s)| e.is_finite() && s.is_finite() && *s >= 0.0)
        && points.windows(2).all(|w| w[0].0 < w[1].0)
}

/// The curve at `energy`: linear between points, held past the ends, 1 when empty.
fn curve(points: &[(f32, f32)], energy: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 1.0;
    };
    if energy.is_nan() || energy <= first.0 {
        return first.1;
    }
    if energy >= last.0 {
        return last.1;
    }
    let i = points.partition_point(|p| p.0 <= energy);
    let (a, b) = (points[i - 1], points[i]);
    a.1 + (b.1 - a.1) * (energy - a.0) / (b.0 - a.0)
}

/// A hit for the impact table, sent by gameplay in client builds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactEvent {
    pub kind: ImpactKind,
    /// From the hit collider's `PhysicsMaterial`.
    pub surface: SurfaceType,
    pub position: WorldPos,
    /// Out of the surface. The effect spawns with its +Z along it, as decals do.
    pub normal: Vec3,
    pub energy_j: f32,
    pub seed: VfxSeed,
    pub instigator: Option<Entity>,
    /// The gameplay tick of the hit, kept for seeding and logs.
    pub tick: u64,
}

impl Event for ImpactEvent {}

impl ImpactEvent {
    pub fn new(
        kind: ImpactKind,
        surface: SurfaceType,
        position: WorldPos,
        normal: Vec3,
        seed: VfxSeed,
    ) -> Self {
        Self {
            kind,
            surface,
            position,
            normal,
            energy_j: 0.0,
            seed,
            instigator: None,
            tick: 0,
        }
    }
}

/// A sound cue an impact left, sent by [`ImpactPlugin`] for the game's audio bridge to play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactSound {
    pub sound: SoundEventId,
    pub position: WorldPos,
    pub scale: f32,
    pub instigator: Option<Entity>,
}

impl Event for ImpactSound {}

/// What [`Impacts::fire`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactOutcome {
    pub spawned_vfx: bool,
    pub placed_decal: bool,
    pub sound: Option<SoundEventId>,
    pub scale: f32,
}

/// What an [`Impacts`] has done since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpactStats {
    pub fired: u64,
    pub effects: u64,
    pub decals: u64,
    pub sounds: u64,
    /// Effect spawns or decals that failed (a full instance pool, a bad normal).
    pub failed: u64,
}

/// A cooked table bound to loaded effects and decal sets.
pub struct Impacts {
    table: ImpactTable,
    effects: Vec<VfxSystemId>,
    /// Per effect, whether it declares a settable float `energy_scale` (VFX-18): found on its
    /// first fire, since binding sees only names.
    energy_param: Vec<Option<bool>>,
    decals: Vec<DecalSet>,
    stats: ImpactStats,
}

/// The user parameter an impact's energy curve sets on its effect.
pub const ENERGY_SCALE: ParamId = ParamId::from_name("energy_scale");

impl Impacts {
    /// Resolves every effect and decal name the table uses. Fails, listing each, on a name
    /// the resolvers do not know.
    pub fn bind(
        table: ImpactTable,
        mut effect: impl FnMut(&str) -> Option<VfxSystemId>,
        mut decals: impl FnMut(&str) -> Option<DecalSet>,
    ) -> Result<Self, ImpactTableError> {
        let mut issues = Vec::new();
        let effects: Vec<VfxSystemId> = table
            .effect_names
            .iter()
            .map(|n| {
                effect(n).unwrap_or_else(|| {
                    issues.push(ImpactTableIssue::UnboundEffect(n.clone()));
                    VfxSystemId(u32::MAX)
                })
            })
            .collect();
        let decals: Vec<DecalSet> = table
            .decal_names
            .iter()
            .map(|n| {
                decals(n).unwrap_or_else(|| {
                    issues.push(ImpactTableIssue::UnboundDecals(n.clone()));
                    DecalSet::default()
                })
            })
            .collect();
        if !issues.is_empty() {
            return Err(ImpactTableError::Invalid(issues));
        }
        Ok(Self {
            table,
            energy_param: vec![None; effects.len()],
            effects,
            decals,
            stats: ImpactStats::default(),
        })
    }

    pub fn table(&self) -> &ImpactTable {
        &self.table
    }

    pub fn stats(&self) -> ImpactStats {
        self.stats
    }

    /// Spawns the hit's effect through `vfx` with +Z along the normal, leaves its decal in
    /// `decals` (scaled by the energy curve) and returns the sound cue for the caller to play.
    /// An effect that declares a settable float `energy_scale` ([`ENERGY_SCALE`]) gets the
    /// energy curve's value in it; other effects spawn as before.
    /// A failed spawn or decal is counted and skipped, so one bad hit never stops a burst.
    pub fn fire(
        &mut self,
        event: &ImpactEvent,
        vfx: &Vfx,
        decals: Option<&mut DecalPool>,
    ) -> ImpactOutcome {
        self.stats.fired += 1;
        let mut outcome = ImpactOutcome {
            spawned_vfx: false,
            placed_decal: false,
            sound: None,
            scale: 1.0,
        };
        let Some(cue) = self.table.cue_index(event.kind, event.surface) else {
            return outcome;
        };
        let cue = &self.table.cues[cue as usize];
        let scale = curve(&cue.energy_curve, event.energy_j);
        outcome.scale = scale;
        outcome.sound = cue.sound;
        if cue.sound.is_some() {
            self.stats.sounds += 1;
        }
        if let Some(effect) = cue.vfx {
            let n = event.normal.normalize_or_zero();
            let rotation = if n.length() > 0.5 {
                arc_from_z(n)
            } else {
                euc_math::Quat::IDENTITY
            };
            let system = self.effects[effect as usize];
            let takes_energy = *self.energy_param[effect as usize].get_or_insert_with(|| {
                vfx.with_world(|w| {
                    w.check_param(system, ENERGY_SCALE, VfxParamValue::Float(1.0))
                        .is_ok()
                })
            });
            let mut params = VfxParams::default();
            if takes_energy {
                params = params.with(ENERGY_SCALE, VfxParamValue::Float(scale));
            }
            let spawn = SpawnVfx {
                system,
                at: VfxAttach::World {
                    position: event.position,
                    rotation,
                },
                seed: event.seed,
                importance: VfxImportance::Normal,
                owner: None,
                tick: event.tick,
                params,
                occluder: None,
            };
            match vfx.spawn(spawn) {
                Ok(_) => {
                    outcome.spawned_vfx = true;
                    self.stats.effects += 1;
                }
                Err(_) => self.stats.failed += 1,
            }
        }
        // An energy curve at 0 means no mark at this energy: nothing is placed and nothing
        // fails (VFX-24).
        if let (Some(set), Some(pool)) = (cue.decals, decals)
            && scale > 0.0
        {
            let set = &self.decals[set as usize];
            match pool.spawn_scaled(set, event.position, event.normal, event.seed, scale) {
                Ok(_) => {
                    outcome.placed_decal = true;
                    self.stats.decals += 1;
                }
                Err(_) => self.stats.failed += 1,
            }
        }
        outcome
    }
}

/// The shared state [`ImpactPlugin`]'s systems use: the bound table and the decal pool.
#[derive(Clone)]
pub struct ImpactHandle {
    inner: Arc<Mutex<(Impacts, Option<DecalPool>)>>,
}

impl ImpactHandle {
    /// `decals` is the pool impact marks go to; `None` leaves no marks.
    pub fn new(impacts: Impacts, decals: Option<DecalPool>) -> Self {
        Self {
            inner: Arc::new(Mutex::new((impacts, decals))),
        }
    }

    fn lock(&self) -> MutexGuard<'_, (Impacts, Option<DecalPool>)> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stats(&self) -> ImpactStats {
        self.lock().0.stats()
    }

    /// Runs `f` on the decal pool, to advance its fades or read it.
    pub fn with_decals<R>(&self, f: impl FnOnce(Option<&mut DecalPool>) -> R) -> R {
        f(self.lock().1.as_mut())
    }

    /// Fires the [`ImpactEvent`]s of the previous schedule run and sends an [`ImpactSound`]
    /// for each cue. Returns how many hits it fired.
    pub fn drain(&self, world: &mut World, vfx: &Vfx) -> u32 {
        let events = world.read_events::<ImpactEvent>();
        if events.is_empty() {
            return 0;
        }
        let mut sounds = Vec::new();
        {
            let mut guard = self.lock();
            let (impacts, pool) = &mut *guard;
            for event in &events {
                let outcome = impacts.fire(event, vfx, pool.as_mut());
                if let Some(sound) = outcome.sound {
                    sounds.push(ImpactSound {
                        sound,
                        position: event.position,
                        scale: outcome.scale,
                        instigator: event.instigator,
                    });
                }
            }
        }
        for sound in sounds {
            world.send_event(sound);
        }
        events.len() as u32
    }
}

/// Registers `vfx.impacts`, which drains [`ImpactEvent`]s through an [`ImpactHandle`], in the
/// same schedule runs as `vfx.drain`.
pub struct ImpactPlugin {
    pub vfx: Vfx,
    pub impacts: ImpactHandle,
}

impl ImpactPlugin {
    pub fn install(&self, world: &mut World) {
        for label in DRAIN_LABELS {
            let (vfx, impacts) = (self.vfx.clone(), self.impacts.clone());
            world.add_scheduled_system(
                label,
                SystemDesc {
                    name: "vfx.impacts",
                    reads: &[],
                    writes: &[],
                },
                move |world| {
                    impacts.drain(world, &vfx);
                },
            );
        }
    }
}

const DRAIN_LABELS: [ScheduleLabel; 5] = [
    ScheduleLabel::PreTick,
    ScheduleLabel::Tick,
    ScheduleLabel::PostTick,
    ScheduleLabel::Extract,
    ScheduleLabel::Frame,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_curve_is_linear_and_held() {
        let c = [(100.0, 0.5), (300.0, 1.5)];
        assert_eq!(curve(&c, 0.0), 0.5);
        assert_eq!(curve(&c, 100.0), 0.5);
        assert!((curve(&c, 200.0) - 1.0).abs() < 1e-6);
        assert_eq!(curve(&c, 1e9), 1.5);
        assert_eq!(curve(&c, f32::NAN), 0.5);
        assert_eq!(curve(&[], 50.0), 1.0);
        assert!(!curve_ok(&[(1.0, 1.0), (1.0, 2.0)]));
        assert!(!curve_ok(&[(1.0, -1.0)]));
    }

    #[test]
    fn kind_hash_is_fnv1a() {
        assert_eq!(ImpactKind::from_name("").0, 0x811c_9dc5);
        assert_eq!(ImpactKind::from_name("a").0, 0xe40c_292c);
    }

    #[test]
    fn chains_stop_at_loops() {
        let mut f = BTreeMap::new();
        f.insert("a".to_string(), "b".to_string());
        f.insert("b".to_string(), "c".to_string());
        assert_eq!(chain("a", &f).unwrap(), ["a", "b", "c"]);
        f.insert("c".to_string(), "a".to_string());
        assert!(chain("a", &f).is_none());
    }
}
