//! The `mtg-cube-check` binary's command line, as `.mcp.json` and a shell reach it.
//!
//! These tests spawn the binary this package builds: the argument match and the stdin/stdout
//! wiring live in `main`, which no in-process test can call.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mtg-cube-check"))
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A run that refuses its arguments may exit before reading, so a closed pipe is no failure.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn mcp_serves_stdin_to_stdout_until_it_closes() {
    let out = run(
        &["mcp"],
        concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
        ),
    );
    assert!(out.status.success(), "{out:?}");
    let replies: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "mtg-cube-check");
    assert_eq!(replies[1]["result"]["tools"], serde_json::json!([]));
}

#[test]
fn any_other_command_line_prints_usage_and_exits_2() {
    for args in [&[][..], &["nope"], &["mcp", "extra"]] {
        let out = run(args, "");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "usage: mtg-cube-check <command>\n"
        );
    }
}

#[test]
fn help_prints_usage_on_stdout_and_exits_0() {
    let out = run(&["--help"], "");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).starts_with("usage: mtg-cube-check <command>\n"),
        "{out:?}"
    );
}
