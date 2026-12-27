//! A character's simulated garment, drawn (CHAR-11).
//!
//! One submesh of a character's mesh is the garment ([`ClothPart`]). A [`CharacterCloth`] steps
//! it with a `ClothSim` made from the submesh's own vertices, so a simulated vertex is a drawn
//! vertex and nothing maps one to the other. The rest of the character skins as before.
//!
//! - **Once a tick**, after the rigid step, the caller calls [`CharacterCloth::step`] with the
//!   entity's pose and the tick's joint palette. The pinned vertices are skinned on the CPU and
//!   hold the cloth; the cloth's frame is the entity's pose times one anchor joint, so a cape
//!   carried by its joint starts at rest. The simulated positions are kept in the character's
//!   model space for the last two ticks: whatever moves the drawn character between ticks (a
//!   visual offset, a network correction, a new scene origin) moves its garment with it.
//! - **Once a frame** the positions between the two ticks are given to the character
//!   ([`Characters::set_cloth`], or a [`CharacterCloth`] component beside a
//!   [`crate::SkinnedCharacter`]). When a view sees the character at [`CharacterLod::Hero`] or
//!   [`CharacterLod::Near`], from the mesh the garment was made from, their normals and tangents
//!   are rebuilt ([`ClothPart::rebuild`]) and they go into geometry's skinned vertex buffer in
//!   place of the skinned ones (`Skinning::set_deformed`), so every view and shadow map draws
//!   them. Any other frame skins the garment like the rest of the mesh, and over the last stretch
//!   of the near LOD it eases from one to the other ([`crate::CharacterLodChain::cloth_share`],
//!   CHAR-48).
//! - **On a lighter mesh** ([`crate::CharacterLods`]) that the part was given
//!   ([`Characters::cloth_part_with_lods`], CHAR-42), each vertex of that mesh's garment follows the
//!   nearest point of the full one's triangles, bound once in the bind pose. There is one simulation,
//!   the full mesh's.
//!
//! A crowd member ([`CrowdFrame`]) has no garment. An entity demoted to one loses the garment it
//! was drawn with, and one promoted again is drawn with its [`CharacterCloth`] from that frame, with
//! no motion of the cloth's own. A cloth nobody stepped in between is first carried there with
//! [`CharacterCloth::teleport`].
//!
//! Rebuilt normals are smooth: a hard edge inside a garment, whose two sides have vertices at one
//! place with normals less than 90 degrees apart, is rounded. Model it as two layers or put it in
//! the normal map. Morph targets do not move a simulated garment.

// A child of `feature`, by path: it reads the characters' private state.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use euc_ecs::{Component, Entity, QueryState, Without, World};
use euc_geometry::{skin_vertex_rows, SkinnedVertex, Skinning, SkinningMethod};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    ClothAttachment, ClothCollider, ClothDesc, ClothMesh, ClothSim, PhysicsError, TickAlpha,
    MAX_CLOTH_VERTICES,
};
use euc_renderer::{InstanceId, MeshData};

use super::{CharacterId, CharacterMeshId, Characters, EcsCharacter, State};
use crate::{CharacterError, CharacterLod, CrowdFrame};

fn invalid<T>(why: String) -> Result<T, CharacterError> {
    Err(CharacterError::InvalidCloth(why))
}

fn refused(e: PhysicsError) -> CharacterError {
    CharacterError::InvalidCloth(e.to_string())
}

fn v3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

fn a3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// `v` at unit length; `None` when it is zero or not finite. Adding zero makes -0 into 0.
fn unit(v: Vec3) -> Option<Vec3> {
    let len = v.length();
    (len > 0.0 && len.is_finite()).then(|| v / len + Vec3::ZERO)
}

/// A garment's submesh in one mesh: what its normals and tangents are rebuilt from.
#[derive(Debug)]
struct Surface {
    mesh: CharacterMeshId,
    /// Its first vertex in the mesh. Every index below counts from it.
    first: u32,
    triangles: Vec<[u32; 3]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    /// The first vertex at each vertex's position.
    weld: Vec<u32>,
    /// The first vertex of each vertex's normal group: those at one position whose authored
    /// normals point the same way.
    group: Vec<u32>,
    /// As authored, with the tangents' signs.
    authored: Vec<SkinnedVertex>,
    /// Whether the mesh has tangents.
    tangents: bool,
}

/// Where a vertex of a lighter mesh's garment is on the full one.
#[derive(Clone, Copy, Debug)]
struct Follow {
    corners: [u32; 3],
    weights: [f32; 3],
    /// What is left over, along the triangle's [`axes`].
    off: Vec3,
}

/// The garment in a lighter mesh, which follows the simulated one.
#[derive(Debug)]
struct LodSurface {
    surface: Surface,
    follow: Vec<Follow>,
}

/// The garment's submesh in a lighter mesh of the same character
/// ([`Characters::cloth_part_with_lods`]).
#[derive(Clone, Copy, Debug)]
pub struct ClothLodMesh<'a> {
    pub mesh: CharacterMeshId,
    /// What [`Characters::add_mesh`] made the mesh from.
    pub data: &'a MeshData,
    pub part: u32,
}

/// How far a lighter mesh's garment may lie from the full one, as a share of the radius of a
/// sphere round the full one at rest.
const MAX_FOLLOW: f32 = 0.1;

/// The submesh of a character's mesh that is a garment, with what its cloth and its normals are
/// made from ([`Characters::cloth_part`]). It may be several separate pieces.
#[derive(Debug)]
pub struct ClothPart {
    surface: Surface,
    bind: Vec<Vec3>,
    /// The garment in the character's lighter meshes.
    lods: Vec<LodSurface>,
    /// The farthest a vertex of a lighter mesh lies from the full garment's triangles.
    reach: f32,
}

