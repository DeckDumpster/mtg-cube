//! Just enough of an MCP Streamable HTTP client to call deckdumpster's tools: each message is a
//! POST to `/mcp`, answered with a JSON body or a `text/event-stream`.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use reqwest::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use serde_json::{Value, json};

use crate::site;

const PROTOCOL: &str = "2025-06-18";
/// Named, because Cloudflare refuses a library's default User-Agent (error 1010).
const AGENT: &str = concat!("mtg-cube-check/", env!("CARGO_PKG_VERSION"));
const DEADLINE: Duration = Duration::from_secs(5);

/// What `initialize` settled, sent with every later request.
struct Session {
    protocol: String,
    id: Option<String>,
}

pub struct McpClient {
    url: String,
    token: String,
    http: Option<Client>,
    session: Option<Session>,
    last_id: u64,
}

/// An error and what caused it: reqwest's own text stops at "error sending request".
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text = format!("{text}: {cause}");
        source = cause.source();
    }
    text
}

/// The JSON-RPC response to request `id`, if `text` is it.
fn response_to(text: &str, id: u64) -> Option<Value> {
    let message: Value = serde_json::from_str(text).ok()?;
    let answers = message.get("result").is_some() || message.get("error").is_some();
    (answers && message["id"] == json!(id)).then_some(message)
}

/// Reads server-sent events until one answers request `id`. The stream may stay open after that.
fn from_events(stream: impl BufRead, id: u64) -> Result<Value, String> {
    let mut data: Vec<String> = Vec::new();
    for line in stream.lines() {
        let line = line.map_err(|e| format!("/mcp: {}", chain(&e)))?;
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        } else if line.is_empty() {
            if let Some(message) = response_to(&data.join("\n"), id) {
                return Ok(message);
            }
            data.clear();
        }
    }
    response_to(&data.join("\n"), id)
        .ok_or_else(|| "/mcp: the event stream ended without a reply".to_string())
}

impl McpClient {
    pub fn new(base: &str, token: String) -> McpClient {
        McpClient {
            url: format!("{base}/mcp"),
            token,
            http: None,
            session: None,
            last_id: 0,
        }
    }

