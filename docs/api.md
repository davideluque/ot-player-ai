# The read-only dashboard API

Keep the dashboard on the same machine. The API has no password and shows
player names, positions and encounters. It has no chat feed or controls.
Keep the runtime file `events.jsonl` private too.

Without `[api]` the API is off. The [example settings](../config.example.toml)
enable it at `http://127.0.0.1:7393/v1`. Restart after changing `enabled` or `port`.
The listener uses IPv4 loopback only. The `Host` header accepts `localhost`,
`127.0.0.1` and `[::1]`, with or without a port. Serve browser pages locally.
Never expose the API through a proxy or tunnel.

For sample data, `otbot fake` runs four invented bots on port 7373.
`otbot fake 7391` chooses another port. It needs no settings, game or accounts.

## Reading responses

`GET /` and `GET /v1` return `version` ("v1"), `at` and `answers` (the six paths
below). GET returns JSON except on the stream. Accepted OPTIONS returns 204.
Errors use `{"error":"why"}`. Expect 403 for an unrecognised host, 404 for an
unknown path or bot, 405 for other methods and 503 above 64 concurrent readers.

Ignore unknown fields and event kinds. Optional fields marked **?** are
omitted when unknown. In a stream update, `null` clears a removed field.
Replace changed fields whole, including arrays and nested objects.

| Shape | Meaning |
| --- | --- |
| Time | Whole milliseconds since 1970 UTC, including all `at` fields |
| Place | `{"x":1000,"y":1000,"z":7}`. Smaller `z` is higher |
| Direction | `north`, `east`, `south`, `west`, `northeast`, `southeast`, `southwest`, `northwest` |
| Outfit | `{"type":138,"colours":[78,69,58,76],"addons":0}`. Colours run head, body, legs, feet |
| Named | `{"id":"hang_out","label":"hang out"}`. Use the id for comparisons. The label replaces underscores and dots with spaces |

## `GET /v1/world`

The world has four fields and no timestamp.

| Field | Meaning |
| --- | --- |
| `map` | Identifier based on region sizes, place names, kinds and centres, and hunting ground centres |
| `map_file` | Identifier of the map file alone, useful for caching map images |
| `floors` | Highest first. Each has `z`, `name` (such as "1 up", "ground floor", "1 down") and `ground` (true at 7) |
| `places` | Each has `name`, `kind` and `place` (centre). Temples use the town name. Depots use the matching town name or `depot {id}` when no town matches. Kinds are `temple`, `depot`, `shop`, `bank` and `npc` |

## `GET /v1/bots` and `GET /v1/bots/{name or id}`

The list returns `at` and `bots`, ordered by name, including bots out of the
game. A single lookup returns `at` and `bot`. Names ignore ASCII case.
Use `%20` or `+` for spaces.

| Bot field | Meaning |
| --- | --- |
| `name`, `id`? | Character name and last known creature id. The id can change on login |
| `state`, `detail` | `waiting`, `connecting`, `online`, `leaving`, `offline` or `failed` (no retry). Detail is a reason or an empty string |
| `sex`?, `vocation` | `female` or `male` and the configured vocation. Vocation is empty if unset or while seen on the beginners' island |
| `temperament` | Named. The supplied behaviours use `friendly`, `neutral`, `pushy`, `thief`, `killer`. It can start empty |
| `level`, `level_percent`, `experience` | Level, progress to the next level (0–100) and experience points |
| `health`, `max_health`, `mana`, `max_mana` | Points |
| `place`?, `direction`?, `outfit`? | Last known position, facing and appearance |
| `area`? | Town of the nearest temple within 250 tiles, ignoring floor |
| `home`?, `city`? | Home city and current city. The latter favours a temple in the same connected region |
| `journey`? | Planned trip with cities `from`, `to`, reason `why` and explanation `text`. Reasons are `grown up`, `home`, `hunting`, `shopping`, `promotion`, `friend`, `curiosity`. A promotion can be in the same city |
| `online_since`? | Approximate start of the current session |
| `doing`, `why`, `scores`, `needs` | See below |
| `gold`, `bank`? | Coin value worn or visible in the backpack, and last known balance |
| `wears`, `carries` | Lists of items with `name` and `count`. Only worn items have `slot`. Carries shows the open backpack's top level |
| `lacks` | List drawn from `no backpack`, `nothing to shoot with`, `no weapon`, `no food`. The last entry can end in ` (and no money to put it right)` |
| `skills` | Each has `name` (`fist`, `club`, `sword`, `axe`, `distance`, `shielding`, `fishing`), `level` and `percent` towards the next level |
| `people` | Remembered encounters, highest score first. See below |
| `counts` | `logins`, `deaths`, `steps`, `meals`, `deals`, `taken`, `remedies`. The last four count attempts, one per action |
| `minutes` | Whole minutes in each of `hunting`, `idle`, `shopping`, `walking`, `offline` |
| `sees` | Sorted creature ids in sight, excluding itself. Present in snapshots only |

