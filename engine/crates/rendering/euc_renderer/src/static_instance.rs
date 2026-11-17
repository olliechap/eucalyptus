//! The compact layout of a static instance (REND-10): 32 bytes that place an instance inside a
//! streaming cell, and the compute shader that expands them into the GPU scene's columns.
//!
//! A static instance never moves, so it needs no previous transform of its own, and inside one
//! cell its position needs far fewer bits than three `f64`s. Its record holds the position as
//! step numbers in the cell's [`CellFrame`] ([`QuantBits::U24`]: 24 bits across the cell on X
//! and Z, 30 bits over the frame's vertical range), the rotation as a 47-bit smallest-three
//! quaternion, one uniform scale, and the geometry, material, flags and cell it belongs to.
//!
//! | Word | Bits |
//! |---|---|
//! | 0 | X step (24), Y step bits 0..8 |
//! | 1 | Z step (24), Y step bits 8..16 |
//! | 2 | rotation bits 0..32 |
//! | 3 | rotation bits 32..47, three zero bits, Y step bits 16..30 |
//! | 4 | geometry |
//! | 5 | material |
//! | 6 | cell index (20), flags (12) |
//! | 7 | uniform scale, `f32` bits |
//!
//! The cell's place is not in the record. The scene keeps one [`STATIC_CELL_STRIDE`]-byte entry
//! per cell: the cell frame's origin relative to the scene origin, and the two step sizes. When
//! the origin moves only those entries change; [`STATIC_EXPAND_WGSL`] then rebuilds every
//! static instance's transform, previous transform, bounds, info and overrides on the GPU.

use euc_math::{
    CellFrame, DVec3, QuantBits, QuantizedQuat, QuantizedWorldPos, Quat, QuatBits, Vec3, WorldPos,
};

use crate::mesh::GeometryId;
use crate::scene::{InstanceDesc, MaterialId};

/// Bytes of one compact static instance, on the CPU and on the GPU.
pub const STATIC_INSTANCE_BYTES: u64 = 32;
/// Bytes of one cell's entry in the GPU cell table: `[offset.xyz, horizontal step]`,
/// `[vertical step, 0, 0, 0]`.
pub const STATIC_CELL_STRIDE: u64 = 32;
/// Most static cells a scene holds at once: the cell index has 20 bits and the last value marks
/// a slot that holds no compact instance.
pub const MAX_STATIC_CELLS: u32 = (1 << 20) - 1;
/// Instance flags a compact record can hold: the low 12 bits.
pub const STATIC_FLAG_MASK: u32 = (1 << 12) - 1;

/// The cell index of a slot with no compact instance in it.
pub(crate) const NO_CELL: u32 = (1 << 20) - 1;
const POSITION_BITS: QuantBits = QuantBits::U24;
const ROTATION_BITS: QuatBits = QuatBits::W47;

/// Why an instance cannot be stored compact. The scene stores it in the full layout instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCompact {
    /// The three scale factors differ, or the scale is zero, negative or not finite.
    Scale,
    /// The position is outside the cell's frame.
    OutsideCell,
    /// Flags past [`STATIC_FLAG_MASK`].
    Flags,
}

/// A static instance in 32 bytes. See the module docs for the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticInstance(pub [u32; 8]);

const _: () = assert!(std::mem::size_of::<StaticInstance>() as u64 == STATIC_INSTANCE_BYTES);

impl StaticInstance {
    /// The record of a slot that holds no compact instance: the expansion skips it.
    pub(crate) const NONE: Self = Self([0, 0, 0, 0, 0, 0, NO_CELL, 0]);