impl Surface {
    fn new(
        mesh: CharacterMeshId,
        data: &MeshData,
        part: u32,
        range: Range<u32>,
    ) -> Result<Self, CharacterError> {
        let indices = &data.indices[range.start as usize..range.end as usize];
        // Which vertices the part's triangles use, and the first and last of them.
        let mut mine = vec![false; data.positions.len()];
        let (mut first, mut last) = (u32::MAX, 0);
        for &i in indices {
            mine[i as usize] = true;
            (first, last) = (first.min(i), last.max(i));
        }
        let elsewhere = data.indices[..range.start as usize]
            .iter()
            .chain(&data.indices[range.end as usize..]);
        if let Some(i) = elsewhere.copied().find(|&i| mine[i as usize]) {
            return invalid(format!(
                "vertex {i} of submesh {part} is in another submesh too"
            ));
        }
        let run = first as usize..last as usize + 1;
        if let Some(gap) = mine[run.clone()].iter().position(|used| !used) {
            return invalid(format!(
                "submesh {part}'s vertices are not one run: vertex {} is not in it",
                run.start + gap
            ));
        }
        if run.len() > MAX_CLOTH_VERTICES {
            return invalid(format!(
                "submesh {part} has {} vertices; the most is {MAX_CLOTH_VERTICES}",
                run.len()
            ));
        }
        let computed;
        let normals = if data.normals.is_empty() {
            computed = data.computed_normals();
            &computed
        } else {
            &data.normals
        };
        let authored: Vec<SkinnedVertex> = run
            .clone()
            .map(|i| SkinnedVertex {
                position: data.positions[i],
                normal: unit(v3(normals[i])).map_or(normals[i], a3),
                uv: data.uvs.get(i).copied().unwrap_or([0.0; 2]),
                previous: data.positions[i],
                tangent: data.tangents.get(i).copied().unwrap_or([0.0; 4]),
            })
            .collect();
        // The groups at each position, by their first vertex. Adding 0 makes -0 into 0, as the
        // cloth's own weld does.
        let mut at: BTreeMap<[u32; 3], Vec<u32>> = BTreeMap::new();
        let (mut weld, mut group) = (Vec::new(), Vec::new());
        for (i, v) in authored.iter().enumerate() {
            let groups = at
                .entry(v.position.map(|x| (x + 0.0).to_bits()))
                .or_default();
            let normal = v3(v.normal);
            let mine = groups
                .iter()
                .copied()
                .find(|&g| v3(authored[g as usize].normal).dot(normal) > 0.0);
            group.push(mine.unwrap_or_else(|| {
                groups.push(i as u32);
                i as u32
            }));
            weld.push(groups[0]);
        }
        Ok(Self {
            mesh,
            first,
            triangles: indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| t.map(|i| i - first))
                .collect(),
            joints: data.joints[run.clone()].to_vec(),
            weights: data.weights[run].to_vec(),
            weld,
            group,
            authored,
            tangents: !data.tangents.is_empty(),
        })
    }

    fn vertices(&self) -> Range<u32> {
        self.first..self.first + self.authored.len() as u32
    }

    /// Position, normal and tangent of vertex `i` where `rows` skins it, by the pass's rules.
    fn skin(&self, i: usize, rows: &[[f32; 12]], method: SkinningMethod) -> [Vec3; 3] {
        let (joints, weights) = (self.joints[i], self.weights[i]);
        skin_vertex_rows(&self.authored[i], joints, weights, rows, method)
    }

    /// Takes `out`, rebuilt from the simulation, toward where `rows` skins it: `share` of it stays
    /// the simulation's. No rows are the bind pose. Allocates nothing.
    fn ease(
        &self,
        rows: &[[f32; 12]],
        method: SkinningMethod,
        share: f32,
        still: bool,
        out: &mut [SkinnedVertex],
    ) {
        for (i, v) in out.iter_mut().enumerate() {
            let [x, y, z, sign] = v.tangent;
            let to = if rows.is_empty() {
                let at = &self.authored[i];
                let [x, y, z, _] = at.tangent;
                [v3(at.position), v3(at.normal), Vec3::new(x, y, z)]
            } else {
                self.skin(i, rows, method)
            };
            let mix = |from: Vec3, to: Vec3| to.lerp(from, share);
            v.position = a3(mix(v3(v.position), to[0]));
            if still {
                v.previous = v.position;
            }
            if let Some(n) = unit(mix(v3(v.normal), to[1])) {
                v.normal = a3(n);
            }
            if self.tangents
                && let Some(t) = unit(mix(Vec3::new(x, y, z), to[2]))
            {
                v.tangent = [t.x, t.y, t.z, sign];
            }
        }
    }

    /// [`ClothPart::rebuild`].
    fn rebuild(&self, positions: &[Vec3], still: bool, out: &mut [SkinnedVertex]) {
        if positions.len() != self.authored.len() || out.len() != self.authored.len() {
            return;
        }
        let corners = |t: &[u32; 3]| t.map(|i| positions[i as usize]);
        // The sums go into fields of `out` written afterwards, so nothing is allocated: first
        // each group's normal into its first vertex's `previous`.
        for v in out.iter_mut() {
            v.previous = [0.0; 3];
        }
        for t in &self.triangles {
            let [a, b, c] = corners(t);
            let normal = (b - a).cross(c - a);
            for &i in t {
                let sum = &mut out[self.group[i as usize] as usize].previous;
                *sum = a3(v3(*sum) + normal);
            }
        }
        for i in 0..out.len() {
            if let Some(n) = unit(v3(out[self.group[i] as usize].previous)) {
                out[i].normal = a3(n);
            }
        }
        for (v, p) in out.iter_mut().zip(positions) {
            v.previous = if still { a3(*p) } else { v.position };
        }
        if self.tangents {
            // Then each vertex's direction of U into its `position`.
            for v in out.iter_mut() {
                v.position = [0.0; 3];
            }
            for t in &self.triangles {
                let [a, b, c] = corners(t);
                let [ua, ub, uc] = t.map(|i| self.authored[i as usize].uv);
                let (u1, v1) = (ub[0] - ua[0], ub[1] - ua[1]);
                let (u2, v2) = (uc[0] - ua[0], uc[1] - ua[1]);
                let area = u1 * v2 - u2 * v1;
                if area == 0.0 {
                    continue;
                }
                let along = ((b - a) * v2 - (c - a) * v1) * area.signum();
                for &i in t {
                    let sum = &mut out[i as usize].position;
                    *sum = a3(v3(*sum) + along);
                }
            }
            for (v, authored) in out.iter_mut().zip(&self.authored) {
                let normal = v3(v.normal);
                let square = |t: Vec3| unit(t - normal * normal.dot(t));
                let [x, y, z, _] = v.tangent;
                let old = Vec3::new(x, y, z);
                let t = unit(v3(v.position))
                    .and_then(square)
                    .or_else(|| square(old))
                    .unwrap_or(old);
                v.tangent = [t.x, t.y, t.z, authored.tangent[3]];
            }
        }
        for (v, p) in out.iter_mut().zip(positions) {
            v.position = a3(*p);
        }
    }
}

impl ClothPart {
    fn new(surface: Surface) -> Self {
        Self {
            bind: surface.authored.iter().map(|v| v3(v.position)).collect(),
            surface,
            lods: Vec::new(),
            reach: 0.0,
        }
    }

    /// Draws the garment from `surface` too, a lighter mesh's: each place of it is bound to the
    /// nearest point of this garment's triangles at rest that face its way, the first of those as
    /// near. All count where none faces it.
    fn follow(&mut self, surface: Surface) -> Result<(), CharacterError> {
        let mesh = surface.mesh.0;
        let most = MAX_FOLLOW * sphere(&self.bind).map_or(0.0, |(_, radius)| radius);
        let triangles = Triangles::new(&self.surface.triangles, &self.bind);
        // The normals at each place, by its first vertex: those of its groups.
        let mut normals: BTreeMap<u32, Vec<Vec3>> = BTreeMap::new();
        for (i, v) in surface.authored.iter().enumerate() {
            if surface.group[i] == i as u32 {
                let place = normals.entry(surface.weld[i]).or_default();
                place.push(v3(v.normal));
            }
        }
        let mut follow: Vec<Follow> = Vec::with_capacity(surface.authored.len());
        for (i, v) in surface.authored.iter().enumerate() {
            let place = surface.weld[i];
            if place != i as u32 {
                follow.push(follow[place as usize]);
                continue;
            }
            let p = v3(v.position);
            let faces = |normal: Vec3| normals[&place].iter().any(|n| n.dot(normal) > 0.0);
            let found = triangles.nearest(p, faces);
            let Some((squared, found)) = found.or_else(|| triangles.nearest(p, |_| true)) else {
                return invalid(format!(
                    "every triangle of character mesh {}'s garment is flat: mesh {mesh} has \
                     nothing to follow",
                    self.surface.mesh.0
                ));
            };
            let left = squared.sqrt();
            if left.is_nan() || left > most {
                return invalid(format!(
                    "vertex {} of the lighter character mesh {mesh} is {left} m from the full \
                     garment; the most is {most}",
                    surface.first + i as u32
                ));
            }
            self.reach = self.reach.max(left);
            follow.push(found);
        }
        self.lods.push(LodSurface { surface, follow });
        Ok(())
    }

    /// Whether the garment is drawn from the simulation on `mesh`: the one it was made from, or a
    /// lighter one it was given ([`Characters::cloth_part_with_lods`]).
    pub fn draws(&self, mesh: CharacterMeshId) -> bool {
        self.on(mesh).is_some()
    }

