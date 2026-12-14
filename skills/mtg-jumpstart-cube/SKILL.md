---
name: mtg-jumpstart-cube
description: Build, extend, audit or rotate a Magic jumpstart cube from the user's deckdumpster collection, saving each 20-card pack as a deck through the deckdumpster /mcp tools and checking it with the check_cube tool. Use when asked to build, add to, audit or rotate jumpstart packs or a jumpstart cube.
---

# Magic jumpstart cube

All the judgement is here. deckdumpster enforces none of these rules. To it the cube is a cube
whose packs are decks it owns; each pack holds its 20 copies, and the cube's list is the cards its
packs are meant to hold. It checks only that you own the copies and that no copy is in two decks
or cubes. The `check_cube` tool (below) is what tells you the rules hold.

Every card comes from the user's own collection. If it is thin for a theme, say so and offer
another theme, or build outward from a strong card the user does have.

## The pack formula

The formula follows the J25 jumpstart packs. Each line names the `check_cube` rule that enforces
it.

- **20 cards:** 12 spells and 8 lands (`shape`).
- **Lands:** the default is one Thriving land of the pack's colour (a land that enters tapped,
  makes its own colour and can make a second colour chosen as it enters) plus 7 basics. At most 2
  nonbasic lands, and every land produces the pack's colour (`lands`).
- **Mono-colour, by colour identity:** colourless cards are allowed, and a hybrid card counts as
  either of its colours. A second colour passes only where it appears in the mana cost in hybrid
  symbols that also name the pack's colour; a second colour from an activation cost or other rules
  text fails. The pack's colour is the one in the most spells' identities (`colour`).
- **Singleton**, except basics: a pack holds one copy of a card, and another printing of it is
  the same card. `check_cube` matches by card name (`singleton`).
- **Rare and mythic:** 2-3, as (M+R), (R+R), (M+R+R) or (R+R+R), lands included (`rarity`). They
  are counted by `min_rarity`, the lowest rarity of any printing of the card, not by the printing
  you own. A card printed at uncommon anywhere frees a rare slot, which leaves the rare slots for
  cards that exist only at rare or above.
- **Creatures:** 5-9 creature spells, so the pack has a board presence (`creatures`).
- **Curve:** no spell at MV 0. MV 2 and MV 3 each non-empty and 4-10 together. MV 5 or more at
  most 4 (`curve`).
- **Pips:** at most one spell with three coloured pips, and none with four. A hybrid symbol is a
  coloured pip. About one J25 pack in sixteen runs a triple-pip card; two pips is the sweet spot
  (`pips`).
- **Every line reserved:** the saved deck holds a real copy for every card on it (`reserved`).

The soft targets are the usual shape; take a better card over an exact count:

- 3-5 uncommons, the rest common. `check_cube` prints a count outside this as a `note`, which does
  not fail the pack.
- Usually 7-8 creatures and about 4 non-creature spells.
- MV 2 and 3 together usually 6-7.

The last two are advice only; the checker does not report them. Being off by one card at a mana
value is fine.

**Curve discipline matters.** With 8 lands in the pack, and 16 in the shuffled 40 cards of two
packs, top-heavy curves brick. Resist the urge to take several splashy expensive cards even when
they are on theme. If the plan is one spell at MV 5 or more, do not put three there.

## Theme tiers

Themes run from a tight engine to a loose flavour, and **all three tiers make good packs.** The
theme guides which good cards you pick; it is not a demand that every card use one mechanic.

- **Engine:** nearly every card takes part in the mechanic, and the pack does not work without
  it. Examples are graveyard, draw-two, mill, landfall and flash. Find **2-4 explicit payoffs**
  and fill the rest with enablers that naturally do the thing.
- **Tribal:** the creature type is the synergy. Elves make mana and go wide, Vampires drain and
  gain life in combat, Clerics gain life and sacrifice, whether or not any card names the type.
  Eight Elves doing Elf things is plenty. **0-3 tribal payoffs is normal.** Even the most
  synergistic tribes, such as Goblins with six or seven payoffs, still run 2-3 off-tribe cards.
