//! Contours to convex polygons: ear-clipping triangulation in exact integer grid coordinates,
//! greedy merging into polygons of up to six vertices, shared vertices, and neighbour codes.

use std::collections::{BTreeMap, HashMap};

use euc_nav::MAX_VERTS_PER_POLY;

use crate::contour::Contour;
use crate::raster::GridSpec;

#[derive(Clone, Debug, Default)]
pub(crate) struct PolyMesh {
    /// Grid x, height in voxels, grid z.
    pub verts: Vec<[i32; 3]>,
    pub polys: Vec<Vec<u16>>,
    pub areas: Vec<u8>,
    pub neis: Vec<[u16; MAX_VERTS_PER_POLY]>,
    /// Contours that could not be triangulated and were left out.
    pub dropped: usize,
}

/// Positive when `p` is on the inside of `a -> b` in the runtime's winding.
fn side(a: [i64; 2], b: [i64; 2], p: [i64; 2]) -> i64 {
    (b[1] - a[1]) * (p[0] - a[0]) - (b[0] - a[0]) * (p[1] - a[1])
}

fn xz(v: [i32; 3]) -> [i64; 2] {
    [i64::from(v[0]), i64::from(v[2])]
}

fn in_triangle(a: [i64; 2], b: [i64; 2], c: [i64; 2], p: [i64; 2], strict: bool) -> bool {
    let (s1, s2, s3) = (side(a, b, p), side(b, c, p), side(c, a, p));
    if strict {
        s1 > 0 && s2 > 0 && s3 > 0
    } else {
        s1 >= 0 && s2 >= 0 && s3 >= 0
    }
}

/// Ear clipping of a simple polygon wound inside-positive. Returns index triangles.
fn triangulate(pts: &[[i64; 2]]) -> Option<Vec<[usize; 3]>> {
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    let mut tris = Vec::with_capacity(pts.len());
    while idx.len() > 3 {
        let m = idx.len();
        let mut best: Option<(i64, usize)> = None;
        for strict_pass in [false, true] {
            for k in 0..m {
                let (p, c, nx) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
                let (a, b, d) = (pts[p], pts[c], pts[nx]);
                if side(a, b, d) <= 0 {
                    continue;
                }
                let blocked = idx.iter().any(|&q| {
                    let v = pts[q];
                    q != p
                        && q != c
                        && q != nx
                        && v != a
                        && v != b
                        && v != d
                        && in_triangle(a, b, d, v, strict_pass)
                });
                if blocked {
                    continue;
                }
                let len = (a[0] - d[0]).pow(2) + (a[1] - d[1]).pow(2);
                if best.is_none_or(|bst| len < bst.0) {
                    best = Some((len, k));
                }
            }
            if best.is_some() {
                break;
            }
        }
        let (_, k) = best?;
        tris.push([idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]]);
        idx.remove(k);
    }
    if idx.len() == 3 {
        let (a, b, c) = (pts[idx[0]], pts[idx[1]], pts[idx[2]]);
        if side(a, b, c) > 0 {
            tris.push([idx[0], idx[1], idx[2]]);
        }
    }
    Some(tris)
}

/// The value of merging `a` and `b` (shared edge length squared) and their shared edges, if
/// the result is convex and small enough.
fn merge_value(a: &[u16], b: &[u16], verts: &[[i32; 3]]) -> Option<(i64, usize, usize)> {
    let (na, nb) = (a.len(), b.len());
    if na + nb - 2 > MAX_VERTS_PER_POLY {
        return None;
    }
    let mut shared = None;
    for i in 0..na {
        let (va0, va1) = (a[i], a[(i + 1) % na]);
        for j in 0..nb {
            if b[j] == va1 && b[(j + 1) % nb] == va0 {
                shared = Some((i, j));
            }
        }
    }
    let (ea, eb) = shared?;
    let p = |i: u16| xz(verts[usize::from(i)]);
    let convex = |x: u16, y: u16, z: u16| side(p(x), p(y), p(z)) > 0;
    if !convex(a[(ea + na - 1) % na], a[ea], b[(eb + 2) % nb]) {
        return None;
    }
    if !convex(b[(eb + nb - 1) % nb], b[eb], a[(ea + 2) % na]) {
        return None;
    }
    let (s, t) = (p(a[ea]), p(a[(ea + 1) % na]));
    Some(((s[0] - t[0]).pow(2) + (s[1] - t[1]).pow(2), ea, eb))
}

fn merge(a: &[u16], b: &[u16], ea: usize, eb: usize) -> Vec<u16> {
    let (na, nb) = (a.len(), b.len());
    let mut out = Vec::with_capacity(na + nb - 2);
    for i in 0..na - 1 {
        out.push(a[(ea + 1 + i) % na]);
    }
    for i in 0..nb - 1 {
        out.push(b[(eb + 1 + i) % nb]);
    }
    out
}

