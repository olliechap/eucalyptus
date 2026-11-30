//! The automatic link pass: scans wall edges for drops to lower ground (up to the drop limit),
//! mantles up onto ledges (up to the mantle limit) and jumps over gaps (up to the gap limit),
//! checking the way is clear in the heightfield.

use euc_math::Vec3;
use euc_nav::{AgentProfile, NavLink, NavLinkKind, TileParts};

use crate::raster::Compact;
use crate::AutoLinkConfig;

/// How far past a wall edge the mantle search looks for the ledge's walkable top.
const MANTLE_REACH_M: f32 = 1.5;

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
                    while ledge.is_none() && d <= profile.radius_m * 2.0 + MANTLE_REACH_M {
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
