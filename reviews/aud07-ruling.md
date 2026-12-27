# AUD-07 Engine and tyre sounds: ruling

Decision Maker (delegated), 2026-12-27, on the plan over `0398c4b0f`: **approved with conditions.**

1. The splits stand: AUD-34 (portal path) and AUD-35 (granular sweeps). AUD-34 stays in P4 and does not name WPART-15, which is in P5 and done, as a dependency. Text that pointed to AUD-07 for portals points to AUD-34.
2. `Blend`: weights are the cosine and sine of the share between two neighbours. Nested weights and pitches multiply. One child is allowed, none is refused, and so are two `follow_pitch` on one parameter along a path.
3. Blends are checked in `load_bank`. The bank version is 2.
4. A voice keeps the blends it began with. A weight of 0 makes its audibility 0 before priority counts.
5. The value's place is found by binary search. `bench_select` stays within 0.20 ms, 0.40 hard.
6. `EventInstance`, `AudioEmitter` and `SoundSink` belong to `euc_audio_types`.
7. `VehicleSoundSet` belongs to `euc_gameplay`, never to `VehicleDesc`: a RON file with a version, in a resource by model, its names hashed at load.
8. `VehicleSounds` runs before `AudioWorld::update`, and that before `AudioEngine::update`. It gives a vehicle its `AudioEmitter` once. When a vehicle is gone its horn and gear shot stop too.
9. Switches are read when an event is posted, so after 0.2 s on another surface the tyres' loops are posted again over 100 ms.
10. A gear sounds on a change between gears that are not neutral, never in the first frame or as the fidelity changes. Another player's vehicle has its throttle for a load and never shifts.
11. A vehicle on a path has a speed only: its tyres, no engine.
12. The rpm without its sign. The engine's loop stops after 0.5 s near 0.
13. `VehicleSoundState { engine_on, horn }` is the game's; without it, on and no horn.
14. `vehicle.immersed` in place of `vehicle.wet`.
15. Every parameter is eased over 60 ms.
16. Tyres start above 0.5 m/s and stop under 0.25.
17. A post that was refused or stolen is tried again at most once a second.
18. `sound_buses` is empty by default, so engines go on through a pause: the guide says to list the vehicles' bus. Tested at bus speeds 0 and 0.5.
19. The listener is an `Option<WorldPos>`. Split screen is a limit that is written down.
20. `gameplay.vehicle_sounds_max` (0 to 64, 24) is live. The reach is the set's `audible_m` (150). 60 ms and the margin of 10 % are constants.
21. The test of the sweep uses noise loops of one level, below the limiter. Authors are told that loops in step rise by 3 dB.
22. Real voices are counted after the 10 ms fades. "In its place" means within two update periods.
23. The bound of 0.1 ms for 400 vehicles is a release bench over a sink that does nothing. Allocation is tested apart.
24. More tests: a `Critical` blend, a bank loaded anew while it plays, a change of surface, another player's vehicle through `show_vehicle`, a vehicle on a path, one that goes in the middle of a shot, and one from end to end through the mixer.

**Not checked.** Whether giving a vehicle an `AudioEmitter` touches prediction or snapshots, the cost in a browser, how the studio edits such banks, and whether P4's gate should wait for AUD-34.

# AUD-07 Code review

Decision Maker (delegated), 2026-12-27, by reading and with a probe through the mixer: **approved with fixes; `done` once 1 to 5 and their tests are in and the merge checks pass.** No second review.

1. A gear sound jumped to full level in the listener's head when its vehicle had dropped out of reach before it went, and so did one that the next gear had overtaken. Both are stopped, faded.
2. Fades and eased parameters snapped to their end when nothing was rendered between two updates (`Ramp::advance` with 0 frames, older than this package). They wait.
3. `post_faded` did not fade beyond 50 m, where a sound starts late. The fade runs from the voice's first frame.
4. A vehicle whose model changed kept the old one's sounds. They stop, the new ones start, and the emitter's size follows.
5. The guide left out the listener, the loading of the bank and `euc_audio_world`.

Taken from the suggestions: a refused loop keeps its second though it stops being wanted, a blend refuses a parameter whose default is not finite, `remove_emitter` says that it takes the switches along, the guide shows a bus for vehicles, and the short gap in the tyres' sound far off is written down.

**Answers.** An `AudioEmitter` on a vehicle touches neither prediction nor snapshots nor hashes. A whole-world rollback refuses components it does not list, which is noted in NETC-09. P4's gate does not wait for AUD-34.

**Not checked.** A real sound device, the cost in a browser, how the studio edits such banks.
