//! The automatic link pass: scans wall edges for drops to lower ground (up to the drop limit),
//! mantles up onto ledges (up to the mantle limit) and jumps over gaps (up to the gap limit),
//! checking the way is clear in the heightfield. A second pass finds climbs over walls.

use euc_math::Vec3;
use euc_nav::{AgentProfile, NavLink, NavLinkKind, TileParts};

use crate::raster::Compact;
use crate::AutoLinkConfig;

/// How far past a wall edge mantles and climbs look for somewhere to stand.
pub(crate) const LEDGE_REACH_M: f32 = 1.5;

fn dist_xz(a: Vec3, b: Vec3) -> f32 {
    {
        let (dx, dz) = (a.x - b.x, a.z - b.z);
        (dx * dx + dz * dz).sqrt()
    }
}

pub(crate) fn find(
    grid: &Compact,
    parts: &TileParts,
    cfg: &AutoLinkConfig,
    profile: &AgentProfile,
) -> Vec<NavLink> {
    let s = grid.spec;
    let col = |v: f32| (v / s.cs).floor() as i32 + s.border;
    let world_y = |v: i32| s.min.y + v as f32 * s.ch;
    let climb = profile.max_step_m;
    let height = profile.height_m;
    let blocked = |p: Vec3, y: f32| {
        let (gx, gz) = (col(p.x), col(p.z));
        if gx < 0 || gz < 0 || gx >= s.w || gz >= s.d {
            return true;
        }
        grid.solids[(gz * s.w + gx) as usize]
            .iter()
            .any(|&(lo, hi)| world_y(lo) < y + height && world_y(hi) > y + climb)
    };
    let floors = |p: Vec3| {
        let (gx, gz) = (col(p.x), col(p.z));
        grid.column(gx, gz)
            .map(move |c| (c, world_y(grid.cells[c as usize].floor)))
    };
    let clear = |a: Vec3, b: Vec3, y: f32| {
        let n = (dist_xz(a, b) / (s.cs * 0.5)).ceil().max(1.0) as usize;
        (0..=n).all(|k| !blocked(a.lerp(b, k as f32 / n as f32), y))
    };
    let mut out = Vec::new();
    let mut placed: Vec<Vec3> = Vec::new();
    let spacing = cfg.spacing_m.max(s.cs);
    for poly in &parts.polys {
        let n = usize::from(poly.vert_count);
        for e in 0..n {
            if poly.neis[e] != 0 {
                continue;
            }
            let v = |i: usize| {
                let p = parts.verts[usize::from(poly.verts[i % n])];
                Vec3::new(p[0], p[1], p[2])
            };
            let (a, b) = (v(e), v(e + 1));
            let len = dist_xz(a, b);
            if len < profile.radius_m {
                continue;
            }
            let out_dir = Vec3::new(-(b.z - a.z), 0.0, b.x - a.x).normalize_or_zero();
            let samples = (len / spacing).floor().max(1.0) as usize;
            for k in 0..samples {
                let p = a.lerp(b, (k as f32 + 0.5) / samples as f32);
                if placed.iter().any(|q| dist_xz(*q, p) < spacing * 0.9) {
                    continue;
                }
                let start = p - out_dir * 0.1;
                if cfg.drops {
                    let q = p + out_dir * (profile.radius_m * 2.0 + s.cs * 2.0);
                    if clear(p, q, p.y) {
                        let landing = floors(q)
                            .filter(|&(c, y)| {
                                grid.alive(c) && y < p.y - climb - 0.05 && y >= p.y - cfg.max_drop_m
                            })
                            .map(|(_, y)| y)
                            .fold(None, |m: Option<f32>, y| Some(m.map_or(y, |m| m.max(y))));
                        if let Some(y) = landing {
                            out.push(link(
                                parts,
                                NavLinkKind::Drop,
                                start,
                                Vec3::new(q.x, y, q.z),
                            ));
                            placed.push(p);
                            continue;
                        }
                    }
                }
                if cfg.mantles {
                    // The nearest walkable ledge top past the wall, low enough to climb onto
                    // and with headroom all the way over.
                    let mut d = profile.radius_m * 2.0 + s.cs;
                    let mut ledge = None;
                    while ledge.is_none() && d <= profile.radius_m * 2.0 + LEDGE_REACH_M {
                        let q = p + out_dir * d;
                        ledge = floors(q)
                            .filter(|&(c, y)| {
                                grid.alive(c)
                                    && y > p.y + climb + 0.05
                                    && y <= p.y + cfg.max_mantle_m
                            })
                            .map(|(_, y)| y)
                            .fold(None, |m: Option<f32>, y| {
                                Some(m.map_or(y, |m: f32| m.min(y)))
                            })
                            .filter(|&y| clear(p, q, y))
                            .map(|y| Vec3::new(q.x, y, q.z));
                        d += s.cs;
                    }
                    if let Some(top) = ledge {
                        out.push(link(parts, NavLinkKind::Vault, start, top));
                        placed.push(p);
                        continue;
                    }
                }
                if cfg.jumps {
                    let mut d = profile.radius_m * 2.0 + s.cs;
                    let mut gap = false;
                    while d <= profile.radius_m * 2.0 + cfg.max_jump_gap_m {
                        let q = p + out_dir * d;
                        if blocked(q, p.y) {
                            break;
                        }
                        if floors(q).all(|(_, y)| (y - p.y).abs() > climb * 2.0) {
                            gap = true;
                        }
                        let land =
                            floors(q).find(|&(c, y)| grid.alive(c) && (y - p.y).abs() <= climb);
                        if let (true, Some((_, y))) = (gap, land) {
                            out.push(link(
                                parts,
                                NavLinkKind::Jump,
                                start,
                                Vec3::new(q.x, y, q.z),
                            ));
                            placed.push(p);
                            break;
                        }
                        d += s.cs;
                    }
                }
            }
        }
    }
    if cfg.climbs {
        out.extend(climbs(grid, parts, cfg, profile));
    }
    out
}