- **Flavour:** individually good cards with a shared feel, such as green creatures that grow with
  +1/+1 counters, creatures that find lands, or simply big creatures. A flavour name need not be
  backed by many cards that use the mechanic it suggests. These packs hang together by the cards
  chosen, not by mechanical density. **Do not force payoffs** that are not there: for big green
  creatures, take the best big green creatures.

## Synergy guidance

- **Coherence over payoff density.** A payoff needs enough sources to trigger it. A lifegain pack
  of creatures that gain life incidentally, with a few payoffs that grow whenever you gain life,
  is great. A pack stuffed with such payoffs and too few ways to gain life is terrible.
- **Every creature does something.** J25 packs have almost no vanilla creatures, and nearly all of
  their creatures do more than carry a keyword. Prefer a small creature with an
  enters-the-battlefield effect over a larger vanilla body.
- **2-4 off-theme utility cards** are normal: removal, card draw, a pump spell. Never force all 12
  spells on theme.
- **Removal is optional.** Many good packs run none, such as a mana-and-go-wide, landfall or token
  pack that wins by attacking. Include it when it is on theme (a burn spell that rewards the
  pack's creature type) or when the pack needs time.
- **Match card advantage to the speed of the plan.** An aggro pack wants 0-2 draw effects; a
  midrange or control pack wants more. Do not force card draw into a pack that wants to curve out
  and attack.

## Card rules

These apply to every card in every pack.

- **No board wipes or mass removal:** nothing that destroys, exiles, damages or returns all or
  most creatures, and no similar mass disruption. These packs are meant to be fun and
  interactive, and a wipe is miserable in jumpstart.
- **At most one triple-pip card** in a pack, and nothing with four coloured pips.
- **Prefer interaction:** combat tricks, enters-the-battlefield effects, auras, equipment and
  targeted removal, over pillowfort, stax and prison effects. The goal is two players trading
  blows, not one player locked out.

`check_cube` tests only the pip rule of these three: judge the others from each card's
`oracle_text`.

## Never copy tool output

`check_cube` reads deckdumpster itself. **Never copy a `get_deck` or `search_cards` result into a
file or into `check_cube`'s arguments** (retyping a deck wastes the session and goes wrong): give
deck ids or a cube's id, and `check_cube` fetches the decks and verifies each deck's `lines_digest`
itself. It uses the deckdumpster sign-in Claude Code already holds. If it returns an error about
that sign-in, make any deckdumpster call in Claude Code and call it again (connect `deckdumpster`
in `/mcp` first if it is not signed in). Do not fall back to copying output around.

The printing ids you put in a plan's `picks` are cards you chose. Passing them is not copying tool
output.

## Method

**The cube.** Ask the user which cube the packs are in, and use that one cube throughout;
`list_cubes` shows the cubes there are with their ids, and `get_cube` a cube's packs. Below,
`<cube id>` is that cube's `id` from `list_cubes`. Give `check_cube` a cube or a deck group by its
id, never by its name: a name is a label the owner can change, and identifies nothing. A test
build gets its own cube, so it never lands in the real one. For a new cube, `create_cube` with
`name` and a `description`, and use the id it returns.

If the user's packs are still only a deck group, with no cube, offer to make one: `create_cube`,
then `add_cube_packs` with the group's deck ids (`get_group` with the group's `id` from
`list_groups` lists them), then bring its list in step (below). Packs need no deck group once they
belong to a cube.

**The list follows the packs.** After any change to which packs the cube has or what they hold,
call `get_cube` and bring the list in step with `set_cube_line`: raise a card's line (or add it,
with no `printing_id`) by the number of its copies `not_on_list` names, and lower a line by its
`counts.short`, cutting it at 0. Editing the list never moves a copy.

Each step can be asked for on its own. An audit is step 1; replacing a pack is steps 2 to 5; a new
pack is steps 3 to 5.

### 1. Audit

Call `check_cube` with `mode: cube` and `cube: <cube id>`. It gives each deck `deck <id>: ok` or its
`FAIL deck <id>: <rule>: ` lines, then the cube rules: `cube-copies` (no printing is used more
times than it is owned), `cube-singleton` (a card whose `min_rarity` is rare or mythic is in at
most one pack) and the `cube-overlap` report, an `overlap` line for each pair of packs sharing
three or more nonbasic cards. Read the `FAIL` lines and the overlap pairs: **the pairs that share
the most cards are the candidates to rotate.** They are listed first. A shared nonbasic land
counts, so two packs of one colour can share a card for that alone. An overlap is a report, never
a failure. Tell the user what you found; change nothing in an audit.

