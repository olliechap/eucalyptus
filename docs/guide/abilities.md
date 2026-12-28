# Abilities

A game whose characters cast, dash, block or drink potions needs actions with conditions (tags),
a price (a cost), a wait before the next one (a cooldown) and steps that play out over time.
`euc_gameplay`'s abilities (GAME-18) are data for all of that, built on effects, attributes and
tags.

## An ability is a file

```ron
// content/abilities/fireball.ability.ron
(
    id: "fireball",
    ability_tags: ["Ability.Attack"],
    blocked_by_tags: ["State.Silenced", "State.Stunned"],
    cost: Some("fireball_cost"),          // an Instant effect of Add modifiers only
    cooldown: Some("fireball_cooldown"),  // a Duration effect that grants a tag
    granted_tags_while_active: ["State.Casting"],
    cancel_abilities_with_tags: ["Ability.Move"],
    tasks: [
        WaitSignal(tag: "Anim.Notify.Release", timeout_secs: Some(0.6)),
        ApplyEffect(effect: "burning", to: Target),
        WaitSecs(secs: 0.2),
    ],
)
```

```ron
// content/effects/fireball_cost.effect.ron
(name: "fireball_cost", duration: Instant,
 modifiers: [(attribute: "mana", op: Add, magnitude: -20.0)])
// content/effects/fireball_cooldown.effect.ron
(name: "fireball_cooldown", duration: Duration(secs: 1.5), granted_tags: ["Cooldown.Fireball"])
```

Ids are `a-z 0-9 _ . : -`. Tasks run in order:

| Task | What it does |
|---|---|
| `WaitSecs(secs)` | Waits that long, in whole gameplay ticks. |
| `WaitSignal(tag, timeout_secs)` | Waits for an `AbilitySignal` whose tag is `tag` or under it; after the timeout it moves on anyway. |
| `ApplyEffect(effect, to: Owner \| Target, until_end)` | Applies an effect; with `until_end: true` a lasting one comes off when the ability ends. |
| `RemoveEffect(effect)` | Removes what an earlier `ApplyEffect` of that effect applied. |
| `TraceTarget(reach_m, radius_m, layers, required_tags, blocked_by_tags, on_miss)` | Looks along the owner's aim and makes what it meets the target: [Aim at something](#aim-at-something). |
| `End` | Ends the ability; running out of tasks ends it too. |

## Aim at something

`TraceTarget` finds the target itself, so whoever activates the ability need not name one. This
one heals the friend that the player looks at, or the player when there is none:

```ron
(
    id: "mend",
    cost: Some("mend_cost"),
    tasks: [
        TraceTarget(reach_m: 20.0, radius_m: 0.3, required_tags: ["Team.Friend"], on_miss: Owner),
        ApplyEffect(effect: "mended", to: Target),
    ],
)
```

It looks from the owner's eye where its weapon would shoot: along its input's look, or at what the
reticle covers when it has an `AimRig`. It looks when the task runs, so after a wait it uses the
aim of that moment. A target is anything alive in the world with an `AttributeSet` or a `TagSet`, and
a hit zone counts as its owner. The first thing met decides: a wall in front blocks, and so does a
character that the tags refuse. Only `reach_m` is required:

- `radius_m` (0 to 2) also finds a target that far beside the line, when the line finds none. Keep it
  less than a character's own radius, or it catches on the walls that the owner stands beside.
- `layers` are the collision layers it meets, as bits. It looks through the others.
- `required_tags` and `blocked_by_tags` say who can be a target. **A dead character is one** until
  `blocked_by_tags` names a tag that your game gives the dead.
- `on_miss` says what follows when it finds none:

| `on_miss` | What follows |
|---|---|
| `End` (default) | The ability ends as `Completed`. |
| `Keep` | The target stays what it was, and the next task runs. |
| `Clear` | There is no target, and the next task runs. |
| `Owner` | The owner is the target, and the next task runs. |

The cost is paid when the ability starts, so a miss has cost it too. To refuse first, or to light up
who would be hit, ask `preview_target(&world, player, mend)`. It gives what the ability's first
trace would find now, and changes nothing. [Custom logic](#custom-logic) gets
`AbilityTaskEvent::Traced` with the point that was met, on a miss too, which is what a blink needs.

## Load it and grant it

```rust
world.insert_resource(tag_registry);       // every tag the files name
world.insert_resource(effect_library);     // every effect, including costs and cooldowns
CombatPlugin.install(&mut world);          // runs gameplay.abilities after gameplay.effects
install_abilities(&mut world, ability_defs)?;
let fireball = world.resource::<AbilityLibrary>().unwrap().id("fireball").unwrap();
grant_ability(&mut world, player, fireball)?;  // the player needs an AttributeSet
```

## Activate it

```rust
match try_activate(&mut world, player, fireball, Some(enemy)) {
    Ok(key) => { /* AbilityActivated was sent; key = (tick, slot) */ }
    Err(ActivationFailure::OnCooldown) => { /* grey out the button */ }
    Err(other) => { /* NotGranted, AlreadyActive, TooManyActive, MissingTags,
                       BlockedByTags, CannotAfford */ }
}
```

Activation checks in that order, then cancels the owner's abilities whose `ability_tags` the new
one's `cancel_abilities_with_tags` match, pays the cost straight off the attribute (never as
damage), applies the cooldown and the while-active tags, and runs the tasks up to the first wait.
`can_activate` asks the same question without changing anything. `cancel_ability` and
`revoke_ability` end one as `Cancelled`; `AbilityEnded` says why each one ended.

Signals come from the game: send `AbilitySignal { owner, tag }` when the button is released or
an animation reaches its hit frame. The abilities see it on the next run of the schedule; a
signal nothing waits for is dropped.

## Use an item to activate one

Give the item a `use_ability` and use it with `InventoryOp::Use { slot }`. See
[Items](items.md).

## Custom logic

For what data cannot say, register an `AbilityLogic` for the ability. It is told about the
activation, each task event and the end, and can end or cancel the activation or start others
(they run after it returns). Keep anything it must remember on components, not in the logic.

```rust
struct Blink;
impl AbilityLogic for Blink {
    fn on_activate(&self, ctx: &mut AbilityCtx) {
        // move ctx.owner; ctx.world is the whole world
        ctx.end();
    }
}
let library = world.resource::<AbilityLibrary>().unwrap().clone();
world.resource_mut::<AbilityLogicRegistry>().unwrap().register(&library, "blink", Blink)?;
```

## Check the files

`gameplay_validate_assets` (engine tools) checks `.ability.ron`, `.effect.ron` and `tags.ron`
files and cross-checks them: costs and cooldowns of the right kind, tags the table has, a
`RemoveEffect` after its `ApplyEffect`, and every item's `use_ability`.

## Limits and what is not built

An owner holds at most 32 abilities and runs at most 8 at once; one activation applies at most 8
lasting effects. Not built yet: predicted abilities over the network (GAME-65), traces for
several targets, cones or areas, the `gameplay.activate_ability` session command (GAME-64), and active abilities
in saves.
