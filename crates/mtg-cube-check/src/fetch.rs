//! The checks over decks the checker fetches itself, so no agent copies a deck by hand.
//! [`Source`] is where they come from.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::digest::{count, verify_digest};
use crate::mcp_client::McpClient;
use crate::pack::{COLOURS, check_pack_value, identity, is_land_type};

pub trait Source {
    /// Ids of the decks in the deck group whose id is `group`, in id order. An unknown group is
    /// an error naming its id.
    fn list_group(&self, group: i64) -> Result<Vec<i64>, String>;
    /// Ids of the decks that are packs of the cube whose id is `cube`, in id order. An unknown
    /// cube is an error naming its id.
    fn list_cube(&self, cube: i64) -> Result<Vec<i64>, String> {
        Err(format!("not found: cube {cube}"))
    }
    /// `get_deck`'s document for deck `id`, its `lines_digest` already verified. An error names
    /// the deck.
    fn deck(&self, id: i64) -> Result<Value, String>;
    /// The owned copies of a printing, in every finish and condition.
    fn owned(&self, printing: &Printing) -> Result<u64, String>;
    /// Every row of `search_cards` for `q`, all pages.
    fn search(&self, q: &str) -> Result<Vec<Value>, String>;
    /// `get_cards`' card for each of these printing ids that is one, owned or not.
    fn lookup(&self, ids: &[&str]) -> Result<Vec<Value>, String>;
}

/// A printing as an owned-count lookup names it.
pub struct Printing<'a> {
    pub id: &'a str,
    pub set_code: &'a str,
    pub collector_number: &'a str,
}

/// Where a set of saved packs comes from: the decks of a deck group, or the packs of a cube,
/// each by its deckdumpster id. A name is an owner-editable label and identifies neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packs {
    Group(i64),
    Cube(i64),
}

impl std::fmt::Display for Packs {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Packs::Group(id) => write!(f, "group {id}"),
            Packs::Cube(id) => write!(f, "cube {id}"),
        }
    }
}

impl Packs {
    /// The decks, in id order, however many there are.
    pub fn list(&self, src: &dyn Source) -> Result<Vec<i64>, String> {
        match *self {
            Packs::Group(id) => src.list_group(id),
            Packs::Cube(id) => src.list_cube(id),
        }
    }
}

/// The decks of a group or cube; none is an error, never a vacuous `ok`.
pub fn pack_decks(src: &dyn Source, packs: &Packs) -> Result<Vec<i64>, String> {
    let ids = packs.list(src)?;
    if ids.is_empty() {
        return Err(format!("no decks in {packs}"));
    }
    Ok(ids)
}

/// The `search_cards` query for the copies of a printing that match `scope`. deckdumpster's
/// `cn:` compares numbers and matches no card for any other collector number (`DDE-7`), so such
/// a printing is searched for in its whole set.
fn printing_query(set: &str, number: &str, scope: &str) -> String {
    if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
        format!("s:{set} cn:{number} {scope}")
    } else {
        format!("s:{set} {scope}")
    }
}

/// One `search_cards` row's printing id and copies.
fn row_copies(row: &Value) -> Result<(&str, u64), String> {
    let id = row["printing_id"]
        .as_str()
        .ok_or("search_cards returned a row with no printing_id")?;
    let qty = count(&row["qty"]).ok_or("search_cards returned a row with no qty")?;
    Ok((id, qty))
}

/// The rows of every page of `search`, which answers one `search_cards` call. A page that
/// cannot be read is an error, never a short result.
fn all_rows(
    q: &str,
    mut search: impl FnMut(Value) -> Result<Value, String>,
) -> Result<Vec<Value>, String> {
    let mut args = json!({"q": q});
    let mut found = Vec::new();
    loop {
        let mut page = search(args.clone())?;
        match page["results"].take() {
            Value::Array(rows) => found.extend(rows),
            _ => return Err("search_cards returned no list of results".to_string()),
        }
        match page.get("next_cursor") {
            Some(Value::Null) => return Ok(found),
            Some(next @ Value::String(_)) if *next != args["cursor"] => {
                args["cursor"] = next.clone();
            }
            Some(next @ Value::String(_)) => {
                return Err(format!("search_cards repeated next_cursor {next}"));
            }
            _ => return Err("search_cards returned no next_cursor".to_string()),
        }
    }
}

