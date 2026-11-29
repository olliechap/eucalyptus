//! The fixture `euc_voxel_net`'s tests and the `client_rpc` fuzz target's voxel inputs in
//! `engine/fuzz` share (VOX-08d), compiled from this one file in both, so a seed opens there
//! exactly as it does here. It uses no feature a shipped build lacks.

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, World, WorldDesc};
use euc_math::WorldPos;
use euc_reflect::Reflect;
use euc_replication::{NetClassDesc, Replicated, ReplicationRegistry, ReplicationRegistryBuilder};
use euc_transport::{ConnectionId, NetCodec};
use euc_voxel_data::{HeightField, PixelImage, VoxelChunks, VoxelEdit};
use euc_voxel_net::{register_voxel_replication, VoxelEditPolicy, VoxelNetDesc, VoxelNetField};

/// The fixture field: 96 by 64 pixels in 8-pixel chunks, cut into regions of 4 chunks (32
/// pixels) a side, so 3 by 2 regions.
pub const FIELD: [u32; 2] = [96, 64];
pub const CHUNK: u32 = 8;
pub const SIDE: u32 = 32;
/// The field's id on the wire.
pub const ID: u8 = 7;
/// The region radius: above the half-diagonal (22.6 m at 1 m a pixel), and wide enough that a
/// view at the field's centre reaches all six regions.
pub const RADIUS: f32 = 40.0;

pub fn desc() -> VoxelNetDesc {
    VoxelNetDesc {
        region_chunks: 4,
        region_radius_m: RADIUS,
    }
}

pub fn net_field() -> VoxelNetField {
    VoxelNetField {
        id: ID,
        origin: WorldPos::ORIGIN,
        voxel_size: 1.0,
    }
}

/// Ground with holes and steps, from `seed`.
pub fn ground(seed: u32) -> HeightField {
    HeightField::from_fn(FIELD[0], FIELD[1], move |x, y| {
        let h = (x.wrapping_mul(7) ^ y.wrapping_mul(13) ^ seed).wrapping_mul(2_654_435_761);
        if h.is_multiple_of(23) {
            None
        } else {
            Some(((h >> 8) % 9) as u16 + 1)
        }
    })
}

/// The fixture's texels, from `seed`.
pub fn texels(seed: u32) -> Vec<u8> {
    (0..FIELD[0] * FIELD[1])
        .flat_map(|i| {
            let v = i.wrapping_mul(2_246_822_519) ^ seed;
            [v as u8, (v >> 8) as u8, (v >> 16) as u8, 255]
        })
        .collect()
}

/// The fixture's chunks at `chunk_size`, with texels when `with_texels`, from `seed`.
pub fn chunks_with(seed: u32, chunk_size: u32, with_texels: bool) -> VoxelChunks {
    let chunks = VoxelChunks::new(ground(seed), chunk_size).unwrap();
    let mut chunks = if with_texels {
        let rgba = texels(seed);
        let image = PixelImage::new(FIELD[0], FIELD[1], &rgba).unwrap();
        chunks.with_texels(&image).unwrap()
    } else {
        chunks
    };
    chunks.clear_dirty();
    chunks
}

/// The server's and an honest client's chunks.
pub fn chunks() -> VoxelChunks {
    chunks_with(1, CHUNK, true)
}

/// A snapshot-stream component a moving entity carries, so a test can read snapshot staleness
/// beside the voxel stream.
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct Mover {
    pub x: u32,
}
impl Component for Mover {}

/// What a [`Recorder`] policy saw: each edit's clipped box.
pub type Seen = Arc<Mutex<Vec<[u32; 4]>>>;

/// A policy that records each clipped box it is given and refuses a box starting at `refuse_x`.
#[derive(Clone, Default)]
pub struct Recorder {
    pub seen: Seen,
    pub refuse_x: Option<u32>,
}

/// The policy's own refusal.
pub const POLICY_REASON: &str = "policy: not here";

impl VoxelEditPolicy for Recorder {
    fn check(
        &self,
        _: ConnectionId,
        _: u8,
        _: &VoxelEdit,
        clipped: [u32; 4],
        _: &World,
    ) -> Result<(), &'static str> {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(clipped);
        }
        if self.refuse_x == Some(clipped[0]) {
            return Err(POLICY_REASON);
        }
        Ok(())
    }
}

/// The tests' registry: the voxel registration with `desc` and `policy`, the moving
/// component and a `pawn` class.
pub fn builder_with(desc: &VoxelNetDesc, policy: Recorder) -> ReplicationRegistryBuilder {
    let mut b = ReplicationRegistry::builder();
    register_voxel_replication(&mut b, desc, policy).unwrap();
    b.register::<Mover>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    b
}

pub fn builder() -> ReplicationRegistryBuilder {
    builder_with(&desc(), Recorder::default())
}

/// A world and the tests' registry finished in it.
pub fn world_with(builder: &ReplicationRegistryBuilder) -> (World, Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    let registry = Arc::new(builder.clone().finish(&mut world).unwrap());
    (world, registry)
}

/// The `client_rpc` fuzz target's voxel fixture: a fresh world and the tests' registry.
pub fn voxel_replication() -> (World, Arc<ReplicationRegistry>) {
    world_with(&builder())
}

/// The fixture field registered with the fixture description.
pub fn fixture_fields() -> euc_voxel_net::VoxelNetFields {
    let mut fields = euc_voxel_net::VoxelNetFields::new();
    fields.insert(&desc(), net_field(), chunks()).unwrap();
    fields
}