    /// The garment's surface on `mesh`, with what it follows on a lighter one.
    fn on(&self, mesh: CharacterMeshId) -> Option<(&Surface, Option<&[Follow]>)> {
        if mesh == self.surface.mesh {
            return Some((&self.surface, None));
        }
        let lod = self.lods.iter().find(|l| l.surface.mesh == mesh)?;
        Some((&lod.surface, Some(&lod.follow)))
    }

    /// Vertices of its largest surface, and of its largest lighter one.
    fn room(&self) -> (usize, usize) {
        let lighter = self.lods.iter().map(|l| l.follow.len()).max().unwrap_or(0);
        (lighter.max(self.bind.len()), lighter)
    }

    /// The garment's vertices in the character's mesh.
    pub fn vertices(&self) -> Range<u32> {
        self.surface.vertices()
    }

    /// The bind positions of [`Self::vertices`].
    pub fn positions(&self) -> &[Vec3] {
        &self.bind
    }

    /// Writes `out`: the garment at `positions`, with normals and tangents from its triangles.
    ///
    /// Its old positions become `previous` unless `still`, when `previous` is the new position.
    /// A normal is the area-weighted sum over the triangles at the vertex's place whose authored
    /// normals point its way, so the sides of a texture seam get the same bits. Its old normal
    /// stays where the triangles give none. A tangent follows the texture's U over the vertex's
    /// own triangles, square to the normal, with the authored sign; a mesh without tangents keeps
    /// what `out` has. Allocates nothing.
    ///
    /// Does nothing unless both lists have one entry for each of [`Self::vertices`].
    pub fn rebuild(&self, positions: &[Vec3], still: bool, out: &mut [SkinnedVertex]) {
        self.surface.rebuild(positions, still, out);
    }
}

/// The place of `weights` between three corners. A weight of 1 gives the corner's own bits.
fn blend3([a, b, c]: [Vec3; 3], weights: [f32; 3]) -> Vec3 {
    match weights {
        [1.0, _, _] => a,
        [_, 1.0, _] => b,
        [_, _, 1.0] => c,
        [x, y, z] => a * x + b * y + c * z,
    }
}

/// A triangle's first edge, its normal and their cross, at unit length; `None` when it is flat.
fn axes([a, b, c]: [Vec3; 3]) -> Option<[Vec3; 3]> {
    let along = unit(b - a)?;
    let normal = unit(along.cross(c - a))?;
    Some([along, normal, along.cross(normal)])
}

/// The weights of the point of a triangle nearest `p` (Ericson, Real-Time Collision Detection,
/// 5.1.5). Exactly a corner's where a corner is nearest.
fn nearest(p: Vec3, [a, b, c]: [Vec3; 3]) -> [f32; 3] {
    let (ab, ac) = (b - a, c - a);
    let (d1, d2) = (ab.dot(p - a), ac.dot(p - a));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let (d3, d4) = (ab.dot(p - b), ac.dot(p - b));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let (d5, d6) = (ab.dot(p - c), ac.dot(p - c));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let t = d1 / (d1 - d3);
        return [1.0 - t, t, 0.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let t = d2 / (d2 - d6);
        return [1.0 - t, 0.0, t];
    }
    let va = d3 * d6 - d5 * d4;
    let (e, f) = (d4 - d3, d5 - d6);
    if va <= 0.0 && e >= 0.0 && f >= 0.0 {
        let t = e / (e + f);
        return [0.0, 1.0 - t, t];
    }
    let sum = va + vb + vc;
    let (v, w) = (vb / sum, vc / sum);
    [1.0 - v - w, v, w]
}

/// The triangles of a garment at rest that are not flat, in order along one axis, so a search
/// for the nearest leaves out most of them. One triangle as long as the garment, or authored normals
/// that face against the winding, make it visit most of them.
struct Triangles {
    /// Of [`a3`]: the garment's longest.
    axis: usize,
    /// Each with where it starts along the axis, in that order.
    list: Vec<(f32, Triangle)>,
    /// The longest along the axis.
    widest: f32,
}

struct Triangle {
    index: u32,
    corners: [u32; 3],
    at: [Vec3; 3],
    axes: [Vec3; 3],
}

impl Triangles {
    fn new(triangles: &[[u32; 3]], bind: &[Vec3]) -> Self {
        let span = |axis: usize| {
            let along = bind.iter().map(|p| a3(*p)[axis]);
            let (lo, hi) = along.fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(x), h.max(x)));
            hi - lo
        };
        let axis = (1..3).fold(0, |a, b| if span(b) > span(a) { b } else { a });
        let mut widest = 0.0f32;
        let mut list = Vec::new();
        for (index, t) in (0..).zip(triangles) {
            let at = t.map(|i| bind[i as usize]);
            let Some(axes) = axes(at) else { continue };
            let [a, b, c] = at.map(|p| a3(p)[axis]);
            let start = a.min(b).min(c);
            widest = widest.max(a.max(b).max(c) - start);
            let triangle = Triangle {
                index,
                corners: *t,
                at,
                axes,
            };
            list.push((start, triangle));
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { axis, list, widest }
    }

    /// The nearest point to `p` on the triangles whose normal `counts`, with its squared distance.
    /// The first triangle of those as near.
    fn nearest(&self, p: Vec3, counts: impl Fn(Vec3) -> bool) -> Option<(f32, Follow)> {
        let x = a3(p)[self.axis];
        let split = self.list.partition_point(|(start, _)| *start <= x);
        let mut best: Option<((f32, u32), Follow)> = None;
        let mut visit = |t: &Triangle, beyond: f32| {
            if best.is_some_and(|((least, _), _)| beyond > 0.0 && beyond * beyond > least) {
                return false;
            }
            if counts(t.axes[1]) {
                let weights = nearest(p, t.at);
                let left = p - blend3(t.at, weights);
                let rank = (left.dot(left), t.index);
                if best.is_none_or(|(least, _)| rank < least) {
                    let [x, y, z] = t.axes;
                    let follow = Follow {
                        corners: t.corners,
                        weights,
                        off: Vec3::new(left.dot(x), left.dot(y), left.dot(z)),
                    };
                    best = Some((rank, follow));
                }
            }
            true
        };
        // Down from `p`, then up, each until the rest are farther along the axis alone.
        let (below, above) = self.list.split_at(split);
        let _ = below
            .iter()
            .rev()
            .all(|(start, t)| visit(t, x - start - self.widest));
        let _ = above.iter().all(|(start, t)| visit(t, start - x));
        best.map(|((squared, _), follow)| (squared, follow))
    }
}

/// Replaces `out` with where `follow` puts a lighter mesh's garment on the simulated `positions`.
fn place(follow: &[Follow], positions: &[Vec3], out: &mut Vec<Vec3>) {
    out.clear();
    out.extend(follow.iter().map(|f| {
        let corners = f.corners.map(|i| positions[i as usize]);
        let on = blend3(corners, f.weights);
        match axes(corners) {
            Some([x, y, z]) if f.off != Vec3::ZERO => on + x * f.off.x + y * f.off.y + z * f.off.z,
            _ => on,
        }
    }));
}

/// Where a character is at a tick, as it is drawn there.
#[derive(Clone, Copy, Debug)]
pub struct ClothPose<'a> {
    /// The entity's `WorldTransform`.
    pub position: WorldPos,
    pub rotation: Quat,
    /// The character's scale. A garment needs it uniform, finite and positive.
    pub scale: Vec3,
    /// The tick's joint palette, as [`crate::CharacterPose::rows`].
    pub rows: &'a [[f32; 12]],
}