/// The owned copies of `printing`: `qty` summed over its rows on every page of `search`.
pub fn owned_copies(
    printing: &Printing,
    search: impl FnMut(Value) -> Result<Value, String>,
) -> Result<u64, String> {
    let (set, number) = (printing.set_code, printing.collector_number);
    let query = printing_query(set, number, "status:owned");
    let mut owned = 0;
    for row in all_rows(&query, search)? {
        let (id, qty) = row_copies(&row)?;
        if id == printing.id {
            owned += qty;
        }
    }
    Ok(owned)
}

/// The most card ids `get_cards` takes in one call.
const CARD_BATCH: usize = 500;

/// What limits a search to the owned copies no deck or binder holds. Without a `status:` term
/// deckdumpster also counts ordered copies, which cannot go into a pack and which `cube-copies`
/// does not count.
const UNASSIGNED: &str = "is:unassigned status:owned";

/// Whether a card or `search_cards` row is a land, which no allocation pick may be: the front
/// face, as `pack` reads it.
pub(crate) fn is_land(card: &Value) -> bool {
    card["type_line"].as_str().is_some_and(is_land_type)
}

/// What the searches of one allocation have found.
#[derive(Default)]
struct Found {
    /// The first row each printing was found in.
    rows: BTreeMap<String, Value>,
    /// The unassigned copies of each printing: the largest sum of `qty` over its rows in any one
    /// search, so finish and condition rows add up and a narrower search never undercounts.
    unassigned: BTreeMap<String, u64>,
}

impl Found {
    /// Runs one search for unassigned copies: the printings it found.
    fn search(&mut self, src: &dyn Source, q: &str) -> Result<Vec<String>, String> {
        let mut sums: BTreeMap<String, u64> = BTreeMap::new();
        for row in src.search(q)? {
            let (id, qty) = row_copies(&row)?;
            *sums.entry(id.to_string()).or_default() += qty;
            self.rows.entry(id.to_string()).or_insert(row);
        }
        for (id, n) in &sums {
            let most = self.unassigned.entry(id.clone()).or_default();
            *most = (*most).max(*n);
        }
        Ok(sums.into_keys().collect())
    }
}

/// One pack of an allocation before its picks have all been found.
#[derive(Default)]
struct Draft {
    name: String,
    saved: bool,
    /// The spells of a saved deck, which hold their copies already.
    held: BTreeSet<String>,
    /// The held printings the deck has more than one copy of, with how many.
    doubled: BTreeMap<String, u64>,
    /// The saved deck's card of each held printing.
    cards: BTreeMap<String, Value>,
    picks: BTreeSet<String>,
    /// The printings the pack's own searches found.
    pool: BTreeSet<String>,
}

impl Draft {
    /// The picks that need an unassigned copy.
    fn planned(&self) -> impl Iterator<Item = &String> {
        self.picks.difference(&self.held)
    }
}

/// A saved deck as a pack: its spells are its picks and are held, and its pool is every
/// unassigned spell within their colours.
fn deck_pack(src: &dyn Source, id: i64, found: &mut Found) -> Result<Draft, String> {
    let doc = src.deck(id)?;
    let name = doc["deck"]["name"]
        .as_str()
        .map_or_else(|| format!("deck {id}"), str::to_string);
    let mut draft = Draft {
        name,
        saved: true,
        ..Draft::default()
    };
    let lines = doc["lines"]
        .as_array()
        .ok_or_else(|| format!("deck {id}: lines is not a list"))?;
    let mut colours = BTreeSet::new();
    let mut copies: BTreeMap<&str, u64> = BTreeMap::new();
    for line in lines {
        let printing = line["printing_id"]
            .as_str()
            .ok_or_else(|| format!("deck {id}: a line has no printing_id"))?;
        let card = &doc["cards"][printing];
        if !card["type_line"].is_string() {
            return Err(format!(
                "deck {id}: printing {printing} has no card with a type_line"
            ));
        }
        if is_land(card) {
            continue;
        }
        let found_in = identity(card["color_identity"].as_str())
            .map_err(|e| format!("deck {id}: printing {printing}: color_identity: {e}"))?;
        colours.extend(found_in);
        // One printing can be several lines, one per finish and zone.
        *copies.entry(printing).or_default() +=
            count(&line["qty"]).ok_or_else(|| format!("deck {id}: line {printing} has no qty"))?;
        let mut card = card.clone();
        card["printing_id"] = json!(printing);
        draft.cards.insert(printing.to_string(), card);
        draft.held.insert(printing.to_string());
    }
    draft.picks = draft.held.clone();
    draft.doubled = copies
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(printing, n)| (printing.to_string(), n))
        .collect();
    // In the order a query names them.
    let colours: String = COLOURS
        .iter()
        .filter(|(c, _)| colours.contains(c))
        .map(|(c, _)| c.to_ascii_lowercase())
        .collect();
    if colours.is_empty() {
        return Err(format!(
            "deck {id} ({}) has no coloured spell, so it has no pool to allocate from",
            draft.name
        ));
    }
    let query = format!("{UNASSIGNED} -t:land id<={colours}");
    draft.pool.extend(found.search(src, &query)?);
    Ok(draft)
}

