# Status

## Where things stand (28 December 2026)

The owner plans to launch Ardora with three to five bots on a 4 GB machine.
See [how to start with three](DEPLOY.md#settings) and the
[order of work in issue #75](https://github.com/davideluque/ot-player-ai/issues/75).
The version chosen for the owner's server is commit `c91a3dd`: it played the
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
- **Two hours with 15 bots, 28 December.** One died, none twice at the same
  spot. They fled 73 times (187 in the first such round), 28 of those with more
  than 80 % of their health. No crash, 242 MB. Free to fight, they
  went for a new monster after 0.7 seconds.
- **Cornered (#184).** In those two hours two mages, penned in with hardly any
  mana, killed what stood in their way and got out.
- **Lost connections (#158).** Five bots were cut off at once, three times.
  After a short cut all were back within 11 seconds. When nobody was let in for
  90 seconds, all were back at most 77 seconds after that. After a third
  cut a minute later one took 203 seconds and one was not back in time. Since
  then a bot asks about every 20 seconds while its character may still stand
  in the game (#185); that has not been tried with a real cut.

## What is not perfect

- Bots collect food without a limit. In the end they can hardly carry
  anything else: about half of what they reach for in a body is refused, and
  an archer cannot buy enough spears. Being changed.
- A bot out of mana or ammunition still flees again and again, also in good
  health (#118).
- A bot learns only by trying which monsters its weapon or spell cannot hurt
  (#153).
- A cornered bot under heavy blows waits four seconds before it fights back.
  Being changed.
- Fights and thefts between players are rare on purpose. They are tested, but
  no round so far has shown one (#112).
- An errand that gets nowhere is given up after some minutes. Three failures in
  a row show in `otbot status`. Nobody is alerted automatically (#95).
- The levels in `otbot dangers` are estimates.
- Other programs can slow the machine enough that few bots play.
- A hurt, penniless bot without mana potions needs another bot to bring food.
- So far we've only seen bots give a hurt friend a potion or leave a hunt at a
  real player's request in tests.
