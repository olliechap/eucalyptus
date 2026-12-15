//! Public component hooks (ECS-17): order across insert, replace, remove and despawn cascades,
//! deferred commands, restores, and the same world from both executors.

use std::cell::RefCell;
use std::sync::Arc;

use euc_ecs::{
    ChildOf, Children, Commands, Component, EntityGuid, ExecutorMode, HookContext, Query, Res,
    ResMut, Resource, SpawnCommands, World, WorldDesc,
};
use euc_kernel::JobSystem;
use serde::{Deserialize, Serialize};

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(line: String) {
    LOG.with(|log| log.borrow_mut().push(line));
}

fn take_log() -> Vec<String> {
    LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
}

/// Logs every hook with the entity's index and the value stored when the hook runs.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tracked(u32);
impl Component for Tracked {
    const HOOKED: bool = true;
    fn on_add(ctx: HookContext<'_>) {
        log(format!("add {} {:?}", ctx.entity.index(), stored(&ctx)));
    }
    fn on_insert(ctx: HookContext<'_>) {
        log(format!("insert {} {:?}", ctx.entity.index(), stored(&ctx)));
    }
    fn on_replace(ctx: HookContext<'_>) {
        log(format!("replace {} {:?}", ctx.entity.index(), stored(&ctx)));
    }
    fn on_remove(ctx: HookContext<'_>) {
        // A game hook runs before the engine's: the hierarchy and the guid index are intact.
        let parent = ctx.world.get::<ChildOf>(ctx.entity).map(|p| p.0.index());
        let linked = parent.is_some_and(|_| {
            let parent = ctx.world.get::<ChildOf>(ctx.entity).unwrap().0;
            ctx.world
                .get::<Children>(parent)
                .is_some_and(|kids| kids.0.contains(&ctx.entity))
        });
        let guid = ctx
            .world
            .get::<EntityGuid>(ctx.entity)
            .map(|guid| ctx.world.guid_entity(*guid) == Some(ctx.entity));
        log(format!(
            "remove {} {:?} parent {parent:?} linked {linked} guid {guid:?}",
            ctx.entity.index(),
            stored(&ctx)
        ));
    }
}

fn stored(ctx: &HookContext<'_>) -> Option<u32> {
    ctx.world.get::<Tracked>(ctx.entity).map(|t| t.0)
}

/// Same hooks would run if `HOOKED` were set; it is not, so none do.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Silent(u32);
impl Component for Silent {
    fn on_add(_: HookContext<'_>) {
        log("silent".into());
    }
}

/// Two hooked types whose names order them `Alpha` before `Beta`.
#[derive(Clone, Copy)]
struct Alpha;
impl Component for Alpha {
    const HOOKED: bool = true;
    fn on_remove(ctx: HookContext<'_>) {
        log(format!("alpha {}", ctx.entity.index()));
    }
}

#[derive(Clone, Copy)]
struct Beta;
impl Component for Beta {
    const HOOKED: bool = true;
    fn on_remove(ctx: HookContext<'_>) {
        log(format!("beta {}", ctx.entity.index()));
    }
}

#[test]
fn hook_order_across_insert_replace_and_remove() {
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    take_log();
    world.insert(e, Tracked(1)).unwrap();
    assert_eq!(take_log(), ["add 0 Some(1)", "insert 0 Some(1)"]);
    world.insert(e, Tracked(2)).unwrap();
    assert_eq!(
        take_log(),
        ["replace 0 Some(1)", "insert 0 Some(2)"],
        "a replace sees the old value, then the new one; no on_add"
    );
    world.remove::<Tracked>(e).unwrap();
    assert_eq!(
        take_log(),
        [
            "replace 0 Some(2)",
            "remove 0 Some(2) parent None linked false guid None"
        ],
        "both while the value is still stored"
    );
    world.remove::<Tracked>(e).unwrap();
    assert!(take_log().is_empty(), "removing nothing runs nothing");
}

