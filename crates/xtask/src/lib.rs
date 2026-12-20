//! The release chores of this repository, as pure functions; `main` does the I/O.

use serde_json::Value;

/// The launcher targets, as release asset suffixes. Each program has a `<prefix><target>=` line
/// per target in `bin/mtg-cube-check-launch`, the target spelled with `_` for `-`.
const TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu"];

/// The programs a release ships, as the pin prefix and the release asset name before `-<target>`.
const PROGRAMS: [(&str, &str); 2] = [
    ("SHA256_", "mtg-cube-check"),
    ("SET_CUBE_SHA256_", "mtg-set-cube"),
];

/// The paths an installed plugin is updated for: each is a file, or a directory of such files.
const PLUGIN_PATHS: [&str; 4] = ["crates", "skills", "bin", ".mcp.json"];

const RELEASE_BASE: &str = "https://github.com/DeckDumpster/mtg-cube/releases/download";

/// Where release `version` publishes its SHA256SUMS. `base` replaces the GitHub releases URL
/// unless it is empty, as the launcher's `MTG_CUBE_CHECK_RELEASE_BASE` does.
pub fn sums_url(base: Option<&str>, version: &str) -> String {
    let base = base.filter(|b| !b.is_empty()).unwrap_or(RELEASE_BASE);
    let version = version.strip_prefix('v').unwrap_or(version);
    format!("{base}/v{version}/SHA256SUMS")
}

/// The `git` arguments that list the plugin files changed since `base`. `-z` keeps git from
/// quoting unusual paths, which would hide them from [`check_bump`].
pub fn diff_args(base: &str) -> Vec<&str> {
    let mut args = vec!["diff", "--name-only", "-z", base, "--"];
    args.extend(PLUGIN_PATHS);
    args
}

/// The paths in the output of [`diff_args`].
pub fn changed_paths(diff: &str) -> Vec<String> {
    diff.split_terminator('\0').map(str::to_string).collect()
}

