//! From a [`ClothDesc`] to particles and constraints.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use euc_math::Vec3;

use super::contact::SelfContact;
use super::solve::{FoldBlock, Folds, LinkBlock, Links, Solver, Tether, LANES, TETHERS};
use super::ClothDesc;
use crate::types::PhysicsError;

/// How many part-filled blocks a link may still join; more only costs build time.
const OPEN_BLOCKS: usize = 32;

pub(super) struct Built {
    pub solver: Solver,
    pub targets: Vec<Vec3>,
    pub rest: Vec<Vec3>,
    pub particle_of: Vec<u16>,
}

struct Link {
    a: u16,
    b: u16,
    rest: f32,
}

pub(super) fn build(desc: &ClothDesc) -> Result<Built, PhysicsError> {
    let bad = |what: String| PhysicsError::InvalidDesc(what);

    // Weld vertices at the same position. Adding 0 makes -0 into 0.
    let mut welded: BTreeMap<[u32; 3], u16> = BTreeMap::new();
    let mut rest: Vec<Vec3> = Vec::new();
    let mut particle_of = Vec::with_capacity(desc.mesh.positions.len());
    for p in &desc.mesh.positions {
        let key = [p.x, p.y, p.z].map(|v| (v + 0.0).to_bits());
        particle_of.push(*welded.entry(key).or_insert_with(|| {
            rest.push(*p);
            (rest.len() - 1) as u16
        }));
    }
    let n = rest.len();

    // Triangles, area, and the corners across each edge.
    let mut area = vec![0.0f32; n];
    let mut triangles = Vec::with_capacity(desc.mesh.triangles.len());
    let mut edges: BTreeMap<(u16, u16), Vec<u16>> = BTreeMap::new();
    for t in &desc.mesh.triangles {
        let [a, b, c] = t.map(|i| particle_of[i as usize]);
        if a == b || b == c || c == a {
            continue;
        }
        let (pa, pb, pc) = (rest[a as usize], rest[b as usize], rest[c as usize]);
        let third = (pb - pa).cross(pc - pa).length() / 6.0;
        for (i, j, k) in [(a, b, c), (b, c, a), (c, a, b)] {
            area[i as usize] += third;
            edges.entry((i.min(j), i.max(j))).or_default().push(k);
        }
        triangles.push([a, b, c]);
    }
    if triangles.is_empty() {
        return Err(bad("a cloth needs a triangle".into()));
    }
    if let Some(i) = area.iter().position(|a| *a <= 1e-12) {
        let vertex = particle_of.iter().position(|p| *p as usize == i);
        return Err(bad(format!(
            "cloth vertex {} is in no triangle with an area",
            vertex.unwrap_or(0)
        )));
    }

    // Attachments.
    let mut anchors = Vec::with_capacity(desc.attachments.len());
    let mut targets = Vec::with_capacity(desc.attachments.len());
    let mut inv_mass: Vec<f32> = area.iter().map(|a| 1.0 / (a * desc.density)).collect();
    for a in &desc.attachments {
        let Some(&p) = particle_of.get(a.vertex as usize) else {
            return Err(bad(format!("cloth attachment to vertex {}", a.vertex)));
        };
        let target = a.target.unwrap_or(rest[p as usize]);
        // The two sides of a texture seam may both be attached, to one place.
        if inv_mass[p as usize] == 0.0
            && anchors
                .iter()
                .zip(&targets)
                .any(|(q, t)| *q == p && *t != target)
        {
            return Err(bad(format!(
                "cloth vertex {} is attached to two places",
                a.vertex
            )));
        }
        inv_mass[p as usize] = 0.0;
        anchors.push(p);
        targets.push(target);
    }

    // Every edge resists stretch, and the two triangles on an edge resist folding.
    let stretch: Vec<Link> = edges
        .keys()
        .map(|&(a, b)| Link {
            a,
            b,
            rest: (rest[a as usize] - rest[b as usize]).length(),
        })
        .collect();
    let mut folds = Vec::new();
    for (&(a, b), across) in &edges {
        for w in across.windows(2) {
            if w[0] != w[1] {
                folds.extend(fold([a, b, w[0], w[1]], &rest));
            }
        }
    }

    // A particle slips through a triangle where all three corners are far enough away, and no
    // point of one is farther from them all than half its longest side.
    let itself = desc.self_collision.then(|| {
        let longest = stretch.iter().fold(0.0f32, |m, l| m.max(l.rest));
        SelfContact::new(0.55 * longest, rest.clone(), inv_mass.clone())
    });
    let tethers = tethers(n, &stretch, &anchors, desc.max_stretch);
    // The last particle has no mass and no neighbours; the empty lanes of a block point at it.
    let len = (n + 1).next_multiple_of(LANES);
    inv_mass.resize(len, 0.0);
    area.resize(len, 0.0);
    let spare = (len - 1) as u16;
    let solver = Solver::new(
        desc,
        Links {
            blocks: link_blocks(&stretch, &inv_mass, spare),
            compliance: desc.stretch_compliance,
        },
        Folds {
            blocks: fold_blocks(&folds, &inv_mass, spare),
            compliance: desc.bend_compliance,
        },
        tethers,
        anchors,
        triangles,
        itself,
        inv_mass.clone(),
        area,
    );
    Ok(Built {
        solver,
        targets,
        rest,
        particle_of,
    })
}