#[test]
fn in_place_writes_and_unhooked_types_run_no_hooks() {
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    world.insert(e, Silent(1)).unwrap();
    world.remove::<Silent>(e).unwrap();
    world.insert(e, Tracked(1)).unwrap();
    take_log();
    world.get_mut::<Tracked>(e).unwrap().0 = 5;
    let mut query = world.query::<&mut Tracked>();
    for tracked in query.iter_mut(&mut world) {
        tracked.0 += 1;
    }
    assert!(take_log().is_empty());
    assert_eq!(world.get::<Tracked>(e), Some(&Tracked(6)));
}

#[test]
fn despawn_cascade_runs_game_hooks_first_parent_first() {
    let mut world = World::new(WorldDesc::default());
    let root = world.spawn();
    let child = world.spawn();
    let grandchild = world.spawn();
    world.insert(child, ChildOf(root)).unwrap();
    world.insert(grandchild, ChildOf(child)).unwrap();
    world.assign_guid(child, EntityGuid(7)).unwrap();
    for (n, e) in [root, child, grandchild].into_iter().enumerate() {
        world.insert(e, Tracked(n as u32)).unwrap();
    }
    take_log();
    // The child's hooks see its parent still linking it and its guid indexed; in the cascade
    // the grandchild's parent is already dead, as the engine's own hooks see it.
    world.despawn(child).unwrap();
    assert_eq!(
        take_log(),
        [
            "replace 1 Some(1)",
            "remove 1 Some(1) parent Some(0) linked true guid Some(true)",
            "replace 2 Some(2)",
            "remove 2 Some(2) parent Some(1) linked false guid None",
        ]
    );
    assert_eq!(
        world.get::<Children>(root),
        None,
        "unlinked after the game hooks"
    );
    world.despawn(root).unwrap();
    assert_eq!(
        take_log(),
        [
            "replace 0 Some(0)",
            "remove 0 Some(0) parent None linked false guid None"
        ]
    );
    assert_eq!(world.alive_count(), 0);
    assert_eq!(world.guid_entity(EntityGuid(7)), None);
}

#[test]
fn despawn_runs_public_types_in_name_order() {
    for beta_first in [true, false] {
        let mut world = World::new(WorldDesc::default());
        let e = world.spawn();
        if beta_first {
            world.insert(e, Beta).unwrap();
            world.insert(e, Alpha).unwrap();
        } else {
            world.insert(e, Alpha).unwrap();
            world.insert(e, Beta).unwrap();
        }
        take_log();
        world.despawn(e).unwrap();
        assert_eq!(
            take_log(),
            ["alpha 0", "beta 0"],
            "beta first: {beta_first}"
        );
    }
}

/// On add, gives the entity a `Shadow` and spawns an `Echo` naming it, through commands.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Source(u32);
impl Component for Source {
    const HOOKED: bool = true;
    fn on_add(mut ctx: HookContext<'_>) {
        // Not applied yet: commands wait for the insert to return.
        assert!(ctx.world.get::<Shadow>(ctx.entity).is_none());
        let value = ctx.world.get::<Source>(ctx.entity).unwrap().0;
        let entity = ctx.entity;
        ctx.commands.insert(entity, Shadow(value));
        ctx.commands.push(move |world| {
            let echo = world.spawn();
            world.insert(echo, Echo(entity.index())).unwrap();
        });
    }
    fn on_remove(mut ctx: HookContext<'_>) {
        ctx.commands.remove::<Shadow>(ctx.entity);
    }
}

