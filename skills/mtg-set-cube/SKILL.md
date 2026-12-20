---
name: mtg-set-cube
description: Build a Magic set cube (every card of one set, by default two of each common and uncommon and one of each rare and mythic) from the user's deckdumpster collection, buy the rest as singles, and fill a TCGplayer or Card Kingdom cart with the buy list. Use when asked to build, price, buy or finish a cube of one set, or to fill a cart with a set's missing cards.
---

# Magic set cube

A set cube is a deckdumpster cube, known by its **id**. Its name is the owner's label, which they
may change at will: never find a cube, or decide which cube is which, by its name. Its list holds every card of the set at a
count per rarity: by default 2 of each common and uncommon, 1 of each rare and mythic, no basic
lands. deckdumpster builds the list from that rule once and keeps the rule as its source; after
that the list is what the cube is meant to hold, edited by hand or not. The cube holds the copies
the user already has; the buy list is the rest. The `mtg-set-cube` command does the counting, the
reserving and the lists. Your work is the store pages, and the choices that belong to the user.

## Running the command

The command ships with this plugin as `bin/mtg-set-cube`, two directories above this file:

    "${CLAUDE_PLUGIN_ROOT}/bin/mtg-set-cube" <subcommand> …

It runs the release-pinned binary, as the checker does: the plugin's launcher downloads it on
first use and checks it against the sha256 the plugin pins. If it says no release of mtg-set-cube
is pinned yet, the installed plugin predates its first release: tell the user to update the
plugin. It signs in as Claude Code's deckdumpster connection. If it says the token has expired, make any deckdumpster
call (`collection_summary` is the cheapest) and run it again.

| Subcommand | Does |
|---|---|
| `new SET [--name NAME] [--counts C,U,R,M] [--double-dfcs \| --double-dfcs-under PRICE]` | creates a set cube with its list built from the rule and prints its id. A list claims no copies: this moves none |
| `plan SET --cube ID [--out DIR] [--counts C,U,R,M] [--rebuild]` | reads cube ID's breakdown and writes the lists to DIR (default `cubes/SET`). It moves no copy. `--rebuild` regenerates the cube's list from the rule |
| `plan SET --cube ID --reserve` | the same, and has the cube take every copy it is short of (free, or on order and held by nothing) and give back any reprint it holds |
| `plan SET --cube ID --any-printing` | lets a reprint from any set fill a line |
| `plan SET --cube ID --double-dfcs` / `--double-dfcs-under PRICE` | wants two of the rarity count of double-faced cards, for this plan only; with `--rebuild`, saves it in the list (see below) |
| `cart tcgplayer DIR` / `cart ck DIR` | opens the Mass Entry links, or copies the Card Kingdom list and opens its Deck Builder |
| `bookmarklet` | prints the batching script as a bookmarklet, for a browser you are not driving |
| `record DIR/buylist.json [--only NAME… \| @FILE] [--dry-run]` | adds the bought copies to the collection as ordered, and the cube the buy list names holds them at once |
| `receive SET` | turns the set's ordered copies to owned; a cube holding them keeps them |

`plan` writes `buylist.json` (the cube's id, and every card: need, held, free, on order,
elsewhere, buy), `tcgplayer.txt`, `tcgplayer-urls.txt`, `cardkingdom.txt` and `elsewhere.txt`.

**Which cube.** `plan` needs the cube's id. Use the id the user gave, or one already in this
conversation or in a buy list `plan` wrote. Otherwise run `list_cubes`, show the user the cubes
with their ids and source rules, and ask which one; if there is none for the set, offer `new`.
Never pick one by its name.

When the cube's list was built from other counts than the ones `plan` is given, `plan` says so
and uses the list as it stands. The list may have been edited on purpose: run `--rebuild` only
when the user asks for the list to follow the rule again.

## A second copy of double-faced cards

