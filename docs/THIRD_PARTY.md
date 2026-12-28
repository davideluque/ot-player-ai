# Third parties

What this project takes from others: libraries, and knowledge about the game's
protocol and file formats. Written on 2026-12-24, looked through on 2026-12-27; update it when a dependency or a
source changes.

The project itself has no license yet. That choice is the owner's.

## In short

- Every library the programs are built with is under MIT, Apache-2.0 or a similar
  permissive license. None is GPL, LGPL or MPL.
- No code, data or text was copied into this repository from the game client, the
  game server or any other project. What was taken from them is knowledge: how the
  packets and files are laid out, and how the server behaves.
- No game files are in git: no map, no item or monster files, no sprites. The
  program reads them at run time from the server folder its owner points it at.
- Nothing found here would stop the owner from choosing any license for this code.
  Two things to know before choosing are under "Things to weigh" at the end.

## Libraries the programs are built with

Named in the `Cargo.toml` files:

| Library | Version | License | Used for |
|---|---|---|---|
| anyhow | 1.0.105 | MIT OR Apache-2.0 | error messages |
| num-bigint | 0.5.1 | MIT OR Apache-2.0 | the RSA step of the login |
| rusqlite | 0.37.0 | MIT | the memories, with SQLite itself built in (public domain) |
| roxmltree | 0.20.0 | MIT OR Apache-2.0 | reading the server's XML files |
| serde | 1.0.230 | MIT OR Apache-2.0 | reading config files, writing status |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | `otbot status --json` |
| thiserror | 2.0.24 | MIT OR Apache-2.0 | error types of the protocol crate |
| tokio | 1.55.0 | MIT | network and timers |
| toml | 1.2.3 | MIT OR Apache-2.0 | config and behavior files |

Brought in by those (from `Cargo.lock`): bitflags 2.13.2, cc 1.15.0,
fallible-iterator 0.3.0, fallible-streaming-iterator 0.1.9, find-msvc-tools 0.1.18,
hashbrown 0.15.5, hashlink 0.10.0, pkg-config 0.3.34, shlex 2.0.1, smallvec 1.16.7,
vcpkg 0.2.15 (MIT OR Apache-2.0); autocfg 1.5.2, equivalent 1.0.3, indexmap
2.15.0, pin-project-lite 0.2.19 (Apache-2.0 OR MIT); errno 0.3.15, hashbrown 0.17.2,
itoa 1.0.19, libc 0.2.192, num-integer 0.1.47, num-traits 0.2.19, proc-macro2
1.0.107, quote 1.0.47, serde_core 1.0.230, serde_derive 1.0.230, serde_spanned
1.1.3, signal-hook-registry 1.4.9, socket2 0.6.7, syn 3.0.10, thiserror-impl
2.0.24, toml_datetime 1.1.3, toml_parser 1.1.7, toml_writer 1.2.0, windows-link
0.2.1 and 0.101.0, windows-sys 0.61.2 (MIT OR Apache-2.0); bytes 1.12.2, mio 1.2.6,
libsqlite3-sys 0.35.0, tokio-macros 2.7.2, winnow 1.0.5, zmij 1.0.23 (MIT); foldhash 0.1.5 (Zlib); memchr 2.8.4 (Unlicense OR
MIT); unicode-ident 1.0.27 ((MIT OR Apache-2.0) AND Unicode-3.0); wasi 0.11.1
(Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT).

To list them again: `cargo metadata --format-version 1`, field `license` of each
package.

Tests and packaging on GitHub use `actions/checkout` (MIT),
`dtolnay/rust-toolchain` (MIT) and `Swatinem/rust-cache` (LGPL-3.0). Packaging
also uses `actions/upload-artifact`. None ship with the program.

## What follows the game client and the game server

The bots must speak exactly what an 8.60 server expects, and read the server's own
files. Two programs were read to learn that. Neither is part of this repository,
and no file of theirs was copied or translated.

| Read | Its license | What was learned from it |
|---|---|---|
| The web client the owner runs (an OTClient port) | MIT | Which packets a client sends and in which order; how it reads what the server sends. |
| The game server (The Forgotten Server 1.8, 8.60 downgrade) | GPL-2.0 | The exact layout of every packet it writes; the formats of its data files; how it decides things a bot has to live with. |

Where this repository follows them closely, because it has to in order to work:

- `crates/ot-protocol`: packet numbers, the order and size of the fields in each
  packet, the frame (length, Adler-32, XTEA) and the RSA step of the login. The
  readers here mirror the server's writers field by field. The 1024-bit RSA
  modulus in `rsa.rs` is the public key that Open Tibia servers and clients have
  shared for years; it is a number, published everywhere, and can be replaced in
  the config file.
- `crates/ot-data`: readers for the server's file formats (the binary map and
  item files, the XML item, spawn and monster files, the Lua tables of monsters,
  NPC shops, spells and the chat filter). They read those formats; they contain no
  part of the files.
- `crates/ot-bot`: rules that copy what the server does so that a bot predicts it
  correctly, for example which tiles its path finder avoids, how long a body
  belongs to its killer, and the wording of a few server messages the bots
  recognize ("You lose 12 hitpoints due to an attack by ...").
- `crates/ot-sim`: a small stand-in server for the tests, written from what the
  real one was seen to send. It imitates behavior; it shares no code.
- One test in `crates/ot-protocol/src/xtea.rs` checks against numbers produced
  once with a test script from the server's build folder.

## Ideas from other projects

These were read for ideas before the brain was written: Veloren, mod-playerbots,
SabrehavenServer and tibia-playerbots-project (all GPL), OTClientV8's CaveBot (MIT),
StressBotBenchmark (no license), and talks and papers about F.E.A.R., Halo, The Sims,
utility AI and Radiant AI. Only ideas were taken, in our own words and our own code: no
code, data or text. Their code was not run. What came from which is in the history of
this repository (`git log --all -- docs/research.md`).

## Names and game content

Item, monster, spell and place names appear in the behavior files, the tests and
the docs ("gold coin", "health potion", "exura", "Rashid"). They are names the
server's files use, and the game they come from, Tibia, belongs to CipSoft GmbH.
This project is not connected to CipSoft. The lines the bots say were written for
this project.

## Things to weigh before choosing a license

1. **The server is GPL-2.0 and was read closely.** What was taken is how its
   packets and files are laid out, which a compatible program has no choice
   about. No code was copied, and the Rust code is organized in its own way. In
   our reading that leaves the choice of license free. It is still the one place
   where a careful owner might want a second opinion, above all for
   `crates/ot-protocol`, and above all if that crate is later reused for a Rust
   server.
2. **Game names.** A license chosen for this code covers the code. It gives
   nobody rights to Tibia's names or content, and the game files must stay out of
   the repository whatever the license.