/// What a [`CharacterCloth`] is made from.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterClothDesc {
    /// The joint that carries the garment: the cloth starts at rest under it.
    pub anchor: u16,
    /// Vertices of the character's mesh, inside the part, that stay where the skeleton puts them.
    /// Vertices at one place move as one: they follow the first of them named here.
    ///
    /// They are skinned as [`CharacterCloth::set_skinning`] says, which should be the character's
    /// own method: with another one a pin weighted to several joints leaves the body where those
    /// joints turn apart, by up to 88 mm measured at 90 degrees.
    pub pinned: Vec<u32>,
    /// How the cloth behaves. Its mesh, position, rotation and attachments are filled in.
    pub cloth: ClothDesc,
}

/// The cloth's frame at a pose: the pose times the anchor joint's row, turned rigid.
struct Frame {
    position: WorldPos,
    rotation: Quat,
    /// The anchor's part of it, in model space.
    offset: Vec3,
    turn: Quat,
    /// The character's scale, and the anchor row's own.
    scale: f32,
    grown: f32,
}

impl Frame {
    fn new(pose: &ClothPose<'_>, anchor: u16) -> Result<Self, CharacterError> {
        let Vec3 { x: scale, y, z } = pose.scale;
        if !(scale.is_finite() && scale > 0.0)
            || (y - scale).abs().max((z - scale).abs()) > 1e-4 * scale
        {
            return invalid(format!(
                "scale {:?} is not uniform, finite and positive",
                pose.scale
            ));
        }
        let Some(r) = pose.rows.get(anchor as usize) else {
            return invalid(format!(
                "anchor joint {anchor} of a palette of {}",
                pose.rows.len()
            ));
        };
        let column = |c: usize| Vec3::new(r[c], r[c + 4], r[c + 8]);
        let (x, y, z, offset) = (column(0), column(1), column(2), column(3));
        let grown = (x.length() + y.length() + z.length()) / 3.0;
        let volume = x.cross(y).dot(z);
        let turn = rigid(x, y).filter(|_| volume > 0.0 && grown.is_finite() && finite(offset));
        let Some(turn) = turn else {
            return invalid(format!(
                "anchor joint {anchor}'s matrix is not finite, flat or mirrored"
            ));
        };
        Ok(Self {
            position: pose.position.offset(pose.rotation.rotate(offset * scale)),
            rotation: (pose.rotation * turn).normalize_or_identity(),
            offset,
            turn,
            scale,
            grown,
        })
    }

    /// Model-space `p` in the cloth's frame.
    fn local(&self, p: Vec3) -> Vec3 {
        self.turn.inverse().rotate((p - self.offset) * self.scale)
    }
}

/// The rotation whose X axis is along `x` and whose Y axis is nearest `y`.
fn rigid(x: Vec3, y: Vec3) -> Option<Quat> {
    let x = unit(x)?;
    let y = unit(y - x * x.dot(y))?;
    let z = x.cross(y);
    // The largest of the four components first, so the divisions are safe.
    let trace = x.x + y.y + z.z;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(y.z - z.y) / s, (z.x - x.z) / s, (x.y - y.x) / s, 0.25 * s]
    } else if x.x > y.y && x.x > z.z {
        let s = (1.0 + x.x - y.y - z.z).sqrt() * 2.0;
        [0.25 * s, (y.x + x.y) / s, (z.x + x.z) / s, (y.z - z.y) / s]
    } else if y.y > z.z {
        let s = (1.0 + y.y - x.x - z.z).sqrt() * 2.0;
        [(y.x + x.y) / s, 0.25 * s, (z.y + y.z) / s, (z.x - x.z) / s]
    } else {
        let s = (1.0 + z.z - x.x - y.y).sqrt() * 2.0;
        [(z.x + x.z) / s, (z.y + y.z) / s, 0.25 * s, (x.y - y.x) / s]
    };
    let [x, y, z, w] = q;
    Some(Quat { x, y, z, w }.normalize_or_identity())
}

/// A character's garment and its simulation. Give it to a character with
/// [`Characters::set_cloth`], or insert it beside a [`crate::SkinnedCharacter`]. See the module
/// docs for when to call what.
#[derive(Clone, Debug)]
pub struct CharacterCloth {
    part: Arc<ClothPart>,
    anchor: u16,
    /// How the pins are skinned.
    skinning: SkinningMethod,
    sim: ClothSim,
    /// The part's vertex each of the simulation's attachments holds.
    pins: Vec<u32>,
    /// Every vertex at a pin's place, and which pin.
    held: Vec<(u32, u32)>,
    /// Where the palette skins the pins this tick, in model space.
    skinned: Vec<Vec3>,
    /// The garment in model space at the last tick but one, and at the last.
    ticks: [Vec<Vec3>; 2],
}

impl Component for CharacterCloth {}

impl CharacterCloth {
    /// The garment at rest at `pose`: its bind shape at the character's scale and the anchor's,
    /// carried by the anchor joint. The rest shape keeps that size from then on.
    ///
    /// Refuses a scale that is not uniform, finite and positive, an anchor the palette lacks or
    /// whose matrix is flat, mirrored or not finite, a pinned vertex outside the part, and
    /// whatever `ClothSim::new` refuses, whose vertices count from the part's first.
    pub fn new(
        part: Arc<ClothPart>,
        desc: &CharacterClothDesc,
        pose: &ClothPose<'_>,
    ) -> Result<Self, CharacterError> {
        let frame = Frame::new(pose, desc.anchor)?;
        let mut pins: Vec<u32> = Vec::new();
        let range = part.vertices();
        for v in &desc.pinned {
            if !range.contains(v) {
                return invalid(format!(
                    "pinned vertex {v} is outside the garment's {range:?}"
                ));
            }
            // One attachment a place: the simulation moves its vertices as one.
            let i = v - range.start;
            let place = |i: u32| part.surface.weld[i as usize];
            if !pins.iter().any(|p| place(*p) == place(i)) {
                pins.push(i);
            }
        }
        let held = (0..part.bind.len() as u32)
            .filter_map(|i| {
                let same =
                    |p: &u32| part.surface.weld[*p as usize] == part.surface.weld[i as usize];
                pins.iter().position(same).map(|k| (i, k as u32))
            })
            .collect();
        let size = frame.scale * frame.grown;
        let cloth = ClothDesc {
            mesh: ClothMesh {
                positions: part.bind.iter().map(|p| *p * size).collect(),
                triangles: part.surface.triangles.clone(),
            },
            position: frame.position,
            rotation: frame.rotation,
            attachments: pins
                .iter()
                .map(|&i| ClothAttachment {
                    vertex: i,
                    target: Some(
                        frame.local(
                            part.surface
                                .skin(i as usize, pose.rows, SkinningMethod::Linear)[0],
                        ),
                    ),
                })
                .collect(),
            ..desc.cloth.clone()
        };
        let mut out = Self {
            sim: ClothSim::new(&cloth).map_err(refused)?,
            anchor: desc.anchor,
            skinning: SkinningMethod::Linear,
            skinned: vec![Vec3::ZERO; pins.len()],
            pins,
            held,
            ticks: [part.bind.clone(), part.bind.clone()],
            part,
        };
        out.aim(pose)?;
        out.publish(pose, &frame);
        out.hold();
        Ok(out)
    }

    /// The garment at the last tick, in the character's model space: one position for each of its
    /// part's [`ClothPart::vertices`].
    pub fn positions(&self) -> &[Vec3] {
        &self.ticks[1]
    }

    /// The part it is the cloth of.
    pub fn part(&self) -> &Arc<ClothPart> {
        &self.part
    }

    /// How the pins are skinned from the next tick on: the character's own method, which
    /// [`ClothUse::skinning`] tells. Linear until set.
    pub fn set_skinning(&mut self, method: SkinningMethod) {
        self.skinning = method;
    }

