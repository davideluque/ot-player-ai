# Status

## Where things stand (27 December 2026)

The owner plans to launch Ardora with three to five bots on a 4 GB machine.
See [how to start with three](DEPLOY.md#settings) and the
[order of work in issue #75](https://github.com/davideluque/ot-player-ai/issues/75).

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
- **Hunting (#94, #148).** Bots choose by level and courage. In two hours
  with 15 bots they fled 67 times, down from 187. They typically noticed a
  new monster in 0.8 seconds.
- **Cornered (#154).** In two hours with 15 bots, none died. Penned in by
  skeletons, three out of three found the one monster they could hurt.
  Before the change none did.

## What is not perfect

- A dropped connection can leave a character helpless (#158). On Canary the
  first wait starts at five seconds in a fight, eight otherwise. On TFS it
  starts at 70 seconds. Random delays, earlier failures and the login queue
  can all add time.
- An archer out of ammunition can walk past weak monsters while making headway
  but flees greater danger (#118).
- A mage may cast spells at monsters they cannot hurt and pick a hunting place
  without considering their weapon (#153).
- A blocked doorway can still hold a bot up. After roughly two to six minutes
  without progress it gives up the errand. Three failures in a row show in
  `otbot status`. Nobody is alerted automatically (#95).
- The levels in `otbot dangers` are estimates.
- Other programs can slow the machine enough that few bots play.
- A hurt, penniless bot without mana potions needs another bot to bring food.
- So far we've only seen bots give a hurt friend a potion, stop during an
  endless fight or leave a hunt at a real player's request in tests.
