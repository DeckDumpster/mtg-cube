//! A set cube: every card of one set at a fixed count per rarity (by default two of each common
//! and uncommon, one of each rare and mythic, no basics), reconciled against the deckdumpster
//! collection.
//!
//! The cube lives on deckdumpster as one constructed deck, "<Set name> Cube", in a group of the
//! same name. The deck holds the copies the cube already has; the buy list is the rest. A copy
//! counts toward the cube when the cube deck holds it, when it is owned and on no deck, or when
//! it is on order. Copies other decks hold (the jumpstart cube) and copies in binders never count:
//! they are listed, so the owner can choose to move one, but they are never taken. "Free" is
//! deckdumpster's own rule (FREE_COPY_SQL): owned, on no deck, in no binder — search's
//! `is:unassigned status:owned`, which is what set_deck_lines will take.
//!
//! Any printing of a card counts unless `--set-printings-only`: the cube is a play cube, and an
//! M12 Doom Blade plays the same as an ISD one. Any finish counts too.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use mtg_cube_check::mcp_client::McpClient as Mcp;

#[derive(Clone, Debug)]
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
}

/// One copy group as search_cards returns it: a printing, finish, status and deck, with a qty.
#[derive(Clone, Debug)]
pub struct Held {
    pub printing_id: String,
    pub set: String,
    pub number: String,
    pub finish: String,
    pub status: String,
    pub deck: Option<String>,
    pub qty: u32,
}