    /// Steps the cloth by `dt` seconds to `pose`: once a tick, after the rigid step, with the
    /// entity's `WorldTransform` and the tick's palette. `wind` and `colliders` are
    /// `ClothSim::step`'s. On an error the garment keeps the last tick's shape, still, as
    /// [`Self::hold`] does.
    pub fn step(
        &mut self,
        pose: &ClothPose<'_>,
        dt: f32,
        wind: Vec3,
        colliders: &[ClothCollider],
    ) -> Result<(), CharacterError> {
        let frame = self.aim(pose).and_then(|frame| {
            self.sim
                .set_frame(frame.position, frame.rotation)
                .and_then(|()| self.sim.step(dt, wind, colliders))
                .map_err(refused)?;
            Ok(frame)
        });
        self.or_hold(frame).map(|frame| {
            self.ticks.swap(0, 1);
            self.publish(pose, &frame);
        })
    }

    /// Carries the cloth to `pose` as it hangs, for a teleport: call it before the tick's
    /// [`Self::step`], and [`Characters::teleport`] for the frame that draws it. On an error the
    /// garment keeps the last tick's shape, still.
    pub fn teleport(&mut self, pose: &ClothPose<'_>) -> Result<(), CharacterError> {
        let frame = self.aim(pose).and_then(|frame| {
            let moved = self.sim.teleport(frame.position, frame.rotation);
            moved.map(|()| frame).map_err(refused)
        });
        let frame = self.or_hold(frame)?;
        self.publish(pose, &frame);
        self.hold();
        Ok(())
    }

    /// Puts the cloth back at rest at `pose`, still. On an error the garment keeps the last
    /// tick's shape, still.
    pub fn reset(&mut self, pose: &ClothPose<'_>) -> Result<(), CharacterError> {
        let frame = self.aim(pose).and_then(|frame| {
            let moved = self.sim.set_frame(frame.position, frame.rotation);
            moved.map(|()| frame).map_err(refused)
        });
        let frame = self.or_hold(frame)?;
        self.sim.reset();
        self.publish(pose, &frame);
        self.hold();
        Ok(())
    }

    /// A tick without a step, such as for a character nobody sees: the garment keeps the last
    /// tick's shape on the character, still.
    pub fn hold(&mut self) {
        let [before, last] = &mut self.ticks;
        before.copy_from_slice(last);
    }

    /// `result`, after [`Self::hold`] when it is an error: the frames until the next good tick
    /// would otherwise blend the last two again.
    fn or_hold<T>(&mut self, result: Result<T, CharacterError>) -> Result<T, CharacterError> {
        if result.is_err() {
            self.hold();
        }
        result
    }

    /// The simulation, to set its quality. Moving or stepping it here is not drawn.
    pub fn sim_mut(&mut self) -> &mut ClothSim {
        &mut self.sim
    }

    /// Points the attachments at where `pose` skins the pins. Before the frame moves, since both
    /// `ClothSim::teleport` and a long `set_frame` place them at the targets they have.
    fn aim(&mut self, pose: &ClothPose<'_>) -> Result<Frame, CharacterError> {
        let frame = Frame::new(pose, self.anchor)?;
        for (at, &i) in self.skinned.iter_mut().zip(&self.pins) {
            let surface = &self.part.surface;
            [*at, _, _] = surface.skin(i as usize, pose.rows, self.skinning);
        }
        for (k, at) in self.skinned.iter().enumerate() {
            self.sim
                .set_attachment(k, frame.local(*at))
                .map_err(refused)?;
        }
        Ok(frame)
    }

    /// Writes the last tick from the simulation, in the model space of `pose`. What a pin holds
    /// is where the skeleton puts it, without the round trip.
    fn publish(&mut self, pose: &ClothPose<'_>, frame: &Frame) {
        let (origin, positions) = self.sim.positions();
        let base = origin.relative_to(pose.position);
        let back = pose.rotation.inverse();
        let last = &mut self.ticks[1];
        for (out, p) in last.iter_mut().zip(positions) {
            *out = back.rotate(base + *p) / frame.scale;
        }
        for &(i, pin) in &self.held {
            last[i as usize] = self.skinned[pin as usize];
        }
    }

    /// Appends the garment at `alpha` between its two ticks: exactly the last one's bits at 1 or
    /// above.
    fn blend(&self, alpha: f32, out: &mut Vec<Vec3>) {
        let [before, last] = &self.ticks;
        if alpha < 1.0 {
            let t = alpha.max(0.0);
            out.extend(before.iter().zip(last).map(|(a, b)| a.lerp(*b, t)));
        } else {
            out.extend_from_slice(last);
        }
    }
}

/// Garments of the characters some view saw in the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClothStats {
    /// Drawn where the simulation put them, or on the way from there to the skinned mesh.
    pub drawn: u32,
    /// Of those, the ones on the way: near the end of the near LOD
    /// ([`crate::CharacterLodChain::cloth_share`]).
    pub eased: u32,
    /// Skinned with the rest of the character: it was too far for cloth or drawn from a mesh the
    /// garment is not on ([`ClothPart::draws`]), a position was not finite, or another feature had prepared the
    /// shared skinning pass first ([`Characters::with_skinning`]).
    pub skinned: u32,
}

/// How the last prepared frame used the garment of an entity's character
/// ([`Characters::cloth_uses`]).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClothUse {
    pub entity: Entity,
    /// A view or shadow map saw the character, at a LOD and from a mesh that draw its garment.
    pub shown: bool,
    /// How the character is skinned, for [`CharacterCloth::set_skinning`].
    pub skinning: SkinningMethod,
}

/// A character's garment as it is drawn.
#[derive(Debug)]
struct Garment {
    part: Arc<ClothPart>,
    /// Where the next frame draws it, in model space.
    positions: Vec<Vec3>,
    finite: bool,
    /// What the last frame that drew it wrote, on `mesh`.
    vertices: Vec<SkinnedVertex>,
    mesh: CharacterMeshId,
    /// Where a lighter mesh's vertices are this frame.
    placed: Vec<Vec3>,
    /// Drawn from the simulation in the last prepared frame.
    drawn: bool,
    /// The next frame shows no motion of the cloth's own.
    still: bool,
    /// The entity whose component set it; `None` when the handle did.
    entity: Option<Entity>,
    /// [`ClothUse::shown`] in the last prepared frame.
    shown: bool,
}

impl Garment {
    fn new(part: &Arc<ClothPart>, entity: Option<Entity>) -> Self {
        let (vertices, placed) = part.room();
        let mut out = Self {
            part: Arc::clone(part),
            positions: Vec::with_capacity(part.bind.len()),
            finite: false,
            vertices: Vec::with_capacity(vertices),
            mesh: part.surface.mesh,
            placed: Vec::with_capacity(placed),
            drawn: false,
            still: false,
            entity,
            shown: false,
        };
        out.vertices.extend_from_slice(&part.surface.authored);
        out
    }

    /// Fills `vertices` as the garment is on `mesh`, and gives its first vertex there; `None` when
    /// it is not on it. With `ease`, a share below 1, the character's palette and its method, the
    /// garment is that much the simulation's and the rest the skinned mesh's. Allocates nothing,
    /// whichever mesh the last frame drew.
    fn shape(
        &mut self,
        mesh: CharacterMeshId,
        still: bool,
        ease: Option<(f32, &[[f32; 12]], SkinningMethod)>,
    ) -> Option<u32> {
        let (surface, follow) = self.part.on(mesh)?;
        // Another mesh's vertices are no motion of the cloth's own.
        let changed = self.mesh != mesh;
        if changed {
            self.mesh = mesh;
            self.vertices.clear();
            self.vertices.extend_from_slice(&surface.authored);
        }
        let positions = match follow {
            Some(follow) => {
                place(follow, &self.positions, &mut self.placed);
                &self.placed
            }
            None => &self.positions,
        };
        let still = still || changed;
        surface.rebuild(positions, still, &mut self.vertices);
        if let Some((share, rows, method)) = ease {
            surface.ease(rows, method, share, still, &mut self.vertices);
        }
        Some(surface.first)
    }
}

