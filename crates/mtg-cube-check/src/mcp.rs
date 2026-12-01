//! `mtg-cube-check mcp`: the `check_cube` tool over MCP stdio (newline-delimited JSON-RPC). It
//! fetches decks through a [`Source`] as the CLI's `pack --deck` and `pack --group` do and
//! answers with the text the CLI prints.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::cube::{self, Mode};
use crate::fetch::{self, Decks, Source};

const PROTOCOL: &str = "2025-06-18";

/// Opens the site for one call.
pub type Open = dyn Fn() -> Result<Box<dyn Source>, String>;

fn tool() -> Value {
    json!({
        "name": "check_cube",
        "description": "Check saved deckdumpster decks against the mtg-cube jumpstart rules. The checker fetches them itself and verifies each deck's lines_digest. Mode `pack` checks each deck as one jumpstart pack; name the decks by `deck_ids` or by `group`, not both. It returns `ok`, or one `FAIL <rule>: <what is wrong>` line per broken rule; with more than one deck every line starts `deck <id> <name>: `. Modes `cube` and `copies` take `group` and check its decks together. `cube` gives each deck `deck <id>: ok` or its `FAIL deck <id>: <rule>: ` lines, then the cube rules: `cube-copies` (no printing is used more times than it is owned), `cube-singleton` (a card whose min_rarity is rare or mythic is in at most one pack) and `cube-overlap` (an `overlap` line for each pair of packs sharing 3 or more nonbasic cards; a report, never a failure). `copies` runs `cube-copies` alone, for a partial or test group.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["pack", "cube", "copies"]},
                "deck_ids": {"type": "array", "items": {"type": "integer"}, "description": "Saved deck ids."},
                "group": {"type": "string", "description": "A deck group: every deck in it."}
            },
            "required": ["mode"],
            "additionalProperties": false
        }
    })
}

/// The decks a call names: exactly one of `deck_ids` and `group`.
fn named_decks(args: &Value) -> Result<Decks, String> {
    let given = |key: &str| args.get(key).filter(|v| !v.is_null());
    match (given("deck_ids"), given("group")) {
        (Some(ids), None) => ids
            .as_array()
            .and_then(|ids| ids.iter().map(Value::as_i64).collect())
            .map(Decks::Ids)
            .ok_or_else(|| "deck_ids must be an array of integers".to_string()),
        (None, Some(group)) => group
            .as_str()
            .map(|g| Decks::Group(g.to_string()))
            .ok_or_else(|| "group must be a string".to_string()),
        _ => Err("name the decks by deck_ids or by group, not both or neither".to_string()),
    }
}

/// The group a `cube` or `copies` call names; it takes no `deck_ids`.
fn named_group(mode: &str, args: &Value) -> Result<String, String> {
    match named_decks(args) {
        Ok(Decks::Group(group)) => Ok(group),
        _ => Err(format!(
            "{mode} checks a group: name it by `group`, without `deck_ids`"
        )),
    }
}

/// Runs one `check_cube` call: the verdict text and whether it is an error (a deck the checker
/// could not fetch or judge; a rule failure is a result).
pub fn check_cube(args: &Value, src: &dyn Source) -> (String, bool) {
    let checked = match args["mode"].as_str() {
        Some("pack") => named_decks(args).map(|decks| fetch::check_packs(src, decks)),
        name => match name.and_then(|name| Some((name, Mode::from_name(name)?))) {
            Some((name, mode)) => {
                named_group(name, args).map(|group| cube::check_group(src, mode, &group))
            }
            None => Err("mode must be `pack`, `cube` or `copies`".to_string()),
        },
    };
    match checked {
        Ok((code, text)) => (text, code == 2),
        Err(e) => (e, true),
    }
}

fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The reply to one message; a notification (no `id`) gets none.
fn handle(msg: &Value, open: &Open) -> Option<Value> {
    let id = msg.get("id")?;
    let params = &msg["params"];
    Some(match msg["method"].as_str() {
        Some("initialize") => reply(
            id,
            json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mtg-cube-check", "version": env!("CARGO_PKG_VERSION")},
            }),
        ),
        Some("ping") => reply(id, json!({})),
        Some("tools/list") => reply(id, json!({"tools": [tool()]})),
        Some("tools/call") if params["name"] == "check_cube" => {
            let (text, is_error) = match open() {
                Ok(src) => check_cube(&params["arguments"], src.as_ref()),
                Err(e) => (e, true),
            };
            reply(
                id,
                json!({"content": [{"type": "text", "text": text}], "isError": is_error}),
            )
        }
        Some("tools/call") => error(id, -32602, "unknown tool"),
        _ => error(id, -32601, "method not found"),
    })
}

