# Live voice in a match: ruling

Decision Maker (delegated), 2027-01-02. Covers AUD-09 and ONLN-33: **the design is accepted; not to merge until the required
items are done**. From reading the code; no builds or tests were run by the ruling. This is the reviewer's sign-off for both.

| | Ruling |
|---|---|
| Voice relayed by the game server, its budget, two crates at layer 3 | Accepted with changes |
| `engine/layers.ron`, `engine/ci/code-pins/allow.ron` | Accepted |
| Hostile clients and servers | Accepted with changes |
| Privacy | Accepted with changes |
| Settings | Keys and defaults accepted; one change |
| Correctness | Accepted with changes |

**Required, privacy.**
1. The microphone was sent while nobody had the floor, since a client took an unknown floor for an open room. Tell clients
   what each room is to them.
2. The first packet to a new room could carry a copy of the last 20 ms said in the old one. Reset the encoder.
3. Mutes and volumes outlived the connection, so that a stranger with the same speaker id was muted.

**Required, hostile clients.**
4. Decoded samples were not clamped: one made packet could push the limiter down and silence a listener's whole game.
5. Packets were capped and bytes were not. Limit bytes from `online.voice_bitrate`.

**Required, correctness.**
6. What a client said before the game added it (its microphone, its mutes) was lost. Keep it by connection.
7. A player who left a room in the middle of a floor was told nothing.
8. A muted microphone counts as heard for about 0.2 s. Document a threshold, and test it with silence.
9. A voice that came back in reach played half a second late. Trim to the wait when gathering.

**Required, the rest.**
10. `VoiceChat` takes changed settings.
11. to 15. The spec's SFU passages, README §2.4's voice row, names that read as one game's design, the package command in the
   guide, and this file. A test for each of 1 to 10.

**Optional.** A playback error should not stop this player being heard; the one with a floor should find a place when all
are taken; more time should not cut the speaker; cap the news; hold "links no codec" in `xtask check-server`; name the
microphone that opened.

**Done by the author:** every required item and every optional one. Testing them found two more faults, both fixed: at the
default loss of 5% libopus made no recovery copies at all (now 10%), and a stopped sound whose source had run dry never
ended, so a speaker's place in the mix was not freed (`euc_audio`, `rt.rs`).

**Not checked by the ruling:** the quoted timings, real microphones, macOS when permission is denied, and the relay's cost
with many open speakers.
