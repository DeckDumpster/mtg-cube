//! The `lines_digest` of deckdumpster's `get_deck` result, ported from its
//! `mtg_collector/mcp_digest.py`: SHA-256, lowercase hex, over one LF-terminated row per line,
//! rows sorted. A row is TAB-separated: `printing_id`, `qty`, `reserved` (0 when absent), then
//! each of [`DIGEST_CARD_FIELDS`] of the line's card object as compact JSON (`null` when absent;
//! arrays sorted by each element's compact JSON). A value is digested as served: one served as a
//! string of JSON is digested as a string.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The card fields the digest covers, in the server's order.
pub const DIGEST_CARD_FIELDS: [&str; 11] = [
    "name",
    "type_line",
    "mana_cost",
    "cmc",
    "rarity",
    "colors",
    "color_identity",
    "set_code",
    "collector_number",
    "oracle_text",
    "min_rarity",
];

/// The lines of the vector in deckdumpster's `tests/test_mcp_digest.py` .
pub const VECTOR_LINES: &str = r#"[{"printing_id":"p-bolt","qty":4,"reserved":3,"zone":"mainboard"},{"printing_id":"p-fire","qty":1,"reserved":0,"zone":"sideboard"}]"#;
/// The card objects of that vector.
pub const VECTOR_CARDS: &str = r#"{"p-bolt":{"name":"Lightning Bolt","type_line":"Instant","mana_cost":"{R}","cmc":1.0,"rarity":"common","colors":"[\"R\"]","color_identity":"[\"R\"]","set_code":"lea","collector_number":"161","oracle_text":"Lightning Bolt deals 3 damage to any target.","min_rarity":"common","keywords":[],"tcg_price":"1.25","image_uri":"https://img.test/bolt.jpg"},"p-fire":{"name":"Fire // Ice — Æ","type_line":"Instant // Instant","mana_cost":"{1}{R} // {1}{U}","cmc":4.0,"rarity":"uncommon","colors":"[\"U\", \"R\"]","color_identity":null,"set_code":"apc","collector_number":"128","oracle_text":"Fire deals 2 damage — divided.\n//\nTap target permanent.\nDraw a card.","min_rarity":"uncommon"}}"#;
/// The digest of that vector.
pub const VECTOR_DIGEST: &str = "de18f5688969e1cea3e0ac40c8ac9c0c7b4b5cce1f61ace539c3ad18155e2888";

/// A line's `qty` or `reserved`: a non-negative integer, and nothing else.
pub(crate) fn count(value: &Value) -> Option<u64> {
    value.as_u64()
}

fn cell(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let mut items: Vec<String> = items.iter().map(Value::to_string).collect();
            items.sort();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

/// `None` when `lines` is not a list of lines each with a `printing_id` and a `qty`.
pub fn lines_digest(lines: &Value, cards: &Value) -> Option<String> {
    let mut rows = Vec::new();
    for line in lines.as_array()? {
        let id = line["printing_id"].as_str()?;
        let mut row = vec![
            id.to_string(),
            count(&line["qty"])?.to_string(),
            count(&line["reserved"]).unwrap_or(0).to_string(),
        ];
        row.extend(DIGEST_CARD_FIELDS.iter().map(|f| cell(&cards[id][*f])));
        rows.push(row.join("\t"));
    }
    rows.sort();
    let mut hash = Sha256::new();
    for row in rows {
        hash.update(row);
        hash.update("\n");
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Accepts only a `get_deck` result whose lines and card fields are the ones the server digested.
pub fn verify_digest(doc: &Value) -> Result<(), String> {
    let Some(served) = doc.get("lines_digest") else {
        return Err("no lines_digest: not a get_deck result".to_string());
    };
    match lines_digest(&doc["lines"], &doc["cards"]) {
        Some(ours) if served.as_str() == Some(&ours) => Ok(()),
        _ => Err("this is not the saved deck: digest mismatch".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prod;
    use serde_json::json;

    fn vector_doc() -> Value {
        json!({
            "lines": serde_json::from_str::<Value>(VECTOR_LINES).unwrap(),
            "cards": serde_json::from_str::<Value>(VECTOR_CARDS).unwrap(),
            "lines_digest": VECTOR_DIGEST,
        })
    }

    #[test]
    fn the_shared_vector_digests_to_its_pinned_value() {
        let doc = vector_doc();
        assert_eq!(
            lines_digest(&doc["lines"], &doc["cards"]).as_deref(),
            Some(VECTOR_DIGEST)
        );
    }

    #[test]
    fn every_prod_fixture_verifies() {
        for (id, _) in prod::DECKS {
            assert_eq!(verify_digest(&prod::deck(id)), Ok(()), "deck-{id}");
        }
    }

    /// A capture added to the directory and not to the list would go unverified.
    #[test]
    fn every_prod_fixture_file_is_listed() {
        // Relative to the package directory, where cargo runs its tests.
        let mut files: Vec<String> = std::fs::read_dir("tests/fixtures/prod")
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("deck-") && n.ends_with(".json"))
            .collect();
        files.sort();
        let mut listed: Vec<String> = prod::DECKS
            .iter()
            .map(|(id, _)| format!("deck-{id}.json"))
            .collect();
        listed.sort();
        assert_eq!(files, listed);
    }

    #[test]
    fn one_altered_card_field_is_refused() {
        let refused = Err("this is not the saved deck: digest mismatch".to_string());
        let id = prod::deck(35)["lines"][0]["printing_id"]
            .as_str()
            .unwrap()
            .to_string();

        let mut doc = prod::deck(35);
        doc["cards"][&id]["mana_cost"] = json!("{B}{B}");
        assert_eq!(verify_digest(&doc), refused);

        let mut doc = prod::deck(35);
        doc["lines"][0]["qty"] = json!(2);
        assert_eq!(verify_digest(&doc), refused);

        let mut doc = prod::deck(35);
        doc["lines"][0]["zone"] = json!("sideboard");
        doc["cards"][&id]["tcg_price"] = json!("999.99");
        assert_eq!(verify_digest(&doc), Ok(()));
    }

    #[test]
    fn a_document_without_a_digest_is_refused() {
        let mut doc = prod::deck(35);
        doc.as_object_mut().unwrap().remove("lines_digest");
        assert_eq!(
            verify_digest(&doc),
            Err("no lines_digest: not a get_deck result".to_string())
        );
    }

    #[test]
    fn lines_without_a_printing_id_and_a_count_have_no_digest() {
        let cards = vector_doc()["cards"].take();
        for lines in [
            json!(null),
            json!({}),
            json!([{"qty": 1}]),
            json!([{"printing_id": "p-bolt"}]),
            json!([{"printing_id": "p-bolt", "qty": -1}]),
            json!([{"printing_id": "p-bolt", "qty": true}]),
        ] {
            assert_eq!(lines_digest(&lines, &cards), None, "{lines}");
        }
    }

    #[test]
    fn an_array_is_digested_in_one_order() {
        let with = |colors: Value| {
            let mut doc = vector_doc();
            doc["cards"]["p-fire"]["colors"] = colors;
            lines_digest(&doc["lines"], &doc["cards"])
        };
        assert_eq!(with(json!(["R", "U"])), with(json!(["U", "R"])));
    }
}
