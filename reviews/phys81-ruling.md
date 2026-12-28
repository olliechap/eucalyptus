# PHYS-81: rolling resistance by material

Decision Maker (`claude-opus-5-6`), 2026-12-28, on the uncommitted change on `phys-81`. A delegated ruling, not the owner's own. It was read only: nothing was built or run.

**Approved with changes: one gap in the test, and texts.** No further ruling is needed.

## 1. The rule: as built, not as the scope had it

One value of the pair holds, of two the greater, and with none the world's. The scope's "combined as friction is" is withdrawn.
- A combine mode is chosen for friction. It says nothing about what gives way under a ball.
- The other rule that was weighed is to take the world's value for a material that says nothing, and then the greater. A steel floor at 0.001 would then do nothing for a ball whose maker said nothing, and the scope asks for just that.
- *The price is accepted:* a ball at 0.001 rolls as on steel on ground that says nothing, grass too. A game that gives balls a value gives its soft ground one. The guide has to say so.
- 0 is a value and not "none": a ball at 0 on ground that says nothing rolls for ever, and may keep what it touches awake.

## 2. No limit in `add`

None is needed for safety. The brake takes no more than what stops the roll in a substep, and a value so great that the product is infinite ends there too. Friction has no limit either. The world's stays at 0 to 0.1, for it is on everything that rolls. The doc comment says what a great value does: from about the pair's friction on, a ball slides and does not roll.

## 3. Required before `review`

1. **The test does not hold the rule that is asked about.** In all five pairs the greatest of the ball's, the ground's and the world's 0.01 is the answer, so the rule rejected in section 1 would pass. Add `(Some(0.001), None)`, `(None, Some(0.001))` and `(Some(0.0), None)`, the last of which also shows that 0 is not taken for none.
2. **Guide.** Say that a material that says nothing has no say, so a steel ball on such ground rolls as on steel, and that soft ground should be given a value. Say that 0 on a material does what 0 for the world does.
3. **Meshes.** `triangle_materials` do not count here: contacts use the collider's one `material`, as for friction. Say so in the guide, in the doc comment of `triangle_materials` ("for friction and restitution") and in the same line of the module spec. One mesh of road and grass has one value.
4. **Doc comment of `rolling_resistance`**: what a great value does (section 2).
5. **Where the world's value is explained** (the help of `physics.rolling_resistance` and the comment on `PhysicsWorldDesc`): a material's own goes before it.
6. **Module spec and `progress.md`.** The lines on what rolls name the material's value and PHYS-81; now only the struct and the table do.
7. **Build spec.** The scope says that its rule was replaced by this ruling. `Average` "would halve" holds only if none counts as 0; with the world's 0.01 for none, 0.05 becomes 0.03. "Regions and restores" is by construction: the test has no regions, so say that, or add one case over an edge.

## 4. What was read and found right

- The bits in the user data keep clear of the layer (0 to 7) and of the seams' flags (8 and 9), and those who read the layer take the low byte. Copies in other regions and chunks let go are clones, so they keep the value.
- A pair works its value out as it is made, also when a restore of body states makes it again. A collider's material does not change while it lives.
- Batches are cut by material, so each of their colliders has one value.
- Worlds without such materials should keep their bits: each lane has the world's value in the same product. The release suites and goldens are to show it.

## 5. Before `done`

- The changes above, and `--test step` again.
- The suites of `euc_physics` and `euc_vehicles` with no golden changed by this package.
- `cargo run -p xtask -- ci --affected` on the final commit after `git fetch origin main`, and PHYS-78 `done`.
