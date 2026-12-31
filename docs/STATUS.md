# Status

The [example settings](../config.example.toml) select `canary-860`.
Leaving out the profile selects `tfs-860`. For the owner's server, use only
a revision cleared after a clean two-hour round with 15 bots on a copy.
[Installation and settings for three bots](DEPLOY.md#settings) explain how
to start small. Issue #75 lists the order of work.

## What to look for in play

- **Company.** Groups choose a ground with their companions' bad hunts in
  mind. A melee fighter can lead, ranged fighters keep back and a healer
  can help the front line. Followers collect their loot before catching up.
- **Fights.** Bots can use a potion between healing spells. Against a player
  who keeps hitting, a stronger bot usually fights back. Up to three friends
  can answer a call. Check that they stop when the attacker dies, disappears
  or stops hitting. Keep the [player settings](SECURITY.md#players-in-the-game)
  in mind when comparing rounds.
- **Town.** On Canary a bot can store rare finds and return for better gear.
  It remembers the contents it saw. Where promotion is available, a bot
  saves for the trip and the fee. The ruler's answer matters.
- **World Chat.** On Canary bots can share recent news and answer questions.
  They pause between stories and give players time to speak.
- **Operations.** [Add accounts](DEPLOY.md#accounts) without replacing existing
  ones. Check the [private daily report](DEPLOY.md#reports) for deaths,
  failed errands, fights, unanswered lines and hourly load. Look in the
  local log for `was slow` when a turn or incoming data took at least 100 ms.

## Limits

- Hunting levels and earnings are estimates. A bot can try a weapon, spell
  or rune before discovering that it does no damage.
- The backpack view misses coins inside nested bags. Depot visits need
  a free booth and can end early under attack.
- After three tries without progress, look for `stuck` in `otbot status`.
  A lost connection can leave the character in the game. Check for
  unconfirmed logouts.
- [Recordings](learning-format.md) can be analysed with `otbot learn`.
  The resulting habits and routes do not change play.