/// The strings of a plan pack's `key`, which may be left out.
fn strings<'a>(pack: &'a Value, key: &str) -> Result<Vec<&'a str>, String> {
    match &pack[key] {
        Value::Null => Ok(Vec::new()),
        list => list
            .as_array()
            .and_then(|list| list.iter().map(Value::as_str).collect())
            .ok_or_else(|| format!("a plan pack's `{key}` must be an array of strings")),
    }
}

/// The `n`th pack of a plan, from 1.
fn plan_pack(src: &dyn Source, n: usize, pack: &Value, found: &mut Found) -> Result<Draft, String> {
    let fields = pack.as_object().ok_or("a plan pack must be an object")?;
    // A misspelt field would leave its picks out and pass the plan without them.
    let known = ["name", "queries", "deck", "picks"];
    if let Some(field) = fields.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!(
            "a plan pack has no field `{field}`; it takes name, queries, deck and picks"
        ));
    }
    let mut draft = match &pack["deck"] {
        Value::Null => Draft {
            name: format!("Pack {n}"),
            ..Draft::default()
        },
        deck => {
            let id = deck.as_i64().ok_or("a plan pack's `deck` is a deck id")?;
            deck_pack(src, id, found)?
        }
    };
    match &pack["name"] {
        Value::Null => {}
        name => {
            let name = name.as_str().ok_or("a plan pack's `name` is a string")?;
            draft.name = name.to_string();
        }
    }
    for query in strings(pack, "queries")? {
        // Parenthesized, so that an `or` in the query is limited to unassigned copies too.
        let query = format!("({query}) {UNASSIGNED}");
        draft.pool.extend(found.search(src, &query)?);
    }
    let picks = strings(pack, "picks")?;
    draft.picks.extend(picks.into_iter().map(str::to_string));
    Ok(draft)
}

/// Finds the card of each pick no search returned, from its saved deck or looked up by
/// printing id, so a land is refused whether or not a query fetched it; and searches for the
/// unassigned copies of each spell a pack plans to take, since a pack's own query may be too
/// narrow to count them all. Returns the cards found.
fn find_picks(
    src: &dyn Source,
    drafts: &[Draft],
    found: &mut Found,
) -> Result<BTreeMap<String, Value>, String> {
    let mut cards: BTreeMap<String, Value> = BTreeMap::new();
    for draft in drafts {
        cards.extend(draft.cards.clone());
    }
    let unknown: BTreeSet<&str> = drafts
        .iter()
        .flat_map(|d| &d.picks)
        .filter(|id| !found.rows.contains_key(*id) && !cards.contains_key(*id))
        .map(String::as_str)
        .collect();
    let unknown: Vec<&str> = unknown.into_iter().collect();
    for batch in unknown.chunks(CARD_BATCH) {
        for card in src.lookup(batch)? {
            let id = card["printing_id"]
                .as_str()
                .ok_or("get_cards returned a card with no printing_id")?;
            cards.insert(id.to_string(), card.clone());
        }
    }
    let planned: BTreeSet<&String> = drafts.iter().flat_map(Draft::planned).collect();
    let mut queries = BTreeSet::new();
    for id in planned {
        let card = found.rows.get(id).or_else(|| cards.get(id));
        let Some(card) = card.filter(|c| !is_land(c)) else {
            continue;
        };
        let (Some(set), Some(number)) =
            (card["set_code"].as_str(), card["collector_number"].as_str())
        else {
            return Err(format!(
                "printing {id} has no set_code and collector_number to count its copies by"
            ));
        };
        queries.insert(printing_query(set, number, UNASSIGNED));
    }
    for query in queries {
        found.search(src, &query)?;
    }
    Ok(cards)
}