/// One card of the set and where the cube stands on it.
#[derive(Clone, Debug)]
pub struct Line {
    pub name: String,
    /// Scryfall layout: decides the name a store knows the card by (`store_name`).
    pub layout: String,
    pub oracle_id: String,
    pub set: String,
    pub number: String,
    pub rarity: String,
    pub printing_id: String,
    pub tcg_price: Option<f64>,
    pub ck_price: Option<f64>,
    pub need: u32,
    /// Copies the cube deck already holds.
    pub in_cube: Vec<Held>,
    /// Owned copies on no deck: the cube deck may take these.
    pub free: Vec<Held>,
    /// Copies on order: they count, but cannot be reserved until they are owned.
    pub ordered: u32,
    /// Copies other decks hold, and copies in binders: not free until moved. `deck` labels them,
    /// loosely (a folded search row names one of its decks).
    pub elsewhere: Vec<Held>,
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
    fn sum(v: &[Held]) -> u32 {
        v.iter().map(|h| h.qty).sum()
    }
    /// Copies the cube deck should hold: what it holds plus free copies, up to `need`.
    pub fn reservable(&self) -> u32 {
        (Self::sum(&self.in_cube) + Self::sum(&self.free)).min(self.need)
    }
    pub fn buy(&self) -> u32 {
        self.need.saturating_sub(self.reservable() + self.ordered)
    }
    /// The deck lines that hold `reservable()` copies: copies the deck already holds first.
    pub fn deck_lines(&self) -> Vec<(String, String, u32)> {
        let mut left = self.reservable();
        let mut out: Vec<(String, String, u32)> = Vec::new();
        for h in self.in_cube.iter().chain(self.free.iter()) {
            if left == 0 {
                break;
            }
            let take = h.qty.min(left);
            left -= take;
            match out
                .iter_mut()
                .find(|(p, f, _)| p == &h.printing_id && f == &h.finish)
            {
                Some(l) => l.2 += take,
                None => out.push((h.printing_id.clone(), h.finish.clone(), take)),
            }
        }
        out
    }
    pub fn to_json(&self) -> Value {
        let held = |v: &[Held]| -> Value {
            v.iter()
                .map(|h| {
                    json!({"set": h.set, "number": h.number, "finish": h.finish, "status": h.status,
                                "deck": h.deck, "qty": h.qty})
                })
                .collect()
        };
        json!({"name": self.name, "set": self.set, "number": self.number, "rarity": self.rarity,
               "printing_id": self.printing_id, "oracle_id": self.oracle_id, "need": self.need,
               "reservable": self.reservable(), "ordered": self.ordered, "buy": self.buy(),
               "tcg_price": self.tcg_price, "ck_price": self.ck_price,
               "in_cube": held(&self.in_cube), "free": held(&self.free), "elsewhere": held(&self.elsewhere)})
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

/// Where a copy group stands, as the query that found it says.
#[derive(Clone, Copy, PartialEq)]
enum Bucket {
    InCube,
    Free,
    Ordered,
    Elsewhere,
}

/// Put one search row's copies into its line. The bucket comes from the query, never from the
/// row: search_cards groups a printing's copies into one row, and an unfiltered row's qty counts
/// every copy while its deck_name names one deck at most. A filter (is:unassigned, deck:,
/// status:) applies to each copy before the grouping, so a filtered row's qty is exact.
fn place(lines: &mut BTreeMap<String, Line>, r: &Value, bucket: Bucket, label: Option<String>) {
    let Some(line) = r["oracle_id"].as_str().and_then(|o| lines.get_mut(o)) else {
        return;
    };
    let qty = r["qty"].as_u64().unwrap_or(0) as u32;
    if qty == 0 {
        return;
    }
    let h = Held {
        printing_id: r["printing_id"].as_str().unwrap_or_default().into(),
        set: r["set_code"].as_str().unwrap_or_default().to_uppercase(),
        number: r["collector_number"].as_str().unwrap_or_default().into(),
        finish: r["finish"].as_str().unwrap_or("nonfoil").into(),
        status: r["status"].as_str().unwrap_or_default().into(),
        deck: label,
        qty,
    };
    match bucket {
        Bucket::Ordered => line.ordered += qty,
        Bucket::InCube => line.in_cube.push(h),
        Bucket::Free => line.free.push(h),
        Bucket::Elsewhere => line.elsewhere.push(h),
    }
}

/// The set's cards and the collection's copies of them, in a handful of searches.
/// `progress` hears about each one.
pub fn plan(
    m: &mut Mcp,
    set: &str,
    counts: &Counts,
    cube_deck: &str,
    any_printing: bool,
    mut progress: impl FnMut(&str, usize, usize, &str),
) -> Result<Vec<Line>, String> {
    let set = set.to_lowercase();
    // The set's printings: those in the collection (the default view) and the rest.
    let mut rows = search_all(m, &format!("s:{set}"))?;
    rows.extend(search_all(m, &format!("s:{set} is:unowned"))?);

    let mut lines: BTreeMap<String, Line> = BTreeMap::new();
    for r in &rows {
        let tl = r["type_line"].as_str().unwrap_or_default();
        if tl.starts_with("Basic Land") {
            continue;
        }
        let rarity = r["rarity"].as_str().unwrap_or_default().to_string();
        let need = counts.of(&rarity);
        if need == 0 {
            continue;
        }
        let oracle_id = r["oracle_id"].as_str().unwrap_or_default().to_string();
        let line = lines.entry(oracle_id.clone()).or_insert_with(|| Line {
            name: r["name"].as_str().unwrap_or_default().into(),
            layout: r["layout"].as_str().unwrap_or("normal").into(),
            oracle_id: oracle_id.clone(),
            set: r["set_code"].as_str().unwrap_or_default().to_uppercase(),
            number: r["collector_number"].as_str().unwrap_or_default().into(),
            rarity,
            printing_id: r["printing_id"].as_str().unwrap_or_default().into(),
            tcg_price: None,
            ck_price: None,
            need,
            in_cube: vec![],
            free: vec![],
            ordered: 0,
            elsewhere: vec![],
        });
        // The buy price is the nonfoil one; an unowned row carries no finish and is nonfoil.
        let nonfoil = r["finish"].as_str().is_none_or(|f| f == "nonfoil");
        if nonfoil || line.tcg_price.is_none() {
            line.tcg_price = price(&r["tcg_price"]).or(line.tcg_price);
            line.ck_price = price(&r["ck_price"]).or(line.ck_price);
        }
    }

    // Without --set-printings-only these range over the whole collection and keep the rows
    // whose oracle id is a line of the set: a few thousand rows in a few pages, against one
    // search per card. Each query's filter decides its bucket (see `place`).
    let scope = if any_printing {
        String::new()
    } else {
        format!("s:{set} ")
    };
    let cube = cube_deck.replace('"', "");
    let queries: Vec<(String, Bucket, &str)> = vec![
        (
            format!("{scope}deck=\"{cube}\" status:owned"),
            Bucket::InCube,
            "in the cube deck",
        ),
        // Free as set_deck_lines sees it: owned, on no deck, in no binder.
        (
            format!("{scope}is:unassigned status:owned"),
            Bucket::Free,
            "free",
        ),
        (
            format!("{scope}status:ordered"),
            Bucket::Ordered,
            "on order",
        ),
        (
            format!("{scope}is:decked status:owned deck!=\"{cube}\""),
            Bucket::Elsewhere,
            "in other decks",
        ),
        // In a binder and on no deck: not free until it leaves the binder.
        (
            format!("{scope}is:bindered deck!=* status:owned"),
            Bucket::Elsewhere,
            "in binders",
        ),
    ];
    let n = queries.len();
    for (i, (q, bucket, what)) in queries.into_iter().enumerate() {
        progress("searching", i + 1, n, what);
        for r in search_all(m, &q)? {
            // A folded is:decked row may name any one of the decks its copies are in.
            let label = match bucket {
                Bucket::Elsewhere => Some(
                    r["deck_name"]
                        .as_str()
                        .map(|d| format!("deck {d}"))
                        .or_else(|| r["binder_name"].as_str().map(|b| format!("binder {b}")))
                        .unwrap_or_else(|| what.trim_start_matches("in ").to_string()),
                ),
                _ => None,
            };
            place(&mut lines, &r, bucket, label);
        }
    }

    let mut out: Vec<Line> = lines.into_values().collect();
    out.sort_by_key(|l| {
        let n: u32 = l
            .number
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(u32::MAX);
        (n, l.number.clone())
    });
    Ok(out)
}

/// The group and deck the cube lives in, created if missing. Returns the deck id.
pub fn ensure_cube_deck(
    m: &mut Mcp,
    group: &str,
    deck: &str,
    set_name: &str,
) -> Result<i64, String> {
    let groups = m.call("list_groups", json!({}))?;
    let has_group = groups["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|g| g["name"].as_str() == Some(group));
    if !has_group {
        m.call(
            "create_group",
            json!({"name": group, "format": "cube",
                   "description": format!("Set cube: every {set_name} card, two of each common and uncommon, one of each rare and mythic.")}),
        )?;
    }
    let decks = m.call("list_decks", json!({"group": group}))?;
    if let Some(id) = decks["decks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["name"].as_str() == Some(deck))
        .and_then(|d| d["id"].as_i64())
    {
        return Ok(id);
    }
    let made = m.call(
        "create_deck",
        json!({"name": deck, "deck_group": group, "format": "cube"}),
    )?;
    made["id"]
        .as_i64()
        .or_else(|| made["deck"]["id"].as_i64())
        .ok_or(format!("create_deck: no id in {made}"))
}

/// Point the cube deck at every copy the cube may hold. One call, all or nothing.
pub fn reserve(m: &mut Mcp, deck_id: i64, lines: &[Line]) -> Result<u32, String> {
    let mut deck_lines = Vec::new();
    let mut total = 0;
    for l in lines {
        for (printing_id, finish, qty) in l.deck_lines() {
            total += qty;
            deck_lines.push(json!({"printing_id": printing_id, "finish": finish, "qty": qty}));
        }
    }
    m.call(
        "set_deck_lines",
        json!({"id": deck_id, "lines": deck_lines}),
    )?;
    Ok(total)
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
    let base = "https://www.tcgplayer.com/massentry?productline=Magic&c=";
    let mut urls = Vec::new();
    let mut cur = String::new();
    for (l, q) in buy_rows(lines) {
        let item = enc(&format!("{q} {} [{}]", l.store_name(), l.set));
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

    fn held(printing: &str, qty: u32) -> Held {
        Held {
            printing_id: printing.into(),
            set: "ISD".into(),
            number: "1".into(),
            finish: "nonfoil".into(),
            status: "owned".into(),
            deck: None,
            qty,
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
            in_cube: vec![],
            free: vec![],
            ordered: 0,
            elsewhere: vec![],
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
    fn the_cube_holds_its_own_copies_first_then_free_ones_and_buys_the_rest() {
        let mut l = line("Abbey Griffin", "normal", 2);
        l.free = vec![held("b", 5)];
        l.in_cube = vec![held("a", 1)];
        assert_eq!(l.reservable(), 2);
        assert_eq!(l.buy(), 0);
        assert_eq!(
            l.deck_lines(),
            [
                ("a".into(), "nonfoil".into(), 1),
                ("b".into(), "nonfoil".into(), 1)
            ]
        );

        let mut short = line("Chapel Geist", "normal", 2);
        short.ordered = 1;
        assert_eq!(
            short.buy(),
            1,
            "an ordered copy counts and is not bought twice"
        );
        short.elsewhere = vec![held("c", 3)];
        assert_eq!(short.buy(), 1, "a copy another deck holds is never counted");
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
}
