//! The `.mnav` binary format: little-endian, a `MNAV` magic, a version, then tiles.
//!
//! Version 2 holds convex polygons over shared vertices with neighbour codes, the detail
//! mesh and the tile's links. The BV-tree is rebuilt on load, which is deterministic. Version
//! 1 files (merged rectangles) are refused with [`NavError::OldVersion`].

use euc_math::{DVec3, WorldPos};

use crate::tile::{DetailMesh, NavLink, NavLinkKind, NavPoly, TileParts};
use crate::{
    AgentProfile, AreaId, GateId, NavError, NavLayer, NavTile, NavTileKey, MAX_VERTS_PER_POLY,
};

pub const MNAV_EXTENSION: &str = "mnav";
pub const MNAV_VERSION: u16 = 3;
const MAGIC: &[u8; 4] = b"MNAV";

/// `.mnav` bytes of `tiles`, in the order given: what a streamed cell's nav payload holds.
pub fn encode_tiles(tiles: &[&NavTile]) -> Vec<u8> {
    write_mesh(tiles)
}

/// The tiles of `.mnav` bytes, in file order, without putting them in a mesh. Refuses bad
/// magic, old or newer versions and inconsistent data.
pub fn decode_tiles(bytes: &[u8]) -> Result<Vec<NavTile>, NavError> {
    read_mesh(bytes)
}

pub(crate) fn write_mesh(tiles: &[&NavTile]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&MNAV_VERSION.to_le_bytes());
    out.extend_from_slice(&(tiles.len() as u32).to_le_bytes());
    for tile in tiles {
        write_tile(tile, &mut out);
    }
    out
}

fn f32s(out: &mut Vec<u8>, v: &[f32]) {
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

fn pos(out: &mut Vec<u8>, p: WorldPos) {
    for v in [p.0.x, p.0.y, p.0.z] {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn write_tile(tile: &NavTile, out: &mut Vec<u8>) {
    out.extend_from_slice(&tile.key.x.to_le_bytes());
    out.extend_from_slice(&tile.key.z.to_le_bytes());
    out.push(tile.key.layer.0);
    pos(out, tile.origin);
    f32s(out, &[tile.size_m]);
    string(out, &tile.agent.name);
    f32s(
        out,
        &[
            tile.agent.radius_m,
            tile.agent.height_m,
            tile.agent.max_step_m,
            tile.agent.max_slope_rad,
        ],
    );
    out.extend_from_slice(&(tile.verts.len() as u32).to_le_bytes());
    for v in &tile.verts {
        f32s(out, v);
    }
    out.extend_from_slice(&(tile.polys.len() as u32).to_le_bytes());
    for p in &tile.polys {
        for v in p.verts {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for n in p.neis {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.push(p.vert_count);
        out.push(p.area.0);
    }
    out.extend_from_slice(&(tile.detail_meshes.len() as u32).to_le_bytes());
    for d in &tile.detail_meshes {
        out.extend_from_slice(&d.vert_base.to_le_bytes());
        out.extend_from_slice(&d.vert_count.to_le_bytes());
        out.extend_from_slice(&d.tri_base.to_le_bytes());
        out.extend_from_slice(&d.tri_count.to_le_bytes());
    }
    out.extend_from_slice(&(tile.detail_verts.len() as u32).to_le_bytes());
    for v in &tile.detail_verts {
        f32s(out, v);
    }
    out.extend_from_slice(&(tile.detail_tris.len() as u32).to_le_bytes());
    for t in &tile.detail_tris {
        out.extend_from_slice(t);
    }
    out.extend_from_slice(&(tile.links.len() as u32).to_le_bytes());
    for l in &tile.links {
        out.push(l.kind.code() as u8);
        pos(out, l.start);
        pos(out, l.end);
        f32s(out, &[l.radius_m, l.cost]);
        out.push(u8::from(l.bidirectional));
        out.push(l.area.0);
        match &l.anim_tag {
            Some(tag) => {
                out.push(1);
                string(out, tag);
            }
            None => out.push(0),
        }
        match l.gate {
            Some(g) => {
                out.push(1);
                out.extend_from_slice(&g.0.to_le_bytes());
            }
            None => out.push(0),
        }
        f32s(out, &[l.lip_m]);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], NavError> {
        let end = self.at.checked_add(n).ok_or(NavError::Truncated)?;
        let slice = self.bytes.get(self.at..end).ok_or(NavError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NavError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, NavError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, NavError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, NavError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, NavError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, NavError> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(NavError::Corrupt("a number is not finite".into()))
        }
    }

    fn f64(&mut self) -> Result<f64, NavError> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(NavError::Corrupt("a number is not finite".into()))
        }
    }

    fn vec3(&mut self) -> Result<[f32; 3], NavError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn pos(&mut self) -> Result<WorldPos, NavError> {
        Ok(WorldPos(DVec3::new(self.f64()?, self.f64()?, self.f64()?)))
    }

    fn string(&mut self) -> Result<String, NavError> {
        let n = self.count(1)?;
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| NavError::Corrupt("text is not UTF-8".into()))
    }

    /// A count of items of `size` bytes, checked against what is left.
    fn count(&mut self, size: usize) -> Result<usize, NavError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(size) > self.bytes.len() - self.at {
            return Err(NavError::Truncated);
        }
        Ok(n)
    }
}

pub(crate) fn read_mesh(bytes: &[u8]) -> Result<Vec<NavTile>, NavError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4).map_err(|_| NavError::BadMagic)? != MAGIC {
        return Err(NavError::BadMagic);
    }
    let version = r.u16()?;
    if version == 1 {
        return Err(NavError::OldVersion(1));
    }
    if version > MNAV_VERSION || version == 0 {
        return Err(NavError::BadVersion(version));
    }
    let count = r.count(1)?;
    // The count is only known to fit in the bytes left: do not reserve by it.
    let mut tiles = Vec::new();
    for _ in 0..count {
        tiles.push(read_tile(&mut r, version)?);
    }
    if r.at != bytes.len() {
        return Err(NavError::Corrupt("bytes after the last tile".into()));
    }
    Ok(tiles)
}

