# Stores: achievements, cloud saves and scores

`euc_platform::PlatformServices` is one interface to the store a game was bought from. `LocalStore` is the
stand-in: it keeps everything on the player's computer, so the game runs the same code with no store.
`steam::SteamStore` talks to Steam.

**The Steam side has been tested against a fake library only; it has never run against Steam (PLAT-46).** Try it
with your own app id early, and tell the engine team what you find.

## Set it up

1. Get the Steamworks SDK from Valve under your own agreement. Take the library for each system from its
   redistributable files: `steam_api64.dll`, `libsteam_api.so` or `libsteam_api.dylib`. Do not commit it to a public
   repository, and never send it to the engine's.
2. Depend on `euc_platform` with `features = ["steam"]` in the client crate only. A server takes `steam-server` instead
   ([Find and join a game](joining.md)).
3. Put the library beside the executable, and into packages with the packager's `--runtime`.

```rust
use euc_platform::steam::{SteamDesc, SteamStart, SteamStore};
use euc_platform::{LocalStore, PlatformServices, ServiceEvent};

let store: Box<dyn PlatformServices> = match SteamStore::start(&SteamDesc::new(MY_APP_ID)) {
    Ok(SteamStart::Ready(steam)) => steam,
    // Steam is starting the game again: leave now.
    Ok(SteamStart::RestartingThroughSteam) => return Ok(()),
    Err(e) => {
        eprintln!("playing without Steam: {e}");
        Box::new(LocalStore::for_app("my-game")?)
    }
};
```

While developing, set `restart_through_steam: false`, and tell Steam the app id yourself with a `steam_appid.txt` in
the folder you run from. The engine never writes or ships that file, and neither should your package.

## Each frame

```rust
let mut news = Vec::new();
store.pump(&mut news);
for event in news {
    match event {
        ServiceEvent::Overlay { open } => game.pause(open),
        ServiceEvent::ScorePosted { result, .. } => { /* Ok(posted) or Err(why) */ }
        ServiceEvent::Scores { request, result } => { /* a page of the board */ }
        _ => {}
    }
}
```

| Need | Use |
|---|---|
| Unlock an achievement | `store.unlock_achievement("ACH_FIRST_WIN")` |
| Keep a file in the cloud | `write_cloud_file`, `read_cloud_file`, `delete_cloud_file`; names are lower case |
| Post a score | `post_score("Best wave", 31)`; the board keeps each player's best |
| Keep details with a score | `post_score_with("Best wave", 31, &[kills, seconds])`, up to 64 whole numbers; read them in `ScoreEntry::details` |
| A new board each day | `declare_board("daily-2026-12-26", ScoreOrder::HighestFirst, ScoreDisplay::Number)`, then post to it |
| Open the store page | `open_overlay(OverlayPage::Store(app_id))`; also `Achievements` and `Friends` |
| Read a page of a board | `read_scores("Best wave", ScorePage::Ranks { first: 1, count: 20 })`, or `AroundPlayer`, `Friends` |

Make a leaderboard on the Steamworks site, or let the game make it with `declare_board` before it first uses it. A
board that exists on Steam keeps the order it has; `LocalStore` goes by the last order it was given. Steam lists a board that a game made on its community pages only once you give
it a Community Name on the site. `LocalStore::with_board` gives the stand-in an order too. What `LocalStore` keeps is never sent to Steam later.

Steam takes 10 scores in 10 minutes from a player, so post at the end of a run, not on every kill. The engine keeps
the rest and sends them when Steam will take them; `scores_waiting()` says how many wait and for how long, for a line
such as "Your score is sent in 4 minutes". Scores that still wait when the game closes are not sent: keep each one in
your save until its `ScorePosted` arrives, and post it again at the next start.

`open_overlay` fails with `Refused` when the player has the overlay off, and `LocalStore` has none (`Unsupported`), so
keep a web link to fall back on.

## Or let Steam copy the saves folder

Steam's Auto-Cloud can copy your save files with no code. `known_dir(app, KnownDir::Saves)` lies under folders it
can watch: `%APPDATA%/<app>/Saves` on Windows, `~/Library/Application Support/<app>/Saves` on macOS and
`~/.local/share/<app>/saves` on Linux, with a small s. Set each up on the Steamworks site. Use Auto-Cloud or cloud
files for a given save, not both. `LocalStore` keeps its own files outside that folder.

## Who the player is, and add-ons

| Need | Use |
|---|---|
| Whether the player owns an add-on | `check_entitlement("480123")`, the add-on's app id |
| Prove who the player is to your online service | `sign_in_token("my-service")`; the answer is `ServiceEvent::Join(JoinNews::Ticket { .. })`. Your service checks it with the store |
| Find servers, join friends, get into a server with no service | [Find and join a game](joining.md) |

A ticket or token is a secret: send it only to the one it was asked for, and never log it.

## Not built yet

Steam's on-screen keyboard (UI-49).
