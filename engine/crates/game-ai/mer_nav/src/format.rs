//! The `.mnav` binary format: little-endian, a `MNAV` magic, a version, then tiles.

use mer_math::{DVec3, WorldPos};

use crate::{AgentProfile, AreaId, NavError, NavLayer, NavPoly, NavPortal, NavTile, NavTileKey};

pub const MNAV_EXTENSION: &str = "mnav";
pub const MNAV_VERSION: u16 = 1;
const MAGIC: &[u8; 4] = b"MNAV";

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

pub(crate) fn write_tile(tile: &NavTile, out: &mut Vec<u8>) {
    let f32s = |out: &mut Vec<u8>, v: &[f32]| {
        for x in v {
            out.extend_from_slice(&x.to_le_bytes());
        }
    };
    out.extend_from_slice(&tile.key.x.to_le_bytes());
    out.extend_from_slice(&tile.key.z.to_le_bytes());
    out.push(tile.key.layer.0);
    for v in [tile.origin.0.x, tile.origin.0.y, tile.origin.0.z] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let name = tile.agent.name.as_bytes();
    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
    out.extend_from_slice(name);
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
        out.extend_from_slice(&p.first_vert.to_le_bytes());
        out.push(p.vert_count);
        out.push(p.area.0);
        out.extend_from_slice(&p.first_link.to_le_bytes());
        out.extend_from_slice(&p.link_count.to_le_bytes());
    }
    out.extend_from_slice(&(tile.links.len() as u32).to_le_bytes());
    for l in &tile.links {
        out.extend_from_slice(&l.to.to_le_bytes());
        f32s(out, &l.a);
        f32s(out, &l.b);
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
    if version > MNAV_VERSION || version == 0 {
        return Err(NavError::BadVersion(version));
    }
    let count = r.count(1)?;
    let mut tiles = Vec::with_capacity(count);
    for _ in 0..count {
        tiles.push(read_tile(&mut r)?);
    }
    if r.at != bytes.len() {
        return Err(NavError::Corrupt("bytes after the last tile".into()));
    }
    Ok(tiles)
}

fn read_tile(r: &mut Reader) -> Result<NavTile, NavError> {
    let key = NavTileKey {
        x: r.i32()?,
        z: r.i32()?,
        layer: NavLayer(r.u8()?),
    };
    let origin = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
    let name_len = r.count(1)?;
    let name = String::from_utf8(r.take(name_len)?.to_vec())
        .map_err(|_| NavError::Corrupt("agent name is not UTF-8".into()))?;
    let agent = AgentProfile {
        name,
        radius_m: r.f32()?,
        height_m: r.f32()?,
        max_step_m: r.f32()?,
        max_slope_rad: r.f32()?,
        layer: key.layer,
    };
    let mut tile = NavTile::empty(key, origin, &agent);
    let verts = r.count(12)?;
    for _ in 0..verts {
        tile.verts.push(r.vec3()?);
    }
    let polys = r.count(12)?;
    for _ in 0..polys {
        tile.polys.push(NavPoly {
            first_vert: r.u32()?,
            vert_count: r.u8()?,
            area: AreaId(r.u8()?),
            first_link: r.u32()?,
            link_count: r.u16()?,
        });
    }
    let links = r.count(26)?;
    for _ in 0..links {
        tile.links.push(NavPortal {
            to: r.u16()?,
            a: r.vec3()?,
            b: r.vec3()?,
        });
    }
    if tile.polys.len() > usize::from(u16::MAX) {
        return Err(NavError::Corrupt("too many polygons".into()));
    }
    for (i, p) in tile.polys.iter().enumerate() {
        let verts_end = p.first_vert as usize + usize::from(p.vert_count);
        let links_end = p.first_link as usize + usize::from(p.link_count);
        if p.vert_count < 3 || verts_end > tile.verts.len() {
            return Err(NavError::Corrupt(format!("polygon {i} vertices")));
        }
        if links_end > tile.links.len() {
            return Err(NavError::Corrupt(format!("polygon {i} links")));
        }
        if p.area.0 >= 64 {
            return Err(NavError::Corrupt(format!("polygon {i} area")));
        }
    }
    if tile
        .links
        .iter()
        .any(|l| usize::from(l.to) >= tile.polys.len())
    {
        return Err(NavError::Corrupt("a link points past the polygons".into()));
    }
    tile.finish();
    Ok(tile)
}
