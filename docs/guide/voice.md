# Live voice

How do I let players hear each other, or give one player the whole server's ears?

Voice goes over the game's own connection, in rooms the server makes:

- In a **floor** room, one player at a time speaks to everyone in it, for as long as the server says: a captain,
  a caster, a teacher.
- In an **open** room, everyone may speak: a team, a party. A listener hears eight speakers at once
  (`online.voice_speakers`).

The server passes the packets on and never decodes them, so it links no codec and keeps nothing of what is said. One voice
costs each listener about 3.5 KB/s, and a server with a hundred players a few thousandths of a millisecond for each packet.

## Add the channels

On both sides, where you make the channel layout:

```rust
let layout = euc_voice::voice_channels(replication_channels(netcode_channels(ChannelLayout::builder(), &schema))).build()?;
```

## The server: who may speak

```rust
use euc_voice::{RoomId, RoomKind, RoomPart, SpeakerId, VoiceRelayConfig, VoiceServerPlugin};

const FLOOR: RoomId = RoomId(0);

let voice = VoiceServerPlugin::new(host.endpoint().clone(), host.events().clone(), host.poll_time().clone(),
    VoiceRelayConfig::from_settings(settings))?;
host.app_mut().add_plugin(&voice)?;
let voice = voice.handle();                                 // keep this for the rules
voice.relay().add_room(FLOOR, RoomKind::Floor);

// When a player joins. The speaker id is what the others see: use the pawn's net id, never an account id.
voice.relay().add_player(connection, SpeakerId(pawn_net_id));
voice.relay().join(FLOOR, connection, RoomPart::BOTH)?;

// When it is someone's turn, pick one of those with a microphone:
let ready = voice.relay().ready(FLOOR);
if let Some(player) = pick_one(&ready) {
    voice.relay().give_floor(FLOOR, player, Duration::from_secs(8))?;
}
```

- `end_floor(FLOOR)` cuts the speaker off at once: what listeners have not yet played is dropped.
- `set_silenced(player, true)` keeps a player from being heard anywhere, for a moderator or a vote.
- `set_blocked(listener, speaker, true)`, both ways round, keeps two players who blocked each other apart.
- `floor(FLOOR)` says who has it, for how much longer, and how long they have been heard. Under half a second after
  two: give it to someone else, since their microphone is muted or they say nothing.
- `take_events()` lists who opened a microphone, and each floor's start and end with the reason.

A player who leaves is taken out by itself.

## The client: the microphone and the speakers

Add `euc_voice_client` with its `device` feature to the game's client only. Once a frame, after the net loop's:

```rust
use euc_voice_client::{VoiceChat, VoiceSettings};

let mut chat = VoiceChat::new(&layout, VoiceSettings::from_settings(settings))?;
chat.open_microphone()?;                                    // when the player has turned voice on, not before

// Each frame, before the audio engine's update:
net.frame(dt, &telemetry);
let now = net.poll_time();
chat.update(&mut audio, &mut net.endpoint().lock().unwrap(), &net.events().lock().unwrap(), now)?;

// Send while this player has the floor:
let mine = chat.floor(FLOOR).is_some_and(|f| f.speaker == my_speaker_id);
chat.talk_to(mine.then_some(FLOOR));

// In an open room, while a key is held:
chat.talk_to(input.held("talk").then_some(TEAM));
```

- Show a sign whenever `is_sending()` is true, so that players know they are heard, and `microphone_db()` as a level in
  the menu, which also works before anything is sent.
- `speaking()` lists who is heard now, for the names on screen. `take_news()` says when a floor is given and why it ended.
- `set_muted(&mut audio, speaker, true)` and `set_volume(speaker, 0.5)` are for each listener. The server stops
  sending a muted speaker. They last for the connection: keep them by account in the game's save, and set them again when
  that player joins.
- Voices come from the front. `place(speaker, Some(entity))` plays one from where that emitter stands.
- `done(&mut endpoint, FLOOR)` gives the floor back early.

The settings are there already: `snd.voice_db` (the volume of all voices), `snd.input_device`, `online.voice_activation`
(push to talk or open mic) and `online.voice_threshold_db`. `euc_audio::list_input_devices` names the microphones.
Give `chat.set_settings` the new ones when the player changes them.

## Before you ship

- Open the microphone only after the player has turned voice on. Say in the game who will hear them.
- macOS asks the player the first time, and closes a game that gives no reason: package with
  `euc-package package --microphone-use "Talk to your team"`, and sign with the `com.apple.security.device.audio-input`
  entitlement. Windows and Linux need nothing.
- Without a microphone, `open_microphone` fails and everything else works. If it is unplugged,
  `has_microphone()` turns false; open it again when the player asks.
- Test without hardware: `MicStream::fed` takes samples from the test (`euc_voice_client/tests/chat.rs`).

## Not built yet

- Echo cancelling and noise suppression. A player with open speakers sends the game's sound back, so keep push to talk as
  the default and suggest headphones.
- Voice in a browser build.
- Hearing only those nearby: an open room passes on everyone in it. Move players between rooms, or place their voices.
- Recording for reports. Whether a game may is a privacy decision for its makers.
