//! The height-field mesher: merged tops, merged walls, optional bottoms, UVs into the image.

use euc_renderer::MeshData;

use crate::{HeightField, UvMap, VoxelError, VoxelParams};

/// Quads in a mesh the mesher made (two triangles each).
pub fn quad_count(mesh: &MeshData) -> usize {
    mesh.indices.len() / 6
}

/// The mesh of `field`: a top face over each run of equal height, merged into rectangles, and
/// walls only where neighbouring columns (or a column and a hole) differ, merged into runs
/// along each edge. With [`VoxelParams::bottom`], bottoms close every column at height 0.
/// UVs follow `uv`: tops show their pixels, and a wall shows the pixels of the higher column's
/// edge, stretched down its height. With [`VoxelParams::merge_faces`] faces of one plane share
/// a vertex wherever position, normal and UV all agree, in the order the faces were made, so
/// the output is the same on every run; off, every pixel face is its own quad. A field with no
/// columns gives an empty mesh.
pub fn heightfield_mesh(
    field: &HeightField,
    uv: &UvMap,
    params: &VoxelParams,
) -> Result<MeshData, VoxelError> {
    window_mesh(field, [0, 0, field.width(), field.height()], uv, params)
}

/// The mesh of the pixels of `window` (x, y, width, height) of `field`, with positions relative
/// to the window's corner, as [`heightfield_mesh`] makes it for the whole field: tops (and
/// bottoms) of the window's pixels, and the walls on the edges the window owns. A window owns
/// the edges at its west and north sides and inside it, and the edges on the field's east and
/// south borders where it reaches them, so windows that tile a field own every edge once and
/// their meshes together close as the whole mesh does. A wall on the window's west or north
/// side reads the pixel beyond it. The window must lie inside the field.
pub(crate) fn window_mesh(
    field: &HeightField,
    window: [u32; 4],
    uv: &UvMap,
    params: &VoxelParams,
) -> Result<MeshData, VoxelError> {
    params.check()?;
    if uv.texture[0] == 0 || uv.texture[1] == 0 {
        return Err(VoxelError::Params(
            "the texture needs a size above 0".into(),
        ));
    }
    let [wx, wy, ww, wh] = window.map(u64::from);
    if wx + ww > u64::from(field.width()) || wy + wh > u64::from(field.height()) {
        return Err(VoxelError::Params(format!(
            "window {window:?} is outside the {}x{} field",
            field.width(),
            field.height()
        )));
    }
    let merge = params.merge_faces;
    let mut out = Builder::new(field, uv, params);
    out.corner = [window[0], window[1]];
    for (x, y, w, h, level) in rectangles(window, merge, |x, y| field.get(x, y)) {
        out.top(x, y, w, h, level);
    }
    if params.bottom {
        for (x, y, w, h, _) in rectangles(window, merge, |x, y| field.get(x, y).map(|_| 0)) {
            out.bottom(x, y, w, h);
        }
    }
    out.walls(merge, window);
    Ok(if merge { weld(out.mesh) } else { out.mesh })
}

/// `mesh` with every vertex that repeats an earlier one's position, normal and UV exactly
/// replaced by that earlier one. Vertices keep the order they first appear in.
fn weld(mesh: MeshData) -> MeshData {
    use std::collections::HashMap;
    let mut out = MeshData::default();
    // The map is only looked up, never iterated, so its hasher cannot change the output; a
    // multiply-rotate hash of the key's words costs a fraction of the default's (VOX-05's
    // rebuild budget).
    let mut seen: HashMap<[u32; 8], u32, std::hash::BuildHasherDefault<WordHasher>> =
        HashMap::with_capacity_and_hasher(mesh.positions.len(), Default::default());
    let mut remap = Vec::with_capacity(mesh.positions.len());
    for i in 0..mesh.positions.len() {
        let (p, n, t) = (mesh.positions[i], mesh.normals[i], mesh.uvs[i]);
        let key = [p[0], p[1], p[2], n[0], n[1], n[2], t[0], t[1]].map(f32::to_bits);
        let next = out.positions.len() as u32;
        let index = *seen.entry(key).or_insert_with(|| {
            out.positions.push(p);
            out.normals.push(n);
            out.uvs.push(t);
            next
        });
        remap.push(index);
    }
    out.indices = mesh.indices.iter().map(|&i| remap[i as usize]).collect();
    out
}

