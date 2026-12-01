//! The pack check over decks the checker fetches itself, so no agent copies a deck by hand.
//! [`Source`] is where they come from.

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::digest::verify_digest;
use crate::mcp_client::McpClient;
use crate::pack::check_pack_value;

pub trait Source {
    /// Ids of the decks in `group`, in id order.
    fn list_group(&self, group: &str) -> Result<Vec<i64>, String>;
    /// `get_deck`'s document for deck `id`, its `lines_digest` already verified. An error names
    /// the deck.
    fn deck(&self, id: i64) -> Result<Value, String>;
}

/// The decks of a group; an empty group is an error, never a vacuous `ok`.
pub fn group_decks(src: &dyn Source, group: &str) -> Result<Vec<i64>, String> {
    let ids = src.list_group(group)?;
    if ids.is_empty() {
        return Err(format!("no decks in group '{group}'"));
    }
    Ok(ids)
}

/// deckdumpster over its `/mcp`.
pub struct Site {
    client: RefCell<McpClient>,
}

impl Site {
    pub fn new(base: &str, token: String) -> Site {
        Site {
            client: RefCell::new(McpClient::new(base, token)),
        }
    }

    fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.client.borrow_mut().call(tool, args)
    }
}

impl Source for Site {
    fn list_group(&self, group: &str) -> Result<Vec<i64>, String> {
        let listed = self.call("list_decks", json!({"group": group}))?;
        let mut ids = listed["decks"]
            .as_array()
            .ok_or("list_decks returned no list of decks")?
            .iter()
            .map(|d| {
                d["id"]
                    .as_i64()
                    .ok_or("list_decks returned a deck with no id")
            })
            .collect::<Result<Vec<_>, _>>()?;
        ids.sort();
        Ok(ids)
    }

    fn deck(&self, id: i64) -> Result<Value, String> {
        self.call("get_deck", json!({"id": id}))
            .and_then(|doc| verify_digest(&doc).map(|()| doc))
            .map_err(|e| format!("deck {id}: {e}"))
    }
}

/// The decks a check is asked for.
pub enum Decks {
    Ids(Vec<i64>),
    Group(String),
}

/// `text` with every line naming its deck by `label`.
fn labelled_lines<'a>(label: &str, text: impl Iterator<Item = &'a str>) -> String {
    let lines: Vec<String> = text.map(|l| format!("{label}: {l}")).collect();
    lines.join("\n")
}

