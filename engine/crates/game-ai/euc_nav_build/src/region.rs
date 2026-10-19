//! Region partitioning of the compact heightfield: a distance field with watershed flooding,
//! or monotone row sweeps; then small islands are dropped and small regions merged.

use std::collections::BTreeMap;

use crate::raster::{Compact, NONE};

/// Region codes from here up mark live cells in the tile border, one per side, so contours
/// keep a corner where the border turns.
pub(crate) const BORDER: u16 = 0xfff0;
/// Highest ordinary region id.
pub(crate) const MAX_REGION: u16 = BORDER - 1;
const MULTI: u32 = u32::MAX;

/// True for a border region code.
pub(crate) fn is_border(r: u16) -> bool {
    r >= BORDER
}

/// Starts every region array: border cells marked by side, the rest unassigned.
pub(crate) fn start(grid: &Compact) -> Vec<u16> {
    let s = grid.spec;
    grid.cells
        .iter()
        .map(|c| {
            if c.area == crate::raster::NULL_AREA || s.interior(c.x, c.z) {
                0
            } else if c.x < s.border {
                BORDER
            } else if c.x >= s.border + s.inner {
                BORDER + 2
            } else if c.z < s.border {
                BORDER + 3
            } else {
                BORDER + 1
            }
        })
        .collect()
}

fn eligible(grid: &Compact, reg: &[u16], c: u32) -> bool {
    let cell = &grid.cells[c as usize];
    grid.alive(c) && grid.spec.interior(cell.x, cell.z) && !is_border(reg[c as usize])
}

/// Monotone partitioning of the cells `group` names; cells only join when their groups match.
/// New region ids start at `next`.
pub(crate) fn monotone(
    grid: &Compact,
    reg: &mut [u16],
    group: &dyn Fn(u32) -> Option<u32>,
    next: &mut u16,
) {
    #[derive(Clone, Copy)]
    struct Sweep {
        nei: u32,
        ns: u32,
        id: u16,
    }
    let mut tmp = vec![NONE; grid.cells.len()];
    let mut row: Vec<u32> = Vec::new();
    let mut sweeps: Vec<Sweep> = Vec::new();
    let mut prev: BTreeMap<u16, u32> = BTreeMap::new();
    for z in 0..grid.spec.d {
        row.clear();
        sweeps.clear();
        prev.clear();
        for x in 0..grid.spec.w {
            for c in grid.column(x, z) {
                let Some(g) = group(c) else { continue };
                let left = grid.nbr_same(c, 0);
                let s = if left != NONE && group(left) == Some(g) && tmp[left as usize] != NONE {
                    tmp[left as usize] as usize
                } else {
                    sweeps.push(Sweep {
                        nei: 0,
                        ns: 0,
                        id: 0,
                    });
                    sweeps.len() - 1
                };
                let down = grid.nbr_same(c, 3);
                if down != NONE && group(down) == Some(g) {
                    let nr = reg[down as usize];
                    if nr != 0 && !is_border(nr) {
                        let sw = &mut sweeps[s];
                        if sw.nei == 0 || sw.nei == u32::from(nr) {
                            sw.nei = u32::from(nr);
                            sw.ns += 1;
                            *prev.entry(nr).or_insert(0) += 1;
                        } else {
                            sw.nei = MULTI;
                        }
                    }
                }
                tmp[c as usize] = s as u32;
                row.push(c);
            }
        }
        for sw in sweeps.iter_mut() {
            sw.id = if sw.nei != 0
                && sw.nei != MULTI
                && prev.get(&(sw.nei as u16)).copied() == Some(sw.ns)
            {
                sw.nei as u16
            } else {
                let id = *next;
                *next = next.saturating_add(1).min(MAX_REGION);
                id
            };
        }
        for &c in &row {
            reg[c as usize] = sweeps[tmp[c as usize] as usize].id;
            tmp[c as usize] = NONE;
        }
    }
}

