//! The rules one jumpstart pack must meet, judged over a `get_deck` result. Every count is in
//! copies (`qty`).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::digest::{DIGEST_CARD_FIELDS, count, verify_digest};
use crate::{CREATURES, Failure, HIGH_MV, Kind, MAX_HIGH_MV, PACK_SPELLS, TWO_AND_THREE};

/// The lands of a jumpstart pack.
const PACK_LANDS: u64 = 8;

/// Each colour's letter and the basic land type that produces it.
pub(crate) const COLOURS: [(char, &str); 5] = [
    ('W', "Plains"),
    ('U', "Island"),
    ('B', "Swamp"),
    ('R', "Mountain"),
    ('G', "Forest"),
];

/// The digest-covered card fields the rules read.
#[derive(Deserialize)]
struct Card {
    name: String,
    type_line: String,
    mana_cost: Option<String>,
    cmc: f64,
    /// Served as a string of JSON, `["B"]`; null when empty, as the server stores an empty list.
    color_identity: Option<String>,
    min_rarity: String,
}

/// Whether a card of this type line is a basic land.
pub(crate) fn is_basic(type_line: &str) -> bool {
    type_line.contains("Basic")
}

/// Whether the rules count a card of this `min_rarity` as rare or mythic.
pub(crate) fn is_high_rarity(min_rarity: &str) -> bool {
    matches!(min_rarity, "rare" | "mythic")
}

/// The colours of a `color_identity` as served: a string of JSON, `["B"]`, or nothing.
pub(crate) fn identity(served: Option<&str>) -> Result<Vec<char>, String> {
    let letters: Vec<String> = match served {
        None => Vec::new(),
        Some(served) => serde_json::from_str(served).map_err(|e| e.to_string())?,
    };
    letters
        .iter()
        .map(|s| {
            COLOURS
                .iter()
                .map(|(c, _)| *c)
                .find(|c| s.chars().eq(std::iter::once(*c)))
                .ok_or_else(|| format!("unknown colour '{s}'"))
        })
        .collect()
}

/// The type line of a card's front face, which alone decides what the card is: in `pack`'s
/// rules and in `allocate`'s picks.
pub(crate) fn front_face(type_line: &str) -> &str {
    type_line.split(" // ").next().unwrap_or(type_line)
}

pub(crate) fn is_land_type(type_line: &str) -> bool {
    front_face(type_line).contains("Land")
}

pub(crate) fn is_creature_type(type_line: &str) -> bool {
    front_face(type_line).contains("Creature")
}

struct Line {
    qty: u64,
    reserved: u64,
    card: Card,
    identity: Vec<char>,
}

impl Line {
    fn is_land(&self) -> bool {
        is_land_type(&self.card.type_line)
    }

    fn is_basic(&self) -> bool {
        is_basic(&self.card.type_line)
    }

    /// The symbols of the mana cost, per face, each as the text between its braces.
    fn faces(&self) -> impl Iterator<Item = Vec<&str>> {
        let cost = self.card.mana_cost.as_deref().unwrap_or("");
        cost.split(" // ").map(|face| {
            face.split('{')
                .filter_map(|s| s.split_once('}').map(|(symbol, _)| symbol))
                .collect()
        })
    }

    /// The coloured pips of the face that has the most.
    fn pips(&self) -> usize {
        let coloured = |s: &&str| COLOURS.iter().any(|(c, _)| names(s, *c));
        self.faces()
            .map(|face| face.into_iter().filter(coloured).count())
            .max()
            .unwrap_or(0)
    }

    /// Whether a pack of colour `pack` may hold this spell: each colour of its identity is
    /// `pack`, or is in the mana cost only in hybrid symbols that also name `pack`.
    fn fits(&self, pack: char) -> bool {
        self.identity.iter().filter(|c| **c != pack).all(|&other| {
            let carrying: Vec<&str> = self.faces().flatten().filter(|s| names(s, other)).collect();
            !carrying.is_empty() && carrying.iter().all(|s| names(s, pack))
        })
    }

    fn produces(&self, colour: char) -> bool {
        self.identity.contains(&colour)
            || COLOURS
                .iter()
                .any(|(c, basic)| *c == colour && self.card.type_line.contains(basic))
    }
}

