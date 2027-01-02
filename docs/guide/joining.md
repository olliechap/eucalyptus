# Find and join a game through a store

How do players find a server, join a friend, or get in with no account but their Steam one?

A game connection starts from a connect token. With online services, they hand it out. With none, as on a server that
a player runs, the server makes it itself for a player the store vouches for. The player's game sends a ticket from
the store, the server has the store check it, and the token comes back. Both go over the store's own messages, which are
encrypted and say who sent them.

**Tested against a fake Steam library only; it has never run against Steam.** Set Steam up as in [Stores](stores.md)
first. Everything here also runs without Steam, in one process, with `LocalTown` (see "Try it without Steam").

## Let the player pick a server

```rust
use euc_platform::joining::{JoinAsk, JoinNews, JoinTarget, ServerQuery};
use euc_platform::{PlatformServices, ServiceEvent};

let search = store.find_servers(&ServerQuery { not_full: true, tags: vec!["duel".into()], ..Default::default() })?;

// In the events of `store.pump`:
ServiceEvent::Join(JoinNews::Servers { request, found, done }) if request == search => browser.add(found, done),
```

They come in parts while the store asks around. Each `ListedServer` has a name, map, players, tags, ping, whether it
needs a password, and the `JoinTarget` to join. **All of it is what the server says of itself.** Show it as text, and
treat a count of players as a claim.

## Friends and lobbies

| Need | Use |
|---|---|
| "Join game" on a friend | `set_joinable(Some(target))` while in a match, `None` after |
| A line beside the player's name | `set_presence("In a duel, round 3")` |
| A lobby to gather in before a match | `make_lobby(LobbyKind::Friends, 8)`, then `lobby_members`, `set_lobby_data`, `lobby_data` |
| Invite friends | `invite_to_lobby(lobby)` |
| Send a lobby to a server | its owner calls `set_lobby_server(lobby, target)`; each member hears `JoinNews::LobbyServer` |
| Find public lobbies | `find_lobbies(&LobbyQuery { .. })` |

A friend who accepts an invite or presses "Join game" makes `JoinNews::JoinAsked(ask)`. If the game was not running,
the store starts it with the invite on the command line: read it with `JoinAsk::from_args(std::env::args())`. **Ask
the player before you leave a match or connect**, for an invite and for a lobby's server: the address in it came from someone else.

Lobby data, names and presence are read by strangers, and written by them: no passwords, and never run what you read.

## Join: the client

```rust
use euc_direct_join::{DirectJoin, JoinStep};

let mut join = DirectJoin::start(&mut *store, target, PROTOCOL_ID, &password, now)?;

// Each frame: first the store's news, then the join.
store.pump(&mut news);
for event in news.drain(..) {
    if let ServiceEvent::Join(news) = &event {
        join.news(&mut *store, news);
    }
}
match join.poll(&mut *store, now) {
    JoinStep::Waiting => {}
    JoinStep::ComeIn(token) => net = Some(NetClientLoop::connect(desc_with(*token), input)?),
    JoinStep::Failed(why) => menu.say(&why.to_string()),
}
```

`now` is the clock the endpoint is polled with. Keep `join` until the player leaves, and then call `join.leave(&mut
*store)`: the ticket stands for their stay. `JoinFailed` says what to tell them: full, banned, a wrong password, another
version of the game, or a computer clock that is too far ahead.

## Join: the server

Take `euc_platform` with the `steam-server` feature in the server crate, never `steam`. Steam's library has to hear the
app id from outside the program, so call `euc_platform::steam::run_with_app_id(MY_APP_ID)?` first in `main`:
it starts the program again with the id where Steam looks. Without it, `start` fails. For a server that players run themselves, [`euc_server::hosted`](hosted-server.md) does all of this.

```rust
use euc_direct_join::{DeskDesc, DirectJoinPlugin, JoinDesk};
use euc_platform::joining::ServerListing;
use euc_platform::steam::{SteamServer, SteamServerDesc};
use euc_platform::StoreKind;

let mut steam = SteamServer::start(&SteamServerDesc::new(MY_APP_ID, game_port, query_port))?;
steam.set_listing(&ServerListing { name, map, max_players: 100, password: !password.is_empty(), ..Default::default() })?;
steam.set_listed(true);

let desk = JoinDesk::new(DeskDesc {
    protocol_id: PROTOCOL_ID, store: StoreKind::Steam, max_players: 100, password, token_s: 30, timeout_s: 10,
})?;
let mut desc = EndpointDesc::server(PROTOCOL_ID, layout, desk.endpoint_key());
desc.public_addrs = vec![JoinDesk::public_address()];
// Make the host with an endpoint from `desc`, then:
let plugin = DirectJoinPlugin::new(host.endpoint().clone(), host.events().clone(), host.poll_time().clone(), desk);
host.app_mut().add_plugin(&plugin)?;
let desk = plugin.handle();

host.run(&mut clock, &stop, |_| {
    steam.pump(&mut steam_news);
    desk.pump(&mut steam, &mut desk_news);
});
desk.desk().close(&mut steam);
```

- `desk.desk().player(connection)` says who a connection is, as a `PlayerIdentity`. Key saves, scores and bans on it.
  It is never an account of the online services.
- `ban(player)` keeps them out and sends them away. It also covers a player who was lent the game by the one banned.
  `bans()` lists them for a file of the operator's: write each with `to_string()`, and read it with `parse()`.
- `set_password` and `set_max_players` change who may come from then on. Guesses at the password are limited.
- `desk_news` counts who was let in, refused and sent away, and names nobody. Keep store ids out of logs.
- When Steam is out of reach, players stay and new ones are told to try again.
- The server needs its game port and, for the list, the query port open. To be joined from outside a home network, the
  operator forwards both.
- An unnamed server has a new id at each start. With an `AccountToken` from the store's site it keeps its id, so favourites
  find it again. The token is a secret.

**Tell your players that joining a server shows its operator their network address.** Every direct connection does. A
route through the store's relay, which hides both addresses, is not built yet (TRAN-55).

## Try it without Steam

```rust
use euc_platform::{LocalStore, LocalTown};

let town = LocalTown::default();
let mut server = town.open_server("euc1/9/127.0.0.1:7777".parse()?);      // instead of SteamServer
let mut store = LocalStore::for_app("my-game")?.in_town(&town, StoreId(5)); // one for each player
```

The server, the players and the desk then run in one process. `town.refuse(player, why)` and
`town.set_reachable(false)` show what the game does when the store says no or is away. Lobbies have no stand-in.

## Common mistakes

- Joining twice at once. One `DirectJoin` at a time: `leave` the first before you start the next.
- Reading `events()` before the plugin: it runs right after the endpoint's poll, and takes out connections that no token
  of its own made. Put your own callback later in the frame than order 1.
- Turning on `steam` in a server crate. `xtask check-server` refuses it.