/// Climbs over the walls at the mesh's edges. They keep their own spacing, so that turning them
/// on takes no other link away, and it counts height and direction, so each storey of a building and each side of a fence has its own.
fn climbs(
    grid: &Compact,
    parts: &TileParts,
    cfg: &AutoLinkConfig,
    profile: &AgentProfile,
) -> Vec<NavLink> {
    let s = grid.spec;
    let col = |v: f32| (v / s.cs).floor() as i32 + s.border;
    let world_y = |v: i32| s.min.y + v as f32 * s.ch;
    let step = profile.max_step_m + 0.05;
    let (radius, height) = (profile.radius_m, profile.height_m);
    // The solid parts of the column at `p`, in metres; `None` past the grid.
    let solids = |p: Vec3| {
        let (gx, gz) = (col(p.x), col(p.z));
        (gx >= 0 && gz >= 0 && gx < s.w && gz < s.d).then(|| {
            grid.solids[(gz * s.w + gx) as usize]
                .iter()
                .map(move |&(lo, hi)| (world_y(lo), world_y(hi)))
        })
    };
    // Nothing solid at `p` above a step over `low` and below `high`.
    let open = |p: Vec3, low: f32, high: f32| {
        solids(p).is_some_and(|mut c| c.all(|(lo, hi)| hi <= low + step || lo >= high))
    };
    let mut out = Vec::new();
    let mut placed: Vec<(Vec3, Vec3)> = Vec::new();
    let spacing = cfg.spacing_m.max(s.cs);
    for poly in &parts.polys {
        let n = usize::from(poly.vert_count);
        for e in 0..n {
            if poly.neis[e] != 0 {
                continue;
            }
            let v = |i: usize| {
                let p = parts.verts[usize::from(poly.verts[i % n])];
                Vec3::new(p[0], p[1], p[2])
            };
            let (a, b) = (v(e), v(e + 1));
            let len = dist_xz(a, b);
            if len < radius {
                continue;
            }
            let along = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or_zero();
            let out_dir = Vec3::new(-along.z, 0.0, along.x);
            let samples = (len / spacing).floor().max(1.0) as usize;
            for k in 0..samples {
                let p = a.lerp(b, (k as f32 + 0.5) / samples as f32);
                if placed.iter().any(|(q, way)| {
                    dist_xz(*q, p) < spacing * 0.9
                        && (q.y - p.y).abs() < height
                        && way.dot(out_dir) > 0.5
                }) {
                    continue;
                }
                let mut d = radius * 2.0 + s.cs;
                let mut found = None;
                while found.is_none() && d <= radius * 2.0 + LEDGE_REACH_M {
                    let q = p + out_dir * d;
                    let columns = (d / (s.cs * 0.5)).ceil() as usize;
                    let between = |k: usize| p.lerp(q, k as f32 / columns as f32);
                    // The highest point the way over to `land` passes, if the wall can be
                    // climbed there.
                    let top_to = |land: f32| -> Option<f32> {
                        let foot = p.y.min(land);
                        let mut top = p.y.max(land);
                        loop {
                            let mut over = top;
                            for k in 0..=columns {
                                for (lo, hi) in solids(between(k))? {
                                    if lo < top + height && hi > top + step {
                                        over = over.max(hi);
                                    }
                                }
                            }
                            if over - foot > cfg.max_climb_m {
                                return None;
                            }
                            if over == top {
                                break;
                            }
                            top = over;
                        }
                        if top - p.y <= step {
                            return None;
                        }
                        // Room for the body on the way up, eaves included, and on the way down.
                        let sides = [Vec3::ZERO, along * radius, along * -radius];
                        let up = sides
                            .iter()
                            .chain(&[out_dir * (radius * 0.5)])
                            .all(|o| open(p + *o, p.y, top + height));
                        let down = sides.iter().all(|o| open(q + *o, land, top + height));
                        if !(up && down) {
                            return None;
                        }
                        // A wall to hold on to: no opening in it taller than the agent.
                        let mut wall: Vec<(f32, f32)> = Vec::new();
                        for k in 0..=columns {
                            wall.extend(solids(between(k))?);
                        }
                        wall.sort_by(|a, b| a.0.total_cmp(&b.0));
                        let mut held = p.y;
                        for (lo, hi) in wall {
                            if lo - held > height {
                                break;
                            }
                            held = held.max(hi);
                        }
                        (top - held <= height).then_some(top)
                    };
                    let mut floors: Vec<f32> = grid
                        .column(col(q.x), col(q.z))
                        .filter(|&c| grid.alive(c))
                        .map(|c| world_y(grid.cells[c as usize].floor))
                        .collect();
                    floors.sort_by(f32::total_cmp);
                    found = floors.into_iter().find_map(|y| {
                        let top = top_to(y)?;
                        Some((Vec3::new(q.x, y, q.z), top))
                    });
                    d += s.cs;
                }
                let Some((land, top)) = found else {
                    continue;
                };
                let lip = top - p.y.max(land.y);
                if cfg.mantles && lip <= 0.0 && land.y - p.y <= cfg.max_mantle_m {
                    continue;
                }
                let start = p - out_dir * 0.1;
                let mut l = NavLink::climb(
                    parts.origin.offset(start),
                    parts.origin.offset(land),
                    lip,
                    false,
                );
                l.radius_m = 0.6;
                out.push(l);
                placed.push((p, out_dir));
            }
        }
    }
    out
}

fn link(parts: &TileParts, kind: NavLinkKind, a: Vec3, b: Vec3) -> NavLink {
    let mut l = NavLink::new(kind, parts.origin.offset(a), parts.origin.offset(b), false);
    l.radius_m = 0.6;
    l.anim_tag = Some(match kind {
        NavLinkKind::Drop => "drop".into(),
        NavLinkKind::Vault => "mantle".into(),
        _ => "jump".into(),
    });
    l
}
