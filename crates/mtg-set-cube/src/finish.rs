//! Finishing a set: one copy of every printing of one set, reconciled against the deckdumpster
//! collection, and a buy list for the rest.
//!
//! Unlike the set cube, only the set's own printing fills a line: finishing a set is about
//! owning that printing, so an M12 Doom Blade does nothing for Innistrad's. And any copy counts,
//! wherever it sits — a deck, a cube or a binder holds a card the owner still owns. A copy on
//! order counts too, so nothing is bought twice.
//!
//! The base set is the set's main numbering: collector numbers from 1 up to the first printing
//! with a treatment (a promo, a borderless or showcase or extended-art frame, a booster-fun or
//! bundle or buy-a-box stamp, or a collector number with a letter in it). Everything after it is
//! a variant. A set printed all in one treatment runs instead to the first printing that looks
//! different from its card 1: SOA, a Mystical Archive, is 1–65 inverted showcase, then 66–130 in
//! another showcase and 131–193 silver-scroll foils. Measured on deckdumpster's catalog on
//! 2026-12-12, this gives the main set size for
//! ISD 264, M10 249, LEA 295, 2XM 332, KHM 285, M21 277, DMU 286, ONE 271, MKM 286, WOE 276,
//! NEO 302, MH3 303, BLB 281, DSK 301, FDN 291 and TDM 291. Scryfall's `printed_size` would say
//! this outright, but is null for most modern sets.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// Frame effects that mark an alternate-art printing. Others (legendary, snow, full-art basics,
/// the double-faced markers) appear on main-set cards.
const TREATED_FRAMES: [&str; 6] = [
    "showcase",
    "extendedart",
    "inverted",
    "etched",
    "shatteredglass",
    "textured",
];

/// Promo types that mark a printing outside the main set. Others (universesbeyond,
/// startercollection) appear on main-set cards.
const TREATED_PROMOS: [&str; 15] = [
    "boosterfun",
    "silverscroll",
    "bundle",
    "buyabox",
    "boxtopper",
    "promopack",
    "serialized",
    "prerelease",
    "datestamped",
    "stamped",
    "brawldeck",
    "planeswalkerdeck",
    "themepack",
    "release",
    "intropack",
];

/// One printing of the set, from a search row.
#[derive(Clone, Debug, PartialEq)]
pub struct Printing {
    pub printing_id: String,
    pub name: String,
    pub layout: String,
    pub set: String,
    pub number: String,
    pub rarity: String,
    pub type_line: String,
    pub finishes: Vec<String>,
    pub promo: bool,
    pub border: String,
    pub frame_effects: Vec<String>,
    pub promo_types: Vec<String>,
    pub tcg_price: Option<f64>,
}

/// A JSON list, or a string holding one (deckdumpster returns both).
fn list(v: &Value) -> Vec<String> {
    let parsed;
    let v = match v.as_str() {
        Some(s) => {
            parsed = serde_json::from_str(s).unwrap_or(Value::Null);
            &parsed
        }
        None => v,
    };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

fn price(v: &Value) -> Option<f64> {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| v.as_f64())
}

impl Printing {
    pub fn from_row(r: &Value) -> Option<Printing> {
        let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
        Some(Printing {
            printing_id: r["printing_id"].as_str()?.to_string(),
            name: s("name"),
            layout: r["layout"].as_str().unwrap_or("normal").to_string(),
            set: s("set_code").to_uppercase(),
            number: s("collector_number"),
            rarity: s("rarity"),
            type_line: s("type_line"),
            finishes: list(&r["finishes"]),
            promo: r["promo"].as_bool().unwrap_or(false),
            border: s("border_color"),
            frame_effects: list(&r["frame_effects"]),
            promo_types: list(&r["promo_types"]),
            tcg_price: price(&r["tcg_price"]),
        })
    }

    /// The collector number as a number, when it is all digits.
    pub fn numeric(&self) -> Option<u32> {
        if self.number.is_empty() || !self.number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.number.parse().ok()
    }