### 2. Rotate

Rotating moves a pack out of the cube without taking it apart.

1. Call `remove_cube_packs` with `{id: <cube id>, deck_ids: [<id>]}`. The deck stays, with its
   id, its lines and its copies, as a deck of its own.
2. If the deck is in a deck group, take it out with `update_deck` and `{id, deck_group: null}`.
   Send no other key: a key you leave out is unchanged.
3. Bring the cube's list in step.

**Never `delete_deck`** to rotate a pack, and never delete and recreate a pack to move it.

The retired pack's copies stay reserved, so searches for unassigned cards do not offer them. Call
`release_deck` with `id` only when the user says to, typically because a new pack needs those
copies.

### 3. Seed

Start from a theme, or from 1-3 unassigned rares: a card the user names, a rare worth building
around, or a cluster of cards that work together. If the user is vague ("a green pack"), search
broadly to find which clusters the collection holds.

**Search wide.** Call `search_cards` with `q` combining `is:unassigned`, `id<=<colour>` and
`-t:land` with `o:`, `t:` or `kw:` terms (`query_help` lists them and the rest). For example, a
white lifegain search is `is:unassigned id<=w -t:land o:"gain life"`; a green tribal one is
`is:unassigned id<=g -t:land t:elf`; seeds among the rares add `r>=rare`. When the reply's
`next_cursor` is not null, call again with the same `q` and that value as `cursor`. One search
always misses related cards, so run several.

- `is:unassigned` means copies in no deck and no binder. It also matches cards still on order,
  which no deck can reserve: add `status:owned`.
- `id<=<colour>` includes colourless cards. It leaves out hybrid cards, whose identity has both
  colours: search each colour pair too (`id<=wg` for a white pack with green) and keep only the
  cards whose second colour is in hybrid mana symbols alone.
- `r:` matches the rarity of the printing found. Judge the rarity budget by each result's
  `min_rarity`.

Gather **15-25 candidates**, many more than the 12 you will keep. Read each one's `oracle_text`,
`power`, `toughness` and `keywords` (search results carry them) and confirm it does what you
think; never judge a card by its name. Then decide the theme tier, and **cut to 12** by the
guidance above, weighing in turn:

1. Standalone quality: each card must be good on its own in a shuffled 40-card game.
2. Theme coherence: the cards look like they belong together, without over-forced synergy.
3. The rarity budget: 2-3 rare or mythic, then 3-5 uncommon.
4. The curve.
5. The creature count.

### 4. Plan

Before saving anything, call `check_cube` with `mode: allocate`, `cube: <cube id>` and
`plan: {packs: [{name, picks}]}`, where `picks` are each planned pack's 12 spell printing ids.
Give every pack you are planning in the one call, so two of them cannot count on the same copy.
While the cube has no pack yet, leave `cube` out: `check_cube` refuses a cube with no packs.

It prints one line per pack, including whether the 12 picks can meet the creature and curve rules,
and a `FAIL allocation: ` line for each printing wanted by more packs than it has owned,
unassigned copies, and for each pick set that cannot meet that shape. Fix every `FAIL` by
changing picks, and call it again. It does not judge rarity or colour, and takes no lands. `verbose: true` adds the
`reserve` and `shared` lines. A pack with fewer than 12 picks needs `queries` (searches that give
it a pool); `fill: true` then proves the open slots can be filled, but the cards it counts are not
your picks, so choose all 12 yourself before saving.

**Never take a card another pack holds.**

### 5. Save

1. Call `create_deck` with `name` and `format: jumpstart`, then `add_cube_packs` with
   `{id: <cube id>, deck_ids: [<new id>]}`. The cube must already exist.
3. Find the lands with `search_cards`: `is:unassigned status:owned t:basic` with the colour's
   basic land type (`t:plains` for white), and `is:unassigned status:owned t:land -t:basic
   id<=<colour>` for a nonbasic one, keeping only a land that produces the colour.