Slots are `head`, `necklace`, `back`, `armor`, `right_hand`, `left_hand`,
`legs`, `feet`, `ring` and `belt`. Counts and minutes cover this run.
Before login some values are zero or empty. Away from the game the bot
clears `online_since`, `doing`'s contents, `why`, `scores` and `sees`.
Other observations can still describe its last session.

### Goals and activity

`doing` contains an optional Named `goal`, activity `kind` (empty, `hunting`,
`idle`, `shopping` or `walking`), plan `steps` from broad to specific, display
`text` and `monsters` on the chosen ground, most numerous first. Steps use
spaces for underscores. The text starts with a capital and combines the goal
label and final step if they differ. Either can appear alone. A follower's
step can say `letting {name} go first` or `with {name}: taking what is its own`.
A healer's step can say `healing {name} with {words}`.

| Goal id | Plan in the behaviour files | Story when abandoned |
| --- | --- | --- |
| `hang_out` | `stand_somewhere` | gives up standing about |
| `rest` | `stand_around` | gives up resting |
| `shop` | `visit_shop` | gives up shopping |
| `bank` | `visit_bank` | gives up going to the bank |
| `restock` | `get_what_is_missing` | gives up stocking up |
| `hunt` | `go_hunting` | gives up hunting |
| `meet_people` | `stay_in_town` | gives up meeting people |
| `travel` | `take_a_boat` | gives up travelling |
| `log_off` | `take_a_break` | gives up logging off |
| `sleep` | `go_to_bed` | gives up going to bed |

Depot visits are steps in plans. Promotion uses `travel`, even on foot.
The journey then has `why` set to `promotion` and `text` like
`to be promoted by {name}`.

`scores` lists each Named `goal`, its `band` and numeric `score`. Positive
scores compete in the highest available band (`urgent`, then `important`,
then `casual`). The supplied goals are casual except for `restock`, which
is important. Close scores and commitment to a plan can affect the choice.

`why` starts with `Chosen for` and the factors or `Chosen with a score of`
and the score. It can include the next best score. It is empty without
a positive score for the chosen goal. Each entry in `needs` has `id`
(`restless`, `errands`, `hunt`, `tired`), `label` and `value` from 0 to 1.
Scores and needs are rounded to hundredths.

### People

Each has `name`, `kind` (`bot` or `player`), `score`, optional `standing`,
counts `helped` (including healing and gifts), `hurt`, `stole`, `killed`,
`hunted` together, and up to five recent `memories`, newest first.
A memory has `at`, optional `place` and `what` (`helped`, `healed`, `gave`,
`attacked`, `stole`, `killed`, `hunted` or `picked_on` for a fight the bot started).

Use `standing` for `friend`, `partner`, `rival` or `enemy`. Strangers have none.
[By default](../behavior/relations.toml) friendship starts at 2. A positive
score and three hunts together in 14 days give `partner` priority.

## `GET /v1/creatures`

Returns `at` and `creatures`, one per visible id, including the bots.
Each has `id`, `name`, `kind` (`monster`, `npc` or `player`, including bots),
`place`, optional `direction`, `health` as a fraction from 0 to 1 and `outfit`.

## `GET /v1/events`

Returns `at`, `last` (newest retained id, zero if empty) and `events` oldest
first. Up to 1,000 survive across runs when the event file is available.
`?limit=N` selects the latest N (default 200, maximum 1,000).
With `?after=ID&limit=N` it selects the first N after that id.
Page using the final returned event's id, since `last` may be further ahead.

Every event has `id`, `at`, `bot`, `kind` and `text` to read after the bot's
name. Optional `place` is the bot's position. Item actions also have `item`
and `count`. The text below uses braces for values.

