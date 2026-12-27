# GAME-73 Seats over the network: ruling

Decision Maker (delegated), 2026-12-27, on the plan: **approved with twelve conditions.** The right-hand side says where each is met; tests are in `euc_gameplay_net/tests/` unless named otherwise.

| # | Condition | Met by |
|---|---|---|
| 1 | On getting in, the pawn's mirror keeps feet and yaw, and is external, at rest and not grounded, also from a walk | `hold_still`; `getting_in_on_the_way_is_one_correction` |
| 2 | Seats open on the server only; networked vehicles are parked, and never driven by `drive_seated`; a server without `AnimationPlugin` works or refuses | `NetworkedSeats`; `a_server_s_vehicle_takes_riders_and_a_client_s_does_not` (`euc_gameplay`), `a_server_without_animation_seats_them_too` |
| 3 | No runaway car: a driver who loses their owner leaves the wheel at rest that tick, with the pawn kept or gone | `sync_wheel`; `a_car_does_not_drive_on_without_its_player` (in that tick), `a_wheel_that_was_hardly_taken_leaves_no_mark`. The game, or its session code, takes `Owner` off a player's pawn at a disconnect, or despawns it |
| 4 | The marker outlives the hand-back until `hand_over` reads it, and never removes the game's owner | `ByTheSeat`; `a_car_that_was_left_on_a_slope_stays_there`, `a_wheel_that_was_hardly_taken_leaves_no_mark`, `the_wheel_of_a_car_that_the_game_gave_away_is_not_to_be_had` |
| 5 | Getting out is no camera cut for the player; a respawn is | `only_a_respawn_from_the_seat_cuts_the_camera` |
| 6 | `DrawnOn` covers `drawn_snaps`; on a remote pawn getting on or off is one counted cut; missing targets and cycles fall back; not hashed, saved or reflected | `euc_physics/tests/drawn_on.rs` |
| 7 | `own_body` reads `NetSeat`: a car that follows at 30 m/s is not stopped by the driver in front | `own_pawn`; `a_driver_does_not_stop_the_car_behind` |
| 8 | A pawn that waits for its vehicle is placed nowhere; coming back to a seat, a late model, a passenger's client that holds its vehicle | `waits`; `who_joins_sees_everybody_in_their_seats`, `a_model_that_comes_late_seats_them_when_it_is_here`, `without_the_model_nobody_loses_their_body`, `a_passenger_rides_along_and_takes_the_wheel_when_it_is_free` |
| 9 | A seated player's view uses the seat camera's distance | `seat_view`; `a_player_in_a_car_is_sent_what_is_near_the_car`, in third person with another distance of its own |
| 10 | Forward held across getting in and out, with loss: a bound on the car's drawn error, and no lasting drive | `a_throttle_held_through_getting_in_and_out_drives_nothing_on`: 0.25 m from a standing car, at 50 and 100 ms each way |
| 11 | Getting in is exactly one correction, then none; a seat costs what standing still does | `getting_in_on_the_way_is_one_correction`, `a_seat_costs_nothing_on_the_wire` |
| 12 | A client's `use` on a networked vehicle sends no refusal; the game gives the client's vehicle its `Interactable`, for a prompt | `interaction.rs`; `docs/guide/driving.md` |

**Answers.** No weapons from a seat online, stated as a difference in the guide, with a package that settles both (GAME-78). `DrawnOn` belongs in `euc_physics`, with no word of vehicles. The wheel of a vehicle that the game gave away is refused, and a plain `use` takes the next free seat. P4m, size L, in two pull requests.

**What the tests found.** The camera jumped 1.4 m as a player got in online (the simulation puts the pawn on the seat before it is drawn there), and its shoulder offset went to nothing, as it was probed inside the car. `sync_rides_late` had no order against the systems after the respawn in a world without `GameplayNetPlugin`. All are fixed. At 100 ms each way no state can be reconciled at all, with or without vehicles: NETC-61.

## Code review

Decision Maker (delegated), 2026-12-27: **approved with fixes**, four of them faults it reproduced. Made, each with a test:

1. A vehicle despawned inside the tick froze its riders for good. The pawn keeps its seat until `gameplay.riders` has stood it up (`a_car_that_goes_in_the_tick_drops_its_driver`).
2. A player put in a car in the tick it was made was thrown out without a word, as the car had no network name yet. The pawn is held on the seat until it has one (`a_player_sits_in_a_car_from_the_moment_it_is_made`).
3. A mark left on a vehicle could make it drive on without a driver. It is read in every pass (`a_wheel_that_was_hardly_taken_leaves_no_mark`).
4. On a client a pawn could lose its body for good, or the player's own gain one. What was taken is remembered and given back (`without_the_model_nobody_loses_their_body`).
5. The test of condition 9 passed without the code; it is in third person now.
6. The bound of condition 10 is for a standing car, measured at 50 and 100 ms each way.
7. The guide says what a game must do as a player leaves; two more texts were untrue.

Second look, the same day: **approved**, on one more fix, which is made: a player who left a new car before it had its network name was frozen (`who_leaves_a_car_without_a_name_walks_on`).

One correction for getting in is tested at 25, 50 and 75 ms each way.

## How it goes in

Decision Maker (delegated), 2026-12-27: GAME-15, 74, 75, 73 and 77 go in as **one pull request with a commit for each**, and one more each for `TimeFlow::pause` and `DrawnOn`. This takes the place of "in two pull requests" above, once, as the check takes five hours. It is merged with a merge commit and never squashed; a revert goes newest first. PR 1200 (the engine's own step as the default) stays apart, and the vehicle, gameplay and replay tests run on both together, on either step, before the long check.
