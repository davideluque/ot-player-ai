# The read-only API

A dashboard on the same machine can read what bots see and do. It sees player
names and positions, but no chat, accounts or passwords. It cannot give orders.

## Switching it on

Without `[api]` in `config.toml` the API is off. [The example](../config.example.toml)
sets `enabled = true` and `port = 7393`, serving `http://127.0.0.1:7393/v1`.
Set `enabled = false` under `[api]` if unused. Restart after changing it.

**There is no password. Never expose it through a proxy or tunnel.** It listens
only on IPv4 `127.0.0.1`. It accepts `localhost`, `127.0.0.1` and `[::1]` as
`Host` names, with or without a port. Only local browser origins get permission
to read replies.

## Building a dashboard without a game

`otbot fake` serves four invented bots on port 7373. Use `otbot fake 7391`
to choose another port. It needs no settings, server or accounts.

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

`GET` returns JSON except for the live stream. An accepted `OPTIONS` returns
an empty `204`. Errors have the form `{"error": "why"}`. More than 64 readers
get `503`, a foreign host `403`, other methods `405` and unknown paths `404`.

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
| `map` | an id based on region sizes, place names, kinds and centres, and hunting ground centres |
| `map_file` | an id of the map file alone: the one to keep pictures of the map under |
| `floors` | from the highest to the deepest; `ground` is true for the street |
| `places` | what the bots know by name; `kind` is `temple`, `depot`, `shop`, `bank` or `npc`; the `name` is the town's for a temple or depot, the NPC's otherwise |

## `GET /v1/bots`

`{"at": time, "bots": [bot, …]}`, ordered by name: every bot the program runs, in
the game or not. For the current limit and why it changed, see `otbot status`.
The optional [players page](DEPLOY.md#settings) comes from the game server.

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
| `vocation` | as the bots file has it, such as `knight`. Empty when left out, and once it has been seen on the beginners' island |
| `sex` | `female` or `male`, from the bot's own profile |
| `temperament` | what it is like with others |
| `level`, `level_percent`, `experience` | `level_percent` is how far it is to the next level, 0 to 100 |
| `health`, `max_health`, `mana`, `max_mana` | points |
| `area` | the town whose surroundings it is in, on whatever floor; left out when no town is near or nothing is known yet |
| `home`, `city` | the city it lives in, and the one it is in or nearest to; left out where the bots do not live in cities |
| `journey` | planned trip, including the wait. `from` and `to` are cities. `why` is `grown up` when leaving the beginners' island, otherwise `home`, `hunting`, `shopping`, `friend` or `curiosity`. `text` gives the reason in words. Arrival is a `story` event |
| `place`, `direction`, `outfit` | where it is, which way it looks, what it looks like; the last known ones while it is offline |
| `online_since` | when it came into the game; left out while it is not in it |
| `doing` | optional `goal`, `kind` (empty, `hunting`, `idle`, `shopping` or `walking`), current plan `steps`, short `text` and the hunting ground's `monsters`, most numerous first |
| `why` | why it chose that, as a sentence; may be empty |
| `scores` | every goal it weighed, its `band` (`casual`, `important` or `urgent`) and the score it got; a goal of a higher band goes first, within a band the highest score usually wins |
| `needs` | what it feels, each from 0 to 1 |
| `gold`, `bank` | gold on it; and in the bank, left out until the bank has told it |
| `wears` | what it wears and holds; `slot` is `head`, `necklace`, `back`, `armor`, `right_hand`, `left_hand`, `legs`, `feet`, `ring` or `belt` |
| `carries` | what is in its backpack |
| `lacks` | what it should not be without and is, in words |
| `skills` | `fist`, `club`, `sword`, `axe`, `distance`, `shielding`, `fishing`; `percent` is the way to the next level |
| `people` | whom it remembers across restarts. `kind` is `bot` or `player`. Use `standing` for `friend`, `partner`, `rival` or `enemy`. Strangers have no `standing`, even with a positive `score`. [Friendship starts at 2 by default](../behavior/relations.toml). Regular hunting partners take precedence over friends |
| `counts` | since startup. `meals`, `deals` (trades), `taken` (loot) and `remedies` count attempts, even if the server refuses them |
| `minutes` | how its time was spent since the program started |
| `sees` | the ids of the creatures it sees right now, without itself; look them up in `/v1/creatures` |

Each person has counts for `helped` (including healing and gifts), `hurt`,
`stole`, `killed` and `hunted` together. The last five `memories` come newest
first, with `at` and, if known, `place`. Values of `what` include `helped`,
`healed`, `gave`, `attacked`, `stole`, `killed`, `hunted` and `picked_on` (the
bot went for them).

Before first login a bot already has its configured name, sex and vocation,
a state and time accumulating in `minutes.offline`. While offline it keeps
the last known position and appearance, but `doing.kind` is empty.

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
      "id": 7,
      "at": 1798128960400,
      "bot": "Ana Lind",
      "kind": "plan",
      "text": "wants to hunt now",
      "topic": { "id": "hunt", "label": "hunt" },
      "detail": "turns to: hunt (chose hunt 0.70 (need.hunt 0.70) over hang_out 0.45)"
    },
    {
      "id": 8,
      "at": 1798128961200,
      "bot": "Ana Lind",
      "kind": "story",
      "text": "hunts cyclops near Greendale, tired of snake",
      "topic": { "id": "hunt", "label": "hunt" },
      "detail": "chooses the hunting ground at 1004, 1003, 7 (cyclops), tired of snake"
    },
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
| `login` | session began |
| `logout` | session ended. The character may still be in the game |
| `death` | `at` is when the bot learned of it. For a death discovered on reconnect, `place` is the last known position before the break |
| `level` | a level gained or lost |
| `plan` | it takes up something else |
| `trade` | tries to buy from or sell to an NPC |
| `loot` | tries to take something from a body or the floor |
| `meal`, `remedy` | tries to eat, use a potion or cast a healing spell |
| `gear` | tries to put something on or away |
| `story` | anything else worth telling, such as a fight or somebody's help |