    /// The treatments this printing carries: promo, borderless, and the frame effects and promo
    /// types that mark an alternate printing. An untreated printing has none.
    pub fn look(&self) -> (bool, bool, Vec<&str>, Vec<&str>) {
        fn pick<'a>(xs: &'a [String], keep: &[&str]) -> Vec<&'a str> {
            let mut v: Vec<&str> = xs
                .iter()
                .map(String::as_str)
                .filter(|x| keep.contains(x))
                .collect();
            v.sort();
            v
        }
        (
            self.promo,
            self.border == "borderless",
            pick(&self.frame_effects, &TREATED_FRAMES),
            pick(&self.promo_types, &TREATED_PROMOS),
        )
    }

    /// Whether this printing carries a treatment that puts it outside an ordinary main set.
    pub fn treated(&self) -> bool {
        self.numeric().is_none() || self.look() != (false, false, vec![], vec![])
    }

    pub fn is_basic(&self) -> bool {
        self.type_line.starts_with("Basic ")
    }

    /// The name stores sell the card under (see `Line::store_name`).
    pub fn store_name(&self) -> &str {
        match self.layout.as_str() {
            "split" | "aftermath" => &self.name,
            _ => self.name.split(" // ").next().unwrap_or(&self.name),
        }
    }

    /// The finish to buy when any will do: non-foil when the printing comes in it.
    pub fn plain_finish(&self) -> &str {
        if self.finishes.is_empty() || self.finishes.iter().any(|f| f == "nonfoil") {
            "nonfoil"
        } else {
            &self.finishes[0]
        }
    }
}

/// The last collector number of the main set: the one before the first printing that looks
/// different from the set's first card, counting from 1. In an ordinary set the first card is
/// untreated, so that is the first treated printing; in a set printed all in one treatment (a
/// Mystical Archive is borderless showcase throughout) it is the first printing in another.
/// `None` when every numbered printing looks alike, so every one is base.
pub fn base_end(printings: &[Printing]) -> Option<u32> {
    let numbered = || {
        printings
            .iter()
            .filter_map(|p| p.numeric().filter(|&n| n >= 1).map(|n| (n, p)))
    };
    let (_, first) = numbered().min_by_key(|&(n, _)| n)?;
    let base = first.look();
    numbered()
        .filter(|(_, p)| p.look() != base)
        .map(|(n, _)| n)
        .min()
        .map(|n| n - 1)
}

/// Which finish of a printing the finished set holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Finish {
    /// One copy in each of these finishes (`nonfoil`, `foil`, `etched`); only a copy in the
    /// finish counts for it. A printing that comes in none of them is wanted in the finish it
    /// does come in.
    Listed(Vec<String>),
    /// One copy in any finish: the default.
    #[default]
    Any,
    /// One copy of each finish the printing comes in.
    Each,
}

const FINISHES: [&str; 3] = ["nonfoil", "foil", "etched"];

impl Finish {
    /// Every `--finish` given, each a finish or a comma-separated list of them. The finishes
    /// listed add up: `foil` and `nonfoil` want one copy of each. `any` and `each` go alone.
    pub fn parse(values: &[String]) -> Result<Finish, String> {
        let words: Vec<&str> = values
            .iter()
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .collect();
        if let Some(bad) = words
            .iter()
            .find(|w| !FINISHES.contains(w) && !["any", "each"].contains(w))
        {
            return Err(format!(
                "--finish takes nonfoil, foil, etched, any or each, not {bad:?}"
            ));
        }
        match words[..] {
            [] => Ok(Finish::default()),
            ["any"] => Ok(Finish::Any),
            ["each"] => Ok(Finish::Each),
            _ if words.iter().any(|w| ["any", "each"].contains(w)) => {
                Err("--finish any and --finish each go alone; list finishes to want several".into())
            }
            _ => Ok(Finish::Listed(
                FINISHES
                    .iter()
                    .filter(|f| words.contains(f))
                    .map(|f| f.to_string())
                    .collect(),
            )),
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Finish::Listed(fs) if fs.len() == 1 => format!("{} only", fs[0]),
            Finish::Listed(fs) => format!("one copy each in {}", fs.join(" and ")),
            Finish::Any => "any finish".into(),
            Finish::Each => "one of each finish".into(),
        }
    }
}

/// Which printings and finishes the set is finished with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    /// Every printing of the set code, alternate arts and promos included, not just the base set.
    pub variants: bool,
    /// The finish wanted: by default any, so a copy in any finish fills a printing.
    pub finish: Finish,
    /// Leave basic lands out.
    pub no_basics: bool,
}

/// One copy the finished set holds: a printing, in one finish or in any.
#[derive(Clone, Debug)]
pub struct Want {
    pub printing: Printing,
    /// `None`: a copy in any finish fills it.
    pub finish: Option<String>,
    pub owned: u32,
    pub ordered: u32,
    /// Outside the base set.
    pub variant: bool,
}

