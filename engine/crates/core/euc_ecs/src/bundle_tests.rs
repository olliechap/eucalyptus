//! ECS-41: a bundle insert leaves the world the single inserts leave, down to the rows, ticks,
//! tables and hook calls, and gets there in one archetype move.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::*;

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether [`put`] inserts one by one or as a bundle.
    static ONE_BY_ONE: Cell<bool> = const { Cell::new(false) };
}

fn one_by_one() -> bool {
    ONE_BY_ONE.with(Cell::get)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Num(u32);
impl Component for Num {}

#[derive(Clone, Debug, PartialEq)]
struct Name(String);
impl Component for Name {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Unit;
impl Component for Unit {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fixed(u64);
impl Component for Fixed {
    const MUTABLE: bool = false;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sparse(u16);
impl Component for Sparse {}

/// Its hooks log what they see, and `on_insert` queues what its value says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Loud(u32);
impl Component for Loud {
    const HOOKED: bool = true;
    fn on_add(ctx: HookContext<'_>) {
        seen("add", &ctx);
    }
    fn on_insert(mut ctx: HookContext<'_>) {
        seen("insert", &ctx);
        let e = ctx.entity;
        match ctx.world.get::<Loud>(e).unwrap().0 % 8 {
            0 => ctx.commands.despawn(e),
            1 => ctx.commands.remove::<Num>(e),
            2 => ctx.commands.insert(e, Quiet(1)),
            3 if one_by_one() => {
                ctx.commands.insert(e, Num(77));
                ctx.commands.insert(e, Quiet(2));
                ctx.commands.insert(e, Name("hook".into()));
            }
            3 => {
                let bundle = (Num(77), Quiet(2), Name("hook".into()));
                ctx.commands.insert_bundle(e, bundle);
            }
            _ => {}
        }
    }
    fn on_replace(ctx: HookContext<'_>) {
        seen("replace", &ctx);
    }
    fn on_remove(ctx: HookContext<'_>) {
        seen("remove", &ctx);
    }
}

/// A second hooked type, stored by [`Loud`]'s commands and by bundles.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Quiet(u32);
impl Component for Quiet {
    const HOOKED: bool = true;
    fn on_insert(ctx: HookContext<'_>) {
        seen("quiet", &ctx);
    }
}

struct Holds;
impl RelationKind for Holds {
    const NAME: &'static str = "test::Holds";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

/// Everything a hook can tell about its entity.
fn seen(hook: &str, ctx: &HookContext<'_>) {
    let line = format!("{hook} {:?} {}", ctx.entity, values(ctx.world, ctx.entity));
    LOG.with(|log| log.borrow_mut().push(line));
}

fn values(world: &World, e: Entity) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        world.get::<Num>(e),
        world.get::<Name>(e),
        world.get::<Unit>(e),
        world.get::<Fixed>(e),
        world.get::<Sparse>(e),
        world.get::<Loud>(e),
        world.get::<Quiet>(e),
        world.get::<ChildOf>(e),
        world.get::<Children>(e),
        world.get::<EntityGuid>(e),
        world.target::<Holds>(e),
    )
}

/// The whole world: tables in order with their rows and ticks, edges, sparse sets, slots, the
/// guid index, the hook table and every value.
fn dump(world: &World) -> String {
    let load = |ticks: &[AtomicU32]| -> Vec<u32> {
        ticks.iter().map(|t| t.load(Ordering::Relaxed)).collect()
    };
    let mut out = String::new();
    for table in world.archetype_tables() {
        let (entities, slots) = table.parts();
        out += &format!("table {:?} {entities:?}\n", table.signature);
        for slot in slots {
            out += &format!("  {:?} {:?}\n", load(&slot.changed), slot.added);
        }
    }
    for (ty, set) in &world.sparse {
        let (sparse, _, changed, added) = set.parts();
        out += &format!("sparse {ty:?} {sparse:?} {:?} {added:?}\n", load(changed));
    }
    let hooked: Vec<TypeId> = world.hooks.iter().map(|(ty, _)| *ty).collect();
    out += &format!(
        "edges {:?} free {:?} alive {:?} guids {:?} hooks {hooked:?}\n",
        world.edges, world.free, world.alive, world.guids
    );
    for entity in world.entities() {
        out += &format!("{entity:?} {}\n", values(world, entity));
    }
    out
}

struct Seeded(u64);
impl Seeded {
    fn below(&mut self, limit: u32) -> u32 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % u64::from(limit)) as u32
    }
}

/// Inserts the values as a bundle or, for the reference run, one by one: at once, stopping at
/// the first refusal, or through commands.
macro_rules! put {
    ($world:expr, $entity:expr, $deferred:expr, ($($value:expr),+)) => {{
        let (world, entity): (&mut World, Entity) = ($world, $entity);
        if $deferred {
            let mut buffer = CommandBuffer::new();
            let mut commands = Commands::over(&mut buffer);
            if one_by_one() {
                $(commands.insert(entity, $value);)+
            } else {
                commands.insert_bundle(entity, ($($value,)+));
            }
            buffer.apply(world);
            Ok(())
        } else if one_by_one() {
            (|| {
                $(world.insert(entity, $value)?;)+
                Ok(())
            })()
        } else {
            world.insert_bundle(entity, ($($value,)+))
        }
    }};
}

/// One seeded run; a trace of every step's result, hook calls and world.
fn drive(seed: u64, single: bool) -> Vec<String> {
    ONE_BY_ONE.with(|mode| mode.set(single));
    LOG.with(|log| log.borrow_mut().clear());
    let mut rng = Seeded(seed);
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Sparse>("Sparse", true);
    for id in [
        world.register_component::<Num>("Num", false),
        world.register_component::<Loud>("Loud", false),
    ] {
        world.track_removals(id);
    }
    let mut made: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
    let mut trace = Vec::new();
    for step in 0..60u32 {
        if rng.below(4) == 0 {
            world.advance_change_tick();
        }
        if rng.below(3) == 0 {
            // Half of them come alive only at the insert's own flush.
            let entity = if rng.below(2) == 0 {
                world.spawn()
            } else {
                world.reserve_entity()
            };
            made.push(entity);
        }
        // Dead entities stay in the list, so some inserts and targets are refused.
        let e = made[rng.below(made.len() as u32) as usize];
        let other = made[rng.below(made.len() as u32) as usize];
        let n = rng.below(1000);
        let deferred = rng.below(3) == 0;
        let w = &mut world;
        let name = || Name(format!("n{n}"));
        let guid = EntityGuid(u64::from(1 + n % 12));
        let shape = rng.below(16);
        let outcome: Result<(), EcsError> = match shape {
            0 => put!(w, e, deferred, (Num(n))),
            1 => put!(w, e, deferred, (Num(n), name())),
            2 => put!(w, e, deferred, (name(), Unit, Num(n), Fixed(3))),
            3 => put!(w, e, deferred, (Num(n), Sparse(4), name(), Unit)),
            4 => put!(w, e, deferred, (Num(n), Loud(n), name())),
            5 => put!(w, e, deferred, (Loud(n), Num(n), name(), Quiet(n), Unit)),
            6 => put!(w, e, deferred, (name(), ChildOf(other), Num(n), Loud(n))),
            7 => put!(
                w,
                e,
                deferred,
                (Num(n), Relation::<Holds>::new(other), Unit)
            ),
            8 => put!(w, e, deferred, (Unit, guid, Num(n), name())),
            9 => put!(
                w,
                e,
                deferred,
                (Num(n), name(), Num(n + 1), Unit, Num(n + 2))
            ),
            10 => put!(w, e, deferred, (Num(n), Children(vec![other]), name())),
            11 => put!(
                w,
                e,
                deferred,
                (Sparse(1), Fixed(9), Quiet(5), Loud(n), Loud(n + 1))
            ),
            12 => w.remove::<Num>(e),
            13 => w.remove::<Name>(e),
            14 => w.remove::<ChildOf>(e),
            _ => w.despawn(e),
        };
        let removed = world.removals_since(0).map(|all| all.collect::<Vec<_>>());
        let log = LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        trace.push(format!(
            "step {step} shape {shape}: {outcome:?}\n{log:#?}\n{removed:?}\n{}",
            dump(&world)
        ));
    }
    trace
}

#[test]
fn a_bundle_leaves_the_world_single_inserts_leave() {
    let mut refused = 0;
    let mut hooks = 0;
    for seed in 0..400 {
        let single = drive(seed, true);
        let bundled = drive(seed, false);
        for (single, bundled) in single.iter().zip(&bundled) {
            assert!(
                single == bundled,
                "seed {seed}\none by one: {single}\nbundle: {bundled}"
            );
            refused += usize::from(single.contains("Err("));
            hooks += usize::from(single.contains("replace Entity"));
        }
    }
    assert!(refused > 100 && hooks > 100, "{refused} {hooks}");
}

/// The tables passed over never hold a row: a single insert leaves each a spare chunk.
#[test]
fn a_bundle_is_stored_in_one_move() {
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert_bundle(entity, (Num(1), Name("a".into()), Fixed(2), Unit))
        .unwrap();
    let at = world.locate(entity).unwrap().0;
    for (index, table) in world.archetype_tables().iter().enumerate() {
        let chunks = table.chunk_addrs().len();
        assert_eq!(chunks, if index == at { 4 } else { 0 }, "table {index}");
    }

    // Its neighbours keep their values as rows move out from under them, and what the row
    // held already moves with it.
    let others: Vec<Entity> = (0..3).map(|_| world.spawn()).collect();
    for (n, other) in (10..).zip(&others) {
        world.insert(*other, Num(n)).unwrap();
    }
    world
        .insert_bundle(others[0], (Unit, Fixed(5), Name("b".into())))
        .unwrap();
    assert_eq!(world.get::<Num>(others[0]), Some(&Num(10)));
    assert_eq!(world.get::<Num>(others[1]), Some(&Num(11)));
    assert_eq!(world.get::<Num>(others[2]), Some(&Num(12)));
    assert_eq!(world.get::<Name>(others[0]), Some(&Name("b".into())));
    assert_eq!(world.get::<Name>(entity), Some(&Name("a".into())));
}

/// Records its drop, and panics in it when armed.
struct Fuse(u32, bool, Arc<Mutex<Vec<u32>>>);
impl Component for Fuse {}
impl Drop for Fuse {
    fn drop(&mut self) {
        self.2.lock().unwrap().push(self.0);
        assert!(!self.1, "fuse");
    }
}

#[test]
fn every_value_drops_once_and_a_panicking_drop_leaves_rows_whole() {
    let drops = Arc::new(Mutex::new(Vec::new()));
    let fuse = |n, armed| Fuse(n, armed, Arc::clone(&drops));
    let mut world = World::new(WorldDesc::default());
    let entities: Vec<Entity> = (0..3).map(|_| world.spawn()).collect();
    for (n, entity) in (0..).zip(&entities) {
        world
            .insert_bundle(*entity, (Num(n), fuse(n, n == 1)))
            .unwrap();
    }
    assert!(drops.lock().unwrap().is_empty(), "a store drops nothing");

    // The old value of entity 1 panics as the bundle replaces it and adds a type.
    let replaced = catch_unwind(AssertUnwindSafe(|| {
        world.insert_bundle(entities[1], (fuse(11, false), Name("new".into())))
    }));
    assert!(replaced.is_err());
    assert_eq!(*drops.lock().unwrap(), [1]);
    assert_eq!(world.get::<Fuse>(entities[1]).unwrap().0, 11);
    assert_eq!(world.get::<Name>(entities[1]), Some(&Name("new".into())));
    for (n, entity) in (0..).zip(&entities) {
        assert_eq!(world.get::<Num>(*entity), Some(&Num(n)));
    }

    // A refusal drops the values after it, unstored.
    let bad = (Num(5), ChildOf(entities[0]), fuse(20, false));
    assert!(world.insert_bundle(entities[0], bad).is_err());
    assert_eq!(world.get::<Num>(entities[0]), Some(&Num(5)));
    assert_eq!(*drops.lock().unwrap(), [1, 20]);
    drop(world);
    let mut all = drops.lock().unwrap().clone();
    all.sort_unstable();
    assert_eq!(all, [0, 1, 2, 11, 20]);
}

/// As ECS-45's `a_restore_forgets_moves_into_the_tables_it_drops`, for a bundle's plan.
#[test]
fn a_restore_forgets_plans_into_the_tables_it_drops() {
    let mut world = World::new(WorldDesc::default());
    world.register_component::<Num>("Num", false);
    world.register_component::<Unit>("Unit", false);
    world.register_component::<Name>("Name", false);
    let set = WorldRollbackSet::builder()
        .with::<Num>()
        .with::<Unit>()
        .with::<Name>()
        .bind(&world)
        .unwrap();
    let entity = world.spawn();
    let snap = world.capture_world(&set).unwrap();
    world.insert_bundle(entity, (Num(1), Unit)).unwrap();
    world.restore_world(&snap).unwrap();
    assert_eq!(world.archetype_count(), 1);
    // Other tables take the dropped ones' indices.
    world.insert(entity, Name("x".into())).unwrap();
    world.insert(entity, Unit).unwrap();
    world.remove::<Unit>(entity).unwrap();
    world.remove::<Name>(entity).unwrap();
    world.insert_bundle(entity, (Num(2), Unit)).unwrap();
    assert_eq!(world.get::<Num>(entity), Some(&Num(2)));
    assert_eq!(world.get::<Unit>(entity), Some(&Unit));
    assert_eq!(world.get::<Name>(entity), None);
}

/// A bundle queued at the sync point: the ids, values and tables `spawn_with` gives, in both
/// executors, and a refused component leaves the others stored.
#[test]
fn a_spawned_bundle_matches_spawn_with() {
    fn bundles(mut commands: SpawnCommands) {
        let mut parent = None;
        for n in 0..5 {
            let made = commands.spawn_bundle((Num(n), Loud(4), Name(format!("{n}"))));
            if let Some(parent) = parent {
                commands.insert_bundle(made, (ChildOf(parent), Unit));
            }
            parent = Some(made);
        }
        let own = commands.spawn();
        commands.insert_bundle(own, (Num(9), ChildOf(own), Unit));
    }
    fn singles(mut commands: SpawnCommands) {
        let mut parent = None;
        for n in 0..5 {
            let made = commands.spawn_with(move |world, entity| {
                world.insert(entity, Num(n)).unwrap();
                world.insert(entity, Loud(4)).unwrap();
                world.insert(entity, Name(format!("{n}"))).unwrap();
            });
            if let Some(parent) = parent {
                commands.insert(made, ChildOf(parent));
                commands.insert(made, Unit);
            }
            parent = Some(made);
        }
        let own = commands.spawn();
        commands.insert(own, Num(9));
        commands.insert(own, ChildOf(own));
        commands.insert(own, Unit);
    }
    let run = |bundled: bool, mode| {
        LOG.with(|log| log.borrow_mut().clear());
        let mut world = World::new(WorldDesc::default());
        world.set_executor(mode);
        if bundled {
            world.add_fn_system(bundles).unwrap();
        } else {
            world.add_fn_system(singles).unwrap();
        }
        world.run_schedule();
        assert_eq!(world.query::<&Unit>().iter(&world).count(), 5);
        let log = LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        (log, dump(&world))
    };
    for mode in [ExecutorMode::Deterministic, ExecutorMode::Parallel] {
        assert_eq!(run(true, mode), run(false, mode));
    }
}
