# Status

**What comes next is in the GitHub issues.** Issue #75, "Order of work", is pinned. Take
the first open one, close it with a short result, read the list again. Ideas for later
are in #74.

## Where things stand (27 December 2026)

**The goal is the launch of the server "Ardora"** for its owner and a few friends, with 3
to 5 bots on a machine with 4 GB. The owner does the launch.

| | |
|---|---|
| Hunting by level and courage (#94) | built; two hours on the running server are still owed |
| Back after a restart of the server (#68) | done: announced restart, all six bots out before it and back within two and a half minutes |
| On the new, small machine (#101) | rehearsed with 3, 5 and 10 bots beside the server on 4 GB and two processors: about 230 MB for the bots, 2 GB for everything, a sixth of one processor, no pause over 2 ms |
| Eight hours in one go (#72) | not done yet; the longest run so far is 3 hours with 15 bots, without a fault |
| Fights with players and thieves as in the real Tibia (#112) | after the launch work |

Living in a town, friends and rivals, hunting in groups, small talk in English and
Spanish, boats between cities: all built. The format to learn from recordings exists
([learning-format.md](learning-format.md)); nothing acts on it yet.

The bots play on a Canary server. The older profile for an 8.60 server (`tfs-860`) and
its tests stay.

## What is not perfect

- Nobody is told when the bots are in trouble: somebody has to look at `otbot status` (#95).
- The levels in `otbot dangers` are estimates.
- As a service: the start after a reboot of the machine is untested.
- The load brake is careful and also reacts to other programs on the machine: then few bots play.
- Somebody idle in the only doorway can shut a bot in for half an hour (#74).
- A hurt, penniless bot without mana potions needs another bot to come by with food.
- Seen only in tests, not in the game: a potion for a hurt friend, a stop in the middle of a
  fight that does not end, and leaving a hunting place when a real player asks.
