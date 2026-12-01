//! deckdumpster, and Claude Code's own sign-in to it. The checker has no sign-in of its own: it
//! reads the access token Claude Code holds, never writes the store and never uses the refresh
//! token (rotating it would break Claude Code's copy). A token is never printed.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

pub const SITE: &str = "https://magic.dumpster.cards";

pub const NOT_SIGNED_IN: &str =
    "not signed in to deckdumpster in Claude Code: run /mcp and connect deckdumpster";
pub const EXPIRED: &str = "Claude Code's deckdumpster token has expired: make any deckdumpster call in Claude Code, then retry";

/// A token this close to its expiry would be refused partway through a run.
const SKEW_MS: u64 = 30_000;

const OVERRIDE: &str = "MTG_CUBE_CHECK_CLAUDE_CREDENTIALS";
const KEYCHAIN_ITEM: &str = "Claude Code-credentials";
const DEADLINE: Duration = Duration::from_secs(5);

/// What Claude Code's MCP sign-in holds for a site.
#[derive(Debug, PartialEq)]
pub enum Mcp {
    /// No usable entry for this site.
    Absent,
    /// An entry whose access token has expired.
    Expired,
    Valid(String),
}

impl Mcp {
    /// The access token, or what to do to get one.
    pub fn token(self) -> Result<String, String> {
        match self {
            Mcp::Absent => Err(NOT_SIGNED_IN.to_string()),
            Mcp::Expired => Err(EXPIRED.to_string()),
            Mcp::Valid(token) => Ok(token),
        }
    }
}

fn origin(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    Some(url.origin().ascii_serialization())
}

/// Pick the `mcpOAuth` entry in a Claude Code credentials document whose `serverUrl` origin is
/// `site`'s. `now_ms` is the clock in epoch milliseconds.
pub fn mcp_entry(creds: &str, site: &str, now_ms: u64) -> Mcp {
    let Ok(v) = serde_json::from_str::<Value>(creds) else {
        return Mcp::Absent;
    };
    let Some(want) = origin(site) else {
        return Mcp::Absent;
    };
    let mut found = Mcp::Absent;
    for entry in v["mcpOAuth"].as_object().into_iter().flatten() {
        let entry = entry.1;
        if entry["serverUrl"].as_str().and_then(origin).as_deref() != Some(&want) {
            continue;
        }
        let Some(token) = entry["accessToken"].as_str().filter(|t| !t.is_empty()) else {
            continue;
        };
        match entry["expiresAt"].as_u64() {
            Some(at) if at > now_ms + SKEW_MS => return Mcp::Valid(token.to_string()),
            _ => found = Mcp::Expired,
        }
    }
    found
}

fn read_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| {
        format!(
            "cannot read Claude Code's credentials at {}: {e}",
            path.display()
        )
    })
}

/// The login Keychain item Claude Code keeps its credentials in on macOS. `security` may stop to
/// ask the user, so it is given a deadline.
fn keychain() -> Result<String, String> {
    let refused = |why: String| {
        format!(
            "cannot read Claude Code's credentials from the Keychain item '{KEYCHAIN_ITEM}': {why}"
        )
    };
    let mut child = Command::new("security")
        .args(["find-generic-password", "-s", KEYCHAIN_ITEM, "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| refused(e.to_string()))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = send.send(stdout.read_to_string(&mut text).map(|_| text));
    });
    let Ok(text) = receive.recv_timeout(DEADLINE) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(refused("`security` did not answer within 5 s".to_string()));
    };
    let status = child.wait().map_err(|e| refused(e.to_string()))?;
    if !status.success() {
        return Err(refused(format!("`security` {status}")));
    }
    text.map_err(|e| refused(e.to_string()))
}

/// The text of Claude Code's credentials store, from this platform's one source:
/// `named` (the value of `$MTG_CUBE_CHECK_CLAUDE_CREDENTIALS`, for tests) when set, else the macOS login Keychain, else
/// `~/.claude/.credentials.json`.
fn claude_credentials(named: Option<OsString>) -> Result<String, String> {
    if let Some(path) = named {
        return read_file(Path::new(&path));
    }
    if cfg!(target_os = "macos") {
        return keychain();
    }
    let home =
        std::env::var_os("HOME").ok_or("cannot read Claude Code's credentials: HOME is not set")?;
    read_file(&PathBuf::from(home).join(".claude/.credentials.json"))
}

