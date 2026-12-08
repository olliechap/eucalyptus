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

/// The `voxel_replay_file` fuzz target's fixture (VOX-16): a fresh world with the tests'
/// registry, the fixture field and the follow installed, as a client that plays a replay of a
/// voxel server holds them, so a seek's keyframe reaches the voxel sink and the follow loads it.
pub fn voxel_replay_replication() -> (World, Arc<ReplicationRegistry>) {
    let (mut world, registry) = world_with(&builder());
    world.insert_resource(fixture_fields());
    euc_voxel_net::install_voxel_follow(&mut world, desc());
    (world, registry)
}

/// The fixture field registered with the fixture description.
pub fn fixture_fields() -> euc_voxel_net::VoxelNetFields {
    let mut fields = euc_voxel_net::VoxelNetFields::new();
    fields.insert(&desc(), net_field(), chunks()).unwrap();
    fields
}

// VOX-08e's fuzz fixtures: the `server_rpc` target's voxel server and the
// `voxel_page_assembly` target's client.

/// The connection the `server_rpc` fuzz entry receives on.
pub const FUZZ_CONN: ConnectionId = ConnectionId(1);

/// The `server_rpc` fuzz target's voxel fixture (VOX-08e, G6): the tests' registry with the voxel
/// server installed, the fixture field added and every region synced for [`FUZZ_CONN`], so an
/// input reaches the validator, the drain and the resync handler.
pub fn voxel_server_replication() -> (World, Arc<ReplicationRegistry>) {
    let (mut world, registry) = world_with(&builder());
    euc_voxel_net::VoxelNetServer::install(
        &mut world,
        &registry,
        desc(),
        euc_voxel_net::VoxelNetParams::default(),
        64,
        60,
    )
    .unwrap();
    euc_voxel_net::VoxelNetServer::add_field(&mut world, net_field(), chunks()).unwrap();
    if let Some(server) = world.resource_mut::<euc_voxel_net::VoxelNetServer>() {
        server.force_synced(FUZZ_CONN, ID);
    }
    (world, registry)
}

/// The `server_rpc` target's voxel input: the replication receive (decode and the validator)
/// through `euc_replication::fuzz::server_rpc`, then, for a voxel RPC it accepted, the drain
/// and the resync handler on the same world. Reads the header the way the receive does: the
/// kind (8 bits), the tick (64), the id (16), then the payload.
pub fn voxel_server_rpc(
    registry: &ReplicationRegistry,
    world: &mut World,
    on_events: bool,
    message: &[u8],
) -> Result<(), (euc_replication::RpcRejectReason, bool)> {
    use euc_voxel_net::{server_arrivals, VoxelEditRequest, VoxelResync};
    euc_replication::fuzz::server_rpc(registry, world, on_events, message, 1)?;
    let mut r = euc_transport::BitReader::new(message);
    let (Ok(_), Ok(tick), Ok(id)) = (r.read_bits(8), r.read_bits(64), r.read_bits(16)) else {
        return Ok(());
    };
    let id = id as u16;
    if registry.rpc_id::<VoxelEditRequest>() == Some(id) {
        if let Ok(rpc) = VoxelEditRequest::decode(&mut r) {
            server_arrivals(world, tick, &[(FUZZ_CONN, rpc)], &[]);
        }
    } else if registry.rpc_id::<VoxelResync>() == Some(id)
        && let Ok(rpc) = VoxelResync::decode(&mut r)
    {
        server_arrivals(world, tick, &[], &[(FUZZ_CONN, rpc)]);
    }
    Ok(())
}

/// What a `voxel_page_assembly` input did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssemblyRun {
    pub ops: u32,
    /// Catch-ups the follow loaded whose region the harness checked against its reference.
    pub checked: u32,
    pub loaded: u64,
    pub refused: u64,
}

/// Reads an input's bytes, a byte at a time; past the end every read is 0.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn byte(&mut self) -> u8 {
        let Some((&b, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        b
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.byte(), self.byte()])
    }

    fn take(&mut self, n: usize) -> Vec<u8> {
        let n = n.min(self.0.len());
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head.to_vec()
    }
}