impl Want {
    pub fn have(&self) -> u32 {
        (self.owned + self.ordered).min(1)
    }
    pub fn buy(&self) -> u32 {
        1 - self.have()
    }
    /// The finish bought.
    pub fn buy_finish(&self) -> &str {
        self.finish
            .as_deref()
            .unwrap_or_else(|| self.printing.plain_finish())
    }
    pub fn to_json(&self) -> Value {
        let p = &self.printing;
        json!({"name": p.name, "set": p.set, "number": p.number, "rarity": p.rarity,
               "printing_id": p.printing_id, "finish": self.buy_finish(),
               "wanted_finish": self.finish.as_deref().unwrap_or("any"),
               "need": 1, "owned": self.owned, "ordered": self.ordered, "buy": self.buy(),
               "tcg_price": p.tcg_price, "variant": self.variant})
    }
}

/// Copies owned and on order, by printing and finish, from search rows (each row counts `qty`
/// copies of one printing, finish, condition and status).
pub fn holdings(rows: &[Value]) -> BTreeMap<(String, String), (u32, u32)> {
    let mut out: BTreeMap<(String, String), (u32, u32)> = BTreeMap::new();
    for r in rows {
        let (Some(id), Some(status)) = (r["printing_id"].as_str(), r["status"].as_str()) else {
            continue;
        };
        let qty = r["qty"].as_u64().unwrap_or(0) as u32;
        let finish = r["finish"].as_str().unwrap_or("nonfoil").to_string();
        let e = out.entry((id.to_string(), finish)).or_default();
        match status {
            "owned" => e.0 += qty,
            "ordered" => e.1 += qty,
            _ => {}
        }
    }
    out
}

/// What finishing the set takes: each wanted copy and whether it is owned, on order or to buy,
/// in collector-number order.
pub fn wants(
    printings: &[Printing],
    held: &BTreeMap<(String, String), (u32, u32)>,
    scope: &Scope,
) -> Vec<Want> {
    let end = base_end(printings);
    let in_base = |p: &Printing| {
        p.numeric()
            .is_some_and(|n| n >= 1 && end.is_none_or(|e| n <= e))
    };
    let mut ps: Vec<&Printing> = printings
        .iter()
        .filter(|p| scope.variants || in_base(p))
        .filter(|p| !(scope.no_basics && p.is_basic()))
        .collect();
    ps.sort_by(|a, b| {
        (a.numeric().unwrap_or(u32::MAX), &a.number)
            .cmp(&(b.numeric().unwrap_or(u32::MAX), &b.number))
    });
    ps.dedup_by(|a, b| a.printing_id == b.printing_id);
    let mut out = Vec::new();
    for p in ps {
        let count = |f: Option<&str>| -> (u32, u32) {
            held.iter()
                .filter(|((id, fin), _)| id == &p.printing_id && f.is_none_or(|f| f == fin))
                .fold((0, 0), |a, (_, &(o, d))| (a.0 + o, a.1 + d))
        };
        let finishes: Vec<Option<String>> = match &scope.finish {
            Finish::Each if !p.finishes.is_empty() => {
                p.finishes.iter().cloned().map(Some).collect()
            }
            Finish::Each | Finish::Any => vec![None],
            Finish::Listed(fs) => {
                let made: Vec<Option<String>> = fs
                    .iter()
                    .filter(|f| p.finishes.is_empty() || p.finishes.contains(f))
                    .cloned()
                    .map(Some)
                    .collect();
                if made.is_empty() {
                    vec![Some(p.plain_finish().to_string())]
                } else {
                    made
                }
            }
        };
        for f in finishes {
            let (owned, ordered) = count(f.as_deref());
            out.push(Want {
                printing: p.clone(),
                finish: f,
                owned,
                ordered,
                variant: !in_base(p),
            });
        }
    }
    out
}

/// A Mass Entry line. A name the set prints more than once (basic lands, and every alternate art
/// with `--variants`) carries its collector number, so the store can tell the printings apart.
pub fn mass_entry_line(w: &Want, repeated: &dyn Fn(&str) -> bool) -> String {
    let p = &w.printing;
    let name = p.store_name();
    if repeated(name) {
        format!("{} {name} [{}] {}", w.buy(), p.set, p.number)
    } else {
        format!("{} {name} [{}]", w.buy(), p.set)
    }
}

