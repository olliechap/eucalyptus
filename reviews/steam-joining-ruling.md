# Finding and joining through a store: ruling

Decision Maker (delegated), 2027-01-02. Covers PLAT-47, PLAT-54, PLAT-55 and ONLN-34. The design was approved with
changes before the code was written. A second pass on the code is at the end.

**Design.**
1. Two calls: `session_ticket(server)` for game servers, `sign_in_token(service)` for services.
2. `steam-server` is a feature of its own, for a dedicated process, and never turns on `steam`. `check-server` tests it.
3. The server mints the connect token itself, over the store's messages.
4. A store's relay is a later package (TRAN-55).
5. The join code is a store-neutral crate, `euc_direct_join`, layer 3, shared, over two small traits. `layers.ron` may list it.
6. A person reviews the join code and the `unsafe` code before `done`.

**Required, identity.** A client id is random for each join. The store's id goes in the token's sealed user data, under a
version byte of its own, and never becomes an account id. Games and bans read one `PlayerIdentity` on both ways in.

**Required, joining.** The ticket names the server. The id that is checked is the message's sender. Mint only after the
store's last word. Look at size, version, rate, ban, place and password in that order before asking the store. Limit each
player and all together. Keep a place while a check runs. End the store's session on refusal, timeout, an unused token and
a disconnect. A rejoin replaces the old connection first. The client keeps its ticket until it leaves. With the store
away, refuse new players and keep the ones inside; send one away only on a plain "not valid".

**Required, addresses and keys.** The answer carries no address, and the client fills in the one it chose. The token key is
random for each process, and never in settings or logs. The answer has the server's time, and a clock too far out has an
error of its own. Passwords are compared in constant time, guesses are limited, and no password is logged or listed.

**Required, strangers and privacy.** Names, maps, tags, lobby data and join strings are hostile text. An invite never joins
without the player's yes. Listed counts are claims. Store ids and addresses stay out of telemetry and info logs. The guide
says that a direct join shows the operator the player's address. A ban also covers the owner of a lent game.

**Costly to change later:** `PlayerIdentity`, the user data's version, the join message's version byte, the tag and
join-string formats, and the keys of a ban file.

**For a person to check:** that the store's messages are encrypted and name their sender truly (Valve says so of its relay,
and its page on these messages does not repeat it); an unnamed server's id from one start to the next; whether a server
with a closed query port is listed; the C++ object of the server list on each system; how a server process is told its app
id without `steam_appid.txt`; what the relay does with 1,200-byte packets.

## The code

Decision Maker (delegated), 2027-01-02, from reading the code; nothing was built or run by the ruling. **Accepted with changes**, all
made. The edits to `layers.ron` and `allow.ron` are accepted.

1. The owner in a ticket's answer was read 4 bytes too far on Windows, so no player could have joined a Windows server.
2. A refusal without an owner made a ban on a lent game's owner miss the player. Only a yes sets the owner.
3. A clock set back an hour locked everyone out for that hour. Limits and waits longer than they can be now end.
4. Other players' names came through as written. They are cut and cleaned like all other text.
5. An example held the id of a real account.
6. The guide named a call that does not exist, left out how Steam hears the app id, and was wrong about two joins at once.

**Also done, from its optional list:** fixed numbers for the reasons of a refusal, `Busy` as a reason of its own, "the store
is away" when it loses the player during a check, no address in `JoinTarget`'s `Debug`, one more hidden character, a null end to the
filter list, and a plainer list of what was checked. **Not done:** the server does not close the store's message sessions
itself. Whether Steam ends idle ones is for the same person check.

**More for a person to check:** whether Steam can still deliver an old ticket's answer after its check was ended, since an answer
names only the player; and whether Steam repeats requests to talk past the 64 taken at once.
