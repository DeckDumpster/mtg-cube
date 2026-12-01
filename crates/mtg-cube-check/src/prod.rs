//! The `get_deck` results captured from magic.dumpster.cards on 2026-12-01, each byte for byte
//! as served. A test edits the parsed copy, never the file.

use serde_json::Value;

/// Each capture's deck id and text.
pub const DECKS: [(u32, &str); 18] = [
    (15, include_str!("../tests/fixtures/prod/deck-15.json")),
    (19, include_str!("../tests/fixtures/prod/deck-19.json")),
    (20, include_str!("../tests/fixtures/prod/deck-20.json")),
    (21, include_str!("../tests/fixtures/prod/deck-21.json")),
    (22, include_str!("../tests/fixtures/prod/deck-22.json")),
    (23, include_str!("../tests/fixtures/prod/deck-23.json")),
    (24, include_str!("../tests/fixtures/prod/deck-24.json")),
    (25, include_str!("../tests/fixtures/prod/deck-25.json")),
    (26, include_str!("../tests/fixtures/prod/deck-26.json")),
    (27, include_str!("../tests/fixtures/prod/deck-27.json")),
    (28, include_str!("../tests/fixtures/prod/deck-28.json")),
    (29, include_str!("../tests/fixtures/prod/deck-29.json")),
    (30, include_str!("../tests/fixtures/prod/deck-30.json")),
    (31, include_str!("../tests/fixtures/prod/deck-31.json")),
    (35, include_str!("../tests/fixtures/prod/deck-35.json")),
    (38, include_str!("../tests/fixtures/prod/deck-38.json")),
    (94, include_str!("../tests/fixtures/prod/deck-94.json")),
    (97, include_str!("../tests/fixtures/prod/deck-97.json")),
];

pub fn deck(id: u32) -> Value {
    let (_, text) = DECKS
        .iter()
        .find(|(captured, _)| *captured == id)
        .expect("a captured deck id");
    serde_json::from_str(text).expect("a capture is JSON")
}