/// Distance in half-cells from each live cell to the nearest edge of its area, blurred.
fn distance_field(grid: &Compact) -> Vec<u32> {
    let n = grid.cells.len();
    let mut dist: Vec<u32> = (0..n as u32)
        .map(|c| {
            if !grid.alive(c) || (0..4).any(|d| grid.nbr_same(c, d) == NONE) {
                0
            } else {
                u32::MAX / 4
            }
        })
        .collect();
    let relax = |dist: &mut Vec<u32>, c: u32, d0: usize, d1: usize| {
        let a = grid.nbr_same(c, d0);
        if a == NONE {
            return;
        }
        let v = dist[a as usize] + 2;
        if v < dist[c as usize] {
            dist[c as usize] = v;
        }
        let b = grid.nbr_same(a, d1);
        if b != NONE {
            let v = dist[b as usize] + 3;
            if v < dist[c as usize] {
                dist[c as usize] = v;
            }
        }
    };
    for c in 0..n as u32 {
        relax(&mut dist, c, 0, 3);
        relax(&mut dist, c, 3, 2);
    }
    for c in (0..n as u32).rev() {
        relax(&mut dist, c, 2, 1);
        relax(&mut dist, c, 1, 0);
    }
    // Box blur, leaving cells near edges sharp.
    let mut out = dist.clone();
    for c in 0..n as u32 {
        let cd = dist[c as usize];
        if cd <= 2 {
            continue;
        }
        let mut sum = cd;
        for d in 0..4 {
            let a = grid.nbr_same(c, d);
            sum += if a == NONE { cd } else { dist[a as usize] };
        }
        out[c as usize] = (sum + 2) / 5;
    }
    out
}

/// Watershed partitioning of the interior cells. New region ids start at `next`.
pub(crate) fn watershed(grid: &Compact, reg: &mut [u16], next: &mut u16) {
    let dist = distance_field(grid);
    let n = grid.cells.len() as u32;
    let max = (0..n)
        .filter(|&c| eligible(grid, reg, c))
        .map(|c| dist[c as usize])
        .max()
        .unwrap_or(0);
    let mut level = (max + 1) & !1;
    let mut pending: Vec<u32> = (0..n).filter(|&c| eligible(grid, reg, c)).collect();
    // Deepest first, so each level only looks at the front of the list.
    pending.sort_by_key(|&c| (std::cmp::Reverse(dist[c as usize]), c));
    let mut stack: Vec<u32> = Vec::new();
    loop {
        level = level.saturating_sub(2);
        expand(grid, reg, &dist, &mut pending, level, 8);
        for &c in &pending {
            if dist[c as usize] < level {
                break;
            }
            if reg[c as usize] != 0 {
                continue;
            }
            let id = *next;
            if flood(grid, reg, &dist, c, level.saturating_sub(2), id, &mut stack) {
                *next = next.saturating_add(1).min(MAX_REGION);
            }
        }
        pending.retain(|&c| reg[c as usize] == 0);
        if level == 0 {
            break;
        }
    }
    expand(grid, reg, &dist, &mut pending, 0, usize::MAX);
    // Anything still unassigned is its own region.
    for &c in &pending {
        if reg[c as usize] == 0 {
            let id = *next;
            if flood(grid, reg, &dist, c, 0, id, &mut stack) {
                *next = next.saturating_add(1).min(MAX_REGION);
            }
        }
    }
}

fn flood(
    grid: &Compact,
    reg: &mut [u16],
    dist: &[u32],
    start: u32,
    level: u32,
    id: u16,
    stack: &mut Vec<u32>,
) -> bool {
    stack.clear();
    stack.push(start);
    reg[start as usize] = id;
    let mut count = 0;
    while let Some(c) = stack.pop() {
        // A cell touching another region stays unassigned; expansion settles it later.
        let touches = (0..4).any(|d| {
            let a = grid.nbr_same(c, d);
            a != NONE && {
                let r = reg[a as usize];
                r != 0 && !is_border(r) && r != id
            }
        });
        if touches {
            reg[c as usize] = 0;
            continue;
        }
        count += 1;
        for d in 0..4 {
            let a = grid.nbr_same(c, d);
            if a == NONE || !eligible(grid, reg, a) {
                continue;
            }
            if reg[a as usize] == 0 && dist[a as usize] >= level {
                reg[a as usize] = id;
                stack.push(a);
            }
        }
    }
    count > 0
}

fn expand(
    grid: &Compact,
    reg: &mut [u16],
    dist: &[u32],
    pending: &mut Vec<u32>,
    level: u32,
    max_iter: usize,
) {
    let mut changes: Vec<(u32, u16)> = Vec::new();
    let mut iter = 0;
    loop {
        changes.clear();
        for &c in pending.iter() {
            if dist[c as usize] < level {
                break;
            }
            if reg[c as usize] != 0 {
                continue;
            }
            let mut best: Option<(u32, u16)> = None;
            for d in 0..4 {
                let a = grid.nbr_same(c, d);
                if a == NONE {
                    continue;
                }
                let r = reg[a as usize];
                if r == 0 || is_border(r) {
                    continue;
                }
                let cand = (dist[a as usize], r);
                best = match best {
                    Some(b) if b.0 > cand.0 || (b.0 == cand.0 && b.1 <= cand.1) => Some(b),
                    _ => Some(cand),
                };
            }
            if let Some((_, r)) = best {
                changes.push((c, r));
            }
        }
        for &(c, r) in &changes {
            reg[c as usize] = r;
        }
        if !changes.is_empty() {
            pending.retain(|&c| reg[c as usize] == 0);
        }
        iter += 1;
        if changes.is_empty() || iter >= max_iter {
            break;
        }
    }
}

