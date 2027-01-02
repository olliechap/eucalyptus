//! Mesh LODs cooked into package levels that stream by distance (IO-26).
//!
//! A mesh source whose `.meta` sets `lods` (1 to [`MAX_MESH_LODS`]) cooks that many coarser
//! copies with [`crate::simplify_mesh`], LOD k keeping `lod_ratio`^k of the triangles. Each LOD
//! is a whole cooked mesh (`MSH2`, with meshlets of its own), so any level draws alone; the
//! collider is cooked from the finest mesh only.
//!
//! The cook's artifact is an `MLDS` record, every level coarsest first with its geometric
//! error in metres (in the mesh's own space; the finest is 0). A release package splits it
//! into one package level per LOD, each an `MLOD` record holding its index, every level's
//! error and its mesh, so level 0 alone gives a streamer each level's detail. The mesh
//! readers ([`crate::decode_cooked_mesh`] and the rest) read the mesh inside either record: the
//! finest of a set, a level's own.

use std::borrow::Cow;

use euc_asset_db::ImporterMeta;
use euc_reflect::settings::SettingValue;

use crate::codec::{Reader, Writer};
use crate::AssetError;

const MLDS_MAGIC: &[u8; 4] = b"MLDS";
const MLDS_VERSION: u16 = 1;
const MLOD_MAGIC: &[u8; 4] = b"MLOD";
const MLOD_VERSION: u16 = 1;

/// The most LODs a mesh cooks beside its finest: seven levels in all.
pub const MAX_MESH_LODS: u8 = 6;
/// The triangle share each LOD keeps of the one before it, by default.
pub const DEFAULT_LOD_RATIO: f32 = 0.5;

/// A mesh source's LOD options, from its `.meta` importer settings `lods` and `lod_ratio`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshLodSettings {
    /// Coarser copies to cook beside the finest mesh; 0 cooks none.
    pub lods: u8,
    /// The share of the triangles each LOD keeps of the one before it.
    pub ratio: f32,
}

impl Default for MeshLodSettings {
    fn default() -> Self {
        Self {
            lods: 0,
            ratio: DEFAULT_LOD_RATIO,
        }
    }
}

