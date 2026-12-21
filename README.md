# mtg-cube
Magic: The Gathering jumpstart-cube skill and checker for deckdumpster, as a Claude Code plugin

## Usage

In Claude Code, the `check_cube` tool takes a `mode` and the decks to check. On the command line,
`mtg-cube-check` gives the same text; it exits 0 when nothing fails, 1 when a rule fails and 2
when the decks cannot be fetched or judged. Both use the deckdumpster sign-in Claude Code holds.

| `check_cube` | Command line | Checks |
|---|---|---|
| `{mode: "pack", deck_ids: [ID, …]}` | `pack --deck ID` | each deck as one jumpstart pack |
| `{mode: "pack", cube: ID}` | `pack --cube ID` | every pack of a deckdumpster cube, each as one pack |
| `{mode: "cube", cube: ID}` | `cube --cube ID` | the cube's packs together |
| `{mode: "copies", cube: ID}` | `copies --cube ID` | `cube-copies` alone, for a partial or test cube |
| `{mode: "allocate", cube?: ID, plan?: PLAN}` | `allocate [--cube ID] [--plan FILE]` | the owned, unassigned copies planned across saved and planned packs |

Wherever a cube is given, `group: ID` (`--group ID`) gives the decks of a deck group instead,
for packs not yet in a cube. A cube or group is always its integer id, as deckdumpster's
`list_cubes` or `list_groups` gives it; a name is an owner-editable label and is refused.

`pack FILE` (or `pack` with the document on stdin) checks one saved `get_deck` result.

`cube` gives each deck `deck <id>: ok` or its `FAIL deck <id>: <rule>: …` lines, then:

- `cube-copies`: summed over the packs, no printing is used more times than it is owned.
- `cube-singleton`: a card whose `min_rarity` is rare or mythic, in any printing, is in at most
  one pack.
- `cube-overlap`: an `overlap` line for each pair of packs sharing three or more nonbasic cards.
  It is a report, never a failure.

`allocate` plans packs before they are saved. A `PLAN` is
`{"packs": [{"name": NAME, "queries": […], "deck": ID, "picks": […]}]}`, every field optional:
`queries` are searches, run over owned, unassigned copies, that give the pack its pool; `deck`
loads a saved deck as the pack; `picks` are the printing ids of at most 12 spells. The saved packs
of `cube` (or `group`) and `deck` hold their spells. It prints one line per pack and a `FAIL allocation:` line
for each printing wanted by more packs than it has owned, unassigned copies, each pick set that
cannot meet the 12-spell shape (the creature and curve rules of `pack`, one printing per card; not
rarity) and each pack whose open slots cannot be filled. `verbose` (`--verbose`) adds `reserve`
and `shared` lines; `fill` (`--fill`) chooses cards for the open slots.

The plugin's `mtg-jumpstart-cube` skill (`skills/mtg-jumpstart-cube/SKILL.md`) tells Claude
Code how to audit, rotate, seed, plan and save packs with these tools and deckdumpster's.

## Set cubes

`mtg-set-cube` builds a different kind of cube: every card of one set, by default 2 of each common
and uncommon and 1 of each rare and mythic, without basic lands. The cube is a deckdumpster cube,
"<Set name> Cube", whose list deckdumpster builds from that rule; `mtg-set-cube` reads the cube's
breakdown of each line and has it take the free copies it lacks. It writes the buy list for
whatever the collection lacks, as TCGplayer Mass Entry text, Mass Entry links and Card Kingdom
Deck Builder text. The plugin's `mtg-set-cube` skill (`skills/mtg-set-cube/SKILL.md`) walks Claude
Code through planning, reserving, filling a cart and recording the order.

    bin/mtg-set-cube new SET [--name NAME] [--counts C,U,R,M] [--double-dfcs | --double-dfcs-under PRICE]
    bin/mtg-set-cube plan SET --cube ID [--out DIR] [--counts C,U,R,M] [--rebuild] [--reserve] [--any-printing]
        [--double-dfcs | --double-dfcs-under PRICE]
    bin/mtg-set-cube cart tcgplayer|ck DIR
    bin/mtg-set-cube record DIR/buylist.json [--status ordered|owned] [--only NAME… | @FILE] [--dry-run]
    bin/mtg-set-cube receive SET
    bin/mtg-set-cube bookmarklet