    /// Packs `desc`, placed in `frame`, as an instance of cell `cell` (below
    /// [`MAX_STATIC_CELLS`]).
    pub fn encode(desc: &InstanceDesc, frame: &CellFrame, cell: u32) -> Result<Self, NotCompact> {
        let s = desc.scale;
        if !(s.x == s.y && s.y == s.z && s.x > 0.0 && s.x.is_finite()) {
            return Err(NotCompact::Scale);
        }
        if !frame.contains(desc.position) {
            return Err(NotCompact::OutsideCell);
        }
        if desc.flags & !STATIC_FLAG_MASK != 0 {
            return Err(NotCompact::Flags);
        }
        let p = QuantizedWorldPos::encode(desc.position, frame, POSITION_BITS);
        let q = QuantizedQuat::encode(desc.rotation, ROTATION_BITS).bits;
        let y = p.vertical;
        Ok(Self([
            p.horizontal[0] | (y & 0xff) << 24,
            p.horizontal[1] | ((y >> 8) & 0xff) << 24,
            q as u32,
            ((q >> 32) as u32 & 0x7fff) | (y >> 16) << 18,
            desc.geometry.0,
            desc.material.0,
            (cell & NO_CELL) | desc.flags << 20,
            s.x.to_bits(),
        ]))
    }

    /// The position's step numbers in the cell's frame.
    pub fn quantized_position(self) -> QuantizedWorldPos {
        let w = self.0;
        QuantizedWorldPos {
            horizontal: [w[0] & 0x00ff_ffff, w[1] & 0x00ff_ffff],
            vertical: (w[0] >> 24) | (w[1] >> 24) << 8 | (w[3] >> 18) << 16,
            bits: POSITION_BITS,
        }
    }

    /// The world position, exact to half a step of `frame` (the frame it was encoded in).
    pub fn position(self, frame: &CellFrame) -> WorldPos {
        self.quantized_position().decode(frame)
    }

    pub fn rotation(self) -> Quat {
        QuantizedQuat {
            bits: u64::from(self.0[2]) | u64::from(self.0[3] & 0x7fff) << 32,
            width: ROTATION_BITS,
        }
        .decode()
    }

    /// The uniform scale.
    pub fn scale(self) -> f32 {
        f32::from_bits(self.0[7])
    }

    pub fn geometry(self) -> GeometryId {
        GeometryId(self.0[4])
    }

    pub fn material(self) -> MaterialId {
        MaterialId(self.0[5])
    }

    /// Index of the cell in the scene's cell table.
    pub fn cell(self) -> u32 {
        self.0[6] & NO_CELL
    }

    pub fn flags(self) -> u32 {
        self.0[6] >> 20
    }

    pub(crate) fn set_geometry(&mut self, geometry: GeometryId) {
        self.0[4] = geometry.0;
    }

    pub(crate) fn set_material(&mut self, material: MaterialId) {
        self.0[5] = material.0;
    }

    /// `flags` must be within [`STATIC_FLAG_MASK`].
    pub(crate) fn set_flags(&mut self, flags: u32) {
        self.0[6] = self.cell() | flags << 20;
    }

    /// The instance as it was spawned, within the quantisation error.
    pub fn desc(self, frame: &CellFrame) -> InstanceDesc {
        InstanceDesc {
            position: self.position(frame),
            rotation: self.rotation(),
            scale: uniform(self.scale()),
            geometry: self.geometry(),
            material: self.material(),
            flags: self.flags(),
        }
    }

    pub(crate) fn write(self, out: &mut [u8; STATIC_INSTANCE_BYTES as usize]) {
        for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.0) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
    }

    /// The worst distance on each axis between a position inside `frame` and where its record
    /// puts it: half a step.
    pub fn max_position_error_m(frame: &CellFrame) -> DVec3 {
        frame.max_error_m(POSITION_BITS)
    }

    /// The bound on the rotation error of a record, in degrees.
    pub const MAX_ROTATION_ERROR_DEGREES: f32 = QuantizedQuat::max_error_degrees(ROTATION_BITS);
}

pub(crate) fn uniform(s: f32) -> Vec3 {
    Vec3::new(s, s, s)
}