impl MeshLodSettings {
    /// Reads `lods` (a whole number 0 to [`MAX_MESH_LODS`]) and `lod_ratio` (0.1 to 0.9);
    /// a value out of range is an error naming the key.
    pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError> {
        let mut out = Self::default();
        let Some(importer) = importer else {
            return Ok(out);
        };
        let bad = |key: &str, value: &SettingValue, want: &str| {
            AssetError::Format(format!("mesh setting {key}: {value:?} is not {want}"))
        };
        for (key, value) in &importer.settings {
            match key.as_str() {
                "lods" => {
                    out.lods = value
                        .as_f64()
                        .filter(|v| {
                            v.fract() == 0.0 && (0.0..=f64::from(MAX_MESH_LODS)).contains(v)
                        })
                        .map(|v| v as u8)
                        .ok_or_else(|| bad(key, value, "a whole number from 0 to 6"))?;
                }
                "lod_ratio" => {
                    out.ratio = value
                        .as_f64()
                        .filter(|v| (0.1..=0.9).contains(v))
                        .map(|v| v as f32)
                        .ok_or_else(|| bad(key, value, "a share from 0.1 to 0.9"))?;
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

/// One package level of a split mesh (`MLOD`): its index, every level's error, its mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLevel {
    /// 0 is the coarsest.
    pub level: u8,
    /// Each level's geometric error in metres in the mesh's space, coarsest first; the last
    /// (the finest) is 0.
    pub errors_m: Vec<f32>,
    /// The level's cooked mesh (`MSH2`).
    pub mesh: Vec<u8>,
}

impl MeshLevel {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(MLOD_MAGIC, MLOD_VERSION);
        w.u8(self.level);
        w.len(self.errors_m.len());
        for e in &self.errors_m {
            w.f32(*e);
        }
        w.blob(&self.mesh);
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, _) = Reader::with_magic(bytes, MLOD_MAGIC, MLOD_VERSION, "mesh level")?;
        let level = r.u8()?;
        let errors_m = read_errors(&mut r)?;
        if usize::from(level) >= errors_m.len() {
            return Err(r.err("level past its level count").into());
        }
        let mesh = r.blob()?;
        r.end()?;
        Ok(Self {
            level,
            errors_m,
            mesh,
        })
    }
}

/// Every level's error: at least one, at most [`MAX_MESH_LODS`] + 1, finite, not negative and
/// falling to the finest.
fn read_errors(r: &mut Reader<'_>) -> Result<Vec<f32>, AssetError> {
    let count = r.len(4)?;
    if count == 0 || count > usize::from(MAX_MESH_LODS) + 1 {
        return Err(r.err("bad level count").into());
    }
    let errors: Vec<f32> = (0..count).map(|_| r.f32()).collect::<Result<_, _>>()?;
    if errors.iter().any(|e| !e.is_finite() || *e < 0.0) || errors.windows(2).any(|w| w[1] > w[0]) {
        return Err(r.err("bad level errors").into());
    }
    Ok(errors)
}

/// A cook's LOD set (`MLDS`): every level's error and mesh, coarsest first.
#[cfg(any(mesh, test))]
fn encode_set(levels: &[(f32, Vec<u8>)]) -> Vec<u8> {
    let mut w = Writer::with_magic(MLDS_MAGIC, MLDS_VERSION);
    w.len(levels.len());
    for (error, _) in levels {
        w.f32(*error);
    }
    for (_, mesh) in levels {
        w.blob(mesh);
    }
    w.finish()
}

fn decode_set(bytes: &[u8]) -> Result<Vec<(f32, Vec<u8>)>, AssetError> {
    let (mut r, _) = Reader::with_magic(bytes, MLDS_MAGIC, MLDS_VERSION, "mesh LOD set")?;
    let errors = read_errors(&mut r)?;
    let mut levels = Vec::with_capacity(errors.len());
    for error in errors {
        levels.push((error, r.blob()?));
    }
    r.end()?;
    Ok(levels)
}

/// True when `bytes` is a LOD set or a mesh level rather than a bare cooked mesh.
pub fn is_mesh_lod_record(bytes: &[u8]) -> bool {
    bytes.starts_with(MLDS_MAGIC) || bytes.starts_with(MLOD_MAGIC)
}

/// The cooked mesh (`MSH2`) a record holds: the finest of a LOD set, a level's own, or
/// `bytes` themselves.
pub(crate) fn cooked_mesh_payload(bytes: &[u8]) -> Result<Cow<'_, [u8]>, AssetError> {
    if bytes.starts_with(MLDS_MAGIC) {
        let mut levels = decode_set(bytes)?;
        let (_, finest) = levels.pop().expect("a set has a level");
        Ok(Cow::Owned(finest))
    } else if bytes.starts_with(MLOD_MAGIC) {
        Ok(Cow::Owned(MeshLevel::decode(bytes)?.mesh))
    } else {
        Ok(Cow::Borrowed(bytes))
    }
}

/// Each level's error in metres, coarsest first, from a LOD set or any of its levels; `[0.0]`
/// for a bare cooked mesh, which is one level.
pub fn mesh_level_errors(bytes: &[u8]) -> Result<Vec<f32>, AssetError> {
    if bytes.starts_with(MLDS_MAGIC) {
        Ok(decode_set(bytes)?.into_iter().map(|(e, _)| e).collect())
    } else if bytes.starts_with(MLOD_MAGIC) {
        Ok(MeshLevel::decode(bytes)?.errors_m)
    } else {
        Ok(vec![0.0])
    }
}

/// A LOD set as package levels, coarsest first, one `MLOD` record each; `None` for anything
/// else, which stays one level.
pub fn split_mesh_levels(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    if !bytes.starts_with(MLDS_MAGIC) {
        return None;
    }
    let levels = decode_set(bytes).ok()?;
    let errors_m: Vec<f32> = levels.iter().map(|(e, _)| *e).collect();
    Some(
        levels
            .into_iter()
            .enumerate()
            .map(|(level, (_, mesh))| {
                MeshLevel {
                    level: level as u8,
                    errors_m: errors_m.clone(),
                    mesh,
                }
                .encode()
            })
            .collect(),
    )
}

/// The cooked bytes of `mesh` with its LODs: `finest` (its `MSH2` bytes) alone when
/// `settings.lods` is 0, else an `MLDS` set of `settings.lods` coarser copies and `finest`.
/// A LOD the simplifier cannot make smaller than the one before is left out, so a small mesh
/// may get fewer levels than asked; so may a mesh with lightmap UVs, whose seams every LOD
/// keeps (LGT-71). The same mesh and settings give the same bytes.
#[cfg(mesh)]
pub fn cook_mesh_lods(
    mesh: &crate::MeshIr,
    finest: Vec<u8>,
    settings: &MeshLodSettings,
) -> Result<Vec<u8>, AssetError> {
    if settings.lods == 0 {
        return Ok(finest);
    }
    let triangles = mesh.triangle_count();
    let extent = mesh.bounds().map_or(0.0, |(lo, hi)| {
        (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max)
    });
    // Finest first while making them; the set is written coarsest first.
    let mut levels: Vec<(f32, Vec<u8>)> = vec![(0.0, finest)];
    let mut last = triangles;
    for k in 1..=settings.lods {
        let target = (triangles as f64 * f64::from(settings.ratio).powi(i32::from(k))) as usize;
        if target < 1 || target >= last {
            break;
        }
        let (lod, stats) = crate::simplify_mesh(
            mesh,
            &crate::SimplifySettings {
                max_triangles: target,
                max_error: 1.0,
                // The sloppy pass knows no seams, so it would join charts of a lightmap layout.
                force_count: mesh.lightmap_resolution == 0,
            },
        )?;
        if stats.triangles_out >= last || stats.triangles_out == 0 {
            break;
        }
        last = stats.triangles_out;
        let error = (stats.error * extent).max(levels.last().map_or(0.0, |l| l.0));
        levels.push((error, crate::encode_cooked_mesh(&lod)?));
    }
    if levels.len() == 1 {
        let (_, finest) = levels.pop().expect("one level");
        return Ok(finest);
    }
    levels.reverse();
    Ok(encode_set(&levels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn importer(settings: &[(&str, SettingValue)]) -> ImporterMeta {
        ImporterMeta {
            name: "gltf".into(),
            version: 1,
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        }
    }

    #[test]
    fn the_settings_read_and_refuse_bad_values() {
        assert_eq!(
            MeshLodSettings::from_importer(None).unwrap(),
            MeshLodSettings::default()
        );
        let read = MeshLodSettings::from_importer(Some(&importer(&[
            ("lods", SettingValue::Int(3)),
            ("lod_ratio", SettingValue::Float(0.25)),
        ])))
        .unwrap();
        assert_eq!((read.lods, read.ratio), (3, 0.25));
        for (key, value) in [
            ("lods", SettingValue::Int(7)),
            ("lods", SettingValue::Float(1.5)),
            ("lods", SettingValue::Text("two".into())),
            ("lod_ratio", SettingValue::Float(0.95)),
            ("lod_ratio", SettingValue::Float(0.0)),
        ] {
            let err = MeshLodSettings::from_importer(Some(&importer(&[(key, value)])))
                .unwrap_err()
                .to_string();
            assert!(err.contains(key), "{err}");
        }
    }

    #[test]
    fn the_records_round_trip_and_refuse_hostile_bytes() {
        let set = encode_set(&[(0.5, b"coarse".to_vec()), (0.0, b"fine".to_vec())]);
        assert!(is_mesh_lod_record(&set));
        assert_eq!(cooked_mesh_payload(&set).unwrap().as_ref(), b"fine");
        assert_eq!(mesh_level_errors(&set).unwrap(), [0.5, 0.0]);
        let levels = split_mesh_levels(&set).unwrap();
        assert_eq!(levels.len(), 2);
        let coarse = MeshLevel::decode(&levels[0]).unwrap();
        assert_eq!(
            coarse,
            MeshLevel {
                level: 0,
                errors_m: vec![0.5, 0.0],
                mesh: b"coarse".to_vec()
            }
        );
        assert_eq!(cooked_mesh_payload(&levels[1]).unwrap().as_ref(), b"fine");
        assert_eq!(mesh_level_errors(&levels[1]).unwrap(), [0.5, 0.0]);
        // A bare mesh is itself, one level, and does not split.
        assert_eq!(
            cooked_mesh_payload(b"MSH2...").unwrap().as_ref(),
            b"MSH2..."
        );
        assert_eq!(mesh_level_errors(b"MSH2...").unwrap(), [0.0]);
        assert!(split_mesh_levels(b"MSH2...").is_none());
        // Truncated anywhere, it errors.
        for cut in 0..set.len() {
            assert!(
                cooked_mesh_payload(&set[..cut]).is_err() || cut < 4,
                "{cut}"
            );
        }
        for cut in 4..levels[0].len() {
            assert!(MeshLevel::decode(&levels[0][..cut]).is_err(), "{cut}");
        }
        // A hostile level count, a level past it, rising or negative errors.
        let mut w = Writer::with_magic(MLDS_MAGIC, MLDS_VERSION);
        w.len(1 << 20);
        assert!(cooked_mesh_payload(&w.finish()).is_err());
        let past = MeshLevel {
            level: 2,
            errors_m: vec![0.5, 0.0],
            mesh: Vec::new(),
        };
        assert!(MeshLevel::decode(&past.encode()).is_err());
        for errors in [vec![0.0, 0.5], vec![-1.0], vec![f32::NAN]] {
            let level = MeshLevel {
                level: 0,
                errors_m: errors,
                mesh: Vec::new(),
            };
            assert!(MeshLevel::decode(&level.encode()).is_err());
        }
    }
}