/// An entity's garment as extract copied it.
#[derive(Debug)]
struct Extracted {
    entity: Entity,
    part: Arc<ClothPart>,
    /// Its positions in [`Extract::positions`].
    positions: Range<usize>,
}

#[derive(Debug, Default)]
struct Extract {
    garments: Vec<Extracted>,
    positions: Vec<Vec3>,
}

/// Every character's garment, and what the last extract copied.
#[derive(Debug, Default)]
pub(super) struct ClothStore {
    garments: BTreeMap<u32, Garment>,
    extract: Extract,
    stats: ClothStats,
    /// The palette of the garment being eased.
    rows: Vec<[f32; 12]>,
}

impl ClothStore {
    /// Draws `part` at the positions `fill` appends from now on. Allocates nothing for a
    /// character that had the same garment.
    fn set(
        &mut self,
        skinning: &Skinning,
        (id, instance): (u32, InstanceId),
        part: &Arc<ClothPart>,
        entity: Option<Entity>,
        fill: impl FnOnce(&mut Vec<Vec3>),
    ) {
        let new = || Garment::new(part, entity);
        let garment = self.garments.entry(id).or_insert_with(new);
        if !Arc::ptr_eq(&garment.part, part) {
            *garment = new();
        }
        garment.entity = entity;
        garment.positions.clear();
        fill(&mut garment.positions);
        // A lighter mesh's vertex is inside the simulated triangles but for what is left over.
        let sphere = sphere(&garment.positions).map(|(centre, r)| (centre, r + part.reach));
        garment.finite = sphere.is_some();
        skinning.set_extra_bounds(instance, sphere);
    }

    fn remove(&mut self, skinning: &Skinning, (id, instance): (u32, InstanceId)) {
        if self.garments.remove(&id).is_some() {
            skinning.set_extra_bounds(instance, None);
        }
    }

    /// The garment of character `id` shows no motion of its own on the next frame drawn.
    pub(super) fn still(&mut self, id: u32) {
        if let Some(garment) = self.garments.get_mut(&id) {
            garment.still = true;
        }
    }
}