/// A region's edits from `chunks`, encoded as a catch-up encodes them.
pub fn region_catch_up(chunks: &VoxelChunks, rect: [u32; 4]) -> Vec<u8> {
    let region = chunks.region(rect).unwrap();
    euc_voxel_data::encode_chunk_edits(&region, &chunks.region_edits(&region)).unwrap()
}

/// The `voxel_page_assembly` fuzz target (VOX-08e, E11 and G6): a client following the fixture
/// field, fed a sequence of operations read from `bytes`, at most 256:
/// 0. a raw page (region, seq, page, pages and up to 63 bytes from the input);
/// 1. an edit on the harness's reference server: one pixel of a region, its batch sent or
///    dropped (a gap);
/// 2. a true catch-up of a region from the reference, its first `k` pages in order;
/// 3. a region's proxy despawned; 4. respawned as a new entity;
/// 5. a raw batch (region, seq, no edits); 6. a tick with nothing new;
/// 7. the descriptor despawned and respawned, which resets the field.
///
/// After every operation the follow holds at most one region's bound of assembly bytes and
/// [`euc_voxel_net::MAX_ASSEMBLY_BUFFER_BYTES`] of buffer, and whenever a true catch-up loads
/// and leaves its region `Synced` at the reference's seq, the region equals the reference's.
pub fn page_assembly(bytes: &[u8]) -> AssemblyRun {
    use euc_voxel_net::{
        follow_arrivals, follow_state, install_voxel_follow, NetEdits, NetPage, NetVoxelField,
        NetVoxelRegion, VoxelEditBatch, VoxelFollow, VoxelFollowState, VoxelFollowSystem,
        VoxelNetParams, VoxelRegionPage, MAX_ASSEMBLY_BUFFER_BYTES, MAX_PAGE_BYTES,
    };
    let (mut world, _) = world_with(&builder());
    let fields = fixture_fields();
    let geom = *fields.geometry(ID).unwrap();
    let params = VoxelNetParams::default();
    let descriptor = NetVoxelField {
        field: ID,
        width: geom.width,
        height: geom.height,
        chunk_size: geom.chunk_size as u16,
        region_chunks: geom.region_chunks,
        texels: geom.texels,
        max_edits_per_request: params.max_edits_per_request as u8,
        max_edit_area: params.max_edit_area,
        pixels_per_s: params.pixels_per_s,
        base_hash: fields.fold(ID).unwrap() as i64,
    };
    let count = geom.region_count();
    let hashes: Vec<i64> = (0..count)
        .map(|i| fields.region_hash(ID, geom.coord(i)).unwrap() as i64)
        .collect();
    let component = |i: usize, edited: bool| {
        let [rx, ry] = geom.coord(i);
        let [x, y, w, h] = geom.rect(rx, ry);
        NetVoxelRegion {
            field: ID,
            region_x: rx,
            region_y: ry,
            rect_x: x,
            rect_y: y,
            rect_w: w,
            rect_h: h,
            base_hash: hashes[i],
            edited,
        }
    };
    let bound = (0..count)
        .map(|i| {
            let [rx, ry] = geom.coord(i);
            fields
                .chunks(ID)
                .unwrap()
                .region(geom.rect(rx, ry))
                .unwrap()
                .max_encoded_len()
        })
        .max()
        .unwrap_or(0);
    world.insert_resource(fields);
    install_voxel_follow(&mut world, desc());
    let spawn = |world: &mut World, c: NetVoxelRegion| {
        let e = world.spawn();
        world.insert(e, c).unwrap();
        e
    };
    let mut field_proxy = world.spawn();
    world.insert(field_proxy, descriptor).unwrap();
    let mut proxies: Vec<Option<euc_ecs::Entity>> = (0..count)
        .map(|i| Some(spawn(&mut world, component(i, false))))
        .collect();
    let mut system = VoxelFollowSystem::new(&mut world);
    follow_arrivals(&mut system, &mut world, &[], &[]);

    let mut reference = chunks();
    let mut seqs = vec![0u32; count];
    let mut input = Input(bytes);
    let mut run = AssemblyRun::default();
    let stats = |w: &World| *w.resource::<VoxelFollow>().unwrap().stats();
    while !input.0.is_empty() && run.ops < 256 {
        run.ops += 1;
        let op = input.byte() % 8;
        let i = usize::from(input.byte()) % count;
        let [rx, ry] = geom.coord(i);
        let rect = geom.rect(rx, ry);
        let page = |seq, page, pages, bytes| VoxelRegionPage {
            field: ID,
            region_x: rx,
            region_y: ry,
            seq,
            page,
            pages,
            bytes: NetPage(bytes),
        };
        match op {
            0 => {
                let (seq, k, n, len) = (
                    u32::from(input.u16()),
                    u16::from(input.byte() % 4),
                    u16::from(input.byte() % 5),
                    usize::from(input.byte() % 64),
                );
                let p = page(seq, k, n, input.take(len));
                follow_arrivals(&mut system, &mut world, &[p], &[]);
            }
            1 => {
                let (dx, dy, h, send) = (input.byte(), input.byte(), input.byte(), input.byte());
                let e = VoxelEdit::set(
                    rect[0] + u32::from(dx) % rect[2],
                    rect[1] + u32::from(dy) % rect[3],
                    Some(u16::from(h % 30) + 1),
                );
                reference.apply(&e);
                seqs[i] += 1;
                if send & 1 == 0 {
                    let b = VoxelEditBatch {
                        field: ID,
                        region_x: rx,
                        region_y: ry,
                        seq: seqs[i],
                        edits: NetEdits(vec![e]),
                    };
                    follow_arrivals(&mut system, &mut world, &[], &[b]);
                }
            }
            2 => {
                let bytes = region_catch_up(&reference, rect);
                let chunks: Vec<&[u8]> = bytes.chunks(MAX_PAGE_BYTES).collect();
                let pages = chunks.len().max(1) as u16;
                let k = (usize::from(input.byte()) % (chunks.len() + 1)).max(1);
                let before = stats(&world).catchups_loaded;
                for (n, c) in chunks.iter().take(k).enumerate() {
                    let p = page(seqs[i], n as u16, pages, c.to_vec());
                    follow_arrivals(&mut system, &mut world, &[p], &[]);
                }
                let state = follow_state(&world, ID, [rx, ry]);
                if stats(&world).catchups_loaded > before
                    && state.ok() == Some(VoxelFollowState::Synced { seq: seqs[i] })
                {
                    let follow = world.resource::<euc_voxel_net::VoxelNetFields>().unwrap();
                    assert_eq!(
                        region_catch_up(follow.chunks(ID).unwrap(), rect),
                        bytes,
                        "a loaded catch-up is the reference's region"
                    );
                    run.checked += 1;
                }
            }
            3 => {
                if let Some(e) = proxies[i].take() {
                    let _ = world.despawn(e);
                }
                follow_arrivals(&mut system, &mut world, &[], &[]);
            }
            4 => {
                if let Some(e) = proxies[i].take() {
                    let _ = world.despawn(e);
                }
                let edited = input.byte() & 1 != 0;
                proxies[i] = Some(spawn(&mut world, component(i, edited)));
                follow_arrivals(&mut system, &mut world, &[], &[]);
            }
            5 => {
                let b = VoxelEditBatch {
                    field: ID,
                    region_x: rx,
                    region_y: ry,
                    seq: u32::from(input.u16()),
                    edits: NetEdits(Vec::new()),
                };
                follow_arrivals(&mut system, &mut world, &[], &[b]);
            }
            6 => follow_arrivals(&mut system, &mut world, &[], &[]),
            _ => {
                let _ = world.despawn(field_proxy);
                follow_arrivals(&mut system, &mut world, &[], &[]);
                field_proxy = world.spawn();
                world.insert(field_proxy, descriptor).unwrap();
                follow_arrivals(&mut system, &mut world, &[], &[]);
            }
        }
        let (assembly, buffer) = world.resource::<VoxelFollow>().unwrap().held_bytes();
        assert!(assembly <= bound, "assembly {assembly} over {bound}");
        assert!(buffer <= MAX_ASSEMBLY_BUFFER_BYTES, "buffer {buffer}");
    }
    let s = stats(&world);
    run.loaded = s.catchups_loaded;
    run.refused = s.pages_refused;
    run
}
