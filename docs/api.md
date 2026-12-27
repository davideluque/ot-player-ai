# The read-only API

What the bots do and see, over HTTP, for a dashboard on the same machine.

- **It only reads.** There is no way to tell a bot anything through it.
- **It answers this machine only.** It listens on `127.0.0.1`, turns away
  requests that call it by any other name than `localhost` or `127.0.0.1`, and
  lets only pages served from this machine read it in a browser. There is no
  password, so never put it behind a tunnel or a proxy that others can reach:
  it says where everybody is.
- **It tells only what the bots themselves see.** Nothing comes from the
  server's side.
- **It never slows a bot down.** It has a thread of its own. A reader that is too
  slow loses messages (and is told so); the bots do not notice.
- **No chat, no accounts, no passwords.** The names of players a bot sees or
  remembers are in it, what they say is not.

## Switching it on

In `config.toml`:

```toml
[api]
enabled = true
port = 7373
```

It is off unless `enabled` is true. It starts and ends with `otbot start`.

## Building a dashboard without a game

```
otbot fake          # or: otbot fake 7391
```

serves the same API on port 7373 with four invented bots that walk about, trade,
eat and change their minds. It needs no config, no server and no accounts.

## The promise

The version is in the address: `/v1`. New fields, new kinds of events and new
answers may be added at any time, so ignore what you do not know. A field that
is here keeps its name and meaning; changing one means a `/v2`.

A field without a value is **left out**. In the live stream, a field that had a
value and has none any more is sent as `null`.

## Common shapes

| What | Shape |
| --- | --- |
| Time | whole milliseconds since 1970, UTC |
| Place | `{"x": 1000, "y": 1000, "z": 7}`; `z` is the floor, 7 is the street, smaller is higher |
| Direction | `"north"`, `"east"`, `"south"`, `"west"`, `"northeast"`, `"southeast"`, `"southwest"`, `"northwest"` |
| Outfit | `{"type": 138, "colours": [78, 69, 58, 76], "addons": 0}`; the colours are head, body, legs, feet; `addons` is 0 to 3 |
| Named | `{"id": "hang_out", "label": "hang out"}`; `id` is for programs, `label` for people |

Answers are JSON. Anything that is not found is a `404`, any method but `GET` a
`405`, a foreign name a `403`, more than 64 readers at once a `503`; each with
`{"error": "why"}`.

## `GET /v1`

The version, the time (`at`) and the list of `answers` there are.

## `GET /v1/world`

What stays the same while the program runs.

