//! A stand-in for deckdumpster's `/mcp` on a loopback port: it answers `initialize`,
//! `notifications/initialized` and `tools/call` as the server's `McpEndpoint` does, and refuses,
//! as Cloudflare does, a User-Agent that is not the checker's.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::prod;

pub const TOKEN: &str = "tok-loopback";
pub const SESSION: &str = "session-1";
/// The id of the one cube `get_cube` knows.
pub const CUBE: i64 = 7;

/// An event stream that never replies: what it does instead.
#[derive(Clone, Copy, Debug)]
pub enum Stall {
    KeepAlives,
    UnendingLine,
    Silence,
}

/// How the server frames and answers; the default is the server as deployed.
#[derive(Default)]
pub struct Behaviour {
    /// Reply as `text/event-stream` and set `Mcp-Session-Id`.
    pub sse: bool,
    /// Answer with an event stream that stalls, until the client hangs up.
    pub stall: Option<Stall>,
    /// Leave `structuredContent` out of tool results.
    pub text_only: bool,
    /// Answer every request with this status and body.
    pub fail: Option<(u16, String)>,
    /// Answer `tools/call` with this JSON-RPC error message.
    pub rpc_error: Option<String>,
    /// The `get_deck` documents served.
    pub decks: Vec<Value>,
    /// The pages `search_cards` answers with: the first to a call with no cursor, then the one
    /// after the page whose `next_cursor` the call sends.
    pub searches: Vec<Value>,
    /// What `get_cards` answers.
    pub cards: Option<Value>,
    /// The id of the one group `get_group` knows, and its deck ids in the order served. Its
    /// decks are also the packs of the one cube `get_cube` knows, [`CUBE`].
    pub group: (i64, Vec<i64>),
}

impl Behaviour {
    /// Serves the prod captures `ids`.
    pub fn with_decks(ids: &[u32]) -> Behaviour {
        Behaviour {
            decks: ids.iter().map(|&id| prod::deck(id)).collect(),
            ..Behaviour::default()
        }
    }
}

/// One request as the server read it.
#[derive(Clone, Debug)]
pub struct Request {
    pub line: String,
    /// Names in lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Server {
    pub base: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    /// Every request so far. A request is recorded before it is answered.
    pub fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    pub fn start(behaviour: Behaviour) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let behaviour = Arc::new(behaviour);
        // The threads end with the test process.
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (record, behaviour) = (Arc::clone(&record), Arc::clone(&behaviour));
                std::thread::spawn(move || answer(stream, &behaviour, &record));
            }
        });
        Server { base, seen }
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        headers.push((name.to_lowercase(), value.trim().to_string()));
    }
    let length = headers.iter().find(|(n, _)| n == "content-length")?;
    let mut body = vec![0; length.1.parse().ok()?];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        line: line.trim_end().to_string(),
        headers,
        body: serde_json::from_slice(&body).ok()?,
    })
}

fn answer(mut stream: TcpStream, behaviour: &Behaviour, record: &Mutex<Vec<Request>>) {
    let Some(request) = read_request(&stream) else {
        return;
    };
    record.lock().unwrap().push(request.clone());
    if let Some(how) = behaviour.stall {
        return stall(stream, how);
    }
    let (status, kind, extra, body) = response(&request, behaviour);
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    );
}

fn stall(mut stream: TcpStream, how: Stall) {
    let head = "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    let more: &[u8] = match how {
        Stall::KeepAlives => b": keep-alive\r\n\r\n",
        Stall::UnendingLine => b"data: ",
        Stall::Silence => {
            let _ = stream.write_all(head.as_bytes());
            // Returns when the client closes its end.
            let _ = stream.read(&mut [0]);
            return;
        }
    };
    let mut sent = stream.write_all(head.as_bytes());
    while sent.is_ok() {
        sent = stream.write_all(more);
    }
}

fn response(request: &Request, behaviour: &Behaviour) -> (u16, &'static str, String, String) {
    let plain = |status, body: &str| (status, "text/plain", String::new(), body.to_string());
    let agent = request.header("user-agent").unwrap_or("");
    if !agent.starts_with("mtg-cube-check/") {
        return plain(403, "error code: 1010");
    }
    if let Some((status, body)) = &behaviour.fail {
        return plain(*status, body);
    }
    if request.line != "POST /mcp HTTP/1.1" {
        return plain(405, "method not allowed");
    }
    if request.header("authorization") != Some(&format!("Bearer {TOKEN}")) {
        return plain(401, "unauthorized");
    }
    let message = &request.body;
    let Some(id) = message.get("id") else {
        return plain(202, "");
    };
    let reply = match message["method"].as_str() {
        Some("initialize") => json!({"jsonrpc": "2.0", "id": id, "result": {
            "protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
            "serverInfo": {"name": "deckdumpster", "version": "1"},
        }}),
        Some("tools/call") => match &behaviour.rpc_error {
            Some(text) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": text}})
            }
            None => json!({"jsonrpc": "2.0", "id": id, "result":
                call(&message["params"], behaviour)}),
        },
        _ => return plain(400, "unknown method"),
    };
    if !behaviour.sse {
        return (200, "application/json", String::new(), reply.to_string());
    }
    // A notification and another request's reply come first, as a stream may carry them.
    let events = [
        json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {}}),
        json!({"jsonrpc": "2.0", "id": "another", "result": {}}),
        reply,
    ]
    .map(|event| format!(": keep-alive\r\nevent: message\r\ndata: {event}\r\n\r\n"));
    let session = format!("Mcp-Session-Id: {SESSION}\r\n");
    (200, "text/event-stream", session, events.concat())
}

/// A tool result as the server's `_result` wraps one.
fn call(params: &Value, behaviour: &Behaviour) -> Value {
    let args = &params["arguments"];
    let value = match params["name"].as_str() {
        Some("get_deck") => behaviour
            .decks
            .iter()
            .find(|d| d["deck"]["id"] == args["id"])
            .cloned(),
        // As deckdumpster answers: the group, and its decks beside it.
        Some("get_group") => {
            let (group, ids) = &behaviour.group;
            if args["id"] != *group {
                return refusal(&format!("not found: deck group {}", args["id"]));
            }
            let decks: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
            Some(json!({"group": {"id": group, "name": "Packs"}, "decks": decks}))
        }
        // The group's decks are also the packs of the one cube.
        Some("get_cube") => {
            if args["id"] != CUBE {
                return refusal(&format!("not found: cube {}", args["id"]));
            }
            let packs: Vec<Value> = behaviour
                .group
                .1
                .iter()
                .map(|id| json!({"id": id}))
                .collect();
            Some(json!({"cube": {"id": CUBE, "name": "Packs", "packs": packs}}))
        }
        Some("get_cards") => behaviour.cards.clone(),
        Some("search_cards") => match &args["cursor"] {
            Value::Null => behaviour.searches.first().cloned(),
            cursor => behaviour
                .searches
                .iter()
                .position(|page| page["next_cursor"] == *cursor)
                .and_then(|n| behaviour.searches.get(n + 1))
                .cloned(),
        },
        _ => None,
    };
    let Some(value) = value else {
        return refusal("deck not found");
    };
    let mut result = json!({
        "content": [{"type": "text", "text": value.to_string()}],
        "isError": false,
    });
    if !behaviour.text_only {
        result["structuredContent"] = value;
    }
    result
}

/// A tool result that is an error with this text.
fn refusal(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": true})
}