/// The pack check of each deck: the exit code, the worst of the decks', and the text. With more
/// than one deck every line names its deck, and a deck that cannot be judged does not hide the
/// others.
pub fn check_packs(src: &dyn Source, decks: Decks) -> (i32, String) {
    let ids = match decks {
        Decks::Ids(ids) if ids.is_empty() => Err("deck_ids is empty".to_string()),
        Decks::Ids(ids) => Ok(ids),
        Decks::Group(group) => group_decks(src, &group),
    };
    let ids = match ids {
        Ok(ids) => ids,
        Err(e) => return (2, e),
    };
    let several = ids.len() > 1;
    let (mut worst, mut lines) = (0, Vec::new());
    for id in ids {
        let (code, text) = match src.deck(id) {
            // The source's error already names the deck on its first line.
            Err(e) => {
                let mut rest = e.lines();
                let first = rest.next().unwrap_or_default();
                let rest = labelled_lines(&format!("deck {id}"), rest);
                let text = [first, &rest].join("\n");
                (2, text.trim_end_matches('\n').to_string())
            }
            Ok(doc) => {
                let (code, text) = crate::render(check_pack_value(&doc));
                if several {
                    let name = doc["deck"]["name"].as_str().unwrap_or("(unnamed)");
                    let label = format!("deck {id} {name}");
                    (code, labelled_lines(&label, text.lines()))
                } else {
                    (code, text)
                }
            }
        };
        worst = worst.max(code);
        lines.push(text);
    }
    (worst, lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::{Behaviour, SESSION, Server, TOKEN};
    use crate::prod;

    /// `check_cube` as Claude Code reaches it, through the stdio server, against the loopback
    /// site: the tool's text and `isError`.
    fn check_cube(server: &Server, args: Value) -> (String, bool) {
        let base = server.base.clone();
        let open = move || -> Result<Box<dyn Source>, String> {
            Ok(Box::new(Site::new(&base, TOKEN.to_string())))
        };
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "check_cube", "arguments": args}});
        let mut out = Vec::new();
        crate::mcp::serve(call.to_string().as_bytes(), &mut out, &open).unwrap();
        let reply: Value = serde_json::from_slice(&out).unwrap();
        let result = &reply["result"];
        (
            result["content"][0]["text"].as_str().unwrap().to_string(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn one_deck(id: i64) -> Value {
        json!({"mode": "pack", "deck_ids": [id]})
    }

    fn of_file(id: u32) -> String {
        crate::render(check_pack_value(&prod::deck(id))).1
    }

    /// Two captures as a group, listed out of id order.
    fn two_decks() -> Behaviour {
        Behaviour {
            group: ("Verified MBJS".to_string(), vec![19, 15]),
            ..Behaviour::with_decks(&[15, 19])
        }
    }

    fn labelled(id: u32) -> Vec<String> {
        let name = prod::deck(id)["deck"]["name"].as_str().unwrap().to_string();
        of_file(id)
            .lines()
            .map(|l| format!("deck {id} {name}: {l}"))
            .collect()
    }

    #[test]
    fn a_deck_is_fetched_verified_and_checked_over_json_replies() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
    }

    #[test]
    fn the_same_over_sse_replies_with_a_session_id() {
        let server = Server::start(Behaviour {
            sse: true,
            ..Behaviour::with_decks(&[35])
        });
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
        let requests = server.requests();
        assert_eq!(requests.len(), 3, "{requests:?}");
        assert_eq!(requests[0].header("mcp-session-id"), None);
        for later in &requests[1..] {
            assert_eq!(later.header("mcp-session-id"), Some(SESSION), "{later:?}");
        }
    }

    #[test]
    fn a_group_is_checked_deck_by_deck() {
        let server = Server::start(two_decks());
        let (text, is_error) =
            check_cube(&server, json!({"mode": "pack", "group": "Verified MBJS"}));
        assert!(!is_error, "{text}");
        let want = [labelled(15), labelled(19)].concat().join("\n");
        assert_eq!(text, want);
    }

    #[test]
    fn a_deck_that_cannot_be_fetched_does_not_hide_the_others() {
        let server = Server::start(two_decks());
        let (text, is_error) =
            check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 999, 19]}));
        assert!(is_error, "{text}");
        let missing = vec!["deck 999: deck not found".to_string()];
        let want = [labelled(15), missing, labelled(19)].concat().join("\n");
        assert_eq!(text, want);
    }

    #[test]
    fn every_line_of_a_long_error_names_its_deck() {
        let server = Server::start(Behaviour {
            fail: Some((502, "<html>\nbad gateway\n</html>".to_string())),
            ..Behaviour::default()
        });
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 19]}));
        assert!(is_error, "{text}");
        let want = [15, 19].map(|id| {
            format!("deck {id}: /mcp: HTTP 502: <html>\ndeck {id}: bad gateway\ndeck {id}: </html>")
        });
        assert_eq!(text, want.join("\n"));
    }

    #[test]
    fn a_broken_rule_is_a_result_and_not_a_tool_error() {
        let failing = prod::DECKS
            .iter()
            .map(|&(id, _)| id)
            .find(|&id| crate::render(check_pack_value(&prod::deck(id))).0 == 1)
            .expect("a capture that breaks a rule");
        let id = i64::from(failing);
        let server = Server::start(Behaviour::with_decks(&[15, failing]));
        assert!(of_file(failing).starts_with("FAIL "));
        assert_eq!(check_cube(&server, one_deck(id)), (of_file(failing), false));
        let site = Site::new(&server.base, TOKEN.to_string());
        let want = [labelled(15), labelled(failing)].concat().join("\n");
        assert_eq!(
            check_packs(&site, Decks::Ids(vec![15, id])),
            (1, want.clone())
        );
        assert_eq!(
            check_cube(&server, json!({"mode": "pack", "deck_ids": [15, id]})),
            (want, false)
        );
        assert_eq!(check_packs(&site, Decks::Ids(vec![id, 999])).0, 2);
    }

    #[test]
    fn a_deck_that_cannot_be_judged_is_labelled_and_is_an_error() {
        let mut behaviour = two_decks();
        let doc = &mut behaviour.decks[1];
        let line = doc["lines"][0]["printing_id"].as_str().unwrap().to_string();
        doc["cards"][&line]["cmc"] = Value::Null;
        doc["lines_digest"] =
            json!(crate::digest::lines_digest(&doc["lines"], &doc["cards"]).unwrap());
        let server = Server::start(behaviour);
        let (text, is_error) = check_cube(&server, json!({"mode": "pack", "deck_ids": [15, 19]}));
        assert!(is_error, "{text}");
        let last = text.lines().last().unwrap();
        assert!(last.starts_with("deck 19 Ritual: card '"), "{text}");
    }

    #[test]
    fn an_altered_deck_from_the_site_is_refused() {
        let mut behaviour = Behaviour::with_decks(&[35]);
        let doc = &mut behaviour.decks[0];
        let line = doc["lines"][0]["printing_id"].as_str().unwrap().to_string();
        doc["cards"][&line]["mana_cost"] = json!("{B}{B}");
        let server = Server::start(behaviour);
        let (text, is_error) = check_cube(&server, one_deck(35));
        assert!(is_error, "{text}");
        assert_eq!(text, "deck 35: this is not the saved deck: digest mismatch");
    }

    #[test]
    fn an_empty_group_is_an_error() {
        let server = Server::start(two_decks());
        let got = check_cube(&server, json!({"mode": "pack", "group": "No Such Group"}));
        assert_eq!(got, ("no decks in group 'No Such Group'".to_string(), true));
    }

    #[test]
    fn an_unknown_deck_is_an_error() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        let got = check_cube(&server, one_deck(999));
        assert_eq!(got, ("deck 999: deck not found".to_string(), true));
    }

    #[test]
    fn a_401_names_the_retry() {
        let server = Server::start(Behaviour {
            fail: Some((401, "unauthorized".to_string())),
            ..two_decks()
        });
        let expired = crate::site::EXPIRED;
        assert!(expired.contains("make any deckdumpster call in Claude Code, then retry"));
        assert_eq!(
            check_cube(&server, one_deck(35)),
            (format!("deck 35: {expired}"), true)
        );
        assert_eq!(
            check_cube(&server, json!({"mode": "pack", "group": "Verified MBJS"})),
            (expired.to_string(), true)
        );
    }

    #[test]
    fn the_user_agent_is_not_a_library_default() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        // The control: the fixture refuses another agent.
        let refused = reqwest::blocking::Client::new()
            .post(format!("{}/mcp", server.base))
            .header("User-Agent", "Python-urllib/3.12")
            .body("{}")
            .send()
            .unwrap();
        assert_eq!(refused.status().as_u16(), 403);
        assert_eq!(refused.text().unwrap(), "error code: 1010");
        assert_eq!(check_cube(&server, one_deck(35)), (of_file(35), false));
    }
}
