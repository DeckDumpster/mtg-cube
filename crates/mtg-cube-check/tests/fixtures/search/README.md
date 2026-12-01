# Recorded `search_cards` replies

`page-1.json` and `page-2.json` are what deckdumpster's own MCP handler,
`mtg_collector.mcp_server._search_cards` at commit `8d53aa92`, answered on 2026-12-01 over a
**throwaway database seeded for the recording**. The code and the reply shape are the server's;
the collection is not prod's.

The call was `{"q": "s:j25 cn:397 status:owned", "limit": 3}`, then the same with the first
reply's `next_cursor`. `limit` only forces a second page. The seed:

| Printing | Collector number | Owned copies |
|---|---|---|
| Alchemist's Gift (`f16c2679-…`) | `397` | 2 nonfoil, 1 foil, 3 nonfoil lightly played; 4 more `ordered` |
| a second printing (`…0397`) | `397a` | 7 nonfoil, 5 foil |

So `cn:397` also matches `397a`, and rows must be matched on `printing_id`. In the same database
`s:plst cn:DDE-7 status:owned` answered no rows for an owned `DDE-7`, and `s:plst status:owned`
answered it.
