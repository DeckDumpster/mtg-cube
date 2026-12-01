//! The release chores of this repository, as pure functions; `main` does the I/O.

use serde_json::Value;

/// The launcher targets, as release asset suffixes. Each has a `SHA256_<target>=` line in
/// `bin/mtg-cube-check-launch`, spelled with `_` for `-`.
const TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu"];

/// The directories whose files an installed plugin is updated for, besides `.mcp.json`.
const PLUGIN_DIRS: [&str; 3] = ["crates/", "skills/", "bin/"];

/// The checksum of the asset `name` in a SHA256SUMS: 64 lowercase hex digits, a space, an
/// optional `*` (binary mode) or second space (text mode), then the name.
fn sum_of<'a>(sha256sums: &'a str, name: &str) -> Option<&'a str> {
    sha256sums.lines().find_map(|line| {
        let (sum, rest) = line.split_once(' ')?;
        let is_sum = sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let file = rest.strip_prefix([' ', '*']).unwrap_or(rest);
        (is_sum && file == name).then_some(sum)
    })
}

/// `launcher` pinned to release `version` (`1.2.3` or `v1.2.3`) with the checksums of
/// `sha256sums`: its `VERSION=` and two `SHA256_` lines are rewritten and nothing else.
pub fn pin(launcher: &str, version: &str, sha256sums: &str) -> Result<String, String> {
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.is_empty() {
        return Err("empty version".to_string());
    }
    let mut pins = vec![("VERSION=".to_string(), version)];
    for target in TARGETS {
        let name = format!("mtg-cube-check-{target}");
        let sum = sum_of(sha256sums, &name)
            .ok_or_else(|| format!("SHA256SUMS of v{version} has no entry for {name}"))?;
        pins.push((format!("SHA256_{}=", target.replace('-', "_")), sum));
    }

    let mut text = launcher.to_string();
    for (key, value) in pins {
        let mut found = false;
        text = text
            .split_inclusive('\n')
            .map(|line| {
                if !line.starts_with(&key) {
                    return line.to_string();
                }
                found = true;
                let end = if line.ends_with('\n') { "\n" } else { "" };
                format!("{key}\"{value}\"{end}")
            })
            .collect();
        if !found {
            return Err(format!("the launcher has no {key} line"));
        }
    }
    Ok(text)
}

fn plugin_version(plugin_json: &str, whose: &str) -> Result<String, String> {
    let manifest: Value = serde_json::from_str(plugin_json)
        .map_err(|e| format!("{whose} .claude-plugin/plugin.json is not JSON: {e}"))?;
    match manifest["version"].as_str() {
        Some(version) if !version.is_empty() => Ok(version.to_string()),
        _ => Err(format!("no version in {whose} .claude-plugin/plugin.json")),
    }
}