/// The Mass Entry lines to buy in one finish (Mass Entry picks the finish for the whole list).
pub fn mass_entry_lines(wants: &[Want], finish: &str) -> Vec<String> {
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for w in wants {
        *seen.entry(w.printing.store_name()).or_default() += 1;
    }
    let repeated = |n: &str| seen.get(n).is_some_and(|&c| c > 1);
    wants
        .iter()
        .filter(|w| w.buy() > 0 && w.buy_finish() == finish)
        .map(|w| mass_entry_line(w, &repeated))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(number: &str, name: &str) -> Printing {
        Printing {
            printing_id: format!("{name}-{number}"),
            name: name.into(),
            layout: "normal".into(),
            set: "TST".into(),
            number: number.into(),
            rarity: "common".into(),
            type_line: "Creature".into(),
            finishes: vec!["nonfoil".into(), "foil".into()],
            promo: false,
            border: "black".into(),
            frame_effects: vec![],
            promo_types: vec![],
            tcg_price: Some(0.1),
        }
    }

    fn showcase(number: &str, name: &str) -> Printing {
        Printing {
            frame_effects: vec!["showcase".into()],
            promo_types: vec!["boosterfun".into()],
            ..p(number, name)
        }
    }

    #[test]
    fn the_base_set_ends_before_the_first_treated_printing() {
        let mut set = vec![p("1", "A"), p("2", "B"), p("3", "Plains")];
        assert_eq!(base_end(&set), None, "an untreated set is all base");
        set.push(showcase("4", "A"));
        set.push(p("5", "Bonus sheet card"));
        assert_eq!(base_end(&set), Some(3));

        let mut snowy = p("2", "B");
        snowy.frame_effects = vec!["snow".into(), "legendary".into()];
        let mut ub = p("1", "A");
        ub.promo_types = vec!["universesbeyond".into()];
        assert_eq!(
            base_end(&[ub, snowy]),
            None,
            "main-set markers are no treatment"
        );

        let mut zero = p("0", "The One Ring");
        zero.promo_types = vec!["serialized".into()];
        assert_eq!(
            base_end(&[zero, p("1", "A")]),
            None,
            "number 0 sits before the set"
        );

        let archive = |number: &str, name: &str, frames: &[&str], promos: &[&str]| Printing {
            border: "borderless".into(),
            frame_effects: frames.iter().map(|f| f.to_string()).collect(),
            promo_types: promos.iter().map(|f| f.to_string()).collect(),
            ..p(number, name)
        };
        let set = [
            archive("1", "A", &["inverted", "showcase"], &[]),
            archive("2", "B", &["showcase", "inverted"], &[]),
            archive("3", "A", &["showcase"], &[]),
            archive("5", "A", &["showcase"], &["silverscroll"]),
        ];
        assert_eq!(
            base_end(&set),
            Some(2),
            "a set printed all in one treatment runs to the first printing in another"
        );
        let all = Scope {
            variants: true,
            ..Scope::default()
        };
        let w = wants(&set, &BTreeMap::new(), &all);
        assert_eq!(
            w.iter().map(|w| w.variant).collect::<Vec<_>>(),
            [false, false, true, true]
        );
        assert!(
            p("12a", "A").treated(),
            "a letter in the number is a variant"
        );
    }

    #[test]
    fn only_the_exact_printing_in_the_wanted_finish_counts() {
        let set = vec![p("1", "A"), p("2", "B"), showcase("3", "A")];
        let rows = vec![
            json!({"printing_id": "A-1", "finish": "foil", "status": "owned", "qty": 1}),
            json!({"printing_id": "B-2", "finish": "nonfoil", "status": "ordered", "qty": 2}),
            json!({"printing_id": "A-3", "finish": "nonfoil", "status": "owned", "qty": 1}),
            json!({"printing_id": "A-1", "finish": "nonfoil", "status": "sold", "qty": 4}),
        ];
        let held = holdings(&rows);
        let base = wants(
            &set,
            &held,
            &Scope {
                finish: Finish::Listed(vec!["nonfoil".into()]),
                ..Scope::default()
            },
        );
        assert_eq!(base.len(), 2, "the showcase is no part of the base set");
        assert_eq!(
            (base[0].owned, base[0].buy(), base[0].buy_finish()),
            (0, 1, "nonfoil"),
            "with nonfoil, only a non-foil copy fills the line"
        );
        let any = wants(&set, &held, &Scope::default());
        assert_eq!(
            (any[0].owned, any[0].buy()),
            (1, 0),
            "by default any finish counts, so a foil copy fills it"
        );
        let foil = wants(
            &set,
            &held,
            &Scope {
                finish: Finish::Listed(vec!["foil".into()]),
                ..Scope::default()
            },
        );
        assert_eq!(
            (foil[0].buy(), foil[1].buy(), foil[1].buy_finish()),
            (0, 1, "foil")
        );
        assert_eq!(
            (base[1].ordered, base[1].buy()),
            (2, 0),
            "an ordered copy counts"
        );

        let other = vec![p("1", "A"), p("2", "B"), p("3", "C")];
        let reprint = holdings(&[json!({"printing_id": "C-elsewhere", "finish": "nonfoil",
                                        "status": "owned", "qty": 1})]);
        let w = wants(&other, &reprint, &Scope::default());
        assert_eq!(
            w.iter().map(Want::buy).sum::<u32>(),
            3,
            "another set's printing counts for nothing"
        );
    }

    #[test]
    fn variants_and_finishes_widen_the_set() {
        let set = vec![p("1", "A"), showcase("2", "A")];
        let held = holdings(&[json!({"printing_id": "A-1", "finish": "foil",
                                     "status": "owned", "qty": 1})]);
        let all = wants(
            &set,
            &held,
            &Scope {
                variants: true,
                ..Scope::default()
            },
        );
        assert_eq!(all.len(), 2);
        let each = wants(
            &set,
            &held,
            &Scope {
                variants: true,
                finish: Finish::Each,
                ..Scope::default()
            },
        );
        assert_eq!(each.len(), 4, "two printings in two finishes");
        assert_eq!(
            each.iter().filter(|w| w.buy() > 0).count(),
            3,
            "the foil base copy fills only its own finish"
        );
    }

    #[test]
    fn basics_are_in_unless_left_out_and_repeated_names_carry_their_number() {
        let mut plains = vec![p("1", "Plains"), p("2", "Plains"), p("3", "A")];
        for x in &mut plains[..2] {
            x.type_line = "Basic Land — Plains".into();
        }
        let none = BTreeMap::new();
        let w = wants(&plains, &none, &Scope::default());
        assert_eq!(
            mass_entry_lines(&w, "nonfoil"),
            ["1 Plains [TST] 1", "1 Plains [TST] 2", "1 A [TST]"]
        );
        let w = wants(
            &plains,
            &none,
            &Scope {
                no_basics: true,
                ..Scope::default()
            },
        );
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn a_foil_only_printing_is_bought_in_foil_and_listed_apart() {
        let mut only = showcase("2", "B");
        only.finishes = vec!["foil".into()];
        let w = wants(
            &[p("1", "A"), only],
            &BTreeMap::new(),
            &Scope {
                variants: true,
                ..Scope::default()
            },
        );
        assert_eq!(mass_entry_lines(&w, "nonfoil"), ["1 A [TST]"]);
        assert_eq!(mass_entry_lines(&w, "foil"), ["1 B [TST]"]);
    }

    fn parse(v: &[&str]) -> Result<Finish, String> {
        Finish::parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn finishes_given_add_up_and_any_or_each_go_alone() {
        let both = Finish::Listed(vec!["nonfoil".into(), "foil".into()]);
        assert_eq!(
            parse(&["foil", "nonfoil"]),
            Ok(both.clone()),
            "repeated flags add up"
        );
        assert_eq!(
            parse(&["foil,nonfoil"]),
            Ok(both.clone()),
            "a comma list too"
        );
        assert_eq!(parse(&["foil", "foil,nonfoil"]), Ok(both));
        assert_eq!(parse(&[]), Ok(Finish::default()));
        assert_eq!(parse(&["any"]), Ok(Finish::Any));
        assert!(
            parse(&["any", "foil"]).is_err(),
            "any with a finish is a contradiction"
        );
        assert!(parse(&["shiny"]).is_err());
    }

    #[test]
    fn listing_two_finishes_wants_a_copy_in_each() {
        let mut old = p("2", "B");
        old.finishes = vec!["nonfoil".into()];
        let held = holdings(&[json!({"printing_id": "A-1", "finish": "foil",
                                     "status": "owned", "qty": 1})]);
        let w = wants(
            &[p("1", "A"), old],
            &held,
            &Scope {
                finish: parse(&["foil", "nonfoil"]).unwrap(),
                ..Scope::default()
            },
        );
        let got: Vec<(&str, &str, u32)> = w
            .iter()
            .map(|w| (w.printing.name.as_str(), w.buy_finish(), w.buy()))
            .collect();
        assert_eq!(
            got,
            [("A", "nonfoil", 1), ("A", "foil", 0), ("B", "nonfoil", 1)],
            "a printing gets the listed finishes it comes in, and no copy twice"
        );
    }
}