/// Whether the mana symbol `symbol` (`B`, `B/G`, `2/B`, `B/P`) names `colour`.
fn names(symbol: &str, colour: char) -> bool {
    symbol
        .split('/')
        .any(|part| part.chars().eq(std::iter::once(colour)))
}

struct Pack {
    lines: Vec<Line>,
}

impl Pack {
    /// Reads a document whose digest has been verified.
    fn from_value(doc: &Value) -> Result<Pack, String> {
        let lines = doc["lines"].as_array().ok_or("lines is not a list")?;
        let lines = lines
            .iter()
            .map(|line| parse_line(line, &doc["cards"]))
            .collect::<Result<_, _>>()?;
        Ok(Pack { lines })
    }

    fn spells(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|l| !l.is_land())
    }

    fn lands(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|l| l.is_land())
    }

    /// The one colour in the most spells' identities, or the counts that do not name one.
    fn colour(&self) -> Result<char, String> {
        let counts = COLOURS.map(|(colour, _)| {
            let in_identity = self.spells().filter(|l| l.identity.contains(&colour));
            (colour, copies(in_identity))
        });
        let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(0);
        let mut leaders = counts.iter().filter(|(_, n)| *n == most);
        match (leaders.next(), leaders.next()) {
            (Some(&(colour, _)), None) if most > 0 => Ok(colour),
            _ => {
                let counts = counts.map(|(c, n)| format!("{c} {n}")).join(", ");
                Err(format!("cannot tell the pack's colour ({counts})"))
            }
        }
    }
}

fn parse_line(line: &Value, cards: &Value) -> Result<Line, String> {
    // The digest has already required a printing_id and a qty of every line.
    let id = line["printing_id"]
        .as_str()
        .ok_or("a line has no printing_id")?;
    let qty = count(&line["qty"]).ok_or_else(|| format!("line {id} has no qty"))?;
    let served = cards[id]
        .as_object()
        .ok_or_else(|| format!("no card object for printing {id}"))?;
    // Only what the digest covers reaches the rules.
    let covered: Map<String, Value> = DIGEST_CARD_FIELDS
        .iter()
        .filter_map(|&f| Some((f.to_string(), served.get(f)?.clone())))
        .filter(|(_, v)| !v.is_null())
        .collect();
    let who = covered
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_string();
    let card: Card =
        serde_json::from_value(Value::Object(covered)).map_err(|e| format!("card '{who}': {e}"))?;
    let identity = identity(card.color_identity.as_deref())
        .map_err(|e| format!("card '{who}': color_identity: {e}"))?;
    let line = Line {
        qty,
        reserved: count(&line["reserved"]).unwrap_or(0),
        card,
        identity,
    };
    if !line.is_land() && line.card.mana_cost.is_none() {
        return Err(format!("card '{who}': a spell with no mana_cost"));
    }
    Ok(line)
}

fn copies<'a>(lines: impl Iterator<Item = &'a Line>) -> u64 {
    lines.map(|l| l.qty).sum()
}

/// One line for `rule` naming everything wrong with it, if anything is.
fn broken(rule: &'static str, problems: Vec<String>) -> Option<Failure> {
    (!problems.is_empty()).then(|| Failure::new(Kind::Fail, rule, problems.join("; ")))
}

fn shape(pack: &Pack) -> Option<Failure> {
    let (spells, lands) = (copies(pack.spells()), copies(pack.lands()));
    let total = spells + lands;
    let size = PACK_SPELLS + PACK_LANDS;
    let wrong = (total, spells, lands) != (size, PACK_SPELLS, PACK_LANDS);
    broken(
        "shape",
        wrong
            .then(|| {
                format!(
                    "{total} cards, {spells} spells, {lands} lands \
                     (want {size}, {PACK_SPELLS} and {PACK_LANDS})"
                )
            })
            .into_iter()
            .collect(),
    )
}

fn lands(pack: &Pack, colour: Option<char>) -> Option<Failure> {
    let mut problems = Vec::new();
    if let Some(colour) = colour {
        problems.extend(
            pack.lands()
                .filter(|l| !l.produces(colour))
                .map(|l| format!("{} does not produce {colour}", l.card.name)),
        );
    }
    let nonbasic: Vec<&Line> = pack.lands().filter(|l| !l.is_basic()).collect();
    let n = copies(nonbasic.iter().copied());
    if n > 2 {
        let names: Vec<&str> = nonbasic.iter().map(|l| l.card.name.as_str()).collect();
        problems.push(format!(
            "{n} nonbasic lands, at most 2: {}",
            names.join(", ")
        ));
    }
    broken("lands", problems)
}