fn is_plugin_path(path: &str) -> bool {
    PLUGIN_PATHS.iter().any(|entry| {
        path.strip_prefix(entry)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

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
/// `sha256sums`: its `VERSION=` line and each program's target lines are rewritten and nothing
/// else.
pub fn pin(launcher: &str, version: &str, sha256sums: &str) -> Result<String, String> {
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.is_empty() {
        return Err("empty version".to_string());
    }
    let mut pins = vec![("VERSION=".to_string(), version)];
    for (prefix, program) in PROGRAMS {
        for target in TARGETS {
            let name = format!("{program}-{target}");
            let sum = sum_of(sha256sums, &name)
                .ok_or_else(|| format!("SHA256SUMS of v{version} has no entry for {name}"))?;
            pins.push((format!("{prefix}{}=", target.replace('-', "_")), sum));
        }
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

/// Refuses a change to the plugin that keeps a base's version: Claude Code updates an
/// installed plugin only when the version changes. `changed` holds repository-relative paths.
pub fn check_bump(
    plugin_json: &str,
    base_plugin_jsons: &[&str],
    changed: &[String],
) -> Result<(), String> {
    if !changed.iter().any(|path| is_plugin_path(path)) {
        return Ok(());
    }
    let version = plugin_version(plugin_json, "this tree's")?;
    for base in base_plugin_jsons {
        if version == plugin_version(base, "the base's")? {
            return Err(format!(
                "the plugin changed but .claude-plugin/plugin.json is still at {version}; \
                 bump the version (and Cargo.toml's) so installed plugins update"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHER: &str = "#!/bin/sh\n\
        # VERSION= is pinned below\n\
        VERSION=\"0.0.0\"\n\
        SHA256_aarch64_apple_darwin=\"unpinned\"\n\
        SHA256_x86_64_unknown_linux_gnu=\"unpinned\"\n\
        SET_CUBE_SHA256_aarch64_apple_darwin=\"unpinned\"\n\
        SET_CUBE_SHA256_x86_64_unknown_linux_gnu=\"unpinned\"\n\
        want=$SHA256_aarch64_apple_darwin\n";

    /// Both programs' Apple Silicon rows: the checker's sum is all `a`, the set cube's all `c`.
    fn darwin_row() -> String {
        format!(
            "{}  mtg-cube-check-aarch64-apple-darwin\n{}  mtg-set-cube-aarch64-apple-darwin\n",
            "a".repeat(64),
            "c".repeat(64)
        )
    }

    /// Both programs' Linux rows: the checker's sum is all `b`, the set cube's all `d`.
    fn linux_row(separator: &str) -> String {
        format!(
            "{}{separator}mtg-cube-check-x86_64-unknown-linux-gnu\n{}{separator}mtg-set-cube-x86_64-unknown-linux-gnu\n",
            "b".repeat(64),
            "d".repeat(64)
        )
    }

    #[test]
    fn pinning_rewrites_exactly_the_five_pinned_lines() {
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
                format!(
                    "SET_CUBE_SHA256_aarch64_apple_darwin=\"{}\"",
                    "c".repeat(64)
                ),
                format!(
                    "SET_CUBE_SHA256_x86_64_unknown_linux_gnu=\"{}\"",
                    "d".repeat(64)
                ),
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
    fn a_release_without_the_set_cube_is_refused_by_name() {
        let checker_only: String = (darwin_row() + &linux_row("  "))
            .lines()
            .filter(|l| l.contains("mtg-cube-check-"))
            .map(|l| format!("{l}\n"))
            .collect();
        let err = pin(LAUNCHER, "1.2.3", &checker_only).unwrap_err();
        assert!(err.contains("mtg-set-cube-aarch64-apple-darwin"), "{err}");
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

    #[test]
    fn sums_come_from_the_release_the_launcher_downloads_from() {
        let url = sums_url(None, "v1.2.3");
        assert!(url.ends_with("/v1.2.3/SHA256SUMS"), "{url}");
        let base = url.trim_end_matches("/v1.2.3/SHA256SUMS");
        let shipped = include_str!("../../../bin/mtg-cube-check-launch");
        assert!(shipped.contains(&format!(":-{base}}}")), "{base}");
        assert_eq!(sums_url(Some(""), "1.2.3"), url);
        assert_eq!(
            sums_url(Some("file:///rel"), "1.2.3"),
            "file:///rel/v1.2.3/SHA256SUMS"
        );
    }

    #[test]
    fn the_diff_lists_every_plugin_path_since_the_base() {
        assert_eq!(
            diff_args("origin/main"),
            [
                "diff",
                "--name-only",
                "-z",
                "origin/main",
                "--",
                "crates",
                "skills",
                "bin",
                ".mcp.json"
            ]
        );
    }

    #[test]
    fn changed_paths_are_split_on_nul() {
        assert_eq!(
            changed_paths("bin/a b\0skills/é\0"),
            ["bin/a b", "skills/é"]
        );
        assert!(changed_paths("").is_empty());
    }

    fn manifest(version: &str) -> String {
        format!("{{\"name\": \"x\", \"version\": \"{version}\"}}")
    }

    fn bump(version: &str, changed: &[&str]) -> Result<(), String> {
        let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
        check_bump(&manifest(version), &[&manifest("1.0.0")], &changed)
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

    #[test]
    fn a_version_that_any_base_already_has_is_refused() {
        // The fork is at 1.0.0 and the landing ref has since moved to 1.1.0.
        let bases = [manifest("1.0.0"), manifest("1.1.0")];
        let bases: Vec<&str> = bases.iter().map(String::as_str).collect();
        let changed = ["skills/s/SKILL.md".to_string()];
        for version in ["1.0.0", "1.1.0"] {
            check_bump(&manifest(version), &bases, &changed).unwrap_err();
        }
        check_bump(&manifest("1.2.0"), &bases, &changed).unwrap();
    }
}
