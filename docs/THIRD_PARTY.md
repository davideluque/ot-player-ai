# Third parties

The workspace has no project licence declared. That choice belongs to the
owner. This inventory covers the dependencies in [Cargo.lock](../Cargo.lock)
and the formats the program uses.

## Direct dependencies

Versions come from the lockfile. Licences come from the package manifests.

| Library | Version | Licence | Use |
| --- | --- | --- | --- |
| anyhow | 1.0.105 | MIT OR Apache-2.0 | Error handling |
| num-bigint | 0.5.1 | MIT OR Apache-2.0 | Login |
| roxmltree | 0.20.0 | MIT OR Apache-2.0 | XML data |
| rusqlite | 0.37.0 | MIT | Bot memories, with bundled SQLite |
| serde | 1.0.230 | MIT OR Apache-2.0 | Data structures and settings |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | Server data, accounts, API, status, reports and recordings |
| thiserror | 2.0.24 | MIT OR Apache-2.0 | Protocol and data errors |
| tokio | 1.55.0 | MIT | Network, timers, tasks and signals |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | Settings, behaviour and learning output |

## Indirect dependencies

The lockfile gives exact versions, including build tools and platform packages.

- **MIT** — bytes, libsqlite3-sys, mio, tokio-macros, winnow, zmij.
- **MIT OR Apache-2.0** — autocfg, bitflags, cc, equivalent, errno,
  fallible-iterator, fallible-streaming-iterator, find-msvc-tools, hashbrown
  (both versions), hashlink, indexmap, itoa, libc, num-integer, num-traits,
  pin-project-lite, pkg-config, proc-macro2, quote, serde_core, serde_derive,
  serde_spanned, shlex, signal-hook-registry, smallvec, socket2, syn,
  thiserror-impl, toml_datetime, toml_parser, toml_writer, vcpkg,
  windows-link (both versions), windows-sys.
- **Zlib** — foldhash.
- **Unlicense OR MIT** — memchr.
- **(MIT OR Apache-2.0) AND Unicode-3.0** — unicode-ident.
- **Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT** — wasi.

The [CI](../.github/workflows/ci.yml) and [package](../.github/workflows/package.yml)
workflows use checkout, Rust toolchain setup and Rust caching. Packaging also
uses artifact upload and download. These actions run on GitHub.

## Game formats and content

- `ot-protocol` implements the 8.60 client wire for The Forgotten Server and
  Canary, including login, framing and message layouts. Login selects the
  plain client layout without OTClient extensions. The [examples](../messages/README.md)
  use the neutral types in `ot-game`. The XTEA reference values in the
  protocol tests come from a server test client.
- `ot-data` reads the server's map, items, appearances, XML, JSON and Lua
  data. This includes NPC offers, spells, loot and ingredients.
- `ot-bot` profiles describe the server rules, including words and replies
  used in game. `ot-sim` supplies a small server for tests.

The owner supplies the game files separately at runtime. Keep them out
of this repository and the packages. Tibia belongs to CipSoft GmbH.
Game names appear in settings, examples, tests and documentation.
