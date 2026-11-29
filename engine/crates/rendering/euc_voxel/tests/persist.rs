//! VOX-05: a voxel world placed in world partition's cells keeps its edits through the cells'
//! deltas (WPART-13) and a save of them, with nothing voxel-specific in `euc_world`. Each chunk
//! is owned by an authored entity whose component holds the chunk's `ChunkEdits`, cooked empty.
//! VOX-09: painted texels ride the same component, and a component cooked before `ChunkEdits`
//! had texels still loads. VOX-11: a save made at one chunk size is refused at another.

use euc_asset_db::AssetId;
use euc_ecs::{Component, EntityGuid, World, WorldDesc};
use euc_reflect::patch::{Patch, PatchOp, Path, PathSeg};
use euc_reflect::{FromReflect, Reflect, Value};
use euc_voxel::{
    ChunkCoord, ChunkEdits, EditOp, EditShape, HeightField, PixelImage, VoxelChunks, VoxelEdit,
    VoxelError,
};
use euc_world::{
    payload_kind_hash, Activation, CellDelta, CellDeltas, CellId, CellState, CellStreamer,
    GridDesc, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

/// The game's component: which chunk an entity owns, and that chunk's edits.
#[derive(Clone, Debug, Default, PartialEq, Reflect)]
struct VoxelChunkState {
    edits: ChunkEdits,
}

impl Component for VoxelChunkState {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const CHUNK: u32 = 16;

fn cell() -> CellId {
    CellId::new(0, 4, 4, 0).unwrap()
}

/// The authored ground: 48 by 32 pixels, six chunks.
fn base() -> HeightField {
    HeightField::from_fn(48, 32, |x, y| Some(((x / 5 + y / 3) % 4) as u16 + 1))
}

fn guid(chunk: ChunkCoord) -> u64 {
    0x7000 + u64::from(chunk.y) * 16 + u64::from(chunk.x)
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<VoxelChunkState>();
    world
}

/// The authored ground's colours.
fn base_colours() -> Vec<u8> {
    (0..32u32)
        .flat_map(|y| (0..48u32).flat_map(move |x| [x as u8 * 5, y as u8 * 7, 90, 255]))
        .collect()
}

/// The voxel chunks of the authored ground, holding its colours when `texels`.
fn base_chunks(texels: bool, size: u32) -> VoxelChunks {
    let chunks = VoxelChunks::new(base(), size).unwrap();
    if !texels {
        return chunks;
    }
    let colours = base_colours();
    chunks
        .with_texels(&PixelImage::new(48, 32, &colours).unwrap())
        .unwrap()
}

/// `value` without its `texels` and `chunk_size` fields, as a value cooked before VOX-09 is.
fn without_texels(value: Value) -> Value {
    without_texels_or_size(value, true)
}

/// `value` without its `chunk_size` fields (VOX-11), and without `texels` too when `texels`.
fn without_texels_or_size(value: Value, texels: bool) -> Value {
    match value {
        Value::Struct { name, fields } => Value::Struct {
            name,
            fields: fields
                .into_iter()
                .map(|(n, v)| (n, without_texels_or_size(v, texels)))
                .filter(|(n, _)| !(texels && n == "texels") && n != "chunk_size")
                .collect(),
        },
        other => other,
    }
}

/// The cooked cell: one entity per chunk of `size` pixels, each with empty edits for its chunk,
/// which record no chunk size; with `old`, the components are cooked without `texels` or
/// `chunk_size`, as before VOX-09.
fn rig_parts_cooked(old: bool, size: u32) -> (WorldManifest, ScriptedIo) {
    let chunks = VoxelChunks::new(base(), size).unwrap();
    let mut payload = EntityPayloadBuilder::new();
    for c in chunks.chunks() {
        let state = VoxelChunkState {
            edits: chunks.chunk_edits(c),
        };
        assert_eq!(state.edits.chunk, [c.x as i32, c.y as i32]);
        assert_eq!(state.edits.chunk_size, 0);
        let value = if old {
            without_texels(state.to_value())
        } else {
            state.to_value()
        };
        assert_eq!(VoxelChunkState::from_value(&value).unwrap(), state);
        payload.add_value(guid(c), VoxelChunkState::type_info().path, &value);
    }
    let bytes = payload.finish().unwrap();
    let asset = AssetId(0x5157_0001);
    let mut builder = ManifestBuilder::new(GridDesc::default());
    builder.add_payload(
        cell(),
        PayloadRecord {
            kind: ENTITIES,
            layer: None,
            asset,
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        },
    );
    let mut io = ScriptedIo::new(2);
    io.insert(asset, 0, bytes);
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

/// A game's world: the partition, the ECS and, while the cell is live, the voxel chunks.
struct Game {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
    voxels: Option<VoxelChunks>,
    /// The chunks hold the ground's colours (VOX-09).
    texels: bool,
    /// `voxel.chunk_size` in this build of the game.
    size: u32,
}

impl Game {
    fn new(deltas: Option<CellDeltas>) -> Self {
        Self::with(deltas, false, false)
    }

    /// A game whose chunks hold texels, on a cell cooked before or after VOX-09.
    fn with(deltas: Option<CellDeltas>, texels: bool, old_cook: bool) -> Self {
        Self::sized(deltas, texels, old_cook, CHUNK)
    }

    /// A game built with `size`-pixel chunks, its cell cooked at that size.
    fn sized(deltas: Option<CellDeltas>, texels: bool, old_cook: bool, size: u32) -> Self {
        let (manifest, io) = rig_parts_cooked(old_cook, size);
        let mut activation = Activation::new(PartitionRole::Client);
        activation.enable_persistence().unwrap();
        if let Some(deltas) = deltas {
            activation.load_deltas(deltas).unwrap();
        }
        Self {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: new_world(),
            tick: 0,
            voxels: None,
            texels,
            size,
        }
    }

    fn settle(&mut self) {
        for _ in 0..200 {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
            if matches!(
                self.streamer.state(cell()),
                CellState::Active | CellState::Unloaded
            ) {
                return;
            }
        }
        panic!("the cell never settled");
    }

    /// Loads the cell, then builds the voxel chunks from the base and each chunk entity's edits.
    fn load(&mut self) {
        self.try_load().unwrap();
    }

    /// [`Self::load`], handing back the first chunk's refusal.
    fn try_load(&mut self) -> Result<(), VoxelError> {
        self.streamer.set_wanted(cell(), true, None);
        self.settle();
        assert_eq!(self.streamer.state(cell()), CellState::Active);
        let mut voxels = base_chunks(self.texels, self.size);
        for c in voxels.chunks().collect::<Vec<_>>() {
            let entity = self.world.guid_entity(EntityGuid(guid(c))).unwrap();
            let state = self.world.get::<VoxelChunkState>(entity).unwrap();
            assert_eq!(state.edits.chunk, [c.x as i32, c.y as i32]);
            voxels.load_chunk_edits(&state.edits)?;
        }
        self.voxels = Some(voxels);
        Ok(())
    }

    /// Edits the live voxels and copies each edited chunk's edits into its entity.
    fn edit(&mut self, edits: &[VoxelEdit]) {
        let voxels = self.voxels.as_mut().unwrap();
        voxels.apply_all(edits);
        for c in voxels.chunks().collect::<Vec<_>>() {
            let entity = self.world.guid_entity(EntityGuid(guid(c))).unwrap();
            let now = voxels.chunk_edits(c);
            let state = self.world.get_mut::<VoxelChunkState>(entity).unwrap();
            if state.edits != now {
                state.edits = now;
            }
        }
    }

    fn unload(&mut self) {
        self.voxels = None;
        self.streamer.set_wanted(cell(), false, None);
        self.settle();
        assert_eq!(self.streamer.state(cell()), CellState::Unloaded);
        assert_eq!(self.world.alive_count(), 0);
    }

    fn field(&self) -> &HeightField {
        self.voxels.as_ref().unwrap().field()
    }
}

fn digging() -> Vec<VoxelEdit> {
    vec![
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [16, 16],
                radius: 4,
            },
            op: EditOp::Set(None),
        },
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [30, 2, 10, 3],
            },
            op: EditOp::Raise(6),
        },
        VoxelEdit::set(47, 31, Some(20)),
    ]
}

