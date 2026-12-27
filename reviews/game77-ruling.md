# GAME-77 Replay viewer: ruling

Decision Maker (delegated), 2026-12-27, on the plan: **approved with changes.** All are in the change.

1. A seek lands in two ticks, the player held for the second: `follow_pawns` runs before what gives a new vehicle its seats, so a rider waits through the first with no body. Tested (`a_seek_takes_two_ticks`).
2. A step on plays; only a step back seeks. A seek would remake every entity and cut the view, and a file may leave tick numbers out.
3. `ReplayReader::last_tick`; `ticks` stops there and the world runs no tick past it. A seek that fails leaves nothing pending.
4. From behind, the camera takes the yaw of the followed one as drawn, seated or not. A proxy has no look of its own and no pitch is recorded, so there is no view through someone's eyes, and the plan's `Eyes` is dropped.
5. `FramePresenter::present_looking` takes the rig and its look. `new` refuses a world whose cameras move on the tick.
6. Opening, closing and each change of camera choose at no time passed and cut. A seek is a cut of the candidate. Another camera that keeps the view is `Outranked`, with nothing changed.
7. While it flies there is no rig: each change between following and flying makes a new camera entity. `fly` refuses a start outside its range or in something solid that is static.
8. In playback only `gameplay_net` moves the entities, so it snaps one whose `NetTeleport` changed. A live client's are drawn from netcode's buffer, which cuts them itself; they are left alone.
9. `QueryFilter::static_only`, not the game's layers.
10. The gate compares the replicated state bit for bit and what is drawn to 1 mm, away from the seat's eases.

**Answers.** A new crate, client side. Stopping the ticks is right: `ReplayPlayer::pause` alone leaves projectiles, animation and effects running. Recording without a server is a WP of its own, GAME-79.

**Said in the docs:** the order of a frame; the tick rate, which `new` checks; that a file's ids are its own; that a seek delivers every message since the keyframe in one tick.

**Its optional remark, confirmed and fixed here:** playback never cleared the RPC inboxes but on a seek, so they grew and each message was read again every tick. Now they are cleared as each tick begins.

## Code review

Decision Maker (delegated), 2026-12-27: **approved with three fixes**, signed off once they are made with their tests. They are made:

1. `ReplayPlayer::last_error` is gone once a seek lands or a tick plays, and a seek that fails part of the way pauses the viewer in that frame.
2. A file whose last chunk is damaged still opens: `ReplayReader::last_tick` is then the last tick before the damage, or the chunk's first.
3. Animation detail goes by the replay's camera while it is on, and no longer by whichever camera is oldest (`anim_lod.rs`).

Its optional remarks are in the guide and the docs of `ticks`; `TickRate` and `NoPhysics` are tested.