/// Refuses a change to the plugin that keeps the base's version: Claude Code updates an
/// installed plugin only when the version changes. `changed` holds repository-relative paths.
pub fn check_bump(
    plugin_json: &str,
    base_plugin_json: &str,
    changed: &[String],
) -> Result<(), String> {
    let touches_plugin = changed
        .iter()
        .any(|path| path == ".mcp.json" || PLUGIN_DIRS.iter().any(|dir| path.starts_with(dir)));
    if !touches_plugin {
        return Ok(());
    }
    let version = plugin_version(plugin_json, "this tree's")?;
    if version != plugin_version(base_plugin_json, "the base's")? {
        return Ok(());
    }
    Err(format!(
        "the plugin changed but .claude-plugin/plugin.json is still at {version}; \
         bump the version (and Cargo.toml's) so installed plugins update"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHER: &str = "#!/bin/sh\n\
        # VERSION= is pinned below\n\
        VERSION=\"0.0.0\"\n\
        SHA256_aarch64_apple_darwin=\"unpinned\"\n\
        SHA256_x86_64_unknown_linux_gnu=\"unpinned\"\n\
        want=$SHA256_aarch64_apple_darwin\n";

    fn darwin_row() -> String {
        format!("{}  mtg-cube-check-aarch64-apple-darwin\n", "a".repeat(64))
    }

    fn linux_row(separator: &str) -> String {
        format!(
            "{}{separator}mtg-cube-check-x86_64-unknown-linux-gnu\n",
            "b".repeat(64)
        )
    }

    #[test]
    fn pinning_rewrites_exactly_the_three_pinned_lines() {
        let pinned = pin(LAUNCHER, "v1.2.3", &(darwin_row() + &linux_row("  "))).unwrap();
        assert_eq!(pinned.lines().count(), LAUNCHER.lines().count());
        let changed: Vec<&str> = pinned
            .lines()
            .zip(LAUNCHER.lines())
            .filter(|(new, old)| new != old)
            .map(|(new, _)| new)
            .collect();
        assert_eq!(
            changed,
            [
                "VERSION=\"1.2.3\"".to_string(),
                format!("SHA256_aarch64_apple_darwin=\"{}\"", "a".repeat(64)),
                format!("SHA256_x86_64_unknown_linux_gnu=\"{}\"", "b".repeat(64)),
            ]
        );
        assert!(pinned.ends_with('\n'));
    }

    #[test]
    fn a_binary_mode_checksum_row_is_read() {
        let pinned = pin(LAUNCHER, "1.2.3", &(darwin_row() + &linux_row(" *"))).unwrap();
        assert!(pinned.contains(&"b".repeat(64)));
    }

    #[test]
    fn a_release_missing_a_target_is_refused_by_name() {
        let err = pin(LAUNCHER, "1.2.4", &darwin_row()).unwrap_err();
        assert!(
            err.contains("mtg-cube-check-x86_64-unknown-linux-gnu"),
            "{err}"
        );
    }

    #[test]
    fn a_row_that_is_not_a_checksum_of_the_asset_is_not_an_entry() {
        for row in [
            "abc  mtg-cube-check-x86_64-unknown-linux-gnu\n".to_string(),
            format!(
                "{}  mtg-cube-check-x86_64-unknown-linux-gnu\n",
                "g".repeat(64)
            ),
            linux_row("  ").replace('\n', ".sig\n"),
        ] {
            let err = pin(LAUNCHER, "1.2.3", &(darwin_row() + &row)).unwrap_err();
            assert!(err.contains("has no entry"), "{row}: {err}");
        }
    }

    #[test]
    fn a_launcher_without_a_pinned_line_is_refused() {
        let launcher = LAUNCHER.replace("SHA256_aarch64_apple_darwin=\"unpinned\"\n", "");
        let err = pin(&launcher, "1.2.3", &(darwin_row() + &linux_row("  "))).unwrap_err();
        assert!(err.contains("SHA256_aarch64_apple_darwin="), "{err}");
    }

    #[test]
    fn the_shipped_launcher_can_be_pinned() {
        let shipped = include_str!("../../../bin/mtg-cube-check-launch");
        pin(shipped, "1.2.3", &(darwin_row() + &linux_row("  "))).unwrap();
    }

    fn manifest(version: &str) -> String {
        format!("{{\"name\": \"x\", \"version\": \"{version}\"}}")
    }

    fn bump(version: &str, changed: &[&str]) -> Result<(), String> {
        let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
        check_bump(&manifest(version), &manifest("1.0.0"), &changed)
    }

    #[test]
    fn no_change_needs_no_bump() {
        bump("1.0.0", &[]).unwrap();
    }

    #[test]
    fn a_change_outside_the_plugin_needs_no_bump() {
        bump("1.0.0", &["docs/README"]).unwrap();
    }

    #[test]
    fn a_plugin_change_at_the_base_version_is_refused() {
        for path in [
            "skills/s/SKILL.md",
            "bin/launch",
            "crates/c/src/lib.rs",
            ".mcp.json",
        ] {
            let err = bump("1.0.0", &["docs/README", path]).unwrap_err();
            assert!(err.contains("bump"), "{path}: {err}");
            assert!(err.contains("still at 1.0.0"), "{path}: {err}");
        }
    }

    #[test]
    fn a_plugin_change_with_a_bumped_version_passes() {
        bump("1.1.0", &["skills/s/SKILL.md"]).unwrap();
    }
}