struct Fold {
    at: [u16; 4],
    k: [f32; 4],
    rest: f32,
}

/// The fold of triangles `(a, b, c)` and `(a, b, d)` about `ab`. Laid flat, `ab` crosses `cd` at
/// `s` along the edge and `t` along `cd`; `None` for a triangle with no height over the edge.
fn fold(at: [u16; 4], rest: &[Vec3]) -> Option<Fold> {
    let [a, b, c, d] = at.map(|i| rest[i as usize]);
    let edge = b - a;
    let sq = edge.dot(edge);
    let along = |p: Vec3| (p - a).dot(edge) / sq;
    let height = |p: Vec3| (p - a - edge * along(p)).length();
    let (hc, hd) = (height(c), height(d));
    if hc.min(hd) <= 1e-3 * sq.sqrt() {
        return None;
    }
    let t = hc / (hc + hd);
    let s = along(c) * (1.0 - t) + along(d) * t;
    let k = [1.0 - s, s, t - 1.0, -t];
    let off = (a * k[0] + b * k[1] + c * k[2] + d * k[3]).length();
    Some(Fold {
        at,
        k,
        // Rounding leaves a flat sheet a hair off; hold that flat.
        rest: if off < 1e-4 * sq.sqrt() { 0.0 } else { off },
    })
}

/// Which block and lane each of `items` goes in, so that the lanes of a block share no particle:
/// a block then projects all of its lanes at once with the result of doing them in turn. First
/// fit over the open blocks, in order. Items that cannot move are left out.
fn pack<const N: usize>(
    items: impl Iterator<Item = [u16; N]>,
    inv_mass: &[f32],
) -> Vec<Option<(usize, usize)>> {
    let mut blocks: Vec<Vec<[u16; N]>> = Vec::new();
    let mut first_open = 0;
    items
        .map(|item| {
            if item.iter().all(|i| inv_mass[*i as usize] == 0.0) {
                return None;
            }
            let fits = |block: &Vec<[u16; N]>| {
                block.len() < LANES && !block.iter().flatten().any(|i| item.contains(i))
            };
            let at = match blocks[first_open..].iter().position(fits) {
                Some(i) => first_open + i,
                None => {
                    blocks.push(Vec::with_capacity(LANES));
                    first_open = first_open.max(blocks.len().saturating_sub(OPEN_BLOCKS));
                    blocks.len() - 1
                }
            };
            blocks[at].push(item);
            Some((at, blocks[at].len() - 1))
        })
        .collect()
}

fn block_count(places: &[Option<(usize, usize)>]) -> usize {
    places.iter().flatten().map(|p| p.0 + 1).max().unwrap_or(0)
}

fn link_blocks(links: &[Link], inv_mass: &[f32], spare: u16) -> Vec<LinkBlock> {
    let places = pack(links.iter().map(|l| [l.a, l.b]), inv_mass);
    let mut out = vec![LinkBlock::empty(spare); block_count(&places)];
    for (l, place) in links.iter().zip(places) {
        let Some((at, lane)) = place else { continue };
        let b = &mut out[at];
        (b.a[lane], b.b[lane]) = (l.a, l.b);
        b.rest[lane] = l.rest;
        b.wa[lane] = inv_mass[l.a as usize];
        b.wb[lane] = inv_mass[l.b as usize];
    }
    out
}

