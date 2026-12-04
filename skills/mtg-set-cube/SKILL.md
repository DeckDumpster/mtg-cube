---
name: mtg-set-cube
description: Build a Magic set cube (every card of one set, by default two of each common and uncommon and one of each rare and mythic) from the user's deckdumpster collection, buy the rest as singles, and fill a TCGplayer or Card Kingdom cart with the buy list. Use when asked to build, price, buy or finish a cube of one set, or to fill a cart with a set's missing cards.
---

# Magic set cube

A set cube is one deckdumpster deck, "<Set name> Cube", in a group of the same name. It holds
every card of the set at a count per rarity: by default 2 of each common and uncommon, 1 of each
rare and mythic, no basic lands. The deck holds the copies the user already has; the buy list is
the rest. The `mtg-set-cube` command does the counting, the reserving and the lists. Your work is
the store pages, and the choices that belong to the user.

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
| `plan SET [--out DIR] [--counts C,U,R,M] [--set-printings-only]` | reads the set and the collection, writes the lists to DIR (default `cubes/SET`). Changes nothing |
| `plan SET --reserve` | the same, and makes the group and deck and points the deck at every copy the cube can hold now |
| `cart tcgplayer DIR` / `cart ck DIR` | opens the Mass Entry links, or copies the Card Kingdom list and opens its Deck Builder |
| `bookmarklet` | prints the batching script as a bookmarklet, for a browser you are not driving |
| `record DIR/buylist.json [--only NAME… \| @FILE] [--dry-run]` | adds the bought copies to the collection as ordered |
| `receive SET` | turns the set's ordered copies to owned |

`plan` writes `buylist.json` (every card: need, held, free, ordered, elsewhere, buy),
`tcgplayer.txt`, `tcgplayer-urls.txt`, `cardkingdom.txt` and `elsewhere.txt`.

## What counts

- **Any printing counts** by default: the cube is for play, and a reprint plays the same. With
  `--set-printings-only`, only the set's own printings count.
- A copy counts when the cube deck holds it, when it is owned and free (on no deck and in no
  binder), or when it is on order.
- **Copies other decks hold, and copies in binders, never count.** `elsewhere.txt` lists the
  cards to buy that some other deck holds. Moving one is the user's call: show them the list and
  never take a copy from another deck yourself.

## Method

1. **Plan.** Run `plan SET`. Report the summary table (need, have, ordered, buy, TCGplayer market
   total by rarity), the dearest cards and how many copies `elsewhere.txt` lists. Only the
   TCGplayer market price is totalled: deckdumpster's Card Kingdom price is not Card Kingdom's
   retail price, so quote no Card Kingdom total until the user has a Card Kingdom cart.
2. **Reserve.** Run `plan SET --reserve`. It writes to deckdumpster: it creates the group and
   the deck (or finds them) and sets the deck's lines in one call, which holds all or nothing. Say
   what it will reserve before the first run for a set. A later rerun keeps what the deck holds
   and adds copies that have become free.
3. **Cart.** See the next section. Stop before checkout: signing in, paying and placing the order
   are the user's.
4. **Record.** Once the user says the order is placed, run `record DIR/buylist.json --dry-run`,
   then without `--dry-run`. If the user bought only part of the list (one store's half, or some
   cards dropped), record just those with `--only` and the names, or `--only @FILE` with a file
   of lines in the Mass Entry form. The next `plan` counts ordered copies and will not buy them
   twice.
5. **Receive.** When the cards arrive, run `receive SET`, then `plan SET --reserve` to put them
   in the deck.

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
- `search_cards` (`q`, `limit`, `cursor`): look at the copies behind a line of `elsewhere.txt`,
  for example `deck="NAME"` or `is:unassigned status:owned` with the card's name.
- `list_decks` (`group`): find the cube deck in its group.
- `get_deck` (`id`): read the cube deck. A deck is its copies: read each line's `copies`, not its
  planned count.
