//! Checks for the mtg-cube jumpstart cube.

use std::ops::RangeInclusive;

pub mod allocate;
pub mod cube;
pub mod digest;
pub mod fetch;
#[cfg(test)]
mod loopback;
pub mod mcp;
pub mod mcp_client;
pub mod pack;
#[cfg(test)]
mod prod;
#[cfg(test)]
mod recorded;
pub mod site;

/// The spells of a jumpstart pack.
pub const PACK_SPELLS: u64 = 12;
/// The creature spells a pack holds.
pub const CREATURES: RangeInclusive<u64> = 5..=9;
/// The spells at mana value 2 and 3 together; a pack has at least one of each.
pub const TWO_AND_THREE: RangeInclusive<u64> = 4..=10;
/// The least mana value of a pack's expensive spells.
pub const HIGH_MV: f64 = 5.0;
/// The most expensive spells a pack holds.
pub const MAX_HIGH_MV: u64 = 4;

/// What a report line says about the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A broken rule: printed as `FAIL`, and fails the check.
    Fail,
    /// Printed as `note`; does not fail the check.
    Note,
    /// A deck of a cube that breaks no pack rule: printed as `deck <id>: ok`.
    DeckOk,
    /// Two packs that share many cards: printed as `overlap`; does not fail the check.
    Overlap,
}

/// One line of a check's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub rule: &'static str,
    pub message: String,
    pub kind: Kind,
    /// The deck of a cube the line is about.
    pub deck: Option<i64>,
}

impl Failure {
    pub fn new(kind: Kind, rule: &'static str, message: String) -> Failure {
        Failure {
            rule,
            message,
            kind,
            deck: None,
        }
    }

    fn line(&self) -> String {
        let deck = self.deck.map(|id| format!("deck {id}: "));
        let deck = deck.unwrap_or_default();
        let (rule, message) = (self.rule, &self.message);
        match self.kind {
            Kind::Fail => format!("FAIL {deck}{rule}: {message}"),
            Kind::Note => format!("note {deck}{rule}: {message}"),
            Kind::DeckOk => format!("{deck}ok"),
            Kind::Overlap => format!("overlap {message}"),
        }
    }
}

/// The exit code and text of a check: 0 when nothing fails, 1 when a rule fails, 2 when the
/// input cannot be judged. A passing report that gives no deck its own `ok` starts with `ok`.
pub fn render(result: Result<Vec<Failure>, String>) -> (i32, String) {
    let failures = match result {
        Err(e) => return (2, e),
        Ok(failures) => failures,
    };
    let failed = failures.iter().any(|f| f.kind == Kind::Fail);
    let by_deck = failures.iter().any(|f| f.kind == Kind::DeckOk);
    let ok = (!failed && !by_deck).then(|| "ok".to_string());
    let lines = failures.iter().map(Failure::line);
    let text: Vec<String> = ok.into_iter().chain(lines).collect();
    (i32::from(failed), text.join("\n"))
}

#[cfg(test)]
mod tests {
    use crate::digest::DIGEST_CARD_FIELDS;

    #[test]
    fn the_skill_lists_exactly_the_digest_card_fields() {
        let skill = include_str!("../../../skills/mtg-jumpstart-cube/SKILL.md");
        let line = skill
            .lines()
            .find(|l| l.starts_with("Card fields the checker reads"))
            .expect("SKILL.md lacks the card-field line");
        let listed: Vec<&str> = line
            .split('`')
            .skip(1)
            .step_by(2)
            .filter_map(|t| t.strip_prefix('/'))
            .collect();
        assert_eq!(listed, DIGEST_CARD_FIELDS.to_vec());
    }
}
