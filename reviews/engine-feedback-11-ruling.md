# Engine feedback 11 ruling: automatic quality on a chip that slows down, and three things in post

Decision Maker (delegated), Claude Opus 5.6, 2026-12-27. Not the owner's. Made by reading the code; the tests and
measurements are the implementer's.

**1. SET-24 and POST-43** stand at `review` once the clock times whichever last step runs and keeps a best time for
each kind of work. The chip has slowed when that pass takes 1.3 times its best and the GPU fills 70% of the interval.
Quality comes back one step at a time. `done` needs a long play on a device that heats up.

**2. SET-25** stands at `review`. "Bounced light" and "shadow detail" are the third and fourth steps. Reflection
captures are left to the game. `done` needs each step's worth on an integrated chip, and a person to look at "shadow
detail" on High.

**3. SET-26** stands at `review`. Only another preset, or turning automatic quality off, starts the steps again.

**4. SET-27** stands at `review`. An integrated part needs the timed pass within 8 ms for Medium. This rests on one
chip; `done` needs two more, one of them Apple's.

**5. POST-44** stands at `review`. History is dropped by a ball the game names, not wherever an id changes.

**6. POST-45** stands at `review` once FSR 1's figures at 50% and 33% come from the same commit. Its floor is 0.33,
past the two times AMD made it for. No default changes. `done` needs a person to look at it on a real GPU.

**7. POST-46** stays `todo`: not reproduced, and its cause is unknown.

**After the ruling.** The implementer made the corrections. The clock runs with a reader of `POST_GRADED` and keeps a
best for each kind of work, each with a test. The lighting line waits for a lit view. FSR 1 was measured again at 50% on
the same commit as at 33%, and its figures had not moved (0.0336, 0.0404 and 0.0129).
