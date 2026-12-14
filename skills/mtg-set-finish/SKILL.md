---
name: mtg-set-finish
description: Finish a Magic set — one copy of every card of one set — from the user's deckdumpster collection. Find the printings missing, build the buy list and fill a TCGplayer cart with it. By default the base set; on request the alternate-art printings and every finish too. Use when asked to complete, finish or collect a set, find which cards of a set are missing, or buy a set's missing cards.
---

# Finishing a Magic set

A finished set holds one copy of each printing of the set. By default that is the **base set**,
the set's main numbering, basic lands included, and **a copy in any finish counts**: owned foils
and non-foils mix, and what is bought is non-foil. On request it widens to every printing under
the set's code (showcase, borderless, extended-art and the like), and it can be finished in a
single finish (a non-foil set, a full-foil set) or in every finish a printing comes in. The `mtg-set-finish` command compares the collection with the set and writes
the buy list. Your work is the store pages and the choices that belong to the user.

This is not a set cube (the `mtg-set-cube` skill): a set cube is a play cube at several copies of
each card, where any printing will do. Here only the set's own printing counts.

## Running the command

The command ships with this plugin as `bin/mtg-set-finish`, two directories above this file:

    "${CLAUDE_PLUGIN_ROOT}/bin/mtg-set-finish" <subcommand> …

It runs the release-pinned `mtg-set-cube` binary through the plugin's launcher, which downloads
it on first use and checks it against the sha256 the plugin pins. If it says no release is
pinned, or that `finish` is an unknown subcommand, the installed plugin is too old: tell the user
to update it. It signs in as Claude Code's deckdumpster connection. If it says the token has
expired, make any deckdumpster call (`collection_summary` is the cheapest) and run it again.

| Subcommand | Does |
|---|---|
| `plan SET [--out DIR] [--variants] [--finish F] [--no-basics]` | compares the collection with the set and writes the lists to DIR (default `sets/SET`). It changes nothing in the collection |
| `cart tcgplayer DIR` | opens the non-foil Mass Entry links |
| `bookmarklet` | prints the batching script as a bookmarklet, for a browser you are not driving |
| `record DIR/buylist.json [--only NAME… \| @FILE] [--dry-run]` | adds the bought copies to the collection as ordered, each in the finish its row names |
| `receive SET` | turns the set's ordered copies to owned |

- `--variants`: every printing of the set code, not only the base set.
- `--finish F`: the finishes the set is finished in. Only a copy in a finish counts for it.
  - `any` (the default): one copy, in any finish, fills the printing, and non-foil is bought.
  - `nonfoil`: a non-foil set; a foil copy the user owns does not count.
  - `foil` (a full-foil set) or `etched`: likewise in that finish.
  - Several finishes add up, by repeating the flag or with commas: `--finish foil --finish
    nonfoil` (or `--finish foil,nonfoil`) wants one copy in each, a non-foil set and a foil set.
  - `each`: one copy of every finish the printing comes in.

  `any` and `each` go alone. A printing that comes in none of the listed finishes (a foil-only
  showcase in a non-foil set; a card from before foils in a foil set) is wanted in the finish it
  does come in, and `plan` names those printings. Pass them on to the user.
- `--no-basics`: leave the basic lands out.

`plan` writes `buylist.json` (every wanted copy: owned, ordered, buy, and the finish to buy),
`tcgplayer.txt` and `tcgplayer-urls.txt` for the non-foil copies, and `tcgplayer-foil.txt` and
`tcgplayer-foil-urls.txt` (and the same for etched) when other finishes are to be bought. Ask
which scope the user wants only when the request leaves it open and a wider scope would change
the answer; otherwise run the base set.

## What counts

- **Only the set's own printing counts.** A reprint from another set fills nothing.
- **Any copy counts, wherever it sits:** a deck, a cube or a binder holding a card does not stop
  the user owning it. Moving copies is no part of finishing a set.
- A copy on order counts, so the next `plan` does not buy it twice.
- **The base set** runs from collector number 1 up to the first printing with a treatment: a
  promo, a borderless, showcase, extended-art or inverted frame, a booster-fun, bundle or
  buy-a-box stamp. A set printed all in one treatment (a Mystical Archive is borderless
  showcase throughout) runs instead up to the first printing that looks different from its
  card 1. A collector number with a letter in it is always a variant. `plan` prints the
  range it used; if it looks wrong for a set (the set's main numbering is printed on its cards),
  tell the user and offer `--variants`.

## Method

1. **Plan.** Run `plan SET` with the scope asked for. Report the base-set range, the summary
   table (wanted, owned, ordered, to buy, TCGplayer market total by rarity), the dearest cards,
   and how many copies are to buy in each finish. The total uses each printing's market price,
   which is the non-foil price: say so when foil copies are to be bought.
2. **Cart.** See the next section. Stop before checkout: signing in, paying and placing the order
   are the user's.
3. **Record.** Once the user says the order is placed, run `record DIR/buylist.json --dry-run`,
   then without `--dry-run`. If only part of the list was bought, record those with `--only` and
   the names, or `--only @FILE` with a file of lines in the Mass Entry form.
4. **Receive.** When the cards arrive, run `receive SET`.

## Filling a TCGplayer cart

Use the Mass Entry method of the `mtg-set-cube` skill: open each link of the links file in its own
tab, run `crates/mtg-set-cube/tcgplayer/mass-entry.js` in the tab before clicking, click **Add to
Cart**, read `window.__mtgResult`, and fix or report each rejected line. The same line rules hold
(front face only for a two-sided card; links of at most 8,000 characters). Besides them:

- **The finish is set for the whole list** in the Item Options dialog. For `tcgplayer-urls.txt`
  tick Printing **Normal** only; for `tcgplayer-foil-urls.txt` tick **Foil** only. Tick the
  conditions the user buys.
- A name the set prints more than once (basic lands, and alternate arts with `--variants`) is
  sent with its collector number, `1 Plains [MKM] 272`, which Mass Entry reads as the card number.
- **Cart Optimizer forgets its switches on every visit.** Before each Optimize, turn on **Keep
  Current Printings**, **Keep Current Conditions** and **Keep Current Set/Series**: without them
  the optimizer swaps in reprints and worse conditions. After applying an option, read the cart
  and check every row is still the set and the condition bought, and fix any that are not.
  Report packages, item total, shipping and subtotal, and leave the checkout to the user.

## The deckdumpster tools

The command makes the deckdumpster calls itself. These are the ones you may need directly:

- `collection_summary` (none): the cheapest call, to refresh an expired sign-in.
- `search_cards` (`q`, `limit`, `cursor`): look at the copies of a printing, for example
  `s:SET cn:NUMBER` for the owned copies or `s:SET is:unowned` for the printings nobody owns.