/// Drops islands of regions smaller than `min_area` cells that do not reach the tile border,
/// merges regions smaller than `merge_area` into their smallest neighbour, and renumbers
/// regions from 1 in cell order. Returns the region count.
pub(crate) fn merge_and_filter(
    grid: &Compact,
    reg: &mut [u16],
    min_area: u32,
    merge_area: u32,
) -> u16 {
    let ids = reg
        .iter()
        .filter(|r| !is_border(**r))
        .map(|r| usize::from(*r))
        .max()
        .unwrap_or(0)
        + 1;
    let mut size = vec![0u32; ids];
    let mut adj: Vec<Vec<u16>> = vec![Vec::new(); ids];
    let mut border = vec![false; ids];
    for c in 0..grid.cells.len() as u32 {
        let r = reg[c as usize];
        if r == 0 || is_border(r) {
            continue;
        }
        size[usize::from(r)] += 1;
        for d in 0..4 {
            let a = grid.nbr_any(c, d);
            if a == NONE || !grid.alive(a) {
                continue;
            }
            let o = reg[a as usize];
            if is_border(o) {
                border[usize::from(r)] = true;
            } else if o != 0 && o != r && grid.cells[a as usize].area == grid.cells[c as usize].area
            {
                let list = &mut adj[usize::from(r)];
                if !list.contains(&o) {
                    list.push(o);
                }
            }
        }
    }
    // Drop small islands.
    let mut seen = vec![false; ids];
    let mut dropped = vec![false; ids];
    let mut island: Vec<u16> = Vec::new();
    for r in 1..ids {
        if seen[r] || size[r] == 0 {
            continue;
        }
        island.clear();
        island.push(r as u16);
        seen[r] = true;
        let mut i = 0;
        while i < island.len() {
            for &o in &adj[usize::from(island[i])] {
                if !seen[usize::from(o)] {
                    seen[usize::from(o)] = true;
                    island.push(o);
                }
            }
            i += 1;
        }
        let total: u32 = island.iter().map(|r| size[usize::from(*r)]).sum();
        let at_border = island.iter().any(|r| border[usize::from(*r)]);
        if total < min_area && !at_border {
            for r in &island {
                dropped[usize::from(*r)] = true;
                size[usize::from(*r)] = 0;
            }
        }
    }
    // Merge small regions; `parent` chains merged regions to where they went.
    let mut parent: Vec<u16> = (0..ids as u16).collect();
    fn find(parent: &[u16], mut r: u16) -> u16 {
        while parent[usize::from(r)] != r {
            r = parent[usize::from(r)];
        }
        r
    }
    for _ in 0..64 {
        let mut changed = false;
        for r in 1..ids {
            if parent[r] != r as u16 || size[r] == 0 || size[r] >= merge_area {
                continue;
            }
            let target = adj[r]
                .iter()
                .map(|o| find(&parent, *o))
                .filter(|o| {
                    usize::from(*o) != r && !dropped[usize::from(*o)] && size[usize::from(*o)] > 0
                })
                .min_by_key(|o| (size[usize::from(*o)], *o));
            if let Some(t) = target {
                let t = usize::from(t);
                parent[r] = t as u16;
                size[t] += size[r];
                size[r] = 0;
                let moved = std::mem::take(&mut adj[r]);
                adj[t].extend(moved);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for r in reg.iter_mut() {
        if *r == 0 || is_border(*r) {
            continue;
        }
        *r = if dropped[usize::from(*r)] {
            0
        } else {
            find(&parent, *r)
        };
    }
    renumber(reg)
}
/// Renumbers regions from 1 in order of first cell. Returns the count.
pub(crate) fn renumber(reg: &mut [u16]) -> u16 {
    let mut map: BTreeMap<u16, u16> = BTreeMap::new();
    let mut next = 1u16;
    for r in reg.iter_mut() {
        if *r == 0 || is_border(*r) {
            continue;
        }
        let id = *map.entry(*r).or_insert_with(|| {
            let id = next;
            next = next.saturating_add(1).min(MAX_REGION);
            id
        });
        *r = id;
    }
    next - 1
}
