# Status

**What comes next is in the GitHub issues.** Issue #75, "Order of work", is pinned. Take
the first open one, close it with a short result, read the list again. Ideas for later
are in #74.

## Where things stand (27 December 2026)

**The goal is the launch of the server "Ardora"** for its owner and a few friends, with 3
to 5 bots on a machine with 4 GB. The owner does the launch.

| | |
|---|---|
| Hunting by level and courage (#94) | done |
| Back after a restart of the server (#68) | done: announced restart, all six bots out before it and back within two and a half minutes |
| On the new, small machine (#101) | rehearsed with 3, 5 and 10 bots beside the server on 4 GB and two processors: about 230 MB for the bots, 2 GB for everything, a sixth of one processor |
| Eight hours in one go (#72) | done with 15 bots: no crash, a restart of the server on the way, 240 MB, 11 bots in the game on average and 3 at the lowest moment; seven deaths |
| Running away less, reacting like a person (#148) | done: two hours with 15 bots, 67 flights where it had been 187 in the same time, a new monster noticed after typically 0.8 s |
| A cornered bot stops hitting what its weapon cannot hurt (#154) | done: two hours with 15 bots without a death; penned in by skeletons on purpose, three of three found the one monster they could kill, before that none |
| Whatever comes next | the open pull requests, one after the other; `main` plays two hours after every two or three of them |
| Fights with players and thieves as in the real Tibia (#112) | after the launch work |

Living in a town, friends and rivals, hunting in groups, small talk in English and
Spanish, boats between cities: all built. The format to learn from recordings exists
([learning-format.md](learning-format.md)); nothing acts on it yet.

The bots play on a Canary server. The older profile for an 8.60 server (`tfs-860`) and
its tests stay.

## What is not perfect

- After a lost connection a bot waits for more than a minute before it logs in again, and its
  character stands there without help (#158). Log the bots out before the server stops.
- An archer without arrows or spears runs from everything on the way home (#118).
- A bot that gets nowhere for a reason nobody has thought of may stay at it for long (#157).
- A mage casts spells at monsters that take no harm from them, and picks hunting places without
  thinking of its weapon (#153).
- Nobody is told when the bots are in trouble: somebody has to look at `otbot status` (#95).
- The levels in `otbot dangers` are estimates.
- As a service: the start after a reboot of the machine is untested.
- The load brake is careful and also reacts to other programs on the machine: then few bots play.
- Somebody idle in the only doorway can shut a bot in for half an hour (#74).
- A hurt, penniless bot without mana potions needs another bot to come by with food.
- Seen only in tests, not in the game: a potion for a hurt friend, a stop in the middle of a
  fight that does not end, and leaving a hunting place when a real player asks.
