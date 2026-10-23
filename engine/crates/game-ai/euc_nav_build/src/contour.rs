//! Contour tracing around each region and simplification (Douglas-Peucker on walls, straight
//! edges between regions and along the tile border so both sides agree).

use std::collections::BTreeMap;

use crate::raster::{Compact, NONE};
use crate::region::is_border;

/// A traced corner: grid corner coordinates, height in voxels, the region across the edge that
/// ends here (0 for a wall), and whether that region is of another area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawVert {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub r: u16,
    pub area_edge: bool,
}

impl RawVert {
    /// A wall or an edge between areas: simplified like a wall, so both sides agree.
    fn refined(&self) -> bool {
        self.r == 0 || self.area_edge
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Contour {
    pub area: u8,
    pub raw: Vec<RawVert>,
    /// Simplified corners: grid x, height, grid z.
    pub verts: Vec<[i32; 3]>,
}

fn nbr_alive(grid: &Compact, c: u32, d: usize) -> u32 {
    let a = grid.nbr_any(c, d);
    if a != NONE && grid.alive(a) {
        a
    } else {
        NONE
    }
}

fn region_across(grid: &Compact, reg: &[u16], c: u32, d: usize) -> u16 {
    let a = nbr_alive(grid, c, d);
    if a == NONE {
        0
    } else {
        reg[a as usize]
    }
}

fn corner_height(grid: &Compact, c: u32, dir: usize) -> i32 {
    let dirp = (dir + 1) & 3;
    let mut h = grid.cells[c as usize].floor;
    let a = grid.nbr_any(c, dir);
    if a != NONE {
        h = h.max(grid.cells[a as usize].floor);
        let b = grid.nbr_any(a, dirp);
        if b != NONE {
            h = h.max(grid.cells[b as usize].floor);
        }
    }
    let a = grid.nbr_any(c, dirp);
    if a != NONE {
        h = h.max(grid.cells[a as usize].floor);
        let b = grid.nbr_any(a, dir);
        if b != NONE {
            h = h.max(grid.cells[b as usize].floor);
        }
    }
    h
}

/// Traces every region's contours. Also returns how many separate loops each region has; a
/// region with more than one has a hole or touches itself and must be split.
pub(crate) fn trace(grid: &Compact, reg: &[u16]) -> (Vec<Contour>, BTreeMap<u16, u32>) {
    let n = grid.cells.len();
    let mut flags = vec![0u8; n];
    for c in 0..n as u32 {
        let r = reg[c as usize];
        if r == 0 || is_border(r) {
            continue;
        }
        let mut f = 0u8;
        for d in 0..4 {
            if region_across(grid, reg, c, d) != r {
                f |= 1 << d;
            }
        }
        flags[c as usize] = f;
    }
    let mut contours = Vec::new();
    let mut loops: BTreeMap<u16, u32> = BTreeMap::new();
    for start in 0..n as u32 {
        if flags[start as usize] == 0 {
            continue;
        }
        let r = reg[start as usize];
        let mut dir = (0..4)
            .find(|d| flags[start as usize] & (1 << d) != 0)
            .unwrap_or(0);
        let start_dir = dir;
        let mut c = start;
        let mut raw = Vec::new();
        for _ in 0..200_000 {
            if flags[c as usize] & (1 << dir) != 0 {
                let cell = &grid.cells[c as usize];
                let (mut px, mut pz) = (cell.x, cell.z);
                match dir {
                    0 => pz += 1,
                    1 => {
                        px += 1;
                        pz += 1;
                    }
                    2 => px += 1,
                    _ => {}
                }
                raw.push(RawVert {
                    x: px,
                    y: corner_height(grid, c, dir),
                    z: pz,
                    r: region_across(grid, reg, c, dir),
                    area_edge: {
                        let a = nbr_alive(grid, c, dir);
                        a != NONE && grid.cells[a as usize].area != grid.cells[c as usize].area
                    },
                });
                flags[c as usize] &= !(1 << dir);
                dir = (dir + 1) & 3;
            } else {
                let a = nbr_alive(grid, c, dir);
                if a == NONE || reg[a as usize] != r {
                    break;
                }
                c = a;
                dir = (dir + 3) & 3;
            }
            if c == start && dir == start_dir {
                break;
            }
        }
        *loops.entry(r).or_insert(0) += 1;
        if raw.len() >= 3 {
            contours.push(Contour {
                area: grid.cells[start as usize].area,
                raw,
                verts: Vec::new(),
            });
        }
    }
    (contours, loops)
}

fn dist_pt_seg(px: i32, pz: i32, a: [i32; 3], b: [i32; 3]) -> f32 {
    let (px, pz) = (px as f32, pz as f32);
    let (ax, az, bx, bz) = (a[0] as f32, a[2] as f32, b[0] as f32, b[2] as f32);
    let (dx, dz) = (bx - ax, bz - az);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 0.0 {
        (((px - ax) * dx + (pz - az) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qz) = (ax + t * dx - px, az + t * dz - pz);
    qx * qx + qz * qz
}

/// Simplifies a contour: corners where the region across changes stay; walls and edges between
/// areas get Douglas-Peucker points within `max_error` cells and are split past `max_len` cells.
pub(crate) fn simplify(c: &mut Contour, max_error: f32, max_len: i32) {
    let raw = &c.raw;
    let n = raw.len();
    let mut out: Vec<([i32; 3], usize)> = Vec::new();
    let connected = raw.iter().any(|v| v.r != 0);
    if connected {
        for i in 0..n {
            let ii = (i + 1) % n;
            if raw[i].r != raw[ii].r || raw[i].area_edge != raw[ii].area_edge {
                out.push(([raw[i].x, raw[i].y, raw[i].z], i));
            }
        }
    }
    if out.is_empty() {
        let mut ll = 0;
        let mut ur = 0;
        for (i, v) in raw.iter().enumerate() {
            let (l, u) = (&raw[ll], &raw[ur]);
            if v.x < l.x || (v.x == l.x && v.z < l.z) {
                ll = i;
            }
            if v.x > u.x || (v.x == u.x && v.z > u.z) {
                ur = i;
            }
        }
        out.push(([raw[ll].x, raw[ll].y, raw[ll].z], ll));
        if ur != ll {
            out.push(([raw[ur].x, raw[ur].y, raw[ur].z], ur));
        }
    }
    let err2 = max_error * max_error;
    let mut i = 0;
    while i < out.len() && out.len() < n {
        let ii = (i + 1) % out.len();
        let (a, ai) = out[i];
        let (b, bi) = out[ii];
        let forward = b[0] > a[0] || (b[0] == a[0] && b[2] > a[2]);
        let (mut ci, endi, inc) = if forward {
            ((ai + 1) % n, bi, 1)
        } else {
            ((bi + n - 1) % n, ai, n - 1)
        };
        let mut best: Option<(f32, usize)> = None;
        if raw[(ai + 1) % n].refined() {
            while ci != endi {
                let d = dist_pt_seg(raw[ci].x, raw[ci].z, a, b);
                if d > err2 && best.is_none_or(|bst| d > bst.0) {
                    best = Some((d, ci));
                }
                ci = (ci + inc) % n;
            }
        }
        match best {
            Some((_, k)) => out.insert(i + 1, ([raw[k].x, raw[k].y, raw[k].z], k)),
            None => i += 1,
        }
    }
    if max_len > 0 {
        let mut i = 0;
        while i < out.len() && out.len() < n {
            let ii = (i + 1) % out.len();
            let (a, ai) = out[i];
            let (b, bi) = out[ii];
            let mut split = None;
            if raw[(ai + 1) % n].refined() {
                let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
                if dx * dx + dz * dz > max_len * max_len {
                    let pts = if bi < ai { bi + n - ai } else { bi - ai };
                    if pts > 1 {
                        let forward = b[0] > a[0] || (b[0] == a[0] && b[2] > a[2]);
                        split = Some(if forward {
                            (ai + pts / 2) % n
                        } else {
                            (ai + pts.div_ceil(2)) % n
                        });
                    }
                }
            }
            match split {
                Some(k) => out.insert(i + 1, ([raw[k].x, raw[k].y, raw[k].z], k)),
                None => i += 1,
            }
        }
    }
    let mut verts: Vec<[i32; 3]> = out.into_iter().map(|(v, _)| v).collect();
    // Drop repeated corners.
    let mut k = 0;
    while verts.len() > 1 && k < verts.len() {
        let next = (k + 1) % verts.len();
        if verts[k][0] == verts[next][0] && verts[k][2] == verts[next][2] {
            verts.remove(next);
        } else {
            k += 1;
        }
    }
    c.verts = verts;
}