Some players keep two copies of each double-faced card and sleeve them facing opposite ways, to
spread the wear. A card is double-faced when it has a face on each side (layouts `transform`,
`modal_dfc`, `reversible_card`); split, aftermath, flip and adventure cards are not.

**Ask once.** When the set has double-faced cards and the request did not say, ask the user
whether they want the second copies, and whether only up to a price, since some are dear. Keep
the answer for the rest of the conversation.

- `--double-dfcs` wants twice the rarity count of every double-faced card. A line already at that
  is not doubled again. `--double-dfcs-under PRICE` does so only where the TCGplayer market price
  is at or below PRICE; the others stay at the rarity count, and `plan` names them (and any with
  no price) so the user can choose.
- `new` and `plan --rebuild` with either option save the counts in the cube's list, so
  deckdumpster's held, short and to-buy figures agree with the plan.
- Without `--rebuild` the option changes only that run: `plan` names the lines on which the saved
  list differs. Pass the same option on every later `plan`, or save the counts first. `--rebuild`
  replaces the whole list, hand edits included, so run it only when the user agrees. Save before
  `--reserve`: otherwise deckdumpster lists the extra copies the cube takes as not on its list.

## What counts

`plan` reads deckdumpster's breakdown of each line and reports it:

- **Only the set's own printing fills a line**, in any finish. A reprint from another set fills
  nothing, even one that plays the same, and so does a card reprinted under another name. The
  user built the cube to have the set. deckdumpster counts any printing toward a line, so its cube
  page can read a line as full when it is not; trust `plan`. A reprint the cube holds is given
  back by `plan --reserve`, and `plan` names any it finds. Pass `--any-printing` only when the
  user says reprints will do.
- **A line's preferred printing always fills it**, whatever its set. That is how the user keeps
  one chosen reprint: when they want a particular other printing for a card, set that line's
  preferred printing to it with `set_cube_line` (same qty), and `plan` counts and buys that
  printing for the line. Never change a line's preferred printing unless the user asks.
- A copy counts when the cube holds it, owned or still on order; when it is owned and free (held
  by no deck or cube and in no binder); or when it is on order and nothing holds it. `--reserve`
  has the cube take the free and on-order copies it is short of.
- **Copies another deck or cube holds, and copies in binders, never count.** `elsewhere.txt`
  lists the cards to buy that something else holds, naming the holder. Moving one is the user's
  call: show them the list and never take a copy from another deck or cube yourself.

## Method

1. **Plan.** Run `plan SET --cube ID`. Report the summary table (need, have, ordered, buy,
   TCGplayer market total by rarity), the dearest cards, any reprints the cube holds, and how
   many copies `elsewhere.txt` lists. Only the TCGplayer market price is totalled: deckdumpster's
   Card Kingdom price is not Card Kingdom's retail price, so quote no Card Kingdom total until the
   user has a Card Kingdom cart.
2. **Reserve.** Run `plan SET --cube ID --reserve`. It gives back the reprints the cube holds and
   has it take the copies it lacks, all or nothing. Say what it will reserve and give back before
   the first run for a set. A later rerun keeps what the cube holds and takes copies that have
   become free.
3. **Cart.** See the next section. Stop before checkout: signing in, paying and placing the order
   are the user's.
4. **Record.** Once the user says the order is placed, run `record DIR/buylist.json --dry-run`,
   then without `--dry-run`. If the user bought only part of the list (one store's half, or some
   cards dropped), record just those with `--only` and the names, or `--only @FILE` with a file
   of lines in the Mass Entry form. The cube holds the recorded copies from then on, so the next
   `plan` counts them and will not buy them twice.
5. **Receive.** When the cards arrive, run `receive SET`. The cube keeps the copies it held on
   order; nothing else is needed.

## Filling a TCGplayer cart