/// A fast hash for small keys of whole words (weld's vertex keys); not for untrusted input.
#[derive(Default)]
struct WordHasher(u64);

impl std::hash::Hasher for WordHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_u32(&mut self, word: u32) {
        self.write_u64(u64::from(word));
    }

    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }
}

/// Pixel art drawn in the top-down oblique view (a roof above the wall that faces the viewer,
/// as top-down RPGs draw buildings), stood up as a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObliqueBox {
    /// The art's x, y, width and height in field pixels; the box covers this footprint.
    pub rect: [u32; 4],
    /// Pixel rows at the bottom of `rect` that are the front wall.
    pub front: u32,
    /// The box's height in metres; `front` pixels tall keeps the wall's pixels square.
    pub height: f32,
}

/// The box of `b`: the front rows stand up as its south face (+Z), the rows above lie on its
/// top (stretched over the whole footprint), and its other sides repeat the front wall's edge
/// pixels. It is closed at the bottom. UVs follow `uv`, as [`heightfield_mesh`] does.
pub fn oblique_box(b: &ObliqueBox, uv: &UvMap, voxel_size: f32) -> Result<MeshData, VoxelError> {
    let [x, y, w, h] = b.rect;
    if w == 0 || h == 0 || b.front == 0 || b.front >= h {
        return Err(VoxelError::Params(format!(
            "a box of {w}x{h} pixels needs a front of 1 to {} rows, got {}",
            h.saturating_sub(1),
            b.front
        )));
    }
    if !(b.height.is_finite() && b.height > 0.0) {
        return Err(VoxelError::Params(format!(
            "box height {} must be above 0",
            b.height
        )));
    }
    let params = VoxelParams {
        voxel_size,
        ..VoxelParams::default()
    };
    params.check()?;
    if uv.texture[0] == 0 || uv.texture[1] == 0 {
        return Err(VoxelError::Params(
            "the texture needs a size above 0".into(),
        ));
    }
    let field = HeightField::new(0, 0);
    let mut out = Builder::new(&field, uv, &params);
    // The box's positions are absolute; only the field mesher uses a window's corner.
    let s = voxel_size;
    let (x0, x1) = (x as f32, (x + w) as f32);
    let (y0, y1) = (y as f32, (y + h) as f32);
    let roof = (y + h - b.front) as f32;
    let (px0, px1, z0, z1, top) = (x0 * s, x1 * s, y0 * s, y1 * s, b.height);
    // The top: the roof rows over the whole footprint.
    out.quad(
        [
            [px0, top, z0],
            [px0, top, z1],
            [px1, top, z1],
            [px1, top, z0],
        ],
        [
            out.uv(x0, y0),
            out.uv(x0, roof),
            out.uv(x1, roof),
            out.uv(x1, y0),
        ],
        [0.0, 1.0, 0.0],
    );
    // The front: the wall rows, standing.
    out.quad(
        [
            [px0, 0.0, z1],
            [px1, 0.0, z1],
            [px1, top, z1],
            [px0, top, z1],
        ],
        [
            out.uv(x0, y1),
            out.uv(x1, y1),
            out.uv(x1, roof),
            out.uv(x0, roof),
        ],
        [0.0, 0.0, 1.0],
    );
    // The sides and back repeat the wall's edge columns and the roof's back row.
    let (ue, uw) = (x1 - 0.5, x0 + 0.5);
    out.quad(
        [
            [px1, 0.0, z1],
            [px1, 0.0, z0],
            [px1, top, z0],
            [px1, top, z1],
        ],
        [
            out.uv(ue, y1),
            out.uv(ue, y1),
            out.uv(ue, roof),
            out.uv(ue, roof),
        ],
        [1.0, 0.0, 0.0],
    );
    out.quad(
        [
            [px0, 0.0, z0],
            [px0, 0.0, z1],
            [px0, top, z1],
            [px0, top, z0],
        ],
        [
            out.uv(uw, y1),
            out.uv(uw, y1),
            out.uv(uw, roof),
            out.uv(uw, roof),
        ],
        [-1.0, 0.0, 0.0],
    );
    let vb = y0 + 0.5;
    out.quad(
        [
            [px1, 0.0, z0],
            [px0, 0.0, z0],
            [px0, top, z0],
            [px1, top, z0],
        ],
        [
            out.uv(x1, vb),
            out.uv(x0, vb),
            out.uv(x0, vb),
            out.uv(x1, vb),
        ],
        [0.0, 0.0, -1.0],
    );
    out.quad(
        [
            [px0, 0.0, z0],
            [px1, 0.0, z0],
            [px1, 0.0, z1],
            [px0, 0.0, z1],
        ],
        [
            out.uv(x0, y0),
            out.uv(x1, y0),
            out.uv(x1, y1),
            out.uv(x0, y1),
        ],
        [0.0, -1.0, 0.0],
    );
    Ok(out.mesh)
}