/// The token for [`SITE`] in the store, as of `now`.
fn token_at(named: Option<OsString>, now: SystemTime) -> Result<String, String> {
    let creds = claude_credentials(named)?;
    let since = now
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("the clock is before 1970: {e}"))?;
    mcp_entry(&creds, SITE, since.as_millis() as u64).token()
}

/// The token Claude Code holds for [`SITE`] now.
pub fn claude_token() -> Result<String, String> {
    token_at(std::env::var_os(OVERRIDE), SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_000_000_000_000;

    fn creds(entries: &[(&str, &str, u64)]) -> String {
        let m: serde_json::Map<String, Value> = entries
            .iter()
            .map(|(name, url, exp)| {
                (
                    format!("{name}|abc123"),
                    json!({"serverName": name, "serverUrl": url,
                        "accessToken": format!("tok-{name}"), "refreshToken": "r",
                        "expiresAt": exp}),
                )
            })
            .collect();
        json!({"mcpOAuth": m}).to_string()
    }

    #[test]
    fn a_valid_entry_for_the_site_is_used() {
        let c = creds(&[(
            "deckdumpster",
            "https://magic.dumpster.cards/mcp",
            NOW + 600_000,
        )]);
        assert_eq!(
            mcp_entry(&c, SITE, NOW),
            Mcp::Valid("tok-deckdumpster".into())
        );
    }

    #[test]
    fn an_expired_entry_is_named_not_used() {
        for expires in [NOW - 1, NOW + SKEW_MS] {
            let c = creds(&[("deckdumpster", "https://magic.dumpster.cards/mcp", expires)]);
            assert_eq!(mcp_entry(&c, SITE, NOW), Mcp::Expired);
        }
        assert_eq!(Mcp::Expired.token(), Err(EXPIRED.to_string()));
    }

    #[test]
    fn another_server_is_absent() {
        for url in [
            "https://other.example/mcp",
            "http://magic.dumpster.cards/mcp",
            "https://magic.dumpster.cards:8443/mcp",
        ] {
            let c = creds(&[("deckdumpster", url, NOW + 600_000)]);
            assert_eq!(mcp_entry(&c, SITE, NOW), Mcp::Absent, "{url}");
        }
        assert_eq!(Mcp::Absent.token(), Err(NOT_SIGNED_IN.to_string()));
    }

    #[test]
    fn a_valid_entry_beats_an_expired_one_for_the_same_site() {
        let url = "https://magic.dumpster.cards/mcp";
        for entries in [
            [("a", url, NOW - 1), ("b", url, NOW + 600_000)],
            [("b", url, NOW + 600_000), ("c", url, NOW - 1)],
        ] {
            assert_eq!(
                mcp_entry(&creds(&entries), SITE, NOW),
                Mcp::Valid("tok-b".into())
            );
        }
    }

    #[test]
    fn malformed_stores_are_absent() {
        for c in [
            "",
            "not json",
            "{}",
            r#"{"mcpOAuth": 3}"#,
            r#"{"mcpOAuth": {"a|b": {"serverUrl": 1}}}"#,
        ] {
            assert_eq!(mcp_entry(c, SITE, NOW), Mcp::Absent, "{c}");
        }
    }

    #[test]
    fn the_named_store_is_read_and_its_expiry_is_in_milliseconds() {
        let path = std::env::temp_dir().join(format!("creds-{}.json", std::process::id()));
        let url = "https://magic.dumpster.cards/mcp";
        std::fs::write(&path, creds(&[("deckdumpster", url, NOW + 600_000)])).unwrap();
        let at = |ms| {
            token_at(
                Some(path.clone().into()),
                UNIX_EPOCH + Duration::from_millis(ms),
            )
        };
        let (before, after) = (at(NOW), at(NOW + 600_000));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(before, Ok("tok-deckdumpster".to_string()));
        assert_eq!(after, Err(EXPIRED.to_string()));
        assert!(at(NOW).unwrap_err().contains(&path.display().to_string()));
    }

    #[test]
    fn an_unreadable_store_names_its_source() {
        let refused = read_file(Path::new("no/such/credentials.json")).unwrap_err();
        assert!(
            refused
                .starts_with("cannot read Claude Code's credentials at no/such/credentials.json:"),
            "{refused}"
        );
    }
}