fn edited_field() -> HeightField {
    let mut field = base();
    for edit in digging() {
        edit.apply(&mut field);
    }
    field
}

#[test]
fn voxel_edits_survive_cell_unload_and_reload() {
    let mut game = Game::new(None);
    game.load();
    game.edit(&digging());
    assert_eq!(game.field(), &edited_field());
    game.unload();

    // The delta holds a patch for each edited chunk's entity, and nothing else.
    let deltas = game.activation.capture_deltas(&game.world);
    let delta = deltas.get(cell()).unwrap();
    assert!(delta.removed.is_empty() && delta.added.is_empty());
    let changed: Vec<u64> = delta.changed.keys().map(|g| g.0).collect();
    // The disc reaches into four chunks, the raise into two, the corner into one.
    let mut expect: Vec<u64> = [(0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (2, 1)]
        .map(|(x, y)| guid(ChunkCoord::new(x, y)))
        .to_vec();
    expect.sort_unstable();
    assert_eq!(changed, expect);

    game.load();
    assert_eq!(game.field(), &edited_field());
    // Cycling again changes nothing.
    game.unload();
    assert_eq!(game.activation.capture_deltas(&game.world), deltas);
    game.load();
    assert_eq!(game.field(), &edited_field());

    // Putting the ground back as it was empties the delta.
    let restore: Vec<VoxelEdit> = (0..32)
        .flat_map(|y| (0..48).map(move |x| (x, y)))
        .map(|(x, y)| VoxelEdit::set(x, y, base().get(i64::from(x), i64::from(y))))
        .collect();
    game.edit(&restore);
    game.unload();
    assert!(game.activation.capture_deltas(&game.world).is_empty());
}

#[test]
fn voxel_edits_survive_a_save_into_a_fresh_world() {
    let mut game = Game::new(None);
    game.load();
    game.edit(&digging());
    // A save taken while the cell is live: each cell's delta as bytes, as GAME-45 writes them.
    let saved: Vec<(CellId, Vec<u8>)> = game
        .activation
        .capture_deltas(&game.world)
        .iter()
        .map(|(c, d)| (c, d.encode().unwrap()))
        .collect();
    assert_eq!(saved.len(), 1);

    let mut deltas = CellDeltas::new();
    for (c, bytes) in &saved {
        deltas.set(*c, CellDelta::decode(bytes).unwrap());
    }
    let mut fresh = Game::new(Some(deltas));
    fresh.load();
    assert_eq!(fresh.field(), &edited_field());
    let voxels = fresh.voxels.as_ref().unwrap();
    let original = game.voxels.as_ref().unwrap();
    for c in voxels.chunks() {
        assert_eq!(voxels.chunk_edits(c), original.chunk_edits(c));
        assert_eq!(voxels.chunk_bytes(c), original.chunk_bytes(c));
    }
}

#[test]
fn an_unedited_voxel_cell_leaves_no_delta() {
    let mut game = Game::new(None);
    game.load();
    assert_eq!(game.field(), &base());
    game.edit(&[]);
    game.unload();
    assert!(game.activation.capture_deltas(&game.world).is_empty());
}

fn scorching() -> Vec<VoxelEdit> {
    vec![
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [20, 12],
                radius: 5,
            },
            op: EditOp::Blend([20, 16, 12, 160]),
        },
        VoxelEdit::paint(47, 0, [255, 0, 0, 255]),
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [2, 20, 4, 4],
            },
            op: EditOp::Raise(3),
        },
    ]
}

