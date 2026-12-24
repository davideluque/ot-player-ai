# Status

| Milestone | State |
|---|---|
| 1. One bot logs in, stays online, walks, talks, logs out | works on the simulated server, on a private copy of the real server (five bots), and on the shared test server (one bot) |
| 2. Five bots live in town | done: works on the simulated server, a private copy of the real server and the shared test server |
| 3. Hunting | done: on the simulated server, on a private copy of the real server (an hour with five bots) and, since 2026-12-24, on the shared test server. Bots go out to a ground that suits them, fight (blade, wand or bow), heal, run when they must, take gold, food and what a shop near them pays for, eat, come home, sell and buy food, potions and arrows. Each has a temperament and remembers who helped and who hurt it. What is still poor is listed under "Next". |
| 4. Join and help a player | not started |

## Done

- `ot-protocol`: framing, XTEA, RSA, Adler-32, login, every game packet a plain 8.60 client can receive from TFS, and the packets a player sends. Tested against a simulated world (map descriptions, steps and floor changes round-trip exactly).
- `ot-data`: the item table (`items.otb`, with what `items.xml` adds: names, teleports, magic fields, holes and stairs), the map (`.otbm`), the spawn file, an NPC's kind, the monster files (health, attacks, loot; read as data, never run), and the server's chat word filter.
- `ot-sim`: a tiny game server for tests: a walled town with a temple, two depot lockers, a shopkeeper, a teleport, pings and a logout it can refuse, and monsters that go for players and bite. It writes its world as the files a real server has, so tests load it the way the program loads a real map.
- `ot-bot`:
  - Senses: the map in view, creatures, own stats, inventory, containers and events, built only from what the server sends.
  - Knowledge: built at startup from the server's files. Where one can walk, which tiles are bad places to stop (doorways, one-tile passages, the foot of stairs), routes across the map, and places with spots to stand on: temples, depot booths, shops, banks.
  - Movement: step-by-step walking around what the bot sees, along routes longer than the screen, a little different each time. It never walks over teleports, holes, stairs or fields by accident, and a walk the server keeps refusing ends instead of being retried for ever.
  - Voice: human typing delays, at most one line every 3 seconds, nothing the server's word filter would block.
  - Mind: needs (restless, errands), scored goals with commitment, and plans, all described in `behavior/*.toml` and checked at startup. In town: strolls, longer walks through the streets, errands at the depot, the shops and the bank, time at the temple, standing around and looking about.
  - Reactions: a bot greets someone it has not met lately, and answers a hello; always when its name is said. One hello per person in hours, less talk the more people stand around, and silence when others already answered.
  - Reflexes: a bot that a monster attacks fights back, whatever it was doing, and takes up its plan again afterwards. Hurt, it says the best healing spell it knows and has the mana for (the spells come from the server's own spell files) or drinks a potion, and learns from the server's refusals. Attacked and badly hurt, or attacked by something that could kill it in two blows, it runs for the temple; brave bots later, timid ones and those that died lately sooner.
  - The hunt: when the wish to hunt has grown (faster in the brave) and the bot is healthy, it picks a ground whose monsters cannot do much to it (judged from the server's monster files, its own health and courage), preferring better pay, a shorter walk and a ground no other bot is on. It walks there round anything more dangerous, fights what lives there one at a time (leaving alone what another player is fighting and what it cannot reach), looks around when nothing is in sight, and walks home after a while or when nothing is left. Running away ends the trip; after a death it keeps away from that place for a while. A hunter below half its health starts no new fight and goes home; a monster that loses no health for 45 seconds is left alone; a bite on the way home is answered, but the hunt is not started again. Grounds further than 120 tiles are not considered. Two bots can end up on the same ground now and then (a taken ground is only less likely to be chosen), but neither goes for a monster the other is standing next to. As a bot grows, stronger grounds come within its means.
  - What a bot carries: it keeps its backpack open, as players do, and so knows what it has. From the bodies of what it killed on a hunt it takes what `[pack.loot]` in `behavior/hunting.toml` lists (gold) and anything edible; it does not open bodies of monsters that never carry anything, and it leaves everything else where it is. When its health or mana are not full and it has food, it eats every minute or so until the server says it is full. What can be eaten is read from the server's food script.
  - Shops: which NPC sells and buys what, and at what price, is read from the server's NPC scripts. A bot greets the NPC aloud, asks for a trade, sells and buys with small pauses and says goodbye, as a player does. Before a hunt it stocks up on food and on the potions its heal reflex drinks, when it is down to half of what `[pack.supplies]` says and can pay; it spends at most a share of its money, and buys no more than it can carry. From bodies it also takes what a shop it knows pays at least `worth` gold for, and sells exactly those pieces when it is back: it keeps count of what it took for that, so nothing it came with is ever sold, nor food, potions, anything on the `keep` list or anything it wears. (The count is lost when the program restarts; such loot then stays in the backpack. Milestone 5's memory will keep it.) After each deal it waits for the server's answer. The town's shop visit does the same errands. After a purchase that brought nothing it does not try that kind of purchase again for half an hour, and a shop where nobody answered is left alone for ten minutes. Food and potions are counted wherever the bot holds them, since a shop puts purchases into a free hand or belt first.
  - Temperament: each bot is friendly, neutral, pushy, a thief or (rarely) a killer, drawn from its name; the chances and the one switch that keeps real players from ever being attacked are in `behavior/temperament.toml`. A bot remembers who helped and who hurt it, across a death or a lost connection, until the program stops. `otbot status` shows both.
  - Town life stays in town: the land around where monsters live is known as wild. Strolls and street walks do not end there, routes go round it when that is not much longer, and a bot that finds itself there with nothing to do walks back towards the temple.
  - Manners: steps aside for someone walking straight at it, leaves doorways and narrow passages, and bots of one program never take the same spot.
  - Program: `otbot start | stop | status | reload | check | knowledge`, slow one-at-a-time logins, at most `max_online` bots, reconnect with backoff, a wrong password is never retried, every bot logs out when the program stops, and `otbot stop` says so only when the server confirmed each logout.

## Known limits

- A bot that is being attacked cannot log out (the server refuses). On stop it keeps asking for 75 seconds, then closes the connection; `otbot stop` then reports that bot's logout as not confirmed, and the server removes the character once the fight ends (on a tile where logging out is not allowed, it can stay longer). While it waits it still heals itself, fights off what is at it and runs for the temple when it has to.
- A bot runs to the temple of the land it stands on. Where there is none to walk to, it stands and fights.
- Long walks go round monster territory; the last few steps to a place nearby take the straight way, whatever lives beside it.
- Bots stay on the floor they are on: no stairs, no teleports, no doors to open. The first town needs none of them between temple, depot, shops and bank.
- Bots stand at the depot but do not open their lockers, and never use the bank.
- Whom a bot has met is remembered only while it stays online: after a reconnect or a restart it may greet the same people again.
- A bot that steps aside for someone during an errand does not go back to its spot; the errand still counts as done.
- Bots raise the server's public online count.

## Next

The order of work is in [ROADMAP.md](ROADMAP.md) and in the issues (one per milestone).
Milestones 1 to 3 are done; 4 is next; 5 to 8 have not started.

### Milestone 4, next (issue #5)

A bot joins a player who asks in chat, follows and helps in fights. Nothing is
built yet. What is there to build on: reactions already hear what is said near a
bot and know when its name is in it; the mover follows routes; the hunt step
already helps a badly hurt player (`hunting::in_trouble`) and engages what it is
told to; the server tells onlookers who strikes whom ("A rat loses 9 hitpoints
due to an attack by Ana."), which is how a follower can know what its leader
fights. Open questions for that milestone: the words that ask a bot along and
send it away (English and Spanish, kept few until milestone 7), how long it
stays, and that it must never follow anybody into a place it cannot leave on
foot (no stairs yet).

On the shared server the five bots run the full behavior (`behavior/`) since
2026-12-24 06:21 UTC. Their temperaments, by their names: Aldric Vane friendly,
Mira Tallow pushy, Joren Pike thief, Sela Ashdown friendly, Tobin Oakes neutral.
The switch for attacks on real players is off.

### Milestone 3, how it ended (issue #4)

1. **Shops**: done (see above). Known gaps: a bot with no food and no money that
   cannot hunt either has no way out yet (fishing, or begging, would be one); money
   is never brought to the bank.
2. **Fighting from a distance**: done. What `items.xml` says about weapons is read
   (kind, range, what a bow shoots). A bot with a wand, or with a bow and the right
   arrows in its belt, stands up to four tiles off its target instead of walking up
   to it, and comes a step closer when its shots do nothing for a while. A bot with
   no blade or wand in hand that carries a bow and arrows puts them on (shield off
   first, one thing at a time); arrows are bought like food (`ammo` under
   `[pack.supplies]`, the `ammo` errand). Known gaps: no stepping back from a
   monster that comes close; spears are not picked up again; a bot never buys a
   weapon (milestone 5).
3. **Good and bad sides of players**: built. One file, `behavior/temperament.toml`,
   holds the chances of each temperament (friendly, neutral, pushy, thief, killer)
   and the one switch, `on_real_players`, that keeps real players from ever being
   attacked (off by default). Everybody is a real player except the bots this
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
   thief marked a body that was not its own. Not seen live: a helper helping,
   and the switch being turned off in the middle of a fight (both only in the
   tests).
4. **The hour on the development copy** (five bots, hunting made four times as
   frequent as shipped): nobody died of monsters, nobody got stuck (longest stand
   100 s, in a rest), each hunted about 40% of the time. Together they took 245
   gold and a dozen other things from bodies and spent 120 gold on fifteen hams;
   nothing was sold. Then the bots on the shared server got hunting.

What that hour showed, and milestone 5 has to see to first:
- **Stairs.** The only arrow seller (Perac) and one of the two buyers of loot
  (Mad) stand on an upper floor. Bots stay on one floor, so a paladin cannot buy
  arrows, and loot only Mad buys is now left lying (a bot values loot by the
  buyers it can walk to).
- **After a death** a bot has lost its backpack and often its weapon and has no
  plan to get them back: the paladin of the development copy ended the night
  boxing boars with an empty bow. It lives, but it looks poor.
- A paladin who took up a blade does not go back to the bow when it has arrows
  again.

Moved out of this milestone: **stairs and ladders** (hunting grounds on other
floors). Beginners now find something to hunt on the surface, so it is not needed
here; it belongs with "move to harder places" in milestone 5.

Small things seen and not yet seen to: a mage without mana keeps its distance though
its wand does nothing (it gives the fight up after a while); a bot with no food and
no money that cannot hunt has no way out; money is never taken to the bank.

### How the work is done

- A private copy of the game server for development runs beside the shared one, on
  other local ports, with its own database; it is not part of this repository. A
  feature goes to the shared server only when it works there.
- Each step: record what the real server does with the test player, build it against
  the simulated world with a test, try it on the development copy, open a small pull
  request, have bigger ones reviewed, merge when the tests are green.
- This file, the README and the issues are public: no account names, passwords,
  addresses or private paths in them.