/// A sphere around `positions`, grown by more than its own rounding; `None` when one is not
/// finite.
fn sphere(positions: &[Vec3]) -> Option<(Vec3, f32)> {
    let first = *positions.first()?;
    let (mut lo, mut hi) = (first, first);
    for p in positions {
        if !finite(*p) {
            return None;
        }
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let centre = lo * 0.5 + hi * 0.5;
    let farthest = positions
        .iter()
        .map(|p| (*p - centre).length())
        .fold(0.0, f32::max);
    let radius = farthest * (1.0 + 1e-5) + centre.length() * 1e-6;
    (finite(centre) && radius.is_finite()).then_some((centre, radius))
}

/// Copies the world's garments at the frame's [`TickAlpha`]. A crowd member's stays behind: an
/// entity with a [`CrowdFrame`] is no character this frame.
pub(super) fn extract(state: &mut State, world: &World) {
    let alpha = world.resource::<TickAlpha>().map_or(1.0, |a| a.0);
    let out = &mut state.cloth.extract;
    out.garments.clear();
    out.positions.clear();
    let mut query = QueryState::<(Entity, &CharacterCloth), Without<CrowdFrame>>::new(world);
    for (entity, cloth) in query.iter(world) {
        let start = out.positions.len();
        cloth.blend(alpha, &mut out.positions);
        out.garments.push(Extracted {
            entity,
            part: Arc::clone(&cloth.part),
            positions: start..out.positions.len(),
        });
    }
    out.garments.sort_unstable_by_key(|g| g.entity.to_bits());
}

/// Gives the characters of entities the garments of the last extract, and takes them from those
/// whose entity has none any more.
pub(super) fn sync_ecs(state: &mut State, ecs: &BTreeMap<u64, EcsCharacter>) {
    let extracted = std::mem::take(&mut state.cloth.extract);
    for (entity, character) in ecs {
        let id = character.id.0;
        let Some(instance) = state.characters.get(&id).map(|c| c.instance) else {
            continue;
        };
        let (cloth, to) = (&mut state.cloth, (id, instance));
        match extracted
            .garments
            .binary_search_by_key(entity, |g| g.entity.to_bits())
        {
            Ok(at) => {
                let g = &extracted.garments[at];
                let positions = &extracted.positions[g.positions.clone()];
                cloth.set(&state.skinning, to, &g.part, Some(g.entity), |out| {
                    out.extend_from_slice(positions);
                });
            }
            Err(_) if cloth.garments.get(&id).is_some_and(|g| g.entity.is_some()) => {
                cloth.remove(&state.skinning, to);
            }
            Err(_) => {}
        }
    }
    state.cloth.extract = extracted;
}

/// Gives geometry the garments this frame draws from the simulation, once every character has
/// its LOD and mesh, and forgets those of characters that are gone. When another feature has
/// already prepared the pass for `frame`, this frame skins them and a push would only be drawn a
/// frame late, so none is made.
pub(super) fn draw(state: &mut State, frame: u64) {
    let (characters, skinning) = (&state.characters, &state.skinning);
    let late = skinning.prepared(frame);
    let ClothStore {
        garments,
        stats,
        rows,
        ..
    } = &mut state.cloth;
    *stats = ClothStats::default();
    garments.retain(|id, _| characters.contains_key(id));
    for (id, garment) in garments {
        let was_drawn = std::mem::take(&mut garment.drawn);
        garment.shown = false;
        let Some(c) = characters.get(id).filter(|c| c.seen) else {
            continue;
        };
        let still = std::mem::take(&mut garment.still) || !was_drawn;
        let near = matches!(c.lod, CharacterLod::Hero | CharacterLod::Near) && c.cloth_share > 0.0;
        let drawn = c.drawn.map(|mesh| CharacterMeshId(mesh as u32));
        let on = drawn.filter(|m| near && garment.part.draws(*m));
        garment.shown = on.is_some();
        let ready = on.filter(|_| !late && garment.finite);
        let eased = c.cloth_share < 1.0;
        let ease = (eased && ready.is_some()).then(|| {
            skinning.palette_rows(c.instance, rows);
            let method = skinning.instance_method(c.instance).unwrap_or_default();
            (c.cloth_share, rows.as_slice(), method)
        });
        if let Some(first) = ready.and_then(|mesh| garment.shape(mesh, still, ease)) {
            garment.drawn = skinning
                .set_deformed(c.instance, first, &garment.vertices)
                .is_ok();
        }
        if garment.drawn {
            stats.drawn += 1;
            stats.eased += u32::from(eased);
        } else {
            stats.skinned += 1;
        }
    }
}

impl Characters {
    /// Submesh `part` of `mesh` as a garment, for [`CharacterCloth::new`]. `data` is what
    /// [`Self::add_mesh`] made the mesh from. Share one part between the characters of a mesh.
    ///
    /// The submesh's vertices must be one run that no other submesh uses, which is how the mesh
    /// cook numbers a submesh with vertices of its own. Refuses one that is not, naming the
    /// vertex, one of more than `MAX_CLOTH_VERTICES`, and `data` that is not the mesh's.
    pub fn cloth_part(
        &self,
        mesh: CharacterMeshId,
        data: &MeshData,
        part: u32,
    ) -> Result<Arc<ClothPart>, CharacterError> {
        self.cloth_part_with_lods(mesh, data, part, &[])
    }

    /// [`Self::cloth_part`], drawn from the simulation on these lighter meshes of the character too
    /// ([`Self::set_mesh_lods`]). Each vertex of a lighter mesh's garment follows the nearest point of
    /// the full garment at rest, on the side it faces.
    ///
    /// Refuses what [`Self::cloth_part`] refuses of each mesh, one mesh twice, and a vertex farther
    /// from the full garment than a tenth of the radius of a sphere round it, which it names.
    pub fn cloth_part_with_lods(
        &self,
        mesh: CharacterMeshId,
        data: &MeshData,
        part: u32,
        lods: &[ClothLodMesh<'_>],
    ) -> Result<Arc<ClothPart>, CharacterError> {
        let mut out = ClothPart::new(self.cloth_surface(mesh, data, part)?);
        for lod in lods {
            if out.draws(lod.mesh) {
                return invalid(format!("character mesh {} is given twice", lod.mesh.0));
            }
            out.follow(self.cloth_surface(lod.mesh, lod.data, lod.part)?)?;
        }
        Ok(Arc::new(out))
    }

    fn cloth_surface(
        &self,
        mesh: CharacterMeshId,
        data: &MeshData,
        part: u32,
    ) -> Result<Surface, CharacterError> {
        let source = self.lock().mesh_at(mesh)?.source;
        data.validate()?;
        if !data.is_skinned()
            || data.positions.len() != source.vertex_count as usize
            || data.bounding_sphere() != source.sphere
        {
            return invalid(format!("the data is not character mesh {}'s", mesh.0));
        }
        let parts = data.parts();
        let Some(range) = parts.get(part as usize).cloned() else {
            return Err(CharacterError::UnknownPart {
                part,
                parts: parts.len(),
            });
        };
        Surface::new(mesh, data, part, range)
    }

    /// Draws a character's garment where `cloth` is, `alpha` of the way between its two ticks,
    /// from now on; `None` skins the garment again. Call it each frame with the frame's
    /// `TickAlpha`: the cloth is copied, so a later step is not seen until then. An alpha of 1 is
    /// the last tick. A character has one garment.
    ///
    /// The garment is skinned with the character instead in a frame that draws the character
    /// beyond the near LOD or from a mesh the garment is not on ([`ClothPart::draws`]), when a
    /// position is not finite, or when another feature prepared a shared skinning pass first
    /// ([`Self::with_skinning`]); [`Self::cloth_stats`] counts those.
    pub fn set_cloth(
        &self,
        id: CharacterId,
        cloth: Option<(&CharacterCloth, f32)>,
    ) -> Result<(), CharacterError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let instance = state
            .characters
            .get(&id.0)
            .ok_or(CharacterError::UnknownCharacter(id))?
            .instance;
        let to = (id.0, instance);
        match cloth {
            Some((cloth, alpha)) => {
                state
                    .cloth
                    .set(&state.skinning, to, &cloth.part, None, |out| {
                        cloth.blend(alpha, out);
                    });
            }
            None => state.cloth.remove(&state.skinning, to),
        }
        Ok(())
    }

    /// How the last prepared frame drew the garments of the characters it saw.
    pub fn cloth_stats(&self) -> ClothStats {
        self.lock().cloth.stats
    }

    /// Replaces `out` with one entry for each entity that wore a [`CharacterCloth`] in the last
    /// prepared frame, sorted by entity. A garment without an entry has not been drawn yet. What
    /// steps garments reads it to leave out those nobody sees.
    pub fn cloth_uses(&self, out: &mut Vec<ClothUse>) {
        out.clear();
        let guard = self.lock();
        let state = &*guard;
        out.extend(state.cloth.garments.iter().filter_map(|(id, g)| {
            let method = |c: &super::CharacterEntry| state.skinning.instance_method(c.instance);
            let skinning = state.characters.get(id).and_then(method);
            g.entity.map(|entity| ClothUse {
                entity,
                shown: g.shown,
                skinning: skinning.unwrap_or_default(),
            })
        }));
        drop(guard);
        out.sort_unstable_by_key(|u| u.entity.to_bits());
    }
}

/// How a lighter mesh's garment is bound and placed (CHAR-42), on shapes no simulation makes.
#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of `columns` × `rows` over 0.5 m by 1 m, facing +z, at `z`, moved by `shift` in its
    /// plane. Turned over it faces -z.
    fn sheet((columns, rows): (u32, u32), shift: [f32; 2], z: f32, over: bool) -> MeshData {
        let cloth = ClothMesh::sheet(0.5, 1.0, columns, rows);
        let place = |p: &Vec3| [p.x + shift[0], p.y + shift[1], z];
        let mut indices: Vec<u32> = cloth.triangles.iter().flatten().copied().collect();
        if over {
            indices
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .for_each(|t| t.swap(1, 2));
        }
        let n = cloth.positions.len();
        MeshData {
            positions: cloth.positions.iter().map(place).collect(),
            normals: vec![[0.0, 0.0, if over { -1.0 } else { 1.0 }]; n],
            joints: vec![[0; 4]; n],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; n],
            indices,
            ..MeshData::default()
        }
    }

    /// `b` after `a`, in one submesh.
    fn both(mut a: MeshData, b: MeshData) -> MeshData {
        let base = a.positions.len() as u32;
        a.positions.extend(b.positions);
        a.normals.extend(b.normals);
        a.joints.extend(b.joints);
        a.weights.extend(b.weights);
        a.indices.extend(b.indices.iter().map(|i| i + base));
        a
    }

    fn surface(mesh: u32, data: &MeshData) -> Surface {
        let all = 0..data.indices.len() as u32;
        Surface::new(CharacterMeshId(mesh), data, 0, all).unwrap()
    }

    /// `full` with `lod` bound to it.
    fn bound(full: &MeshData, lod: &MeshData) -> ClothPart {
        let mut part = ClothPart::new(surface(0, full));
        part.follow(surface(1, lod)).unwrap();
        part
    }

    fn placed(part: &ClothPart, positions: &[Vec3]) -> Vec<Vec3> {
        let mut out = Vec::new();
        place(&part.lods[0].follow, positions, &mut out);
        out
    }

    #[test]
    fn an_authored_lod_follows_the_surface() {
        const RADIUS: f32 = 0.5;
        const OFF: f32 = 0.005;
        let full = sheet((17, 33), [0.0; 2], 0.0, false);
        // No vertex of it is one of the full mesh's, and none is past its edge.
        let mut lod = sheet((6, 12), [0.0; 2], OFF, false);
        for p in &mut lod.positions {
            (p[0], p[1]) = (p[0] * 0.93, p[1] * 0.93 - 0.01);
        }
        let part = bound(&full, &lod);
        assert!((part.reach - OFF).abs() < 1e-6, "{}", part.reach);
        let bent = |p: &Vec3, radius: f32| {
            let (s, c) = (p.x / RADIUS).sin_cos();
            Vec3::new(s * radius, p.y, c * radius)
        };
        let positions: Vec<Vec3> = part.bind.iter().map(|p| bent(p, RADIUS)).collect();
        let edge = (0.5f32 / 16.0).hypot(1.0 / 32.0);
        let most = edge * edge / (8.0 * RADIUS) + 1e-4;
        for (at, p) in placed(&part, &positions).iter().zip(&lod.positions) {
            let out = at.x.hypot(at.z) - (RADIUS + OFF);
            assert!(
                out.abs() <= most,
                "{out} m from the cylinder; the most is {most}"
            );
            let far = (*at - bent(&v3(*p), RADIUS + OFF)).length();
            assert!(far < edge, "{far} m from its own place");
        }
        // The control: without what is left over it is on the cloth, 5 mm in.
        let mut flat = part.lods[0].follow.clone();
        flat.iter_mut().for_each(|f| f.off = Vec3::ZERO);
        let mut on = Vec::new();
        place(&flat, &positions, &mut on);
        assert!(on.iter().all(|p| p.x.hypot(p.z) < RADIUS + 1e-6));
    }

    #[test]
    fn a_rigid_move_moves_a_lod_rigidly() {
        let full = sheet((9, 17), [0.0; 2], 0.0, false);
        // Past the full sheet's edge on two sides, so what is left over is in every direction.
        let lod = sheet((5, 7), [0.02, 0.03], 0.01, false);
        let part = bound(&full, &lod);
        for (axis, angle) in [
            (Vec3::UP, 1.1),
            (Vec3::new(0.6, 0.0, 0.8), 2.7),
            (Vec3::new(0.0, 0.6, -0.8), -3.0),
        ] {
            let turn = Quat::from_axis_angle(axis, angle);
            let moved = |p: Vec3| turn.rotate(p) + Vec3::new(0.7, 1.4, -0.3);
            let positions: Vec<Vec3> = part.bind.iter().map(|p| moved(*p)).collect();
            for (at, p) in placed(&part, &positions).iter().zip(&lod.positions) {
                let off = (*at - moved(v3(*p))).length();
                assert!(off < 1e-5, "{off} m");
            }
        }
    }

    /// A seam's vertices are at one place with normals a little apart: one binding, one bit
    /// pattern, wherever the cloth goes. So are a hem's, whose two normals face away.
    #[test]
    fn a_lod_seam_stays_closed() {
        let full = both(
            sheet((9, 17), [0.0; 2], 0.0, false),
            sheet((9, 17), [0.0; 2], 0.0, true),
        );
        let mut lod = both(
            sheet((4, 6), [0.0; 2], 0.004, false),
            sheet((4, 6), [0.0; 2], 0.004, true),
        );
        let n = lod.positions.len() / 2;
        for i in 0..n {
            lod.normals[i] = [0.1 * (i % 3) as f32, 0.0, 1.0];
        }
        let part = bound(&full, &lod);
        let wavy = |p: &Vec3| *p + Vec3::new(0.0, 0.0, 0.1 * (p.y * 9.0 + p.x * 5.0).sin());
        let positions: Vec<Vec3> = part.bind.iter().map(wavy).collect();
        let at = placed(&part, &positions);
        for i in 0..n {
            let bits = |p: Vec3| a3(p).map(f32::to_bits);
            assert_eq!(bits(at[i]), bits(at[i + n]), "vertex {i}");
        }
    }

    #[test]
    fn a_lining_stays_inside() {
        // The cloth and its lining 2 mm apart; the lighter mesh's lining is nearer the outside.
        let full = both(
            sheet((9, 17), [0.0; 2], 0.001, false),
            sheet((9, 17), [0.0; 2], -0.001, true),
        );
        let lod = both(
            sheet((4, 6), [0.0; 2], 0.001, false),
            sheet((4, 6), [0.0; 2], 0.0004, true),
        );
        let part = bound(&full, &lod);
        let outside = (part.bind.len() / 2) as u32;
        let all = Triangles::new(&part.surface.triangles, &part.bind);
        for (i, f) in part.lods[0].follow.iter().enumerate() {
            let lining = i >= lod.positions.len() / 2;
            assert_eq!(f.corners[0] >= outside, lining, "vertex {i}");
            // The control: by distance alone every one is on the outside.
            let (_, near) = all.nearest(v3(lod.positions[i]), |_| true).unwrap();
            assert!(near.corners[0] < outside, "vertex {i}");
        }
        // Where nothing faces a place, all of it counts.
        let part = bound(
            &sheet((9, 17), [0.0; 2], 0.0, false),
            &sheet((4, 6), [0.0; 2], 0.0, true),
        );
        assert!(part.reach < 1e-6, "{}", part.reach);
    }

    /// The search that leaves triangles out finds what a search through all of them finds.
    #[test]
    fn the_search_misses_nothing() {
        let full = sheet((9, 17), [0.0; 2], 0.0, false);
        let mut part = ClothPart::new(surface(0, &full));
        for p in &mut part.bind {
            p.z = 0.08 * (p.y * 11.0).sin() * (p.x * 9.0).cos();
        }
        let sorted = Triangles::new(&part.surface.triangles, &part.bind);
        for k in 0..500 {
            let (a, b, c) = ((k % 7) as f32, (k % 11) as f32, (k % 13) as f32);
            let p = Vec3::new(a * 0.09 - 0.27, 0.1 - b * 0.12, c * 0.03 - 0.18);
            let mut best = (f32::INFINITY, [0; 3]);
            for t in &part.surface.triangles {
                let at = t.map(|i| part.bind[i as usize]);
                let left = p - blend3(at, nearest(p, at));
                if left.dot(left) < best.0 {
                    best = (left.dot(left), *t);
                }
            }
            let (squared, found) = sorted.nearest(p, |_| true).unwrap();
            assert_eq!((squared, found.corners), best, "{p:?}");
        }
    }

    /// Frames that change mesh reuse the room a garment starts with, a lighter mesh with more
    /// vertices than the full one included.
    #[test]
    fn changing_mesh_makes_no_room() {
        let full = sheet((9, 17), [0.0; 2], 0.0, false);
        let mut part = ClothPart::new(surface(0, &full));
        let lods = [(5, 9), (12, 20)].map(|grid| sheet(grid, [0.0; 2], 0.0, false));
        for (mesh, lod) in (1..).zip(&lods) {
            part.follow(surface(mesh, lod)).unwrap();
        }
        let mut garment = Garment::new(&Arc::new(part), None);
        garment
            .positions
            .extend_from_slice(&garment.part.bind.clone());
        let room = |g: &Garment| {
            let at = (g.vertices.as_ptr(), g.placed.as_ptr());
            (at, g.vertices.capacity(), g.placed.capacity())
        };
        let start = room(&garment);
        let rows = [[1.0, 0.0, 0.0, 0.1, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]];
        for (k, mesh) in [0, 1, 2, 0, 2, 1, 1, 0].into_iter().enumerate() {
            let rows = rows.as_slice();
            let ease = (k % 3 != 0).then_some((0.5, rows, SkinningMethod::DualQuat));
            assert_eq!(garment.shape(CharacterMeshId(mesh), false, ease), Some(0));
            let vertices = [&full, &lods[0], &lods[1]][mesh as usize].positions.len();
            assert_eq!(garment.vertices.len(), vertices);
            assert_eq!(room(&garment), start, "mesh {mesh}");
        }
        assert_eq!(garment.shape(CharacterMeshId(3), false, None), None);
    }

    /// What binding a lighter mesh costs once at load, printed.
    #[test]
    #[ignore = "a benchmark"]
    fn measure_binding() {
        let _alone = euc_verify_harness::bench::exclusive();
        for (name, full, lod) in [
            ("600 to 1,102 triangles", (20, 30), (20, 30)),
            ("16,384 to 32,258 triangles", (128, 128), (128, 128)),
        ] {
            let full = sheet(full, [0.0; 2], 0.0, false);
            let lod = sheet(lod, [0.003, 0.002], 0.005, false);
            let start = std::time::Instant::now();
            let part = bound(&full, &lod);
            let took = start.elapsed();
            println!(
                "bind {name}: {took:?}, {} vertices",
                part.lods[0].follow.len()
            );
        }
    }
}
