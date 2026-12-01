//! `mtg-cube-check mcp`: an MCP server over stdio (newline-delimited JSON-RPC). It offers no
//! tools yet.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

const PROTOCOL: &str = "2025-06-18";

fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The reply to one message; a notification (no `id`) gets none.
fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?;
    Some(match msg["method"].as_str() {
        Some("initialize") => reply(
            id,
            json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mtg-cube-check", "version": env!("CARGO_PKG_VERSION")},
            }),
        ),
        Some("tools/list") => reply(id, json!({"tools": []})),
        _ => error(id, -32601, "method not found"),
    })
}

/// Serves requests from `input` until it closes.
pub fn serve(input: impl BufRead, mut out: impl Write) -> Result<(), String> {
    for line in input.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg),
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
    use std::io::Cursor;

    fn replies(input: &str) -> Vec<Value> {
        let mut out = Vec::new();
        serve(Cursor::new(input), &mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn a_session_is_initialized_and_lists_no_tools() {
        let r = replies(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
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
        assert_eq!(r[1]["result"]["tools"], json!([]));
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