`bin/mtg-set-cube` runs the release-pinned binary through `bin/mtg-cube-check-launch`, as the
checker runs: it is downloaded on first use and checked against the sha256 pinned there.
Only the set's own printing fills a line (`--any-printing` lets a reprint fill one), and
`plan --reserve` gives back a reprint the cube holds. Copies another deck or cube holds, or that sit in binders,
never count toward the cube. `elsewhere.txt` lists them, naming the holder, so you can decide
whether to move any. A cube is named by its id, never its name: `new` creates a set cube and
prints its id, and `plan` uses cube ID's list as it stands, edits included; `--rebuild`
regenerates the list from the rule. A copy the cube holds on order fills its line, `record`
has the buy list's cube hold each copy as it is recorded, and the cube keeps it once `receive`
marks it owned.

`--double-dfcs` wants two copies where the rule wants one of every double-faced card (a face on each
side: transform, modal double-faced, reversible), for players who sleeve a second copy the other
way up; `--double-dfcs-under PRICE` does so only for those at or below that TCGplayer market price,
and names the rest. `new` and `plan --rebuild` save the counts in the cube's list; any other `plan`
uses them for that run only.

TCGplayer's Mass Entry adds a whole list or none of it: one line it cannot match refuses every
line. `crates/mtg-set-cube/tcgplayer/mass-entry.js` (or `bookmarklet`, which prints it as a
bookmarklet) sends the list in batches of 25. It drops the lines TCGplayer's error names and
splits a batch whose error names none, so every line is either added or reported.
`plan` keeps each link under TCGplayer's 8,192-byte URL limit.
`tcgplayer/massentry-url-from-tcgcsv.sh` builds a link holding a whole TCGplayer set from tcgcsv,
for measuring links.

## Finishing a set

`mtg-set-cube finish` (run as `bin/mtg-set-finish plan` by the `mtg-set-finish` skill) wants one
copy of every printing of a set rather than a cube of it. Only the set's own printing counts, and
any copy owned or on order counts wherever it sits. By default it wants the base set, the main
numbering up to the first printing with a treatment (promo, borderless, showcase, extended art,
booster fun and the like), basic lands included, and a copy in any finish fills a printing (what
is bought is non-foil). `--variants` wants every printing of the set code. `--finish nonfoil`,
`foil` or `etched` finishes the set in that finish only. Finishes listed add up: `--finish foil --finish nonfoil` (or
`--finish foil,nonfoil`) wants one copy in each. `--finish each` wants one copy of every finish a printing comes in.

    bin/mtg-set-finish plan SET [--out DIR] [--variants] [--finish nonfoil|foil|etched|any|each ...] [--no-basics]
    bin/mtg-set-finish cart tcgplayer DIR
    bin/mtg-set-finish record DIR/buylist.json [--only NAME… | @FILE] [--dry-run]
    bin/mtg-set-finish receive SET

It writes `buylist.json` and one Mass Entry list and link file per finish to buy
(`tcgplayer.txt` for non-foil, `tcgplayer-foil.txt` for foil), since Mass Entry sets the finish
for a whole list. A name the set prints more than once goes with its collector number,
`1 Plains [MKM] 272`, which Mass Entry reads as the card number. `record` adds each copy in the
finish its row names.

## Syncing orders

The `mtg-order-sync` skill (`skills/mtg-order-sync/SKILL.md`) walks Claude Code through the
TCGplayer and Card Kingdom order history while you are signed in: it dry-runs each page through
deckdumpster's `import_order`, reports the new, changed and canceled orders, commits them on your
yes, and refreshes the shipping status of every pending order. It has no command of its own.

## Releasing

1. Tag `v<version>` and push the tag; `release.yml` builds `mtg-cube-check` and `mtg-set-cube`
   for both targets and publishes the four binaries and a `SHA256SUMS`.
   (Dispatching `release.yml` by hand is a dry run unless you clear `dry_run`.)
2. When the release is up, run `cargo run -p xtask -- pin-release <version>` to pin both programs
   in the launcher, then bump the version in `.claude-plugin/plugin.json` and `Cargo.toml` and refresh
   `Cargo.lock` (`cargo update --workspace`): `release.yml` builds with `--locked`.
3. Land that through the queue.