TCGplayer Mass Entry sends the whole list as **one** request, and the server adds **all of it or
none of it**: one line it cannot match refuses every line. Its error does name the bad lines,
in `results[].errors[].inputErrors[]`, with an `errorType` such as `InvalidProduct` and the line
as typed in `entry`. The script `crates/mtg-set-cube/tcgplayer/mass-entry.js` in this plugin
uses that. It holds the page's own Add to Cart request and sends the list in batches of 25. It
drops the lines TCGplayer names and sends the rest again. A batch that fails without naming any
line is split in half, down to single lines. Every line ends up added or reported.

With Claude in Chrome:

1. Open each link of `tcgplayer-urls.txt` in its own new tab. Each opens Mass Entry with its part
   of the list filled in.
2. Before clicking anything, run the whole of `mass-entry.js` in the tab (read the file and pass
   it to the page as JavaScript). A panel appears at the bottom right.
3. Click **Add to Cart**, then **Add to Cart** in the Item Options dialog.
4. Read `window.__mtgResult`: `{lines, requests, added, failed}`. `failed` holds each rejected
   line with TCGplayer's reason. With none failed the page moves to the cart.
5. Fix each rejected line (see the rules below) and add the fixed lines the same way, or report
   them to the user.

Without a browser to drive, run `cart tcgplayer DIR`: it opens the links, and the user clicks
the bookmarklet that `bookmarklet` prints, then Add to Cart.

Then open the cart and run **Cart Optimizer**. Mass Entry picks listings, not the cheapest
order: in one test it spread a list over 48 sellers for more than twice the optimized total.
Turn on **Keep Current Set/Series**, or the optimizer may swap in other printings. Compare its
options (Direct, Verified Sellers, Any Seller) and apply the cheapest unless the user prefers
another. Report packages, item total, shipping and subtotal, and tell the user the cart is ready
for them to check out.

### Rules for Mass Entry lines

- The form is `QTY NAME [SET]`, the set being TCGplayer's abbreviation in brackets.
- A card with two faces on two sides (transform, modal double-faced, flip, adventure, meld) goes
  by its **front face only**: both faces joined with `//` is refused as `InvalidProduct`. A card
  with two halves on one side (split, aftermath) goes by both halves.
- A link may hold at most **8,192 bytes of path and query** (8,217 characters with
  `https://www.tcgplayer.com`). Past that, TCGplayer's CDN answers with its own "414 ERROR — The
  request could not be satisfied" page: no form and no list. `plan` splits the list into links of
  at most 8,000 characters. When you build a link yourself, measure it after encoding, with `'`
  encoded as `%27`. About 160 lines fit in one link.
- `productline=Magic` selects Magic in a link. Other games have other values; Pokémon's is
  `Pokemon`.

## Filling a Card Kingdom cart

`cart ck DIR` copies `cardkingdom.txt` (`QTY NAME`, front faces as above) and opens the Deck
Builder. The user pastes the list, searches, picks the editions, and adds the items to the cart.
Card Kingdom matches by name only, so the editions are chosen on its results page. Do not try to
script the Deck Builder: a filled-in form submitted by script came back empty.

## The deckdumpster tools

The command makes the deckdumpster calls itself. These are the ones you may need directly:

- `collection_summary` (none): the cheapest call, to refresh an expired sign-in.
- `list_cubes` (none): every cube with its id and source rule, to show the user when no id is
  known.
- `get_cube` (`id`): read the cube: each line's breakdown (held, free, on order, elsewhere with
  each copy's holder), the copies it holds, `not_on_list`, `buy_list` and the change log.
- `set_cube_line` (`id`, `oracle_id`, `qty`, `printing_id`): add, change or cut one line when the
  user edits the cube by hand (qty 0 cuts it). It moves no copy.
- `release_cube_copies` (`id`, `copy_ids`): give back copies the cube no longer needs, such as
  those `not_on_list` names after a cut, when the user asks.
- `search_cards` (`q`, `limit`, `cursor`): look at the copies behind a line of `elsewhere.txt`,
  for example `deck="NAME"` or `is:unassigned status:owned` with the card's name.