    /// Calls `tool` and returns its result value. A refusal by the tool, the protocol or HTTP is
    /// an error, and no error holds the token.
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        self.try_call(tool, args).map_err(|e| {
            if self.token.is_empty() {
                e
            } else {
                e.replace(&self.token, "<token>")
            }
        })
    }

    fn try_call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        if self.session.is_none() {
            self.initialize()?;
        }
        let result = self
            .request("tools/call", json!({"name": tool, "arguments": args}))?
            .0;
        let text = result["content"][0]["text"].as_str();
        if result["isError"] == true {
            return Err(text.map_or_else(|| format!("/mcp: {tool} failed: {result}"), String::from));
        }
        if let Some(value) = result.get("structuredContent").filter(|v| !v.is_null()) {
            return Ok(value.clone());
        }
        let text = text.ok_or_else(|| format!("/mcp: {tool} returned no content"))?;
        serde_json::from_str(text).map_err(|e| format!("/mcp: {tool} returned text not JSON: {e}"))
    }

    fn initialize(&mut self) -> Result<(), String> {
        let params = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "mtg-cube-check", "version": env!("CARGO_PKG_VERSION")},
        });
        let (result, id) = self.request("initialize", params)?;
        let protocol = result["protocolVersion"]
            .as_str()
            .ok_or("/mcp: the initialize reply has no protocolVersion")?
            .to_string();
        self.session = Some(Session { protocol, id });
        let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        if let Err(e) = self.post(&ready) {
            self.session = None;
            return Err(e);
        }
        Ok(())
    }

    /// Sends one request; returns its `result` and the reply's `Mcp-Session-Id`.
    fn request(&mut self, method: &str, params: Value) -> Result<(Value, Option<String>), String> {
        self.last_id += 1;
        let id = self.last_id;
        let reply =
            self.post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let header = |name: &str| {
            let value = reply.headers().get(name)?.to_str().ok()?;
            Some(value.to_string())
        };
        let session = header("mcp-session-id");
        let kind = header("content-type").unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or("").trim();
        let mut message = if kind.eq_ignore_ascii_case("text/event-stream") {
            from_events(BufReader::new(reply), id)?
        } else if kind.eq_ignore_ascii_case("application/json") {
            let body = reply.text().map_err(|e| format!("/mcp: {}", chain(&e)))?;
            response_to(&body, id)
                .ok_or_else(|| format!("/mcp: not a reply to the request: {body}"))?
        } else {
            return Err(format!("/mcp: unexpected Content-Type '{kind}'"));
        };
        if let Some(error) = message.get("error") {
            return Err(error["message"]
                .as_str()
                .map_or_else(|| format!("/mcp: {error}"), String::from));
        }
        Ok((message["result"].take(), session))
    }

    /// POSTs one message and returns the reply if its status is a success.
    fn post(&mut self, message: &Value) -> Result<Response, String> {
        let http = match &self.http {
            Some(http) => http.clone(),
            None => {
                let http = Client::builder()
                    .timeout(DEADLINE)
                    .build()
                    .map_err(|e| format!("/mcp: {}", chain(&e)))?;
                self.http.insert(http).clone()
            }
        };
        let mut request = http
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .header(USER_AGENT, AGENT)
            .bearer_auth(&self.token)
            .body(message.to_string());
        if let Some(session) = &self.session {
            request = request.header("MCP-Protocol-Version", &session.protocol);
            if let Some(id) = &session.id {
                request = request.header("Mcp-Session-Id", id);
            }
        }
        let reply = request.send().map_err(|e| format!("/mcp: {}", chain(&e)))?;
        let status = reply.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(site::EXPIRED.to_string());
        }
        if !status.is_success() {
            let body = reply.text().map_err(|e| format!("/mcp: {}", chain(&e)))?;
            return Err(format!("/mcp: HTTP {}: {body}", status.as_u16()));
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::{Behaviour, Server, TOKEN};

    fn call(behaviour: Behaviour) -> (Result<Value, String>, Server) {
        let server = Server::start(behaviour);
        let mut client = McpClient::new(&server.base, TOKEN.to_string());
        (client.call("get_deck", json!({"id": 35})), server)
    }

    #[test]
    fn each_post_carries_the_transport_headers_and_one_initialize_serves_every_call() {
        let server = Server::start(Behaviour::with_decks(&[35]));
        let mut client = McpClient::new(&server.base, TOKEN.to_string());
        for _ in 0..2 {
            client.call("get_deck", json!({"id": 35})).unwrap();
        }
        let requests = server.requests();
        let methods: Vec<&str> = requests
            .iter()
            .map(|r| r.body["method"].as_str().unwrap())
            .collect();
        assert_eq!(
            methods,
            [
                "initialize",
                "notifications/initialized",
                "tools/call",
                "tools/call"
            ]
        );
        assert_eq!(
            requests[0].body["params"],
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "mtg-cube-check", "version": env!("CARGO_PKG_VERSION")}})
        );
        for (n, r) in requests.iter().enumerate() {
            assert_eq!(r.line, "POST /mcp HTTP/1.1");
            assert_eq!(r.header("content-type"), Some("application/json"));
            assert_eq!(
                r.header("accept"),
                Some("application/json, text/event-stream")
            );
            assert_eq!(r.header("authorization"), Some("Bearer tok-loopback"));
            assert_eq!(r.header("user-agent"), Some(AGENT));
            let negotiated = (n > 0).then_some("2025-06-18");
            assert_eq!(r.header("mcp-protocol-version"), negotiated);
            assert_eq!(r.header("mcp-session-id"), None, "the server gave none");
        }
    }

    #[test]
    fn without_structured_content_the_text_is_the_result() {
        let (result, _server) = call(Behaviour {
            text_only: true,
            ..Behaviour::with_decks(&[35])
        });
        assert_eq!(result, Ok(crate::prod::deck(35)));
    }

    #[test]
    fn a_refused_status_is_reported_with_its_body_and_without_the_token() {
        let (result, _server) = call(Behaviour {
            fail: Some((500, format!("boom: Bearer {TOKEN}"))),
            ..Behaviour::default()
        });
        assert_eq!(
            result,
            Err("/mcp: HTTP 500: boom: Bearer <token>".to_string())
        );
    }

    #[test]
    fn a_json_rpc_error_is_its_message() {
        for sse in [false, true] {
            let (result, _server) = call(Behaviour {
                sse,
                rpc_error: Some("the server fell over".to_string()),
                ..Behaviour::default()
            });
            assert_eq!(result, Err("the server fell over".to_string()));
        }
    }

    #[test]
    fn an_event_may_split_its_message_over_data_lines() {
        let stream = "data: {\"id\":1,\ndata:\"result\":{}}\n";
        assert_eq!(
            from_events(stream.as_bytes(), 1),
            Ok(json!({"id": 1, "result": {}}))
        );
        assert_eq!(
            from_events(stream.as_bytes(), 2),
            Err("/mcp: the event stream ended without a reply".to_string())
        );
    }
}
