# Recorded `search_cards` and `get_cards` replies for `allocate`

Recorded on 2026-12-01 from deckdumpster's own MCP handlers, `mtg_collector.mcp_server`
`_search_cards` and `_get_cards` at commit `8d53aa92`, over a **throwaway copy of the
repository's `tests/fixtures/test-data.sqlite`**, migrated with `init_db` and seeded for the
recording. The code, the reply shape and the card data are the server's; the collection is not
prod's.

| File | Call |
|---|---|
| `pool-b.json` | `search_cards` `{"q": "is:unassigned -t:land id<=b", "limit": 500}` (one page) |
| `lands.json` | `get_cards` for the three land printings of `../prod/deck-35.json` |

The seed, every copy `owned`, nonfoil and Near Mint unless said:

- one copy of each of the 11 spell printings of `../prod/deck-35.json`, and of the first 24
  black non-land cards of `j25`, by collector number, that are other cards;
- a second, foil copy of Priest of Gix (`27987965-…`);
- a second, Lightly Played copy of Dark Bargain (`728e4031-…`);
- a second copy of Extinguish the Light (`5acf9403-…`), assigned to a deck, so the reply
  counts only the other one;
- one copy of each of the deck's three land printings.