/// Appends `other` to `mesh`, so several pieces upload as one mesh.
pub fn append(mesh: &mut MeshData, other: &MeshData) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend_from_slice(&other.positions);
    mesh.normals.extend_from_slice(&other.normals);
    mesh.uvs.extend_from_slice(&other.uvs);
    mesh.indices.extend(other.indices.iter().map(|i| i + base));
}

/// Greedy rectangles of equal `key` inside `window`: each is x, y, width, height (in field
/// pixels) and the key.
fn rectangles(
    window: [u32; 4],
    merge: bool,
    key: impl Fn(i64, i64) -> Option<u16>,
) -> Vec<(u32, u32, u32, u32, u16)> {
    let [ox, oy, ww, wh] = window;
    let (w, h) = (ox + ww, oy + wh);
    let mut done = vec![false; ww as usize * wh as usize];
    let mut out = Vec::new();
    let at = |x: u32, y: u32| ((y - oy) as usize) * ww as usize + (x - ox) as usize;
    for y in oy..h {
        let mut x = ox;
        while x < w {
            let Some(level) = key(i64::from(x), i64::from(y)).filter(|_| !done[at(x, y)]) else {
                x += 1;
                continue;
            };
            let same = |cx: u32, cy: u32, done: &[bool]| {
                !done[at(cx, cy)] && key(i64::from(cx), i64::from(cy)) == Some(level)
            };
            let mut run = 1;
            while merge && x + run < w && same(x + run, y, &done) {
                run += 1;
            }
            let mut rows = 1;
            while merge && y + rows < h && (x..x + run).all(|cx| same(cx, y + rows, &done)) {
                rows += 1;
            }
            for cy in y..y + rows {
                for cx in x..x + run {
                    done[at(cx, cy)] = true;
                }
            }
            out.push((x, y, run, rows, level));
            x += run;
        }
    }
    out
}

/// Which way a wall faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Facing {
    North,
    South,
    West,
    East,
}

struct Builder<'a> {
    field: &'a HeightField,
    uv: &'a UvMap,
    s: f32,
    step: f32,
    /// The field pixel at the mesh's origin: positions are relative to it.
    corner: [u32; 2],
    mesh: MeshData,
}

impl<'a> Builder<'a> {
    fn new(field: &'a HeightField, uv: &'a UvMap, params: &VoxelParams) -> Self {
        Self {
            field,
            uv,
            s: params.voxel_size,
            step: params.step,
            corner: [0, 0],
            mesh: MeshData::default(),
        }
    }