/// Serves requests from `input` until it closes. `open` is called once per tool call, so a
/// token Claude Code refreshed in between is picked up.
pub fn serve(input: impl BufRead, mut out: impl Write, open: &Open) -> Result<(), String> {
    for line in input.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg, open),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = response {
            writeln!(out, "{r}")
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{Mcp, NOT_SIGNED_IN};
    use std::cell::Cell;
    use std::io::Cursor;
    use std::rc::Rc;

    /// A site no call should reach into.
    struct Unreached;

    impl Source for Unreached {
        fn list_group(&self, group: &str) -> Result<Vec<i64>, String> {
            panic!("listed {group}")
        }
        fn deck(&self, id: i64) -> Result<Value, String> {
            panic!("fetched {id}")
        }
        fn owned(&self, printing: &fetch::Printing) -> Result<u64, String> {
            panic!("counted {}", printing.id)
        }
    }

    fn call(args: Value) -> String {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "check_cube", "arguments": args}})
        .to_string()
    }

    fn replies(input: &str) -> Vec<Value> {
        replies_with(input, &|| Ok(Box::new(Unreached)))
    }

    fn replies_with(input: &str, open: &Open) -> Vec<Value> {
        let mut out = Vec::new();
        serve(Cursor::new(input), &mut out, open).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn a_session_is_initialized_and_answers_ping() {
        let r = replies(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
        ));
        assert_eq!(r.len(), 2, "the notification gets no reply: {r:?}");
        assert_eq!(r[0]["id"], 1);
        assert_eq!(r[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(r[0]["result"]["capabilities"], json!({"tools": {}}));
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "mtg-cube-check");
        assert_eq!(
            r[0]["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(r[1]["id"], 2);
        assert_eq!(r[1]["result"], json!({}));
    }

    #[test]
    fn tools_list_offers_check_cube_and_its_modes() {
        let r = replies(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        let tools = r[0]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1, "{tools:?}");
        assert_eq!(tools[0]["name"], "check_cube");
        assert!(
            tools[0]["description"]
                .as_str()
                .unwrap()
                .contains("fetches them itself and verifies each deck's lines_digest")
        );
        for rule in ["cube-copies", "cube-singleton", "cube-overlap"] {
            let description = tools[0]["description"].as_str().unwrap();
            assert!(description.contains(rule), "{rule}: {description}");
        }
        let schema = &tools[0]["inputSchema"];
        let modes = json!(["pack", "cube", "copies"]);
        assert_eq!(schema["properties"]["mode"]["enum"], modes);
        assert_eq!(schema["properties"]["deck_ids"]["items"]["type"], "integer");
        assert_eq!(schema["properties"]["group"]["type"], "string");
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn no_sign_in_is_a_tool_error() {
        let r = replies_with(&call(json!({"mode": "pack", "deck_ids": [35]})), &|| {
            Mcp::Absent.token()?;
            unreachable!("there is no token")
        });
        assert_eq!(
            r[0]["result"],
            json!({"content": [{"type": "text", "text": NOT_SIGNED_IN}], "isError": true})
        );
    }

    #[test]
    fn the_site_is_opened_once_for_each_call() {
        let opens = Rc::new(Cell::new(0));
        let counted = Rc::clone(&opens);
        let one = call(json!({"mode": "pack"}));
        replies_with(&format!("{one}\n{one}\n"), &move || {
            counted.set(counted.get() + 1);
            Ok(Box::new(Unreached))
        });
        assert_eq!(opens.get(), 2);
    }

    #[test]
    fn arguments_that_do_not_name_decks_are_tool_errors() {
        let neither = "name the decks by deck_ids or by group, not both or neither";
        let integers = "deck_ids must be an array of integers";
        let modes = "mode must be `pack`, `cube` or `copies`";
        for (args, why) in [
            (json!({"deck_ids": [1]}), modes),
            (json!({"mode": "allocate", "group": "g"}), modes),
            (json!({"mode": "pack"}), neither),
            (
                json!({"mode": "pack", "deck_ids": [1], "group": "g"}),
                neither,
            ),
            (json!({"mode": "pack", "deck_ids": []}), "deck_ids is empty"),
            (json!({"mode": "pack", "deck_ids": 1}), integers),
            (json!({"mode": "pack", "deck_ids": ["1"]}), integers),
            (
                json!({"mode": "pack", "group": 3}),
                "group must be a string",
            ),
        ] {
            let r = replies(&call(args.clone()));
            assert_eq!(
                r[0]["result"],
                json!({"content": [{"type": "text", "text": why}], "isError": true}),
                "{args}"
            );
        }
    }

    #[test]
    fn another_tool_is_unknown() {
        let r =
            replies(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"nope"}}"#);
        assert_eq!(r[0]["error"]["code"], -32602);
    }

    #[test]
    fn initialize_without_a_version_gets_the_default() {
        let r = replies(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert_eq!(r[0]["result"]["protocolVersion"], PROTOCOL);
    }

    #[test]
    fn an_unknown_method_is_method_not_found() {
        let r = replies(r#"{"jsonrpc":"2.0","id":"a","method":"resources/list"}"#);
        assert_eq!(r[0]["id"], "a");
        assert_eq!(r[0]["error"]["code"], -32601);
    }

    #[test]
    fn a_line_that_is_not_json_is_a_parse_error_and_serving_continues() {
        let r = replies("nonsense\n\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n");
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(r[0]["error"]["code"], -32700);
        assert_eq!(r[1]["id"], 2);
    }
}
