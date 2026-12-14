//! The rules a group of jumpstart packs must meet together. Each deck of the group is one pack.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use crate::digest::{count, verify_digest};
use crate::fetch::{Packs, Printing, Source};
use crate::pack::{check_pack_value, is_basic, is_high_rarity};
use crate::{Failure, Kind};

/// Packs sharing this many nonbasic cards are reported.
const OVERLAP: usize = 3;

/// Which rules a group is checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every pack rule on each pack, then the cube rules.
    Cube,
    /// `cube-copies` alone, for a partial or test group.
    Copies,
}

impl Mode {
    /// The mode the CLI command and the tool's `mode` call `name`.
    pub fn from_name(name: &str) -> Option<Mode> {
        match name {
            "cube" => Some(Mode::Cube),
            "copies" => Some(Mode::Copies),
            _ => None,
        }
    }
}

/// The card fields the cube rules read, apart from the pack rules' own: `copies` must judge a
/// card the pack rules could not. All are covered by `lines_digest` except `oracle_id`, which
/// is taken as served.
#[derive(Deserialize)]
pub struct Card {
    name: String,
    type_line: String,
    set_code: String,
    collector_number: String,
    min_rarity: Option<String>,
    oracle_id: Option<String>,
}

struct Line {
    printing_id: String,
    qty: u64,
    card: Card,
}

/// One deck of the group.
pub struct Pack {
    id: i64,
    name: String,
    lines: Vec<Line>,
}

/// Owned copies by printing id.
pub type Owned = BTreeMap<String, u64>;