fn fold_blocks(folds: &[Fold], inv_mass: &[f32], spare: u16) -> Vec<FoldBlock> {
    let places = pack(folds.iter().map(|f| f.at), inv_mass);
    let mut out = vec![FoldBlock::empty(spare); block_count(&places)];
    for (f, place) in folds.iter().zip(places) {
        let Some((at, lane)) = place else { continue };
        let b = &mut out[at];
        b.at[lane] = f.at;
        b.k[lane] = f.k;
        b.w[lane] = f.at.map(|i| inv_mass[i as usize]);
        b.flat &= f.rest == 0.0;
        b.rest[lane] = f.rest;
    }
    out
}

/// Long-range attachments (Kim et al. 2012): the [`TETHERS`] nearest anchors of each particle
/// along the cloth's edges, and how far they are. A path along edges is never shorter than the
/// straight line, so the rest pose is never pulled in.
fn tethers(n: usize, stretch: &[Link], anchors: &[u16], max_stretch: f32) -> Vec<Tether> {
    let mut near: Vec<Vec<(u16, f32)>> = vec![Vec::new(); n];
    for l in stretch {
        near[l.a as usize].push((l.b, l.rest));
        near[l.b as usize].push((l.a, l.rest));
    }
    let mut found: Vec<Vec<(u16, f32)>> = vec![Vec::new(); n];
    // Distances are finite and not negative, so their bits order as they do.
    let mut heap: BinaryHeap<Reverse<(u32, u16, u16)>> =
        anchors.iter().map(|&a| Reverse((0, a, a))).collect();
    while let Some(Reverse((bits, at, anchor))) = heap.pop() {
        let list = &mut found[at as usize];
        if list.len() == TETHERS || list.iter().any(|(a, _)| *a == anchor) {
            continue;
        }
        let d = f32::from_bits(bits);
        list.push((anchor, d));
        for &(to, step) in &near[at as usize] {
            heap.push(Reverse(((d + step).to_bits(), to, anchor)));
        }
    }
    let mut out = Vec::new();
    for (i, list) in found.iter().enumerate() {
        // An anchor's nearest anchor is itself.
        if list.first().is_some_and(|(a, _)| *a as usize == i) {
            continue;
        }
        out.extend(list.iter().map(|&(anchor, length)| Tether {
            particle: i as u16,
            anchor,
            length: length * max_stretch,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{ClothAttachment, ClothMesh};
    use super::*;

    /// The solver reads a whole block before it writes any of it, so a particle twice in one
    /// would lose a correction. Every link and fold that can move is in exactly one lane.
    #[test]
    fn no_block_has_a_particle_twice() {
        let (cols, rows) = (20, 30);
        let desc = ClothDesc::new(
            ClothMesh::sheet(1.0, 1.5, cols, rows),
            (0..cols).map(ClothAttachment::at_rest).collect(),
        );
        let built = build(&desc).unwrap();
        let spare = built.solver.spare();
        let once = |at: &mut Vec<u16>| {
            at.retain(|i| *i != spare);
            let all = at.len();
            at.sort_unstable();
            at.dedup();
            assert_eq!(at.len(), all);
            all
        };
        let (links, folds) = built.solver.blocks();
        let ends: usize = links
            .iter()
            .map(|b| once(&mut b.a.iter().chain(&b.b).copied().collect()))
            .sum();
        let corners: usize = folds
            .iter()
            .map(|b| once(&mut b.at.iter().flatten().copied().collect()))
            .sum();
        // Across, down and one diagonal a square; the held row's 19 edges cannot move.
        let (c, r) = (cols as usize, rows as usize);
        let edges = (c - 1) * r + c * (r - 1) + (c - 1) * (r - 1);
        assert_eq!(ends, 2 * (edges - 19));
        // Every edge but the border's is a fold.
        assert_eq!(corners, 4 * (edges - 2 * (c - 1) - 2 * (r - 1)));
        // Few part-filled blocks: under 5% more than the fewest.
        assert!(links.len() * LANES * 100 < (edges - 19) * 105 + 800);
    }
}