fn colour_rule(pack: &Pack, colour: Result<char, String>) -> Option<Failure> {
    let problems = match colour {
        Err(untold) => vec![untold],
        Ok(colour) => pack
            .spells()
            .filter(|l| !l.fits(colour))
            .map(|l| format!("{} is outside {colour}", l.card.name))
            .collect(),
    };
    broken("colour", problems)
}

fn singleton(pack: &Pack) -> Option<Failure> {
    let mut by_name: BTreeMap<&str, u64> = BTreeMap::new();
    for l in pack.lines.iter().filter(|l| !l.is_basic()) {
        *by_name.entry(&l.card.name).or_default() += l.qty;
    }
    let problems = by_name
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(name, n)| format!("{n} copies of {name}"))
        .collect();
    broken("singleton", problems)
}

fn rarity(pack: &Pack) -> Option<Failure> {
    let high: Vec<&Line> = pack
        .lines
        .iter()
        .filter(|l| is_high_rarity(&l.card.min_rarity))
        .collect();
    let total = copies(high.iter().copied());
    let mythics = copies(
        high.iter()
            .copied()
            .filter(|l| l.card.min_rarity == "mythic"),
    );
    if (2..=3).contains(&total) && mythics <= 1 {
        return None;
    }
    let named: Vec<String> = high
        .iter()
        .map(|l| format!("{} x{} ({})", l.card.name, l.qty, l.card.min_rarity))
        .collect();
    let named = if named.is_empty() {
        "none".to_string()
    } else {
        named.join(", ")
    };
    broken(
        "rarity",
        vec![format!(
            "{total} rare or mythic, {mythics} mythic (want 2-3 with at most 1 mythic): {named}"
        )],
    )
}

fn creatures(pack: &Pack) -> Option<Failure> {
    let n = copies(
        pack.spells()
            .filter(|l| is_creature_type(&l.card.type_line)),
    );
    let wrong = !CREATURES.contains(&n);
    broken(
        "creatures",
        wrong
            .then(|| {
                let (least, most) = (CREATURES.start(), CREATURES.end());
                format!("{n} creature spells (want {least}-{most})")
            })
            .into_iter()
            .collect(),
    )
}

fn curve(pack: &Pack) -> Option<Failure> {
    let at = |wanted: fn(f64) -> bool| copies(pack.spells().filter(|l| wanted(l.card.cmc)));
    let zero = at(|mv| mv == 0.0);
    let two = at(|mv| mv == 2.0);
    let three = at(|mv| mv == 3.0);
    let high = at(|mv| mv >= HIGH_MV);
    let mut problems = Vec::new();
    if zero > 0 {
        problems.push(format!("{zero} at MV 0 (want none)"));
    }
    if two == 0 || three == 0 || !TWO_AND_THREE.contains(&(two + three)) {
        let (least, most) = (TWO_AND_THREE.start(), TWO_AND_THREE.end());
        problems.push(format!(
            "{two} at MV 2 and {three} at MV 3 (want each at least 1, {least}-{most} together)"
        ));
    }
    if high > MAX_HIGH_MV {
        problems.push(format!(
            "{high} at MV {HIGH_MV} or more (want at most {MAX_HIGH_MV})"
        ));
    }
    broken("curve", problems)
}

fn pips(pack: &Pack) -> Option<Failure> {
    let heavy: Vec<&Line> = pack.spells().filter(|l| l.pips() >= 3).collect();
    if copies(heavy.iter().copied()) <= 1 && heavy.iter().all(|l| l.pips() < 4) {
        return None;
    }
    let named: Vec<String> = heavy
        .iter()
        .map(|l| format!("{} x{} ({} pips)", l.card.name, l.qty, l.pips()))
        .collect();
    broken(
        "pips",
        vec![format!(
            "want at most one spell with 3 coloured pips and none with 4: {}",
            named.join(", ")
        )],
    )
}