4. Call `set_deck_lines` with `id` and the pack's 20 cards as `lines` of `{printing_id, qty}`:
   spells and lands. Each spell is a line with a qty of 1. Give one line per printing, so several
   copies of one basic printing are one line with their count as `qty`. A foil copy may need the
   line's `finish`. The call replaces the deck's lines. A refusal names the short lines and changes
   nothing: swap those cards and retry. A line may be filled by another printing of the same card.
5. Call `check_cube` with `mode: pack` and `deck_ids: [<id>]`. **Fix every `FAIL` with
   `set_deck_lines` on the same deck, never by recreating it,** and check it again.
6. Bring the cube's list in step, and finish by calling `check_cube` with `mode: cube` and
   `cube: <cube id>`.

Tell the user which packs you built or changed, their theme and tier, and the final `check_cube`
output.

## Naming packs

A pack's name is one to three words describing how it plays, taken from the cards actually in it,
and unique within the cube. Choose it after the 12 spells are picked. To rename a saved pack, call
`update_deck` with `{id, name}` only.

## The checker

`check_cube` is a tool of this plugin's `mtg-cube-check` MCP server. Its arguments: `mode`
(`pack`, `cube`, `copies` or `allocate`), `deck_ids` (saved deck ids, as integers), `cube` (every
pack of a cube, by the cube's integer id), `group` (every deck in a deck group, by the group's
integer id), `plan`, `verbose` and `fill`.
`pack` takes exactly one of `deck_ids`, `cube` and `group`; `cube` and `copies` take `cube` or
`group`; `allocate` takes `cube` or `group`, `plan`, or both, never `deck_ids`, and only it reads
`plan`, `verbose` and `fill`. In `pack` mode it prints `ok`, or one
`FAIL <rule>: <what is wrong>` line per broken rule, plus any `note` lines; with more than one deck
every line starts `deck <id> <name>: `. `copies` runs `cube-copies` alone, for a partial or test
group. A `plan` is `{packs: [{name, queries, deck, picks}]}`, every field optional: `queries` are
searches run over owned, unassigned copies, `deck` loads a saved deck id as the pack, and
`picks` are at most 12 spell printing ids. A deck, cube or group it cannot fetch or judge is a tool error, never `ok`.
Pass a cube's id from `list_cubes` and a group's from `list_groups`; a name in `cube` or `group` is
refused, since a name is only a label the owner can change.

Card fields the checker reads and the digest covers: `/name`, `/type_line`, `/mana_cost`, `/cmc`, `/rarity`, `/colors`, `/color_identity`, `/set_code`, `/collector_number`, `/oracle_text`, `/min_rarity`. The rules it reports: `shape`, `lands`, `colour`, `singleton`, `rarity`, `creatures`, `curve`, `pips`, `reserved`, and for the cube `cube-copies`, `cube-singleton` and the `cube-overlap` report.

`pack` never checks copies across packs: only `cube` or `copies` over saved decks does, or
`set_deck_lines` refusing a line. `cube` and `copies` add up only the cube's packs. A "this is not the saved
deck: digest mismatch" error means the deck changed while it was read: call it again.

## The deckdumpster tools

- `list_cubes` (none): the cubes there are, each with its `id`.
- `get_cube` (`id`): a cube's packs, its list with each line's breakdown, and `not_on_list`.
- `create_cube` (`name`, `description`): a new cube, with no packs and an empty list.
- `add_cube_packs` (`id`, `deck_ids`): make saved decks packs of the cube.
- `remove_cube_packs` (`id`, `deck_ids`): rotate packs out; the decks keep their copies.
- `set_cube_line` (`id`, `oracle_id`, `qty`, `printing_id`): bring one line of the list in step.
- `list_groups` (none): the deck groups there are, each with its `id`.
- `get_group` (`id`): a deck group and its decks, to move a group's packs into a cube.
- `search_cards` (`q`, `cursor`, `limit`): find owned, unassigned cards, with their rules fields.
- `query_help` (none): every search term and operator.
- `create_deck` (`name`, `format`, `description`): an empty pack.
- `set_deck_lines` (`id`, `lines`): reserve the pack's copies; replaces its lines.
- `update_deck` (`id`, `name`, `deck_group`): rename a pack, or take it out of a deck group.
- `release_deck` (`id`): return a pack's copies to the collection, only when the user says to.