/// The allocation document for saved packs (a group's or a cube's), a plan, or both: `unassigned`, the
/// unassigned copies of each printing found, and one entry per pack with its picks, the
/// printings a saved deck holds, and as `eligible` the rows of its pool and picks. A pick that
/// is no card has no row.
pub fn allocation(
    src: &dyn Source,
    saved: Option<&Packs>,
    plan: Option<&Value>,
) -> Result<Value, String> {
    let mut found = Found::default();
    let mut drafts = Vec::new();
    if let Some(saved) = saved {
        for id in pack_decks(src, saved)? {
            drafts.push(deck_pack(src, id, &mut found)?);
        }
    }
    if let Some(plan) = plan {
        let packs = plan["packs"]
            .as_array()
            .ok_or("a plan's `packs` must be an array")?;
        for (n, pack) in packs.iter().enumerate() {
            drafts.push(plan_pack(src, n + 1, pack, &mut found)?);
        }
    }
    if drafts.is_empty() {
        return Err("nothing to allocate: give a group, or a plan with packs".to_string());
    }
    let cards = find_picks(src, &drafts, &mut found)?;
    let packs: Vec<Value> = drafts
        .iter()
        .map(|d| {
            let eligible: Vec<&Value> = d
                .pool
                .union(&d.picks)
                .filter_map(|id| found.rows.get(id).or_else(|| cards.get(id)))
                .collect();
            json!({
                "name": d.name, "saved": d.saved, "held": d.held, "doubled": d.doubled,
                "picks": d.picks, "eligible": eligible,
            })
        })
        .collect();
    Ok(json!({"unassigned": found.unassigned, "packs": packs}))
}

/// The `id` of each of these decks, in id order; one with none is the error `missing`.
fn ids_of(decks: &[Value], missing: &str) -> Result<Vec<i64>, String> {
    let mut ids = decks
        .iter()
        .map(|d| d["id"].as_i64().ok_or_else(|| missing.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    ids.sort();
    Ok(ids)
}

/// deckdumpster over its `/mcp`.
pub struct Site {
    client: RefCell<McpClient>,
}

impl Site {
    pub fn new(base: &str, token: String) -> Site {
        Site {
            client: RefCell::new(McpClient::new(base, token)),
        }
    }

    fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.client.borrow_mut().call(tool, args)
    }
}

impl Source for Site {
    fn list_group(&self, group: i64) -> Result<Vec<i64>, String> {
        // deckdumpster answers `{"group": {...}, "decks": [...]}`; its decks are read beside the
        // group, or within it should it ever nest them.
        let got = self.call("get_group", json!({"id": group}))?;
        let decks = got["decks"]
            .as_array()
            .or_else(|| got["group"]["decks"].as_array())
            .ok_or_else(|| format!("get_group returned no list of decks for group {group}"))?;
        ids_of(
            decks,
            &format!("get_group returned a deck of group {group} with no id"),
        )
    }

    fn list_cube(&self, cube: i64) -> Result<Vec<i64>, String> {
        let got = self.call("get_cube", json!({"id": cube}))?;
        let packs = got["cube"]["packs"]
            .as_array()
            .ok_or_else(|| format!("get_cube returned no list of packs for cube {cube}"))?;
        ids_of(
            packs,
            &format!("get_cube returned a pack of cube {cube} with no id"),
        )
    }

    fn deck(&self, id: i64) -> Result<Value, String> {
        self.call("get_deck", json!({"id": id}))
            .and_then(|doc| verify_digest(&doc).map(|()| doc))
            .map_err(|e| format!("deck {id}: {e}"))
    }

    fn owned(&self, printing: &Printing) -> Result<u64, String> {
        owned_copies(printing, |args| self.call("search_cards", args))
    }

    fn search(&self, q: &str) -> Result<Vec<Value>, String> {
        all_rows(q, |args| self.call("search_cards", args))
    }

    fn lookup(&self, ids: &[&str]) -> Result<Vec<Value>, String> {
        let mut reply = self.call("get_cards", json!({"ids": ids}))?;
        match reply["cards"].take() {
            Value::Object(cards) => Ok(cards.into_iter().map(|(_, card)| card).collect()),
            _ => Err("get_cards returned no cards".to_string()),
        }
    }
}

/// The decks a check is asked for.
pub enum Decks {
    Ids(Vec<i64>),
    Packs(Packs),
}

/// `text` with every line naming its deck by `label`.
fn labelled_lines<'a>(label: &str, text: impl Iterator<Item = &'a str>) -> String {
    let lines: Vec<String> = text.map(|l| format!("{label}: {l}")).collect();
    lines.join("\n")
}