/// A cell's entry in the GPU cell table: where `frame` is from `origin`, and its step sizes.
pub(crate) fn cell_entry(frame: &CellFrame, origin: WorldPos) -> [f32; 8] {
    let offset = frame.origin().relative_to(origin);
    [
        offset.x,
        offset.y,
        offset.z,
        frame.horizontal_step_m(POSITION_BITS) as f32,
        frame.vertical_step_m(POSITION_BITS) as f32,
        0.0,
        0.0,
        0.0,
    ]
}

/// The compute shader that expands compact records into the scene's columns. Group 0:
///
/// | Binding | Content |
/// |---|---|
/// | 0 | `[count, all, row width, 0]`: slots to expand, and whether they are `0..count` or the list's |
/// | 1 | compact records, 8 words per slot |
/// | 2 | cell table, 2 `vec4<f32>` per cell |
/// | 3 | geometry table |
/// | 4 | the slots to expand, when not all |
/// | 5 to 9 | transforms, previous transforms, bounds, info, overrides (written) |
pub const STATIC_EXPAND_WGSL: &str = r#"
struct ExpandParams {
    count: u32,
    all: u32,
    row: u32,
    pad: u32,
};
struct GeometryEntry {
    header: vec4<u32>,
    lods: array<vec4<u32>, 4>,
    errors: vec4<f32>,
    sphere: vec4<f32>,
};
@group(0) @binding(0) var<uniform> params: ExpandParams;
@group(0) @binding(1) var<storage, read> records: array<u32>;
@group(0) @binding(2) var<storage, read> cells: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> geometries: array<GeometryEntry>;
@group(0) @binding(4) var<storage, read> dirty: array<u32>;
@group(0) @binding(5) var<storage, read_write> transforms: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> prev_transforms: array<vec4<f32>>;
@group(0) @binding(7) var<storage, read_write> bounds: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read_write> instance_info: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read_write> instance_overrides: array<vec4<f32>>;

const NO_CELL: u32 = 0xfffffu;
const SMALLEST_MAX: f32 = 0.70710678;

fn smallest(q: u32) -> f32 {
    return (f32(q & 0x7fffu) / 32767.0) * (2.0 * SMALLEST_MAX) - SMALLEST_MAX;
}

