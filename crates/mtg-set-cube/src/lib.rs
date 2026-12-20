//! A set cube: every card of one set at a fixed count per rarity (by default two of each common
//! and uncommon, one of each rare and mythic, no basics), reconciled against the deckdumpster
//! collection.
//!
//! The cube is a deckdumpster cube, "<Set name> Cube". Its list is built once from the set rule
//! (`build_cube_list`) and is what the cube is meant to hold; the copies it holds are taken with
//! `hold_cube_copies`. deckdumpster breaks each line down (`get_cube`): copies the cube holds,
//! free copies it could take, copies on order, and copies something else holds — another deck,
//! another cube or a binder. Those last are listed, so the owner can choose to move one, but never
//! taken. Only the set's own printing fills a line, in any finish: a set cube is the set. A
//! reprint plays the same, but deckdumpster counts any printing toward a line, so `lines` sets
//! the others aside, and `reserve` gives back a reprint the cube holds. `lines` with no set
//! (`plan --any-printing`) counts every printing, as deckdumpster does. The line's preferred
//! printing, the set's own, is the one bought.

pub mod finish;

use std::collections::BTreeMap;

use serde_json::{Value, json};

use mtg_cube_check::mcp_client::McpClient as Mcp;

#[derive(Clone, Debug, PartialEq)]
pub struct Counts {
    pub common: u32,
    pub uncommon: u32,
    pub rare: u32,
    pub mythic: u32,
}

impl Counts {
    pub fn of(&self, rarity: &str) -> u32 {
        match rarity {
            "common" => self.common,
            "uncommon" => self.uncommon,
            "rare" => self.rare,
            "mythic" => self.mythic,
            _ => 0,
        }
    }
    /// The counts a cube's source rule was built from; none for a hand-made list.
    pub fn from_rule(rule: &Value) -> Option<Counts> {
        let of = |r: &str| rule["qty"][r].as_u64().and_then(|n| u32::try_from(n).ok());
        Some(Counts {
            common: of("common")?,
            uncommon: of("uncommon")?,
            rare: of("rare")?,
            mythic: of("mythic")?,
        })
    }
    fn to_json(&self) -> Value {
        json!({"common": self.common, "uncommon": self.uncommon, "rare": self.rare,
               "mythic": self.mythic})
    }
}

/// Whether a card of this Scryfall layout has a face on each side. Split, aftermath, flip and
/// adventure cards have both on one side.
pub fn double_faced(layout: &str) -> bool {
    matches!(
        layout,
        "transform" | "modal_dfc" | "reversible_card" | "double_faced_token"
    )
}

/// What `double_dfcs` did beyond setting each line's `need`.
#[derive(Debug, Default, PartialEq)]
pub struct Doubling {
    /// The double-faced lines whose `need` now differs from the saved list.
    pub differ: Vec<Change>,
    /// Priced above the cap, so kept at the rarity count.
    pub over: Vec<(String, f64)>,
    /// No market price to hold against the cap, so kept at the rarity count.
    pub unpriced: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Change {
    pub oracle_id: String,
    pub printing_id: String,
    pub name: String,
    pub saved: u32,
    pub wanted: u32,
}

/// Want each double-faced line at twice its rarity count: with a cap, only those whose TCGplayer
/// market price is at or below it, the rest at the rarity count. Lines of a rarity counted 0 are
/// left as they are.
pub fn double_dfcs(lines: &mut [Line], counts: &Counts, cap: Option<f64>) -> Doubling {
    let mut done = Doubling::default();
    for l in lines {
        let count = counts.of(&l.rarity);
        if count == 0 || !double_faced(&l.layout) {
            continue;
        }
        let wanted = match (cap, l.tcg_price) {
            (Some(cap), Some(price)) if price > cap => {
                done.over.push((l.name.clone(), price));
                count
            }
            (Some(_), None) => {
                done.unpriced.push(l.name.clone());
                count
            }
            _ => count * 2,
        };
        if wanted != l.need {
            done.differ.push(Change {
                oracle_id: l.oracle_id.clone(),
                printing_id: l.printing_id.clone(),
                name: l.name.clone(),
                saved: l.need,
                wanted,
            });
            l.need = wanted;
        }
    }
    done
}

/// Write the changed counts into cube `id`'s list, each line keeping its preferred printing.
pub fn save_counts(m: &mut Mcp, id: i64, changes: &[Change]) -> Result<(), String> {
    for c in changes {
        m.call(
            "set_cube_line",
            json!({"id": id, "oracle_id": c.oracle_id, "qty": c.wanted,
                   "printing_id": c.printing_id}),
        )?;
    }
    Ok(())
}

/// One copy, as a cube line lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub copy_id: i64,
    pub printing_id: String,
    pub finish: String,
}