    /// The UV of field point `x`, `y` (pixel corners at whole numbers).
    fn uv(&self, x: f32, y: f32) -> [f32; 2] {
        [
            (self.uv.origin[0] as f32 + x) / self.uv.texture[0] as f32,
            (self.uv.origin[1] as f32 + y) / self.uv.texture[1] as f32,
        ]
    }

    /// One quad; corners counter-clockwise seen from the side `normal` points to.
    fn quad(&mut self, corners: [[f32; 3]; 4], uvs: [[f32; 2]; 4], normal: [f32; 3]) {
        let base = self.mesh.positions.len() as u32;
        self.mesh.positions.extend(corners);
        self.mesh.uvs.extend(uvs);
        self.mesh.normals.extend([normal; 4]);
        self.mesh
            .indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// Field pixel coordinates `x`, `y` relative to the corner, in pixels.
    fn local(&self, x: u32, y: u32) -> (f32, f32) {
        ((x - self.corner[0]) as f32, (y - self.corner[1]) as f32)
    }

    fn top(&mut self, x: u32, y: u32, w: u32, h: u32, level: u16) {
        let (x0, x1) = (x as f32, (x + w) as f32);
        let (z0, z1) = (y as f32, (y + h) as f32);
        let ((lx0, lz0), (lx1, lz1)) = (self.local(x, y), self.local(x + w, y + h));
        let (s, top) = (self.s, f32::from(level) * self.step);
        self.quad(
            [
                [lx0 * s, top, lz0 * s],
                [lx0 * s, top, lz1 * s],
                [lx1 * s, top, lz1 * s],
                [lx1 * s, top, lz0 * s],
            ],
            [
                self.uv(x0, z0),
                self.uv(x0, z1),
                self.uv(x1, z1),
                self.uv(x1, z0),
            ],
            [0.0, 1.0, 0.0],
        );
    }

    fn bottom(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let (x0, x1) = (x as f32, (x + w) as f32);
        let (z0, z1) = (y as f32, (y + h) as f32);
        let ((lx0, lz0), (lx1, lz1)) = (self.local(x, y), self.local(x + w, y + h));
        let s = self.s;
        self.quad(
            [
                [lx0 * s, 0.0, lz0 * s],
                [lx1 * s, 0.0, lz0 * s],
                [lx1 * s, 0.0, lz1 * s],
                [lx0 * s, 0.0, lz1 * s],
            ],
            [
                self.uv(x0, z0),
                self.uv(x1, z0),
                self.uv(x1, z1),
                self.uv(x0, z1),
            ],
            [0.0, -1.0, 0.0],
        );
    }

    /// The wall between pixels `a` (north or west) and `b` (south or east), as which way it
    /// faces, its foot and its top, or `None` when they are level.
    fn wall_between(a: Option<u16>, b: Option<u16>, across_x: bool) -> Option<(Facing, u16, u16)> {
        let (a, b) = (a.unwrap_or(0), b.unwrap_or(0));
        let (toward_b, toward_a) = if across_x {
            (Facing::East, Facing::West)
        } else {
            (Facing::South, Facing::North)
        };
        match a.cmp(&b) {
            std::cmp::Ordering::Greater => Some((toward_b, b, a)),
            std::cmp::Ordering::Less => Some((toward_a, a, b)),
            std::cmp::Ordering::Equal => None,
        }
    }

    /// The walls on the edges `window` owns (see [`window_mesh`]).
    fn walls(&mut self, merge: bool, window: [u32; 4]) {
        let [ox, oy, ww, wh] = window.map(i64::from);
        let (fw, fh) = (
            i64::from(self.field.width()),
            i64::from(self.field.height()),
        );
        let (x_end, y_end) = (ox + ww, oy + wh);
        // A window owns the edge past its last row or column only on the field's border.
        let last_row_edge = if y_end == fh { y_end } else { y_end - 1 };
        let last_col_edge = if x_end == fw { x_end } else { x_end - 1 };
        // Edges between rows: walls facing north or south, merged along x.
        for edge in oy..=last_row_edge {
            let mut x = ox;
            while x < x_end {
                let key =
                    Self::wall_between(self.field.get(x, edge - 1), self.field.get(x, edge), false);
                let Some(key) = key else {
                    x += 1;
                    continue;
                };
                let mut end = x + 1;
                while merge
                    && end < x_end
                    && Self::wall_between(
                        self.field.get(end, edge - 1),
                        self.field.get(end, edge),
                        false,
                    ) == Some(key)
                {
                    end += 1;
                }
                self.wall(key, edge, x, end);
                x = end;
            }
        }
        // Edges between columns: walls facing west or east, merged along z.
        for edge in ox..=last_col_edge {
            let mut y = oy;
            while y < y_end {
                let key =
                    Self::wall_between(self.field.get(edge - 1, y), self.field.get(edge, y), true);
                let Some(key) = key else {
                    y += 1;
                    continue;
                };
                let mut end = y + 1;
                while merge
                    && end < y_end
                    && Self::wall_between(
                        self.field.get(edge - 1, end),
                        self.field.get(edge, end),
                        true,
                    ) == Some(key)
                {
                    end += 1;
                }
                self.wall(key, edge, y, end);
                y = end;
            }
        }
    }

    /// A wall on field line `line` (a row edge for north and south, a column edge for west and
    /// east) from `from` to `to` along it.
    fn wall(&mut self, (facing, foot, top): (Facing, u16, u16), line: i64, from: i64, to: i64) {
        let s = self.s;
        let (b, a) = (f32::from(foot) * self.step, f32::from(top) * self.step);
        // Positions relative to the corner; UVs in field pixels.
        let (line_corner, along_corner) = match facing {
            Facing::North | Facing::South => (self.corner[1], self.corner[0]),
            Facing::East | Facing::West => (self.corner[0], self.corner[1]),
        };
        let (line_corner, along_corner) = (i64::from(line_corner), i64::from(along_corner));
        let (l, p, q) = (
            (line - line_corner) as f32 * s,
            (from - along_corner) as f32 * s,
            (to - along_corner) as f32 * s,
        );
        let (line, from, to) = (line as f32, from as f32, to as f32);
        match facing {
            Facing::South => {
                // Rising from row `line - 1`, seen from the south.
                let v = line - 0.5;
                let (u0, u1) = (self.uv(from, v), self.uv(to, v));
                self.quad(
                    [[p, b, l], [q, b, l], [q, a, l], [p, a, l]],
                    [u0, u1, u1, u0],
                    [0.0, 0.0, 1.0],
                );
            }
            Facing::North => {
                let v = line + 0.5;
                let (u0, u1) = (self.uv(from, v), self.uv(to, v));
                self.quad(
                    [[q, b, l], [p, b, l], [p, a, l], [q, a, l]],
                    [u1, u0, u0, u1],
                    [0.0, 0.0, -1.0],
                );
            }
            Facing::East => {
                let u = line - 0.5;
                let (v0, v1) = (self.uv(u, from), self.uv(u, to));
                self.quad(
                    [[l, b, q], [l, b, p], [l, a, p], [l, a, q]],
                    [v1, v0, v0, v1],
                    [1.0, 0.0, 0.0],
                );
            }
            Facing::West => {
                let u = line + 0.5;
                let (v0, v1) = (self.uv(u, from), self.uv(u, to));
                self.quad(
                    [[l, b, p], [l, b, q], [l, a, q], [l, a, p]],
                    [v0, v1, v1, v0],
                    [-1.0, 0.0, 0.0],
                );
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use euc_reflect::settings::SettingValue;

    use super::*;

    fn closed() -> VoxelParams {
        VoxelParams {
            bottom: true,
            ..VoxelParams::default()
        }
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    /// The volume a closed mesh encloses, by the divergence theorem.
    pub(crate) fn volume(mesh: &MeshData) -> f32 {
        let p = |i: u32| mesh.positions[i as usize];
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let c = cross(p(t[1]), p(t[2]));
                let a = p(t[0]);
                (a[0] * c[0] + a[1] * c[1] + a[2] * c[2]) / 6.0
            })
            .sum()
    }

    #[test]
    fn one_column_has_a_top_and_four_walls() {
        let field = HeightField::from_fn(1, 1, |_, _| Some(2));
        let mesh = heightfield_mesh(&field, &UvMap::whole(1, 1), &VoxelParams::default()).unwrap();
        assert_eq!(quad_count(&mesh), 5);
        assert_eq!(mesh.positions.len(), 20);
        mesh.validate().unwrap();
        // Every face's winding agrees with its normal.
        for t in mesh.indices.as_chunks::<3>().0 {
            let p = |i: u32| mesh.positions[i as usize];
            let n = cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
            let stored = mesh.normals[t[0] as usize];
            let dot = n[0] * stored[0] + n[1] * stored[1] + n[2] * stored[2];
            assert!(dot > 0.0, "{t:?}");
        }
    }

    #[test]
    fn flat_ground_merges_to_one_quad_and_steps_add_walls_only_where_heights_differ() {
        let flat = HeightField::from_fn(32, 16, |_, _| Some(0));
        let mesh = heightfield_mesh(&flat, &UvMap::whole(32, 16), &VoxelParams::default()).unwrap();
        assert_eq!(quad_count(&mesh), 1);
        // A 4x4 block one step up in the middle of 8x8 ground: tops of the ground merge into
        // four rectangles, the block's top is one, and its four sides are one wall each.
        let field = HeightField::from_fn(8, 8, |x, y| {
            Some(u16::from((2..6).contains(&x) && (2..6).contains(&y)))
        });
        let mesh = heightfield_mesh(&field, &UvMap::whole(8, 8), &VoxelParams::default()).unwrap();
        assert_eq!(quad_count(&mesh), 4 + 1 + 4);
    }

    #[test]
    fn a_box_is_watertight_with_every_edge_shared_by_two_opposite_triangles() {
        let field = HeightField::from_fn(3, 2, |_, _| Some(2));
        let mesh = heightfield_mesh(&field, &UvMap::whole(3, 2), &closed()).unwrap();
        assert_eq!(quad_count(&mesh), 6);
        let key = |p: [f32; 3]| p.map(|v| (v * 1000.0).round() as i64);
        let mut edges: HashMap<([i64; 3], [i64; 3]), i32> = HashMap::new();
        for t in mesh.indices.as_chunks::<3>().0 {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (pa, pb) = (
                    key(mesh.positions[a as usize]),
                    key(mesh.positions[b as usize]),
                );
                *edges.entry((pa, pb)).or_default() += 1;
            }
        }
        for ((a, b), n) in &edges {
            assert_eq!(*n, 1, "edge {a:?}-{b:?} used {n} times one way");
            assert_eq!(edges.get(&(*b, *a)), Some(&1), "edge {a:?}-{b:?} is open");
        }
        assert!((volume(&mesh) - 12.0).abs() < 1e-4);
    }

    #[test]
    fn uneven_columns_enclose_their_volume() {
        let field = HeightField::from_fn(5, 4, |x, y| match (x + 2 * y) % 4 {
            0 => None,
            k => Some(k as u16),
        });
        let params = VoxelParams {
            voxel_size: 0.5,
            step: 0.25,
            bottom: true,
            ..VoxelParams::default()
        };
        let mesh = heightfield_mesh(&field, &UvMap::whole(5, 4), &params).unwrap();
        let mut expected = 0.0;
        for y in 0..4 {
            for x in 0..5 {
                if let Some(h) = field.get(x, y) {
                    expected += f32::from(h) * 0.25 * 0.5 * 0.5;
                }
            }
        }
        assert!((volume(&mesh) - expected).abs() < 1e-4, "{}", volume(&mesh));
    }

    #[test]
    fn uvs_stay_inside_the_region_and_walls_sample_pixel_centres() {
        let field = HeightField::from_fn(4, 4, |x, _| Some(x as u16));
        let uv = UvMap {
            texture: [16, 8],
            origin: [8, 4],
        };
        let mesh = heightfield_mesh(&field, &uv, &VoxelParams::default()).unwrap();
        for (p, t) in mesh.positions.iter().zip(&mesh.uvs) {
            assert!((0.5..=0.75).contains(&t[0]), "{t:?} at {p:?}");
            assert!((0.5..=1.0).contains(&t[1]), "{t:?} at {p:?}");
        }
        // The wall facing east between columns 0 and 1 rises from column 1's west edge:
        // it faces west and samples column 1's centre.
        let wall = mesh
            .normals
            .iter()
            .position(|n| *n == [-1.0, 0.0, 0.0])
            .unwrap();
        assert_eq!(mesh.uvs[wall][0], (8.0 + 1.5) / 16.0);
    }

    #[test]
    fn an_oblique_box_stands_its_front_rows_up_and_is_closed() {
        let b = ObliqueBox {
            rect: [2, 0, 4, 6],
            front: 2,
            height: 1.0,
        };
        let uv = UvMap::whole(8, 8);
        let mut mesh = oblique_box(&b, &uv, 0.5).unwrap();
        assert_eq!(quad_count(&mesh), 6);
        assert!((volume(&mesh) - 2.0 * 3.0 * 1.0).abs() < 1e-4);
        // The front's top edge samples the first wall row, its foot the bottom of the art.
        let front: Vec<[f32; 2]> = mesh
            .normals
            .iter()
            .zip(&mesh.uvs)
            .filter(|(n, _)| **n == [0.0, 0.0, 1.0])
            .map(|(_, t)| *t)
            .collect();
        assert!(front.contains(&[0.25, 0.75]) && front.contains(&[0.75, 0.5]));
        assert!(oblique_box(&ObliqueBox { front: 6, ..b }, &uv, 0.5).is_err());
        let one = heightfield_mesh(
            &HeightField::from_fn(1, 1, |_, _| Some(1)),
            &UvMap::whole(1, 1),
            &VoxelParams::default(),
        )
        .unwrap();
        append(&mut mesh, &one);
        assert_eq!(quad_count(&mesh), 11);
        mesh.validate().unwrap();
    }

    /// Ground of 4x4 blocks at three heights with a ditch, like a map built from metatiles.
    fn terrain() -> HeightField {
        HeightField::from_fn(64, 48, |x, y| {
            let (bx, by) = (x / 4, y / 4);
            let h = (bx * 7 + by * 3 + bx * by) % 5 / 2;
            (!(20..23).contains(&x) || y > 30).then_some(h as u16)
        })
    }

    /// Every triangle's corners as position, normal and UV, so meshes can be compared face by
    /// face whatever their vertex sharing.
    fn corners(mesh: &MeshData) -> Vec<[[f32; 8]; 3]> {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                t.map(|i| {
                    let (p, n, uv) = (
                        mesh.positions[i as usize],
                        mesh.normals[i as usize],
                        mesh.uvs[i as usize],
                    );
                    [p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]
                })
            })
            .collect()
    }

