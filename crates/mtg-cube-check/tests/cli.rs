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
    assert_eq!(replies[1]["result"]["tools"][0]["name"], "check_cube");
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
fn allocate_without_a_group_or_plan_or_with_a_misread_option_prints_usage() {
    for args in [
        &["allocate"][..],
        &["allocate", "--fill", "--verbose"],
        &["allocate", "--group"],
        &["allocate", "--plan"],
        &["allocate", "--group", "3", "--group", "4"],
        &["allocate", "--plan", "p", "--plan", "q"],
        &["allocate", "--group", "3", "--nope"],
    ] {
        let out = run(args, "");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "usage: mtg-cube-check <command>\n",
            "{args:?}"
        );
    }
}

/// The plan is read before the site is opened, so neither case needs a sign-in.
#[test]
fn allocate_names_a_plan_file_it_cannot_use() {
    let not_json = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    for (path, why) in [
        ("/no/such/plan.json", "cannot read /no/such/plan.json: "),
        (not_json, "Cargo.toml is not JSON: "),
    ] {
        let out = run(&["allocate", "--plan", path, "--fill"], "");
        assert_eq!(out.status.code(), Some(2), "{path}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(why), "{path}: {err}");
    }
}

/// A group or cube is an id; a name, or anything else that is not a positive integer, is refused
/// before the site is opened, so no case needs a sign-in.
#[test]
fn a_group_or_cube_that_is_not_an_id_is_refused() {
    let why = "--group and --cube take an id, a positive integer (from list_groups or list_cubes), never a name\n";
    for args in [
        &["pack", "--group", "Saved Packs"][..],
        &["pack", "--cube", "Test Cube"],
        &["cube", "--cube", "7.5"],
        &["copies", "--group", "0"],
        &["allocate", "--cube", "-3"],
        &["allocate", "--group", "Saved Packs", "--fill"],
    ] {
        let out = run(args, "");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), why, "{args:?}");
    }
}