/// One line of the cube and where the copies that could fill it stand.
#[derive(Clone, Debug)]
pub struct Line {
    pub name: String,
    /// Scryfall layout: decides the name a store knows the card by (`store_name`).
    pub layout: String,
    pub oracle_id: String,
    /// The preferred printing's set (upper case) and collector number: what is bought.
    pub set: String,
    pub number: String,
    pub rarity: String,
    pub printing_id: String,
    pub tcg_price: Option<f64>,
    pub ck_price: Option<f64>,
    pub need: u32,
    /// Copies the cube holds, owned or on order.
    pub held: Vec<Copy>,
    /// How many of `held` are still on order.
    pub held_ordered: u32,
    /// Owned copies nothing holds: the cube may take these.
    pub free: Vec<Copy>,
    /// Copies on order that nothing holds: the cube may take these too.
    pub on_order: Vec<Copy>,
    /// Who holds each copy something else holds: `deck NAME`, `cube NAME` or `binder NAME`.
    pub elsewhere: Vec<String>,
    /// Copies the cube holds of a printing that does not count: `reserve` gives them back.
    pub off_set: Vec<Copy>,
}

impl Line {
    pub fn front(&self) -> &str {
        self.name.split(" // ").next().unwrap_or(&self.name)
    }
    /// The name stores sell the card under: a card with two faces on two sides (transform,
    /// modal, flip, adventure, meld) goes by its front face, and one with two halves on one side
    /// (split, aftermath) by both. TCGplayer Mass Entry refuses "Mayor of Avabruck // Howlpack
    /// Alpha" as InvalidProduct and takes "Mayor of Avabruck" (observed 2026-12-03).
    pub fn store_name(&self) -> &str {
        match self.layout.as_str() {
            "split" | "aftermath" => &self.name,
            _ => self.front(),
        }
    }
    fn held_count(&self) -> u32 {
        (self.held.len() as u32).min(self.need)
    }
    /// The copies the cube should take, as many as the line is short: free copies first, then
    /// copies on order that nothing holds.
    pub fn to_take(&self) -> Vec<&Copy> {
        let short = self.need.saturating_sub(self.held_count()) as usize;
        self.free.iter().chain(&self.on_order).take(short).collect()
    }
    /// Copies the cube holds once it has taken what it should.
    pub fn reservable(&self) -> u32 {
        self.held_count() + self.to_take().len() as u32
    }
    /// How many of those are still on order.
    pub fn ordered(&self) -> u32 {
        let taken = self.to_take().len().saturating_sub(self.free.len()) as u32;
        self.held_ordered.min(self.held_count()) + taken
    }
    pub fn buy(&self) -> u32 {
        self.need.saturating_sub(self.reservable())
    }
    pub fn to_json(&self) -> Value {
        let copies = |v: &[Copy]| -> Value {
            v.iter()
                .map(|c| json!({"copy_id": c.copy_id, "printing_id": c.printing_id, "finish": c.finish}))
                .collect()
        };
        json!({"name": self.name, "set": self.set, "number": self.number, "rarity": self.rarity,
               "printing_id": self.printing_id, "oracle_id": self.oracle_id, "need": self.need,
               "reservable": self.reservable(), "ordered": self.ordered(), "buy": self.buy(),
               "tcg_price": self.tcg_price, "ck_price": self.ck_price,
               "held": copies(&self.held), "free": copies(&self.free),
               "on_order": copies(&self.on_order), "elsewhere": self.elsewhere,
               "off_set": copies(&self.off_set)})
    }
}

