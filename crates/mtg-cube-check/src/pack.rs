//! The rules one jumpstart pack must meet, judged over a `get_deck` result. Every count is in
//! copies (`qty`).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Failure;
use crate::digest::{DIGEST_CARD_FIELDS, count, verify_digest};

/// Each colour's letter and the basic land type that produces it.
const COLOURS: [(char, &str); 5] = [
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
    /// Served as a string of JSON: `["B"]`.
    color_identity: String,
    min_rarity: String,
}

struct Line {
    qty: u64,
    reserved: u64,
    card: Card,
    identity: Vec<char>,
}

impl Line {
    fn front_type(&self) -> &str {
        let types = &self.card.type_line;
        types.split(" // ").next().unwrap_or(types)
    }

    fn is_land(&self) -> bool {
        self.front_type().contains("Land")
    }

    fn is_basic(&self) -> bool {
        self.card.type_line.contains("Basic")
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
    let identity: Vec<String> = serde_json::from_str(&card.color_identity)
        .map_err(|e| format!("card '{who}': color_identity: {e}"))?;
    let identity = identity
        .iter()
        .map(|s| {
            COLOURS
                .iter()
                .map(|(c, _)| *c)
                .find(|c| s.chars().eq(std::iter::once(*c)))
                .ok_or_else(|| format!("card '{who}': color_identity: unknown colour '{s}'"))
        })
        .collect::<Result<_, _>>()?;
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
    (!problems.is_empty()).then(|| Failure {
        rule,
        message: problems.join("; "),
        note: false,
    })
}

fn shape(pack: &Pack) -> Option<Failure> {
    let (spells, lands) = (copies(pack.spells()), copies(pack.lands()));
    let total = spells + lands;
    let wrong = (total, spells, lands) != (20, 12, 8);
    broken(
        "shape",
        wrong
            .then(|| format!("{total} cards, {spells} spells, {lands} lands (want 20, 12 and 8)"))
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
        .filter(|l| matches!(l.card.min_rarity.as_str(), "rare" | "mythic"))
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
            .filter(|l| l.front_type().contains("Creature")),
    );
    let wrong = !(5..=9).contains(&n);
    broken(
        "creatures",
        wrong
            .then(|| format!("{n} creature spells (want 5-9)"))
            .into_iter()
            .collect(),
    )
}

fn curve(pack: &Pack) -> Option<Failure> {
    let at = |wanted: fn(f64) -> bool| copies(pack.spells().filter(|l| wanted(l.card.cmc)));
    let zero = at(|mv| mv == 0.0);
    let two = at(|mv| mv == 2.0);
    let three = at(|mv| mv == 3.0);
    let high = at(|mv| mv >= 5.0);
    let mut problems = Vec::new();
    if zero > 0 {
        problems.push(format!("{zero} at MV 0 (want none)"));
    }
    if two == 0 || three == 0 || !(4..=10).contains(&(two + three)) {
        problems.push(format!(
            "{two} at MV 2 and {three} at MV 3 (want each at least 1, 4-10 together)"
        ));
    }
    if high > 4 {
        problems.push(format!("{high} at MV 5 or more (want at most 4)"));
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
    (!(3..=5).contains(&n)).then(|| Failure {
        rule: "uncommons",
        message: format!("{n} uncommons, usually 3-5"),
        note: true,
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
    use crate::render;
    use serde_json::json;

    fn card(name: &str, types: &str, cost: &str, mv: u8, identity: &[&str], rarity: &str) -> Value {
        json!({
            "name": name,
            "type_line": types,
            "mana_cost": cost,
            "cmc": f64::from(mv),
            "color_identity": serde_json::to_string(identity).unwrap(),
            "min_rarity": rarity,
        })
    }

    fn redigest(doc: &mut Value) {
        doc["lines_digest"] = json!(lines_digest(&doc["lines"], &doc["cards"]).unwrap());
    }

    /// A made-up black pack that meets every rule. It is not a captured `get_deck` result.
    /// Line `i` holds printing `p<i>`: 0-11 are the spells, 12 the six Swamps, 13-14 the
    /// nonbasic lands.
    fn synthetic_pack() -> Value {
        let creature = "Creature — Zombie";
        let b: &[&str] = &["B"];
        let spells = [
            (creature, "{B}", 1, "mythic"),
            (creature, "{1}{B}", 2, "rare"),
            (creature, "{1}{B}", 2, "uncommon"),
            (creature, "{1}{B}", 2, "uncommon"),
            (creature, "{2}{B}", 3, "uncommon"),
            (creature, "{2}{B}", 3, "uncommon"),
            (creature, "{2}{B}", 3, "common"),
            ("Instant", "{1}{B}", 2, "common"),
            ("Instant", "{3}{B}", 4, "common"),
            ("Sorcery", "{3}{B}", 4, "common"),
            ("Sorcery", "{4}{B}", 5, "common"),
            ("Sorcery", "{3}{B}{B}{B}", 6, "common"),
        ];
        let mut lines = Vec::new();
        let mut cards = Map::new();
        let mut add = |qty: u64, card: Value| {
            let id = format!("p{}", lines.len());
            lines
                .push(json!({"printing_id": id, "qty": qty, "reserved": qty, "zone": "mainboard"}));
            cards.insert(id, card);
        };
        for (i, (types, cost, mv, rarity)) in spells.into_iter().enumerate() {
            add(1, card(&format!("Spell {i}"), types, cost, mv, b, rarity));
        }
        add(6, card("Swamp", "Basic Land — Swamp", "", 0, b, "common"));
        add(1, card("Dim Cave", "Land", "", 0, b, "common"));
        add(1, card("Old Bog", "Land — Swamp", "", 0, &[], "common"));
        let mut doc = json!({"lines": lines, "cards": cards});
        redigest(&mut doc);
        doc
    }

    /// The pack with `probe` as the card on line `i`.
    fn with_card(i: usize, probe: Value) -> Value {
        let mut doc = synthetic_pack();
        doc["cards"][format!("p{i}")] = probe;
        redigest(&mut doc);
        doc
    }

    fn with_line(i: usize, key: &str, value: u64) -> Value {
        let mut doc = synthetic_pack();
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

    fn black(name: &str, types: &str, cost: &str, mv: u8, rarity: &str) -> Value {
        card(name, types, cost, mv, &["B"], rarity)
    }

    #[test]
    fn the_unedited_pack_is_ok() {
        assert_eq!(
            render(check_pack_value(&synthetic_pack())),
            (0, "ok".into())
        );
    }

    #[test]
    fn shape_passes() {
        passes("shape", &synthetic_pack());
    }

    #[test]
    fn shape_fails() {
        let line = fails("shape", &with_line(12, "qty", 5));
        assert!(line.contains("19 cards, 12 spells, 7 lands"), "{line}");
    }

    #[test]
    fn lands_passes() {
        passes("lands", &synthetic_pack());
    }

    #[test]
    fn lands_fails() {
        let green = card("Grove", "Land — Forest", "", 0, &["G"], "common");
        let line = fails("lands", &with_card(13, green));
        assert!(line.contains("Grove does not produce B"), "{line}");

        let line = fails(
            "lands",
            &with_card(12, black("Cave", "Land", "", 0, "common")),
        );
        assert!(line.contains("8 nonbasic lands"), "{line}");
        assert!(line.contains("Cave, Dim Cave, Old Bog"), "{line}");
    }

    #[test]
    fn colour_passes() {
        let artifact = card("Relic", "Artifact", "{2}", 2, &[], "common");
        passes("colour", &with_card(7, artifact));
    }

    #[test]
    fn colour_fails() {
        let white = card("Angel", "Instant", "{1}{W}", 2, &["W"], "common");
        let line = fails("colour", &with_card(7, white));
        assert!(line.contains("Angel is outside B"), "{line}");
    }

    #[test]
    fn a_pack_with_no_leading_colour_fails_colour() {
        let mut doc = synthetic_pack();
        for i in 0..12 {
            doc["cards"][format!("p{i}")]["color_identity"] = json!("[]");
        }
        redigest(&mut doc);
        let line = fails("colour", &doc);
        assert!(
            line.contains("cannot tell the pack's colour (W 0, U 0, B 0, R 0, G 0)"),
            "{line}"
        );

        for i in 0..2 {
            let identity = ["[\"B\"]", "[\"G\"]"][i];
            doc["cards"][format!("p{i}")]["color_identity"] = json!(identity);
        }
        redigest(&mut doc);
        assert!(fails("colour", &doc).contains("B 1, R 0, G 1"));
    }

    #[test]
    fn hybrid_counts_as_either_colour() {
        let spell = |cost| card("Mixed", "Instant", cost, 2, &["B", "G"], "common");
        passes("colour", &with_card(7, spell("{1}{B/G}")));
        fails("colour", &with_card(7, spell("{1}{G}")));
        fails("colour", &with_card(7, spell("{B/G}{G}")));
        // An off colour the cost does not carry, as an activated ability's, is not hybrid.
        fails("colour", &with_card(7, spell("{1}{B}")));
        fails("colour", &with_card(7, spell("{B}{2/G}")));
    }

    #[test]
    fn singleton_passes() {
        passes("singleton", &synthetic_pack());
    }

    #[test]
    fn singleton_fails() {
        let twin = black("Spell 8", "Instant", "{1}{B}", 2, "common");
        let line = fails("singleton", &with_card(7, twin));
        assert!(line.contains("2 copies of Spell 8"), "{line}");
    }

    #[test]
    fn rarity_passes() {
        passes("rarity", &synthetic_pack());
        let third = black("Third", "Instant", "{1}{B}", 2, "rare");
        passes("rarity", &with_card(7, third));
    }

    #[test]
    fn rarity_fails() {
        let second = black("Second", "Instant", "{1}{B}", 2, "mythic");
        let line = fails("rarity", &with_card(7, second));
        assert!(line.contains("Second x1 (mythic)"), "{line}");

        let common = black("Plain", "Creature", "{B}", 1, "common");
        let line = fails("rarity", &with_card(0, common));
        assert!(line.contains("1 rare or mythic"), "{line}");
    }

    #[test]
    fn rarity_is_read_from_min_rarity_not_the_printing() {
        let mut reprint = black("Reprint", "Instant", "{1}{B}", 2, "common");
        reprint["rarity"] = json!("mythic");
        passes("rarity", &with_card(7, reprint));
    }

    #[test]
    fn creatures_passes() {
        passes("creatures", &synthetic_pack());
    }

    #[test]
    fn creatures_fails() {
        // Only the front face makes a creature.
        let mut doc = synthetic_pack();
        for i in 0..3 {
            doc["cards"][format!("p{i}")]["type_line"] = json!("Instant // Creature — Zombie");
        }
        redigest(&mut doc);
        let line = fails("creatures", &doc);
        assert!(line.contains("4 creature spells"), "{line}");
    }

    #[test]
    fn curve_passes() {
        passes("curve", &synthetic_pack());
    }

    #[test]
    fn curve_fails() {
        let free = black("Free", "Instant", "{0}", 0, "common");
        assert!(fails("curve", &with_card(8, free)).contains("1 at MV 0"));

        let mut doc = synthetic_pack();
        for i in 4..7 {
            doc["cards"][format!("p{i}")]["cmc"] = json!(7.0);
        }
        redigest(&mut doc);
        let line = fails("curve", &doc);
        assert!(line.contains("4 at MV 2 and 0 at MV 3"), "{line}");
        assert!(line.contains("5 at MV 5 or more"), "{line}");
    }

    #[test]
    fn pips_passes() {
        let split = black(
            "Split",
            "Instant // Instant",
            "{B}{B} // {B}{B}",
            4,
            "common",
        );
        passes("pips", &with_card(8, split));
    }

    #[test]
    fn pips_fails() {
        let second = black("Greedy", "Instant", "{B/G}{2/B}{B/P}", 4, "common");
        let line = fails("pips", &with_card(8, second));
        assert!(line.contains("Greedy x1 (3 pips)"), "{line}");

        let four = black(
            "Four",
            "Sorcery // Sorcery",
            "{B} // {B}{B}{B}{B}",
            6,
            "common",
        );
        let line = fails("pips", &with_card(11, four));
        assert!(line.contains("Four x1 (4 pips)"), "{line}");
    }

    #[test]
    fn reserved_passes() {
        passes("reserved", &synthetic_pack());
    }

    #[test]
    fn reserved_fails() {
        let line = fails("reserved", &with_line(12, "reserved", 4));
        assert!(line.contains("Swamp has 4 of 6 reserved"), "{line}");
    }

    /// The pack with `key` set to `value` on each of the `cards`.
    fn with_field(cards: impl IntoIterator<Item = usize>, key: &str, value: Value) -> Value {
        let mut doc = synthetic_pack();
        for i in cards {
            doc["cards"][format!("p{i}")][key] = value.clone();
        }
        redigest(&mut doc);
        doc
    }

    #[test]
    fn curve_bounds_two_and_three_apart_and_together() {
        // MV 2 holds spells 1-3 and 7; MV 3 holds 4-6.
        let no_two = with_field([1, 2, 3, 7], "cmc", json!(4.0));
        assert!(fails("curve", &no_two).contains("0 at MV 2 and 3 at MV 3"));

        let mut few = with_field([3, 5, 6, 7], "cmc", json!(4.0));
        assert!(fails("curve", &few).contains("2 at MV 2 and 1 at MV 3"));
        few["cards"]["p3"]["cmc"] = json!(2.0);
        redigest(&mut few);
        passes("curve", &few);

        let mut many = with_field(8..11, "cmc", json!(3.0));
        passes("curve", &many);
        many["cards"]["p0"]["cmc"] = json!(2.0);
        redigest(&mut many);
        assert!(fails("curve", &many).contains("5 at MV 2 and 6 at MV 3"));
    }

    #[test]
    fn a_fourth_rare_fails_rarity() {
        let line = fails("rarity", &with_field(2..4, "min_rarity", json!("rare")));
        assert!(line.contains("4 rare or mythic, 1 mythic"), "{line}");
    }

    #[test]
    fn a_tenth_creature_fails_creatures() {
        let nine = with_field(7..9, "type_line", json!("Creature"));
        passes("creatures", &nine);
        let ten = with_field(7..10, "type_line", json!("Creature"));
        assert!(fails("creatures", &ten).contains("10 creature spells"));
    }

    #[test]
    fn a_sixth_uncommon_is_noted() {
        let doc = with_field(7..9, "min_rarity", json!("uncommon"));
        assert_eq!(
            render(check_pack_value(&doc)),
            (0, "ok\nnote uncommons: 6 uncommons, usually 3-5".into())
        );
    }

    #[test]
    fn a_line_without_reserved_has_none_reserved() {
        let mut doc = synthetic_pack();
        doc["lines"][12].as_object_mut().unwrap().remove("reserved");
        redigest(&mut doc);
        assert!(fails("reserved", &doc).contains("Swamp has 0 of 6 reserved"));
    }

    #[test]
    fn uncommons_outside_three_to_five_is_a_note_not_a_fail() {
        let mut doc = synthetic_pack();
        for i in 2..4 {
            doc["cards"][format!("p{i}")]["min_rarity"] = json!("common");
        }
        redigest(&mut doc);
        assert_eq!(
            render(check_pack_value(&doc)),
            (0, "ok\nnote uncommons: 2 uncommons, usually 3-5".into())
        );
    }

    #[test]
    fn a_card_without_min_rarity_is_an_input_error() {
        let mut card = black("Unranked", "Instant", "{1}{B}", 2, "common");
        card.as_object_mut().unwrap().remove("min_rarity");
        card["rarity"] = json!("common");
        let (code, text) = render(check_pack_value(&with_card(7, card)));
        assert_eq!(code, 2, "{text}");
        assert!(
            text.contains("Unranked") && text.contains("min_rarity"),
            "{text}"
        );
    }

    #[test]
    fn a_card_the_rules_cannot_read_is_an_input_error() {
        let mut no_cost = black("Blank", "Instant", "", 2, "common");
        no_cost["mana_cost"] = Value::Null;
        let mut odd = black("Odd", "Instant", "{B}", 1, "common");
        odd["color_identity"] = json!("[\"Q\"]");
        for (card, wanted) in [(no_cost, "mana_cost"), (odd, "color_identity")] {
            let (code, text) = render(check_pack_value(&with_card(7, card)));
            assert_eq!(code, 2, "{text}");
            assert!(text.contains(wanted), "{text}");
        }
        let (code, text) = render(check_pack_value(&with_card(7, Value::Null)));
        assert_eq!((code, text.as_str()), (2, "no card object for printing p7"));
    }

    #[test]
    fn an_altered_document_is_refused_before_any_rule() {
        let mut doc = synthetic_pack();
        doc["lines"][12]["qty"] = json!(5);
        assert_eq!(
            render(check_pack_value(&doc)),
            (2, "this is not the saved deck: digest mismatch".into())
        );
    }
}
