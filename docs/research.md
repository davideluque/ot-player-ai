# Behavior research and chosen design

Research round of 2026-12-23: three parallel readers, sources read on the web only. No code was copied or run. Most of these projects are GPL or unlicensed, so we take ideas, never code.

## What others do

| Source | License | Works | Does not work | We take |
|---|---|---|---|---|
| **Veloren** (Rust RPG): `rtsim` world brain + fast agent layer | GPL-3.0-or-later | Slow brain writes only an intent, a fast layer executes it and owns reflexes. Per-NPC sentiment map (−1..1, named thresholds, slow decay, capped size). Cancel hooks. A backtrace of the running action stack. | Behaviors are Rust closures (recompile to change). Sentiment numbers hard-coded. One 369 KB combat file. | The intent/reflex split, the sentiment model for "who helped or hurt me", cancel hooks, the backtrace in the debug view. |
| **mod-playerbots** (AzerothCore) | GPL-2.0-or-later | Triggers → actions with relevance, multipliers that can veto, `isUseful`/`isPossible` with a logged reason. Hunting spots generated from spawn data by level. Full AI only near real players. | Hand-tuned magic floats, names wired by strings that fail silently, weighted-random routines, cheated supplies, freezes from stuck movement. | Spots from spawn files, the target filter ("not already taken" becomes a personality check), reason logging, names validated at load. |
| **SabrehavenServer** fake players | GPL-2.0-or-later headers | Staggered logins, random outfits. | They stand still and turn. No AI at all. | Staggered logins only. |
| **StressBotBenchmark** (C#, protocol 10.98) | none (all rights reserved) | Login pacing, reconnect. | Random steps, byte-scanning instead of parsing. | Nothing beyond pacing. |
| **tibia-playerbots-project** (bots inside TFS 1.5 8.60) | GPL-2.0 | Hunts as map regions scored against gear, supplies and danger. Typed reasons to leave a hunt. Verify each step, then re-evaluate. "Rest at the depot, never stop." | A fixed utility table makes clones: at 100 bots, kills per bot-hour fell from 178 to 41 through crowding at shops and spawns. Two source files over 150 KB. | Area hunts, leave reasons, crowd avoidance from the start, small files. |
| **OTClientV8 CaveBot / TargetBot** | MIT | A tiny action vocabulary (goto, use, say, buy, sell, deposit), each returning true, false or retry. Target priority rules. An unstick ladder. | Identical loops on exact tiles with fixed timing; no reason to ever stop. | The action vocabulary as tree leaves, target scoring, the unstick ladder. |
| **F.E.A.R.** (Orkin, GDC 2006) | talk | Goals and actions share data only through working memory. Barks explain intent. | Planning cost; fixed world state. | Blackboard-only coupling. No GOAP: our plans are short, known chains. |
| **Halo 2/3** (Isla, GDC 2005) | talk | Prioritized children where a higher sibling can interrupt. Event "stimulus" behaviors that live 1–2 s. Shared trees with per-character running state. Previous-winner bonus against dithering. | Float priorities unmanageable past 20 choices; ~10k parameters. | Reactive priority selector, timed reactions, shared immutable trees. |
| **The Sims** (Zubek, *Needs-Based AI*) | paper | Decaying needs, urgency steep when a need is low, weighted-random among the top few, personality as per-need multipliers, reward only on completion. | Global tuning knobs; brittle for triggered behavior. | Need curves, top-few random choice, discrete traits that unlock rare actions. |
| **Utility AI** (Mark & Lewis, GDC 2015; *Game AI Pro 3* ch. 13) | talk, book | Inputs clamped to 0–1, run through a few preset curves and multiplied; a zero vetoes. | Commitment bonuses only move where oscillation happens; needs a tuning view. | The scoring formula, and a debug view that shows every factor. |
| **Radiant AI** (Oblivion), **Ultima Online**, **Nemesis** (Shadow of Mordor), **Dwarf Fortress** | talks, posts | Narrow counters per kind of deed beat one notoriety scale. Memory of specific encounters, surfaced in one spoken line. Only extreme traits matter. | Unlimited goals made NPCs murder each other for food; it shipped toned down. | Hard gates before scoring for antisocial acts, never just a low score. A per-pair ledger with separate counters. |
| **Rust crates**: bonsai-bt (MIT), big-brain (Apache-2.0, Bevy only), dogoap (MIT), pathfinding (MIT/Apache-2.0) | | | None fits data-defined trees with priority interruption without pulling in a framework. | Hand-roll the engine (a few hundred lines). |

## Chosen design

1. **Two speeds.** A slow chooser (needs → goal → plan) and a fast reflex layer. They meet only in the bot's memory and in three intent channels: movement, target and voice. One component owns each channel, so a reflex and a plan can never both steer.
2. **Memory.** My state, what I see, timed events, needs (0–1, decaying), one mood value (−1..1, drifting back to the personality's baseline), and a ledger per character I met: affinity −1..1 plus counters (helped, attacked, killed, stole), slow decay, capped size. Memory persists between sessions; plans do not.
3. **Scoring.** `score = weight × bias(personality, mood, routine) × Π curve(input)`. Inputs come only from memory, each is clamped to 0–1, and a zero vetoes. Every factor is logged for the debug view.
4. **Commitment.** Goals sit in bands (urgent, important, casual). Within a band the running goal gets a bonus, a challenger must lead for several evaluations, and goals have a minimum run time. Scores are recomputed about once a second and on events. A fresh choice is weighted-random among near-ties, so bots do not become clones.
5. **Plans.** Behavior trees written as TOML data that names Rust pieces, validated at load (an unknown name stops the start) and reloadable while running. Nodes: sequence, reactive priority selector, condition, action, wait, repeat, random, cooldown. Leaves do one small step and return success, failure or running, with retry caps and a cancel hook.
6. **Reflexes.** A fixed-priority list ticked before the plan (heal, flee, fight back). A reflex suspends the plan; a long interruption forces a new choice.
7. **Reactions.** Events trigger short lines or gestures, with a cooldown per reaction, a global chat budget, and the server's own word filter applied first.
8. **Personality.** Five numbers (brave, greedy, social, lazy, patient) plus zero to two rare traits (helper, thief, bully, killer, vengeful), drawn once per bot from the rates in `behavior.toml`.
9. **Bad behavior is an ordinary goal** scored from trait × grudge × mood × advantage × risk, behind hard gates: the real-player switch, the server's PvP rules, level protection and an hourly cap. Revenge needs no trait, only a grudge and courage. All rates, multipliers, caps and the switch live in `behavior.toml`.
10. **Knowledge.** Generated from the server's files: hunting areas from spawn clusters indexed by level, monsters, spells, shops, key places. Choices among good-enough areas and shops are randomized and remember crowding.
11. **Small files.** One file per system; the two projects that did not do this now have files no one dares to touch.
12. **One language.** (Decided 2026-12-23, replacing the first plan of Lua scripts.) All logic is Rust; goals, plans, lines and numbers are TOML that only names Rust pieces. The data stays data: no expressions, no control flow beyond sequence / first-of / one-of. A new condition or action costs a rebuild; in exchange every file is checked in full at startup (every chat line against the server's word filter too), bots are cheaper, and there is one place to debug. The catalog of pieces is the seam for a scripting language later.

## Recent work (2021–2026)

Second round, 2026-12-23: one reader, web only, nothing copied or run. Sources marked (snippet) were seen only in search results; the Kingdom Come talk itself is behind GDC Vault, so only its abstract was read.

| Source | What it shows | We take |
|---|---|---|
| **Erenshor** (closed-source game, "SimPlayers"; [store page](https://store.steampowered.com/app/2382520/Erenshor/), [wiki](https://erenshor.wiki.gg/wiki/SimPlayers), Steam discussions) | State machines and decision trees, no language model. Chat is a keyword parser over real state ("where are you", "level", "what are you doing"). Reply rates are capped: about 20% answer a shout, 40% a hello, 100% when named. They remember how you treated them; "sorry" clears a grudge. Players praise: progress without you, distinct personalities, banter. Players call fake: the same few replies, everyone greeting at once, unlooted corpses, kill-stealing, standing and staring. Loot theft, party kicks and going AFK were built on request and then removed: "fun to talk about, not fun when it happens". | Capped reply rates with staggered delays. Answers from real state. A per-listener memory of what was already said. Never greet twice. Bad behavior stays rare, gated and easy to switch off. |
| **Kingdom Come: Deliverance II** ([GDC 2026 abstract](https://gdcvault.com/play/1035718/Supporting-Thousands-of-NPCs-in)) | About 2,400 NPCs with levels of detail for AI, kept invisible to the behavior scripts. Standard logic moved from script into code. | Plans never know how often they are ticked. (Also one more vote for logic in code.) |
| **Unreal Engine 5**: [Smart Objects](https://dev.epicgames.com/documentation/unreal-engine/smart-objects-in-unreal-engine-overview), [StateTree](https://dev.epicgames.com/documentation/unreal-engine/statetree-selectors-overview), Mass (proprietary engine, docs only) | A place carries data, not logic: slots with tags for what it offers; an agent finds one by tag, claims it, walks, uses and releases it. Selection modes include "random weighted by utility". Update rate varies with distance from the player. | Places with slots and claims (below). Our scorer already covers the rest. |
| **Beyond Playtesting** ([arXiv 2512.02358](https://arxiv.org/abs/2512.02358)), **SIMA 2** ([arXiv 2512.04797](https://arxiv.org/abs/2512.04797)) | Both use language models, which we do not. Useful parts: player archetypes found in real data (steady, novice, wealthy elite, casual, high-skill), a session model (offline, online, market, battle), reactions that differ by archetype (after a loss one buys gear, another logs off), and checking a population by its distributions and by how it answers a rule change. | Measures, below. Routines per personality in milestone 3. |
| **Human-likeness judging** ([Microsoft, CHI 2023](https://ar5iv.labs.arxiv.org/html/2303.02160)), **battle-royale bot study** ([2021](https://gamedeveloper.com/design/-user-research-ai-designs-in-battle-royale-games)) | People call movement human when it is smooth, goes somewhere, avoids collisions and responds to things around it. Tells: staring at nothing, aimless wandering, running into walls, never retreating, poor gear. | A checklist for movement and hunting; a blind side-by-side test. |
| **2009scape Adventure Bots** (AGPL), **Dragon's Dogma 2 pawns**, **Halo Infinite bots** (GDC 2022) | Community line pools were the best-liked part; bots taking a player's resource annoyed people; repeated lines are the first thing players notice; bots built by copying what real players do at each skill level. | Large line pools; resource manners. |
| **Open Tibia** | Nothing comparable found, in Rust or otherwise: only fake online counts and simple in-server stand-ins. | Nothing. |

### What changes in our design

1. **Places with slots** (milestone 2). The depot, shop counters and the temple become generated data: a place offers something ("deposit", "buy potions", "stand around") and has a few spots. A bot claims a free spot, walks there, uses it and releases it; a claim times out, and a person standing on the spot cancels it. Doorways get no spots. Plans then say "go to a place that offers X" instead of naming tiles, and two bots never head for the same tile.
2. **Chat without tells** (milestone 2). Each thing a player says gets at most a few answers: a reply chance per bot (higher when named), staggered delays, one reply per bot. A bot never greets someone it already greeted this session, remembers what it recently said to each listener, and answers "where are you / what level / what are you doing" from its real state.
3. **Manners** (milestone 3). A bot loots its own kills, leaves alone a monster a person is fighting, and never stands idle outside resting places.
4. **Bad behavior stays, but cautious** (milestones 3–4). The project wants thieves and the odd killer; Erenshor's experience says players enjoy the idea more than the event. So the rates start low, everything aimed at a real player sits behind its own switch, and a bot in a person's party never plays badly on purpose.
5. **Party** (milestone 4). A few chat verbs (attack, wait, follow, run), "give me a minute" when asked mid-task, and no logging off while grouped with a person.
6. **Thinking less when nobody watches** (only when there are many bots). Slower goal scoring away from people; reflexes always at full rate; plans unaware of it.

Not adopted: language models or any training, simulating progress while offline (it would mean writing to the server's database), hand scripts per encounter, a rewrite around state trees or an entity system.

### Measuring "feels human" with plain numbers

- Chat: repeated lines per listener; answers per player message; share of lines that mention something true.
- Movement: path length against the shortest path; refused steps and reversals per 100 steps; seconds spent in a doorway.
- Idle: share of time standing with no goal outside resting places.
- Hunting: unlooted corpses; attacks on monsters someone else was fighting; how often a hurt bot retreats.
- Population: time split between town, hunting, shops and offline per personality; session lengths.
- A blind test: short side-by-side clips of a bot and a person; the bots pass when guesses are near chance.

One thing for the server owner to know: bots are real connections, so they raise the server's public online count. Server lists may treat that as inflating the count.