fn reserved(pack: &Pack) -> Option<Failure> {
    let problems = pack
        .lines
        .iter()
        .filter(|l| l.reserved != l.qty)
        .map(|l| format!("{} has {} of {} reserved", l.card.name, l.reserved, l.qty))
        .collect();
    broken("reserved", problems)
}

fn uncommons(pack: &Pack) -> Option<Failure> {
    let n = copies(
        pack.lines
            .iter()
            .filter(|l| l.card.min_rarity == "uncommon"),
    );
    (!(3..=5).contains(&n)).then(|| {
        let message = format!("{n} uncommons, usually 3-5");
        Failure::new(Kind::Note, "uncommons", message)
    })
}

/// The broken rules and notes of one `get_deck` result; an `Err` is a document that cannot be
/// judged.
pub fn check_pack_value(doc: &Value) -> Result<Vec<Failure>, String> {
    verify_digest(doc)?;
    let pack = Pack::from_value(doc)?;
    let colour = pack.colour();
    Ok([
        shape(&pack),
        lands(&pack, colour.as_ref().ok().copied()),
        colour_rule(&pack, colour),
        singleton(&pack),
        rarity(&pack),
        creatures(&pack),
        curve(&pack),
        pips(&pack),
        reserved(&pack),
        uncommons(&pack),
    ]
    .into_iter()
    .flatten()
    .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest::lines_digest;
    use crate::{prod, render};
    use serde_json::json;

    /// The capture most tests edit: "Clerics v4", which meets every rule with no note.
    /// Lines 0-10 and 14 are its twelve spells; 11 and 12 hold five and two Swamps, 13 a
    /// Thriving Moor. It has 8 creatures, 4 spells at MV 2-3, 2 rares and 5 uncommons.
    const BASE: u32 = 35;

    fn base() -> Value {
        prod::deck(BASE)
    }

    fn redigest(doc: &mut Value) {
        doc["lines_digest"] = json!(lines_digest(&doc["lines"], &doc["cards"]).unwrap());
    }

    /// The printing id and card object of `name` as captured deck `deck` serves them.
    fn probe(deck: u32, name: &str) -> (String, Value) {
        let doc = prod::deck(deck);
        let (id, card) = doc["cards"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, card)| card["name"] == name)
            .unwrap_or_else(|| panic!("deck-{deck} has no {name}"));
        (id.clone(), card.clone())
    }

    /// Puts a captured card on line `i`.
    fn swap(doc: &mut Value, i: usize, (id, card): (String, Value)) {
        doc["lines"][i]["printing_id"] = json!(id);
        doc["cards"][id] = card;
        redigest(doc);
    }

    /// The base with a captured card on each of the lines.
    fn swapped<const N: usize>(swaps: [(usize, u32, &str); N]) -> Value {
        let mut doc = base();
        for (i, deck, name) in swaps {
            swap(&mut doc, i, probe(deck, name));
        }
        doc
    }

    /// Sets one field of the card on each of the lines, for what no captured card has.
    fn set_card(doc: &mut Value, lines: impl IntoIterator<Item = usize>, key: &str, value: Value) {
        for i in lines {
            let id = doc["lines"][i]["printing_id"].as_str().unwrap().to_string();
            doc["cards"][id][key] = value.clone();
        }
        redigest(doc);
    }

    fn with_field(lines: impl IntoIterator<Item = usize>, key: &str, value: Value) -> Value {
        let mut doc = base();
        set_card(&mut doc, lines, key, value);
        doc
    }

    fn with_line(i: usize, key: &str, value: u64) -> Value {
        let mut doc = base();
        doc["lines"][i][key] = json!(value);
        redigest(&mut doc);
        doc
    }

    fn text(doc: &Value) -> String {
        render(check_pack_value(doc)).1
    }

    #[track_caller]
    fn passes(rule: &str, doc: &Value) {
        let found = check_pack_value(doc).unwrap();
        assert!(found.iter().all(|f| f.rule != rule), "{}", text(doc));
    }

    /// The text of the one `FAIL <rule>:` line.
    #[track_caller]
    fn fails(rule: &str, doc: &Value) -> String {
        let (code, text) = render(check_pack_value(doc));
        assert_eq!(code, 1, "{text}");
        let prefix = format!("FAIL {rule}: ");
        let found: Vec<&str> = text.lines().filter(|l| l.starts_with(&prefix)).collect();
        assert_eq!(found.len(), 1, "{text}");
        found[0].to_string()
    }

    #[test]
    fn the_unedited_base_is_ok() {
        assert_eq!(render(check_pack_value(&base())), (0, "ok".into()));
    }

    /// Each real deck is judged, none refused as unreadable, and fails only these rules.
    #[test]
    fn every_prod_deck_is_judged() {
        for (id, _) in prod::DECKS {
            let (code, text) = render(check_pack_value(&prod::deck(id)));
            let failed: Vec<&str> = text
                .lines()
                .filter_map(|l| l.strip_prefix("FAIL ")?.split(':').next())
                .collect();
            let wanted: &[&str] = match id {
                26 => &["colour"],
                31 | 38 | 94 | 97 => &["rarity"],
                _ => &[],
            };
            assert_eq!(failed, wanted, "deck-{id}: {text}");
            assert_eq!(code, i32::from(!wanted.is_empty()), "deck-{id}: {text}");
        }
    }

    #[test]
    fn shape_passes() {
        passes("shape", &base());
    }

    #[test]
    fn shape_fails() {
        let line = fails("shape", &with_line(11, "qty", 4));
        assert!(line.contains("19 cards, 12 spells, 7 lands"), "{line}");
    }

    #[test]
    fn lands_passes() {
        // "Grave Robbers v3" has two nonbasic lands: Memorial to Folly and Thriving Moor.
        passes("lands", &prod::deck(38));
    }

    #[test]
    fn lands_fails() {
        let line = fails("lands", &swapped([(12, 38, "Memorial to Folly")]));
        assert!(line.contains("3 nonbasic lands"), "{line}");
        assert!(line.contains("Memorial to Folly, Thriving Moor"), "{line}");
    }

    /// Every captured land makes black, so the off-colour one is an edit.
    #[test]
    fn a_land_makes_the_pack_colour_by_identity_or_basic_land_type() {
        let mut doc = with_field([13], "color_identity", json!("[\"G\"]"));
        let line = fails("lands", &doc);
        assert!(line.contains("Thriving Moor does not produce B"), "{line}");

        set_card(&mut doc, [13], "type_line", json!("Land — Swamp"));
        passes("lands", &doc);
    }

    /// The server serves an empty identity as null, as on this artifact.
    #[test]
    fn colour_passes() {
        let blade = probe(19, "Blade of the Bloodchief");
        assert_eq!(blade.1["color_identity"], Value::Null);
        passes("colour", &swapped([(0, 19, "Blade of the Bloodchief")]));
    }

    #[test]
    fn colour_fails() {
        let line = fails("colour", &swapped([(0, 26, "Unburial Rites")]));
        assert!(line.contains("Unburial Rites is outside B"), "{line}");
    }

    #[test]
    fn a_pack_with_no_leading_colour_fails_colour() {
        let spells = (0..11).chain([14]);
        let mut doc = with_field(spells, "color_identity", Value::Null);
        let line = fails("colour", &doc);
        assert!(
            line.contains("cannot tell the pack's colour (W 0, U 0, B 0, R 0, G 0)"),
            "{line}"
        );

        set_card(&mut doc, [0], "color_identity", json!("[\"B\"]"));
        set_card(&mut doc, [1], "color_identity", json!("[\"G\"]"));
        assert!(fails("colour", &doc).contains("B 1, R 0, G 1"));
    }

    #[test]
    fn hybrid_counts_as_either_colour() {
        let spell = |cost: &str| {
            let mut doc = with_field([0], "color_identity", json!("[\"B\", \"G\"]"));
            set_card(&mut doc, [0], "mana_cost", json!(cost));
            doc
        };
        passes("colour", &spell("{1}{B/G}"));
        fails("colour", &spell("{1}{G}"));
        fails("colour", &spell("{B/G}{G}"));
        // An off colour the cost does not carry, as an activated ability's, is not hybrid.
        fails("colour", &spell("{1}{B}"));
        fails("colour", &spell("{B}{2/G}"));
    }

    #[test]
    fn singleton_passes() {
        // Two lines of Swamps, seven copies.
        passes("singleton", &base());
    }

    #[test]
    fn singleton_fails() {
        let line = fails("singleton", &swapped([(0, BASE, "Priest of Gix")]));
        assert!(line.contains("2 copies of Priest of Gix"), "{line}");

        let line = fails("singleton", &with_line(0, "qty", 2));
        assert!(line.contains("2 copies of Alchemist's Gift"), "{line}");
    }

    #[test]
    fn rarity_passes() {
        passes("rarity", &base());
        passes("rarity", &swapped([(0, 22, "Massacre Wurm")]));
    }

    #[test]
    fn rarity_fails() {
        // Priest of Forgotten Gods, a rare, becomes a common.
        let line = fails("rarity", &swapped([(5, 97, "Disfigure")]));
        assert!(line.contains("1 rare or mythic"), "{line}");
        assert!(
            line.contains("Vito, Thorn of the Dusk Rose x1 (rare)"),
            "{line}"
        );

        let two_mythics = swapped([(0, 22, "Massacre Wurm"), (5, 26, "Grave Titan")]);
        let line = fails("rarity", &two_mythics);
        assert!(line.contains("3 rare or mythic, 2 mythic"), "{line}");
        assert!(line.contains("Grave Titan x1 (mythic)"), "{line}");
    }

    #[test]
    fn rarity_is_read_from_min_rarity_not_the_printing() {
        let (_, confidant) = probe(25, "Dark Confidant");
        assert_eq!(
            (&confidant["rarity"], &confidant["min_rarity"]),
            (&json!("mythic"), &json!("rare"))
        );
        // As a printing it would be a second mythic; by min_rarity it is the second rare.
        let doc = swapped([(0, 22, "Massacre Wurm"), (5, 25, "Dark Confidant")]);
        passes("rarity", &doc);
    }

    #[test]
    fn creatures_passes() {
        passes("creatures", &base());
    }

    #[test]
    fn creatures_fails() {
        let ten = swapped([(0, 24, "Typhoid Rats"), (3, 24, "Black Cat")]);
        assert!(fails("creatures", &ten).contains("10 creature spells"));
    }

    #[test]
    fn only_the_front_face_makes_a_creature() {
        let types = json!("Instant // Creature — Zombie");
        passes("creatures", &with_field([1], "type_line", types.clone()));
        let line = fails("creatures", &with_field([1, 2, 5, 6], "type_line", types));
        assert!(line.contains("4 creature spells"), "{line}");
    }

    #[test]
    fn curve_passes() {
        passes("curve", &base());
    }

    #[test]
    fn curve_fails() {
        // Priest of Forgotten Gods (MV 2) becomes Gravedigger (MV 4).
        let line = fails("curve", &swapped([(5, 29, "Gravedigger")]));
        assert!(line.contains("1 at MV 2 and 2 at MV 3"), "{line}");
    }

    #[test]
    fn curve_allows_nothing_at_zero_and_at_most_four_at_five_or_more() {
        let free = with_field([0], "cmc", json!(0.0));
        assert!(fails("curve", &free).contains("1 at MV 0"));

        // Lines 7 and 8 are already at MV 5.
        passes("curve", &with_field(3..5, "cmc", json!(5.0)));
        let high = with_field([3, 4, 9], "cmc", json!(7.0));
        assert!(fails("curve", &high).contains("5 at MV 5 or more"));
    }

    #[test]
    fn curve_bounds_two_and_three_apart_and_together() {
        // MV 2 holds lines 2 and 5; MV 3 holds 6 and 14.
        let no_two = with_field([2, 5], "cmc", json!(3.0));
        assert!(fails("curve", &no_two).contains("0 at MV 2 and 4 at MV 3"));
        let no_three = with_field([6, 14], "cmc", json!(2.0));
        assert!(fails("curve", &no_three).contains("4 at MV 2 and 0 at MV 3"));

        let mut many = with_field([0, 1, 3, 4, 9, 10], "cmc", json!(3.0));
        passes("curve", &many);
        set_card(&mut many, [7], "cmc", json!(2.0));
        assert!(fails("curve", &many).contains("3 at MV 2 and 8 at MV 3"));
    }

    #[test]
    fn pips_passes() {
        passes("pips", &swapped([(0, 22, "Massacre Wurm")]));
        // The larger face counts, not the sum of both.
        let split = with_field([0], "mana_cost", json!("{B}{B} // {B}{B}"));
        passes("pips", &split);
    }

    #[test]
    fn pips_fails() {
        let doc = swapped([(0, 22, "Massacre Wurm"), (3, 25, "Vilis, Broker of Blood")]);
        let line = fails("pips", &doc);
        assert!(line.contains("Massacre Wurm x1 (3 pips)"), "{line}");
        assert!(
            line.contains("Vilis, Broker of Blood x1 (3 pips)"),
            "{line}"
        );
    }

    #[test]
    fn every_coloured_symbol_is_a_pip_and_four_are_too_many() {
        let mut doc = with_field([0], "mana_cost", json!("{B/G}{2/B}{B/P}"));
        set_card(&mut doc, [3], "mana_cost", json!("{B}{B}{B}"));
        assert!(fails("pips", &doc).contains("Alchemist's Gift x1 (3 pips)"));

        let four = with_field([0], "mana_cost", json!("{B} // {B}{B}{B}{B}"));
        assert!(fails("pips", &four).contains("Alchemist's Gift x1 (4 pips)"));
    }

    #[test]
    fn reserved_passes() {
        passes("reserved", &base());
    }

    #[test]
    fn reserved_fails() {
        let line = fails("reserved", &with_line(11, "reserved", 4));
        assert!(line.contains("Swamp has 4 of 5 reserved"), "{line}");
    }

    #[test]
    fn a_line_without_reserved_has_none_reserved() {
        let mut doc = base();
        doc["lines"][11].as_object_mut().unwrap().remove("reserved");
        redigest(&mut doc);
        assert!(fails("reserved", &doc).contains("Swamp has 0 of 5 reserved"));
    }

    #[test]
    fn a_fourth_rare_fails_rarity() {
        let rares = with_field(0..2, "min_rarity", json!("rare"));
        assert!(fails("rarity", &rares).contains("4 rare or mythic, 0 mythic"));
    }

    #[test]
    fn a_ninth_creature_passes_creatures() {
        passes(
            "creatures",
            &with_field([0], "type_line", json!("Creature")),
        );
    }

    #[test]
    fn a_sixth_uncommon_is_noted() {
        let doc = with_field([0], "min_rarity", json!("uncommon"));
        assert_eq!(
            render(check_pack_value(&doc)),
            (0, "ok\nnote uncommons: 6 uncommons, usually 3-5".into())
        );
    }

    #[test]
    fn uncommons_outside_three_to_five_is_a_note_not_a_fail() {
        let doc = with_field([1, 2, 6], "min_rarity", json!("common"));
        assert_eq!(
            render(check_pack_value(&doc)),
            (0, "ok\nnote uncommons: 2 uncommons, usually 3-5".into())
        );
    }

    #[test]
    fn a_card_without_min_rarity_is_an_input_error() {
        let mut doc = base();
        let (id, mut card) = probe(BASE, "Alchemist's Gift");
        card.as_object_mut().unwrap().remove("min_rarity");
        swap(&mut doc, 0, (id, card));
        let (code, text) = render(check_pack_value(&doc));
        assert_eq!(code, 2, "{text}");
        assert!(
            text.contains("Alchemist's Gift") && text.contains("min_rarity"),
            "{text}"
        );
    }

    #[test]
    fn a_card_the_rules_cannot_read_is_an_input_error() {
        for (key, value) in [
            ("mana_cost", Value::Null),
            ("color_identity", json!("[\"Q\"]")),
        ] {
            let (code, text) = render(check_pack_value(&with_field([0], key, value)));
            assert_eq!(code, 2, "{text}");
            assert!(text.contains(key), "{text}");
        }

        let mut doc = base();
        let (id, _) = probe(BASE, "Alchemist's Gift");
        doc["cards"].as_object_mut().unwrap().remove(&id);
        redigest(&mut doc);
        assert_eq!(
            render(check_pack_value(&doc)),
            (2, format!("no card object for printing {id}"))
        );
    }

    #[test]
    fn an_altered_document_is_refused_before_any_rule() {
        let mut doc = base();
        doc["lines"][11]["qty"] = json!(4);
        assert_eq!(
            render(check_pack_value(&doc)),
            (2, "this is not the saved deck: digest mismatch".into())
        );
    }
}
