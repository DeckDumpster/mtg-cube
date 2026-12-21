---
name: mtg-order-sync
description: Sync TCGplayer and Card Kingdom orders into the user's deckdumpster collection, while the user is signed in to the seller. Find new, changed and canceled orders in the seller's order history, import them once the user says yes, and refresh the shipping status and tracking of every pending order. Use when asked to sync, import or check orders, or to update shipping or tracking.
---

# Syncing seller orders

deckdumpster keeps the user's orders: each one's cards, and its shipping status, tracking and
expected delivery. This skill reads the sellers' order history and brings deckdumpster up to
date. There is no command to run: the work is deckdumpster's tools and the sellers' pages.

**Nothing is written without the user's yes.** That covers an `import_order` commit and every
`update_order`. Show what will change first, then wait.

Read the pages with Claude in Chrome. Without a browser to drive, ask the user to save the pages
and give you the files.

**Signing in is the user's.** When a seller's order history is not reachable (a sign-in page, a
redirect away from it, a captcha), stop, ask the user to sign in, and write nothing until they
have. Never type a password. If they would rather leave that seller out, do, and say in the
report that its orders were not read.

## 1. Open the order history

- **TCGplayer:** `https://store.tcgplayer.com/myaccount/orderhistory`, newest first. Go back a
  page at a time until a whole page dry-runs as `unchanged`, or as far as the user asks.
- **Card Kingdom:** the order history in the user's account on cardkingdom.com. The import reads
  one order's own page (its invoice), not the list: open each order the list shows that
  `list_orders` with `source` `cardkingdom` and `order_numbers` does not already have, or whose
  list entry differs from the stored order.

## 2. Dry-run each page

Call `import_order` without `commit`, once per page, with the page's HTML as `text`. Keep each
call's `preview_id`. Send the HTML, not the visible text: plain text carries no order number, so
every order in it looks new. Take only what the import reads, run as JavaScript in the tab:

- TCGplayer:
  `[...document.querySelectorAll('div.orderWrap')].map(e => e.outerHTML).join('\n')`
- Card Kingdom (the heading holds the order number):
  `document.querySelector('h1').outerHTML + document.querySelector('table[class*=orderContents]').outerHTML`

If the HTML is too large to pass on whole, do not cut it: read the page and give the same orders
as data in `orders`, with every item. `seller_name` is the seller as the page names it
(`Card Kingdom` for Card Kingdom, whose orders also take `source` `cardkingdom`), since an order
is known by its number and seller.

A call that finds no order means the page is not an order history or you are not signed in. An
order that comes back with no `order_number` is not to be committed (`skip_orders`).

## 3. Report

Across all the pages, before anything is committed:

- **New** orders (`import_state` `new`): seller, number, date, cards and total.
- **Changed** orders (`changed`), with their `differences`. A commit writes only the shipping
  fields and the copies the stored order lacks. A difference in price or total, or a card
  deckdumpster has and the page does not, is left as it is: say so.
- **Cancellations**: every order whose `shipping_status` is `canceled` and that is new or
  changed, each on its own line. Committing one removes its copies still on order, and any cube
  or deck hold on them.
- **Lines that did not resolve** (an `error` on the item): a line with no `printing_id` is not
  imported, and one with both may be the wrong printing. Offer `corrections`; `search_cards`
  finds the printing.

Unchanged orders need only a count. A pasted Card Kingdom page states no shipping status,
tracking or expected delivery, so `unchanged` does not mean a Card Kingdom order's shipping is
current: step 5 checks it.

## 4. Commit on the user's yes

For each page with something to write, call `import_order` with `commit` true and its
`preview_id`, with `skip_orders` for the orders the user leaves out and their `corrections`. New
copies are ordered, not owned. A dry run is kept for an hour; if the commit says it is unknown,
dry-run the page again and check the report still holds.

## 5. Refresh every pending order

Call `list_orders` with `pending` true and no other filter. These are all the orders with cards
still to arrive, from both sellers, including ones older than the pages read above. Check every
one against the seller:

- **TCGplayer:** the order's `seller_url` (the history searched by its number:
  `https://store.tcgplayer.com/myaccount/orderhistory?SearchString=NUMBER`). One number can span
  several sellers: match `seller_name`. "Shipping Not Confirmed" is `not_confirmed`; "Shipped
  With Tracking: AC092646" is `shipped` with `tracking_number` `AC092646` and `tracking_url`
  `https://tcgp.shipment.co/track/AC092646`; "Shipped Without Tracking" is `shipped`; "Canceled"
  is `canceled`. "est. delivery by" gives `estimated_delivery`.
- **Card Kingdom:** find the order by its number in the account's order history and read what the
  page says of shipping and tracking. Do not rely on its `seller_url`: that link is unconfirmed.

Show the user every change as old and new values, cancellations marked as removing the cards
still on order and their holds. After their yes, call `update_order` once per changed order.
Send only the fields the page states: a `null` clears a field. An order already `canceled` or up
to date gets no call. List the pending orders you could not check (not found on the site, or
from another source) instead of guessing their status.

## The deckdumpster tools

- `list_orders` (`source`, `order_numbers`, `pending`, `since`): orders with their shipping
  fields, `seller_url`, and counts of cards and of cards still on order.
- `get_order` (`id`): one order and its copies, to show what a cancellation would remove.
- `import_order` (`text`, `orders`, `format`, `preview_id`, `commit`, `corrections`,
  `skip_orders`, `status`): dry-run a page, then commit the dry run.
- `update_order` (`id`, `shipping_status`, `tracking_number`, `tracking_url`,
  `estimated_delivery`): write one order's shipping.
- `search_cards` (`q`, `limit`, `cursor`): find the printing for a correction.