    #[test]
    fn shared_mesh_has_fewer_vertices() {
        let field = terrain();
        let uv = UvMap::whole(64, 48);
        let mut out = Builder::new(&field, &uv, &closed());
        for (x, y, w, h, level) in
            rectangles([0, 0, field.width(), field.height()], true, |x, y| {
                field.get(x, y)
            })
        {
            out.top(x, y, w, h, level);
        }
        out.walls(true, [0, 0, field.width(), field.height()]);
        let unshared = out.mesh;
        let shared = heightfield_mesh(
            &field,
            &uv,
            &VoxelParams {
                bottom: false,
                ..closed()
            },
        )
        .unwrap();
        shared.validate().unwrap();
        assert_eq!(quad_count(&shared), quad_count(&unshared));
        // Merged rectangles share few corners: about a tenth fewer vertices on blocky ground.
        assert!(
            shared.positions.len() * 10 <= unshared.positions.len() * 95 / 10,
            "{} -> {} vertices",
            unshared.positions.len(),
            shared.positions.len()
        );
        // One quad per pixel face shares far more: well over half its vertices go.
        let off = VoxelParams {
            merge_faces: false,
            ..VoxelParams::default()
        };
        let pixels = heightfield_mesh(&field, &uv, &off).unwrap();
        let welded = weld(pixels.clone());
        assert_eq!(corners(&welded), corners(&pixels));
        assert!(
            welded.positions.len() * 2 < pixels.positions.len(),
            "{} -> {} vertices",
            pixels.positions.len(),
            welded.positions.len()
        );
        // The same field gives the same mesh every time.
        let again = heightfield_mesh(
            &field,
            &uv,
            &VoxelParams {
                bottom: false,
                ..closed()
            },
        )
        .unwrap();
        assert_eq!(shared, again);
    }

