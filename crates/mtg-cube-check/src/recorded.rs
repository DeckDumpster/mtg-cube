//! A [`Source`] over the recorded replies `allocate` is tested on;
//! `tests/fixtures/allocate/PROVENANCE.md` says how they were recorded. A test edits the parsed
//! copy, never the file.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::fetch::{Printing, Source};
use crate::prod;

/// Alchemist's Gift: an instant of mana value 1, one unassigned copy; deck 35 plays it.
pub const GIFT: &str = "f16c2679-b823-4ad3-abd2-ca380835cdaf";
/// Priest of Gix: a creature with one nonfoil and one foil unassigned copy, in two rows.
pub const GIX: &str = "27987965-9fc3-4629-8477-d48cab8b43d5";
/// Thriving Moor, a land of deck 35.
pub const MOOR: &str = "48760243-5614-46cd-b487-2ec09638921a";

/// The id of the group [`Shelf::group`] lists.
pub const GROUP: i64 = 41;
/// The pool search of a mono-black saved deck, as recorded.
pub const BLACK_POOL: &str = "is:unassigned status:owned -t:land id<=b";
/// A plan pack's query, and what the checker runs for it.
pub const PLAN_QUERY: &str = "id<=b -t:land";
pub const PLAN_SEARCH: &str = "(id<=b -t:land) is:unassigned status:owned";

/// The rows of the recorded mono-black pool.
pub fn pool() -> Vec<Value> {
    let page: Value =
        serde_json::from_str(include_str!("../tests/fixtures/allocate/pool-b.json")).unwrap();
    page["results"].as_array().unwrap().clone()
}

/// The recorded `get_cards` entry of each of deck 35's lands.
pub fn lands() -> BTreeMap<String, Value> {
    let reply: Value =
        serde_json::from_str(include_str!("../tests/fixtures/allocate/lands.json")).unwrap();
    let cards = reply["cards"].as_object().unwrap();
    cards.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The printing id of the pool's card `name`.
pub fn id_of(name: &str) -> String {
    let rows = pool();
    let row = rows.iter().find(|r| r["name"] == name);
    let row = row.unwrap_or_else(|| panic!("the pool has no {name}"));
    row["printing_id"].as_str().unwrap().to_string()
}

/// The rows deckdumpster answers `q` with: `status:owned` keeps owned copies only, and a query
/// with no `status:` term also shows ordered ones (its `search/compiler.py`).
fn answered<'a>(q: &str, rows: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    let shown: &[&str] = if q.contains("status:owned") {
        &["owned"]
    } else {
        assert!(!q.contains("status:"), "unrecorded status term in {q}");
        &["owned", "ordered"]
    };
    rows.filter(|r| shown.iter().any(|s| r["status"] == *s))
        .cloned()
        .collect()
}

pub struct Shelf {
    /// What each query answers.
    pub queries: BTreeMap<String, Vec<Value>>,
    /// The unassigned rows a one-printing count search is answered from.
    pub stock: Vec<Value>,
    /// What `lookup` knows, by printing id.
    pub catalogue: BTreeMap<String, Value>,
    /// The group's decks.
    pub group: Vec<Value>,
    /// Every search and lookup made.
    pub asked: RefCell<Vec<String>>,
}

impl Shelf {
    /// The pool, under both searches that fetch all of it; the catalogue holds deck 35's cards.
    pub fn stocked(rows: Vec<Value>) -> Shelf {
        let mut catalogue = lands();
        for (id, card) in prod::deck(35)["cards"].as_object().unwrap() {
            catalogue.entry(id.clone()).or_insert_with(|| card.clone());
        }
        Shelf {
            queries: [BLACK_POOL, PLAN_SEARCH]
                .map(|q| (q.to_string(), rows.clone()))
                .into(),
            stock: rows,
            catalogue,
            group: Vec::new(),
            asked: RefCell::default(),
        }
    }
}

impl Source for Shelf {
    fn list_group(&self, group: i64) -> Result<Vec<i64>, String> {
        if group != GROUP {
            return Err(format!("not found: deck group {group}"));
        }
        let ids = self.group.iter().map(|d| d["deck"]["id"].as_i64().unwrap());
        Ok(ids.collect())
    }

    fn deck(&self, id: i64) -> Result<Value, String> {
        let found = self.group.iter().find(|d| d["deck"]["id"] == id);
        found
            .cloned()
            .ok_or_else(|| format!("deck {id}: deck not found"))
    }

    fn owned(&self, printing: &Printing) -> Result<u64, String> {
        Err(format!("allocate counted owned copies of {}", printing.id))
    }

    fn search(&self, q: &str) -> Result<Vec<Value>, String> {
        self.asked.borrow_mut().push(q.to_string());
        if let Some(rows) = self.queries.get(q) {
            return Ok(answered(q, rows.iter()));
        }
        let one_printing = q
            .strip_suffix(" is:unassigned status:owned")
            .and_then(|q| q.strip_prefix("s:")?.split_once(" cn:"));
        let (set, number) = one_printing.ok_or_else(|| format!("unrecorded query {q}"))?;
        let of_printing = self
            .stock
            .iter()
            .filter(|r| r["set_code"] == set && r["collector_number"] == number);
        Ok(answered(q, of_printing))
    }

    fn lookup(&self, ids: &[&str]) -> Result<Vec<Value>, String> {
        self.asked
            .borrow_mut()
            .push(format!("lookup {}", ids.join(" ")));
        Ok(ids
            .iter()
            .filter_map(|id| self.catalogue.get(*id).cloned())
            .collect())
    }
}