fn scorched() -> VoxelChunks {
    let mut chunks = base_chunks(true, CHUNK);
    chunks.apply_all(&scorching());
    chunks
}

#[test]
fn painted_texels_survive_cell_unload_and_reload() {
    let mut game = Game::with(None, true, false);
    game.load();
    game.edit(&scorching());
    let want = scorched();
    let texels = |g: &Game| g.voxels.as_ref().unwrap().texels().unwrap().rgba.to_vec();
    assert_eq!(texels(&game), want.texels().unwrap().rgba);
    game.unload();

    // The delta holds a patch for each chunk whose texels or heights changed, and nothing else.
    let deltas = game.activation.capture_deltas(&game.world);
    let delta = deltas.get(cell()).unwrap();
    let changed: Vec<u64> = delta.changed.keys().map(|g| g.0).collect();
    let mut expect: Vec<u64> = want.edited_chunks().map(guid).collect();
    expect.sort_unstable();
    assert_eq!(changed, expect);

    game.load();
    assert_eq!(texels(&game), want.texels().unwrap().rgba);
    assert_eq!(game.field(), want.field());

    // A save into a fresh world brings the paint back too.
    let saved: Vec<(CellId, Vec<u8>)> = game
        .activation
        .capture_deltas(&game.world)
        .iter()
        .map(|(c, d)| (c, d.encode().unwrap()))
        .collect();
    let mut deltas = CellDeltas::new();
    for (c, bytes) in &saved {
        deltas.set(*c, CellDelta::decode(bytes).unwrap());
    }
    let mut fresh = Game::with(Some(deltas), true, false);
    fresh.load();
    assert_eq!(texels(&fresh), want.texels().unwrap().rgba);
    for c in want.chunks() {
        assert_eq!(
            fresh.voxels.as_ref().unwrap().chunk_edits(c),
            want.chunk_edits(c)
        );
    }

    // Painting the ground back as it was empties the delta.
    let colours = base_colours();
    let mut restore: Vec<VoxelEdit> = (0..32u32)
        .flat_map(|y| (0..48u32).map(move |x| (x, y)))
        .map(|(x, y)| {
            let i = (y as usize * 48 + x as usize) * 4;
            VoxelEdit::paint(x, y, colours[i..i + 4].try_into().unwrap())
        })
        .collect();
    restore.extend(
        (0..32)
            .flat_map(|y| (0..48).map(move |x| (x, y)))
            .map(|(x, y)| VoxelEdit::set(x, y, base().get(i64::from(x), i64::from(y)))),
    );
    game.edit(&restore);
    game.unload();
    assert!(game.activation.capture_deltas(&game.world).is_empty());
}