```json
{
  "map": "9f86d081884c7d65",
  "map_file": "b1946ac92492d234",
  "floors": [
    { "z": 6, "name": "1 up", "ground": false },
    { "z": 7, "name": "ground floor", "ground": true }
  ],
  "places": [
    { "name": "Greendale", "kind": "temple", "place": { "x": 992, "y": 992, "z": 7 } }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `map` | an id that changes when the map, or what the bots know of it, does |
| `map_file` | an id of the map file alone: the one to keep pictures of the map under |
| `floors` | from the highest to the deepest; `ground` is true for the street |
| `places` | what the bots know by name; `kind` is `temple`, `depot`, `shop`, `bank` or `npc`; the `name` is the town's for a temple or depot, the NPC's otherwise |

## `GET /v1/bots`

`{"at": time, "bots": [bot, …]}`, ordered by name: every bot the program runs, in
the game or not.

## `GET /v1/bots/{name or id}`

`{"at": time, "bot": bot}`. The name in any case, with `%20` for a space.

```json
{
  "at": 1798128966546,
  "bot": {
    "name": "Ana Lind",
    "id": 1001,
    "state": "online",
    "detail": "",
    "vocation": "druid",
    "sex": "female",
    "area": "Greendale",
    "home": "Greendale",
    "city": "Greendale",
    "journey": { "from": "Greendale", "to": "Port Amber", "why": "curiosity", "text": "to see a city new to them" },
    "temperament": { "id": "helper", "label": "helper" },
    "level": 24,
    "level_percent": 40,
    "experience": 221184,
    "health": 200,
    "max_health": 200,
    "mana": 120,
    "max_mana": 150,
    "place": { "x": 993, "y": 997, "z": 7 },
    "direction": "west",
    "outfit": { "type": 138, "colours": [78, 69, 58, 76], "addons": 0 },
    "online_since": 1798128964524,
    "doing": {
      "goal": { "id": "hunt", "label": "hunt" },
      "kind": "hunting",
      "steps": ["hunt", "Wolf"],
      "text": "Hunt: Wolf",
      "monsters": ["Wolf", "Snake"]
    },
    "why": "Chosen for need hunt 0.7; next best was hang out at 0.45.",
    "scores": [
      { "goal": { "id": "hunt", "label": "hunt" }, "band": "casual", "score": 0.7 },
      { "goal": { "id": "hang_out", "label": "hang out" }, "band": "casual", "score": 0.45 }
    ],
    "needs": [{ "id": "hunt", "label": "hunt", "value": 0.7 }],
    "gold": 87,
    "bank": 1450,
    "wears": [{ "name": "sword", "count": 1, "slot": "right_hand" }],
    "carries": [{ "name": "ham", "count": 3 }],
    "lacks": [],
    "skills": [{ "name": "sword", "level": 38, "percent": 12 }],
    "people": [
      { "name": "Bruno Falk", "kind": "bot", "score": 2.0, "standing": "friend",
        "helped": 2, "hurt": 0, "stole": 0, "killed": 0, "hunted": 0,
        "memories": [{ "what": "helped", "at": 1798120000000, "place": { "x": 1012, "y": 998, "z": 7 } }] }
    ],
    "counts": {
      "logins": 1, "deaths": 0, "steps": 1, "meals": 0,
      "deals": 0, "taken": 0, "remedies": 0
    },
    "minutes": { "hunting": 0, "idle": 0, "shopping": 0, "walking": 0, "offline": 0 },
    "sees": [1002, 1003, 2001]
  }
}
```

| Field | Meaning |
| --- | --- |
| `name` | the character's name; it identifies the bot |
| `id` | its id as a creature, the same as in `/v1/creatures`; left out until it has been in the game, and another one after a new login on some servers |
| `state` | `waiting` (for its turn to log in), `connecting`, `online`, `leaving`, `offline` or `failed` (it will not try again) |
| `detail` | why it is in this state, in words; often empty |
| `vocation` | as the bots file has it, such as `knight`; may be empty |
| `sex` | `female` or `male`, from the bot's own profile |
| `temperament` | what it is like with others |
| `level`, `level_percent`, `experience` | `level_percent` is how far it is to the next level, 0 to 100 |
| `health`, `max_health`, `mana`, `max_mana` | points |
| `area` | the town whose surroundings it is in, on whatever floor; left out when no town is near or nothing is known yet |
| `home`, `city` | the city it lives in, and the one it is in or nearest to; left out where the bots do not live in cities |
| `journey` | the boat trip it has made up its mind to, also while it waits for a good moment; left out when there is none. `from` and `to` are cities, `why` is `home`, `hunting`, `shopping`, `friend`, `curiosity` or `liking`, `text` the same in words. Coming ashore is told as an event of the kind `story`: "sailed from Greendale to Port Amber to see a city new to them" |
| `place`, `direction`, `outfit` | where it is, which way it looks, what it looks like; the last known ones while it is offline |
| `online_since` | when it came into the game; left out while it is not in it |
| `doing` | `goal`: what it is after (left out if nothing); `kind`: `hunting`, `idle`, `shopping` or `walking`; `steps`: its plan down to the step it is at; `text`: the same as a short line; `monsters`: what the hunting ground it is out for is known for, most numerous first, empty when it is not on a hunting trip |
| `why` | why it chose that, as a sentence; may be empty |
| `scores` | every goal it weighed, its `band` (`casual`, `important` or `urgent`) and the score it got; a goal of a higher band goes first, within a band the highest score usually wins |
| `needs` | what it feels, each from 0 to 1 |
| `gold`, `bank` | gold on it; and in the bank, left out until the bank has told it |
| `wears` | what it wears and holds; `slot` is `head`, `necklace`, `back`, `armor`, `right_hand`, `left_hand`, `legs`, `feet`, `ring` or `belt` |
| `carries` | what is in its backpack |
| `lacks` | what it should not be without and is, in words |
| `skills` | `fist`, `club`, `sword`, `axe`, `distance`, `shielding`, `fishing`; `percent` is the way to the next level |
| `people` | whom it remembers, friends first; `kind` is `bot` or `player`; `score` above 0 is a friend, below 0 somebody to be wary of, and fades slowly; `standing` is what the bot calls them: `friend`, `partner` (they hunt together regularly), `rival` or `enemy`, and is left out for anybody else; `helped` (healing and presents count too), `hurt`, `stole` and `killed` count what they did, `hunted` how often the two hunted side by side; `memories` are the last five things there were between the two, the latest first: `what` is `helped`, `healed`, `gave`, `attacked`, `stole`, `killed`, `hunted` (side by side) or `picked_on` (the bot went for them); more may be added, with `at` and, if known, `place`. All of it survives a restart |
| `counts` | since the program started; `deals` are sales and purchases, `taken` is loot, `remedies` are potions and healing spells |
| `minutes` | how its time was spent since the program started |
| `sees` | the ids of the creatures it sees right now, without itself; look them up in `/v1/creatures` |

All of it is zero, empty or left out for a bot that has not been in the game since
the program started.

## `GET /v1/creatures`

Everybody at least one bot sees right now, **each one once**, the bots
themselves included.

```json
{
  "at": 1798128966589,
  "creatures": [
    {
      "id": 2001,
      "name": "Gerda",
      "kind": "npc",
      "place": { "x": 1000, "y": 1000, "z": 7 },
      "direction": "south",
      "health": 1.0,
      "outfit": { "type": 136, "colours": [78, 69, 58, 76], "addons": 0 }
    }
  ]
}
```

`kind` is `monster`, `npc` or `player` (a bot is a `player`). `health` goes from 0
to 1. `direction` is left out if nobody has seen it yet.

## `GET /v1/events`

What happened to the bots, oldest first. The last 1000 are kept, also from before
the program was started.

- `?after=ID`: only what came after this event
- `?limit=N`: at most so many (200 unless given); the latest ones, or with
  `after` the first ones after it

```json
{
  "at": 1798128966600,
  "last": 9,
  "events": [
    {
      "id": 9,
      "at": 1798128966500,
      "bot": "Ana Lind",
      "kind": "trade",
      "text": "buys 5 spear",
      "item": "spear",
      "count": 5,
      "place": { "x": 993, "y": 997, "z": 7 }
    }
  ]
}
```

| `kind` | What it is |
| --- | --- |
| `login`, `logout`, `death` | |
| `level` | a level gained or lost |
| `plan` | it takes up something else |
| `trade` | bought from or sold to an NPC |
| `loot` | taken out of a body or off the floor |
| `meal`, `remedy` | ate; drank a potion or cast a healing spell |
| `gear` | put something on or away |
| `story` | anything else worth telling, such as a fight or somebody's help |

`text` follows on the bot's name: "Ana Lind" + "buys 5 spear". `item`, `count` and
`place` are left out when there are none. `last` is the id of the newest event.

## `GET /v1/stream`

The live stream, as [server-sent events][sse]: `new EventSource(url)` in a
browser. It stays open and tells what changes, never the whole state.

To begin: open the stream, then fetch `/v1/bots` and `/v1/creatures`, then apply
what the stream has told since. Every message says how things are now, not by how
much they changed, so it does no harm to apply one that was already in the answer.

With `?after=ID`, or the `Last-Event-ID` header a browser sends by itself when it
reconnects, the events missed come first. Steps and creatures that were missed do
not come again: fetch both answers anew after a reconnect.

| Event | Data |
| --- | --- |
| `hello` | first of all: `{"version", "at", "last"}` |
| `bot` | `name` and those fields of the bot that changed, each whole; not `place` and `direction`, which the steps and creatures tell. At most about two a second for each bot |
| `steps` | `{"steps": [step, …]}`, see below |
| `creatures` | who came, changed and went, see below |
| `event` | something that happened, as in `/v1/events`; the only one with an `id` |
| `reset` | this reader was too slow and missed something: fetch `/v1/bots` and `/v1/creatures` again |

A line that begins with `:` is a sign of life and means nothing.

### `steps`

Every step of the bots and of the creatures they see, gathered for up to a tenth
of a second. Each step is told once, however many bots saw it.

```json
{"steps": [{"id": 1002, "at": 1798128966828, "ms": 420,
            "from": {"x": 998, "y": 997, "z": 7}, "to": {"x": 997, "y": 997, "z": 7}}]}
```

The creature leaves `from` at the time `at` and reaches `to` after `ms`
milliseconds: draw it moving between the two for that long. With `ms` 0 it did not
walk but is somewhere else at once: stairs, a ladder, a teleport.

### `creatures`

```json
{"at": 1798128966826,
 "changed": [{"id": 1003, "direction": "east"}],
 "gone": [2001],
 "sees": [{"bot": "Ana Lind", "more": [1002], "less": [2001]}]}
```

- `changed`: `id` and what is new about it. All fields for somebody nobody saw
  before. A `place` here means "is there now"; walking comes as `steps`.
- `gone`: nobody sees them any more. They may be anywhere.
- `sees`: which ids each bot sees that it did not (`more`), and no longer sees
  (`less`).

[sse]: https://developer.mozilla.org/en-US/docs/Web/API/Server-sent_events
