# Status

| Milestone | State |
|---|---|
| 1. One bot logs in, stays online, walks, talks, logs out | works on the simulated server and on a private copy of the real server; the shared test server is next |
| 2. Five bots live in town | not started |
| 3. Hunting | not started |
| 4. Join and help a player | not started |

## Done

- `ot-protocol`: framing, XTEA, RSA, Adler-32, login, every game packet a plain 8.60 client can receive from TFS, and the packets a player sends. Tested against a simulated world (map descriptions, steps and floor changes round-trip exactly).
- `ot-data`: the item table (`items.otb`) and the server's chat word filter.
- `ot-sim`: a tiny game server for tests, with walls, a teleport, pings and a logout it can refuse.
- `ot-bot`:
  - Senses: the map in view, creatures, own stats, inventory, containers and events, built only from what the server sends.
  - Movement: step-by-step walking around what the bot sees, with refused steps and timeouts handled. Like the server's own path finder, it never walks over teleports, stairs or fields by accident.
  - Voice: human typing delays, at most one line every 3 seconds, nothing the server's word filter would block.
  - Mind: needs, scored goals with commitment, and plans, all described in `behavior/*.toml` and checked at startup.
  - Program: `otbot start | stop | status | reload | check`, slow one-at-a-time logins, at most `max_online` bots, reconnect with backoff, a wrong password is never retried, every bot logs out when the program stops.

## Known limits

- A bot that is being attacked cannot log out (the server refuses). On stop it keeps asking for 75 seconds, then closes the connection, and the server removes the character once the fight ends. Walking away from danger comes with milestone 3.
- Bots see only the screen around them. Places (depot, shops), the full map and long routes come with milestone 2.

## Next

- Milestone 2: read the map and NPC files, generate places with spots to stand on, town-life goals, greetings and chat manners, five bots with their own routines.
