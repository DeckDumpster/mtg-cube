//! Checks for the mtg-cube jumpstart cube.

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
pub mod site;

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