fn read_tile(r: &mut Reader, version: u16) -> Result<NavTile, NavError> {
    let key = NavTileKey {
        x: r.i32()?,
        z: r.i32()?,
        layer: NavLayer(r.u8()?),
    };
    let origin = r.pos()?;
    let size_m = r.f32()?;
    let name = r.string()?;
    let agent = AgentProfile {
        name,
        radius_m: r.f32()?,
        height_m: r.f32()?,
        max_step_m: r.f32()?,
        max_slope_rad: r.f32()?,
        layer: key.layer,
    };
    let mut parts = TileParts {
        key: Some(key),
        origin,
        agent,
        size_m,
        ..TileParts::default()
    };
    let n = r.count(12)?;
    for _ in 0..n {
        parts.verts.push(r.vec3()?);
    }
    let n = r.count(4 * MAX_VERTS_PER_POLY + 2)?;
    for _ in 0..n {
        let mut verts = [0u16; MAX_VERTS_PER_POLY];
        let mut neis = [0u16; MAX_VERTS_PER_POLY];
        for v in &mut verts {
            *v = r.u16()?;
        }
        for v in &mut neis {
            *v = r.u16()?;
        }
        parts.polys.push(NavPoly {
            verts,
            neis,
            vert_count: r.u8()?,
            area: AreaId(r.u8()?),
        });
    }
    let n = r.count(12)?;
    for _ in 0..n {
        parts.detail_meshes.push(DetailMesh {
            vert_base: r.u32()?,
            vert_count: r.u16()?,
            tri_base: r.u32()?,
            tri_count: r.u16()?,
        });
    }
    let n = r.count(12)?;
    for _ in 0..n {
        parts.detail_verts.push(r.vec3()?);
    }
    let n = r.count(4)?;
    for _ in 0..n {
        parts.detail_tris.push(r.array()?);
    }
    let n = r.count(60)?;
    for _ in 0..n {
        let kind = NavLinkKind::from_code(u32::from(r.u8()?))
            .ok_or_else(|| NavError::Corrupt("link kind".into()))?;
        if version < 3 && kind == NavLinkKind::Climb {
            return Err(NavError::Corrupt(
                "a custom link kind 23, which is now the climb link; bake the level again".into(),
            ));
        }
        let start = r.pos()?;
        let end = r.pos()?;
        let radius_m = r.f32()?;
        let cost = r.f32()?;
        let bidirectional = r.u8()? != 0;
        let area = AreaId(r.u8()?);
        let anim_tag = if r.u8()? != 0 {
            Some(r.string()?)
        } else {
            None
        };
        let gate = if r.u8()? != 0 {
            Some(GateId(r.u32()?))
        } else {
            None
        };
        // Version 2 had no climb links, so no lips.
        let lip_m = if version >= 3 { r.f32()? } else { 0.0 };
        parts.links.push(NavLink {
            kind,
            start,
            end,
            radius_m,
            bidirectional,
            cost,
            area,
            anim_tag,
            gate,
            lip_m,
        });
    }
    NavTile::from_parts(parts)
}