/// Hooked too: its own commands queue behind the ones that inserted it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Shadow(u32);
impl Component for Shadow {
    const HOOKED: bool = true;
    fn on_add(ctx: HookContext<'_>) {
        log(format!("shadow {}", ctx.entity.index()));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Echo(u32);
impl Component for Echo {
    const HOOKED: bool = true;
    fn on_add(ctx: HookContext<'_>) {
        log(format!("echo {}", ctx.entity.index()));
    }
}

#[test]
fn hook_commands_apply_when_the_operation_returns() {
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    take_log();
    world.insert(e, Source(3)).unwrap();
    assert_eq!(world.get::<Shadow>(e), Some(&Shadow(3)));
    assert_eq!(
        take_log(),
        ["shadow 0", "echo 1"],
        "in the order they were queued"
    );
    world.remove::<Source>(e).unwrap();
    assert_eq!(world.get::<Shadow>(e), None);
}

#[test]
fn restore_runs_no_public_hooks_but_a_later_despawn_does() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Shadow>("Shadow");
    world.register_reflected::<Echo>("Echo");
    let e = world.spawn();
    world.insert(e, Shadow(1)).unwrap();
    let snap = world.snapshot_binary().unwrap();

    let mut restored = World::new(WorldDesc::default());
    restored.register_reflected::<Shadow>("Shadow");
    restored.register_reflected::<Echo>("Echo");
    take_log();
    restored.restore_binary(&snap).unwrap();
    assert!(take_log().is_empty(), "a restore is state, not events");
    assert_eq!(restored.snapshot_binary().unwrap(), snap);

    let mut known = World::new(WorldDesc::default());
    known.register_reflected::<Shadow>("Shadow");
    known
        .restore_ron_known(&world.snapshot_ron().unwrap())
        .unwrap();
    assert!(take_log().is_empty());
}

#[test]
fn a_restored_world_despawns_with_its_hooks() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Tracked2>("Tracked2");
    let e = world.spawn();
    world.insert(e, Tracked2(4)).unwrap();
    let snap = world.snapshot_binary().unwrap();
    let mut restored = World::new(WorldDesc::default());
    restored.register_reflected::<Tracked2>("Tracked2");
    restored.restore_binary(&snap).unwrap();
    take_log();
    restored.despawn(e).unwrap();
    assert_eq!(take_log(), ["tracked2 replace 4", "tracked2 remove 4"]);
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Tracked2(u32);
impl Component for Tracked2 {
    const HOOKED: bool = true;
    fn on_replace(ctx: HookContext<'_>) {
        let value = ctx.world.get::<Tracked2>(ctx.entity).unwrap().0;
        log(format!("tracked2 replace {value}"));
    }
    fn on_remove(ctx: HookContext<'_>) {
        let value = ctx.world.get::<Tracked2>(ctx.entity).unwrap().0;
        log(format!("tracked2 remove {value}"));
    }
}

// ---------- both executors ----------

#[derive(Default)]
struct Turn(u32);
impl Resource for Turn {}

/// Spawns two sources a run, each through a hook that spawns an echo.
fn spawner(turn: Res<Turn>, mut commands: SpawnCommands) {
    for k in 0..2 {
        let value = turn.0 * 10 + k;
        commands.spawn_with(move |world, entity| {
            world.insert(entity, Source(value)).unwrap();
        });
    }
}

/// Removes the source from every third, despawns every fifth.
fn culler(turn: Res<Turn>, sources: Query<(euc_ecs::Entity, &Source)>, mut commands: Commands) {
    for (entity, source) in sources.iter() {
        if (source.0 + turn.0).is_multiple_of(5) {
            commands.despawn(entity);
        } else if (source.0 + turn.0).is_multiple_of(3) {
            commands.remove::<Source>(entity);
        }
    }
}

fn counter(mut turn: ResMut<Turn>) {
    turn.0 += 1;
}

fn executor_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflected::<Source>("Source");
    world.register_reflected::<Shadow>("Shadow");
    world.register_reflected::<Echo>("Echo");
    world.insert_resource(Turn::default());
    world.add_fn_system(spawner).unwrap();
    world.add_fn_system(culler).unwrap();
    world.add_fn_system(counter).unwrap();
    // The turn counts on after the tick's spawns and culls read it (ECS-12e).
    world.chain(euc_ecs::ScheduleLabel::Tick, &["spawner", "counter"]);
    world.chain(euc_ecs::ScheduleLabel::Tick, &["culler", "counter"]);
    world
}

#[test]
fn hooks_under_both_executors_give_the_same_snapshot() {
    let mut reference = executor_world();
    reference.run_fixed_ticks(40);
    let expected = reference.snapshot_binary().unwrap();
    assert!(reference.alive_count() > 40, "hooks spawned echoes");
    for workers in [1, 2, 8] {
        let mut parallel = executor_world();
        parallel.set_executor(ExecutorMode::Parallel);
        parallel.set_job_system(Arc::new(JobSystem::new(workers)));
        parallel.run_fixed_ticks(40);
        assert_eq!(
            parallel.snapshot_binary().unwrap(),
            expected,
            "{workers} workers"
        );
    }
}