    #[test]
    fn uvs_unchanged_by_sharing() {
        let field = terrain();
        let uv = UvMap {
            texture: [128, 64],
            origin: [32, 8],
        };
        let mut out = Builder::new(&field, &uv, &closed());
        for (x, y, w, h, level) in
            rectangles([0, 0, field.width(), field.height()], true, |x, y| {
                field.get(x, y)
            })
        {
            out.top(x, y, w, h, level);
        }
        for (x, y, w, h, _) in rectangles([0, 0, field.width(), field.height()], true, |x, y| {
            field.get(x, y).map(|_| 0)
        }) {
            out.bottom(x, y, w, h);
        }
        out.walls(true, [0, 0, field.width(), field.height()]);
        let shared = heightfield_mesh(&field, &uv, &closed()).unwrap();
        // Face for face, every corner keeps its position, normal and UV.
        assert_eq!(corners(&shared), corners(&out.mesh));
        assert!(shared.positions.len() < out.mesh.positions.len());
        // Still closed.
        let expected: f32 = (0..48)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter_map(|(x, y)| field.get(x, y))
            .map(f32::from)
            .sum();
        assert!(
            (volume(&shared) - expected).abs() < 1e-2,
            "{} vs {expected}",
            volume(&shared)
        );
    }

    #[test]
    fn merge_faces_off_makes_a_quad_per_pixel_face() {
        let field = HeightField::from_fn(3, 2, |x, _| Some(1 + u16::from(x == 1)));
        let mut params = VoxelParams::default();
        assert!(params.apply_setting(crate::MERGE_FACES, &SettingValue::Bool(false)));
        assert!(!params.apply_setting(crate::MERGE_FACES, &SettingValue::Int(0)));
        assert!(!params.apply_setting("voxel.other", &SettingValue::Bool(true)));
        let mesh = heightfield_mesh(&field, &UvMap::whole(3, 2), &params).unwrap();
        // Six tops; outer walls per pixel: 3 north, 3 south, 2 west, 2 east; and the middle
        // column's two steps of one row each side, per pixel row: 4.
        assert_eq!(quad_count(&mesh), 6 + 3 * 2 + 2 * 2 + 4);
        assert_eq!(mesh.positions.len(), quad_count(&mesh) * 4);
        let merged =
            heightfield_mesh(&field, &UvMap::whole(3, 2), &VoxelParams::default()).unwrap();
        assert!(quad_count(&merged) < quad_count(&mesh));
    }

    #[test]
    fn bad_parameters_and_empty_fields() {
        let field = HeightField::new(2, 2);
        let mesh = heightfield_mesh(&field, &UvMap::whole(2, 2), &VoxelParams::default()).unwrap();
        assert!(mesh.indices.is_empty());
        let bad = VoxelParams {
            voxel_size: 0.0,
            ..VoxelParams::default()
        };
        assert!(heightfield_mesh(&field, &UvMap::whole(2, 2), &bad).is_err());
        assert!(heightfield_mesh(&field, &UvMap::whole(0, 2), &VoxelParams::default()).is_err());
    }
}
