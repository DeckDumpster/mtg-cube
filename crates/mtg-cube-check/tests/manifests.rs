//! The plugin manifests at the repository root, as Claude Code reads them.

use std::fs;

use serde_json::{Value, json};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn manifest(path: &str) -> Value {
    let text = fs::read_to_string(format!("{ROOT}/{path}"))
        .unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path} is not JSON: {e}"))
}

#[test]
fn the_plugin_is_mtg_cube_at_the_crate_version() {
    let plugin = manifest(".claude-plugin/plugin.json");
    assert_eq!(plugin["name"], "mtg-cube");
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn the_plugin_declares_exactly_deckdumpster_and_the_checker() {
    assert_eq!(
        manifest(".mcp.json"),
        json!({"mcpServers": {
            "deckdumpster": {"type": "http", "url": "https://magic.dumpster.cards/mcp"},
            "mtg-cube-check": {
                "type": "stdio",
                "command": "${CLAUDE_PLUGIN_ROOT}/bin/mtg-cube-check-launch",
                "args": ["mcp"],
            },
        }})
    );
}

#[cfg(unix)]
#[test]
fn the_launcher_is_executable() {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(format!("{ROOT}/bin/mtg-cube-check-launch")).unwrap();
    assert_eq!(meta.permissions().mode() & 0o111, 0o111);
}

#[cfg(unix)]
#[test]
fn the_set_cube_wrapper_is_executable_and_goes_through_the_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let path = format!("{ROOT}/bin/mtg-set-cube");
    let meta = fs::metadata(&path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o111, 0o111);
    let body = fs::read_to_string(&path).unwrap();
    assert!(
        body.contains("mtg-cube-check-launch\" --set-cube \"$@\""),
        "{body}"
    );
}

#[cfg(unix)]
#[test]
fn the_set_finish_wrapper_runs_finish_as_plan_through_the_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let path = format!("{ROOT}/bin/mtg-set-finish");
    let meta = fs::metadata(&path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o111, 0o111);
    let body = fs::read_to_string(&path).unwrap();
    assert!(body.contains("set -- finish \"$@\""), "{body}");
    assert!(
        body.contains("mtg-cube-check-launch\" --set-cube \"$@\""),
        "{body}"
    );
}