| Kind | Text or meaning |
| --- | --- |
| `login` | `logged in`, without a place |
| `logout` | `logged out`. The character may still be in the game |
| `death` | `died`. On reconnect, discovery time and last known position before the break |
| `level` | `reached level {n}` or `fell back to level {n}` |
| `trade` | `buys {count} {item}` or `sells {count} {item}` |
| `loot` | `takes {count} {item}` or `picks up {count} {item}` from the ground |
| `gear` | `puts on {count} {item}` or `puts away {count} {item}` |
| `meal` | `eats {item}`, count 1 |
| `remedy` | `uses {item}`, count 1, or `casts {words}` without item, count or a friend's name |
| `plan` | `wants to {label} now`, `wants to go to the bank now` or `has nothing in mind right now` |
| `story` | Encounters, journeys, hunt decisions, depot moves and other news |

Trade, loot, gear, meals and remedies report attempts. Drinking and casting
can produce separate remedies in quick succession. Attack spells and runes
do not count as remedies. World Chat lines have no event kind.

Plans and stories can have a Named `topic` and extra log text in `detail`.
Plans use the chosen goal as topic, omitted when none is chosen. Their detail
reads `turns to: {goal or nothing} ({reason})`. Story topics are optional.

| Story topic | Examples |
| --- | --- |
| `hunt` | `hunts {prey} near {town}`, `is asked by {name} to leave the place, and goes` |
| `fight` | `is attacked by {name}`, `fights back against {name}: {reason}`, `fights back with {what}` |
| `help` | `comes to help {friend} against {attacker}`, `gets help from {name}`, `is healed by {name}` |
| `travel` | `wants to be promoted and goes to {name}`, `puts off the promotion after visiting {npc}: {reason}` |
| `trade` | `is promoted now`, `is already promoted` |
| Omitted | `calls {n} friends for help against {name}`, `keeps {count} {item}`, `skips depot, no free booth` |

A call counts possible helpers. Up to three may join against one attacker.
Defence decisions can give the odds in `detail`.

An abandoned plan can add a reason such as `finds no way there`. Ordinary
failures give the goal id, step and any walk failure in `detail`. A stalled
errand gives elapsed time, location and activity. The topic is
`hunt` for hunting, `trade` for shopping, banking or restocking, `travel`
for a trip and absent otherwise.

A hunt names the prey with the greatest total experience (number present
at spawn times experience each). With no prey it says `goes hunting`.
The nearby town appears when known. Detail gives the ground coordinates.
Both lines may end with "with nowhere else to go", "went well there last
time" or "tired of" and a monster name.

Depot moves appear only after both windows agree. These stories omit
`topic`, `item` and `count`. Their text reads
`puts {count} {item} into the depot, {total} there now` or
`takes a {item} out of the depot` (sometimes "an").

## `GET /v1/stream`

Open a server-sent event stream with `new EventSource(url)`. Buffer updates
while fetching bot and creature snapshots, then apply them in order.
Repeat on reconnect. Only numbered events can be replayed.

| Stream event | Data |
| --- | --- |
| `hello` | First message with `version`, `at` and `last` |
| `bot` | `name` and changed fields. Only the first report can include `place` and `direction`. Update them by creature id thereafter |
| `creatures` | `at`, `changed`, `gone` and `sees` as below |
| `steps` | `steps` array as below |
| `event` | One event as in `/v1/events`. Only these messages set the stream id |
| `reset` | `{}` when the reader falls behind |

After `hello`, the server replays retained events after `Last-Event-ID` or,
in its absence, `?after=ID`. Without either it sends only new events.
On `reset`, buffer updates, refresh both snapshots and fetch
`/v1/events?after=ID&limit=1000` from your last processed id. Skip duplicates.
The API can also lose individual reports if its input queue fills.
A line starting with `:` is a keepalive.

### Creatures and steps

The API normally checks bot status every half second and batches creature
changes and steps every 100 ms. One bot reports each creature's movement.
Bots report their own movement when in view.

```json
{"at":1798128966826,
 "changed":[{"id":1003,"direction":"east"}],
 "gone":[2001],
 "sees":[{"bot":"Thorvik Grim","more":[1002],"less":[2001]}]}
```

`changed` gives the id and changed fields, or the whole creature on arrival.
A `place` update sets its current position. Remove ids in `gone` from the
shared view. Update each named bot's visible ids with `more` and `less`.

```json
{"steps":[{"id":1002,"at":1798128966828,"ms":420,
           "from":{"x":998,"y":997,"z":7},"to":{"x":997,"y":997,"z":7}}]}
```

Animate from `from` to `to` starting at `at` for the estimated `ms`
milliseconds. Zero means an immediate change, such as stairs or a teleport.
Pending steps disappear when all bots lose sight of the creature.
