# Status

| Milestone | State |
|---|---|
| 1. One bot logs in, stays online, walks, talks, logs out | works on the simulated server, on a private copy of the real server (five bots), and on the shared test server (one bot) |
| 2. Five bots live in town | done: works on the simulated server, a private copy of the real server and the shared test server |
| 3. Hunting | done: on the simulated server, on a private copy of the real server (an hour with five bots) and, since 2026-12-24, on the shared test server. Bots go out to a ground that suits them, fight (blade, wand or bow), heal, run when they must, take gold, food and what a shop near them pays for, eat, come home, sell and buy food, potions and arrows. Each has a temperament and remembers who helped and who hurt it. Since then the gaps of that milestone were closed on the private copy: stairs, ladders and doors, getting back on its feet after a death, and savings at the bank (see "Milestone 3, the gaps" below). |
| Between 3 and 4: what playing with the bots showed (outfits, a calmer day, things on the floor, `otbot online`) | done and merged; each seen on a private copy of the real server; on the shared test server since 2026-12-24 (see the handover) |
| After the handover: the poor archer, and the others who run out of what they fight with | done: arrows by the quiver or not at all, spears for the trip, a mage's mana; seen on a private copy of the real server but for the two things named under "Since the handover" |
| Not tied to one game version or server | done |
| The read-only HTTP API (issue #37) | done: seen on a private copy of the real server |
| The real Tibia world: bots on a Canary server | the bots' home since 2026-12-25: real names, nine cities and the boats between them; still to be seen there: the quiver, and that a bot fighting back gets no skull |
| 4. Join and help a player | done: on the simulated server and seen on a private copy of the real server; on the shared test server since 2026-12-24 (see "Milestone 4: going along with a player") |
| Hunting together (issue #33) | done, on the shared server since 2026-12-25 00:09 UTC |
| 5. A long life (issue #16) | under way: better equipment, attack spells, a diary and own hours are built; the long run is still owed |
| 6. Relationships (issue #17) | first version built and tested on the simulated server; not yet seen on a real one (see "Friends, partners, rivals") |
| 7 and 8 | not started |

## Where the work stands (2026-12-25, afternoon)

**All work is for the Canary server now**, by the owner's decision; milestones and
next steps count there. The old shared 8.60 server is parked:

- Its five bots logged out at 12:18 UTC and stay off. Their memory, log, events,
  the exact build, its behavior files and configs are kept outside the
  repository, with a page on how to start them again.
- The profile `tfs-860` and its tests stay as they are: the program is tied to
  neither server (`crates/ot-bot/tests/neutral.rs` watches that).

**On Canary:**

- **Real names.** The characters were renamed on the server while they were
  offline. `was = "Old Name"` in the bots file moves a bot's memories, diary,
  friendships, voyages and looks along at the next start (a copy of the memory
  file is made first), and what was drawn from the old name stays the same.
- **The whole world.** Bots live in nine cities and take boats between them, for
  a reason: hunting, shopping, a friend, curiosity, or to go home. See "Boats
  between the cities" below.
- **More bots:** in steps up to 20, measured after each (machine and the server's
  answer times).

Stopping bots in the middle of a fight leaves their characters in the game for
minutes. Before a stop: `otbot online 1`, wait until they have gone home, then
`otbot stop`.

**Next, in this order:**

1. The bots up to 20, in steps.
2. The long run, now on Canary: at least four hours with the newest build; count
   stuck, standing still, deaths, repetition, money and items; fix the biggest
   causes; run again. Medium.
3. Does the archer refill its quiver, and does a bot that fights back get no
   skull. Small.
4. Still to be seen live: buying better equipment, a potion for a hurt friend,
   making way in a tunnel. Small.
5. Milestones 6, 7 and 8 (issues #17, #18, #19). Large.

### Boats between the cities

- **Which cities.** A town is fit to live in when it has a depot, a bank, shops,
  something to hunt and a boat that leads back: a list in the profile. Thais,
  Carlin, Venore, Ab'Dendriel, Edron, Port Hope, Liberty Bay, Ankrahmun and
  Svargrond on this server. Left out: Darashia, Yalahar, Roshamuul, Krailos and
  Rathleton (nothing to hunt within reach, or no boat without a quest), Issavi
  (three grounds), Kazordoon (no boat).
- **What is local follows the bot.** Bank, depot, shops, hunting grounds, and what
  loot is worth, are those of the city it is in.
- **Never stranded.** Only passages anybody can buy count, and only those from
  which boats lead back. A bot sails only to a city where it could hunt, and with
  the fares there and back and some gold to spare. Abroad it keeps the fare home
  out of what it spends on things that can wait. A death takes it to its home
  temple, which on the server is its home city.
- **When.** At home for 3 to 12 hours, then away for 2 to 7, drawn anew each
  time; `behavior/travel.toml`.

## What the shared bots taught us (2026-12-25)

The last run on the shared server, 00:08 to 12:19 UTC, five bots, a build of `main`
from #54. Counted from its log and events.

| Bot | Level | Hunting | Gold picked up | Ran for it | Deaths |
|---|---|---|---|---|---|
| Aldric Vane | 81 to 90 | 8.0 h | 5279 | 0 | 0 |
| Joren Pike | 62 to 79 | 7.0 h | 3871 | 7 | 0 |
| Tobin Oakes | 73 to 84 | 6.9 h | 4428 | 0 | 0 |
| Sela Ashdown | 63 to 75 | 5.2 h | 2517 | 0 | 0 |
| Mira Tallow | 58 to 63 | 2.7 h | 785 | 18 | 0 |

What held: no deaths, no unreadable packets, and everybody came back by themselves
after the server's daily save. In the day before there were three deaths: Mira, Sela and Joren, once each.

What to use in the work ahead:

1. **The mage's hunts break off.** Eleven times Mira's hunt "no longer applied",
   often within five minutes of setting out, and eight of those times it then ran from
   something at 69 to 98% health. No other bot had this. Once, at 09:58, the hunt
   broke off 16 seconds after a login. A guess, not checked: the bot forgets that
   its mana is spent (`spent` in `brain/mod.rs` is cleared while it settles in after
   a login, and while food will not mend it), sets out, and remembers on the way.
   Log the mana when a hunt breaks off, then fix it.
2. **Healing empties the mage.** In one hunt it said `exura vita` every 20
   seconds, ten times, and was out of mana after four minutes. Look at
   whether a cheaper spell or another ground would do.
3. **Spears end hunts early.** Four of Joren's twelve hunts ended with "little left
   to throw", after 9 to 39 minutes. #59 lets throwers keep more spears; compare.
4. **Hunting together falls apart easily.** Of eight invitations five were
   accepted; in three of those five hunts the leader went on without the other. Hunting
   together also left no bond in the memory file: food for milestone 6 (#17).
5. **Things about the world are learned again and again.** Bots asked the
   Guild Banker, who keeps no accounts for them, seven times. What a shop or bank
   does not do could be kept in the memory file.
6. **Logging out can be refused** for more than a minute after a fight (one of five at the
   end). Anything that stops bots has to allow for it.

These numbers are also the yardstick for the long run on the private copy.

## Since the handover

The owner's second brief sets the order of work: the poor archer; NPCs that
do not answer; a read-only HTTP API for a dashboard (issue #37); bots that may
defend themselves against real players; milestone 4; hunting together;
milestones 5 to 8. One rule came in between and goes before all but the
first: the bots must not be tied to one game version or server (neutral
brain, world and memory; each protocol version and each server's data files
behind an interface; one profile in `config.toml`).

### The poor archer, and the others who run out (done)

What a bot shoots or throws away is bought for a whole trip or not at all,
and a bot goes home before the last of it is gone:

- **Arrows by the quiver.** `ammo` under `[pack.supplies]` is what an archer
  likes to leave town with (300), `ammo_least` the fewest worth buying for
  (150). With money for less it buys none, keeps to spears, which cost a
  tenth of that for each throw, and saves. An empty quiver is still something
  it goes for at once, but only when what it may spend pays for a quiver, and
  never with its last coin. A quiver is bought in several deals of a hundred.
- **Spears for the trip.** An archer with few arrows carries spears as well
  and goes on with them when the arrows are shot. Spears break (3 in a
  hundred throws on this server): a bot with money buys twelve, a poor one
  three, and whoever is down to its last one counts as bare-handed: it ends
  the hunt ("little left to throw") where fists would not do, and walks home
  still armed.
- **First things first.** A bot with nothing to fight with keeps its coins
  for the weapon and buys no more food than it needs meanwhile. Nobody walks
  back to a shop at once for more of what it has just bought.
- **A mage's mana is its quiver.** A bot that fights with a wand ends its
  hunt with 15% of its mana left ("out of mana") and does not set out again
  before 90% is back, nor after coming into the game (it was half until
  2026-12-25: on Canary such hunts were over after 4 to 10 minutes). Below 3% it runs from what attacks it instead of
  standing off with a wand that does nothing. Nothing comes back without
  food on this server, so a mage short of mana with nothing to eat goes for
  food as the hurt do, and one with no money for it hunts on with the mana it
  has, for the gold that feeds it. A mage that makes do with spears buys a
  wand when it can pay for one.
- `otbot status` shows mana and what a bot holds ("holds:").

Seen on the private copy: the penniless paladin boxing for ten minutes
without buying a handful of arrows; three spears bought with his first 30
gold; with 300 gold twelve spears, eight hams and a potion, and still no
arrows; home from a hunt with eight spears left. Then, given a bow and 370
gold by hand (he had lost his bow dying): potions, 59 arrows in one deal (the
dev copy's quiver is 60, at least 30), spears and ham put away, bow and
arrows on, out hunting; five and a half minutes later the arrows were shot,
in the middle of a fight he put the bow away and the spears on, and hunted
on. For the mage: woken with 1 mana among monsters she ran at 73% of her
health; with 8% of her mana, no food and no money she asked the bank and then
hunted on with what she had; given 30 gold she bought four hams at once and
stayed in town, the hunt off her list, while she ate.

Not seen live: a hunt ended by "out of mana" (mana regenerates faster than a
cheap wand drinks it, so it takes a long fight with much healing; the unit
tests cover the rule), and the walk home with the last spear ("little left
to throw").

An archer shot about 15 arrows for each minute at the hunting ground, so the
shipped quiver (300, at least 150) is ten to twenty minutes of shooting and
costs 300 to 600 gold at 2 gold an arrow: a poor paladin lives on spears and
shoots a quiver now and then, when it has saved for one.

What went wrong on the way, for whoever tunes this: three spears are gone in
three to four minutes of fighting, and a paladin who threw his last one deep
in a cave died on the walk home. Hence the rule of the last spear.

Known limit: a mage with no mana at all, no food and no money still stands
off with a wand that does nothing. Fists would be the answer.

### Not tied to one game version or server

The owner's rule: brain, world and memory speak of creatures, items, saying,
attacking and trading, and know no message numbers and no 8.60 details. How
the program is cut for that, and what to write for another version or server,
is in [adding-a-version.md](adding-a-version.md). In short:

- `ot-game` holds the neutral words (`Report`, `Deed`, `Slot`, `Place`, ...)
  and the interfaces `Wire` and `Rules`. `ot-protocol` is the 8.60 wire.
- `ot-data` holds the picture of a server's data and the interface `Reader`;
  `ot_data::tfs` reads The Forgotten Server's files.
- `profile.rs` in the bot is the one file that names versions, readers and a
  server's own rules and words. `profile` under `[server]` in `config.toml`
  chooses all three (default `tfs-860`).
- `messages/8.60` holds 53 example messages as plain JSON; the 8.60 module is
  tested against them in both directions.
- `crates/ot-bot/tests/neutral.rs` fails when any of this is broken.

Nothing was meant to change for the bots, and this is how that was checked:
old and new wire code give the same bytes for every form of deed the bots
send and for about 34,000 reports; `otbot knowledge` prints the same 290
lines as before; one test pins every value of the rules. The build with the
new wire and words (part 1) ran for 50 minutes on the private copy without a
fault: hunting, looting, eating, spells, potions, shopping, the bank, a bow
put on in place of spears.

Not in the rules yet: where stairs and ladders come out, how doors open, and
that houses are closed to strangers. These are still written into the bot's
knowledge of the map.

### NPCs that do not answer (done, one cause open)

It was mostly the bot. The server lets an NPC hear only players within 3 tiles
on the same floor, and an NPC nobody talks to strolls about. The bot decided to
speak from 3 tiles, waited a second, and spoke to an NPC that had stepped out of
hearing. An NPC talks with several players at once; nobody has to queue.

A bot now comes up to an NPC like a polite player (`brain/counter.rs`):

- it walks closer than the limit, and looks again at the moment it speaks;
- if the NPC has strolled off, it follows or waits a while;
- it lets somebody who is being served finish, up to 12 seconds;
- it asks for the wares only after the welcome;
- when an answer or the shop window does not come, or the window shuts before
  the deal is done, it greets again, three times at most, and then the log
  says why it gave up ("gets nowhere with Lector: it does not greet back").

Before: 9 failed talks in about 180. After: none in the talks seen so far on the
private copy, too few yet to call the rate zero.

Open: in 4 of those 9 the shop window went away about a second after "trade". The
server's scripts do not explain it, eight talks by the test player did not show
it, and neither did the new version. The bot now asks again when it happens and
writes "asks Lector again: the window closed", and "closes the shop's window"
when it was the bot itself: the two lines together will tell the cause.

One thing on the server's side may be meant so: between 3 and 5 tiles an NPC
ignores a player it is still in conversation with, without saying goodbye.

### The read-only HTTP API (issue #37, done)

[docs/api.md](api.md) describes it; `crates/ot-bot/src/api/` is all of it.
`[api]` in `config.toml` switches it on; it is off by default and has no setting
for any address but 127.0.0.1.

- The bots' side (`watch.rs`) compares and drops notes into a queue that never
  makes it wait. A lost note only means that everything is told afresh.
- The model (`model.rs`), the event file (`events.jsonl` in the runtime folder,
  the last 1000) and the readers (`http.rs`) live in a thread of their own.
- `otbot fake` (`fake.rs`) serves the same with invented bots.

Seen live on the private copy with five hunting bots: a picture put together from
the stream alone was the same as a fresh answer; no step told twice or missing in
between; about 50 ms from a step to its message; under 4 kB a second for a
reader. In the tests, 40 readers that never read a byte cost the bots nothing.

### Bots that defend themselves

`on_real_players` in `behavior/temperament.toml` has three values: `"off"`,
`"defend"` (strike back at a real player who attacks, only while they do) and
`"full"` (as bots treat each other; the owner's decision alone). Between bots
everything is allowed whatever it says.

`brain/duel.rs` is where a bot makes up its mind about a player who attacks it:

- It compares level (read from how fast the other walks: the server does not
  tell), health, who else is at it, friends in sight, whether it can fight and
  heal. It is off by up to a quarter either way, so mistakes happen.
- Much weaker: it calls for help and runs. Otherwise it mostly warns first, and
  if that does not help it fights or walks off, by temperament and courage. A
  fight that goes badly ends in running.
- In a safe place it asks why, heals and waits 15 seconds to 2 minutes.
- Whoever struck a player may not enter a safe place for a minute (the server
  shows an icon). Such a bot keeps away from the other until that is over.
- Six seconds without a blow that lands, and the other has stopped: so does the
  bot. (At first it was sixteen, and a test player was killed after giving up.)
- It remembers for ten minutes whom it has warned, and does not repeat itself.

Every decision is in the log and the API's events with its reasons.
Not there yet: helping a friend whom a player attacks, logging out to get away,
and reacting to skulls; those belong to milestone 6 (issue #17).

### Friends, partners, rivals (milestone 6, issue #17)

- `behavior/relations.toml` draws the lines; `brain/relations.rs` applies them to
  the score and the hunts in `memory.sqlite`, so they hold over a restart. Shown
  by `otbot status`, `otbot story` and the API.
- Hunting together, healing and presents now move the score as well.
- Partners and friends are asked first and always say yes. With a rival or an
  enemy a bot does not go along, hunt, talk or help. It never attacks one for it.
- `brain/rescue.rs`: a friend badly hurt by a monster is helped from town too. A
  fight a real player has a hand in is left alone.
- `brain/gifts.rs`: friends among the bots throw each other a few pieces of food,
  potions or ammunition. There is no trade window in this program. Never with a
  real player in sight; what is not taken the giver picks up again.
- In the log: "now thinks of", "helps", "gives", "got ... from", "hunts side by
  side with", "asks along", "does not hunt beside", "does not go along with".
- Not there: guilds, trades for something in return.

### Relationships that survive a restart, and who the bots are

- `crates/ot-bot/src/memory.rs`: friends, enemies and what is behind it (who
  helped, attacked, stole or killed, when and where; whom the bot went for
  itself) in `memory.sqlite` in the runtime folder. Bots think with what is in
  RAM; a thread of its own writes. A copy a day goes to `backups/`, seven are
  kept. Every row belongs to a world: `world` under `[server]` names it (the
  address if left out). Choose a new name when a world starts afresh.
- Feelings fade by half in 60 days; details go after 180 days.
- A theft counts only when the bot sees it: something it did not take is gone
  from the body of its own kill, open before it, and one player stands there.
- Seen: a bot attacked on the private copy, the program restarted, and the API
  said the same before and after, to the last letter.
- `gender` in the bots file is `"female"` or `"male"` and has to be there. The
  bot wears only outfits that fit, and the API's `sex` comes from it. A server
  offers outfits by the character's own sex, and no character can change that:
  a wrong one is corrected in the server's database, by whoever looks after it.

### The real Tibia world (under way)

The profile `canary-860` (docs/adding-a-version.md) is a second wire dialect,
a second reader of data files and a second set of rules. `tfs-860` stays the
default; what it knows of today's map is the same as before, byte for byte.

- **The map.** 17,863,222 tiles and 109,539 house tiles, 30 towns, 83,286
  monsters. A start takes 13 seconds and 623 MB of memory at most. 21,270
  stretches of floor (there is room for 65,535).
- **A home.** `[home.town]` in a behavior file keeps the bots in one town and
  its surroundings. `otbot knowledge` shows the ways from its temple to the
  depots, shops and banks, and which grounds suit whom: around Thais 48 for a
  character of level 8, 63 for a mage and 66 for a knight of level 20.
- **Crowded caves** showed three weak spots, all closed: a bot under attack all
  the time never looted; one surrounded on all sides ran on the spot without
  hitting back; an attack the server dropped without a word was never repeated.
- **One hour, one bot** (2026-12-24, 20:47 to 21:47 UTC). A knight went out
  from level 8 to the trolls north of Thais, held his ground for 45 minutes,
  took gold, meat and cheese from the bodies, ate, came home on foot at level
  16 with 769 gold, paid 669 into the bank and stood about in town. No
  unreadable packet, never stuck.
- **Three hours, five bots** (2026-12-24 22:01 to 2026-12-25 01:05 UTC). No
  deaths, no unreadable packets, no lost connections. Four bots went from
  level 8 to 18, 19 and 20, and from 16 to 24. The fifth, an archer without a
  quiver, stayed at level 8 and mostly stood about. All five took a break
  offline of 26 to 54 minutes; three were back before the
  run ended. At the end two were in a fight, so the server refused their logout and
  the program closed the connections. Three times a bot gave up on a plan, five
  times it did not find a shopkeeper at his place; each went on with something else.
- **What a shop does not deal in is learned.** One shopkeeper buys a tome only
  after a quest. The server's file says "buys", his window did not; the bot
  went to him again and again. Now the window counts for more than the file.
- **Bows** take their arrows only from a quiver in the shield hand on this
  server, not from the belt, and the owner keeps it that way. An archer buys a
  quiver before arrows, wears it, keeps it open to count what is left, and fills
  it up from the backpack with one kind at a time. The reader of the server's
  data says whether bows need one (`shoot_out_of_quivers`): today's server lists
  quivers among its items too and does not use them. Tested; not yet seen live.
- After a bot is killed hard and comes back, its first attack goes on
  (davideluque/otserver-canary#14, fixed and checked live).
- Characters begin with skills of 10, so fights with trolls are long at first.
- The profile and the bots for it have a config and runtime folder of their own,
  outside the repo, so today's bots are not touched.

### Hunting together

- Before a hunt a bot may ask others (`gather` in `behavior/hunting.toml`): idle
  ones in town, in good health and with all they need, at a level within two
  thirds of each other (the servers share experience only then), and not those it
  dislikes. It asks in a private message, and they answer when they have heard
  it; `sociable` in `behavior/company.toml` says how likely a yes is.
- Who fights hand to hand leads. A mage or an archer leads only others like it.
- They meet at the depot, form the server's party and share experience. Whoever
  goes along does so by the rules of milestone 4; the leader hunts as it would
  alone, stands still while somebody is behind, and gives up on them after a
  minute.
- The ground: its hardest blow must suit the weakest of them, but the time to
  bring the monsters down counts what all of them strike together.
- Bodies go round, one each in turn. Both servers let a party open them all.
- When the leader's hunt ends they walk home together and part there. If the
  leader has to run, dies or changes its plans, the band is over at once.
- Seen whole on the private copy (the log is in issue #33): two knights, asked,
  met, 13 minutes on several grounds, home, goodbye; 25 bodies in strict turns.
- The first pair died. Something stood in their only way out, and as long as one
  tile beside them was free they went on "running" on the spot until their mana
  was gone. A bot held up on the run for four seconds now cuts its way out.
  Covered by a test; it has not come up in the game since.
- What the bots agree on is kept in the program (`brain/band.rs`); where the
  others are, each sees for itself in the game.

### Milestone 5, under way: getting better at it

- **Better equipment.** A bot knows when a thing beats what it wears: more
  armour, a better shield, a stronger weapon of the kind it has learnt, a wand
  for its level; always within its level and vocation. It keeps such a thing
  from a body instead of selling it, puts it on between two fights and sells the
  old piece. With money to spare it buys the piece that improves it most
  (`"gear"` in a `shop` step). No shop near the bots on today's server sells
  armour, so there it comes from bodies; shops in Thais do. Seen live: a paladin
  who had lost everything put on a helmet it had found.
- **Attack spells** (`[reflex.strike]` in `behavior/hunting.toml`). The strongest
  its level and vocation allow, half its mana kept for healing. What strikes all
  around the bot it says only among two monsters or more and with no other
  player in sight. Seen live: "exori con" and "exori san", by the mana they cost.
- **A diary.** Levels, deaths, fights, thefts, help, trips together and better
  equipment go into `memory.sqlite`, with the part of the world. Beside it one
  line an hour of how a bot is doing (level, gold, bank); after two weeks one a
  day. `otbot story` tells the latest of all bots, `otbot story NAME` one bot's
  life: its days, whom it likes and why. It only reads, and works while the bots
  play. Nothing anybody said is in it.
- **Own hours.** Each bot goes to bed at a time of its own and sleeps six to
  eight hours (`[sleep.night]` and `[goal.sleep]` in `behavior/town.toml`). The
  times are spread around the clock, so some are always awake, and they are the
  same after a restart. A bot finishes what it is at first, and no break ends in
  the middle of its night. Tested; not yet seen live.
- Still to do: the run of several hours, and what it shows.

### At the counter

A bot at a shop in Thais walked off in the middle of a deal, which closed the
window: the counter stood where people pass, and its manners told it to move on.
At a counter it now stays, and it goes back when it was moved.

### Milestone 4: going along with a player

- **Asking.** In chat, with the bot's name or when it is the only one close by,
  or in private: "Mira, follow me", "lets hunt", "sigueme", "vamos a cazar". An
  invitation to a party is a question too. The words and lines are data
  (`behavior/company.toml`), English and Spanish; the bot answers in the
  language it was asked in.
- **Yes or no** is personality: the shyest say yes to half of the strangers,
  the most outgoing to all. Whoever helped the bot always hears yes, whoever
  hurt it no. The answer holds for a while, so asking twice changes nothing.
- **Along.** It keeps two tiles off, follows by stairs and ladders, fights what
  the other strikes at or what is at them, first of all what bites them when
  they are badly hurt, gives a potion from its own when it has more than three,
  and in a tunnel walks back ahead of them. "Wait here" and "follow me" work;
  "you can go" and "bye" end it. After one or two hours it has to go and says so.
- **Choices.** It leaves the bodies to the one it is with: taking loot in
  company looks like stealing. Bots do not take orders from bots. It walks only
  ways the map knows, and those all lead back, so nobody can lead it into a
  place it cannot leave on foot. Lost for two minutes, it goes its own way.
- **Seen live** with the test player: yes in both languages, no from one that
  remembered an attack, down the stairs, party joined, wait, follow again, fights
  at their side with tortoises, goodbye by name. That one of those died there was
  not seen, only that it was gone from view. Not seen live yet: the potion
  for a hurt friend, and leaving a party that refuses because of a fight.
- **The word "come" does not pass** this server's advertising filter (it blocks
  every line with "com" in it, davideluque/otserver-860#28). "Follow me" does.

## Handover, 2026-12-24

A new session takes over here, before milestone 4. Everything is merged; `main`
is the only branch.

### What is done

Milestones 1 to 3 with their gaps closed, and the four things the owner asked
for after playing with the bots (details further down, under "Before milestone
4"): outfits, long and focused activities, picking things up from the floor,
and `otbot online N`.

Things a long run on the private copy showed, all fixed and merged the same day:

- Hunts ended after four minutes on an empty ground. A hunter now moves on to
  another ground and comes back for what has grown again.
- A fight on the way to the next ground counted as "no way there".
- Bots that stood nearer to the guilds' banker asked it for their balance,
  "deposited" into thin air and came back to try again. A bot now learns from
  the answer which banker keeps its account.
- A penniless paladin bought one spear at a time, lost it within a minute (they
  break) and ran from the monsters with empty hands, again and again. Spears
  are now bought by the handful, never fewer than three.
- A hurt knight ate without healing, for two reasons: nothing regenerates in a
  protection zone on this server (the hurt now stand in the street outside the
  place they chose), and a tortoise egg is listed as food in the server's
  script without the script being registered for it (the bots now read the
  registration too; reported to the server's repository).

### What was seen live, and what only in tests

Seen on the private copy of the real server: everything in "Done" below, the
gaps of milestone 3, every bot choosing its outfit once and keeping it, the
pickup scene (a test player's dropped armor left alone for ten minutes, then
taken), `otbot online` up and down with a second group of accounts, a bot
learning that the guilds' banker is not its banker, the switch for attacks on
real players turned off in the middle of a fight.

Only in the tests, still not seen live:

- a friendly bot helping a player in trouble with a monster;
- a thief taking loot from a body that is not its own, with its line in the
  log ("has its eye on a body that is not its own"). Once a thief took 2 gold
  right after the test player killed a troll beside it, without that line, so
  it proves nothing;
- a bot that leaves alone what lies near a standing real player (the unit test
  covers it; the live scene had the player log out);
- a bot getting tired and logging off for its break, and coming back (see the
  long run: it was too short), and the same when the server refuses the
  logout.

Staging the two scenes: wait for `doing: hunt > go_hunting > hunt` in `otbot
status`, walk the test player there, and for the helper let a monster bring
the test player below a third of its health next to a friendly bot; for the
thief, kill something within five tiles of the thief and leave the body.

### The long run

The proof the owner asked for after "less running around": how each bot's
time was divided, and how often it changed its mind. Five bots on the private
copy, with the shipped behavior files and everything that is on `main` except
`otbot online`. **The run was shorter than planned: 66 minutes instead of a few
hours**, stopped on the owner's word when the session had to end. An hour shows
the long hunts and the long stands; it does not show a whole day. A longer run
is still owed, and belongs to milestone 5 anyway.

| Bot | Hunting | Idle | Shops and bank | Walking | Offline | Plans carried through | Ended by running away | Dropped for something else |
|---|---|---|---|---|---|---|---|---|
| knight, level 60 to 64 | 65% | 30% | 0% | 4% | 0% | 3 | 0 | 0 |
| druid, level 41 to 43 | 56% | 27% | 1% | 16% | 0% | 2 | 0 | 0 |
| paladin, level 44 to 45, penniless | 33% | 58% | 0% | 8% | 1% | 6 | 2 | 4 (3.6 an hour) |
| sorcerer, level 40 to 42 | 44% | 49% | 0% | 6% | 1% | 2 | 0 | 2 (1.8 an hour) |
| knight, level 55 to 57 | 71% | 26% | 0% | 2% | 1% | 1 | 0 | 0 |

("Shops and bank" is under one percent everywhere because a visit takes half a
minute. The offline share here is only the seconds before each bot's first
login.)

What it showed:

- **Long, focused activities.** Three hunts ended inside the hour, after 35, 46
  and 42 minutes ("this ground is empty and there is no time for another",
  twice "time to go"); two more were under way at the end. Hunters moved on to
  another ground seven times instead of going home. The bots that began in
  town stood in one place for 17 to 22 minutes before going out. Three of the
  five never dropped a plan.
- **A reason for every walk.** After its hunt each bot went to the loot buyer
  only with something to sell, then to the banker with its gold, then to a
  place to stand. Nobody went to a shop for nothing.
- **Spread out.** At any moment two or three were out on different grounds and
  the others stood at different places in town.
- **Nobody died**, and nobody got stuck.
- **Money and items**, all five together: 1291 gold and 79 other things taken
  from bodies; 7 pieces sold for 215 gold; 138 gold spent (23 arrows, 9 hams,
  one potion); 2079 gold put in the bank. No shop was emptied and nothing was
  left on the street. An hour of five bots brings about 1500 gold into the
  world.
- **No break offline was seen.** A bot tires over two or three hours; after an
  hour the wish to log off stood at a fifth of what it takes. It is built and
  tested in pieces, and has not been seen live in any run so far.

What still looked fake in it:

- The penniless paladin made every change of mind in the table but two. He
  boxed the tamest monsters for eight minutes, bought 13 arrows with the 26
  gold that brought, shot them all in 47 seconds, ran from the monsters with
  an empty bow, and did the same again half an hour later with 10 arrows. The
  fix for spears (never buy fewer than three, they last) has no counterpart
  for arrows: a poor archer should keep to its fists or a spear until it can
  pay for a quiver worth a hunt.
- Two bots reached the banker within ten seconds of each other; the first got
  no answer to its "deposit 255", said "gets nowhere", and started over at
  once with "hi", which worked. To a watcher: one bot greeting the banker
  twice in ten seconds.
- One knight, after the bank, found no place to stand ("gives up on hang_out
  (at: find a place to stand)") and stood where it was. Seen once.
- After a restart of the program every bot asks the guilds' banker first again,
  once, because what it learned is forgotten (milestone 5's memory).

### Next steps, in order

The owner's order of 2026-12-24:

1. Bots that defend themselves: done, `on_real_players = "defend"`.
2. Relationships that survive a restart, kept for each server by itself; a
   fixed gender for every bot, in the bots file; the three fields the dashboard
   asked for (an id of the map file, the band of each goal, the monsters of the
   hunting ground): done, and on the shared server.
3. The real Tibia world: bots on the Canary server. One bot for an hour: done.
   Five for three hours: done. Left to see: quivers, and skulls. The
   bots on the shared server went on until the owner parked it on 2026-12-25.
4. Milestone 4 (issue #5): joining the owner: done, on the shared server.
5. Bots that hunt together (issue #33): done, on the shared server.
6. Under way: milestone 5 (issue #16): a long life, to be proven with a run of several
   hours that shows the breaks offline.
7. Milestones 6, 7 and 8 (issues #17, #18, #19). Milestone 6 still has
   helping a friend whom a player attacks, logging out to escape and reacting to skulls.

The owner's standing wishes: quality before speed, no milestone started while
the last one feels fake; at most 10 bots on the shared server; the switch
`on_real_players` is never "full" unless the owner says so; no license; no generative AI; a short report at
each milestone (what works, what still looks fake, the best story between the
bots, what needs the owner).

### How to start the private copy and the bots

Private paths, account names and passwords are not in this repository. The
session's own notes hold them.

- The private copy is the same server image as the shared one, with its own
  database, in rootless Docker, on two other local ports. It lives in a folder
  of its own outside this repository, with a compose file: `docker compose up
  -d` there starts it and `docker compose stop` stops it. It does a daily save
  at 10:00 UTC and then exits: start it again.
- That folder also holds the config and bots files for the private copy (five
  test bots, a second group of four for `otbot online`, and one test player
  that stands in for a real one), and a copy of `behavior/` taken when a long
  run starts, so that later edits do not change a run under way.
- Bots: `otbot --config THAT_CONFIG start --detach`, then `status`, `online`,
  `stop`. For a long run, start a copy of the release binary, not
  `target/release/otbot`, which the next build replaces.
- The test player is driven with `cargo run --release --example visit --
  CONFIG "Name" ACTIONS` (walk, say, attack, drop, buy, sell; see the top of
  `crates/ot-bot/examples/visit.rs`). `--example around` draws a piece of the
  map, with protection zones.
- On the shared server: `otbot start --detach` in the repository's folder, with
  the git-ignored `config.toml` and `bots.toml` there. Only after something
  works on the private copy.

### Problems found in the server or the web client

The bots see the game server (and its files) more closely than anybody. When a
session believes it has found a real problem there, it opens an issue; it never
fixes the server or the client itself. The owner's rules:

- Server problems go to the owner's fork of the server (the `origin` remote of
  the server's working copy). Name the repository with `--repo`, because the
  GitHub tool may choose the original project by default. Never open anything
  in the original project. Client problems go to `davideluque/otclient-web`.
  Look for an existing issue first.
- Every issue starts with: "Found by the bot session while playing. This may
  be a misunderstanding and not a bug. Verify it yourself before you change
  anything."
- Then: what happened, what was expected and why, exact steps to repeat it,
  how often it was seen, the evidence (server messages, packets, log lines,
  the place on the map), which server version, what was ruled out, and how
  sure: low, medium or high. Facts and guesses apart.
- Real bugs are kept apart from how this server is meant to work (its own
  rules for healing, for example). When unsure, say so.
- The repositories are public: no passwords, accounts, addresses, private
  paths or real players' chat. A problem that could be used to crash the
  server, copy items or cheat gets no issue: it is written into the findings
  file in the server's build folder (the owner knows where), and the owner is
  told. The same when issues are switched off in a repository.

Opened so far, both in the server fork: #21 (a tortoise egg is in the food
table, but the food script is not registered for it, so it cannot be eaten)
and #22 (`config.lua.dist` sets the shared-experience range with key names the
server does not read; harmless today, the defaults are the same numbers).
Nothing for the web client: the bots never ran it.

Not bugs, as far as the session can tell: nothing regenerates inside a
protection zone; a character in a fight cannot log out, nor leave a party; a
thrown spear stays in the hand and breaks now and then; the guilds' banker
keeps no personal accounts; the server stops after its daily save.

### Parties on this server

Read from the server's source; joining and leaving are tried in the game:

- The packets exist in `ot-protocol` already: `ClientMsg::PartyInvite`,
  `PartyJoin(leader id)`, `PartyRevoke`, `PartyPassLeadership`, `PartyLeave`,
  `PartySharedExperience`; `ServerMsg::CreatureShield`; the shield byte in a
  creature's description. `world.rs` keeps `party_shield` per creature;
  `brain/company.rs` reads it.
- Shield values as the receiving player sees them: 0 none, 1 a leader who is
  inviting me, 2 somebody I (as leader) invited, 3 a member of my party, 4
  the leader of my party, 5 to 10 the same two with shared experience on,
  working or not.
- The invited player also gets the text "NAME has invited you to his party."
  (or "her"), message class 25. When the leader is out of view the text is all
  there is; the shield comes with the leader's description when he walks into
  view. To accept, send `PartyJoin` with the leader's creature id. There is no
  packet to decline.
- An invitation has no time limit and no distance limit. Joining needs no
  nearness either.
- Leaving is silently refused while the in-fight condition lasts (a minute
  after the last blow), even in a protection zone. Logging out leaves the
  party.
- When a party of two loses one, it is disbanded: "Your party has been
  disbanded."
- Shared experience, the leader's switch: every member within 30 tiles and one
  floor of the leader, at a level of at least two thirds of the highest, and
  active in the last minute (hurt a monster, or healed another member).
- The simulated server in `ot-sim` has parties: inviting, joining, leaving.

## Done

- `ot-protocol`: framing, XTEA, RSA, Adler-32, login, every game packet a plain 8.60 client can receive from TFS, and the packets a player sends. Tested against a simulated world (map descriptions, steps and floor changes round-trip exactly).
- `ot-data`: the item table (`items.otb`, with what `items.xml` adds: names, teleports, magic fields, holes and stairs), the map (`.otbm`), the spawn file, an NPC's kind, the monster files (health, attacks, loot; read as data, never run), and the server's chat word filter.
- `ot-sim`: a tiny game server for tests: a walled town with a temple, two depot lockers, a shopkeeper, a teleport, pings and a logout it can refuse, and monsters that go for players and bite. It writes its world as the files a real server has, so tests load it the way the program loads a real map.
- `ot-bot`:
  - Senses: the map in view, creatures, own stats, inventory, containers and events, built only from what the server sends.
  - Knowledge: built at startup from the server's files. Where one can walk, which tiles are bad places to stop (doorways, one-tile passages, the foot of stairs), routes across the map, and places with spots to stand on: temples, depot booths, shops, banks. Floors are joined by what the server's files say about stairs, ladders, grates and holes (where each one leads is worked out the way the server does it), and the map is divided into lands one can walk around in and come back from: a pit with no way up is not part of the town.
  - Movement: step-by-step walking around what the bot sees, along routes longer than the screen, a little different each time. It never walks over teleports, holes, stairs or fields by accident, and a walk the server keeps refusing ends instead of being retried for ever. To another floor it takes the stairs, climbs the ladder or goes down the grate that makes the shortest way, and keeps to the one it chose. An ordinary closed door on its way it opens (once, and waits for it); locked doors, quest doors and houses are left alone.
  - Voice: human typing delays, at most one line every 3 seconds, nothing the server's word filter would block.
  - Mind: needs (restless, errands, hunt, tired), scored goals with commitment, and plans, all described in `behavior/*.toml` and checked at startup. A day is a few long things: a long hunt, a long stand at a depot, a temple, the bank or a shop front, a walk to the shops or the bank only with a reason, and now and then a break offline (see "Less running around" below).
  - Reactions: a bot greets someone it has not met lately, and answers a hello; always when its name is said. One hello per person in hours, less talk the more people stand around, and silence when others already answered.
  - Reflexes: a bot that a monster attacks fights back, whatever it was doing, and takes up its plan again afterwards. Hurt, it says the best healing spell it knows and has the mana for (the spells come from the server's own spell files) or drinks a potion, and learns from the server's refusals. Attacked and badly hurt, or attacked by something that could kill it in two blows, it runs for the temple; brave bots later, timid ones and those that died lately sooner.
  - The hunt: when the wish to hunt has grown (faster in the brave) and the bot is healthy, it picks a ground whose monsters cannot do much to it (judged from the server's monster files, its own health and courage), preferring better pay, a shorter walk and a ground no other bot is on. It walks there round anything more dangerous, fights what lives there one at a time (leaving alone what another player is fighting and what it cannot reach), looks around when nothing is in sight, and walks home after a while or when nothing is left. Running away ends the trip; after a death it keeps away from that place for a while. A hunter below half its health starts no new fight and goes home; a monster that loses no health for 45 seconds is left alone; a bite on the way home is answered, but the hunt is not started again. Grounds further than 120 tiles are not considered. Two bots can end up on the same ground now and then (a taken ground is only less likely to be chosen), but neither goes for a monster the other is standing next to. As a bot grows, stronger grounds come within its means.
  - What a bot carries: it keeps its backpack open, as players do, and so knows what it has. From the bodies of what it killed on a hunt it takes what `[pack.loot]` in `behavior/hunting.toml` lists (gold) and anything edible; it does not open bodies of monsters that never carry anything, and it leaves everything else where it is. When its health or mana are not full and it has food, it eats every minute or so until the server says it is full. What can be eaten is read from the server's food script: what is in its table and what the script is registered for.
  - Shops: which NPC sells and buys what, and at what price, is read from the server's NPC scripts. A bot greets the NPC aloud, asks for a trade, sells and buys with small pauses and says goodbye, as a player does. Before a hunt it stocks up on food and on the potions its heal reflex drinks, when it is down to half of what `[pack.supplies]` says and can pay; it spends at most a share of its money, and buys no more than it can carry. From bodies it also takes what a shop it knows pays at least `worth` gold for, and sells exactly those pieces when it is back: it keeps count of what it took for that, so nothing it came with is ever sold, nor food, potions, anything on the `keep` list or anything it wears. (The count is lost when the program restarts; such loot then stays in the backpack. Milestone 5's memory will keep it.) After each deal it waits for the server's answer. The town's shop visit does the same errands. After a purchase that brought nothing it does not try that kind of purchase again for half an hour, and a shop where nobody answered is left alone for ten minutes. Food and potions are counted wherever the bot holds them, since a shop puts purchases into a free hand or belt first.
  - Getting back on its feet: what a bot cannot do without it goes for at once, before anything else it had in mind: a backpack when it has none, arrows when the quiver is empty, something to fight with when its hands are empty, food when it is hurt (or, fighting with a wand, short of mana) and has nothing to eat (`[goal.restock]`, `[pack.supplies]` and `[pack.weapons]` in `behavior/hunting.toml`). For these it may spend all it has, except for arrows, which it buys by the quiver out of what it may spend, or not at all. A weapon it finds in its backpack it takes up first; an archer goes back to the bow when it has arrows again. A bow with nothing to shoot is put away, never used as a club: a bot holding one does not hunt and runs from what attacks it. With nothing but its fists and no money, it hunts only what fists can kill, until it can pay for a spear. `otbot status` shows what a bot lacks ("lacks:").
  - The bank: with more gold on it than it needs (`[pack.savings]`), a bot goes to the banker after selling its loot and deposits the rest, in the banker's own words ("hi", "balance", "deposit 230", "yes"). It knows its balance from what the banker tells it and from the money a shop window shows, counts on it at the shops (which take it as payment on this server), and asks at the bank before it gives up on something it cannot pay for.
  - Looks: a bot that has never chosen opens the outfit window, as a player does, and takes a style and four colours at random from what the server offers its character. The choice is kept in `wardrobe.txt` in the running folder (git ignores it), so it is the same bot after a restart; after some weeks (`[looks.outfit]` in `behavior/town.toml`) it takes another style, sometimes with new colours. A bot whose look the server has changed puts its own on again.
  - Temperament: each bot is friendly, neutral, pushy, a thief or (rarely) a killer, drawn from its name; the chances and the one switch that keeps real players from ever being attacked are in `behavior/temperament.toml`. A bot remembers who helped and who hurt it, across a death or a lost connection, until the program stops. `otbot status` shows both.
  - Town life stays in town: the land around where monsters live is known as wild. Strolls and street walks do not end there, routes go round it when that is not much longer, and a bot that finds itself there with nothing to do walks back towards the temple.
  - Manners: steps aside for someone walking straight at it, leaves doorways and narrow passages, and bots of one program never take the same spot.
  - Program: `otbot start | stop | status | online [N] | reload | check | knowledge`, slow one-at-a-time logins, at most `max_online` bots (and as many as `otbot online N` says), reconnect with backoff, a wrong password is never retried, every bot logs out when the program stops, and `otbot stop` says so only when the server confirmed each logout.

## Known limits

- A bot that is being attacked cannot log out (the server refuses). On stop it keeps asking for 75 seconds, then closes the connection; `otbot stop` then reports that bot's logout as not confirmed, and the server removes the character once the fight ends (on a tile where logging out is not allowed, it can stay longer). While it waits it still heals itself, fights off what is at it and runs for the temple when it has to.
- A bot runs to the temple of the land it stands on. Where there is none to walk to, it stands and fights.
- Long walks go round monster territory; the last few steps to a place nearby take the straight way, whatever lives beside it.
- Hunting grounds are still chosen on the town's own floor: caves and upper floors are walked through, not hunted in. Teleports are not used, nor holes that need a rope or a shovel.
- Bots stand at the depot but do not open their lockers.
- What a bot has in the bank it has to ask again after the program restarts (milestone 5's memory will keep it).
- A bot without a backpack whose hands are full cannot take up a weapon it buys (it lands in the belt); it buys the backpack first when it can pay for both.
- A bot below half its health with nothing to eat, no money and no savings has no way out: nothing heals on an empty stomach on this server, and it is too hurt to hunt. It stays in town (fishing, or a friend's help in milestone 6, would be a way).
- Knights can buy no blade in the first town (no shop near sells one they could pay for): a knight who lost everything buys spears.
- Whom a bot has met is remembered only while it stays online: after a reconnect or a restart it may greet the same people again.
- A bot that steps aside for someone during an errand does not go back to its spot; the errand still counts as done.
- Bots raise the server's public online count.

## Next

The order of work is in [ROADMAP.md](ROADMAP.md) and in the issues (one per milestone).
Milestones 1 to 3 are done; 4 is next; 5 to 8 have not started.

### Before milestone 4: what playing with the bots showed

From the owner, after meeting the bots in the game. In this order:

1. **Outfits.** Done: every bot gets a random outfit (style and all four colors)
   from what its character may really wear, keeps it across restarts and changes
   it only rarely. The bots that exist choose once, the next time they are in
   town after the program is updated.
2. **Less running around.** Done; the run that shows it is in the handover
   above (an hour, not the few hours asked for). A bot that hopped between places near the depot looked like a robot.
   Now:
   - A bot does one thing for a long time. A hunt lasts 25 to 60 minutes
     (longer for the patient): when a ground is empty the hunter moves on to
     another and comes back to the first for what has grown again, and goes
     home when its time is up, when it is hurt, or when there was nothing to
     fight anywhere for ten minutes. In town a bot stands in one place for 7
     to 25 minutes (longer for the lazy) and only turns its head now and then.
   - Every walk has a reason: to the shops only when there is something to buy
     or sell, to the bank only with gold to put away. The old strolling between
     depot, temple and shops is gone.
   - Bots spread out: where to stand is chosen among depot, temple, bank and a
     shop front, by each bot's own liking and by how many already stand there.
     A hurt bot stands in the street outside the place it chose, because
     nothing heals inside a protection zone on this server.
   - Bots get tired and log off for 15 to 75 minutes (`[goal.log_off]`), never
     in the middle of a fight.
   - All the times are in `behavior/town.toml` and `behavior/hunting.toml`;
     `longer_for = "personality.lazy"` (or `patient`) on a step makes it differ
     by personality.
   - `otbot status` shows, per bot, how its time was divided between hunting,
     idling, shops and bank, walking and offline, how many plans it carried
     through, and how often it dropped one for something else. The log says
     why a bot turned to something ("turns to: hunt (...)"), why a hunt ended,
     and what NPCs answer. To make such a table again: run the bots for a
     while and read the `time:` lines of `otbot status`.

   What the first short runs showed and what was done: hunts ended after four
   minutes because the ground was empty (now the hunter moves on); a fight on
   the way to the next ground counted as "no way there" (fixed); a hurt knight
   ate five hams in the temple and did not heal (see above); and bots that
   stood nearer to the guilds' banker asked it for their balance, "deposited"
   into thin air and came back to try again. A bot now learns from the answer
   which banker keeps its account.
3. **Things on the floor** (low priority). Built: a bot picks up what it would
   take from a body (gold, food, anything a shop pays 20 gold or more for)
   when it lies a few steps away: up to six tiles while hunting, three while
   standing about, after which it goes back to its place. It leaves alone
   what the map put there, what lies under somebody's feet, and, for ten
   minutes, anything it first saw while a real player was in view, or that a
   real player stands near: that may be theirs. What another bot may have
   dropped waits a minute. What it took to sell goes on its list of things to
   sell.

   Seen on the private copy: the test player walked up to a knight standing
   idle, dropped a brass armor two steps from him and logged out. The knight
   left it alone for ten minutes, then took it and went back to where he
   stood. (He now waits up to four minutes longer than the ten, not to the
   second.)
4. **How many bots are online.** Built: `otbot online` shows the number that
   may be online and how many are; `otbot online 8` changes it without a
   restart and remembers it (`online.txt` in the running folder); it also works
   while the program is stopped. `max_online` in the config file is the
   ceiling: a higher number is refused. Bots come in one at a time; a bot that
   has to go finishes what it is doing (a hunter comes home first), and nobody
   logs off in a fight. With more bots in the bots file than may be online they
   take turns: one comes in when another takes its break. New entries in the
   bots file are picked up by the command, without a restart; when there are
   fewer bots than the number asked for, the answer says what to do.

   Seen on the private copy, with a second group of four test accounts: two of
   three came in and the third waited; raised to four, the third came in and
   the answer said that only three bots exist and how to add one; the fourth
   was added to the file and joined on the next `otbot online 4`; lowered to
   one, the two standing in town logged off 40 seconds apart, then the hunter
   was called home ("ends the hunt after 2 minutes: called home") and logged
   off a minute later; the fourth went on hunting. Six was refused.

After milestone 4, before milestone 5: **bots that hunt together** (the owner's
wish). Two to four bots who like each other meet, form a party, walk to the
ground together, share roles (the knight in front), wait for each other, heal
and help, share the loot fairly and go home together. Not always: many still
hunt alone, and a thief may be a bad partner. Issue #33.

### On the shared server

(Parked since 2026-12-25; this is how it was.)

On the shared server the five bots run today's version (`main` at "otbot online
N", #35) since 2026-12-24 11:12 UTC, with the shipped `behavior/` files. They
came in one at a time; those standing in town chose their outfits within the
first minute, the hunters do when they are next in town. `max_online` is 10
there, the owner's limit; there are five bot accounts, so five are online.
`otbot online 8` will say what to do for more. Their temperaments, by their
names: Aldric Vane friendly, Mira Tallow pushy, Joren Pike thief, Sela Ashdown
friendly, Tobin Oakes neutral. The switch for attacks on real players is off.
The bots read the `behavior/` folder of the checked-out branch when they start
or reload: keep `main` checked out when restarting them, or the files of a
branch under work go live.

### Milestone 3, how it ended (issue #4)

1. **Shops**: done (see above).
2. **Fighting from a distance**: done. What `items.xml` says about weapons is read
   (kind, range, what a bow shoots). A bot with a wand, or with a bow and the right
   arrows in its belt, stands up to four tiles off its target instead of walking up
   to it, and comes a step closer when its shots do nothing for a while. A bot with
   no blade or wand in hand that carries a bow and arrows puts them on (shield off
   first, one thing at a time); arrows are bought like food (`ammo` under
   `[pack.supplies]`, the `ammo` errand). Known gap: no stepping back from a
   monster that comes close. (A thrown spear stays in the hand on this server
   and breaks now and then; there is nothing to pick up.)
3. **Good and bad sides of players**: built. One file, `behavior/temperament.toml`,
   holds the chances of each temperament (friendly, neutral, pushy, thief, killer)
   and the one switch, `on_real_players` ("off", "defend" or "full"; see "Bots that
   defend themselves"). Everybody is a real player except the bots this
   program has in the game at that moment. Every thinking step first drops any
   target the bot may not fight, whatever led to it (`keep_the_peace`), so a
   reload that turns the switch off ends a fight under way. The switch may be
   set in one file only.
   - A bot draws its temperament once, from its name, so it is the same bot every
     day; `temperament = "thief"` under a bot in the bots file names one outright.
   - friendly: joins in against a monster that is at a badly hurt player nearby,
     if it could bear that monster itself;
   - pushy: hunts on ground another bot holds and goes for monsters others are at;
   - thief: watches monsters others fight, and opens the body once the server no
     longer keeps it for its killer;
   - fighting back: a player's blow is known by the server's own words ("You lose
     12 hitpoints due to an attack by Ana."; the black square is drawn only
     around monsters). The bot remembers it, and by its temperament's chance
     fights back, with the client's safety catch off for that fight only;
   - killer: when it finds nothing to hunt and sees one player alone outside
     town, it attacks, breaks off after a minute and a half unless the other
     hits back, and leaves it at that for eight hours, and for as long as the
     server shows a skull on it;
   - a memory, in RAM for now, of who helped and who hurt the bot, shown in
     `otbot status` ("knows:") and told in the log in plain words. Help is known
     from what the server tells onlookers ("A rat loses 9 hitpoints due to an
     attack by Ana."). The memory outlives a death or a lost connection, not a
     restart of the program: it moves into the database of milestone 5 and
     grows into relationships in milestone 6.
   Not there yet: no revenge later on (milestone 6), nothing said about any of it
   (milestone 7), thieves do not run from the owner.
   Seen on the development copy: a killer bot went for another bot, which
   noticed, healed, fought back and died within twenty seconds (fights between
   players are quick on this server: a level 49 knight landed twelve blows in
   three seconds); a test player who attacked bots with the switch off was
   remembered and run from, never hit; with the switch on a bot hit back; a
   thief marked a body that was not its own. Not seen live: a helper helping
   (only in the tests).
4. **The hour on the development copy** (five bots, hunting made four times as
   frequent as shipped): nobody died of monsters, nobody got stuck (longest stand
   100 s, in a rest), each hunted about 40% of the time. Together they took 245
   gold and a dozen other things from bodies and spent 120 gold on fifteen hams;
   nothing was sold. Then the bots on the shared server got hunting.

### Milestone 3, the gaps (closed on the private copy, 2026-12-24)

What that hour showed, and what was done about it:
- **Stairs, ladders, doors.** The only arrow seller and one of the two buyers of
  loot stand on an upper floor, the arrow seller behind a closed street door.
  Bots now change floors and open doors. Seen: the test player and the bots
  walk from the street through the door, up the stairs and to the counter; down
  a sewer grate and back up its ladder; a bot reached a beach through a tunnel
  one floor down and came back the same way.
- **After a death.** Seen: the paladin with the empty bow no longer goes
  hunting with it. With money in its account it asked the banker for its
  balance, bought 41 arrows and went hunting; later, out of arrows and money,
  it put the bow away and went for the tamest ground with its fists. A test
  character with no weapon at all asked at the bank, bought three spears and
  held them; one with its axe in the backpack took it up three seconds after
  logging in.
- **Hurt and nothing to eat.** Seen: a bot at three quarters of its health with
  no food went straight to the food seller, bought and ate. Without money, a
  bot treats the health it has as all it will get, and picks its hunting
  ground by that.
- **Selling and saving.** Seen: a bot sold a looted short sword and then
  deposited about 700 gold, twice.
- An archer who took up a blade goes back to the bow when it has arrows again.

Seen live since: the switch turned off in the middle of a fight (the bot that
was hitting back at the test player stopped at once). Still only in the tests,
not seen live: a friendly bot helping, and a thief taking loot.

Small things seen then: a mage without mana kept its distance though its wand
did nothing (seen to since: see "The poor archer, and the others who run out").

### How the work is done

- A private copy of the game server for development runs beside the shared one, on
  other local ports, with its own database; it is not part of this repository. A
  feature goes to the shared server only when it works there.
- Each step: record what the real server does with the test player, build it against
  the simulated world with a test, try it on the development copy, open a small pull
  request, have bigger ones reviewed, merge when the tests are green.
- This file, the README and the issues are public: no account names, passwords,
  addresses or private paths in them.