impl Pack {
    /// Reads deck `id`'s `get_deck` document, whose digest has been verified.
    fn from_value(id: i64, doc: &Value) -> Result<Pack, String> {
        let name = doc["deck"]["name"].as_str().unwrap_or("(unnamed)");
        let lines = doc["lines"].as_array().ok_or("lines is not a list")?;
        let lines = lines
            .iter()
            .map(|line| {
                let printing = line["printing_id"]
                    .as_str()
                    .ok_or("a line has no printing_id")?;
                let served = &doc["cards"][printing];
                if !served.is_object() {
                    return Err(format!("no card object for printing {printing}"));
                }
                Ok(Line {
                    printing_id: printing.to_string(),
                    qty: count(&line["qty"])
                        .ok_or_else(|| format!("line {printing} has no qty"))?,
                    card: Card::deserialize(served).map_err(|e| format!("card {printing}: {e}"))?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Pack {
            id,
            name: name.to_string(),
            lines,
        })
    }

    /// Refuses a pack with a card `cube` mode could only guess about.
    fn require_identity(&self) -> Result<(), String> {
        for Line {
            printing_id, card, ..
        } in &self.lines
        {
            let missing = [
                ("oracle_id", &card.oracle_id),
                ("min_rarity", &card.min_rarity),
            ]
            .into_iter()
            .find(|(_, value)| value.is_none());
            if let Some((field, _)) = missing {
                let name = &card.name;
                return Err(format!("card '{name}' ({printing_id}) has no {field}"));
            }
        }
        Ok(())
    }

    fn label(&self) -> String {
        format!("deck {} ({})", self.id, self.name)
    }

    /// The oracle ids of the cards that are not basic lands, with their names.
    fn nonbasic(&self) -> BTreeMap<&str, &str> {
        self.lines
            .iter()
            .filter(|l| !is_basic(&l.card.type_line))
            .filter_map(|l| Some((l.card.oracle_id.as_deref()?, l.card.name.as_str())))
            .collect()
    }
}

fn labels(packs: &[&Pack]) -> String {
    let labels: Vec<String> = packs.iter().map(|p| p.label()).collect();
    labels.join(", ")
}

/// Adds `pack` once to the packs that hold something.
fn holds<'a>(packs: &mut Vec<&'a Pack>, pack: &'a Pack) {
    if packs.iter().all(|p| p.id != pack.id) {
        packs.push(pack);
    }
}

/// `cube-copies`: the packs together use no more copies of a printing than are owned. `owned`
/// has a count for every printing in `packs`.
pub fn check_copies(packs: &[Pack], owned: &Owned) -> Vec<Failure> {
    let mut used: BTreeMap<&str, (u64, &Card, Vec<&Pack>)> = BTreeMap::new();
    for pack in packs {
        for line in &pack.lines {
            let (qty, _, in_packs) = used
                .entry(&line.printing_id)
                .or_insert_with(|| (0, &line.card, Vec::new()));
            *qty += line.qty;
            holds(in_packs, pack);
        }
    }
    used.into_iter()
        .filter_map(|(printing, (qty, card, in_packs))| {
            let owned = owned[printing];
            (qty > owned).then(|| {
                let message = format!(
                    "'{}' ({} {}) is used {qty} times across {} but {owned} owned",
                    card.name,
                    card.set_code,
                    card.collector_number,
                    labels(&in_packs)
                );
                Failure::new(Kind::Fail, "cube-copies", message)
            })
        })
        .collect()
}

/// `cube-singleton`: a card whose `min_rarity` is rare or mythic, in any printing, is in at
/// most one pack.
fn singleton(packs: &[Pack]) -> Vec<Failure> {
    let mut seen: BTreeMap<&str, (&str, Vec<&Pack>)> = BTreeMap::new();
    for pack in packs {
        for Line { card, .. } in &pack.lines {
            let high = card.min_rarity.as_deref().is_some_and(is_high_rarity);
            if let Some(oracle) = card.oracle_id.as_deref().filter(|_| high) {
                let (_, in_packs) = seen
                    .entry(oracle)
                    .or_insert_with(|| (&card.name, Vec::new()));
                holds(in_packs, pack);
            }
        }
    }
    seen.into_values()
        .filter(|(_, in_packs)| in_packs.len() > 1)
        .map(|(name, in_packs)| {
            let message = format!(
                "'{name}' is in {} packs ({}); rares and mythics are singleton",
                in_packs.len(),
                labels(&in_packs)
            );
            Failure::new(Kind::Fail, "cube-singleton", message)
        })
        .collect()
}

/// `cube-overlap`: each pair of packs sharing [`OVERLAP`] or more nonbasic cards, those that
/// share the most first. A report, never a failure.
fn overlap(packs: &[Pack]) -> Vec<Failure> {
    let mut by_id: Vec<(&Pack, BTreeMap<&str, &str>)> =
        packs.iter().map(|p| (p, p.nonbasic())).collect();
    by_id.sort_by_key(|(pack, _)| pack.id);
    let mut pairs = Vec::new();
    for (n, (a, in_a)) in by_id.iter().enumerate() {
        for (b, in_b) in &by_id[n + 1..] {
            let in_b: BTreeSet<&str> = in_b.keys().copied().collect();
            let mut shared: Vec<&str> = in_a
                .iter()
                .filter(|(oracle, _)| in_b.contains(*oracle))
                .map(|(_, name)| *name)
                .collect();
            if shared.len() >= OVERLAP {
                shared.sort();
                pairs.push((shared, a, b));
            }
        }
    }
    // A stable sort: pairs that share as many stay in deck id order.
    pairs.sort_by_key(|(shared, ..)| std::cmp::Reverse(shared.len()));
    pairs
        .into_iter()
        .map(|(shared, a, b)| {
            // A card name may hold a comma, so the names are separated by semicolons.
            let message = format!(
                "{} + {}: {} shared: {}",
                a.label(),
                b.label(),
                shared.len(),
                shared.join("; ")
            );
            Failure::new(Kind::Overlap, "cube-overlap", message)
        })
        .collect()
}

/// The three cube rules. Every card of `packs` has an `oracle_id` and a `min_rarity`, and
/// `owned` has a count for every printing.
pub fn check_cube(packs: &[Pack], owned: &Owned) -> Vec<Failure> {
    let mut found = check_copies(packs, owned);
    found.extend(singleton(packs));
    found.extend(overlap(packs));
    found
}

/// A pack's own rules as lines of the cube report: its `ok` when none fails, then its failures
/// and notes.
fn pack_lines(id: i64, doc: &Value) -> Result<Vec<Failure>, String> {
    let mut found = check_pack_value(doc)?;
    if found.iter().all(|f| f.kind != Kind::Fail) {
        found.insert(0, Failure::new(Kind::DeckOk, "pack", String::new()));
    }
    for f in &mut found {
        f.deck = Some(id);
    }
    Ok(found)
}

/// The owned copies of every printing in `packs`, each looked up once.
fn owned_counts(src: &dyn Source, packs: &[Pack]) -> Result<Owned, String> {
    let mut owned = Owned::new();
    for line in packs.iter().flat_map(|p| &p.lines) {
        if owned.contains_key(&line.printing_id) {
            continue;
        }
        let card = &line.card;
        let printing = Printing {
            id: &line.printing_id,
            set_code: &card.set_code,
            collector_number: &card.collector_number,
        };
        let count = src.owned(&printing).map_err(|e| {
            format!(
                "cannot read the owned count of '{}' ({} {}): {e}",
                card.name, card.set_code, card.collector_number
            )
        })?;
        owned.insert(line.printing_id.clone(), count);
    }
    Ok(owned)
}

/// The whole report; an `Err` is a group or cube that cannot be judged.
fn judge(src: &dyn Source, mode: Mode, packs: &Packs) -> Result<Vec<Failure>, String> {
    let ids = packs.list(src)?;
    if ids.is_empty() {
        return Err(format!("{packs} has no decks"));
    }
    let mut packs = Vec::new();
    let mut report = Vec::new();
    for id in ids {
        let doc = src.deck(id)?;
        let named = |e| format!("deck {id}: {e}");
        verify_digest(&doc).map_err(named)?;
        let pack = Pack::from_value(id, &doc).map_err(named)?;
        if mode == Mode::Cube {
            pack.require_identity().map_err(named)?;
            report.extend(pack_lines(id, &doc).map_err(named)?);
        }
        packs.push(pack);
    }
    let owned = owned_counts(src, &packs)?;
    report.extend(match mode {
        Mode::Cube => check_cube(&packs, &owned),
        Mode::Copies => check_copies(&packs, &owned),
    });
    Ok(report)
}

/// Fetches every deck of a group, or every pack of a cube, and checks them together: the exit
/// code and text. Packs any part of which cannot be fetched or judged are refused whole.
pub fn check_group(src: &dyn Source, mode: Mode, packs: &Packs) -> (i32, String) {
    crate::render(judge(src, mode, packs))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use crate::digest::lines_digest;
    use crate::fetch::{self, Printing, Source};
    use crate::prod;

    /// The id of the group a [`Fixture`] serves.
    const GROUP: i64 = 3;

    /// A group of edited prod captures, with the owned copies `search_cards` answers with.
    struct Fixture {
        decks: Vec<Value>,
        /// Owned copies by printing id.
        owned: BTreeMap<String, u64>,
        /// What `search_cards` answers instead of the owned rows.
        search: Option<Result<Value, String>>,
        /// The printing of each owned-count lookup.
        looked_up: RefCell<Vec<String>>,
    }

    impl Source for Fixture {
        fn search(&self, q: &str) -> Result<Vec<Value>, String> {
            Err(format!("a cube check searched {q}"))
        }

        fn lookup(&self, ids: &[&str]) -> Result<Vec<Value>, String> {
            Err(format!("a cube check looked up {ids:?}"))
        }

        fn list_group(&self, group: i64) -> Result<Vec<i64>, String> {
            let ids = self.decks.iter().map(|d| d["deck"]["id"].as_i64().unwrap());
            Ok(if group == GROUP {
                ids.collect()
            } else {
                Vec::new()
            })
        }

        fn deck(&self, id: i64) -> Result<Value, String> {
            let found = self.decks.iter().find(|d| d["deck"]["id"] == id);
            found
                .cloned()
                .ok_or_else(|| format!("deck {id}: deck not found"))
        }

        fn owned(&self, printing: &Printing) -> Result<u64, String> {
            self.looked_up.borrow_mut().push(printing.id.to_string());
            fetch::owned_copies(printing, |_| {
                if let Some(search) = &self.search {
                    return search.clone();
                }
                let recorded = include_str!("../tests/fixtures/search/page-2.json");
                let mut page: Value = serde_json::from_str(recorded).unwrap();
                let mut row = page["results"][0].take();
                row["printing_id"] = json!(printing.id);
                row["qty"] = json!(self.owned.get(printing.id).copied().unwrap_or(0));
                page["results"] = json!([row]);
                Ok(page)
            })
        }
    }

    impl Fixture {
        /// The decks, with exactly the copies they use owned.
        fn of(decks: Vec<Value>) -> Fixture {
            let mut owned = BTreeMap::new();
            for line in decks.iter().flat_map(|d| d["lines"].as_array().unwrap()) {
                let id = line["printing_id"].as_str().unwrap().to_string();
                *owned.entry(id).or_default() += line["qty"].as_u64().unwrap();
            }
            Fixture {
                decks,
                owned,
                search: None,
                looked_up: RefCell::default(),
            }
        }
    }

    /// Three captures that each pass `pack` with no note, and share only Swamps at most.
    fn clean() -> Vec<Value> {
        [19, 20, 22].map(prod::deck).to_vec()
    }

    fn redigest(doc: &mut Value) {
        doc["lines_digest"] = json!(lines_digest(&doc["lines"], &doc["cards"]).unwrap());
    }

    fn printing(doc: &Value, line: usize) -> String {
        doc["lines"][line]["printing_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn card(doc: &Value, line: usize) -> &Value {
        &doc["cards"][printing(doc, line)]
    }

    fn set_card(doc: &mut Value, line: usize, key: &str, value: Value) {
        let id = printing(doc, line);
        doc["cards"][id][key] = value;
        redigest(doc);
    }

    /// The lines of nonbasic spells of `min_rarity`.
    fn spells(doc: &Value, min_rarity: &str) -> Vec<usize> {
        (0..doc["lines"].as_array().unwrap().len())
            .filter(|&i| {
                let card = card(doc, i);
                card["min_rarity"] == min_rarity
                    && !card["type_line"].as_str().unwrap().contains("Land")
            })
            .collect()
    }

    /// Makes the card on line `i` of `to` another printing of the card on line `j` of `from`:
    /// the same name and oracle id. What the pack rules read is otherwise `to`'s own.
    fn same_card(decks: &mut [Value], (from, j): (usize, usize), (to, i): (usize, usize)) {
        for key in ["name", "oracle_id"] {
            let value = card(&decks[from], j)[key].clone();
            set_card(&mut decks[to], i, key, value);
        }
    }

    /// Puts the very printing on line `j` of `from` on line `i` of `to`.
    fn same_printing(decks: &mut [Value], (from, j): (usize, usize), (to, i): (usize, usize)) {
        let id = printing(&decks[from], j);
        let card = card(&decks[from], j).clone();
        decks[to]["lines"][i]["printing_id"] = json!(id);
        decks[to]["cards"][id] = card;
        redigest(&mut decks[to]);
    }

    fn name_of(doc: &Value, line: usize) -> String {
        card(doc, line)["name"].as_str().unwrap().to_string()
    }

    /// `deck <id> (<name>)`, as the cube rules name a pack.
    fn named(doc: &Value) -> String {
        let name = doc["deck"]["name"].as_str().unwrap();
        format!("deck {} ({name})", doc["deck"]["id"])
    }

    fn check(mode: &str, src: &Fixture) -> (String, bool) {
        crate::mcp::check_cube(&json!({"mode": mode, "group": GROUP}), src)
    }

    /// The exit code and text, as the CLI's `--group` modes print them.
    fn run(mode: &str, src: &Fixture) -> (i32, String) {
        let (text, is_error) = check(mode, src);
        let mode = super::Mode::from_name(mode).unwrap();
        let (code, cli) = super::check_group(src, mode, &super::Packs::Group(GROUP));
        assert_eq!((&cli, code == 2), (&text, is_error));
        (code, text)
    }

    fn lines_starting<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
        text.lines().filter(|l| l.starts_with(prefix)).collect()
    }

    #[test]
    fn cube_mode_passes_a_clean_group() {
        let src = Fixture::of(clean());
        assert_eq!(
            check("cube", &src),
            ("deck 19: ok\ndeck 20: ok\ndeck 22: ok".to_string(), false)
        );
        assert_eq!(run("cube", &src).0, 0);
    }

    #[test]
    fn each_printing_in_the_group_is_counted_once() {
        let src = Fixture::of(clean());
        check("copies", &src);
        let mut looked_up = src.looked_up.take();
        looked_up.sort();
        assert_eq!(looked_up, src.owned.keys().cloned().collect::<Vec<_>>());
    }

    #[test]
    fn cube_mode_prefixes_pack_failures_by_deck() {
        let mut decks = clean();
        let line = spells(&decks[1], "common")[0];
        decks[1]["lines"][line]["qty"] = json!(2);
        decks[1]["lines"][line]["reserved"] = json!(2);
        redigest(&mut decks[1]);
        let (code, text) = run("cube", &Fixture::of(decks));
        assert_eq!(code, 1, "{text}");
        let shape = "FAIL deck 20: shape: 21 cards, 13 spells, 8 lands (want 20, 12 and 8)";
        assert!(text.lines().any(|l| l == shape), "{text}");
        assert!(lines_starting(&text, "deck 20: ok").is_empty(), "{text}");
        assert_eq!(
            lines_starting(&text, "deck "),
            ["deck 19: ok", "deck 22: ok"],
            "{text}"
        );
    }

    #[test]
    fn a_deck_with_only_a_note_is_ok_and_the_note_names_it() {
        let mut decks = clean();
        decks[0] = prod::deck(15);
        assert_eq!(
            run("cube", &Fixture::of(decks)),
            (
                0,
                "deck 15: ok\nnote deck 15: uncommons: 2 uncommons, usually 3-5\n\
                 deck 20: ok\ndeck 22: ok"
                    .to_string()
            )
        );
    }

    /// Two packs each holding one copy of the first pack's printing.
    fn shared_printing(owned: u64) -> (Fixture, String) {
        let mut decks = clean();
        let (a, b) = (
            spells(&decks[0], "common")[0],
            spells(&decks[1], "common")[0],
        );
        same_printing(&mut decks, (0, a), (1, b));
        let id = printing(&decks[0], a);
        let served = card(&decks[0], a);
        let want = format!(
            "FAIL cube-copies: '{}' ({} {}) is used 2 times across {}, {} but 1 owned",
            name_of(&decks[0], a),
            served["set_code"].as_str().unwrap(),
            served["collector_number"].as_str().unwrap(),
            named(&decks[0]),
            named(&decks[1]),
        );
        let mut src = Fixture::of(decks);
        src.owned.insert(id, owned);
        (src, want)
    }

    #[test]
    fn cube_copies_fails_when_the_group_overuses_a_printing() {
        let (src, want) = shared_printing(1);
        let (code, text) = run("cube", &src);
        assert_eq!(code, 1, "{text}");
        assert_eq!(lines_starting(&text, "FAIL cube-copies"), [want], "{text}");

        let (src, _) = shared_printing(2);
        let (_, text) = run("cube", &src);
        assert!(!text.contains("cube-copies"), "{text}");
    }

    #[test]
    fn cube_copies_sums_two_lines_of_one_printing() {
        let mut decks = vec![prod::deck(19)];
        let line = spells(&decks[0], "common")[0];
        let mut foil = decks[0]["lines"][line].clone();
        foil["finish"] = json!("foil");
        decks[0]["lines"].as_array_mut().unwrap().push(foil);
        redigest(&mut decks[0]);
        let (id, name) = (printing(&decks[0], line), name_of(&decks[0], line));
        let mut src = Fixture::of(decks);
        src.owned.insert(id, 1);
        for mode in ["cube", "copies"] {
            let (code, text) = run(mode, &src);
            assert_eq!(code, 1, "{text}");
            let found = lines_starting(&text, "FAIL cube-copies");
            assert_eq!(found.len(), 1, "{text}");
            assert!(found[0].contains(&format!("'{name}'")), "{text}");
            assert!(found[0].contains("used 2 times"), "{text}");
            assert!(found[0].ends_with("but 1 owned"), "{text}");
        }
    }

    /// One card, as two printings, on a rare line of each of the first two packs, with
    /// `min_rarity` as given and both printings printed rare.
    fn shared_card(min_rarity: &str) -> (Fixture, String) {
        let mut decks = clean();
        let (a, b) = (spells(&decks[0], "rare")[0], spells(&decks[1], "rare")[0]);
        same_card(&mut decks, (0, a), (1, b));
        for (deck, line) in [(0, a), (1, b)] {
            set_card(&mut decks[deck], line, "min_rarity", json!(min_rarity));
            set_card(&mut decks[deck], line, "rarity", json!("rare"));
        }
        assert_ne!(printing(&decks[0], a), printing(&decks[1], b));
        let want = format!(
            "FAIL cube-singleton: '{}' is in 2 packs ({}, {}); rares and mythics are singleton",
            name_of(&decks[0], a),
            named(&decks[0]),
            named(&decks[1]),
        );
        (Fixture::of(decks), want)
    }

    #[test]
    fn cube_singleton_fails_a_rare_in_two_packs() {
        for min_rarity in ["rare", "mythic"] {
            let (src, want) = shared_card(min_rarity);
            let (code, text) = run("cube", &src);
            assert_eq!(code, 1, "{text}");
            let found = lines_starting(&text, "FAIL cube-singleton");
            assert_eq!(found, [want], "{text}");
        }
        let (src, _) = shared_card("uncommon");
        let (_, text) = run("cube", &src);
        assert!(!text.contains("cube-singleton"), "{text}");
    }

    /// Gives pack `to` the first `n` common spells of the first pack, from its own common
    /// line `at` on, and returns their names.
    fn share_commons(decks: &mut [Value], to: usize, at: usize, n: usize) -> Vec<String> {
        let from = spells(&decks[0], "common");
        let into = spells(&decks[to], "common");
        (0..n)
            .map(|k| {
                same_card(decks, (0, from[k]), (to, into[at + k]));
                name_of(&decks[0], from[k])
            })
            .collect()
    }

    #[test]
    fn cube_overlap_reports_pairs_sharing_three_cards() {
        let mut decks = clean();
        let mut shared = share_commons(&mut decks, 1, 0, 3);
        share_commons(&mut decks, 2, 0, 2);
        shared.sort();
        let want = format!(
            "overlap {} + {}: 3 shared: {}",
            named(&decks[0]),
            named(&decks[1]),
            shared.join("; ")
        );
        assert_eq!(
            run("cube", &Fixture::of(decks)),
            (0, format!("deck 19: ok\ndeck 20: ok\ndeck 22: ok\n{want}"))
        );
    }

    #[test]
    fn overlap_lines_are_ordered_by_shared_count_then_deck_ids() {
        let mut decks = clean();
        share_commons(&mut decks, 1, 0, 3);
        share_commons(&mut decks, 2, 0, 4);
        // Listed out of id order: the order is the report's own.
        decks.reverse();
        let (_, text) = run("cube", &Fixture::of(decks));
        let pairs: Vec<&str> = lines_starting(&text, "overlap ")
            .iter()
            .map(|l| l.split(" shared:").next().unwrap())
            .collect();
        assert_eq!(pairs.len(), 3, "{text}");
        let ids = |l: &str| -> Vec<String> {
            l.split("deck ")
                .skip(1)
                .map(|p| p.split(' ').next().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(pairs[0]), ["19", "22"], "{text}");
        assert_eq!(ids(pairs[1]), ["19", "20"], "{text}");
        assert_eq!(ids(pairs[2]), ["20", "22"], "{text}");
    }

    #[test]
    fn cube_overlap_ignores_basic_lands() {
        let mut decks = clean()[..2].to_vec();
        for deck in &decks {
            let swamps: u64 = deck["lines"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|l| l["name"] == "Swamp")
                .map(|l| l["qty"].as_u64().unwrap())
                .sum();
            assert!(swamps >= 6, "{swamps} Swamps");
        }
        share_commons(&mut decks, 1, 0, 2);
        // Counting the Swamps, the two would share three cards.
        assert_eq!(
            run("cube", &Fixture::of(decks)),
            (0, "deck 19: ok\ndeck 20: ok".to_string())
        );
    }

    #[test]
    fn copies_mode_runs_only_cube_copies() {
        let (src, _) = shared_card("rare");
        let mut decks = src.decks;
        // A land short: a `shape` failure.
        let swamp = decks[2]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .position(|l| l["name"] == "Swamp")
            .unwrap();
        let qty = decks[2]["lines"][swamp]["qty"].as_u64().unwrap() - 1;
        decks[2]["lines"][swamp]["qty"] = json!(qty);
        redigest(&mut decks[2]);
        let src = Fixture::of(decks);
        let (_, control) = run("cube", &src);
        assert!(control.contains("FAIL deck 22: shape"), "{control}");
        assert!(control.contains("FAIL cube-singleton"), "{control}");
        assert_eq!(run("copies", &src), (0, "ok".to_string()));

        let (src, want) = shared_printing(1);
        assert_eq!(run("copies", &src), (1, want));
    }

    #[test]
    fn cube_mode_refuses_a_card_without_min_rarity_or_oracle_id() {
        for field in ["min_rarity", "oracle_id"] {
            for absent in [true, false] {
                let mut decks = clean();
                let id = printing(&decks[1], 0);
                let name = name_of(&decks[1], 0);
                let card = decks[1]["cards"][&id].as_object_mut().unwrap();
                if absent {
                    card.remove(field);
                } else {
                    card.insert(field.to_string(), Value::Null);
                }
                redigest(&mut decks[1]);
                let src = Fixture::of(decks);
                let want = format!("deck 20: card '{name}' ({id}) has no {field}");
                assert_eq!(check("cube", &src), (want, true));
                assert_eq!(run("cube", &src).0, 2);
                // `copies` reads neither.
                assert_eq!(run("copies", &src), (0, "ok".to_string()));
            }
        }
    }

    #[test]
    fn cube_mode_refuses_an_empty_group() {
        let src = Fixture::of(Vec::new());
        for mode in ["cube", "copies"] {
            let want = format!("group {GROUP} has no decks");
            assert_eq!(check(mode, &src), (want, true));
            assert_eq!(run(mode, &src).0, 2);
        }
    }

    #[test]
    fn copies_mode_refuses_when_owned_counts_cannot_be_read() {
        let first = printing(&clean()[0], 0);
        let unreadable = |row: Value| Ok(json!({"results": [row], "next_cursor": null}));
        for (search, why) in [
            (
                Err("/mcp: no reply within 5s".to_string()),
                "no reply within 5s",
            ),
            (Ok(json!({"next_cursor": null})), "no list of results"),
            (Ok(json!({"results": []})), "no next_cursor"),
            (unreadable(json!({"qty": 1})), "no printing_id"),
            (unreadable(json!({"printing_id": first})), "no qty"),
            (
                unreadable(json!({"printing_id": first, "qty": "1"})),
                "no qty",
            ),
            (
                Ok(json!({"results": [], "next_cursor": "again"})),
                "repeated next_cursor",
            ),
        ] {
            let mut src = Fixture::of(clean());
            let served = card(&src.decks[0], 0);
            let who = format!(
                "cannot read the owned count of '{}' ({} {}): ",
                name_of(&src.decks[0], 0),
                served["set_code"].as_str().unwrap(),
                served["collector_number"].as_str().unwrap()
            );
            src.search = Some(search);
            for mode in ["copies", "cube"] {
                let (text, is_error) = check(mode, &src);
                assert!(is_error, "{text}");
                assert!(text.starts_with(&who) && text.contains(why), "{text}");
                assert_eq!(run(mode, &src).0, 2);
            }
        }
    }

    #[test]
    fn a_tampered_deck_in_a_group_is_refused() {
        let mut decks = clean();
        let id = printing(&decks[1], 0);
        decks[1]["cards"][id]["mana_cost"] = json!("{B}{B}{B}{B}");
        let src = Fixture::of(decks);
        for mode in ["cube", "copies"] {
            let want = "deck 20: this is not the saved deck: digest mismatch".to_string();
            assert_eq!(check(mode, &src), (want, true));
            assert_eq!(run(mode, &src).0, 2);
        }
    }

    #[test]
    fn cube_and_copies_are_identified_by_group_or_cube_alone() {
        let src = Fixture::of(clean());
        for mode in ["cube", "copies"] {
            let want = format!(
                "{mode} checks a group or cube: identify it by `group` or `cube`, without `deck_ids`"
            );
            for args in [
                json!({"mode": mode}),
                json!({"mode": mode, "deck_ids": [19]}),
                json!({"mode": mode, "deck_ids": [19], "group": GROUP}),
                json!({"mode": mode, "deck_ids": [19], "cube": 7}),
            ] {
                assert_eq!(
                    crate::mcp::check_cube(&args, &src),
                    (want.clone(), true),
                    "{args}"
                );
            }
        }
    }
}
