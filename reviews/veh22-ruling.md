# VEH-22 Wheels in the air run down: code review for `done`

Decision Maker (delegated), 2026-12-25, on `9e8a66be7`: **approved, with one wording fix**; `done` without coming back
once it is in and the affected gate passes on the merged tree.

- The field `runs_down_rad_s2` and its default of 4 rad/s² are sound. The value is in the description, so invariant 7
  holds, and by the wheel's inertia one default fits a cart's wheel and a car's. Approved on traces; nobody has driven it.
- Older descriptions get the default. 0 gives the old behaviour.
- Lost and driven wheels, ABS, Reduced, prediction over the network and capabilities: nothing wrong found.
- **R1.** Two comments still said that a lost wheel keeps its spin. Done.
