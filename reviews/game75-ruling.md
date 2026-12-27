# GAME-75 Free camera and photo mode: ruling

Decision Maker (delegated), 2026-12-27, on the plan: **approved with conditions.** All are met in the change.

1. A world is networked by `NetworkedAnimLod`, not by a vehicle's `networked`. `TimeFlow::pause()` returns whether it took hold, and the guide opens photo mode only then.
2. The photo camera is never animation's viewer (`ViewerWriter`), though it is the older entity. Tested before, during and after.
3. Opening checks that the arbiter chose the photo camera; when it did not, everything is put back (`PhotoError::Outranked`). No arbiter is an error of its own.
4. `sweep_ball`, not `sweep`. Unswept ways out of a contact are at most the ball's radius a frame, and a ray goes ahead of the ball's middle, which so never crosses a surface; along a surface it slides and does not stick; two thin walls less than a step apart are tested. It stops short of a wall by the skin measured along the wall's normal, on the way that was swept.
5. Each target is put in the range before the sweep. Ranges are convex.
6. From first person the pawn and what it sits in are left out, by `follow_pose`'s own filter. Added here: its hit zones round the eye, which are bodies of their own.
7. `pause` is a bool, not a count; the guide resumes only what it paused.
8. The pawn's rig does not swing. The guide presents with no look while photo mode is open, so the rig keeps the last tick's; the ruling asked for `set_view` each frame, which does the same with one more step.
9. Said in the docs: a blend that ran is over, shakes run out, a state hash differs while it is open. The camera is never saved.
10. The guide opens and closes after the frame's ticks. A tick that runs while it is open keeps the photo view.
11. The kernel change is a commit of its own. No `TimeRequest`, settings or agent tools.

**Answers.** The kernel change is right here: a pause menu opened in slow motion had the same fault. The entity and its `ViewCandidate` stay, as GAME-23 set down. The free camera is in `euc_gameplay_camera`, photo mode in `euc_gameplay`. Number tests take the place of camera pictures.

## Code review

Decision Maker (delegated), 2026-12-27: **changes needed**, by reading and a small replica of the camera's step. Made, each with a test:

1. In a contact, the ray looked ahead from inside a solid saw nothing behind it, so two walls close together could be crossed. Now any surface on the way stops the camera's middle, and one whose middle starts in a solid stays there. `open_photo_mode` refuses that start (`PhotoError::InsideSolid`), so nobody is left stuck. This is stricter than the plan, which let it out.
2. Outside its range the camera is not put back through a wall.
3. Opening and closing cut whatever blends the game has: the photo camera has its own cut, and `ViewArbiter::cut` ends a blend that closing began.
4. `PhotoError::NoPhysics` is tested.
5. The guide says to bind the action that closes photo mode in its own context.

Second review, the same day: **approved**, the change in 1 too. Its two remarks are made: the zones that hold the eye are left out first, and a closed mesh is said to be hollow.