The bot reports `trade`, `loot`, `meal`, `remedy` and `gear` before the server
confirms them. Read `text` after the bot's name. `item`, `count` and `place`
are left out when absent. `last` is the id of the newest event.

For a `story` or `plan`, `text` says what the character does in plain words.
A hunting ground uses the nearby town's name when the map has one.
When the bot gives a reason, both `text` and `detail` end with it. The
[reasons](adding-a-version.md) are “with nowhere else to go”, “went well
there last time” and “tired of” followed by the monster that made the
other ground lose the most appeal.
Two fields are optional.

- `detail` gives the exact log line when it says more, such as where a walk
  failed or how the bot scored its choices.
- `topic` has an `id` to filter by and a `label` to show. Stories can be about
  `hunt`, `fight`, `help`, `trade` or `travel`. More topics may appear.
  A plan uses the chosen goal, as in `doing.goal`. A story without a topic
  and a plan without a goal leave it out.

Older events keep their original text and have neither field.

## `GET /v1/stream`

Open the [server-sent events][sse] stream with `new EventSource(url)`.
Buffer messages while fetching `/v1/bots` and `/v1/creatures`, then apply them
in order. Repeat both reads on reconnect. Steps and creature changes are
never replayed.

After `hello`, the server replays retained events after `Last-Event-ID` or,
without that header, `?after=ID`. Browsers send the header on reconnect.

On `reset`, buffer new messages and refresh both snapshots. Fetch
`/v1/events?after=ID&limit=1000` with the last event ID you processed before
the gap. Ignore duplicate IDs. Only the newest 1,000 events survive, so older
history may be lost.

| Event | Data |
| --- | --- |
| `hello` | first of all: `{"version", "at", "last"}` |
| `bot` | `name` and changed fields, each whole. The first report may include `place` and `direction`. After that, see `steps` and `creatures`. At most about two a second for each bot |
| `steps` | `{"steps": [step, …]}`, see below |
| `creatures` | who came, changed and went, see below |
| `event` | something that happened, as in `/v1/events`; the only one with an `id` |
| `reset` | this reader fell behind and missed messages |

A line that begins with `:` is a sign of life and means nothing.

### `steps`

Steps from one bot per creature, gathered for up to a tenth of a second.
If all bots lose sight of a creature, its pending steps are dropped.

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
