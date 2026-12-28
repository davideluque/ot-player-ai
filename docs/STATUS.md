# Status

## Where things stand (28 December 2026)

The owner plans to launch Ardora with three to five bots on a 4 GB machine.
See [how to start with three](DEPLOY.md#settings) and the
[order of work in issue #75](https://github.com/davideluque/ot-player-ai/issues/75).
The version chosen for the owner's server is commit `45d83c1`: it played the
last clean round.

The bots play on Canary. We also keep the older `tfs-860` profile and its tests.
Bots can [record play](learning-format.md#recording-the-bots).
`otbot learn FILE...` finds habits and routes. These do not yet change how bots play.

## What we tried

- **Small machine (#101).** With 3, 5 and 10 bots beside the server on 4 GB
  and two processors, the bots used about 230 MB and a sixth of one processor.
  Everything together took about 2 GB.
- **Server restart (#68).** All six bots left before an announced restart
  and were back within two and a half minutes.
- **Eight hours (#72).** With 15 bots and one server restart, the program used
  240 MB and never crashed. There were 11 bots online on average, three at
  the lowest point and seven deaths.
- **Two hours with 15 bots, twice on 28 December.** One died each time, none
  twice at the same spot. They retreated from a fight 31 times in the first
  round and 20 times in the second. No crash, 242 MB. Free to fight, they
  went for a new monster after 0.7 seconds.
- **Less food (#187).** With at most 12 pieces of food taken along, 19 % of what
  bots reached for in a body was refused in the second round, 58 % in the first
  (without two bots that began with full backpacks). Archers can buy spears again.
- **Cornered (#184).** In the first of these rounds two mages, penned in with hardly any
  mana, killed what stood in their way and got out.
- **Lost connections (#158).** Five bots were cut off at once, three times.
  After a short cut all were back within 11 seconds. When nobody was let in for
  90 seconds, all were back at most 77 seconds after that. After a third
  cut a minute later one took 203 seconds and one was not back in time. Since
  then a bot asks about every 20 seconds while its character may still stand
  in the game (#185); that has not been tried with a real cut.

## What is not perfect

- A bot that can hardly carry any more goes on reaching for loot, and does not
  see the gold in a bag inside its backpack (#190). Over days every bot that
  loots gets there.
- A mage out of mana goes home and runs from every monster on the way, also in
  good health (#118).
- Where two shopkeepers stand side by side, a bot may leave without buying (#118).
- A bot learns only by trying which monsters its weapon or spell cannot hurt
  (#153).
- Fights and thefts between players are rare on purpose. They are tested, but
  no round so far has shown one (#112).
- An errand that gets nowhere is given up after some minutes. Three failures in
  a row show in `otbot status`. Nobody is alerted automatically (#95).
- The levels in `otbot dangers` are estimates.
- Other programs can slow the machine enough that few bots play.
- A hurt, penniless bot without mana potions needs another bot to bring food.
- So far we've only seen bots give a hurt friend a potion or leave a hunt at a
  real player's request in tests.