/// The pack check of each deck: the exit code, the worst of the decks', and the text. With more
/// than one deck every line names its deck, and a deck that cannot be judged does not hide the
/// others.
pub fn check_packs(src: &dyn Source, decks: Decks) -> (i32, String) {
    let ids = match decks {
        Decks::Ids(ids) if ids.is_empty() => Err("deck_ids is empty".to_string()),
        Decks::Ids(ids) => Ok(ids),
        Decks::Packs(packs) => pack_decks(src, &packs),
    };
    let ids = match ids {
        Ok(ids) => ids,
        Err(e) => return (2, e),
    };
    let several = ids.len() > 1;
    let (mut worst, mut lines) = (0, Vec::new());
    for id in ids {
        let (code, text) = match src.deck(id) {
            // The source's error already names the deck on its first line.
            Err(e) => {
                let mut rest = e.lines();
                let first = rest.next().unwrap_or_default();
                let rest = labelled_lines(&format!("deck {id}"), rest);
                let text = [first, &rest].join("\n");
                (2, text.trim_end_matches('\n').to_string())
            }
            Ok(doc) => {
                let (code, text) = crate::render(check_pack_value(&doc));
                if several {
                    let name = doc["deck"]["name"].as_str().unwrap_or("(unnamed)");
                    let label = format!("deck {id} {name}");
                    (code, labelled_lines(&label, text.lines()))
                } else {
                    (code, text)
                }
            }
        };
        worst = worst.max(code);
        lines.push(text);
    }
    (worst, lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::{Behaviour, CUBE, SESSION, Server, TOKEN};

    /// The id of the group the loopback server serves.
    const GROUP: i64 = 12;
    use crate::prod;

    /// `check_cube` as Claude Code reaches it, through the stdio server, against the loopback
    /// site: the tool's text and `isError`.
    fn check_cube(server: &Server, args: Value) -> (String, bool) {
        let base = server.base.clone();
        let open = move || -> Result<Box<dyn Source>, String> {
            Ok(Box::new(Site::new(&base, TOKEN.to_string())))
        };
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "check_cube", "arguments": args}});
        let mut out = Vec::new();
        crate::mcp::serve(call.to_string().as_bytes(), &mut out, &open).unwrap();
        let reply: Value = serde_json::from_slice(&out).unwrap();
        let result = &reply["result"];
        (
            result["content"][0]["text"].as_str().unwrap().to_string(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn one_deck(id: i64) -> Value {
        json!({"mode": "pack", "deck_ids": [id]})
    }

    fn of_file(id: u32) -> String {
        crate::render(check_pack_value(&prod::deck(id))).1
    }

    /// Two captures as a group, listed out of id order.
    fn two_decks() -> Behaviour {
        Behaviour {
            group: (GROUP, vec![19, 15]),
            ..Behaviour::with_decks(&[15, 19])
        }
    }

    fn labelled(id: u32) -> Vec<String> {
        let name = prod::deck(id)["deck"]["name"].as_str().unwrap().to_string();
        of_file(id)
            .lines()
            .map(|l| format!("deck {id} {name}: {l}"))
            .collect()
    }

    #[test]
    fn a_deck_is_fetched_verified_and_checked_over_json_replies() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
    }

    #[test]
    fn the_same_over_sse_replies_with_a_session_id() {
        let server = Server::start(Behaviour {
            sse: true,
            ..Behaviour::with_decks(&[35])
        });
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
        let requests = server.requests();
        assert_eq!(requests.len(), 3, "{requests:?}");
        assert_eq!(requests[0].header("mcp-session-id"), None);
        for later in &requests[1..] {
            assert_eq!(later.header("mcp-session-id"), Some(SESSION), "{later:?}");
        }
    }

    #[test]
    fn a_group_is_checked_deck_by_deck() {
        let server = Server::start(two_decks());
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "group": GROUP}));
        assert!(!is_error, "{text}");
        let want = [labelled(15), labelled(19)].concat().join("\n");
        assert_eq!(text, want);
        let asked: Vec<Value> = server
            .requests()
            .iter()
            .filter(|r| r.body["method"] == "tools/call")
            .map(|r| r.body["params"].clone())
            .collect();
        assert_eq!(
            asked[0],
            json!({"name": "get_group", "arguments": {"id": GROUP}})
        );
    }

    #[test]
    fn a_cube_is_checked_pack_by_pack() {
        let server = Server::start(two_decks());
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "cube": CUBE}));
        assert!(!is_error, "{text}");
        let want = [labelled(15), labelled(19)].concat().join("\n");
        assert_eq!(text, want);
        let asked: Vec<String> = server
            .requests()
            .iter()
            .filter_map(|r| r.body["params"]["name"].as_str().map(String::from))
            .collect();
        assert!(!asked.iter().any(|t| t == "list_cubes"), "{asked:?}");

        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "cube": 8}));
        assert!(is_error);
        assert_eq!(text, "not found: cube 8");
    }

    #[test]
    fn a_deck_that_cannot_be_fetched_does_not_hide_the_others() {
        let server = Server::start(two_decks());
        let (text, is_error) =
            check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 999, 19]}));
        assert!(is_error, "{text}");
        let missing = vec!["deck 999: deck not found".to_string()];
        let want = [labelled(15), missing, labelled(19)].concat().join("\n");
        assert_eq!(text, want);
    }

    #[test]
    fn every_line_of_a_long_error_names_its_deck() {
        let server = Server::start(Behaviour {
            fail: Some((502, "<html>\nbad gateway\n</html>".to_string())),
            ..Behaviour::default()
        });
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 19]}));
        assert!(is_error, "{text}");
        let want = [15, 19].map(|id| {
            format!("deck {id}: /mcp: HTTP 502: <html>\ndeck {id}: bad gateway\ndeck {id}: </html>")
        });
        assert_eq!(text, want.join("\n"));
    }

    #[test]
    fn a_broken_rule_is_a_result_and_not_a_tool_error() {
        let failing = prod::DECKS
            .iter()
            .map(|&(id, _)| id)
            .find(|&id| crate::render(check_pack_value(&prod::deck(id))).0 == 1)
            .expect("a capture that breaks a rule");
        let id = i64::from(failing);
        let server = Server::start(Behaviour::with_decks(&[15, failing]));
        assert!(of_file(failing).starts_with("FAIL "));
        assert_eq!(check_cube(&server, one_deck(id)), (of_file(failing), false));
        let site = Site::new(&server.base, TOKEN.to_string());
        let want = [labelled(15), labelled(failing)].concat().join("\n");
        assert_eq!(
            check_packs(&site, Decks::Ids(vec![15, id])),
            (1, want.clone())
        );
        assert_eq!(
            check_cube(&server, json!({"mode": "pack", "deck_ids": [15, id]})),
            (want, false)
        );
        assert_eq!(check_packs(&site, Decks::Ids(vec![id, 999])).0, 2);
    }

    #[test]
    fn a_deck_that_cannot_be_judged_is_labelled_and_is_an_error() {
        let mut behaviour = two_decks();
        let doc = &mut behaviour.decks[1];
        let line = doc["lines"][0]["printing_id"].as_str().unwrap().to_string();
        doc["cards"][&line]["cmc"] = Value::Null;
        doc["lines_digest"] =
            json!(crate::digest::lines_digest(&doc["lines"], &doc["cards"]).unwrap());
        let server = Server::start(behaviour);
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 19]}));
        assert!(is_error, "{text}");
        let last = text.lines().last().unwrap();
        assert!(last.starts_with("deck 19 Ritual: card '"), "{text}");
    }

    #[test]
    fn an_altered_deck_from_the_site_is_refused() {
        let mut behaviour = Behaviour::with_decks(&[35]);
        let doc = &mut behaviour.decks[0];
        let line = doc["lines"][0]["printing_id"].as_str().unwrap().to_string();
        doc["cards"][&line]["mana_cost"] = json!("{B}{B}");
        let server = Server::start(behaviour);
        let (text, is_error) = check_cube(&server, one_deck(35));
        assert!(is_error, "{text}");
        assert_eq!(text, "deck 35: this is not the saved deck: digest mismatch");
    }

    #[test]
    fn an_empty_group_is_an_error() {
        let server = Server::start(Behaviour {
            group: (GROUP, Vec::new()),
            ..Behaviour::default()
        });
        let got = check_cube(&server, json!({"mode": "pack", "group": GROUP}));
        assert_eq!(got, (format!("no decks in group {GROUP}"), true));
        let got = check_cube(&server, json!({"mode": "pack", "group": 99}));
        assert_eq!(got, ("not found: deck group 99".to_string(), true));
    }

    #[test]
    fn an_unknown_deck_is_an_error() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        let got = check_cube(&server, one_deck(999));
        assert_eq!(got, ("deck 999: deck not found".to_string(), true));
    }

    #[test]
    fn a_401_names_the_retry() {
        let server = Server::start(Behaviour {
            fail: Some((401, "unauthorized".to_string())),
            ..two_decks()
        });
        let expired = crate::site::EXPIRED;
        assert!(expired.contains("make any deckdumpster call in Claude Code, then retry"));
        assert_eq!(
            check_cube(&server, one_deck(35)),
            (format!("deck 35: {expired}"), true)
        );
        assert_eq!(
            check_cube(&server, json!({"mode": "pack", "group": GROUP})),
            (expired.to_string(), true)
        );
    }

    /// A recorded two-page answer to `s:j25 cn:397 status:owned`, with rows of two printings;
    /// `tests/fixtures/search/README.md` says how it was recorded.
    fn two_pages() -> Vec<Value> {
        [
            include_str!("../tests/fixtures/search/page-1.json"),
            include_str!("../tests/fixtures/search/page-2.json"),
        ]
        .map(|page| serde_json::from_str(page).unwrap())
        .to_vec()
    }

    /// The owned count the live source reads for `printing`, and the arguments of each
    /// `search_cards` call it made.
    fn live_count(printing: Printing) -> (Result<u64, String>, Vec<Value>) {
        let server = Server::start(Behaviour {
            searches: two_pages(),
            ..Behaviour::default()
        });
        let site = Site::new(&server.base, TOKEN.to_string());
        let owned = site.owned(&printing);
        let calls = server
            .requests()
            .iter()
            .filter(|r| r.body["params"]["name"] == "search_cards")
            .map(|r| r.body["params"]["arguments"].clone())
            .collect();
        (owned, calls)
    }

    const GIFT: &str = "f16c2679-b823-4ad3-abd2-ca380835cdaf";

    #[test]
    fn the_owned_count_sums_one_printing_over_both_pages() {
        let (owned, calls) = live_count(Printing {
            id: GIFT,
            set_code: "j25",
            collector_number: "397",
        });
        // One foil on the first page; three and two nonfoils on the second.
        assert_eq!(owned, Ok(1 + 3 + 2));
        let q = "s:j25 cn:397 status:owned";
        let cursor = &two_pages()[0]["next_cursor"];
        assert_eq!(calls, [json!({"q": q}), json!({"q": q, "cursor": cursor})]);
    }

    #[test]
    fn a_collector_number_that_is_not_digits_is_searched_for_by_set() {
        for number in ["DDE-7", "397a", ""] {
            let (owned, calls) = live_count(Printing {
                id: GIFT,
                set_code: "plst",
                collector_number: number,
            });
            assert_eq!(owned, Ok(6), "{number}");
            assert_eq!(calls[0], json!({"q": "s:plst status:owned"}), "{number}");
        }
    }

    #[test]
    fn a_refused_search_is_not_a_count_of_none() {
        let server = Server::start(Behaviour::default());
        let site = Site::new(&server.base, TOKEN.to_string());
        let owned = site.owned(&Printing {
            id: GIFT,
            set_code: "j25",
            collector_number: "397",
        });
        assert_eq!(owned, Err("deck not found".to_string()));
    }

    #[test]
    fn a_group_is_checked_for_copies_over_the_live_source() {
        let deck = prod::deck(35);
        // Every printing of the deck, one row each, all on one page.
        let rows: Vec<Value> = deck["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| json!({"printing_id": l["printing_id"], "qty": l["qty"]}))
            .collect();
        let server = Server::start(Behaviour {
            group: (GROUP, vec![35]),
            searches: vec![json!({"results": rows, "next_cursor": null})],
            ..Behaviour::with_decks(&[35])
        });
        let got = check_cube(&server, json!({"mode": "copies", "group": GROUP}));
        assert_eq!(got, ("ok".to_string(), false));
    }

    #[test]
    fn a_land_pick_is_refused_though_no_query_fetched_it() {
        use crate::recorded::{MOOR, Shelf};
        let shelf = Shelf::stocked(Vec::new());
        let plan = json!({"packs": [{"picks": [MOOR]}]});
        let doc = allocation(&shelf, None, Some(&plan)).unwrap();
        let err = crate::allocate::allocate_value(&doc, false).err().unwrap();
        assert_eq!(
            err,
            format!(
                "allocate: Pack 1 picks {MOOR}, a land; picks are the 12 spells only, never lands"
            )
        );
        assert_eq!(shelf.asked.take(), [format!("lookup {MOOR}")]);
    }

    #[test]
    fn a_saved_pool_is_searched_within_its_spells_colours() {
        use crate::recorded::{GROUP, Shelf};
        let mut deck = prod::deck(35);
        let spell = deck["lines"][0]["printing_id"]
            .as_str()
            .unwrap()
            .to_string();
        deck["cards"][&spell]["color_identity"] = json!("[\"G\", \"W\"]");
        let mut shelf = Shelf::stocked(Vec::new());
        shelf.group = vec![deck];
        let query = "is:unassigned status:owned -t:land id<=wbg";
        shelf.queries.insert(query.to_string(), Vec::new());
        allocation(&shelf, Some(&Packs::Group(GROUP)), None).unwrap();
        assert_eq!(shelf.asked.take(), [query]);
    }

    /// The front face decides what a card is, so a "Sorcery // Land" card is a spell and a
    /// saved deck keeps it among its picks.
    #[test]
    fn a_saved_deck_line_with_a_back_land_face_is_a_pick() {
        use crate::recorded::{GROUP, Shelf};
        let mut deck = prod::deck(35);
        let spell = deck["lines"][0]["printing_id"]
            .as_str()
            .unwrap()
            .to_string();
        deck["cards"][&spell]["type_line"] = json!("Sorcery // Land");
        let mut shelf = Shelf::stocked(Vec::new());
        shelf.group = vec![deck];
        let doc = allocation(&shelf, Some(&Packs::Group(GROUP)), None).unwrap();
        assert_eq!(doc["packs"][0]["picks"].as_array().unwrap().len(), 12);
    }

    #[test]
    fn a_saved_deck_with_no_coloured_spell_is_refused_by_name() {
        use crate::recorded::{GROUP, Shelf};
        let mut deck = prod::deck(35);
        for (_, card) in deck["cards"].as_object_mut().unwrap() {
            card["color_identity"] = Value::Null;
        }
        let mut shelf = Shelf::stocked(Vec::new());
        shelf.group = vec![deck];
        let err = allocation(&shelf, Some(&Packs::Group(GROUP)), None).unwrap_err();
        assert!(
            err.starts_with("deck 35 (Clerics v4 (Jumpstart)) has no coloured spell"),
            "{err}"
        );
    }

    #[test]
    fn nothing_to_allocate_is_an_error_and_not_a_pass() {
        use crate::recorded::{GROUP, Shelf};
        // A shelf whose group holds no deck.
        let shelf = Shelf::stocked(Vec::new());
        assert_eq!(
            allocation(&shelf, Some(&Packs::Group(GROUP)), None).unwrap_err(),
            format!("no decks in group {GROUP}")
        );
        let empty = json!({"packs": []});
        let err = allocation(&shelf, None, Some(&empty)).unwrap_err();
        assert!(err.starts_with("nothing to allocate"), "{err}");
    }

    #[test]
    fn a_misread_plan_is_refused() {
        use crate::recorded::Shelf;
        let shelf = Shelf::stocked(Vec::new());
        for (pack, why) in [
            (json!({"pick": ["a"]}), "no field `pick`"),
            (json!({"picks": "a"}), "`picks` must be an array of strings"),
            (
                json!({"queries": [1]}),
                "`queries` must be an array of strings",
            ),
            (json!({"deck": "35"}), "`deck` is a deck id"),
            (json!({"name": 3}), "`name` is a string"),
            (json!("Alpha"), "must be an object"),
        ] {
            let plan = json!({"packs": [pack]});
            let err = allocation(&shelf, None, Some(&plan)).unwrap_err();
            assert!(err.contains(why), "{plan}: {err}");
        }
    }

    #[test]
    fn the_live_search_reads_every_page_and_lookup_reads_get_cards() {
        let server = Server::start(Behaviour {
            searches: two_pages(),
            cards: Some(json!({"cards": crate::recorded::lands(), "missing": ["gone"]})),
            ..Behaviour::default()
        });
        let site = Site::new(&server.base, TOKEN.to_string());
        let rows = site.search("s:j25 is:unassigned").unwrap();
        let pages = two_pages();
        let want: usize = pages
            .iter()
            .map(|p| p["results"].as_array().unwrap().len())
            .sum();
        assert_eq!(rows.len(), want);
        let cards = site.lookup(&[crate::recorded::MOOR, "gone"]).unwrap();
        assert_eq!(cards.len(), crate::recorded::lands().len());
        let asked = server.requests();
        let last = &asked.last().unwrap().body["params"];
        assert_eq!(last["name"], "get_cards");
        assert_eq!(
            last["arguments"],
            json!({"ids": [crate::recorded::MOOR, "gone"]})
        );
    }

    #[test]
    fn the_user_agent_is_not_a_library_default() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        // The control: the fixture refuses another agent.
        let refused = reqwest::blocking::Client::new()
            .post(format!("{}/mcp", server.base))
            .header("User-Agent", "Python-urllib/3.12")
            .body("{}")
            .send()
            .unwrap();
        assert_eq!(refused.status().as_u16(), 403);
        assert_eq!(refused.text().unwrap(), "error code: 1010");
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
    }
}