#[test]
fn chunk_edits_cooked_before_texels_still_load() {
    // The cell was cooked before ChunkEdits had texels: its components have no such field.
    let mut game = Game::with(None, true, true);
    game.load();
    assert_eq!(game.field(), &base());
    game.edit(&scorching());
    game.unload();
    let deltas = game.activation.capture_deltas(&game.world);
    assert!(!deltas.is_empty());
    game.load();
    let want = scorched();
    let voxels = game.voxels.as_ref().unwrap();
    assert_eq!(voxels.texels().unwrap().rgba, want.texels().unwrap().rgba);
    assert_eq!(voxels.field(), want.field());
    // An old cell left unedited leaves no delta.
    let mut quiet = Game::with(None, true, true);
    quiet.load();
    quiet.edit(&[]);
    quiet.unload();
    assert!(quiet.activation.capture_deltas(&quiet.world).is_empty());
}

/// The cell deltas a live game would save, as GAME-45 writes and reads them.
fn save(game: &Game) -> CellDeltas {
    let mut deltas = CellDeltas::new();
    for (c, d) in game.activation.capture_deltas(&game.world).iter() {
        deltas.set(c, CellDelta::decode(&d.encode().unwrap()).unwrap());
    }
    deltas
}

#[test]
fn a_save_made_at_one_chunk_size_is_refused_at_another() {
    // VOX-11: the game shipped 16-pixel chunks, then changed `voxel.chunk_size` and recooked.
    let mut game = Game::new(None);
    game.load();
    game.edit(&digging());
    let saved = save(&game);
    // Every edited chunk's patch carries the size it was taken at, since the cook records none.
    let delta = saved.get(cell()).unwrap();
    for patch in delta.changed.values() {
        assert!(format!("{patch:?}").contains("chunk_size"), "{patch:?}");
    }

    for size in [8, 32] {
        let mut later = Game::sized(Some(saved.clone()), false, false, size);
        match later.try_load() {
            Err(VoxelError::ChunkSize {
                saved,
                current,
                recorded,
                ..
            }) => {
                assert_eq!((saved, current, recorded), (CHUNK, size, true));
            }
            other => panic!("a save at {CHUNK} loaded at {size}: {other:?}"),
        }
    }
    // The same size still loads it, onto the same pixels.
    let mut same = Game::sized(Some(saved), false, false, CHUNK);
    same.load();
    assert_eq!(same.field(), &edited_field());
}

#[test]
fn a_save_from_before_chunk_sizes_were_recorded_loads_only_at_the_default() {
    // A save written before VOX-11: its components have no `chunk_size`. Its edits were taken
    // at the default size then, 32.
    let unrecorded = euc_voxel::UNRECORDED_CHUNK_SIZE;
    let mut game = Game::sized(None, false, true, unrecorded);
    game.load();
    game.edit(&digging());
    let saved = save(&game);
    let mut deltas = CellDeltas::new();
    for (c, d) in saved.iter() {
        let mut d = d.clone();
        for patches in d.changed.values_mut() {
            strip_chunk_size(patches);
        }
        deltas.set(c, d);
    }
    // At the default it loads as before.
    let mut same = Game::sized(Some(deltas.clone()), false, true, unrecorded);
    same.load();
    assert_eq!(same.field(), &edited_field());
    // At another size it is refused: it cannot be told from a save made at that size.
    let mut later = Game::sized(Some(deltas), false, true, CHUNK);
    match later.try_load() {
        Err(
            err @ VoxelError::ChunkSize {
                saved,
                current,
                recorded: false,
                ..
            },
        ) => {
            assert_eq!((saved, current), (unrecorded, CHUNK));
            assert!(err.to_string().contains("not recorded"), "{err}");
        }
        other => panic!("an unrecorded save loaded at {CHUNK}: {other:?}"),
    }
}

/// Takes `chunk_size` out of a saved component's patch, as a save written before VOX-11 has it.
fn strip_chunk_size(patches: &mut std::collections::BTreeMap<String, Patch>) {
    let names_size = |path: &Path| {
        path.segments()
            .last()
            .is_some_and(|s| *s == PathSeg::Field("chunk_size".into()))
    };
    for patch in patches.values_mut() {
        patch.ops.retain_mut(|op| match op {
            PatchOp::Set { path, value } | PatchOp::Replace { path, value } => {
                *value = without_texels_or_size(value.clone(), false);
                !names_size(path)
            }
            _ => true,
        });
    }
}
