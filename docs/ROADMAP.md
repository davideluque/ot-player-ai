# Roadmap

What the owner of the project asked for, in order. Milestones 1 to 4 are described in the
[README](../README.md); where each one stands is in [STATUS.md](STATUS.md).

Milestones 1 to 4 are finished and properly tested before 5 starts. After that, in this
order. No generative AI anywhere, chat included.

## Between 4 and 5: hunting together

Right after the milestone in which bots join a player, because it needs the same skills.
Two to four bots who like each other meet, form a party, walk to the hunting ground
together, share roles (the knight in front, the others behind), wait for each other, heal
or help, share the loot fairly, and go home together. Not always: many still hunt alone,
and a thief may be a bad partner.

## 5. A long life

Bots play for days: they level up, save money, buy better equipment and spells, move to
harder places, die, recover and continue. Each has its own hours, so they come and go, and
the world is never full or empty all at once. Everything survives a restart.

Proof: a run of several hours on the development copy of the server. Count how often bots
get stuck, stand still, die or repeat themselves; fix the biggest causes; run it again.

## 6. Relationships

Bots know each other and the players: friends, rivals, regular hunting partners. They form
parties by themselves, trade with each other, help a friend in danger, hold a grudge, and
maybe start a small guild. What happened yesterday changes what they do today.

## 7. Talking, without an AI model

Short lines that fit the moment, the place, the personality and the shared past ("you
again?", "thanks for yesterday", "careful, dragon downstairs"). In English and Spanish,
answering in the language the player uses. With typing pauses, a mistake now and then, and
silence when there is nothing to say. Simple requests are understood: come, wait, help,
hunt with me, trade, bye.

## 8. Ready to learn from a player

Later, the web client will record how a person plays. The file format is designed now and
described in `docs/learning-format.md`: what the player saw, what they did and when; never
passwords or other people's chat. The reader is built and tested with recordings of the
bots themselves, turned into habits (pauses, healing, looting) and routes a bot can
follow. The recorder in the client is not built here, and no neural networks are trained
yet.

## Limits

- At most 10 bots at once on the shared server until the owner asks for more. Bigger
  groups only on the development copy, with an eye on memory and CPU.
- Bots must not ruin the world for other players: no emptying shops, no streets full of
  loot, no blocking doors, depots or boats, no flooding the world with gold and items.
  The long run reports its money and item totals.
- They behave like real players, and a few of them can be unpleasant now and then; the
  chances are in one config file with one switch that turns off attacks on real players.
- Quality before speed: five believable bots are better than fifty robots. A milestone
  does not start while the last one feels fake.

## Long-term memory

A database of the program's own, one SQLite file outside git, holds what must outlast a
restart:

- Each bot's life: personality, goals, habits, level and money over time, deaths,
  favourite places.
- Relationships: who helped, hurt, traded with or hunted with whom, players included,
  and when.
- A diary of important events, so bots can talk about the past and the owner can read
  the story of the world.
- Shared knowledge from experience: which hunting places are good, dangerous or crowded,
  and what things are really worth.

Rules for it:

- Bots decide from memory in RAM. Writes go to the database in the background, so a slow
  disk never makes a bot hesitate.
- Small things fade or are summarized over time, so the file does not grow forever.
- It never reads or writes the game server's database. Bots only know what a player
  could see or hear, plus the general knowledge book.
- No private chat between real players and no passwords in it.
- Its structure changes through small migrations, and it is backed up automatically
  every day.
- A simple command shows a bot's life and the world's latest stories in plain words.

## Handover

`docs/STATUS.md` is kept current so that a new session can take over. A session whose
context is getting long finishes the milestone it is on, writes the handover there, and
stops.
