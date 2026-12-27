# Engine feedback 10 ruling: the finished picture, the game's own flags, and wide text shadows

Decision Maker (delegated), Claude Opus 5.6, 2026-12-27. Not the owner's. Made by reading the code and comparing the two
reference pictures; the tests are the implementer's.

**1. POST-42** stands at `review` once its sample finds ids at any render scale and leaves the output alone when post
made no picture. Post makes `POST_GRADED` only while a feature declares that it reads it. The last step's colour maths
is not offered as a snippet. `done` needs a game to use it in a real window.

**2. REND-69** stands at `review`. Bits 512, 1024 and 2048 are the game's, on instances and materials, and the engine
may not take them. The new public fields break literals written without `..new()`, and the docs say so.

**3. REND-70** stands at `review`. No test opens a real window.

**4. UI-50** stands at `review`. A field shadow's blur is held to about a tenth of the letter's size; a wider one is not
drawn from a blurred copy.

**5. The `floating_numbers` reference picture** is accepted as regenerated: 2,304 pixels moved by at most 4 levels, 20 of
them by more than the test's tolerance of 2.

**After the ruling.** The implementer made the corrections: the sample reads ids at the render size and draws nothing
without post's picture, each with a test, and the docs carry the right numbers and limits. `user_flags` moved from
`SCENE_WGSL` to `USER_FLAGS_WGSL`, because the first is in every material's module and a change to it would have made
every game cook its materials again.
