//! `cargo run -p xtask -- <command>`: the release chores, run from a checkout of this repository.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const RELEASE_BASE: &str = "https://github.com/DeckDumpster/mtg-cube/releases/download";
const USAGE: &str = "usage: xtask pin-release <version> | xtask check-version-bump <base-ref>";

/// The stdout of a command run at the repository root; its stderr goes to ours.
fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(ROOT)
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{program} {} failed: {}",
            args.join(" "),
            out.status
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("{program} output is not UTF-8: {e}"))
}

fn pin_release(version: &str) -> Result<(), String> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let base = std::env::var("MTG_CUBE_CHECK_RELEASE_BASE")
        .ok()
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| RELEASE_BASE.to_string());
    let sums = output("curl", &["-fsSL", &format!("{base}/v{version}/SHA256SUMS")])?;
    let path = Path::new(ROOT).join("bin/mtg-cube-check-launch");
    let launcher =
        fs::read_to_string(&path).map_err(|e| format!("cannot read the launcher: {e}"))?;
    let pinned = xtask::pin(&launcher, version, &sums)?;
    fs::write(&path, pinned).map_err(|e| format!("cannot write the launcher: {e}"))?;
    eprintln!("pin-release: pinned bin/mtg-cube-check-launch to v{version}");
    Ok(())
}

fn check_version_bump(base: &str) -> Result<(), String> {
    // -z keeps git from quoting unusual paths, which would hide them from the prefix match.
    let diff = [
        "diff",
        "--name-only",
        "-z",
        base,
        "--",
        "crates",
        "skills",
        "bin",
        ".mcp.json",
    ];
    let changed: Vec<String> = output("git", &diff)?
        .split_terminator('\0')
        .map(str::to_string)
        .collect();
    let base_plugin = output(
        "git",
        &["show", &format!("{base}:.claude-plugin/plugin.json")],
    )?;
    let plugin = fs::read_to_string(Path::new(ROOT).join(".claude-plugin/plugin.json"))
        .map_err(|e| format!("cannot read .claude-plugin/plugin.json: {e}"))?;
    xtask::check_bump(&plugin, &base_plugin, &changed)
        .inspect_err(|_| changed.iter().for_each(|path| eprintln!("{path}")))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (command, result) = match args[..] {
        ["pin-release", version] => ("pin-release", pin_release(version)),
        ["check-version-bump", base] => ("check-version-bump", check_version_bump(base)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{command}: {e}");
            ExitCode::FAILURE
        }
    }
}
