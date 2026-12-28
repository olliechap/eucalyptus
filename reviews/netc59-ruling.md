# NETC-59: a client and a server on different physics settings

Decision Maker, 2026-12-28, delegated; not the owner's. It read the change and built and ran nothing. **Approved with five changes**, and may be `done` when they are in and the checks below pass.

- *Refusing instead of taking the server's settings over*: a world with bodies cannot change its step, and the game builds the world before it connects.
- *Names and values, wire version 8*: a hash cannot tell a player what is wrong. The reader checks counts, lengths, printable text, order and leftovers. Renewing the pins is right, for the old `Hello` in the same build gave the old digests (the implementer's evidence, not checked by the Decision Maker).
- *Which settings are compared*: right with the changes. Not comparing what only one end tells is right.
- *`ci/code-pins/allow.ron`* (a protected file): the rows for `AgreedSettings.sources`, `AgreedSettings::add_to` and `State::each_near` (PHYS-82a), for exactly these items. A fourth, `AgreedSettings::add_first_to`, which came with the first change below, was approved with PHYS-82a's ruling: it puts the function in the same resource. `pending_max` stays.

Required, and made:
1. Netcode's settings are kept first whatever a game adds and in whatever order, and win over one of the same name, with a test of 16 game settings before them.
2. `physics.rolling_resistance` is compared only on the engine's step, which alone uses it.
3. -0.0 and 0.0 are the same, with a test.
4. `AgreedSettings` is not `Clone`: a copy would carry a plugin's function past its world.
5. Texts: on a lossy link a client may be refused without a name; what a game adds is told in plain to every peer; a client can lie; `origin` and the collision matrix are not compared.

Before `done`: the suites of replication, netcode and gameplay_net again in release and debug; `xtask check-code-pins`; and `xtask ci --affected --test-jobs 4` after fetching main. No pin should move again; if one does, find out why first.
