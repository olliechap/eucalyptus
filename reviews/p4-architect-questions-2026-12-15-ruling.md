# P4 architect questions and PR 1087: ruling (2026-12-15)

Ollie's ruling of 2026-12-15, as given in the project chat. The full text was named as this file
but was not checked in; this is that text, kept verbatim, so the WPs can cite it. Its REND-56 part
is `reviews/p4-pr1084-review.md`.

## NETC-42

Ship (a): extrapolate remote proxies to the predicted tick. Use them as the collision proxy in the
predicted step and in re-simulation only, never for the drawn pose or for hit-reg.

- Pose each tick through `extrapolate`, capped at 200 ms (a named constant), and sweep it against statics.
- Measure (c), "out of prediction", alongside it as a test-faults comparator.
- No client-only soft contact. That belongs to PHYS-37, with parity.
- Add a NETC-42 trace class, and run the R120 soaks on main, (a) and (c).

Bars for (a): the largest NETC-42 correction is <= 0.75 m in every run; corrections of 0.25 m or
more are halved; total corrections rise by at most 10%; no correction is over 2.0 m; anti-cheat
movement findings are unchanged; a parity test passes under 1 cm. If (a) fails and (c) passes,
come back.

## MCP-24

Keep call-log replay. Never snapshot transport, reliability or conditioner state. Rewrite the WP
as S, P4m: a snapshot is a call-log prefix plus hashes; restore replays it and fails with
"restore diverged" on a mismatch.

## REPL-31

Use a named constant, not a setting: MASS_ENTER_SHARE = 1/2 of one send's budget.

- Owned and SpawnKey entities always go on events.
- Other enters go in weight order up to the share. The first always goes; the rest take the catch-up path.
- Steady play diverts nothing.
- With data, the share may be anywhere in [1/4, 1].

## TRAN-05

Not at P4. Drop it from TRAN-07's deps and move it to P6 as "blocked: no consumer". If it is ever
built, use sans-IO quinn-proto on transport's loop and the MNP socket, with no runtime.

## PR 1087

Approved with conditions. Write the conditions into each WP, rebase, and keep check-plan green.
(#1087 merged before its conditions were written in; they land in a docs follow-up.)

- P2P as a 2-player relay in the host is approved. File a P4m Noise IK listen-server WP. Until it
  lands, P2P runs on loopback and dev tokens only, the p2p option stays not live, and the host's
  relay has no authority.
- RollbackHello compares the version, the input schema, the config and a simulation identity.
- RollbackLink::recv must not allocate per message.
- The template and stable hashes are separate u64 Hello fields, appended after the existing ones.
  The version is checked first, and the hashes must match exactly, with no wildcard. No
  post-handshake exchange.
- Replay headers carry the template hash.
- A map change re-runs the Hello.
- Coalesce stable despawns per send.
- repl.stable_pending becomes a constant.
- ECS-38 stays at layer 0 with canonical defaults.
- GEOM-07: no conditions.
