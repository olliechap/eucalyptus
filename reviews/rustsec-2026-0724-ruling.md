# RUSTSEC-2026-0724: a bad D-Bus message cuts a program off from the bus

Decision Maker (delegated), Claude Opus 5.6, 2026-12-27. Not the owner's.

**Accepted until 2027-01-27. The Linux screen-reader adapter stays on.** `engine/deny.toml` gets the entry.

The advisory is of 2026-12-26: `zbus` before 6.9.0 stops reading from the bus after one message with a header field or
flag that it does not know. `cargo deny`, a step of the check before a merge, fails on it, so nothing could merge.

## Why this is acceptable for a real flaw

- **Reach.** Only `euc_client` and the web fixtures link `zbus`, through `accesskit_unix`. The servers, services and MCP
  tools do not.
- **Effect.** One bad message was sent to a small `accesskit_unix` 0.24.2 program on a private bus (dbus-daemon 1.14.10).
  It ran on, with no crash, hang or growth of memory. With the accessibility connection hit, what a screen reader asks
  times out until accessibility is turned off and on or, by inference, the game is started again. With the session
  connection hit, reading still works, but turning accessibility on or off is no longer noticed.
- **Attacker.** Needs access to the player's own bus. No data is exposed.
- **Turning the adapter off** would take from every Orca user for good what an attacker could take for a time.
- **No upgrade.** 5.19.0 is the last `zbus` 5, and AccessKit's newest release asks for `^5.19`.

## What follows

UI-51 is filed: AccessKit on `zbus` 6.9 or later. On 2027-01-27, or sooner if AccessKit or `zbus` 5 ships a fix:

- a fix is out: upgrade;
- no fix: rule again, and weigh a patched `zbus` 5;
- the adapter is turned off if a flaw in `zbus` 5 can run code, leak data or stop the game.

**For the owner only.** `zbus` 6 brings `zruntime`, which the owner's exception for AccessKit's runtime does not cover.
Nothing is needed today.

**Not verified.** The pages of AccessKit#881 and of the `zbus` fix could not be reached, so the state of #881 comes from
`ui28-ruling.md`, and whether a fix for 5.x is planned is not known. No real game, Orca or dbus-broker was tried.
dbus-daemon 1.14 held back the unknown field; the unknown flag got through.
