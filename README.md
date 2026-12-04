# mtg-cube
Magic: The Gathering jumpstart-cube skill and checker for deckdumpster, as a Claude Code plugin

## Usage

In Claude Code, the `check_cube` tool takes a `mode` and the decks to check. On the command line,
`mtg-cube-check` gives the same text; it exits 0 when nothing fails, 1 when a rule fails and 2
when the decks cannot be fetched or judged. Both use the deckdumpster sign-in Claude Code holds.

| `check_cube` | Command line | Checks |
|---|---|---|
| `{mode: "pack", deck_ids: [ID, …]}` | `pack --deck ID` | each deck as one jumpstart pack |
| `{mode: "pack", group: NAME}` | `pack --group NAME` | every deck of the group, each as one pack |
| `{mode: "cube", group: NAME}` | `cube --group NAME` | the group as a cube |
| `{mode: "copies", group: NAME}` | `copies --group NAME` | `cube-copies` alone, for a partial or test group |
| `{mode: "allocate", group?: NAME, plan?: PLAN}` | `allocate --group NAME \| --plan FILE` | the owned, unassigned copies planned across saved and planned packs |

`pack FILE` (or `pack` with the document on stdin) checks one saved `get_deck` result.

`cube` gives each deck `deck <id>: ok` or its `FAIL deck <id>: <rule>: …` lines, then:

- `cube-copies`: summed over the group, no printing is used more times than it is owned.
- `cube-singleton`: a card whose `min_rarity` is rare or mythic, in any printing, is in at most
  one pack.
- `cube-overlap`: an `overlap` line for each pair of packs sharing three or more nonbasic cards.
  It is a report, never a failure.

`allocate` plans packs before they are saved. A `PLAN` is
`{"packs": [{"name": NAME, "queries": […], "deck": ID, "picks": […]}]}`, every field optional:
`queries` are searches, run over owned, unassigned copies, that give the pack its pool; `deck`
loads a saved deck as the pack; `picks` are the printing ids of at most 12 spells. The saved decks of
`group` and `deck` hold their spells. It prints one line per pack and a `FAIL allocation:` line
for each printing wanted by more packs than it has owned, unassigned copies, each pick set that
cannot meet the 12-spell shape (the creature and curve rules of `pack`, one printing per card; not
rarity) and each pack whose open slots cannot be filled. `verbose` (`--verbose`) adds `reserve`
and `shared` lines; `fill` (`--fill`) chooses cards for the open slots.

The plugin's `mtg-jumpstart-cube` skill (`skills/mtg-jumpstart-cube/SKILL.md`) tells Claude
Code how to audit, rotate, seed, plan and save packs with these tools and deckdumpster's.

## Set cubes

`mtg-set-cube` builds a different kind of cube: every card of one set, by default 2 of each common
and uncommon and 1 of each rare and mythic, without basic lands. It reconciles the set against the
collection and keeps the cube in a deckdumpster deck, "<Set name> Cube". It writes the buy list for
whatever the collection lacks, as TCGplayer Mass Entry text, Mass Entry links and Card Kingdom
Deck Builder text. The plugin's `mtg-set-cube` skill (`skills/mtg-set-cube/SKILL.md`) walks Claude
Code through planning, reserving, filling a cart and recording the order.

    bin/mtg-set-cube plan SET [--out DIR] [--counts C,U,R,M] [--set-printings-only] [--reserve]
    bin/mtg-set-cube cart tcgplayer|ck DIR
    bin/mtg-set-cube record DIR/buylist.json [--status ordered|owned] [--only NAME… | @FILE] [--dry-run]
    bin/mtg-set-cube receive SET
    bin/mtg-set-cube bookmarklet

`bin/mtg-set-cube` runs the release-pinned binary through `bin/mtg-cube-check-launch`, as the
checker runs: it is downloaded on first use and checked against the sha256 pinned there.
Copies that other decks hold, or that sit in binders, never count toward the cube. `elsewhere.txt`
lists them so you can decide whether to move any.

TCGplayer's Mass Entry adds a whole list or none of it: one line it cannot match refuses every
line. `crates/mtg-set-cube/tcgplayer/mass-entry.js` (or `bookmarklet`, which prints it as a
bookmarklet) sends the list in batches of 25. It drops the lines TCGplayer's error names and
splits a batch whose error names none, so every line is either added or reported.
`plan` keeps each link under TCGplayer's 8,192-byte URL limit.
`tcgplayer/massentry-url-from-tcgcsv.sh` builds a link holding a whole TCGplayer set from tcgcsv,
for measuring links.

## Releasing

1. Tag `v<version>` and push the tag; `release.yml` builds `mtg-cube-check` and `mtg-set-cube`
   for both targets and publishes the four binaries and a `SHA256SUMS`.
   (Dispatching `release.yml` by hand is a dry run unless you clear `dry_run`.)
2. When the release is up, run `cargo run -p xtask -- pin-release <version>` to pin both programs
   in the launcher, then bump the version in `.claude-plugin/plugin.json` and `Cargo.toml` and refresh
   `Cargo.lock` (`cargo update --workspace`): `release.yml` builds with `--locked`.
3. Land that through the queue.