/// Every result of `q`, following the cursor.
pub fn search_all(m: &mut Mcp, q: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut args = json!({"q": q, "limit": 500});
        if let Some(c) = &cursor {
            args["cursor"] = json!(c);
        }
        let r = m.call("search_cards", args)?;
        out.extend(r["results"].as_array().cloned().unwrap_or_default());
        match r["next_cursor"].as_str() {
            Some(c) if !c.is_empty() => cursor = Some(c.to_string()),
            _ => return Ok(out),
        }
    }
}

fn price(v: &Value) -> Option<f64> {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| v.as_f64())
}

/// The source rule of cube `id`, null when its list was not generated. A cube is found by its id
/// only: its name is the owner's label and means nothing here.
pub fn source_rule(m: &mut Mcp, id: i64) -> Result<Value, String> {
    let listed = m.call("list_cubes", json!({}))?;
    listed["cubes"]
        .as_array()
        .ok_or("list_cubes returned no list of cubes")?
        .iter()
        .find(|c| c["id"].as_i64() == Some(id))
        .map(|c| c["source_rule"].clone())
        .ok_or(format!("no cube {id}"))
}

/// The rule `build_cube_list` keeps for a set at these counts, without basic lands.
pub fn rule(set: &str, counts: &Counts) -> Value {
    json!({"set_code": set.to_lowercase(), "no_basics": true, "qty": counts.to_json()})
}

/// Generate cube `id`'s list from the set rule, replacing it. A list claims no copies, so this
/// touches nothing in the collection.
pub fn build_list(m: &mut Mcp, id: i64, set: &str, counts: &Counts) -> Result<(), String> {
    let mut args = rule(set, counts);
    args["id"] = json!(id);
    m.call("build_cube_list", args)?;
    Ok(())
}

/// Create a cube named `name` with its list built from the set rule. Returns its id.
pub fn create(
    m: &mut Mcp,
    name: &str,
    description: &str,
    set: &str,
    counts: &Counts,
) -> Result<i64, String> {
    let made = m.call(
        "create_cube",
        json!({"name": name, "description": description}),
    )?;
    let id = made["cube"]["id"]
        .as_i64()
        .ok_or(format!("create_cube: no id in {made}"))?;
    build_list(m, id, set, counts)?;
    Ok(id)
}

fn copies(v: &Value) -> Vec<Copy> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Copy {
                copy_id: c["copy_id"].as_i64()?,
                printing_id: c["printing_id"].as_str()?.to_string(),
                finish: c["finish"].as_str().unwrap_or("nonfoil").to_string(),
            })
        })
        .collect()
}

fn holder(c: &Value) -> String {
    let h = &c["holder"];
    let name = h["name"].as_str().unwrap_or("?");
    match (h["kind"].as_str(), h["cube_name"].as_str()) {
        (Some("deck"), Some(cube)) => format!("deck {name} (a pack of cube {cube})"),
        (Some(kind), _) => format!("{kind} {name}"),
        (None, _) => name.to_string(),
    }
}