@compute @workgroup_size(64)
fn cs_expand(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x + gid.y * params.row;
    if (i >= params.count) {
        return;
    }
    var slot = i;
    if (params.all == 0u) {
        slot = dirty[i];
    }
    let b = slot * 8u;
    let w6 = records[b + 6u];
    let cell = w6 & NO_CELL;
    if (cell == NO_CELL) {
        return;
    }
    let w0 = records[b];
    let w1 = records[b + 1u];
    let w2 = records[b + 2u];
    let w3 = records[b + 3u];
    let frame = cells[cell * 2u];
    let v_step = cells[cell * 2u + 1u].x;

    // The middle of the position's steps, from the cell frame's origin. The vertical step
    // number is centred on the frame's reference height first, so heights near it keep every
    // bit.
    let y = i32((w0 >> 24u) | ((w1 >> 24u) << 8u) | ((w3 >> 18u) << 16u)) - (1 << 29);
    let local = vec3<f32>(
        (f32(w0 & 0xffffffu) + 0.5) * frame.w,
        (f32(y) + 0.5) * v_step,
        (f32(w1 & 0xffffffu) + 0.5) * frame.w,
    );
    let t = frame.xyz + local;

    // Smallest three: the dropped component is the largest and positive.
    let largest = w2 & 3u;
    let a = smallest(w2 >> 2u);
    let bq = smallest(w2 >> 17u);
    let c = smallest(w3);
    let d = sqrt(max(1.0 - a * a - bq * bq - c * c, 0.0));
    var q = vec4<f32>(d, a, bq, c);
    if (largest == 1u) {
        q = vec4<f32>(a, d, bq, c);
    } else if (largest == 2u) {
        q = vec4<f32>(a, bq, d, c);
    } else if (largest == 3u) {
        q = vec4<f32>(a, bq, c, d);
    }
    q = normalize(q);
    let s = bitcast<f32>(records[b + 7u]);
    let x2 = q.x + q.x;
    let y2 = q.y + q.y;
    let z2 = q.z + q.z;
    let r0 = vec4<f32>(s * (1.0 - q.y * y2 - q.z * z2), s * (q.x * y2 - q.w * z2), s * (q.x * z2 + q.w * y2), t.x);
    let r1 = vec4<f32>(s * (q.x * y2 + q.w * z2), s * (1.0 - q.x * x2 - q.z * z2), s * (q.y * z2 - q.w * x2), t.y);
    let r2 = vec4<f32>(s * (q.x * z2 - q.w * y2), s * (q.y * z2 + q.w * x2), s * (1.0 - q.x * x2 - q.y * y2), t.z);

    let row = slot * 3u;
    transforms[row] = r0;
    transforms[row + 1u] = r1;
    transforms[row + 2u] = r2;
    prev_transforms[row] = r0;
    prev_transforms[row + 1u] = r1;
    prev_transforms[row + 2u] = r2;
    let geometry = records[b + 4u];
    let sphere = geometries[geometry].sphere;
    let centre = vec4<f32>(sphere.xyz, 1.0);
    bounds[slot] = vec4<f32>(dot(r0, centre), dot(r1, centre), dot(r2, centre), sphere.w * s);
    instance_info[slot] = vec4<u32>(geometry, records[b + 5u], w6 >> 20u, 0xffffffffu);
    instance_overrides[slot * 2u] = vec4<f32>(1.0);
    instance_overrides[slot * 2u + 1u] = vec4<f32>(0.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::FLAG_CAST_SHADOW;

    fn frame(x: f64, z: f64, size: f64) -> CellFrame {
        CellFrame::new(WorldPos(DVec3::new(x, 40.0, z)), size).unwrap()
    }

    /// The angle between two rotations, in degrees.
    fn angle_degrees(a: Quat, b: Quat) -> f32 {
        let a = [a.x, a.y, a.z, a.w].map(f64::from);
        let b = [b.x, b.y, b.z, b.w].map(f64::from);
        // The chord between the two (q and -q are one rotation), which keeps its precision
        // for small angles.
        let chord = |sign: f64| {
            a.iter()
                .zip(b)
                .map(|(x, y)| (x - sign * y) * (x - sign * y))
                .sum::<f64>()
                .sqrt()
        };
        (4.0 * (chord(1.0).min(chord(-1.0)) * 0.5).asin()).to_degrees() as f32
    }

    /// A xorshift stream of values in 0..1.
    fn stream(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    #[test]
    fn a_record_is_32_bytes_and_round_trips_every_field() {
        assert_eq!(std::mem::size_of::<StaticInstance>(), 32);
        let frame = frame(99_968.0, -100_096.0, 128.0);
        let mut next = stream(0x9e37_79b9_7f4a_7c15);
        let (mut worst, mut worst_angle) = ([0.0f64; 3], 0.0f32);
        for i in 0..20_000u32 {
            let position = WorldPos(DVec3::new(
                99_968.0 + next() * 127.999,
                40.0 + (next() - 0.5) * 4_000.0,
                -100_096.0 + next() * 127.999,
            ));
            let q = [next() - 0.5, next() - 0.5, next() - 0.5, next() - 0.5];
            let len = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-9);
            let [x, y, z, w] = q.map(|v| (v / len) as f32);
            let rotation = Quat { x, y, z, w };
            let desc = InstanceDesc {
                position,
                rotation,
                scale: uniform(0.01 + next() as f32 * 50.0),
                geometry: GeometryId(i.wrapping_mul(2_654_435_761)),
                material: MaterialId(!i),
                flags: i & STATIC_FLAG_MASK,
            };
            let cell = i % MAX_STATIC_CELLS;
            let record = StaticInstance::encode(&desc, &frame, cell).unwrap();
            let back = record.desc(&frame);
            assert_eq!(record.cell(), cell);
            assert_eq!(back.geometry, desc.geometry);
            assert_eq!(back.material, desc.material);
            assert_eq!(back.flags, desc.flags);
            assert_eq!(back.scale, desc.scale, "the scale is kept exactly");
            let (a, b) = (back.position.0, position.0);
            for (w, d) in worst.iter_mut().zip([a.x - b.x, a.y - b.y, a.z - b.z]) {
                *w = w.max(d.abs());
            }
            worst_angle = worst_angle.max(angle_degrees(back.rotation, rotation));
        }
        // 100 km from the world origin: 4 µm across the cell, 2 µm in height.
        let bound = StaticInstance::max_position_error_m(&frame);
        println!("worst position error {worst:?} m, bound {bound:?}; rotation {worst_angle}°");
        assert!(bound.x < 4.0e-6 && bound.y < 2.0e-6);
        let slack = 1.0e-10;
        assert!(worst[0] <= bound.x + slack && worst[1] <= bound.y + slack);
        assert!(worst[2] <= bound.z + slack);
        assert!(worst_angle <= StaticInstance::MAX_ROTATION_ERROR_DEGREES);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let frame = frame(0.0, 0.0, 128.0);
        let at = |x: f64| WorldPos(DVec3::new(x, 40.0, 5.0));
        let desc = InstanceDesc::new(GeometryId(0), at(5.0));
        assert!(StaticInstance::encode(&desc, &frame, 0).is_ok());
        for scale in [
            Vec3::new(1.0, 2.0, 1.0),
            uniform(-1.0),
            Vec3::ZERO,
            uniform(f32::NAN),
            uniform(f32::INFINITY),
        ] {
            let desc = InstanceDesc { scale, ..desc };
            assert_eq!(
                StaticInstance::encode(&desc, &frame, 0),
                Err(NotCompact::Scale)
            );
        }
        for x in [-0.001, 128.0, f64::NAN] {
            let desc = InstanceDesc {
                position: at(x),
                ..desc
            };
            assert_eq!(
                StaticInstance::encode(&desc, &frame, 0),
                Err(NotCompact::OutsideCell)
            );
        }
        let desc = InstanceDesc {
            flags: FLAG_CAST_SHADOW | 1 << 12,
            ..desc
        };
        assert_eq!(
            StaticInstance::encode(&desc, &frame, 0),
            Err(NotCompact::Flags)
        );
    }

    #[test]
    fn the_empty_record_is_no_cell_and_setters_keep_the_rest() {
        assert_eq!(StaticInstance::NONE.cell(), NO_CELL);
        let frame = frame(0.0, 0.0, 256.0);
        let desc = InstanceDesc::new(GeometryId(7), WorldPos(DVec3::new(200.0, -900.0, 17.0)));
        let mut record = StaticInstance::encode(&desc, &frame, 4_321).unwrap();
        let before = record.desc(&frame);
        record.set_geometry(GeometryId(9));
        record.set_material(MaterialId(3));
        record.set_flags(0xabc);
        assert_eq!(record.geometry(), GeometryId(9));
        assert_eq!(record.material(), MaterialId(3));
        assert_eq!(record.flags(), 0xabc);
        assert_eq!(record.cell(), 4_321);
        assert_eq!(record.position(&frame), before.position);
        assert_eq!(record.rotation(), before.rotation);
    }

    #[test]
    fn a_cell_entry_is_the_frame_from_the_origin() {
        let frame = frame(100_096.0, 99_840.0, 128.0);
        let origin = WorldPos(DVec3::new(100_000.0, 0.0, 100_000.0));
        let entry = cell_entry(&frame, origin);
        assert_eq!(entry[..3], [96.0, 40.0, -160.0]);
        assert_eq!(entry[3], (128.0f64 / (1u64 << 24) as f64) as f32);
        assert_eq!(entry[4], (4096.0f64 / (1u64 << 30) as f64) as f32);
    }
}