/// Builds the polygon mesh from simplified contours.
pub(crate) fn build(contours: &[Contour], spec: &GridSpec) -> PolyMesh {
    let mut mesh = PolyMesh::default();
    let mut weld: HashMap<(i32, i32), Vec<u16>> = HashMap::new();
    let mut add_vert = |mesh: &mut PolyMesh, v: [i32; 3]| -> u16 {
        let list = weld.entry((v[0], v[2])).or_default();
        for &i in list.iter() {
            if (mesh.verts[usize::from(i)][1] - v[1]).abs() <= 2 {
                return i;
            }
        }
        let i = mesh.verts.len().min(usize::from(u16::MAX)) as u16;
        mesh.verts.push(v);
        list.push(i);
        i
    };
    for c in contours {
        if c.verts.len() < 3 {
            continue;
        }
        let mut ids: Vec<u16> = c.verts.iter().map(|v| add_vert(&mut mesh, *v)).collect();
        ids.dedup();
        while ids.len() > 1 && ids.first() == ids.last() {
            ids.pop();
        }
        if ids.len() < 3 {
            continue;
        }
        let pts: Vec<[i64; 2]> = ids
            .iter()
            .map(|&i| xz(mesh.verts[usize::from(i)]))
            .collect();
        let signed: i64 = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        if signed == 0 {
            continue;
        }
        let (ids, pts) = if signed > 0 {
            (
                ids.iter().rev().copied().collect::<Vec<_>>(),
                pts.iter().rev().copied().collect::<Vec<_>>(),
            )
        } else {
            (ids, pts)
        };
        let Some(tris) = triangulate(&pts) else {
            mesh.dropped += 1;
            continue;
        };
        let mut polys: Vec<Vec<u16>> = tris
            .iter()
            .map(|t| vec![ids[t[0]], ids[t[1]], ids[t[2]]])
            .filter(|p| p[0] != p[1] && p[1] != p[2] && p[0] != p[2])
            .collect();
        loop {
            let mut best: Option<(i64, usize, usize, usize, usize)> = None;
            for i in 0..polys.len() {
                for j in i + 1..polys.len() {
                    if let Some((v, ea, eb)) = merge_value(&polys[i], &polys[j], &mesh.verts) {
                        if best.is_none_or(|b| v > b.0) {
                            best = Some((v, i, j, ea, eb));
                        }
                    }
                }
            }
            let Some((_, i, j, ea, eb)) = best else { break };
            let merged = merge(&polys[i], &polys[j], ea, eb);
            polys[i] = merged;
            polys.swap_remove(j);
        }
        for p in polys {
            mesh.polys.push(p);
            mesh.areas.push(c.area);
        }
    }
    neighbours(&mut mesh, spec);
    mesh
}

fn neighbours(mesh: &mut PolyMesh, spec: &GridSpec) {
    let mut edges: BTreeMap<(u16, u16), Vec<(usize, usize)>> = BTreeMap::new();
    for (p, poly) in mesh.polys.iter().enumerate() {
        let n = poly.len();
        for e in 0..n {
            let (a, b) = (poly[e], poly[(e + 1) % n]);
            edges.entry((a.min(b), a.max(b))).or_default().push((p, e));
        }
    }
    mesh.neis = vec![[0u16; MAX_VERTS_PER_POLY]; mesh.polys.len()];
    for list in edges.values() {
        for (k, &(p, e)) in list.iter().enumerate() {
            let poly = &mesh.polys[p];
            let (a, b) = (poly[e], poly[(e + 1) % poly.len()]);
            for &(q, f) in &list[k + 1..] {
                let other = &mesh.polys[q];
                let (c, d) = (other[f], other[(f + 1) % other.len()]);
                if a == d && b == c && mesh.neis[p][e] == 0 && mesh.neis[q][f] == 0 {
                    mesh.neis[p][e] = q as u16 + 1;
                    mesh.neis[q][f] = p as u16 + 1;
                }
            }
        }
    }
    let lo = spec.border;
    let hi = spec.border + spec.inner;
    for (p, poly) in mesh.polys.iter().enumerate() {
        let n = poly.len();
        for e in 0..n {
            if mesh.neis[p][e] != 0 {
                continue;
            }
            let a = mesh.verts[usize::from(poly[e])];
            let b = mesh.verts[usize::from(poly[(e + 1) % n])];
            let side = if a[0] == lo && b[0] == lo {
                Some(0)
            } else if a[2] == hi && b[2] == hi {
                Some(1)
            } else if a[0] == hi && b[0] == hi {
                Some(2)
            } else if a[2] == lo && b[2] == lo {
                Some(3)
            } else {
                None
            };
            if let Some(s) = side {
                mesh.neis[p][e] = 0x8000 | s;
            }
        }
    }
}