/// The cube's lines, from `get_cube`'s breakdown and each line's card: a line with no preferred
/// printing is priced and bought at the printing of one of its copies, where it has one. With a
/// set, only copies of that set's printings count; the others the cube holds are `off_set`.
pub fn lines(m: &mut Mcp, cube_id: i64, set: Option<&str>) -> Result<Vec<Line>, String> {
    let got = m.call("get_cube", json!({"id": cube_id}))?;
    let raw = got["cube"]["lines"]
        .as_array()
        .ok_or("get_cube returned no lines")?
        .clone();
    // Every printing named: each line's own and each of its copies', so a copy's set is known.
    let mut ids: Vec<String> = raw
        .iter()
        .flat_map(|l| {
            let own = l["printing_id"].as_str().map(String::from);
            let of_copies = COPY_LISTS
                .iter()
                .flat_map(|k| l[*k].as_array().into_iter().flatten())
                .filter_map(|c| c["printing_id"].as_str().map(String::from));
            own.into_iter().chain(of_copies).collect::<Vec<_>>()
        })
        .collect();
    ids.sort();
    ids.dedup();
    let mut cards: BTreeMap<String, Value> = BTreeMap::new();
    for chunk in ids.chunks(500) {
        let r = m.call("get_cards", json!({"ids": chunk}))?;
        if let Some(found) = r["cards"].as_object() {
            cards.extend(found.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    }
    let mut out: Vec<Line> = raw.iter().map(|l| line_of(l, &cards, set)).collect();
    out.sort_by_key(|l| {
        let n: u32 = l
            .number
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(u32::MAX);
        (l.set.clone(), n, l.number.clone())
    });
    Ok(out)
}

/// The copy lists `get_cube` gives each line.
const COPY_LISTS: [&str; 5] = ["held", "held_on_order", "free", "elsewhere", "on_order"];

/// One line from its `get_cube` entry and the cards of the printings it names. With a set, a copy
/// of another set's printing fills nothing: it is left out, or, held, listed as `off_set`. The
/// exception is the line's own preferred printing, which always fills it: a list builds each line
/// at the set's printing, so a line preferring another is one the owner chose by hand.
fn line_of(l: &Value, cards: &BTreeMap<String, Value>, set: Option<&str>) -> Line {
    let preferred = l["printing_id"].as_str();
    let counts = |c: &Value| -> bool {
        let p = c["printing_id"].as_str();
        set.is_none_or(|s| {
            (p.is_some() && p == preferred)
                || p.and_then(|p| cards.get(p))
                    .and_then(|card| card["set_code"].as_str())
                    .is_some_and(|code| code.eq_ignore_ascii_case(s))
        })
    };
    let list = |k: &str, keep: bool| -> Vec<Value> {
        l[k].as_array()
            .into_iter()
            .flatten()
            .filter(|c| counts(c) == keep)
            .cloned()
            .collect()
    };
    let printing_id = l["printing_id"]
        .as_str()
        .map(String::from)
        .or_else(|| {
            COPY_LISTS.iter().find_map(|k| {
                list(k, true)
                    .first()
                    .and_then(|c| c["printing_id"].as_str().map(String::from))
            })
        })
        .unwrap_or_default();
    let card = cards.get(&printing_id).cloned().unwrap_or(Value::Null);
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Line {
        name: l["name"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| s(&card["name"])),
        layout: card["layout"].as_str().unwrap_or("normal").to_string(),
        oracle_id: s(&l["oracle_id"]),
        set: s(&card["set_code"]).to_uppercase(),
        number: s(&card["collector_number"]),
        rarity: s(&card["rarity"]),
        printing_id,
        tcg_price: price(&card["tcg_price"]),
        ck_price: price(&card["ck_price"]),
        need: l["qty"].as_u64().unwrap_or(0) as u32,
        held: copies(&Value::from(
            [list("held", true), list("held_on_order", true)].concat(),
        )),
        held_ordered: list("held_on_order", true).len() as u32,
        free: copies(&Value::from(list("free", true))),
        on_order: copies(&Value::from(list("on_order", true))),
        elsewhere: list("elsewhere", true).iter().map(holder).collect(),
        off_set: copies(&Value::from(
            [list("held", false), list("held_on_order", false)].concat(),
        )),
    }
}

/// Have the cube give back every copy it holds that does not count (`off_set`) and take every
/// free copy it is short of. Returns how many copies it gave back and how many it took.
pub fn reserve(m: &mut Mcp, cube_id: i64, lines: &[Line]) -> Result<(u32, u32), String> {
    let back: Vec<i64> = lines
        .iter()
        .flat_map(|l| l.off_set.iter().map(|c| c.copy_id))
        .collect();
    if !back.is_empty() {
        m.call(
            "release_cube_copies",
            json!({"id": cube_id, "copy_ids": back}),
        )?;
    }
    let ids: Vec<i64> = lines
        .iter()
        .flat_map(|l| l.to_take().into_iter().map(|c| c.copy_id))
        .collect();
    if !ids.is_empty() {
        m.call("hold_cube_copies", json!({"id": cube_id, "copy_ids": ids}))?;
    }
    Ok((back.len() as u32, ids.len() as u32))
}

/// Lines to buy, as "qty name" rows.
pub fn buy_rows(lines: &[Line]) -> Vec<(&Line, u32)> {
    lines
        .iter()
        .filter(|l| l.buy() > 0)
        .map(|l| (l, l.buy()))
        .collect()
}

/// TCGplayer Mass Entry text: `2 Abbey Griffin [ISD]`, front face for transforming cards.
pub fn tcgplayer_text(lines: &[Line]) -> String {
    buy_rows(lines)
        .iter()
        .map(|(l, q)| format!("{q} {} [{}]\n", l.store_name(), l.set))
        .collect()
}

/// The longest Mass Entry link to make. TCGplayer's CDN (CloudFront) answers a URL whose path
/// and query pass 8,192 bytes with its own "414 ERROR" page: no form and no list (measured
/// 2026-12-03: 8,217 characters with `https://www.tcgplayer.com` loads, one more does not). This
/// leaves room below it.
pub const MAX_URL: usize = 8000;

/// TCGplayer Mass Entry URLs, each at most `max_chars` long, so no one link is too long to open.
pub fn tcgplayer_urls(lines: &[Line], max_chars: usize) -> Vec<String> {
    let items: Vec<String> = buy_rows(lines)
        .iter()
        .map(|(l, q)| format!("{q} {} [{}]", l.store_name(), l.set))
        .collect();
    mass_entry_urls(&items, max_chars)
}

/// Mass Entry links for these lines (`2 Abbey Griffin [ISD]`), each at most `max_chars` long.
pub fn mass_entry_urls(items: &[String], max_chars: usize) -> Vec<String> {
    let base = "https://www.tcgplayer.com/massentry?productline=Magic&c=";
    let mut urls = Vec::new();
    let mut cur = String::new();
    for item in items {
        let item = enc(item);
        if !cur.is_empty() && base.len() + cur.len() + 6 + item.len() > max_chars {
            urls.push(format!("{base}{cur}"));
            cur.clear();
        }
        if !cur.is_empty() {
            cur.push_str("%7C%7C");
        }
        cur.push_str(&item);
    }
    if !cur.is_empty() {
        urls.push(format!("{base}{cur}"));
    }
    urls
}

/// Card Kingdom deck builder text: `2 Abbey Griffin`, front face for transforming cards. The
/// builder matches by name, so the edition is chosen on its results page.
pub fn ck_text(lines: &[Line]) -> String {
    buy_rows(lines)
        .iter()
        .map(|(l, q)| format!("{q} {}\n", l.store_name()))
        .collect()
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(id: i64) -> Copy {
        Copy {
            copy_id: id,
            printing_id: format!("p{id}"),
            finish: "nonfoil".into(),
        }
    }

    fn line(name: &str, layout: &str, need: u32) -> Line {
        Line {
            name: name.into(),
            layout: layout.into(),
            oracle_id: name.into(),
            set: "ISD".into(),
            number: "1".into(),
            rarity: "common".into(),
            printing_id: "p".into(),
            tcg_price: None,
            ck_price: None,
            need,
            held: vec![],
            held_ordered: 0,
            free: vec![],
            on_order: vec![],
            elsewhere: vec![],
            off_set: vec![],
        }
    }

    #[test]
    fn a_store_knows_a_transforming_card_by_its_front_and_a_split_card_by_both_halves() {
        assert_eq!(
            line("Mayor of Avabruck // Howlpack Alpha", "transform", 1).store_name(),
            "Mayor of Avabruck"
        );
        assert_eq!(line("Fire // Ice", "split", 1).store_name(), "Fire // Ice");
        assert_eq!(
            line("Brimstone Volley", "normal", 1).store_name(),
            "Brimstone Volley"
        );
    }

    #[test]
    fn the_cube_takes_free_copies_only_as_far_as_it_is_short_and_buys_the_rest() {
        let mut l = line("Abbey Griffin", "normal", 2);
        l.held = vec![copy(1)];
        l.free = vec![copy(2), copy(3), copy(4)];
        assert_eq!(l.to_take(), [&copy(2)]);
        assert_eq!(l.reservable(), 2);
        assert_eq!(l.buy(), 0);

        let mut over = line("Chapel Geist", "normal", 1);
        over.held = vec![copy(5), copy(6)];
        over.free = vec![copy(7)];
        assert!(over.to_take().is_empty(), "a full line takes nothing");
        assert_eq!((over.reservable(), over.buy()), (1, 0));

        let mut short = line("Doomed Traveler", "normal", 2);
        short.on_order = vec![copy(8)];
        assert_eq!(
            short.to_take(),
            [&copy(8)],
            "the cube takes a copy on order"
        );
        assert_eq!(
            (short.buy(), short.ordered()),
            (1, 1),
            "an ordered copy counts and is not bought twice"
        );

        let mut mixed = line("Moan of the Unhallowed", "normal", 3);
        mixed.held = vec![copy(9), copy(10)];
        mixed.held_ordered = 1;
        mixed.free = vec![copy(11)];
        mixed.on_order = vec![copy(12)];
        assert_eq!(mixed.to_take(), [&copy(11)], "a free copy is taken first");
        assert_eq!(
            (mixed.reservable(), mixed.ordered(), mixed.buy()),
            (3, 1, 0)
        );
        short.elsewhere = vec!["deck Avarice".into(); 3];
        assert_eq!(
            short.buy(),
            1,
            "a copy something else holds is never counted"
        );
    }

    #[test]
    fn double_faced_lines_are_wanted_twice_their_rarity_count_up_to_the_price_cap() {
        let card = |name: &str, layout: &str, rarity: &str, need: u32, price: Option<f64>| {
            let mut l = line(name, layout, need);
            l.rarity = rarity.into();
            l.tcg_price = price;
            l
        };
        let counts = Counts::from_rule(&rule(
            "isd",
            &Counts {
                common: 2,
                uncommon: 2,
                rare: 1,
                mythic: 1,
            },
        ))
        .unwrap();
        let fresh = || {
            vec![
                card("common", "transform", "common", 2, Some(0.1)),
                card("doubled", "modal_dfc", "uncommon", 4, Some(5.0)),
                card("dear", "transform", "mythic", 2, Some(20.0)),
                card("unpriced", "transform", "rare", 1, None),
                card("split", "split", "rare", 1, Some(0.1)),
                card("adventure", "adventure", "common", 2, Some(0.1)),
                card("special", "transform", "special", 3, Some(0.1)),
            ]
        };
        let needs = |ls: &[Line]| ls.iter().map(|l| l.need).collect::<Vec<_>>();

        let mut all = fresh();
        let done = double_dfcs(&mut all, &counts, None);
        assert_eq!(needs(&all), [4, 4, 2, 2, 1, 2, 3]);
        assert!(done.over.is_empty() && done.unpriced.is_empty());
        let changed: Vec<_> = done
            .differ
            .iter()
            .map(|c| (c.name.as_str(), c.saved, c.wanted))
            .collect();
        assert_eq!(
            changed,
            [("common", 2, 4), ("unpriced", 1, 2)],
            "a line already doubled is not doubled again"
        );

        let mut capped = fresh();
        let done = double_dfcs(&mut capped, &counts, Some(5.0));
        assert_eq!(needs(&capped), [4, 4, 1, 1, 1, 2, 3]);
        assert_eq!(done.over, [("dear".to_string(), 20.0)]);
        assert_eq!(done.unpriced, ["unpriced"]);
    }

    #[test]
    fn a_copy_held_elsewhere_names_its_holder() {
        let pack = json!({"holder": {"kind": "deck", "id": 25, "name": "Avarice",
                                     "cube_id": 2, "cube_name": "Monoblack JS Cube"}});
        assert_eq!(
            holder(&pack),
            "deck Avarice (a pack of cube Monoblack JS Cube)"
        );
        let binder = json!({"holder": {"kind": "binder", "id": 1, "name": "Trade"}});
        assert_eq!(holder(&binder), "binder Trade");
    }

    #[test]
    fn mass_entry_links_stay_under_the_limit_and_keep_every_line() {
        let lines: Vec<Line> = (0..400)
            .map(|i| line(&format!("Card's Name Number {i}"), "normal", 2))
            .collect();
        let urls = tcgplayer_urls(&lines, MAX_URL);
        assert!(urls.len() > 1, "400 lines cannot fit in one link");
        assert!(urls.iter().all(|u| u.len() <= MAX_URL));
        let back: usize = urls
            .iter()
            .map(|u| u.split("&c=").nth(1).unwrap().split("%7C%7C").count())
            .sum();
        assert_eq!(back, 400);
        assert!(
            urls[0].contains("2%20Card%27s%20Name%20Number%200%20%5BISD%5D"),
            "an apostrophe is encoded: {}",
            &urls[0][..120]
        );
    }

    #[test]
    fn only_the_sets_own_printing_fills_a_line_and_a_held_reprint_is_set_aside() {
        let cards: BTreeMap<String, Value> = [("own", "isd"), ("re", "fdn")]
            .into_iter()
            .map(|(p, set)| (p.to_string(), json!({"set_code": set, "rarity": "common"})))
            .collect();
        let c = |id: i64, p: &str| json!({"copy_id": id, "printing_id": p, "finish": "nonfoil"});
        let entry = json!({
            "name": "A", "oracle_id": "a", "qty": 2, "printing_id": "own",
            "held": [c(1, "own"), c(2, "re")],
            "held_on_order": [c(5, "own"), c(6, "re")],
            "free": [c(3, "re")],
            "on_order": [c(4, "re")],
            "elsewhere": [],
        });
        let ids = |v: &[Copy]| v.iter().map(|c| c.copy_id).collect::<Vec<_>>();
        let l = line_of(&entry, &cards, Some("isd"));
        assert_eq!(ids(&l.held), [1, 5], "a copy held on order fills the line");
        assert_eq!(ids(&l.off_set), [2, 6]);
        assert!(l.free.is_empty() && l.on_order.is_empty());
        assert_eq!((l.ordered(), l.buy()), (1, 0));
        assert_eq!(l.set, "ISD");

        let mut chosen = entry.clone();
        chosen["printing_id"] = json!("re");
        let c = line_of(&chosen, &cards, Some("isd"));
        assert_eq!(
            (ids(&c.held), ids(&c.free), ids(&c.on_order)),
            (vec![1, 2, 5, 6], vec![3], vec![4]),
            "a line preferring another set's printing is filled by it too"
        );
        assert!(c.off_set.is_empty());
        assert_eq!(c.set, "FDN", "and buys it");

        let mut any = line_of(&entry, &cards, None);
        any.need = 6;
        assert_eq!((ids(&any.held), any.off_set.len()), (vec![1, 2, 5, 6], 0));
        assert_eq!((any.reservable(), any.ordered(), any.buy()), (6, 3, 0));
    }
}
