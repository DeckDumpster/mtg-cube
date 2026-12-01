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

## Releasing

1. Tag `v<version>` and push the tag; `release.yml` publishes both binaries and a `SHA256SUMS`.
   (Dispatching `release.yml` by hand is a dry run unless you clear `dry_run`.)
2. When the release is up, run `cargo run -p xtask -- pin-release <version>` to pin it in the
   launcher, then bump the version in `.claude-plugin/plugin.json` and `Cargo.toml` and refresh
   `Cargo.lock` (`cargo update --workspace`): `release.yml` builds with `--locked`.
3. Land that through the queue.
