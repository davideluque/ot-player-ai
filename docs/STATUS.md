# Status

| Milestone | State |
|---|---|
| 1. One bot logs in, stays online, walks, talks, logs out | in progress |
| 2. Five bots live in town | not started |
| 3. Hunting | not started |
| 4. Join and help a player | not started |

## Done

- `ot-protocol`: framing, XTEA, RSA, Adler-32, login, every game packet a plain 8.60 client can receive from TFS, and the packets a player sends. Tested against a simulated world (map descriptions, steps and floor changes round-trip exactly).

## Next

- `ot-bot` core: connection, senses and memory, the plan engine, start/stop/status commands.
