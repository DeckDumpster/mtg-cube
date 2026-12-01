//! Checks for the mtg-cube jumpstart cube.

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

/// One line of a check's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub rule: &'static str,
    pub message: String,
    /// A note: printed as `note`, and does not fail the check.
    pub note: bool,
}

/// The exit code and text of a check: 0 when nothing fails, 1 when a rule fails, 2 when the
/// input cannot be judged.
pub fn render(result: Result<Vec<Failure>, String>) -> (i32, String) {
    let failures = match result {
        Err(e) => return (2, e),
        Ok(failures) => failures,
    };
    let failed = failures.iter().any(|f| !f.note);
    let ok = (!failed).then(|| "ok".to_string());
    let lines = failures.iter().map(|f| {
        let kind = if f.note { "note" } else { "FAIL" };
        format!("{kind} {}: {}", f.rule, f.message)
    });
    let text: Vec<String> = ok.into_iter().chain(lines).collect();
    (i32::from(failed), text.join("\n"))
}
